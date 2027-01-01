use std::fmt;
use std::sync::Arc;
use std::sync::{Mutex, OnceLock};

use super::super::client::{
  PawnIoClient, PawnIoDiscovery, PawnIoInitError, PawnIoModule, open_shared_intel_msr,
  read_shared_msr,
};
pub use super::amd_family10::Family10h14hRejection;
use super::amd_family10::{
  Ddr3Gate, Family10h14hGroup, TctlGroup, admit_identity, is_family_10h_14h,
  is_family_15h_16h, query_ddr3_gate, sample_family_10h_14h_tctl, sample_tctl,
  select_family_10h_14h_group, select_tctl_group,
};
use super::ccd_temperature::{AmdCcdTarget, is_single_physical_package};
pub use super::identity::{CpuIdentity, CpuVendor};
use super::identity::{
  cpuid_leaf, cpuid_package_type, cpuid_stepping, detect_cpu_identity,
};
use super::temperature_decode::{
  CpuTemperatureDecodeError, decode_amd_zen_package_temperature,
  decode_intel_package_temperature, decode_intel_package_thermal_status,
  decode_intel_temperature_target,
};
use crate::models::{
  CpuCcdTemperature, CpuPackageThermalStatus, CpuTemperatureNotAnswered, SensorEnablement,
};
use crate::{log_debug, log_warn};

const MSR_TEMPERATURE_TARGET: u64 = 0x1a2;
const IA32_PACKAGE_THERM_STATUS: u64 = 0x1b1;
const AMD_THM_TCON_CUR_TMP: u64 = 0x0005_9800;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IntelThermalCapabilities {
  pub digital_temperature_sensor: bool,
  pub package_thermal_management: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CpuTemperatureSource {
  IntelDtsPackageMsr,
  AmdZenSmnTctl,
  /// Family 15h/16h control temperature through `AMDFamily10`, on its own
  /// Tctl scale. It is not a die temperature.
  AmdFamily15h16hTctl,
  /// Family 10h, 11h, 12h and 14h models 00h-0Fh control temperature
  /// through `AMDFamily10`, on its own Tctl scale. It is not a die
  /// temperature.
  AmdFamily10h14hTctl,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CpuTemperatureFallbackReason {
  UnsupportedCpuVendor(String),
  IntelDtsUnavailable,
  IntelPackageThermalUnavailable,
  AmdFamilyUnsupported(u32),
  AmdModelUnsupported {
    family: u32,
    model: u32,
  },
  /// Family 15h models 00h-0Fh outside the single-node AM3r2 and C32r1
  /// packages; `None` when CPUID leaf 8000_0001h is unreadable.
  AmdPackageTypeUnsupported {
    package_type: Option<u32>,
  },
  AmdSinglePackageUnconfirmed,
  /// A Family 10h-14h CPU, topology or DDR3 gate failed before any module
  /// was loaded.
  AmdFamily10h14hRejected(Family10h14hRejection),
}

impl fmt::Display for CpuTemperatureFallbackReason {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::UnsupportedCpuVendor(vendor) => {
        write!(f, "unsupported CPU vendor {vendor}")
      }
      Self::IntelDtsUnavailable => write!(f, "Intel digital thermal sensor unavailable"),
      Self::IntelPackageThermalUnavailable => {
        write!(f, "Intel package thermal management unavailable")
      }
      Self::AmdFamilyUnsupported(family) => {
        write!(
          f,
          "AMD family 0x{family:x} is unsupported by the PawnIO RyzenSMU path"
        )
      }
      Self::AmdModelUnsupported { family, model } => write!(
        f,
        "AMD family 0x{family:x} model 0x{model:x} has no documented Tctl register map"
      ),
      Self::AmdPackageTypeUnsupported {
        package_type: Some(package_type),
      } => write!(
        f,
        "AMD Family 15h models 00h-0Fh package type 0x{package_type:x} is not a \
         single-node AM3r2 or C32r1 package"
      ),
      Self::AmdPackageTypeUnsupported { package_type: None } => write!(
        f,
        "AMD Family 15h models 00h-0Fh package type could not be read"
      ),
      Self::AmdSinglePackageUnconfirmed => write!(
        f,
        "the AMD Family 15h/16h Tctl path requires exactly one physical package"
      ),
      Self::AmdFamily10h14hRejected(rejection) => fmt::Display::fmt(rejection, f),
    }
  }
}

impl CpuTemperatureFallbackReason {
  /// Whether a later selection may admit this CPU, because a gate could not
  /// be evaluated rather than having failed.
  const fn is_retryable(&self) -> bool {
    matches!(self, Self::AmdFamily10h14hRejected(rejection) if rejection.is_retryable())
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CpuPackageTemperatureError {
  Unsupported(CpuTemperatureFallbackReason),
  /// A gate could not be evaluated yet, so no module was loaded. The path
  /// stays closed, and the sampler may be recreated to evaluate it again.
  /// This is not a component failure and carries no setup guidance.
  Undetermined(CpuTemperatureFallbackReason),
  Unavailable {
    reason: String,
    enablement: SensorEnablement,
    thermal_status: Option<CpuPackageThermalStatus>,
    cause: CpuTemperatureFailureCause,
  },
  Internal(String),
}

/// Where a selected CPU temperature path failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CpuTemperatureFailureCause {
  /// PawnIO itself did not open: the library, the driver or the module.
  PawnIoUnavailable,
  /// PawnIO opened, but a register read or a gate after it failed.
  AccessFailed,
}

impl CpuPackageTemperatureError {
  /// Why the attempt did not answer, from the variant that recorded it.
  pub(crate) const fn not_answered(&self) -> CpuTemperatureNotAnswered {
    match self {
      Self::Unsupported(_) => CpuTemperatureNotAnswered::UnsupportedCpu,
      Self::Unavailable {
        cause: CpuTemperatureFailureCause::PawnIoUnavailable,
        ..
      } => CpuTemperatureNotAnswered::PawnIoUnavailable,
      // A gate that could not be evaluated yet, a failed read, or a sampler
      // that has no recorded state: no path was read to an answer.
      Self::Undetermined(_)
      | Self::Unavailable {
        cause: CpuTemperatureFailureCause::AccessFailed,
        ..
      }
      | Self::Internal(_) => CpuTemperatureNotAnswered::AccessFailed,
    }
  }
}

impl CpuPackageTemperatureError {
  /// The error an unselected sampler reports for `reason`.
  fn not_selected(reason: CpuTemperatureFallbackReason) -> Self {
    if reason.is_retryable() {
      Self::Undetermined(reason)
    } else {
      Self::Unsupported(reason)
    }
  }
}

impl fmt::Display for CpuPackageTemperatureError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Unsupported(reason) | Self::Undetermined(reason) => {
        fmt::Display::fmt(reason, f)
      }
      Self::Unavailable {
        reason,
        enablement: SensorEnablement::Experimental,
        ..
      } => write!(
        f,
        "experimental CPU package temperature attempt failed: {reason}"
      ),
      Self::Unavailable { reason, .. } | Self::Internal(reason) => f.write_str(reason),
    }
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CpuTemperatureCandidate {
  pub(crate) source: CpuTemperatureSource,
  pub(crate) module: PawnIoModule,
  pub(crate) enablement: SensorEnablement,
  /// The Family 15h/16h model group, for the `AMDFamily10` path only.
  pub(crate) tctl_group: Option<&'static TctlGroup>,
  /// The Family 10h-14h model group, for the `AMDFamily10` path only.
  pub(crate) family_10h_14h_group: Option<&'static Family10h14hGroup>,
}

pub fn amd_family_enablement(family: u32) -> SensorEnablement {
  match family {
    0x17 | 0x19 => SensorEnablement::Verified,
    0x1a => SensorEnablement::Experimental,
    _ => SensorEnablement::Unsupported,
  }
}

/// Pick the CPU temperature path. `package_type` (CPUID Fn8000_0001_EBX
/// `PkgType`) and `single_package` are the Family 15h/16h CPU and topology
/// gates, in the specification's order. The Family 10h-14h path also reads
/// `stepping` (CPUID Fn0000_0001_EAX) for its erratum 319 gate and, for
/// Family 10h AM2r2/AM3 packages only, `ddr3_memory` after the topology
/// gate. Each is queried only when it applies, and all of them run before
/// any module is loaded.
pub(crate) fn select_cpu_temperature_candidate(
  cpu: &CpuIdentity,
  intel: Option<IntelThermalCapabilities>,
  package_type: impl FnOnce() -> Option<u32>,
  single_package: impl FnOnce() -> bool,
  stepping: impl FnOnce() -> Option<u32>,
  ddr3_memory: impl FnOnce() -> Ddr3Gate,
) -> Result<CpuTemperatureCandidate, CpuTemperatureFallbackReason> {
  match cpu.vendor {
    CpuVendor::Intel => {
      let capabilities = intel.unwrap_or(IntelThermalCapabilities {
        digital_temperature_sensor: false,
        package_thermal_management: false,
      });
      if !capabilities.digital_temperature_sensor {
        return Err(CpuTemperatureFallbackReason::IntelDtsUnavailable);
      }
      if !capabilities.package_thermal_management {
        return Err(CpuTemperatureFallbackReason::IntelPackageThermalUnavailable);
      }
      Ok(CpuTemperatureCandidate {
        source: CpuTemperatureSource::IntelDtsPackageMsr,
        module: PawnIoModule::IntelMsr,
        enablement: SensorEnablement::Verified,
        tctl_group: None,
        family_10h_14h_group: None,
      })
    }
    CpuVendor::Amd if is_family_10h_14h(cpu.family) => {
      let group = select_family_10h_14h_group(cpu.family, cpu.model).ok_or(
        CpuTemperatureFallbackReason::AmdModelUnsupported {
          family: cpu.family,
          model: cpu.model,
        },
      )?;
      let rejected = CpuTemperatureFallbackReason::AmdFamily10h14hRejected;
      let admission = group
        .admit_cpu(cpu.model, stepping, package_type)
        .map_err(rejected)?;
      if !single_package() {
        return Err(rejected(Family10h14hRejection::SinglePackageUnconfirmed));
      }
      if admission.requires_ddr3 {
        match ddr3_memory() {
          Ddr3Gate::Confirmed => {}
          Ddr3Gate::NotConfirmed => {
            return Err(rejected(Family10h14hRejection::Ddr3Unconfirmed));
          }
          Ddr3Gate::QueryFailed => {
            return Err(rejected(Family10h14hRejection::Ddr3QueryFailed));
          }
        }
      }
      Ok(CpuTemperatureCandidate {
        source: CpuTemperatureSource::AmdFamily10h14hTctl,
        module: PawnIoModule::AmdFamily10,
        enablement: admission.enablement,
        tctl_group: None,
        family_10h_14h_group: Some(group),
      })
    }
    CpuVendor::Amd if is_family_15h_16h(cpu.family) => {
      let group = select_tctl_group(cpu.family, cpu.model).ok_or(
        CpuTemperatureFallbackReason::AmdModelUnsupported {
          family: cpu.family,
          model: cpu.model,
        },
      )?;
      group
        .admits_package_type(package_type)
        .map_err(|package_type| {
          CpuTemperatureFallbackReason::AmdPackageTypeUnsupported { package_type }
        })?;
      if !single_package() {
        return Err(CpuTemperatureFallbackReason::AmdSinglePackageUnconfirmed);
      }
      Ok(CpuTemperatureCandidate {
        source: CpuTemperatureSource::AmdFamily15h16hTctl,
        module: PawnIoModule::AmdFamily10,
        enablement: SensorEnablement::Verified,
        tctl_group: Some(group),
        family_10h_14h_group: None,
      })
    }
    CpuVendor::Amd => {
      let enablement = amd_family_enablement(cpu.family);
      match enablement {
        SensorEnablement::Verified | SensorEnablement::Experimental => {
          Ok(CpuTemperatureCandidate {
            source: CpuTemperatureSource::AmdZenSmnTctl,
            module: PawnIoModule::RyzenSmu,
            enablement,
            tctl_group: None,
            family_10h_14h_group: None,
          })
        }
        SensorEnablement::Unsupported => Err(
          CpuTemperatureFallbackReason::AmdFamilyUnsupported(cpu.family),
        ),
      }
    }
    CpuVendor::Other => Err(CpuTemperatureFallbackReason::UnsupportedCpuVendor(
      cpu.vendor_id.clone(),
    )),
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CpuTemperatureDiagnostics {
  pub cpu: CpuIdentity,
  pub intel_capabilities: Option<IntelThermalCapabilities>,
  pub amd_enablement: Option<SensorEnablement>,
  pub pawnio: PawnIoDiscovery,
  pub selected_source: Option<CpuTemperatureSource>,
  pub selected_enablement: Option<SensorEnablement>,
  pub fallback_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CpuPackageTemperature {
  pub temperature_celsius: f32,
  pub source: CpuTemperatureSource,
  pub thermal_status: Option<CpuPackageThermalStatus>,
}

enum ActiveCpuTemperatureSource {
  Intel {
    client: Arc<Mutex<PawnIoClient>>,
    target_celsius: u32,
    enablement: SensorEnablement,
  },
  Amd {
    client: PawnIoClient,
    tctl_offset_celsius: f32,
    enablement: SensorEnablement,
  },
  /// Admitted only after the identity gate passed on this handle.
  AmdFamily15h16h {
    client: PawnIoClient,
    group: &'static TctlGroup,
    enablement: SensorEnablement,
  },
  /// Admitted only after the identity gate passed on this handle.
  AmdFamily10h14h {
    client: PawnIoClient,
    group: &'static Family10h14hGroup,
    enablement: SensorEnablement,
  },
}

pub(crate) struct CpuTemperatureSampler {
  diagnostics: CpuTemperatureDiagnostics,
  active: Option<ActiveCpuTemperatureSource>,
  inactive_error: Option<CpuPackageTemperatureError>,
  sample_failure_logged: bool,
}

static CPU_TEMPERATURE_SAMPLER: OnceLock<Mutex<CpuTemperatureSampler>> = OnceLock::new();

#[expect(
  clippy::disallowed_methods,
  reason = "a panic may have interrupted the driver session, so a poisoned sampler reports itself unavailable"
)]
pub fn cpu_temperature_diagnostics() -> CpuTemperatureDiagnostics {
  let sampler = CPU_TEMPERATURE_SAMPLER.get_or_init(|| {
    let sampler = CpuTemperatureSampler::new();
    log_debug!(
      "cpu_temperature_diagnostics",
      "windows::cpu_temperature::cpu_temperature_diagnostics",
      Some(format!("{:?}", sampler.diagnostics))
    );
    Mutex::new(sampler)
  });

  sampler
    .lock()
    .map(|sampler| sampler.diagnostics.clone())
    .unwrap_or_else(|_| CpuTemperatureDiagnostics::unavailable("sampler lock poisoned"))
}

impl CpuTemperatureDiagnostics {
  fn unavailable(reason: impl Into<String>) -> Self {
    Self {
      cpu: CpuIdentity::unknown(),
      intel_capabilities: None,
      amd_enablement: None,
      pawnio: PawnIoDiscovery::unavailable("sampler unavailable"),
      selected_source: None,
      selected_enablement: None,
      fallback_reason: Some(reason.into()),
    }
  }
}

impl CpuTemperatureSampler {
  pub(crate) fn new() -> Self {
    let cpu = detect_cpu_identity();
    let intel_capabilities = (cpu.vendor == CpuVendor::Intel)
      .then(detect_intel_thermal_capabilities)
      .flatten();
    let selection = select_cpu_temperature_candidate(
      &cpu,
      intel_capabilities,
      cpuid_package_type,
      is_single_physical_package,
      cpuid_stepping,
      query_ddr3_gate,
    );
    // AMDFamily10 enablement depends on model and package gates, so take it
    // from the selection rather than from the family alone.
    let amd_enablement = (cpu.vendor == CpuVendor::Amd).then(|| {
      selection
        .as_ref()
        .map_or(SensorEnablement::Unsupported, |candidate| {
          candidate.enablement
        })
    });

    let candidate = match selection {
      Ok(candidate) => candidate,
      Err(reason) => {
        let fallback_reason = reason.to_string();
        let mut pawnio = PawnIoDiscovery::probe_install();
        if pawnio.fallback_reason.is_none() {
          pawnio.fallback_reason =
            Some("PawnIO module not selected for unsupported CPU".to_string());
        }
        return Self {
          diagnostics: CpuTemperatureDiagnostics {
            cpu,
            intel_capabilities,
            amd_enablement,
            pawnio,
            selected_source: None,
            selected_enablement: None,
            fallback_reason: Some(fallback_reason),
          },
          active: None,
          inactive_error: Some(CpuPackageTemperatureError::not_selected(reason)),
          sample_failure_logged: false,
        };
      }
    };

    match ActiveCpuTemperatureSource::open(&cpu, &candidate) {
      Ok((active, pawnio)) => Self {
        diagnostics: CpuTemperatureDiagnostics {
          cpu,
          intel_capabilities,
          amd_enablement,
          pawnio,
          selected_source: Some(candidate.source),
          selected_enablement: Some(candidate.enablement),
          fallback_reason: None,
        },
        active: Some(active),
        inactive_error: None,
        sample_failure_logged: false,
      },
      Err(error) => {
        let PawnIoInitError { discovery, reason } = error;
        // The module loaded only when PawnIO opened; a failure after that is
        // a gate or a register read on an open path.
        let pawnio_opened = discovery.module_loadable;
        Self {
          diagnostics: CpuTemperatureDiagnostics {
            cpu,
            intel_capabilities,
            amd_enablement,
            pawnio: *discovery,
            selected_source: None,
            selected_enablement: Some(candidate.enablement),
            fallback_reason: Some(reason.clone()),
          },
          active: None,
          inactive_error: Some(CpuPackageTemperatureError::Unavailable {
            reason,
            enablement: candidate.enablement,
            thermal_status: None,
            cause: if pawnio_opened {
              CpuTemperatureFailureCause::AccessFailed
            } else {
              CpuTemperatureFailureCause::PawnIoUnavailable
            },
          }),
          sample_failure_logged: false,
        }
      }
    }
  }

  pub(crate) fn sample(
    &mut self,
  ) -> Result<CpuPackageTemperature, CpuPackageTemperatureError> {
    let enablement = self
      .active
      .as_ref()
      .map(ActiveCpuTemperatureSource::enablement)
      .unwrap_or(SensorEnablement::Verified);
    let result = match self.active.as_mut() {
      Some(ActiveCpuTemperatureSource::Intel {
        client,
        target_celsius,
        enablement: _,
      }) => read_shared_msr(client, IA32_PACKAGE_THERM_STATUS)
        .map_err(|error| CpuPackageTemperatureError::Unavailable {
          reason: error.to_string(),
          enablement,
          thermal_status: None,
          cause: CpuTemperatureFailureCause::AccessFailed,
        })
        .and_then(|status| {
          decode_intel_package_temperature_sample(*target_celsius, status, enablement)
        }),
      Some(ActiveCpuTemperatureSource::Amd {
        client,
        tctl_offset_celsius,
        enablement: _,
      }) => client
        .read_smu_register(AMD_THM_TCON_CUR_TMP)
        .map_err(|error| error.to_string())
        .and_then(|value| {
          decode_amd_zen_package_temperature(value as u32, *tctl_offset_celsius)
            .map_err(format_decode_error)
        })
        .map(|temperature| CpuPackageTemperature {
          temperature_celsius: temperature,
          source: CpuTemperatureSource::AmdZenSmnTctl,
          thermal_status: None,
        })
        .map_err(|reason| CpuPackageTemperatureError::Unavailable {
          reason,
          enablement,
          thermal_status: None,
          cause: CpuTemperatureFailureCause::AccessFailed,
        }),
      Some(ActiveCpuTemperatureSource::AmdFamily15h16h { client, group, .. }) => {
        sample_tctl(client, group.map)
          .map(|tctl| CpuPackageTemperature {
            temperature_celsius: tctl,
            source: CpuTemperatureSource::AmdFamily15h16hTctl,
            thermal_status: None,
          })
          .map_err(|error| CpuPackageTemperatureError::Unavailable {
            reason: error.to_string(),
            enablement,
            thermal_status: None,
            cause: CpuTemperatureFailureCause::AccessFailed,
          })
      }
      Some(ActiveCpuTemperatureSource::AmdFamily10h14h { client, group, .. }) => {
        sample_family_10h_14h_tctl(client, group)
          .map(|tctl| CpuPackageTemperature {
            temperature_celsius: tctl,
            source: CpuTemperatureSource::AmdFamily10h14hTctl,
            thermal_status: None,
          })
          .map_err(|error| CpuPackageTemperatureError::Unavailable {
            reason: error.to_string(),
            enablement,
            thermal_status: None,
            cause: CpuTemperatureFailureCause::AccessFailed,
          })
      }
      None => Err(self.inactive_error.clone().unwrap_or_else(|| {
        CpuPackageTemperatureError::Internal(
          "CPU package temperature unavailable".to_string(),
        )
      })),
    };

    if let Err(reason) = &result
      && !self.sample_failure_logged
    {
      self.sample_failure_logged = true;
      log_warn!(
        "cpu_temperature_sample_failed",
        "windows::cpu_temperature::CpuTemperatureSampler::sample",
        Some(reason.to_string())
      );
    }

    result
  }

  pub(crate) fn sample_ccd(
    &self,
    target: AmdCcdTarget,
  ) -> (Option<Vec<CpuCcdTemperature>>, bool) {
    let Some(ActiveCpuTemperatureSource::Amd { client, .. }) = &self.active else {
      return (target.readings_without_module(), true);
    };

    (Some(target.read(client)), false)
  }

  #[cfg(test)]
  pub(crate) fn synthetic_unavailable() -> Self {
    Self {
      diagnostics: CpuTemperatureDiagnostics::unavailable("synthetic missing module"),
      active: None,
      inactive_error: Some(CpuPackageTemperatureError::Unavailable {
        reason: "synthetic RyzenSMU load failure".into(),
        enablement: SensorEnablement::Verified,
        thermal_status: None,
        cause: CpuTemperatureFailureCause::PawnIoUnavailable,
      }),
      sample_failure_logged: true,
    }
  }
}

impl ActiveCpuTemperatureSource {
  const fn enablement(&self) -> SensorEnablement {
    match self {
      Self::Intel { enablement, .. }
      | Self::Amd { enablement, .. }
      | Self::AmdFamily15h16h { enablement, .. }
      | Self::AmdFamily10h14h { enablement, .. } => *enablement,
    }
  }

  fn open(
    cpu: &CpuIdentity,
    candidate: &CpuTemperatureCandidate,
  ) -> Result<(Self, PawnIoDiscovery), PawnIoInitError> {
    match candidate.source {
      CpuTemperatureSource::IntelDtsPackageMsr => {
        let (client, mut discovery) = open_shared_intel_msr()?;
        let target_msr = match read_shared_msr(&client, MSR_TEMPERATURE_TARGET) {
          Ok(value) => value,
          Err(error) => {
            let reason = error.to_string();
            discovery.fallback_reason = Some(reason.clone());
            return Err(PawnIoInitError {
              discovery: Box::new(discovery),
              reason,
            });
          }
        };
        let target_celsius = match decode_intel_temperature_target(target_msr) {
          Ok(value) => value,
          Err(error) => {
            let reason = format_decode_error(error);
            discovery.fallback_reason = Some(reason.clone());
            return Err(PawnIoInitError {
              discovery: Box::new(discovery),
              reason,
            });
          }
        };
        Ok((
          Self::Intel {
            client,
            target_celsius,
            enablement: candidate.enablement,
          },
          discovery,
        ))
      }
      CpuTemperatureSource::AmdZenSmnTctl => {
        let (client, discovery) = PawnIoClient::open(candidate.module.clone())?;
        Ok((
          Self::Amd {
            client,
            tctl_offset_celsius: amd_tctl_offset_celsius(&cpu.brand),
            enablement: candidate.enablement,
          },
          discovery,
        ))
      }
      CpuTemperatureSource::AmdFamily15h16hTctl => {
        let Some(group) = candidate.tctl_group else {
          return Err(PawnIoInitError {
            discovery: Box::new(PawnIoDiscovery::probe_install()),
            reason: "AMD Family 15h/16h candidate has no model group".to_string(),
          });
        };
        let (client, mut discovery) = PawnIoClient::open(candidate.module.clone())?;
        // Dropping the client on a failed gate closes the handle unread.
        if let Err(error) = admit_identity(&client, group.identity) {
          let reason = error.to_string();
          discovery.fallback_reason = Some(reason.clone());
          return Err(PawnIoInitError {
            discovery: Box::new(discovery),
            reason,
          });
        }
        Ok((
          Self::AmdFamily15h16h {
            client,
            group,
            enablement: candidate.enablement,
          },
          discovery,
        ))
      }
      CpuTemperatureSource::AmdFamily10h14hTctl => {
        let Some(group) = candidate.family_10h_14h_group else {
          return Err(PawnIoInitError {
            discovery: Box::new(PawnIoDiscovery::probe_install()),
            reason: "AMD Family 10h-14h candidate has no model group".to_string(),
          });
        };
        let (client, mut discovery) = PawnIoClient::open(candidate.module.clone())?;
        // Dropping the client on a failed gate closes the handle unread.
        if let Err(error) = admit_identity(&client, group.identity) {
          let reason = error.to_string();
          discovery.fallback_reason = Some(reason.clone());
          return Err(PawnIoInitError {
            discovery: Box::new(discovery),
            reason,
          });
        }
        Ok((
          Self::AmdFamily10h14h {
            client,
            group,
            enablement: candidate.enablement,
          },
          discovery,
        ))
      }
    }
  }
}

fn decode_intel_package_temperature_sample(
  target_celsius: u32,
  package_therm_status: u64,
  enablement: SensorEnablement,
) -> Result<CpuPackageTemperature, CpuPackageTemperatureError> {
  let thermal_status = Some(decode_intel_package_thermal_status(package_therm_status));
  decode_intel_package_temperature(target_celsius, package_therm_status)
    .map(|temperature| CpuPackageTemperature {
      temperature_celsius: temperature,
      source: CpuTemperatureSource::IntelDtsPackageMsr,
      thermal_status,
    })
    .map_err(|error| CpuPackageTemperatureError::Unavailable {
      reason: format_decode_error(error),
      enablement,
      thermal_status,
      cause: CpuTemperatureFailureCause::AccessFailed,
    })
}

fn format_decode_error(error: CpuTemperatureDecodeError) -> String {
  format!("CPU temperature decode failed: {error:?}")
}

fn detect_intel_thermal_capabilities() -> Option<IntelThermalCapabilities> {
  cpuid_leaf(6).map(|leaf| IntelThermalCapabilities {
    digital_temperature_sensor: (leaf.eax & 0x1) != 0,
    package_thermal_management: (leaf.eax & (1 << 6)) != 0,
  })
}

fn amd_tctl_offset_celsius(brand: &str) -> f32 {
  let brand = brand.to_ascii_uppercase();
  if brand.contains("RYZEN 7 1700X") || brand.contains("RYZEN 7 1800X") {
    20.0
  } else if brand.contains("RYZEN 7 2700X") {
    10.0
  } else {
    0.0
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn cpu(vendor: CpuVendor, vendor_id: &str, family: u32) -> CpuIdentity {
    CpuIdentity {
      vendor,
      vendor_id: vendor_id.to_string(),
      brand: String::new(),
      family,
      model: 0,
    }
  }

  #[test]
  fn amd_family_17h_and_19h_are_verified() {
    assert_eq!(amd_family_enablement(0x17), SensorEnablement::Verified);
    assert_eq!(amd_family_enablement(0x19), SensorEnablement::Verified);
  }

  #[test]
  fn amd_family_1ah_is_experimental() {
    assert_eq!(amd_family_enablement(0x1a), SensorEnablement::Experimental);
  }

  fn amd(family: u32, model: u32) -> CpuIdentity {
    CpuIdentity {
      model,
      ..cpu(CpuVendor::Amd, "AuthenticAMD", family)
    }
  }

  fn topology_not_queried() -> bool {
    panic!("the package topology must not be queried for this CPU")
  }

  fn package_type_not_queried() -> Option<u32> {
    panic!("the package type must not be queried for this CPU")
  }

  fn stepping_not_queried() -> Option<u32> {
    panic!("the stepping must not be queried for this CPU")
  }

  fn ddr3_not_queried() -> Ddr3Gate {
    panic!("the DDR3 gate must not be evaluated for this CPU")
  }

  /// CPUID Fn8000_0001_EBX[31:28] `PkgType` `0001b` (AM3r2), from the spec's
  /// Detection table (rev 2).
  fn am3r2() -> Option<u32> {
    Some(0b0001)
  }

  fn select_without_15h_16h_probes(
    cpu: &CpuIdentity,
    intel: Option<IntelThermalCapabilities>,
  ) -> Result<CpuTemperatureCandidate, CpuTemperatureFallbackReason> {
    select_cpu_temperature_candidate(
      cpu,
      intel,
      package_type_not_queried,
      topology_not_queried,
      stepping_not_queried,
      ddr3_not_queried,
    )
  }

  /// The 15h/16h gates with the Family 10h-14h probes that must stay unread.
  fn select_15h_16h(
    cpu: &CpuIdentity,
    package_type: impl FnOnce() -> Option<u32>,
    single_package: impl FnOnce() -> bool,
  ) -> Result<CpuTemperatureCandidate, CpuTemperatureFallbackReason> {
    select_cpu_temperature_candidate(
      cpu,
      None,
      package_type,
      single_package,
      stepping_not_queried,
      ddr3_not_queried,
    )
  }

  #[test]
  fn intel_candidate_requires_dts_and_package_thermal_management() {
    let cpu = cpu(CpuVendor::Intel, "GenuineIntel", 6);
    assert_eq!(
      select_without_15h_16h_probes(
        &cpu,
        Some(IntelThermalCapabilities {
          digital_temperature_sensor: true,
          package_thermal_management: true,
        }),
      ),
      Ok(CpuTemperatureCandidate {
        source: CpuTemperatureSource::IntelDtsPackageMsr,
        module: PawnIoModule::IntelMsr,
        enablement: SensorEnablement::Verified,
        tctl_group: None,
        family_10h_14h_group: None,
      })
    );

    assert_eq!(
      select_without_15h_16h_probes(
        &cpu,
        Some(IntelThermalCapabilities {
          digital_temperature_sensor: true,
          package_thermal_management: false,
        }),
      ),
      Err(CpuTemperatureFallbackReason::IntelPackageThermalUnavailable)
    );
  }

  #[test]
  fn amd_candidate_classifies_verified_experimental_and_unsupported_families() {
    assert_eq!(
      select_without_15h_16h_probes(&amd(0x19, 0x21), None),
      Ok(CpuTemperatureCandidate {
        source: CpuTemperatureSource::AmdZenSmnTctl,
        module: PawnIoModule::RyzenSmu,
        enablement: SensorEnablement::Verified,
        tctl_group: None,
        family_10h_14h_group: None,
      })
    );

    assert_eq!(
      select_without_15h_16h_probes(&amd(0x1a, 0x44), None),
      Ok(CpuTemperatureCandidate {
        source: CpuTemperatureSource::AmdZenSmnTctl,
        module: PawnIoModule::RyzenSmu,
        enablement: SensorEnablement::Experimental,
        tctl_group: None,
        family_10h_14h_group: None,
      })
    );
    assert_eq!(
      select_without_15h_16h_probes(&amd(0x0f, 0x02), None),
      Err(CpuTemperatureFallbackReason::AmdFamilyUnsupported(0x0f))
    );
  }

  #[test]
  fn amd_family_15h_16h_groups_select_the_amd_family10_path_on_one_package() {
    // One model inside each group of the spec's Detection table (rev 2).
    for (family, model) in [
      (0x15, 0x02),
      (0x15, 0x13),
      (0x15, 0x30),
      (0x15, 0x65),
      (0x15, 0x70),
      (0x16, 0x00),
      (0x16, 0x30),
    ] {
      let candidate = select_15h_16h(&amd(family, model), am3r2, || true)
        .unwrap_or_else(|reason| panic!("{family:#x}/{model:#x}: {reason}"));

      assert_eq!(candidate.source, CpuTemperatureSource::AmdFamily15h16hTctl);
      assert_eq!(candidate.module, PawnIoModule::AmdFamily10);
      assert_eq!(candidate.enablement, SensorEnablement::Verified);
      assert_eq!(candidate.tctl_group, select_tctl_group(family, model));
      assert!(candidate.tctl_group.is_some());
    }
  }

  #[test]
  fn family_15h_models_00h_0fh_admit_am3r2_and_c32r1_packages() {
    for package_type in [0b0001, 0b0101] {
      let candidate = select_15h_16h(&amd(0x15, 0x02), || Some(package_type), || true);
      assert_eq!(
        candidate.map(|candidate| candidate.source),
        Ok(CpuTemperatureSource::AmdFamily15h16hTctl),
        "{package_type:04b}"
      );
    }
  }

  #[test]
  fn family_15h_models_00h_0fh_reject_g34r1_and_reserved_packages_before_topology() {
    // 0011b is G34r1 (dual-node); 0000b and 1111b are Reserved.
    for package_type in [Some(0b0011), Some(0b0000), Some(0b1111), None] {
      assert_eq!(
        select_15h_16h(&amd(0x15, 0x01), || package_type, topology_not_queried),
        Err(CpuTemperatureFallbackReason::AmdPackageTypeUnsupported { package_type })
      );
    }
  }

  #[test]
  fn other_family_15h_16h_groups_do_not_read_the_package_type() {
    for (family, model) in [(0x15, 0x13), (0x15, 0x65), (0x16, 0x30)] {
      assert!(
        select_15h_16h(&amd(family, model), package_type_not_queried, || true).is_ok()
      );
    }
  }

  #[test]
  fn amd_family_15h_16h_rejects_more_than_one_physical_package() {
    for (family, model) in [(0x15, 0x02), (0x15, 0x70), (0x16, 0x00)] {
      assert_eq!(
        select_15h_16h(&amd(family, model), am3r2, || false),
        Err(CpuTemperatureFallbackReason::AmdSinglePackageUnconfirmed)
      );
    }
  }

  #[test]
  fn undocumented_family_15h_16h_models_are_unsupported_before_topology_or_module() {
    for (family, model) in [
      (0x15, 0x20),
      (0x15, 0x40),
      (0x15, 0x80),
      (0x16, 0x10),
      (0x16, 0x40),
    ] {
      assert_eq!(
        select_without_15h_16h_probes(&amd(family, model), None),
        Err(CpuTemperatureFallbackReason::AmdModelUnsupported { family, model })
      );
    }
  }

  #[test]
  fn a_non_amd_vendor_never_reaches_the_family_15h_16h_path() {
    let other = CpuIdentity {
      model: 0x02,
      ..cpu(CpuVendor::Other, "CentaurHauls", 0x15)
    };

    assert_eq!(
      select_without_15h_16h_probes(&other, None),
      Err(CpuTemperatureFallbackReason::UnsupportedCpuVendor(
        "CentaurHauls".to_string()
      ))
    );
  }

  #[test]
  fn family_15h_16h_fallback_reasons_suppress_component_guidance() {
    for reason in [
      CpuTemperatureFallbackReason::AmdModelUnsupported {
        family: 0x15,
        model: 0x20,
      },
      CpuTemperatureFallbackReason::AmdPackageTypeUnsupported {
        package_type: Some(0b0011),
      },
      CpuTemperatureFallbackReason::AmdSinglePackageUnconfirmed,
    ] {
      let sample = crate::platform::windows::sensors::build_temperature_sample(
        Err(CpuPackageTemperatureError::Unsupported(reason)),
        Vec::new(),
      );
      assert!(matches!(
        sample.availability,
        crate::models::SensorAvailability::Unsupported { .. }
      ));
      assert!(sample.guidance_candidates.is_empty());
    }
  }

  /// A Family 10h-14h selection with every probe scripted.
  fn select_10h_14h(
    cpu: &CpuIdentity,
    stepping: impl FnOnce() -> Option<u32>,
    package_type: impl FnOnce() -> Option<u32>,
    single_package: impl FnOnce() -> bool,
    ddr3_memory: impl FnOnce() -> Ddr3Gate,
  ) -> Result<CpuTemperatureCandidate, CpuTemperatureFallbackReason> {
    select_cpu_temperature_candidate(
      cpu,
      None,
      package_type,
      single_package,
      stepping,
      ddr3_memory,
    )
  }

  fn rejected(
    rejection: Family10h14hRejection,
  ) -> Result<CpuTemperatureCandidate, CpuTemperatureFallbackReason> {
    Err(CpuTemperatureFallbackReason::AmdFamily10h14hRejected(
      rejection,
    ))
  }

  fn assert_family_10h_14h_candidate(
    candidate: Result<CpuTemperatureCandidate, CpuTemperatureFallbackReason>,
    family: u32,
    model: u32,
    enablement: SensorEnablement,
  ) {
    let candidate =
      candidate.unwrap_or_else(|reason| panic!("{family:#x}/{model:#x}: {reason}"));
    assert_eq!(candidate.source, CpuTemperatureSource::AmdFamily10h14hTctl);
    assert_eq!(candidate.module, PawnIoModule::AmdFamily10);
    assert_eq!(candidate.enablement, enablement, "{family:#x}/{model:#x}");
    assert_eq!(
      candidate.family_10h_14h_group,
      select_family_10h_14h_group(family, model)
    );
    assert!(candidate.family_10h_14h_group.is_some());
    assert_eq!(candidate.tctl_group, None);
  }

  // cpu-amd-family-10h-14h-tctl.md rev 1, Scoped enablement: the Verified
  // Family 10h, 11h, 12h and 14h rows on one physical package.
  #[test]
  fn family_10h_14h_verified_scopes_select_the_amd_family10_path_on_one_package() {
    // (model, stepping, PkgType): DA-C2 S1g3, DA-C3 ASB2, HY-D1 C32r1.
    for (model, stepping, package_type) in [
      (0x06, 0x2, 0b0010),
      (0x06, 0x3, 0b0100),
      (0x08, 0x1, 0b0101),
    ] {
      assert_family_10h_14h_candidate(
        select_10h_14h(
          &amd(0x10, model),
          || Some(stepping),
          || Some(package_type),
          || true,
          ddr3_not_queried,
        ),
        0x10,
        model,
        SensorEnablement::Verified,
      );
    }
    // LG-B1, LN-B0, ON-B0 and ON-C0: no Family 10h gate is read.
    for (family, model) in [(0x11, 0x03), (0x12, 0x01), (0x14, 0x01), (0x14, 0x02)] {
      assert_family_10h_14h_candidate(
        select_10h_14h(
          &amd(family, model),
          stepping_not_queried,
          package_type_not_queried,
          || true,
          ddr3_not_queried,
        ),
        family,
        model,
        SensorEnablement::Verified,
      );
    }
  }

  // cpu-amd-family-10h-14h-tctl.md rev 1, Scoped enablement: the
  // Experimental AM2r2/AM3 row and the "DDR3 gate failed" row; Read
  // procedure step 2.
  #[test]
  fn family_10h_am2r2_am3_is_experimental_only_after_the_ddr3_gate() {
    // RB-C3 00100F43h on PkgType 0001b.
    let am3 = |gate: Ddr3Gate| {
      select_10h_14h(
        &amd(0x10, 0x04),
        || Some(0x3),
        || Some(0b0001),
        || true,
        move || gate,
      )
    };
    assert_family_10h_14h_candidate(
      am3(Ddr3Gate::Confirmed),
      0x10,
      0x04,
      SensorEnablement::Experimental,
    );

    assert_eq!(
      am3(Ddr3Gate::NotConfirmed),
      rejected(Family10h14hRejection::Ddr3Unconfirmed)
    );
    // A query that did not complete is not admission either.
    assert_eq!(
      am3(Ddr3Gate::QueryFailed),
      rejected(Family10h14hRejection::Ddr3QueryFailed)
    );
  }

  // A completed query that does not confirm DDR3 is final for the sampler;
  // a query that did not complete leaves the path closed but lets the
  // service recreate the sampler and query again, without setup guidance.
  #[test]
  fn only_a_failed_ddr3_query_leaves_the_sampler_retryable() {
    let not_confirmed = CpuTemperatureFallbackReason::AmdFamily10h14hRejected(
      Family10h14hRejection::Ddr3Unconfirmed,
    );
    let query_failed = CpuTemperatureFallbackReason::AmdFamily10h14hRejected(
      Family10h14hRejection::Ddr3QueryFailed,
    );

    assert_eq!(
      CpuPackageTemperatureError::not_selected(not_confirmed.clone()),
      CpuPackageTemperatureError::Unsupported(not_confirmed)
    );
    assert_eq!(
      CpuPackageTemperatureError::not_selected(query_failed.clone()),
      CpuPackageTemperatureError::Undetermined(query_failed.clone())
    );
    assert_eq!(
      CpuPackageTemperatureError::not_selected(
        CpuTemperatureFallbackReason::AmdSinglePackageUnconfirmed
      ),
      CpuPackageTemperatureError::Unsupported(
        CpuTemperatureFallbackReason::AmdSinglePackageUnconfirmed
      )
    );

    let sample = crate::platform::windows::sensors::build_temperature_sample(
      Err(CpuPackageTemperatureError::Undetermined(query_failed)),
      Vec::new(),
    );
    // The service recreates a sampler whose reading is Unavailable.
    assert!(matches!(
      sample.availability,
      crate::models::SensorAvailability::Unavailable { .. }
    ));
    assert!(sample.guidance_candidates.is_empty());
    assert_eq!(sample.cpu_temperature, None);
  }

  // cpu-amd-family-10h-14h-tctl.md rev 1, Detection: the single-package
  // gate, evaluated in Read procedure step 1 before the DDR3 gate of step 2.
  #[test]
  fn family_10h_14h_rejects_more_than_one_physical_package_before_the_ddr3_gate() {
    for (family, model, package_type) in [
      (0x10, 0x06, 0b0001),
      (0x10, 0x08, 0b0101),
      (0x11, 0x03, 0b0010),
      (0x12, 0x01, 0b0010),
      (0x14, 0x02, 0b0010),
    ] {
      assert_eq!(
        select_10h_14h(
          &amd(family, model),
          || Some(0x3),
          || Some(package_type),
          || false,
          ddr3_not_queried,
        ),
        rejected(Family10h14hRejection::SinglePackageUnconfirmed),
        "{family:#x}/{model:#x}"
      );
    }
  }

  // cpu-amd-family-10h-14h-tctl.md rev 1, Detection: the erratum 319 revision
  // gate and the Family 10h PkgType gates run before the topology and DDR3
  // gates.
  #[test]
  fn family_10h_revision_and_package_type_rejections_precede_topology_and_ddr3() {
    // DR-BA 00100F2Ah and RB-C2 00100F42h.
    for (model, stepping) in [(0x02, 0xA), (0x04, 0x2)] {
      assert_eq!(
        select_10h_14h(
          &amd(0x10, model),
          || Some(stepping),
          package_type_not_queried,
          topology_not_queried,
          ddr3_not_queried,
        ),
        rejected(Family10h14hRejection::Erratum319Revision { model, stepping })
      );
    }
    for (package_type, rejection) in [
      (Some(0b0000), Family10h14hRejection::SocketF),
      (Some(0b0011), Family10h14hRejection::G34),
      (
        Some(0b0111),
        Family10h14hRejection::ReservedPackageType(0b0111),
      ),
      (None, Family10h14hRejection::PackageTypeUnreadable),
    ] {
      assert_eq!(
        select_10h_14h(
          &amd(0x10, 0x09),
          || Some(0x1),
          || package_type,
          topology_not_queried,
          ddr3_not_queried,
        ),
        rejected(rejection)
      );
    }
  }

  // cpu-amd-family-10h-14h-tctl.md rev 1, Scoped enablement: Family 13h and
  // Family 14h models 10h and above are Unsupported, not handed to Zen.
  #[test]
  fn family_13h_and_family_14h_models_10h_up_are_unsupported_before_any_probe() {
    for (family, model) in [(0x13, 0x00), (0x13, 0x01), (0x14, 0x10), (0x14, 0x30)] {
      assert_eq!(
        select_without_15h_16h_probes(&amd(family, model), None),
        Err(CpuTemperatureFallbackReason::AmdModelUnsupported { family, model })
      );
    }
  }

  // cpu-amd-family-10h-14h-tctl.md rev 1, Detection: the AuthenticAMD vendor
  // gate.
  #[test]
  fn a_non_amd_vendor_never_reaches_the_family_10h_14h_path() {
    let other = CpuIdentity {
      model: 0x06,
      ..cpu(CpuVendor::Other, "CentaurHauls", 0x10)
    };

    assert_eq!(
      select_without_15h_16h_probes(&other, None),
      Err(CpuTemperatureFallbackReason::UnsupportedCpuVendor(
        "CentaurHauls".to_string()
      ))
    );
  }

  #[test]
  fn family_10h_14h_fallback_reasons_suppress_component_guidance() {
    for rejection in [
      Family10h14hRejection::Erratum319Revision {
        model: 0x04,
        stepping: 0x2,
      },
      Family10h14hRejection::SocketF,
      Family10h14hRejection::G34,
      Family10h14hRejection::SinglePackageUnconfirmed,
      Family10h14hRejection::Ddr3Unconfirmed,
    ] {
      let sample = crate::platform::windows::sensors::build_temperature_sample(
        Err(CpuPackageTemperatureError::Unsupported(
          CpuTemperatureFallbackReason::AmdFamily10h14hRejected(rejection),
        )),
        Vec::new(),
      );
      assert!(matches!(
        sample.availability,
        crate::models::SensorAvailability::Unsupported { .. }
      ));
      assert!(sample.guidance_candidates.is_empty());
    }
  }

  #[test]
  fn experimental_failure_is_identified_only_in_the_error() {
    let error = CpuPackageTemperatureError::Unavailable {
      reason: "CPU temperature decode failed".to_string(),
      enablement: SensorEnablement::Experimental,
      thermal_status: None,
      cause: CpuTemperatureFailureCause::AccessFailed,
    };

    assert_eq!(
      error.to_string(),
      "experimental CPU package temperature attempt failed: CPU temperature decode failed"
    );

    let verified_error = CpuPackageTemperatureError::Unavailable {
      reason: "CPU temperature decode failed".to_string(),
      enablement: SensorEnablement::Verified,
      thermal_status: None,
      cause: CpuTemperatureFailureCause::AccessFailed,
    };
    assert_eq!(verified_error.to_string(), "CPU temperature decode failed");
  }

  #[test]
  fn intel_temperature_decode_failure_preserves_live_thermal_status() {
    let package_therm_status = (127 << 16) | (1 << 0) | (1 << 2) | (1 << 10);
    let error = decode_intel_package_temperature_sample(
      100,
      package_therm_status,
      SensorEnablement::Verified,
    )
    .expect_err("the temperature readout should be invalid");

    assert_eq!(
      error,
      CpuPackageTemperatureError::Unavailable {
        reason: "CPU temperature decode failed: ImplausibleIntelPackageTemperature { temperature: -27, target: 100 }".to_string(),
        enablement: SensorEnablement::Verified,
        thermal_status: Some(CpuPackageThermalStatus {
          thermal_status: true,
          prochot_or_forcepr_asserted: true,
          power_limitation_status: true,
        }),
        cause: CpuTemperatureFailureCause::AccessFailed,
      }
    );
  }

  #[test]
  fn amd_tctl_offset_is_limited_to_ready_phase1_models() {
    assert_eq!(
      amd_tctl_offset_celsius("AMD Ryzen 7 1700X Eight-Core"),
      20.0
    );
    assert_eq!(
      amd_tctl_offset_celsius("AMD Ryzen 7 1800X Eight-Core"),
      20.0
    );
    assert_eq!(
      amd_tctl_offset_celsius("AMD Ryzen 7 2700X Eight-Core"),
      10.0
    );
    assert_eq!(amd_tctl_offset_celsius("AMD Ryzen 9 3900X"), 0.0);
  }
}
