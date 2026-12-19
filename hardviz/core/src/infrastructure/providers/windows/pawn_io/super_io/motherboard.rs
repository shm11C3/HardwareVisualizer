use std::time::{Duration, Instant};

use super::super::client::{
  ACCESS_ISABUS_MUTEX, MutexError, NamedMutex, PawnIoClient, PawnIoModule,
};
use super::access::{chip_id, is_absent_id, should_withhold_ite_exit, slot_ports};
use super::ite::{
  IteEcAccess, IteEcBaseRule, IteEcProfile, decode_ite_fan_rpm,
  decode_ite_temperature_byte, is_ite_ec_bank_zero, is_ite_temperature_channel_eligible,
  is_plausible_banked_ite_temperature, is_plausible_ite_temperature, ite_ec_profile,
};
use super::nuvoton::{
  NuvotonHmBaseCheck, NuvotonHmProfile, decode_filtered_nuvoton_temperature_byte,
  decode_nuvoton_direct_rpm, fan_speed_status_from_rpm, is_nct6701d_usable_hm_base,
  is_nuvoton_hm_io_space_locked, nuvoton_hm_profile,
};
use super::nuvoton_supply_voltage::SupplyVoltageRuns;
use crate::models::{
  AttemptResult, FanSpeedStatus, MotherboardFanSpeed, MotherboardNotAnswered,
  MotherboardSensorSample, MotherboardTemperature, SensorSupport, SuperIoIdentification,
};
use crate::{log_debug, log_warn};

mod fintek;
mod rediscovery;
mod smiovt;
mod supply_voltages;
mod winbond;

use fintek::ActiveFintekSensors;
use rediscovery::SharedRediscovery;
pub(crate) use rediscovery::end_motherboard_monitoring_session;
pub(super) use rediscovery::{
  ConfigurationSequence, OwedCleanup, process_rediscovery, run_owed_cleanup,
};
use smiovt::ActiveNuvotonSmiovtSensors;
use winbond::ActiveWinbondSensors;

const ISABUS_MUTEX_TIMEOUT: Duration = Duration::from_millis(50);
const ITE_EXPERIMENTAL_FAILURE_PREFIX: &str =
  "Experimental ITE motherboard sensor path failed";
const ITE_EXPERIMENTAL_NON_COMPONENT_FAILURE_PREFIX: &str =
  "Experimental ITE motherboard sensor path failed: hardware state";
/// Experimental Nuvoton failures read
/// `Experimental <chip label> motherboard sensor path failed: <reason>`.
const NUVOTON_EXPERIMENTAL_FAILURE_LEAD: &str = "Experimental";
const NUVOTON_EXPERIMENTAL_FAILURE_TAIL: &str = "motherboard sensor path failed";
/// Experimental Nuvoton failures caused by firmware/hardware state that PawnIO
/// already read successfully (a set `CR28` HM I/O-space lock, or the NCT6701D
/// inactive-LDN / unusable-base quirks). These read
/// `<prefix> (<chip label>): <reason>` and must not produce PawnIO
/// install/permission guidance.
const NUVOTON_EXPERIMENTAL_NON_COMPONENT_FAILURE_PREFIX: &str =
  "Experimental Nuvoton motherboard sensor path failed: hardware state";
/// Experimental Fintek failures caused by hardware state that PawnIO already
/// read successfully. These read `<prefix> (<chip label>): <reason>`; other
/// Experimental Fintek failures read like the Nuvoton ones.
const FINTEK_EXPERIMENTAL_NON_COMPONENT_FAILURE_PREFIX: &str =
  "Experimental Fintek motherboard sensor path failed: hardware state";
/// Experimental Winbond failures caused by hardware state that PawnIO already
/// read successfully. These read `<prefix> (<chip label>): <reason>`; other
/// Experimental Winbond failures read like the Nuvoton ones.
const WINBOND_EXPERIMENTAL_NON_COMPONENT_FAILURE_PREFIX: &str =
  "Experimental Winbond motherboard sensor path failed: hardware state";
const NUVOTON_CONFIGURATION_EXIT_FAILURE_CONTEXT: &str = "Nuvoton config exit failed";
/// A failed Experimental sub-scope read on an otherwise successful sample.
const NUVOTON_EXPERIMENTAL_SUB_SCOPE_FAILURE_CONTEXT: &str =
  "experimental sub-scope read failed";
const ITE_CONFIGURATION_EXIT_FAILURE_CONTEXT: &str = "configuration exit failed";
const ITE_EC_AUTHORIZATION_PROBE_FAILURE_CONTEXT: &str =
  "EC port authorization probe failed";

const CHIP_ID_HIGH_REGISTER: u8 = 0x20;
const CHIP_ID_LOW_REGISTER: u8 = 0x21;
const NUVOTON_HM_IO_SPACE_LOCK_REGISTER: u8 = 0x28;
const LOGICAL_DEVICE_SELECT_REGISTER: u8 = 0x07;
const NUVOTON_HARDWARE_MONITOR_LDN: u8 = 0x0B;
const ITE_ENVIRONMENT_CONTROLLER_LDN: u8 = 0x04;
const ITE_GPIO_LDN: u8 = 0x07;
const ITE_REVISION_REGISTER: u8 = 0x22;
const ITE_FAN2_ROUTING_REGISTER: u8 = 0x29;
const ITE_FAN3_ROUTING_REGISTER: u8 = 0x27;
const LDN_ACTIVATION_REGISTER: u8 = 0x30;
const HM_BASE_HIGH_REGISTER: u8 = 0x60;
const HM_BASE_LOW_REGISTER: u8 = 0x61;

const HM_INDEX_OFFSET: u16 = 0x05;
const HM_DATA_OFFSET: u16 = 0x06;
const HM_BANK_SELECT_REGISTER: u8 = 0x4E;
const NUVOTON_BANK_4: u8 = 0x04;

const ITE_EC_INDEX_OFFSET: u16 = 0x05;
const ITE_EC_DATA_OFFSET: u16 = 0x06;
const ITE_EC_CONFIGURATION_REGISTER: u8 = 0x00;
/// Bank select on the banked modern profile. Read only; never written.
const ITE_EC_BANK_REGISTER: u8 = 0x06;
const ITE_EC_CHANNEL_ENABLE_REGISTER: u8 = 0x51;
const ITE_EC_VENDOR_REGISTER: u8 = 0x58;
const ITE_EC_VENDOR_ID: u8 = 0x90;
const ITE_EC_FAN_ENABLE_REGISTER: u8 = 0x13;
const ITE_ABSENT_EC_BASE: u16 = 0x0FF8;
const ITE_SAMPLE_MIN_INTERVAL: Duration = Duration::from_millis(1_500);

/// FAN2 and FAN3 routing registers and the bit that, when clear, routes the
/// pin to its tachometer input.
const ITE_FAN_ROUTE_REGISTERS: [(u8, u8); 2] = [
  (ITE_FAN2_ROUTING_REGISTER, 0x04),
  (ITE_FAN3_ROUTING_REGISTER, 0x80),
];

/// Why the motherboard sensor path produced no sample.
///
/// Callers decide retry, support, and guidance from the variant. The `Display`
/// text is the surfaced reason and stays stable for logs and guidance.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(crate) enum MotherboardSensorError {
  /// No scoped Nuvoton normal-HM, Fintek, Winbond or ITE Environment
  /// Controller path exists, because every probed slot returned an absent
  /// chip ID.
  #[error("No supported Super I/O hardware-monitor path found")]
  NoChip,
  /// A chip answered a configuration sequence, but no scoped profile matched.
  /// The sequence is the first responder in probe order. It reads like
  /// `NoChip` and is unsupported like it.
  #[error("No supported Super I/O hardware-monitor path found")]
  UnrecognizedChip(ConfigurationSequence),
  #[error(transparent)]
  Mutex(#[from] MutexError),
  /// The PawnIO driver or the `LpcIO` module could not be opened. It keeps
  /// its plain text and offers PawnIO guidance.
  #[error("{0}")]
  PawnIoUnavailable(String),
  /// A failure before a chip profile was selected, or one that keeps its
  /// plain text: PawnIO port access, a slot selection, a chip-ID read or an
  /// exit with no match.
  #[error("{0}")]
  AccessFailed(String),
  #[error(transparent)]
  Chip(#[from] ChipFailure),
  /// A failure after which an entry-key or exit write was not confirmed on a
  /// slot, including a failed owed cleanup. The attempt stopped probing and
  /// the slot owes cleanup, so the failure is eligible for rediscovery. Text
  /// and guidance come from the wrapped failure, plus any appended exit suffix.
  #[error("{source}{}", exit_suffix.as_deref().unwrap_or(""))]
  ExitUnconfirmed {
    source: Box<MotherboardSensorError>,
    exit_suffix: Option<String>,
  },
  /// `superio-access.md` rev 5 R3: a path was discarded while the session
  /// has no failure, and the next discovery attempt is not due yet. No
  /// PawnIO access failed, so it offers no install or permission guidance.
  #[error("Super I/O motherboard sensor path was discarded; discovery will run again")]
  RediscoveryPending,
}

impl From<String> for MotherboardSensorError {
  fn from(detail: String) -> Self {
    Self::AccessFailed(detail)
  }
}

impl MotherboardSensorError {
  pub(crate) const fn is_unsupported(&self) -> bool {
    matches!(self, Self::NoChip | Self::UnrecognizedChip(_))
  }

  /// The attempt result the variant records. A path discarded without a
  /// failure is pending: no attempt has run since the discard.
  pub(crate) fn attempt_result(&self) -> AttemptResult<MotherboardNotAnswered> {
    match self.not_answered() {
      Some(reason) => AttemptResult::NotAnswered(reason),
      None => AttemptResult::Pending,
    }
  }

  fn not_answered(&self) -> Option<MotherboardNotAnswered> {
    Some(match self {
      Self::NoChip => MotherboardNotAnswered::NoChip,
      Self::UnrecognizedChip(sequence) => {
        MotherboardNotAnswered::UnrecognizedChip(*sequence)
      }
      Self::PawnIoUnavailable(_) => MotherboardNotAnswered::PawnIoUnavailable,
      // Firmware or hardware state that PawnIO read successfully.
      Self::Chip(ChipFailure {
        hardware_state: true,
        ..
      }) => MotherboardNotAnswered::Refused,
      Self::Chip(_)
      | Self::Mutex(_)
      | Self::AccessFailed(_)
      | Self::ExitUnconfirmed { .. } => MotherboardNotAnswered::AccessFailed,
      Self::RediscoveryPending => return None,
    })
  }

  /// Whether PawnIO install or permission guidance may explain this failure.
  /// An Experimental chip's hardware state was read successfully through
  /// PawnIO, so no PawnIO component can fix it.
  pub(crate) fn offers_pawnio_guidance(&self) -> bool {
    match self {
      Self::ExitUnconfirmed { source, .. } => source.offers_pawnio_guidance(),
      other => !matches!(
        other,
        Self::NoChip
          | Self::UnrecognizedChip(_)
          | Self::RediscoveryPending
          | Self::Chip(ChipFailure {
            experimental: true,
            hardware_state: true,
            ..
          })
      ),
    }
  }

  /// `superio-access.md` rev 5 "Eligibility classes": whether a discovery
  /// attempt that ended with this failure may be followed by another one from
  /// the same sampler under the R2 backoff.
  ///
  /// Eligible: a timed-out or failed ISA mutex wait; an entry-key or exit
  /// write that failed, so the exit is unconfirmed; a port failure after
  /// `ioctl_find_bars` on a matched profile, or another failure that the
  /// owning specification marks eligible (`requires_rediscovery`); and the
  /// *rediscovery pending* result. Every other failure is not eligible: the
  /// classes are the same on Verified and Experimental rows.
  pub(super) fn is_eligible_for_rediscovery(&self) -> bool {
    match self {
      Self::Mutex(error) => {
        matches!(error, MutexError::Timeout { .. } | MutexError::Wait { .. })
      }
      Self::Chip(failure) => failure.requires_rediscovery,
      Self::ExitUnconfirmed { .. } | Self::RediscoveryPending => true,
      Self::NoChip
      | Self::UnrecognizedChip(_)
      | Self::PawnIoUnavailable(_)
      | Self::AccessFailed(_) => false,
    }
  }

  /// Whether a sample failure means the cached path may have lost its `LpcIO`
  /// port authorization, so the active path is discarded under
  /// `superio-access.md` rev 5 R6 and the full discovery reruns once the
  /// backoff allows. Only the Fintek path reports this, when the first
  /// hardware-monitor access of a sample fails.
  fn invalidates_cached_path(&self) -> bool {
    matches!(
      self,
      Self::Chip(ChipFailure {
        requires_rediscovery: true,
        ..
      })
    )
  }

  /// Mark a failure after which an entry-key or exit write was not confirmed
  /// as eligible, keeping its text and guidance.
  fn exit_unconfirmed(self) -> Self {
    if self.is_eligible_for_rediscovery() {
      self
    } else {
      Self::ExitUnconfirmed {
        source: Box::new(self),
        exit_suffix: None,
      }
    }
  }

  /// Append the text of a configuration exit that also failed while preserving
  /// the wrapped variant's guidance and rediscovery classification.
  fn with_exit_failure(self, suffix: String) -> Self {
    match self {
      Self::Chip(mut failure) => {
        failure.detail.push_str(&suffix);
        Self::Chip(failure)
      }
      Self::AccessFailed(mut detail) => {
        detail.push_str(&suffix);
        Self::AccessFailed(detail)
      }
      Self::PawnIoUnavailable(mut detail) => {
        detail.push_str(&suffix);
        Self::PawnIoUnavailable(detail)
      }
      Self::ExitUnconfirmed {
        source,
        mut exit_suffix,
      } => match *source {
        Self::Chip(_) | Self::AccessFailed(_) | Self::PawnIoUnavailable(_) => {
          Self::ExitUnconfirmed {
            source: Box::new(source.with_exit_failure(suffix)),
            exit_suffix,
          }
        }
        other => {
          exit_suffix.get_or_insert_default().push_str(&suffix);
          Self::ExitUnconfirmed {
            source: Box::new(other),
            exit_suffix,
          }
        }
      },
      other => Self::ExitUnconfirmed {
        source: Box::new(other),
        exit_suffix: Some(suffix),
      },
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SuperIoVendor {
  Nuvoton,
  Ite,
  Fintek,
  Winbond,
}

/// A failure on a selected chip profile.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(crate) struct ChipFailure {
  vendor: SuperIoVendor,
  chip_label: &'static str,
  /// Experimental failures name the path; Verified ones keep their plain text.
  experimental: bool,
  /// Firmware or hardware state that PawnIO read successfully.
  hardware_state: bool,
  requires_rediscovery: bool,
  detail: String,
}

impl std::fmt::Display for ChipFailure {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    let Self {
      chip_label, detail, ..
    } = self;
    match (self.experimental, self.vendor, self.hardware_state) {
      (false, ..) => f.write_str(detail),
      (
        true,
        SuperIoVendor::Nuvoton | SuperIoVendor::Fintek | SuperIoVendor::Winbond,
        false,
      ) => write!(
        f,
        "{NUVOTON_EXPERIMENTAL_FAILURE_LEAD} {chip_label} {NUVOTON_EXPERIMENTAL_FAILURE_TAIL}: {detail}"
      ),
      (true, SuperIoVendor::Nuvoton, true) => write!(
        f,
        "{NUVOTON_EXPERIMENTAL_NON_COMPONENT_FAILURE_PREFIX} ({chip_label}): {detail}"
      ),
      (true, SuperIoVendor::Ite, false) => {
        write!(
          f,
          "{ITE_EXPERIMENTAL_FAILURE_PREFIX} ({chip_label}): {detail}"
        )
      }
      (true, SuperIoVendor::Ite, true) => write!(
        f,
        "{ITE_EXPERIMENTAL_NON_COMPONENT_FAILURE_PREFIX} ({chip_label}): {detail}"
      ),
      (true, SuperIoVendor::Fintek, true) => write!(
        f,
        "{FINTEK_EXPERIMENTAL_NON_COMPONENT_FAILURE_PREFIX} ({chip_label}): {detail}"
      ),
      (true, SuperIoVendor::Winbond, true) => write!(
        f,
        "{WINBOND_EXPERIMENTAL_NON_COMPONENT_FAILURE_PREFIX} ({chip_label}): {detail}"
      ),
    }
  }
}

impl ChipFailure {
  fn nuvoton(profile: &NuvotonHmProfile, detail: impl Into<String>) -> Self {
    Self {
      vendor: SuperIoVendor::Nuvoton,
      chip_label: profile.chip_label,
      experimental: profile.is_experimental(),
      hardware_state: false,
      requires_rediscovery: false,
      detail: detail.into(),
    }
  }

  /// Every scoped ITE profile is Experimental.
  fn ite(profile: &IteEcProfile, detail: impl Into<String>) -> Self {
    Self {
      vendor: SuperIoVendor::Ite,
      chip_label: profile.chip_label,
      experimental: true,
      hardware_state: false,
      requires_rediscovery: false,
      detail: detail.into(),
    }
  }

  fn hardware_state(self) -> Self {
    Self {
      hardware_state: true,
      ..self
    }
  }

  fn requiring_rediscovery(self) -> Self {
    Self {
      requires_rediscovery: true,
      ..self
    }
  }
}

/// The process-level cadence state as text, for tests outside this module
/// that must leave it unchanged.
#[cfg(test)]
pub(super) fn process_rediscovery_fingerprint() -> String {
  format!("{:?}", *process_rediscovery().lock())
}

/// Record a failed discovery attempt in the process-level cadence state, for
/// tests outside this module.
#[cfg(test)]
pub(super) fn record_process_rediscovery_failure(
  started_at: Instant,
  failure: MotherboardSensorError,
) {
  process_rediscovery()
    .lock()
    .record_failed_attempt(started_at, failure);
}

#[cfg(test)]
impl MotherboardSensorError {
  /// An Experimental IT8620E failure, for tests of consumers outside this module.
  pub(crate) fn synthetic_ite_failure(hardware_state: bool, detail: &str) -> Self {
    let failure = ChipFailure::ite(&super::ite::IT8620E, detail);
    if hardware_state {
      failure.hardware_state()
    } else {
      failure
    }
    .into()
  }

  /// An Experimental NCT6798D failure, for tests of consumers outside this module.
  pub(crate) fn synthetic_nuvoton_failure(hardware_state: bool, detail: &str) -> Self {
    let profile = super::nuvoton::nuvoton_hm_profiles()
      .find(|profile| profile.chip_label == "NCT6798D")
      .expect("the NCT6798D row is scoped");
    let failure = ChipFailure::nuvoton(profile, detail);
    if hardware_state {
      failure.hardware_state()
    } else {
      failure
    }
    .into()
  }
}

/// Attribute a sample or discovery failure to an ITE profile, keeping one
/// that is already attributed.
fn ite_failure(
  profile: &IteEcProfile,
  error: MotherboardSensorError,
) -> MotherboardSensorError {
  match error {
    MotherboardSensorError::AccessFailed(detail) => {
      ChipFailure::ite(profile, detail).into()
    }
    other => other,
  }
}

/// A motherboard sample paired with the active provider path's fan capability.
pub(crate) struct MotherboardSensorReadout {
  /// The current reading attempt, which can fail independently of support.
  pub(crate) sample: Result<MotherboardSensorSample, MotherboardSensorError>,
  /// Fan support declared by the detected provider path, not inferred from rows.
  pub(crate) fan_support: SensorSupport,
}

/// Read live motherboard temperature and fan RPM values, and the `0xD421` and
/// `0xD121` supply-pin voltages, through the scoped Nuvoton normal-HM, Fintek
/// or Winbond hardware-monitor, or ITE Environment Controller path.
///
/// Implemented from:
/// - docs/specs/sensors/pawnio-interface.md revision 7
/// - docs/specs/sensors/superio-access.md revision 5 (revision 4 facts, plus
///   the sampling-path rediscovery cadence)
/// - docs/specs/sensors/superio-nuvoton-nct67xx.md revision 10
/// - docs/specs/sensors/superio-nuvoton-nct6796d-supply-voltages.md revision 2
///   (the `0xD421` supply-pin voltages)
/// - docs/specs/sensors/superio-nuvoton-nct6793d-supply-voltages.md revision 1
///   (the `0xD121` supply-pin voltages)
/// - docs/specs/sensors/superio-nuvoton-nct6775-nct6776-nct610x.md revision 2
/// - docs/specs/sensors/superio-ite-it86xx-it87xx.md revision 3
/// - docs/specs/sensors/superio-ite-primary-lpc-expansion.md revision 7 for
///   the profiles, revision 8 for the IT8718F profile, and revision 9 for
///   "Rediscovery eligibility"
/// - docs/specs/sensors/superio-ite-it8728f-ex-ga-b75m-d3h-fans.md revision 3
/// - docs/specs/sensors/superio-fintek-f71882-f71889.md revision 2 (revision 1
///   facts, plus "Rediscovery eligibility")
/// - docs/specs/sensors/superio-winbond-w83627dhg.md revision 1
///
/// No other external sensor implementation source was used.
pub(crate) struct MotherboardSensorSampler {
  core: MotherboardSamplerCore<PawnIoBackend>,
}

impl MotherboardSensorSampler {
  pub(crate) fn readout(&mut self) -> MotherboardSensorReadout {
    self.core.readout()
  }

  /// Create a sampler that shares the process-level cadence state. No
  /// hardware access happens until the first due sampling request.
  pub(crate) fn new() -> Self {
    Self {
      core: MotherboardSamplerCore::new(PawnIoBackend, process_rediscovery()),
    }
  }
}

/// The executor, ISA mutex and monotonic clock a motherboard sampler uses.
/// Tests substitute a fake that records every open and mutex acquisition and
/// controls the clock.
pub(super) trait SuperIoBackend {
  type Client: LpcIoOps;
  type IsaGuard;

  /// The monotonic clock that cadences and sample intervals are measured on.
  fn now(&self) -> Instant;
  /// Open a PawnIO `LpcIO` executor.
  fn open_lpc_io(&self) -> Result<Self::Client, MotherboardSensorError>;
  /// Acquire `Global\Access_ISABUS.HTP.Method` with the bounded timeout. The
  /// returned guard releases it on drop.
  fn acquire_isa_bus(&self) -> Result<Self::IsaGuard, MutexError>;
}

/// The production backend: PawnIO, the named ISA mutex and `Instant`.
pub(super) struct PawnIoBackend;

impl SuperIoBackend for PawnIoBackend {
  type Client = PawnIoClient;
  type IsaGuard = NamedMutex;

  fn now(&self) -> Instant {
    Instant::now()
  }

  fn open_lpc_io(&self) -> Result<PawnIoClient, MotherboardSensorError> {
    PawnIoClient::open(PawnIoModule::LpcIo)
      .map(|(client, _discovery)| client)
      .map_err(|error| MotherboardSensorError::PawnIoUnavailable(error.reason))
  }

  fn acquire_isa_bus(&self) -> Result<NamedMutex, MutexError> {
    NamedMutex::acquire(ACCESS_ISABUS_MUTEX, ISABUS_MUTEX_TIMEOUT)
  }
}

/// One sampler of the sensor service. Its cadence state lives in a
/// [`SharedRediscovery`] that outlives it, so a recreated sampler continues
/// the session's backoff and owed cleanup (`superio-access.md` rev 5 R4).
struct MotherboardSamplerCore<B: SuperIoBackend> {
  backend: B,
  rediscovery: SharedRediscovery,
  /// The monitoring session this sampler was created in.
  session: u64,
  /// The cached path. While it is set no discovery attempt runs (R1).
  active: Option<ActiveMotherboardSensors<B::Client>>,
  /// R4: an attempt of this sampler ended with a not-eligible failure, so it
  /// starts no further attempt.
  stopped: bool,
  sample_failure_logged: bool,
}

impl<B: SuperIoBackend> MotherboardSamplerCore<B> {
  fn readout(&mut self) -> MotherboardSensorReadout {
    let sample = self.sample();
    let fan_support = self.active.as_ref().map_or(
      SensorSupport::Unknown,
      ActiveMotherboardSensors::fan_support,
    );
    MotherboardSensorReadout {
      sample,
      fan_support,
    }
  }

  /// Create a sampler without any hardware access. The first attempt runs at
  /// the first sampling request that finds it due.
  fn new(backend: B, rediscovery: SharedRediscovery) -> Self {
    let session = rediscovery.lock().session();
    Self {
      backend,
      rediscovery,
      session,
      active: None,
      stopped: false,
      sample_failure_logged: false,
    }
  }

  /// One sampling request: a due discovery attempt when no path is cached,
  /// then a sample transaction on the cached path. The attempt releases the
  /// ISA mutex before the sample acquires it (R1).
  fn sample(&mut self) -> Result<MotherboardSensorSample, MotherboardSensorError> {
    let result = match self.attempt_discovery_if_due() {
      Ok(()) => self.sample_cached_path(),
      Err(reason) => Err(reason),
    };

    if let Err(reason) = &result
      && !self.sample_failure_logged
    {
      self.sample_failure_logged = true;
      log_warn!(
        "super_io_motherboard_sensor_sample_failed",
        "windows::super_io_motherboard::MotherboardSensorSampler::sample",
        Some(reason.to_string())
      );
    }

    result
  }

  fn sample_cached_path(
    &mut self,
  ) -> Result<MotherboardSensorSample, MotherboardSensorError> {
    let Some(active) = self.active.as_mut() else {
      return Err(self.rediscovery.lock().current_failure());
    };
    // Keep the cadence lock off the ISA mutex wait and hardware port I/O.
    // Owed cleanup (used only by Winbond) is locked inside the ISA guard.
    let result = active.sample(&self.backend, &self.rediscovery);
    let mut state = self.rediscovery.lock();
    // R5: a successful sample resets the backoff. A failed sample on a cached
    // path is not a discovery failure and starts no attempt (R1).
    state.record_sample(&result);
    if let Err(reason) = &result
      && reason.invalidates_cached_path()
    {
      // The path is discarded under R6: no hardware-monitor read happens on
      // it again, and the next attempt waits `D(n)` from the discard.
      self.active = None;
      state.record_discarded_path(self.backend.now());
    }
    drop(state);
    result
  }

  /// Run a discovery attempt when no path is cached and one is due. A request
  /// that is not due makes no PawnIO open, no mutex acquisition and no port
  /// I/O, and reports the session's most recent failure (R3, R4).
  fn attempt_discovery_if_due(&mut self) -> Result<(), MotherboardSensorError> {
    if self.active.is_some() {
      return Ok(());
    }

    let started_at = self.backend.now();
    {
      let state = self.rediscovery.lock();
      if self.stopped || !state.is_attempt_due(started_at) {
        return Err(state.current_failure());
      }
    }

    match ActiveMotherboardSensors::open(&self.backend, &self.rediscovery) {
      Ok(active) => {
        self.active = Some(active);
        self.sample_failure_logged = false;
        log_debug!(
          "super_io_motherboard_discovery_attempt",
          "windows::super_io::MotherboardSensorSampler::sample",
          Some(self.diagnostic_summary())
        );
        Ok(())
      }
      Err(reason) => {
        let (eligible, failure_count) = {
          let mut state = self.rediscovery.lock();
          let eligible = state.record_failed_attempt(started_at, reason.clone());
          (eligible, state.failure_count())
        };
        self.stopped = !eligible;
        log_debug!(
          "super_io_motherboard_discovery_attempt",
          "windows::super_io::MotherboardSensorSampler::sample",
          Some(format!(
            "unavailable eligible={eligible} failure_count={failure_count} reason={reason}"
          ))
        );
        Err(reason)
      }
    }
  }

  fn diagnostic_summary(&self) -> String {
    match &self.active {
      Some(active) => active.diagnostic_summary(),
      None => {
        let state = self.rediscovery.lock();
        format!(
          "unavailable stopped={} failure_count={} reason={}",
          self.stopped,
          state.failure_count(),
          state.current_failure()
        )
      }
    }
  }
}

/// R6: recreating a sampler that holds a cached path discards that path. A
/// sampler released with its session (the service drops it before it ends the
/// session) records nothing in the next one.
impl<B: SuperIoBackend> Drop for MotherboardSamplerCore<B> {
  fn drop(&mut self) {
    if self.active.is_none() {
      return;
    }
    let mut state = self.rediscovery.lock();
    if state.session() == self.session {
      state.record_discarded_path(self.backend.now());
    }
  }
}

pub(super) trait LpcIoOps {
  fn select_lpc_slot(&self, slot: u64) -> Result<(), String>;
  fn find_lpc_bars(&self) -> Result<(), String>;
  fn pio_inb(&self, port: u16) -> Result<u8, String>;
  fn pio_outb(&self, port: u16, value: u8) -> Result<(), String>;
  fn superio_inb(&self, register: u8) -> Result<u8, String>;
  fn superio_outb(&self, register: u8, value: u8) -> Result<(), String>;
}

impl LpcIoOps for PawnIoClient {
  fn select_lpc_slot(&self, slot: u64) -> Result<(), String> {
    PawnIoClient::select_lpc_slot(self, slot).map_err(|error| error.to_string())
  }

  fn find_lpc_bars(&self) -> Result<(), String> {
    PawnIoClient::find_lpc_bars(self).map_err(|error| error.to_string())
  }

  fn pio_inb(&self, port: u16) -> Result<u8, String> {
    PawnIoClient::pio_inb(self, port).map_err(|error| error.to_string())
  }

  fn pio_outb(&self, port: u16, value: u8) -> Result<(), String> {
    PawnIoClient::pio_outb(self, port, value).map_err(|error| error.to_string())
  }

  fn superio_inb(&self, register: u8) -> Result<u8, String> {
    PawnIoClient::superio_inb(self, register).map_err(|error| error.to_string())
  }

  fn superio_outb(&self, register: u8, value: u8) -> Result<(), String> {
    PawnIoClient::superio_outb(self, register, value).map_err(|error| error.to_string())
  }
}

struct ActiveNuvotonMotherboardSensors<C: LpcIoOps> {
  client: C,
  slot: u8,
  hm_base: u16,
  profile: &'static NuvotonHmProfile,
  /// Whether the current run of partial-sample diagnostics (an Experimental
  /// sub-scope read failure or a plausibility rejection) was already logged.
  partial_failure_logged: bool,
  /// The supply-voltage freshness runs of this cached path. Dropping the path
  /// ends them.
  supply_voltage_runs: SupplyVoltageRuns,
}

impl<C: LpcIoOps> ActiveNuvotonMotherboardSensors<C> {
  fn new(client: C, detected: DetectedSlot) -> Self {
    Self {
      client,
      slot: detected.slot,
      hm_base: detected.hm_base,
      profile: detected.profile,
      partial_failure_logged: false,
      supply_voltage_runs: SupplyVoltageRuns::default(),
    }
  }
}

struct ActiveIteMotherboardSensors<C: LpcIoOps> {
  client: C,
  slot: u8,
  ec_base: u16,
  profile: &'static IteEcProfile,
  fan_routes: [bool; 3],
  diagnostic_revision: Option<u8>,
  source_label: String,
  last_attempt: Option<(
    Instant,
    Result<MotherboardSensorSample, MotherboardSensorError>,
  )>,
  partial_failure_logged: bool,
}

enum ActiveMotherboardSensors<C: LpcIoOps> {
  Nuvoton(ActiveNuvotonMotherboardSensors<C>),
  /// NCT6776F/NCT6776D and NCT6775F/NCT6771F source-selected slots.
  NuvotonSmiovt(ActiveNuvotonSmiovtSensors<C>),
  /// Fintek F71882 and F71889.
  Fintek(ActiveFintekSensors<C>),
  /// Winbond W83627DHG and W83627DHG-P / W83527HG.
  Winbond(ActiveWinbondSensors<C>),
  Ite(ActiveIteMotherboardSensors<C>),
}

impl<C: LpcIoOps> ActiveMotherboardSensors<C> {
  /// One discovery attempt (`superio-access.md` rev 5 "Terms"): open the
  /// executor, acquire the ISA mutex, run any owed cleanup and the ordered
  /// slot scan, and release the mutex before returning, so it never runs
  /// inside a sample transaction (R1).
  fn open<B: SuperIoBackend<Client = C>>(
    backend: &B,
    rediscovery: &SharedRediscovery,
  ) -> Result<Self, MotherboardSensorError> {
    let client = backend.open_lpc_io()?;

    let _mutex = backend.acquire_isa_bus()?;
    let mut owed = rediscovery.lock_owed_cleanup();
    // The discovered path is built, and so cached, before the mutex guard
    // drops at the end of this function.
    Self::discover(client, &mut owed)
  }
}

/// The outcome of one vendor probe of a slot.
pub(super) enum SlotProbe<T> {
  /// The probe ended with the chip known to be out of configuration mode, or
  /// with configuration mode never entered.
  Completed(Result<Option<T>, MotherboardSensorError>),
  /// An entry-key or exit write failed, so the chip may still be in
  /// configuration mode. The failure is eligible for rediscovery, and the
  /// slot owes cleanup with the probe's sequence.
  Unconfirmed(MotherboardSensorError),
  /// A chip returned a present chip ID and exited configuration mode, but no
  /// profile matched. It has no path, and its lineage is a fact about the
  /// attempt.
  Unrecognized,
  /// The owning specification withheld the exit on slot 1 under the slot-1
  /// exit withhold set. That is intentional and not a failure, but the chip
  /// is left in configuration mode, so no later probe writes to the slot in
  /// this attempt. The slot has no path.
  ExitWithheld,
}

impl<T> SlotProbe<T> {
  const fn exited(result: Result<Option<T>, MotherboardSensorError>) -> Self {
    Self::Completed(result)
  }

  fn unconfirmed(reason: MotherboardSensorError) -> Self {
    Self::Unconfirmed(reason.exit_unconfirmed())
  }

  /// A probe that ended with the exit confirmed. `responded` is whether the
  /// chip-ID read returned a present ID, so an empty result means a chip that
  /// matched no profile rather than an empty slot.
  fn exited_after_id(
    result: Result<Option<T>, MotherboardSensorError>,
    responded: bool,
  ) -> Self {
    match result {
      Ok(None) if responded => Self::Unrecognized,
      other => Self::Completed(other),
    }
  }

  const fn withheld_exit(&self) -> bool {
    matches!(self, Self::ExitWithheld)
  }

  /// The probe's result, with an unconfirmed exit as its failure.
  #[cfg(test)]
  pub(super) fn into_result(self) -> Result<Option<T>, MotherboardSensorError> {
    match self {
      Self::Completed(result) => result,
      Self::Unconfirmed(reason) => Err(reason),
      Self::Unrecognized | Self::ExitWithheld => Ok(None),
    }
  }

  #[cfg(test)]
  pub(super) const fn owes_cleanup(&self) -> bool {
    matches!(self, Self::Unconfirmed(_))
  }

  /// Fold the probe into the attempt. An unconfirmed exit takes precedence
  /// over every other outcome: it records the owed cleanup and ends the
  /// attempt with its failure. Other failures are kept for the end of the
  /// scan.
  fn settle(
    self,
    slot: u8,
    sequence: ConfigurationSequence,
    owed: &mut OwedCleanup,
    last_error: &mut Option<MotherboardSensorError>,
    first_responder: &mut Option<ConfigurationSequence>,
  ) -> Result<Option<T>, MotherboardSensorError> {
    match self {
      Self::Completed(Ok(found)) => Ok(found),
      Self::Unrecognized => {
        first_responder.get_or_insert(sequence);
        Ok(None)
      }
      Self::ExitWithheld => {
        // The withhold set names the ITE embedded-controller chip IDs.
        first_responder.get_or_insert(ConfigurationSequence::Ite);
        Ok(None)
      }
      Self::Completed(Err(reason)) => {
        record_probe_failure(last_error, reason);
        Ok(None)
      }
      Self::Unconfirmed(reason) => {
        owed.record(slot, sequence);
        Err(reason)
      }
    }
  }
}

/// Record a failed probe, keeping an earlier eligible failure so a later
/// not-eligible one does not decide the class of the attempt.
fn record_probe_failure(
  last_error: &mut Option<MotherboardSensorError>,
  reason: MotherboardSensorError,
) {
  let keep_previous = last_error.as_ref().is_some_and(|previous| {
    previous.is_eligible_for_rediscovery() && !reason.is_eligible_for_rediscovery()
  });
  if !keep_previous {
    *last_error = Some(reason);
  }
}

enum DetectedWinbondLineageSlot {
  Nuvoton(DetectedSlot),
  NuvotonSmiovt(smiovt::DetectedSmiovtSlot),
  Fintek(fintek::DetectedFintekSlot),
  Winbond(winbond::DetectedWinbondSlot),
}

impl DetectedWinbondLineageSlot {
  fn exit_failure_error(self, exit_error: String) -> MotherboardSensorError {
    match self {
      Self::Nuvoton(detected) => {
        let reason =
          format!("{NUVOTON_CONFIGURATION_EXIT_FAILURE_CONTEXT}: {exit_error}");
        // Experimental rows name their path; Verified rows keep plain text.
        if detected.profile.is_experimental() {
          ChipFailure::nuvoton(detected.profile, reason).into()
        } else {
          reason.into()
        }
      }
      Self::NuvotonSmiovt(detected) => detected.exit_failure_error(exit_error),
      Self::Fintek(detected) => detected.exit_failure_error(exit_error),
      Self::Winbond(detected) => detected.exit_failure_error(exit_error),
    }
  }
}

/// Probe one slot once using the shared Winbond/Nuvoton-lineage configuration
/// keys (`0x87`, `0x87` / `0xAA`) and dispatch across the four disjoint chip
/// tables (Nuvoton bank 4, Nuvoton source-selected, Fintek, Winbond).
///
/// Checking `should_withhold_ite_exit` before any family dispatch or exit
/// guarantees that no `0xAA` exit write reaches a protected secondary ITE
/// controller on slot 1, and avoids entering/exiting configuration mode four
/// times per slot for the same key sequence.
fn probe_winbond_lineage_slot(
  client: &impl LpcIoOps,
  slot: u8,
  owed: &mut OwedCleanup,
) -> SlotProbe<DetectedWinbondLineageSlot> {
  let Some((index_port, _data_port)) = slot_ports(slot) else {
    return SlotProbe::exited(Ok(None));
  };

  if let Err(reason) = client.select_lpc_slot(slot as u64) {
    return SlotProbe::exited(Err(reason.into()));
  }
  if let Err(reason) = enter_nuvoton(client, index_port) {
    // No exit is attempted before the chip ID is read, keeping slot 1 safe for
    // protected secondary ITE controllers; owed cleanup handles recovery.
    return SlotProbe::unconfirmed(reason.into());
  }

  let id_bytes = client
    .superio_inb(CHIP_ID_HIGH_REGISTER)
    .and_then(|high| Ok((high, client.superio_inb(CHIP_ID_LOW_REGISTER)?)));
  if let Ok((id_high, id_low)) = id_bytes
    && should_withhold_ite_exit(slot, chip_id(id_high, id_low))
  {
    log_debug!(
      "super_io_slot1_exit_withheld",
      "windows::super_io_motherboard::probe_winbond_lineage_slot",
      Some(format!(
        "configuration exit intentionally skipped on slot {slot} for raw chip ID \
         0x{id_high:02X}{id_low:02X}"
      ))
    );
    return SlotProbe::ExitWithheld;
  }

  let responded = id_bytes
    .as_ref()
    .is_ok_and(|&(id_high, id_low)| !is_absent_id(id_high, id_low));
  let result =
    id_bytes
      .map_err(MotherboardSensorError::from)
      .and_then(|(id_high, id_low)| {
        discover_winbond_lineage_identified_chip(client, slot, id_high, id_low, owed)
      });
  let exit_result = exit_nuvoton(client, index_port);

  match (result, exit_result) {
    (result, Ok(())) => SlotProbe::exited_after_id(result, responded),
    (Ok(Some(detected)), Err(exit_error)) => {
      SlotProbe::unconfirmed(detected.exit_failure_error(exit_error))
    }
    (Ok(None), Err(exit_error)) => SlotProbe::unconfirmed(
      format!("{NUVOTON_CONFIGURATION_EXIT_FAILURE_CONTEXT}: {exit_error}").into(),
    ),
    (Err(reason), Err(exit_error)) => SlotProbe::unconfirmed(
      reason.with_exit_failure(format!("; exit failed: {exit_error}")),
    ),
  }
}

fn discover_winbond_lineage_identified_chip(
  client: &impl LpcIoOps,
  slot: u8,
  id_high: u8,
  id_low: u8,
  owed: &mut OwedCleanup,
) -> Result<Option<DetectedWinbondLineageSlot>, MotherboardSensorError> {
  if is_absent_id(id_high, id_low) {
    return Ok(None);
  }
  if let Some(found) = discover_nuvoton_identified_chip(client, slot, id_high, id_low)? {
    return Ok(Some(DetectedWinbondLineageSlot::Nuvoton(found)));
  }
  if let Some(found) = smiovt::discover_identified_chip(client, slot, id_high, id_low)? {
    return Ok(Some(DetectedWinbondLineageSlot::NuvotonSmiovt(found)));
  }
  if let Some(found) = fintek::discover_identified_chip(client, slot, id_high, id_low)? {
    return Ok(Some(DetectedWinbondLineageSlot::Fintek(found)));
  }
  if let Some(found) = winbond::discover_identified_chip(
    client,
    slot,
    id_high,
    id_low,
    owed.winbond_bank_restore_mut(),
  )? {
    return Ok(Some(DetectedWinbondLineageSlot::Winbond(found)));
  }
  Ok(None)
}

impl<C: LpcIoOps> ActiveMotherboardSensors<C> {
  /// The discovery transaction under the caller's ISA mutex: first the owed
  /// cleanup of each slot, then both slots in order with one shared
  /// Winbond/Nuvoton-lineage probe (covering Nuvoton bank 4, Nuvoton
  /// source-selected, Fintek, and Winbond) followed by the ITE probe.
  ///
  /// No path is cached while a cleanup is owed. An entry-key or exit write
  /// that fails on any probe ends the attempt at once with that eligible
  /// failure and records the slot as owed cleanup, even when a later probe
  /// would have qualified (`superio-access.md` rev 5 "Eligibility classes").
  /// When the Winbond-lineage probe withholds its exit on slot 1, the rest of
  /// that slot is skipped without a failure. The first passing probe ends
  /// discovery, so no slot is selected after its BAR discovery.
  fn discover(client: C, owed: &mut OwedCleanup) -> Result<Self, MotherboardSensorError> {
    run_owed_cleanup(&client, owed)?;
    let mut last_error: Option<MotherboardSensorError> = None;
    let mut first_responder: Option<ConfigurationSequence> = None;

    for slot in [0_u8, 1] {
      let winbond_lineage = probe_winbond_lineage_slot(&client, slot, owed);
      if winbond_lineage.withheld_exit() {
        // The chip was left in configuration mode on purpose, so no later
        // probe writes to this slot in this attempt. Its ID is one of the
        // ITE embedded-controller IDs, so an ITE-lineage chip responded.
        first_responder.get_or_insert(ConfigurationSequence::Ite);
        continue;
      }
      if let Some(discovered) = winbond_lineage.settle(
        slot,
        ConfigurationSequence::NuvotonLineage,
        owed,
        &mut last_error,
        &mut first_responder,
      )? {
        return Ok(match discovered {
          DetectedWinbondLineageSlot::Nuvoton(discovered) => {
            Self::Nuvoton(ActiveNuvotonMotherboardSensors::new(client, discovered))
          }
          DetectedWinbondLineageSlot::NuvotonSmiovt(discovered) => {
            Self::NuvotonSmiovt(ActiveNuvotonSmiovtSensors::new(client, discovered))
          }
          DetectedWinbondLineageSlot::Fintek(discovered) => {
            Self::Fintek(ActiveFintekSensors::new(client, discovered))
          }
          DetectedWinbondLineageSlot::Winbond(discovered) => {
            Self::Winbond(ActiveWinbondSensors::new(client, discovered))
          }
        });
      }

      if let Some(discovered) = ActiveIteMotherboardSensors::probe_slot(&client, slot)
        .settle(
          slot,
          ConfigurationSequence::Ite,
          owed,
          &mut last_error,
          &mut first_responder,
        )?
      {
        return Ok(Self::Ite(ActiveIteMotherboardSensors::new(
          client, discovered,
        )));
      }
    }

    Err(last_error.unwrap_or(match first_responder {
      Some(sequence) => MotherboardSensorError::UnrecognizedChip(sequence),
      None => MotherboardSensorError::NoChip,
    }))
  }
}

impl<C: LpcIoOps> ActiveMotherboardSensors<C> {
  /// Report the capability of the selected hardware path independently of a sample.
  fn fan_support(&self) -> SensorSupport {
    match self {
      Self::Nuvoton(_) => SensorSupport::Supported,
      Self::NuvotonSmiovt(active) => active.fan_support(),
      Self::Fintek(active) => active.fan_support(),
      Self::Winbond(active) => active.fan_support(),
      Self::Ite(active) if !active.profile.fan_registers.is_empty() => {
        SensorSupport::Supported
      }
      Self::Ite(_) => SensorSupport::Unsupported,
    }
  }

  /// How far the cached path identifies its chip.
  fn identification(&self) -> SuperIoIdentification {
    match self {
      Self::Nuvoton(active) => active.profile.identification(),
      Self::NuvotonSmiovt(active) => active.identification(),
      Self::Fintek(active) => active.identification(),
      Self::Winbond(active) => active.identification(),
      Self::Ite(active) => active.profile.identification(),
    }
  }

  /// One sample transaction on the cached path. `rediscovery` holds the owed
  /// cleanup state that outlives every path; only the Winbond path uses it
  /// (for its owed bank-select restore), locking it only inside its ISA mutex
  /// guard.
  fn sample(
    &mut self,
    backend: &impl SuperIoBackend,
    rediscovery: &SharedRediscovery,
  ) -> Result<MotherboardSensorSample, MotherboardSensorError> {
    let sample = match self {
      Self::Nuvoton(active) => active.sample(backend),
      Self::NuvotonSmiovt(active) => active.sample(backend),
      Self::Fintek(active) => active.sample(backend),
      Self::Winbond(active) => active.sample(backend, rediscovery),
      Self::Ite(active) => active.sample(backend),
    };
    sample.map(|sample| MotherboardSensorSample {
      super_io_identification: Some(self.identification()),
      ..sample
    })
  }

  fn diagnostic_summary(&self) -> String {
    match self {
      Self::Nuvoton(active) => format!(
        "active chip={} slot={} hm_base=0x{:04X}",
        active.profile.chip_label, active.slot, active.hm_base
      ),
      Self::NuvotonSmiovt(active) => active.diagnostic_summary(),
      Self::Fintek(active) => active.diagnostic_summary(),
      Self::Winbond(active) => active.diagnostic_summary(),
      Self::Ite(active) => {
        let mut summary = format!(
          "active chip={} slot={} ec_base=0x{:04X}",
          active.profile.chip_label, active.slot, active.ec_base
        );
        // Profiles that record CR22 for diagnostics report it without gating
        // on it.
        if active.profile.reports_diagnostic_revision {
          match active.diagnostic_revision {
            Some(revision) => summary.push_str(&format!(" cr22=0x{revision:02X}")),
            None => summary.push_str(" cr22=unreadable"),
          }
        }
        summary
      }
    }
  }
}

impl<C: LpcIoOps> ActiveNuvotonMotherboardSensors<C> {
  #[cfg(test)]
  fn discover_slot(
    client: &C,
    slot: u8,
  ) -> Result<Option<DetectedSlot>, MotherboardSensorError> {
    Self::probe_slot(client, slot).into_result()
  }

  /// Discovery steps 1–7 and 11 of `superio-nuvoton-nct67xx.md` rev 10 on one
  /// slot. A failed entry-key or exit write leaves the exit unconfirmed on
  /// every row, matched or not ("Rediscovery eligibility"). On slot 1, chip
  /// IDs in the `superio-access.md` withhold set skip `0xAA`.
  #[cfg(test)]
  fn probe_slot(client: &C, slot: u8) -> SlotProbe<DetectedSlot> {
    let Some((index_port, _data_port)) = slot_ports(slot) else {
      return SlotProbe::exited(Ok(None));
    };

    if let Err(reason) = client.select_lpc_slot(slot as u64) {
      return SlotProbe::exited(Err(reason.into()));
    }
    if let Err(reason) = enter_nuvoton(client, index_port) {
      // No exit is attempted on this path, so the configuration state is
      // unconfirmed.
      return SlotProbe::unconfirmed(reason.into());
    }
    let id_bytes = client
      .superio_inb(CHIP_ID_HIGH_REGISTER)
      .and_then(|high| Ok((high, client.superio_inb(CHIP_ID_LOW_REGISTER)?)));
    if let Ok((id_high, id_low)) = id_bytes
      && should_withhold_ite_exit(slot, chip_id(id_high, id_low))
    {
      return SlotProbe::ExitWithheld;
    }
    let result =
      id_bytes
        .map_err(MotherboardSensorError::from)
        .and_then(|(id_high, id_low)| {
          discover_nuvoton_identified_chip(client, slot, id_high, id_low)
        });
    let exit_result = exit_nuvoton(client, index_port);

    match (result, exit_result) {
      (result, Ok(())) => SlotProbe::exited(result),
      (Ok(value), Err(exit_error)) => {
        let reason =
          format!("{NUVOTON_CONFIGURATION_EXIT_FAILURE_CONTEXT}: {exit_error}");
        SlotProbe::unconfirmed(match value {
          // Experimental rows name their path; Verified rows keep plain text.
          Some(detected) if detected.profile.is_experimental() => {
            ChipFailure::nuvoton(detected.profile, reason).into()
          }
          _ => reason.into(),
        })
      }
      (Err(reason), Err(exit_error)) => SlotProbe::unconfirmed(
        reason.with_exit_failure(format!("; exit failed: {exit_error}")),
      ),
    }
  }

  fn sample(
    &mut self,
    backend: &impl SuperIoBackend,
  ) -> Result<MotherboardSensorSample, MotherboardSensorError> {
    let _mutex = match backend.acquire_isa_bus() {
      Ok(mutex) => mutex,
      Err(error) => {
        // A sample that reads no gate extends no supply-voltage run.
        self.supply_voltage_runs.end_both();
        return Err(error.into());
      }
    };
    self.sample_unlocked_logged(&|| backend.now())
  }

  /// Collect one sample and log its partial-sample diagnostics once per run
  /// of consecutive partial samples. `now` is the monotonic clock that the
  /// supply-voltage gate reads are timed on.
  fn sample_unlocked_logged(
    &mut self,
    now: &dyn Fn() -> Instant,
  ) -> Result<MotherboardSensorSample, MotherboardSensorError> {
    let (mut sample, mut partial_failures) = match self.collect_sample_unlocked() {
      Ok(collected) => collected,
      Err(error) => {
        // An S2 abort reads no voltage and ends both runs.
        self.supply_voltage_runs.end_both();
        return Err(error);
      }
    };

    // `superio-nuvoton-nct6796d-supply-voltages.md` rev 2 and
    // `superio-nuvoton-nct6793d-supply-voltages.md` rev 1: the voltage steps
    // continue the same sample transaction after the S2 reads.
    if let Some(supply) = self.profile.supply_voltages {
      let (voltages, voltage_diagnostics) = self.sample_supply_voltages(supply, now);
      sample.voltages = voltages;
      partial_failures.extend(voltage_diagnostics);
    }

    if partial_failures.is_empty() {
      self.partial_failure_logged = false;
    } else if !self.partial_failure_logged {
      self.partial_failure_logged = true;
      log_warn!(
        "nuvoton_motherboard_sensor_partial_sample",
        "windows::super_io_motherboard::ActiveNuvotonMotherboardSensors::sample",
        Some(partial_failures.join("; "))
      );
    }

    Ok(sample)
  }

  #[cfg(test)]
  fn sample_unlocked(&self) -> Result<MotherboardSensorSample, MotherboardSensorError> {
    self
      .collect_sample_unlocked()
      .map(|(sample, _partial_failures)| sample)
  }

  /// Collect one sample. The `Vec<String>` carries diagnostics for inputs that
  /// are unavailable in this sample without failing it: plausibility
  /// rejections and a failed Experimental sub-scope read.
  fn collect_sample_unlocked(
    &self,
  ) -> Result<(MotherboardSensorSample, Vec<String>), MotherboardSensorError> {
    self
      .collect_sample_unlocked_raw()
      .map_err(|reason| ChipFailure::nuvoton(self.profile, reason).into())
  }

  fn collect_sample_unlocked_raw(
    &self,
  ) -> Result<(MotherboardSensorSample, Vec<String>), String> {
    // `ioctl_find_bars` authorizes normal-HM ports for this loaded LpcIO
    // handle during discovery. Re-running `ioctl_select_slot` here can clear
    // that BAR authorization, which makes the subsequent HM index/data port
    // I/O fail with access denied on the validated NZXT N7 B650E path.
    self.write_hm_byte(HM_BANK_SELECT_REGISTER, NUVOTON_BANK_4)?;

    let profile = self.profile;
    let mut partial_failures = Vec::new();

    // The row's own register set first: any failed read aborts the sample.
    let mut temperatures = Vec::with_capacity(
      profile.temperature_registers.len()
        + profile.experimental_temperature_registers.len(),
    );
    for (name, register) in profile.temperature_registers {
      let raw = self.read_hm_byte(*register)?;
      self.push_temperature(&mut temperatures, &mut partial_failures, name, raw);
    }

    let mut fan_speeds =
      Vec::with_capacity(profile.fan_inputs + profile.experimental_fan_inputs);
    for (name, high_register, low_register) in profile.direct_rpm_registers() {
      let high = self.read_hm_byte(*high_register)?;
      let low = self.read_hm_byte(*low_register)?;
      fan_speeds.push(self.fan_speed(name, high, low));
    }

    // Then the Experimental sub-scope registers (spec procedure step 10): a
    // failed read stops further sub-scope reads, keeps the values already
    // read, and is reported as experimental in the diagnostic detail.
    if let Err(reason) = self.read_experimental_sub_scope(
      &mut temperatures,
      &mut fan_speeds,
      &mut partial_failures,
    ) {
      // The sub-scope is Experimental even on a Verified row.
      let failure = ChipFailure {
        experimental: true,
        ..ChipFailure::nuvoton(
          profile,
          format!("{NUVOTON_EXPERIMENTAL_SUB_SCOPE_FAILURE_CONTEXT}: {reason}"),
        )
      };
      partial_failures.push(failure.to_string());
    }

    Ok((
      MotherboardSensorSample {
        temperatures,
        fan_speeds,
        voltages: Vec::new(),
        super_io_identification: None,
      },
      partial_failures,
    ))
  }

  fn read_experimental_sub_scope(
    &self,
    temperatures: &mut Vec<MotherboardTemperature>,
    fan_speeds: &mut Vec<MotherboardFanSpeed>,
    partial_failures: &mut Vec<String>,
  ) -> Result<(), String> {
    let profile = self.profile;
    for (name, high_register, low_register) in profile.experimental_direct_rpm_registers()
    {
      let high = self
        .read_hm_byte(*high_register)
        .map_err(|reason| format!("{name} read failed: {reason}"))?;
      let low = self
        .read_hm_byte(*low_register)
        .map_err(|reason| format!("{name} read failed: {reason}"))?;
      fan_speeds.push(self.fan_speed(name, high, low));
    }
    for (name, register) in profile.experimental_temperature_registers {
      let raw = self
        .read_hm_byte(*register)
        .map_err(|reason| format!("{name} read failed: {reason}"))?;
      self.push_temperature(temperatures, partial_failures, name, raw);
    }
    Ok(())
  }

  /// Decode one bank 4 temperature byte through the profile's invalid-byte and
  /// plausibility filters. A filtered byte leaves that input unavailable for
  /// this sample and records the raw byte for diagnostics.
  fn push_temperature(
    &self,
    temperatures: &mut Vec<MotherboardTemperature>,
    partial_failures: &mut Vec<String>,
    name: &str,
    raw: u8,
  ) {
    let profile = self.profile;
    match decode_filtered_nuvoton_temperature_byte(raw, profile.temperature_filter) {
      Some(temperature) => temperatures.push(MotherboardTemperature {
        name: name.to_string(),
        temperature,
        source: profile.source_label.to_string(),
      }),
      None => partial_failures.push(format!(
        "{name} returned a filtered raw value 0x{raw:02X} and is unavailable"
      )),
    }
  }

  fn fan_speed(&self, name: &str, high: u8, low: u8) -> MotherboardFanSpeed {
    let rpm = decode_nuvoton_direct_rpm(high, low);
    MotherboardFanSpeed {
      name: name.to_string(),
      rpm: Some(rpm),
      status: fan_speed_status_from_rpm(rpm),
      source: self.profile.source_label.to_string(),
    }
  }

  fn write_hm_byte(&self, register: u8, value: u8) -> Result<(), String> {
    write_nuvoton_hm_byte(&self.client, self.hm_base, register, value)
  }

  fn read_hm_byte(&self, register: u8) -> Result<u8, String> {
    read_nuvoton_hm_byte(&self.client, self.hm_base, register)
  }
}

/// Write one Nuvoton hardware-monitor register through the index/data ports at
/// `hm_base` + 5 / + 6.
fn write_nuvoton_hm_byte(
  client: &impl LpcIoOps,
  hm_base: u16,
  register: u8,
  value: u8,
) -> Result<(), String> {
  client.pio_outb(hm_base + HM_INDEX_OFFSET, register)?;
  client.pio_outb(hm_base + HM_DATA_OFFSET, value)
}

/// Read one Nuvoton hardware-monitor register through the index/data ports at
/// `hm_base` + 5 / + 6.
fn read_nuvoton_hm_byte(
  client: &impl LpcIoOps,
  hm_base: u16,
  register: u8,
) -> Result<u8, String> {
  client.pio_outb(hm_base + HM_INDEX_OFFSET, register)?;
  client.pio_inb(hm_base + HM_DATA_OFFSET)
}

impl<C: LpcIoOps> ActiveIteMotherboardSensors<C> {
  fn new(client: C, detected: DetectedIteSlot) -> Self {
    Self {
      client,
      slot: detected.slot,
      ec_base: detected.ec_base,
      profile: detected.profile,
      fan_routes: detected.fan_routes,
      diagnostic_revision: detected.diagnostic_revision,
      source_label: format!("{} / Super I/O", detected.profile.chip_label),
      last_attempt: None,
      partial_failure_logged: false,
    }
  }

  #[cfg(test)]
  fn discover_slot(
    client: &C,
    slot: u8,
  ) -> Result<Option<DetectedIteSlot>, MotherboardSensorError> {
    Self::probe_slot(client, slot).into_result()
  }

  /// The ITE discovery and authorization sequence on one slot. A failed
  /// entry-key or exit write leaves the exit unconfirmed whether or not a
  /// profile matched (`superio-access.md` rev 5 shared table).
  fn probe_slot(client: &C, slot: u8) -> SlotProbe<DetectedIteSlot> {
    let Some((index_port, _data_port)) = slot_ports(slot) else {
      return SlotProbe::exited(Ok(None));
    };

    if let Err(reason) = client.select_lpc_slot(slot as u64) {
      return SlotProbe::exited(Err(reason.into()));
    }
    if let Err(reason) = enter_ite(client, slot, index_port) {
      return SlotProbe::unconfirmed(reason.into());
    }
    let id_bytes = read_ite_chip_id(client);
    if let Ok((id_high, id_low)) = id_bytes
      && should_withhold_ite_exit(slot, chip_id(id_high, id_low))
    {
      // `superio-access.md` rev 4 "Slot-1 ITE exit withhold rule": the exit
      // write is not issued for these IDs, and skipping it is not a failure.
      // None of them is the IT8728F, so there is no EC path on this slot.
      return SlotProbe::Unrecognized;
    }
    let responded = id_bytes
      .as_ref()
      .is_ok_and(|&(id_high, id_low)| !is_absent_id(id_high, id_low));
    let result = id_bytes
      .map_err(MotherboardSensorError::from)
      .and_then(|(id_high, id_low)| discover_ite_ec_base(client, slot, id_high, id_low));
    let exit_result = exit_ite(client);

    match (result, exit_result) {
      (Ok(Some(discovered)), Ok(())) => {
        SlotProbe::exited(Self::authorize_discovered(client, discovered).map(Some))
      }
      (result, Ok(())) => SlotProbe::exited_after_id(result, responded),
      (Ok(Some(discovered)), Err(exit_error)) => SlotProbe::unconfirmed(
        ChipFailure::ite(
          discovered.profile,
          format!("{ITE_CONFIGURATION_EXIT_FAILURE_CONTEXT}: {exit_error}"),
        )
        .into(),
      ),
      (Ok(None), Err(exit_error)) => {
        SlotProbe::unconfirmed(format!("ITE config exit failed: {exit_error}").into())
      }
      (Err(reason), Err(exit_error)) => SlotProbe::unconfirmed(reason.with_exit_failure(
        format!("; {ITE_CONFIGURATION_EXIT_FAILURE_CONTEXT}: {exit_error}"),
      )),
    }
  }

  /// The post-exit checks of a discovered profile under the same ISA mutex:
  /// the EC `0x00` port proof, then the profile's bit-7, bank and vendor-byte
  /// gates. Port failures here are eligible for rediscovery
  /// (`superio-ite-primary-lpc-expansion.md` rev 9 "Rediscovery
  /// eligibility"; `superio-ite-it86xx-it87xx.md` rev 3).
  fn authorize_discovered(
    client: &C,
    discovered: DetectedIteSlot,
  ) -> Result<DetectedIteSlot, MotherboardSensorError> {
    // A read that fails after the port proof is a port failure as well.
    let probe = |register| {
      read_ite_ec_byte(client, discovered.ec_base, register).map_err(|reason| {
        ChipFailure::ite(
          discovered.profile,
          format!("{ITE_EC_AUTHORIZATION_PROBE_FAILURE_CONTEXT}: {reason}"),
        )
        .requiring_rediscovery()
      })
    };
    let configuration = probe(ITE_EC_CONFIGURATION_REGISTER)?;
    if discovered.profile.discovery_rejects_configuration_bit7
      && configuration & 0x80 != 0
    {
      return Err(ite_experimental_non_component_failure(
        discovered.profile,
        "Environment Controller configuration bit 7 is set",
      ));
    }
    // EC 0x58 is a banked index; read it only after a bank-0 check.
    if discovered.profile.access == IteEcAccess::BankGuarded {
      let bank_select = probe(ITE_EC_BANK_REGISTER)?;
      if !is_ite_ec_bank_zero(bank_select) {
        // Another bank user can hold a non-zero bank only transiently, so the
        // failure is eligible and a later, separate attempt reruns the whole
        // discovery. EC 0x06 is never written.
        return Err(
          ChipFailure::ite(
            discovered.profile,
            format!("Environment Controller bank is not 0 (EC 0x06=0x{bank_select:02X})"),
          )
          .hardware_state()
          .requiring_rediscovery()
          .into(),
        );
      }
    }
    if discovered.profile.checks_vendor_byte {
      let vendor = probe(ITE_EC_VENDOR_REGISTER)?;
      if vendor != ITE_EC_VENDOR_ID {
        return Err(ite_experimental_non_component_failure(
          discovered.profile,
          format!("unexpected Environment Controller vendor byte 0x{vendor:02X}"),
        ));
      }
    }
    Ok(discovered)
  }

  fn sample(
    &mut self,
    backend: &impl SuperIoBackend,
  ) -> Result<MotherboardSensorSample, MotherboardSensorError> {
    if let Some(cached) = self.cached_result(backend.now()) {
      return cached;
    }

    let _mutex = backend.acquire_isa_bus()?;
    let collected = self.collect_sample_unlocked();
    self.finish_attempt(backend.now(), collected)
  }

  #[cfg(test)]
  fn sample_unlocked_at(
    &mut self,
    attempted_at: Instant,
  ) -> Result<MotherboardSensorSample, MotherboardSensorError> {
    if let Some(cached) = self.cached_result(attempted_at) {
      return cached;
    }

    let collected = self.collect_sample_unlocked();
    self.finish_attempt(attempted_at, collected)
  }

  fn finish_attempt(
    &mut self,
    completed_at: Instant,
    collected: Result<(MotherboardSensorSample, Vec<String>), MotherboardSensorError>,
  ) -> Result<MotherboardSensorSample, MotherboardSensorError> {
    let result = match collected {
      Ok((sample, partial_failures)) => {
        if partial_failures.is_empty() {
          self.partial_failure_logged = false;
        } else if !self.partial_failure_logged {
          self.partial_failure_logged = true;
          log_warn!(
            "experimental_ite_motherboard_sensor_partial_sample",
            "windows::super_io_motherboard::ActiveIteMotherboardSensors::sample",
            Some(format!(
              "{}: {}",
              self.profile.chip_label,
              partial_failures.join("; ")
            ))
          );
        }
        Ok(sample)
      }
      Err(reason) => Err(ite_failure(self.profile, reason)),
    };

    self.last_attempt = Some((completed_at, result.clone()));
    result
  }

  fn cached_result(
    &self,
    now: Instant,
  ) -> Option<Result<MotherboardSensorSample, MotherboardSensorError>> {
    self
      .last_attempt
      .as_ref()
      .and_then(|(attempted_at, result)| {
        (now.saturating_duration_since(*attempted_at) < ITE_SAMPLE_MIN_INTERVAL)
          .then(|| result.clone())
      })
  }

  fn collect_sample_unlocked(
    &self,
  ) -> Result<(MotherboardSensorSample, Vec<String>), MotherboardSensorError> {
    match self.profile.access {
      IteEcAccess::Unbanked => self.collect_unbanked_sample_unlocked(),
      IteEcAccess::BankGuarded => self.collect_bank_guarded_sample_unlocked(),
    }
  }

  /// The banked modern sample. Every step runs once, without waiting or
  /// retrying, under the caller's single ISA mutex acquisition.
  fn collect_bank_guarded_sample_unlocked(
    &self,
  ) -> Result<(MotherboardSensorSample, Vec<String>), MotherboardSensorError> {
    // Step 1. Bit 3 is not a gate on this profile.
    let monitoring_state = self.read_ec_byte(ITE_EC_CONFIGURATION_REGISTER)?;
    if (monitoring_state & 0x01) == 0 {
      return Err(ite_experimental_non_component_failure(
        self.profile,
        "Environment Controller monitoring is in standby",
      ));
    }
    if monitoring_state & 0x80 != 0 {
      return Err(ite_experimental_non_component_failure(
        self.profile,
        "Environment Controller configuration bit 7 is set",
      ));
    }
    // Step 2. A non-zero bank ends the sample before any banked read; the
    // bank is never rewritten.
    self.require_bank_zero("before")?;
    // Step 3.
    let vendor = self.read_ec_byte(ITE_EC_VENDOR_REGISTER)?;
    if vendor != ITE_EC_VENDOR_ID {
      return Err(ite_experimental_non_component_failure(
        self.profile,
        format!("unexpected Environment Controller vendor byte 0x{vendor:02X}"),
      ));
    }

    let mut sample = MotherboardSensorSample::default();
    let mut partial_failures = Vec::new();
    let mut had_io_failure = false;
    // Steps 4 and 5. A failed fan-enable read leaves the temperatures usable.
    match self.read_fans(&mut sample.fan_speeds, &mut partial_failures) {
      Ok(input_io_failure) => had_io_failure |= input_io_failure,
      Err(reason) => {
        had_io_failure = true;
        partial_failures.push(reason);
      }
    }
    // Step 6.
    had_io_failure |=
      self.read_repeated_temperatures(&mut sample.temperatures, &mut partial_failures);
    // Step 7. A failed or non-zero closing check discards every value above.
    self.require_bank_zero("after")?;

    self.usable_sample(sample, partial_failures, had_io_failure)
  }

  /// Read EC `0x06` and require bank 0 `when` relative to the banked reads.
  fn require_bank_zero(&self, when: &str) -> Result<(), MotherboardSensorError> {
    let bank_select = self
      .read_ec_byte(ITE_EC_BANK_REGISTER)
      .map_err(|reason| format!("bank check {when} the banked reads failed: {reason}"))?;
    if is_ite_ec_bank_zero(bank_select) {
      Ok(())
    } else {
      Err(ite_experimental_non_component_failure(
        self.profile,
        format!(
          "Environment Controller bank is not 0 {when} the banked reads (EC 0x06=0x{bank_select:02X})"
        ),
      ))
    }
  }

  /// Read each temperature byte twice in immediate succession and accept it
  /// only when both match. Returns whether any read failed.
  fn read_repeated_temperatures(
    &self,
    temperatures: &mut Vec<MotherboardTemperature>,
    partial_failures: &mut Vec<String>,
  ) -> bool {
    let mut had_io_failure = false;

    for &(name, register, _) in self.profile.temperature_registers {
      let stable = self.read_ec_byte(register).and_then(|first| {
        let second = self.read_ec_byte(register)?;
        Ok((first == second).then_some(first))
      });
      match stable {
        Ok(Some(raw)) => {
          let temperature = decode_ite_temperature_byte(raw);
          if is_plausible_banked_ite_temperature(temperature) {
            temperatures.push(MotherboardTemperature {
              name: name.to_string(),
              temperature,
              source: self.source_label.clone(),
            });
          } else {
            partial_failures.push(format!(
              "{name} returned out-of-range raw value 0x{raw:02X} ({temperature} C)"
            ));
          }
        }
        Ok(None) => partial_failures.push(format!("{name} repeated reads disagreed")),
        Err(reason) => {
          had_io_failure = true;
          partial_failures.push(format!("{name} read failed: {reason}"));
        }
      }
    }

    had_io_failure
  }

  fn collect_unbanked_sample_unlocked(
    &self,
  ) -> Result<(MotherboardSensorSample, Vec<String>), MotherboardSensorError> {
    let monitoring_state = self.read_ec_byte(ITE_EC_CONFIGURATION_REGISTER)?;
    if (monitoring_state & 0x01) == 0 {
      return Err(ite_experimental_non_component_failure(
        self.profile,
        "Environment Controller monitoring is in standby",
      ));
    }
    if (monitoring_state & 0x08) != 0 {
      return Err(ite_experimental_non_component_failure(
        self.profile,
        "Environment Controller monitoring is stopped by INT_Clear",
      ));
    }
    if self.profile.sampling_rejects_configuration_bit7 && monitoring_state & 0x80 != 0 {
      return Err(ite_experimental_non_component_failure(
        self.profile,
        "Environment Controller configuration bit 7 is set",
      ));
    }

    let mut sample = MotherboardSensorSample::default();
    let mut partial_failures = Vec::new();
    let mut had_io_failure = false;

    if !self.profile.temperature_registers.is_empty() {
      match self.read_temperatures(&mut sample.temperatures, &mut partial_failures) {
        Ok(input_io_failure) => had_io_failure |= input_io_failure,
        Err(reason) => {
          had_io_failure = true;
          partial_failures.push(format!("temperature selection read failed: {reason}"));
        }
      }
    }
    if !self.profile.fan_registers.is_empty() {
      match self.read_fans(&mut sample.fan_speeds, &mut partial_failures) {
        Ok(input_io_failure) => had_io_failure |= input_io_failure,
        Err(reason) => {
          had_io_failure = true;
          partial_failures.push(reason);
        }
      }
    }

    self.usable_sample(sample, partial_failures, had_io_failure)
  }

  /// Keep a sample with at least one reading, otherwise explain the failure.
  fn usable_sample(
    &self,
    sample: MotherboardSensorSample,
    partial_failures: Vec<String>,
    had_io_failure: bool,
  ) -> Result<(MotherboardSensorSample, Vec<String>), MotherboardSensorError> {
    if sample.temperatures.is_empty() && sample.fan_speeds.is_empty() {
      let reason = if partial_failures.is_empty() {
        "no eligible sensor inputs are enabled".to_string()
      } else {
        format!("no usable sensor readings: {}", partial_failures.join("; "))
      };
      return if had_io_failure {
        Err(reason.into())
      } else {
        Err(ite_experimental_non_component_failure(self.profile, reason))
      };
    }

    Ok((sample, partial_failures))
  }

  fn read_temperatures(
    &self,
    temperatures: &mut Vec<MotherboardTemperature>,
    partial_failures: &mut Vec<String>,
  ) -> Result<bool, String> {
    let channel_config = self.read_ec_byte(ITE_EC_CHANNEL_ENABLE_REGISTER)?;
    let mut had_io_failure = false;

    for &(name, register, channel) in self.profile.temperature_registers {
      if !is_ite_temperature_channel_eligible(channel_config, channel) {
        continue;
      }
      match self.read_ec_byte(register) {
        Ok(raw) => {
          let temperature = decode_ite_temperature_byte(raw);
          if is_plausible_ite_temperature(temperature) {
            temperatures.push(MotherboardTemperature {
              name: name.to_string(),
              temperature,
              source: self.source_label.clone(),
            });
          } else {
            partial_failures.push(format!(
              "{name} returned implausible raw value 0x{raw:02X} ({temperature} C)"
            ));
          }
        }
        Err(reason) => {
          had_io_failure = true;
          partial_failures.push(format!("{name} read failed: {reason}"));
        }
      }
    }

    Ok(had_io_failure)
  }

  fn read_fans(
    &self,
    fans: &mut Vec<MotherboardFanSpeed>,
    partial_failures: &mut Vec<String>,
  ) -> Result<bool, String> {
    let enabled = self
      .read_ec_byte(ITE_EC_FAN_ENABLE_REGISTER)
      .map_err(|reason| format!("fan enable read failed: {reason}"))?
      >> 4;
    // Without a mode register every channel counts.
    let mode = match self.profile.fan_mode_register {
      Some(register) => self
        .read_ec_byte(register)
        .map_err(|reason| format!("fan counter mode read failed: {reason}"))?,
      None => 0x07,
    };
    let mut had_io_failure = false;

    for (channel, &(name, low_register, high_register)) in
      self.profile.fan_registers.iter().enumerate()
    {
      if !self.fan_routes[channel] || (enabled & mode & (1 << channel)) == 0 {
        continue;
      }

      let read_count = || {
        let low = self.read_ec_byte(low_register)?;
        let high = self.read_ec_byte(high_register)?;
        Ok::<_, String>(u16::from_le_bytes([low, high]))
      };
      let stable_count = read_count().and_then(|first| {
        let second = read_count()?;
        Ok((first == second).then_some(first))
      });
      match stable_count {
        Ok(Some(count)) => {
          let rpm = decode_ite_fan_rpm(count);
          fans.push(MotherboardFanSpeed {
            name: name.to_string(),
            rpm,
            status: rpm.map_or(FanSpeedStatus::Invalid, fan_speed_status_from_rpm),
            source: self.source_label.clone(),
          });
        }
        Ok(None) => partial_failures.push(format!("{name} counter pairs disagreed")),
        Err(reason) => {
          had_io_failure = true;
          partial_failures.push(format!("{name} read failed: {reason}"));
        }
      }
    }

    Ok(had_io_failure)
  }

  fn read_ec_byte(&self, register: u8) -> Result<u8, String> {
    read_ite_ec_byte(&self.client, self.ec_base, register)
  }
}

#[derive(Debug)]
struct DetectedSlot {
  slot: u8,
  hm_base: u16,
  profile: &'static NuvotonHmProfile,
}

#[derive(Debug)]
struct DetectedIteSlot {
  slot: u8,
  ec_base: u16,
  profile: &'static IteEcProfile,
  fan_routes: [bool; 3],
  /// CR22 as read on a profile that records it for diagnostics only; `None`
  /// on other profiles or when the read failed.
  diagnostic_revision: Option<u8>,
}

fn discover_nuvoton_identified_chip(
  client: &impl LpcIoOps,
  slot: u8,
  id_high: u8,
  id_low: u8,
) -> Result<Option<DetectedSlot>, MotherboardSensorError> {
  if is_absent_id(id_high, id_low) {
    return Ok(None);
  }

  let Some(profile) = nuvoton_hm_profile(chip_id(id_high, id_low)) else {
    return Ok(None);
  };

  // The NCT6701D row documents an inactive LDN B and an unusable CR60/61 base
  // as known firmware states; other rows treat them as ordinary failures.
  let firmware_quirks = profile.hm_base_check == NuvotonHmBaseCheck::Nct6701dUsableBase;

  let result = (|| {
    // The lock gate is a read of global CR28 while still in configuration
    // mode, before LDN selection. CR28 is never written.
    if profile.lock_gate {
      let lock_state = client
        .superio_inb(NUVOTON_HM_IO_SPACE_LOCK_REGISTER)
        .map_err(NuvotonDiscoveryFailure::Transport)?;
      if is_nuvoton_hm_io_space_locked(lock_state) {
        return Err(NuvotonDiscoveryFailure::HardwareState(format!(
          "Nuvoton hardware-monitor I/O space is locked (CR28=0x{lock_state:02X}, bit 4 set)"
        )));
      }
    }

    client
      .superio_outb(LOGICAL_DEVICE_SELECT_REGISTER, NUVOTON_HARDWARE_MONITOR_LDN)
      .map_err(NuvotonDiscoveryFailure::Transport)?;
    let activation = client
      .superio_inb(LDN_ACTIVATION_REGISTER)
      .map_err(NuvotonDiscoveryFailure::Transport)?;
    if (activation & 0x01) == 0 {
      return Err(NuvotonDiscoveryFailure::firmware(
        firmware_quirks,
        "Nuvoton hardware monitor logical device is inactive".to_string(),
      ));
    }

    let base_high = client
      .superio_inb(HM_BASE_HIGH_REGISTER)
      .map_err(NuvotonDiscoveryFailure::Transport)?;
    let base_low = client
      .superio_inb(HM_BASE_LOW_REGISTER)
      .map_err(NuvotonDiscoveryFailure::Transport)?;
    let hm_base = ((base_high as u16) << 8) | base_low as u16;
    if !is_valid_nuvoton_hm_base(profile.hm_base_check, hm_base) {
      return Err(NuvotonDiscoveryFailure::firmware(
        firmware_quirks,
        format!("invalid Nuvoton hardware-monitor base 0x{hm_base:04X}"),
      ));
    }

    client
      .find_lpc_bars()
      .map_err(NuvotonDiscoveryFailure::Transport)?;

    Ok(DetectedSlot {
      slot,
      hm_base,
      profile,
    })
  })();

  result.map(Some).map_err(|failure| match failure {
    NuvotonDiscoveryFailure::Transport(reason) => {
      ChipFailure::nuvoton(profile, reason).into()
    }
    NuvotonDiscoveryFailure::HardwareState(reason) => {
      ChipFailure::nuvoton(profile, reason)
        .hardware_state()
        .into()
    }
  })
}

/// Discovery failure classification used to pick the surfaced wording.
enum NuvotonDiscoveryFailure {
  /// PawnIO/transport or unexpected register failures; guidance may apply.
  Transport(String),
  /// Firmware/hardware state read successfully through PawnIO; no guidance.
  HardwareState(String),
}

impl NuvotonDiscoveryFailure {
  fn firmware(is_documented_quirk: bool, reason: String) -> Self {
    if is_documented_quirk {
      Self::HardwareState(reason)
    } else {
      Self::Transport(reason)
    }
  }
}

fn read_ite_chip_id(client: &impl LpcIoOps) -> Result<(u8, u8), String> {
  let id_high = client.superio_inb(CHIP_ID_HIGH_REGISTER)?;
  let id_low = client.superio_inb(CHIP_ID_LOW_REGISTER)?;
  Ok((id_high, id_low))
}

fn discover_ite_ec_base(
  client: &impl LpcIoOps,
  slot: u8,
  id_high: u8,
  id_low: u8,
) -> Result<Option<DetectedIteSlot>, MotherboardSensorError> {
  let Some(mut profile) = ite_ec_profile(slot, chip_id(id_high, id_low)) else {
    return Ok(None);
  };
  if let Some(required_revision) = profile.required_revision {
    let revision = client
      .superio_inb(ITE_REVISION_REGISTER)
      .map_err(|reason| {
        ite_experimental_failure(profile, format!("CR22 read failed: {reason}"))
      })?;
    if revision & 0x0F != required_revision {
      return Ok(None);
    }
  }
  // A diagnostic CR22 read never selects or refuses the profile, whatever its
  // value or a failed read. CR22 is never written.
  let diagnostic_revision = profile
    .reports_diagnostic_revision
    .then(|| client.superio_inb(ITE_REVISION_REGISTER).ok())
    .flatten();

  let select_ldn = |ldn| client.superio_outb(LOGICAL_DEVICE_SELECT_REGISTER, ldn);
  let select_ec = || {
    select_ldn(ITE_ENVIRONMENT_CONTROLLER_LDN).map_err(|reason| {
      ite_experimental_failure(profile, format!("LDN selection failed: {reason}"))
    })
  };
  select_ec()?;
  let activation = client
    .superio_inb(LDN_ACTIVATION_REGISTER)
    .map_err(|reason| {
      ite_experimental_failure(profile, format!("CR30 read failed: {reason}"))
    })?;
  if (activation & 0x01) == 0 {
    return Err(ite_experimental_non_component_failure(
      profile,
      "Environment Controller logical device is inactive",
    ));
  }

  let base_high = client
    .superio_inb(HM_BASE_HIGH_REGISTER)
    .map_err(|reason| {
      ite_experimental_failure(profile, format!("CR60 read failed: {reason}"))
    })?;
  let base_low = client.superio_inb(HM_BASE_LOW_REGISTER).map_err(|reason| {
    ite_experimental_failure(profile, format!("CR61 read failed: {reason}"))
  })?;
  let (ec_base, valid_base) =
    derive_ite_ec_base(profile.ec_base_rule, base_high, base_low);
  if !valid_base {
    return Err(ite_experimental_non_component_failure(
      profile,
      format!(
        "invalid Environment Controller base from CR60/61=0x{base_high:02X}/0x{base_low:02X} (derived 0x{ec_base:04X})"
      ),
    ));
  }

  // The revision variant is read only after the active-base checks and before
  // the routing and BAR reads, while the EC logical device is selected. An
  // unreadable CR22 keeps the chip row.
  if let Some(variant) = profile.revision_variant
    && slot == variant.slot
    && client
      .superio_inb(ITE_REVISION_REGISTER)
      .is_ok_and(|revision| revision & 0x0F == variant.revision)
  {
    profile = variant.profile;
  }

  let mut fan_routes = [profile.fan1_routed, false, false];
  if !profile.fan_registers.is_empty() {
    if !profile.routes_in_gpio_ldn || select_ldn(ITE_GPIO_LDN).is_ok() {
      // Only the routes of channels the profile reads.
      let routed_channels = &mut fan_routes[1..profile.fan_registers.len()];
      for (route, (register, input_bit)) in
        routed_channels.iter_mut().zip(ITE_FAN_ROUTE_REGISTERS)
      {
        *route = client
          .superio_inb(register)
          .is_ok_and(|value| value & input_bit == 0);
      }
    }
    if profile.routes_in_gpio_ldn {
      // BAR discovery scans LDNs. Restore the EC selection before that scan
      // and do not rely on the selected LDN after it.
      select_ec()?;
    }
  }
  client.find_lpc_bars().map_err(|reason| {
    ite_experimental_failure(profile, format!("LpcIO BAR discovery failed: {reason}"))
  })?;

  Ok(Some(DetectedIteSlot {
    slot,
    ec_base,
    profile,
    fan_routes,
    diagnostic_revision,
  }))
}

fn enter_nuvoton(client: &impl LpcIoOps, index_port: u16) -> Result<(), String> {
  client.pio_outb(index_port, 0x87)?;
  client.pio_outb(index_port, 0x87)
}

fn exit_nuvoton(client: &impl LpcIoOps, index_port: u16) -> Result<(), String> {
  client.pio_outb(index_port, 0xAA)
}

fn enter_ite(client: &impl LpcIoOps, slot: u8, index_port: u16) -> Result<(), String> {
  let final_key = match slot {
    0 => 0x55,
    1 => 0xAA,
    _ => return Err(format!("unsupported Super I/O LpcIO slot {slot}")),
  };

  for value in [0x87, 0x01, 0x55, final_key] {
    client.pio_outb(index_port, value)?;
  }
  Ok(())
}

fn exit_ite(client: &impl LpcIoOps) -> Result<(), String> {
  client.superio_outb(0x02, 0x02)
}

fn read_ite_ec_byte(
  client: &impl LpcIoOps,
  ec_base: u16,
  register: u8,
) -> Result<u8, String> {
  let index_port = ec_base
    .checked_add(ITE_EC_INDEX_OFFSET)
    .ok_or_else(|| format!("ITE EC index port overflows base 0x{ec_base:04X}"))?;
  let data_port = ec_base
    .checked_add(ITE_EC_DATA_OFFSET)
    .ok_or_else(|| format!("ITE EC data port overflows base 0x{ec_base:04X}"))?;
  client.pio_outb(index_port, register)?;
  client.pio_inb(data_port)
}

fn is_valid_hm_base(base: u16) -> bool {
  base != 0x0000 && base != 0xFFFF && base <= u16::MAX - HM_DATA_OFFSET
}

fn is_valid_nuvoton_hm_base(check: NuvotonHmBaseCheck, base: u16) -> bool {
  is_valid_hm_base(base)
    && match check {
      NuvotonHmBaseCheck::Standard => true,
      NuvotonHmBaseCheck::Nct6701dUsableBase => is_nct6701d_usable_hm_base(base),
    }
}

/// The EC base a profile's rule derives from CR60/61, and whether it is valid.
fn derive_ite_ec_base(rule: IteEcBaseRule, base_high: u8, base_low: u8) -> (u16, bool) {
  let raw_base = u16::from_be_bytes([base_high, base_low]);
  match rule {
    IteEcBaseRule::Modern => (
      raw_base,
      (0x0100..=0x0FF0).contains(&raw_base) && raw_base & 0x07 == 0 && raw_base != 0x0CF8,
    ),
    IteEcBaseRule::Legacy => {
      let ec_base = raw_base & 0x0FF8;
      (ec_base, is_valid_ite_ec_base(base_high, base_low, ec_base))
    }
  }
}

fn is_valid_ite_ec_base(base_high: u8, base_low: u8, ec_base: u16) -> bool {
  (base_high & 0xF0) == 0
    && (base_low & 0x07) == 0
    && (base_high, base_low) != (0xFF, 0xFF)
    && ec_base != 0x0000
    && ec_base != ITE_ABSENT_EC_BASE
    && ec_base.checked_add(ITE_EC_DATA_OFFSET).is_some()
}

fn ite_experimental_failure(
  profile: &IteEcProfile,
  reason: impl Into<String>,
) -> MotherboardSensorError {
  ChipFailure::ite(profile, reason).into()
}

fn ite_experimental_non_component_failure(
  profile: &IteEcProfile,
  reason: impl Into<String>,
) -> MotherboardSensorError {
  ChipFailure::ite(profile, reason).hardware_state().into()
}

#[cfg(test)]
mod tests {
  use std::cell::{Cell, RefCell};
  use std::collections::VecDeque;
  use std::rc::Rc;

  use super::super::ite::{
    IT8716F_D, IT8718F, IT8728F, IT8728F_DX_EX, IT8772E_FX, ITE_EC_FAN_MODE_REGISTER,
  };
  use super::rediscovery::test_support::{BusEvent, TestBackend};
  use super::*;

  struct FakeLpcIo {
    chip_id_high: Cell<u8>,
    chip_id_low: Cell<u8>,
    activation: Cell<u8>,
    selected_slot_calls: Cell<u32>,
    find_bars_calls: Cell<u32>,
    hm_bars_authorized: Cell<bool>,
    selected_hm_register: Cell<Option<u8>>,
    selected_hm_bank: Cell<u8>,
    selected_ldn: Cell<Option<u8>>,
    hm_base_high_read: Cell<bool>,
    hm_base_low_read: Cell<bool>,
    read_registers: RefCell<Vec<u8>>,
    hm_io_space_lock: Cell<u8>,
    hm_base: Cell<(u8, u8)>,
    temperature_override: Cell<Option<(u8, u8)>>,
    /// A bank 4 register whose data read fails (after the index write).
    failed_hm_register: Cell<Option<u8>>,
    fail_config_entry: Cell<bool>,
    fail_config_exit: Cell<bool>,
    superio_reads: RefCell<Vec<u8>>,
    superio_writes: RefCell<Vec<(u8, u8)>>,
  }

  impl FakeLpcIo {
    fn new() -> Self {
      Self {
        chip_id_high: Cell::new(0xD8),
        chip_id_low: Cell::new(0x02),
        activation: Cell::new(0x09),
        selected_slot_calls: Cell::new(0),
        find_bars_calls: Cell::new(0),
        hm_bars_authorized: Cell::new(false),
        selected_hm_register: Cell::new(None),
        selected_hm_bank: Cell::new(0),
        selected_ldn: Cell::new(None),
        hm_base_high_read: Cell::new(false),
        hm_base_low_read: Cell::new(false),
        read_registers: RefCell::new(Vec::new()),
        hm_io_space_lock: Cell::new(0x00),
        hm_base: Cell::new((0x02, 0x90)),
        temperature_override: Cell::new(None),
        failed_hm_register: Cell::new(None),
        fail_config_entry: Cell::new(false),
        fail_config_exit: Cell::new(false),
        superio_reads: RefCell::new(Vec::new()),
        superio_writes: RefCell::new(Vec::new()),
      }
    }

    fn with_authorized_hm_bars() -> Self {
      let client = Self::new();
      client.hm_bars_authorized.set(true);
      client.selected_ldn.set(Some(NUVOTON_HARDWARE_MONITOR_LDN));
      client.hm_base_high_read.set(true);
      client.hm_base_low_read.set(true);
      client
    }

    fn with_chip_id(chip_id: u16) -> Self {
      let client = Self::new();
      client.chip_id_high.set((chip_id >> 8) as u8);
      client.chip_id_low.set(chip_id as u8);
      client
    }

    fn require_hm_bars(&self) -> Result<(), String> {
      if self.hm_bars_authorized.get() {
        Ok(())
      } else {
        Err("hm ports are not authorized".to_string())
      }
    }

    fn read_value_for(&self, register: u8) -> u8 {
      if let Some((overridden, raw)) = self.temperature_override.get()
        && overridden == register
      {
        return raw;
      }
      match register {
        0x90..=0x96 => 32,
        0xC0 | 0xC2 | 0xC4 | 0xC6 | 0xC8 | 0xCA | 0xCE => 0x03,
        0xC1 | 0xC3 | 0xC5 | 0xC7 | 0xC9 | 0xCB | 0xCF => 0x20,
        _ => 0,
      }
    }
  }

  impl LpcIoOps for FakeLpcIo {
    fn select_lpc_slot(&self, _slot: u64) -> Result<(), String> {
      self
        .selected_slot_calls
        .set(self.selected_slot_calls.get() + 1);
      self.hm_bars_authorized.set(false);
      Ok(())
    }

    fn find_lpc_bars(&self) -> Result<(), String> {
      self.find_bars_calls.set(self.find_bars_calls.get() + 1);
      if self.selected_ldn.get() != Some(NUVOTON_HARDWARE_MONITOR_LDN) {
        return Err("find_lpc_bars called before LDN B selection".to_string());
      }
      if !self.hm_base_high_read.get() || !self.hm_base_low_read.get() {
        return Err("find_lpc_bars called before HM base discovery".to_string());
      }
      self.hm_bars_authorized.set(true);
      Ok(())
    }

    fn pio_inb(&self, port: u16) -> Result<u8, String> {
      if port != 0x0296 {
        return Err(format!("unexpected HM data port 0x{port:04X}"));
      }

      self.require_hm_bars()?;
      if self.selected_hm_bank.get() != NUVOTON_BANK_4 {
        return Err("bank 4 is not selected".to_string());
      }

      let register = self
        .selected_hm_register
        .get()
        .ok_or_else(|| "HM index register was not selected".to_string())?;
      self.read_registers.borrow_mut().push(register);
      if self.failed_hm_register.get() == Some(register) {
        return Err(format!("simulated HM register 0x{register:02X} failure"));
      }
      Ok(self.read_value_for(register))
    }

    fn pio_outb(&self, port: u16, value: u8) -> Result<(), String> {
      match port {
        0x0295 => {
          self.require_hm_bars()?;
          self.selected_hm_register.set(Some(value));
          Ok(())
        }
        0x0296 => {
          self.require_hm_bars()?;
          if self.selected_hm_register.get() == Some(HM_BANK_SELECT_REGISTER) {
            self.selected_hm_bank.set(value);
          }
          Ok(())
        }
        _ if value == 0xAA && self.fail_config_exit.get() => {
          Err("simulated Nuvoton config exit failure".to_string())
        }
        _ if value == 0x87 && self.fail_config_entry.get() => {
          Err("simulated Nuvoton config entry failure".to_string())
        }
        _ => Ok(()),
      }
    }

    fn superio_inb(&self, register: u8) -> Result<u8, String> {
      self.superio_reads.borrow_mut().push(register);
      match register {
        CHIP_ID_HIGH_REGISTER => Ok(self.chip_id_high.get()),
        CHIP_ID_LOW_REGISTER => Ok(self.chip_id_low.get()),
        NUVOTON_HM_IO_SPACE_LOCK_REGISTER => Ok(self.hm_io_space_lock.get()),
        LDN_ACTIVATION_REGISTER => {
          if self.selected_ldn.get() == Some(NUVOTON_HARDWARE_MONITOR_LDN) {
            Ok(self.activation.get())
          } else {
            Ok(0x00)
          }
        }
        HM_BASE_HIGH_REGISTER => {
          self.hm_base_high_read.set(true);
          Ok(self.hm_base.get().0)
        }
        HM_BASE_LOW_REGISTER => {
          self.hm_base_low_read.set(true);
          Ok(self.hm_base.get().1)
        }
        _ => Ok(0),
      }
    }

    fn superio_outb(&self, register: u8, value: u8) -> Result<(), String> {
      self.superio_writes.borrow_mut().push((register, value));
      if register == LOGICAL_DEVICE_SELECT_REGISTER {
        self.selected_ldn.set(Some(value));
      }
      Ok(())
    }
  }

  const D802_CHIP_ID: u16 = 0xD802;
  const D421_CHIP_ID: u16 = 0xD421;
  const D421_FAILURE_PREFIX: &str =
    "Experimental NCT6796D/NCT6796D-E motherboard sensor path failed";
  const SIX_PAIR_READS: [u8; 18] = [
    0x90, 0x91, 0x92, 0x93, 0x94, 0x95, 0xC0, 0xC1, 0xC2, 0xC3, 0xC4, 0xC5, 0xC6, 0xC7,
    0xC8, 0xC9, 0xCA, 0xCB,
  ];
  const SEVEN_PAIR_READS: [u8; 20] = [
    0x90, 0x91, 0x92, 0x93, 0x94, 0x95, 0xC0, 0xC1, 0xC2, 0xC3, 0xC4, 0xC5, 0xC6, 0xC7,
    0xC8, 0xC9, 0xCA, 0xCB, 0xCE, 0xCF,
  ];
  const SEVEN_TEMPERATURE_SEVEN_PAIR_READS: [u8; 21] = [
    0x90, 0x91, 0x92, 0x93, 0x94, 0x95, 0x96, 0xC0, 0xC1, 0xC2, 0xC3, 0xC4, 0xC5, 0xC6,
    0xC7, 0xC8, 0xC9, 0xCA, 0xCB, 0xCE, 0xCF,
  ];
  /// `0xD802`: the Verified set first, then the Experimental sub-scope
  /// registers `0xCE`/`0xCF` and `0x96`.
  const D802_READS: [u8; 21] = [
    0x90, 0x91, 0x92, 0x93, 0x94, 0x95, 0xC0, 0xC1, 0xC2, 0xC3, 0xC4, 0xC5, 0xC6, 0xC7,
    0xC8, 0xC9, 0xCA, 0xCB, 0xCE, 0xCF, 0x96,
  ];
  const SIX_TEMPERATURE_NAMES: [&str; 6] = [
    "SYSTIN", "CPUTIN", "AUXTIN0", "AUXTIN1", "AUXTIN2", "AUXTIN3",
  ];
  const SEVEN_FAN_NAMES: [&str; 7] = [
    "Fan 1", "Fan 2", "Fan 3", "Fan 4", "Fan 5", "Fan 6", "Fan 7",
  ];

  fn d802_profile() -> &'static NuvotonHmProfile {
    nuvoton_hm_profile(D802_CHIP_ID).unwrap()
  }

  fn authorized_active(
    profile: &'static NuvotonHmProfile,
  ) -> ActiveNuvotonMotherboardSensors<FakeLpcIo> {
    ActiveNuvotonMotherboardSensors::new(
      FakeLpcIo::with_authorized_hm_bars(),
      DetectedSlot {
        slot: 0,
        hm_base: 0x0290,
        profile,
      },
    )
  }

  /// Discover slot 0 with `client` and hand the client to an active path.
  fn discovered_active(client: FakeLpcIo) -> ActiveNuvotonMotherboardSensors<FakeLpcIo> {
    let detected = ActiveNuvotonMotherboardSensors::discover_slot(&client, 0)
      .unwrap()
      .unwrap();
    ActiveNuvotonMotherboardSensors::new(client, detected)
  }

  fn temperature_names(sample: &MotherboardSensorSample) -> Vec<&str> {
    sample
      .temperatures
      .iter()
      .map(|temperature| temperature.name.as_str())
      .collect()
  }

  fn fan_names(sample: &MotherboardSensorSample) -> Vec<&str> {
    sample
      .fan_speeds
      .iter()
      .map(|fan| fan.name.as_str())
      .collect()
  }

  struct FakeIteLpcIo {
    chip_id_high: Cell<u8>,
    chip_id_low: Cell<u8>,
    activation: Cell<u8>,
    base_high: Cell<u8>,
    base_low: Cell<u8>,
    revision: Cell<Option<u8>>,
    routing: Cell<[Option<u8>; 2]>,
    ec_configuration: Cell<u8>,
    ec_vendor: Cell<u8>,
    channel_configuration: Cell<u8>,
    temperature_values: Cell<[u8; 3]>,
    /// A `(register, value)` returned by the second read of one temperature.
    second_temperature_read: Cell<Option<(u8, u8)>>,
    /// EC 0x06 values in read order; `None` fails that read. Bank 0 once the
    /// queue is empty.
    bank_reads: RefCell<VecDeque<Option<u8>>>,
    fan_enable: Cell<u8>,
    fan_mode: Cell<u8>,
    fan_counts: Cell<[[u16; 2]; 3]>,
    failed_ec_register: Cell<Option<u8>>,
    fail_ite_entry: Cell<bool>,
    fail_config_exit: Cell<bool>,
    fail_gpio_selection: Cell<bool>,
    fail_ec_reselection: Cell<bool>,
    fail_find_bars: Cell<bool>,
    selected_slot_calls: Cell<u32>,
    find_bars_calls: Cell<u32>,
    config_exit_calls: Cell<u32>,
    deny_ec_bars: Cell<bool>,
    ec_bars_authorized: Cell<bool>,
    selected_ldn: Cell<Option<u8>>,
    base_high_read: Cell<bool>,
    base_low_read: Cell<bool>,
    selected_ec_register: Cell<Option<u8>>,
    read_registers: RefCell<Vec<u8>>,
    config_reads: RefCell<Vec<(Option<u8>, u8)>>,
    config_writes: RefCell<Vec<(u8, u8)>>,
    config_port_writes: RefCell<Vec<(u16, u8)>>,
  }

  impl FakeIteLpcIo {
    fn new() -> Self {
      Self {
        chip_id_high: Cell::new(0x87),
        chip_id_low: Cell::new(0x28),
        activation: Cell::new(0x01),
        base_high: Cell::new(0x02),
        base_low: Cell::new(0x90),
        revision: Cell::new(Some(0x01)),
        routing: Cell::new([Some(0), Some(0)]),
        ec_configuration: Cell::new(0x01),
        ec_vendor: Cell::new(0x90),
        channel_configuration: Cell::new(0b0010_1000),
        temperature_values: Cell::new([25, 30, 35]),
        second_temperature_read: Cell::new(None),
        bank_reads: RefCell::new(VecDeque::new()),
        fan_enable: Cell::new(0x70),
        fan_mode: Cell::new(0x07),
        fan_counts: Cell::new([[450; 2], [675; 2], [1_350; 2]]),
        failed_ec_register: Cell::new(None),
        fail_ite_entry: Cell::new(false),
        fail_config_exit: Cell::new(false),
        fail_gpio_selection: Cell::new(false),
        fail_ec_reselection: Cell::new(false),
        fail_find_bars: Cell::new(false),
        selected_slot_calls: Cell::new(0),
        find_bars_calls: Cell::new(0),
        config_exit_calls: Cell::new(0),
        deny_ec_bars: Cell::new(false),
        ec_bars_authorized: Cell::new(false),
        selected_ldn: Cell::new(None),
        base_high_read: Cell::new(false),
        base_low_read: Cell::new(false),
        selected_ec_register: Cell::new(None),
        read_registers: RefCell::new(Vec::new()),
        config_reads: RefCell::new(Vec::new()),
        config_writes: RefCell::new(Vec::new()),
        config_port_writes: RefCell::new(Vec::new()),
      }
    }

    fn with_chip_id(chip_id: u16) -> Self {
      let client = Self::new();
      let [high, low] = chip_id.to_be_bytes();
      client.chip_id_high.set(high);
      client.chip_id_low.set(low);
      client
    }

    /// The S12 best-evidenced member state: slot-0 `0x8728`, CR22 `0x01`, raw
    /// base `0x0A/0x30`, FAN1-2 enabled and FAN2 routed to its tachometer.
    /// Synthetic counts `0x01C2` and `0x0384`.
    /// IT8728 with the AX-CX revision code, which has no qualified fan row.
    fn for_it8728_temperatures_only() -> Self {
      let client = Self::new();
      client.revision.set(Some(0x00));
      client
    }

    fn for_it8728f_dx_ex() -> Self {
      let client = Self::new();
      client.base_high.set(0x0A);
      client.base_low.set(0x30);
      client.fan_enable.set(0x30);
      client.fan_counts.set([[0x01C2; 2], [0x0384; 2], [0; 2]]);
      client
    }

    fn for_it8772e_fx() -> Self {
      let client = Self::with_chip_id(0x8772);
      client.base_high.set(0x07);
      client.base_low.set(0);
      client.revision.set(Some(0x02));
      client.ec_configuration.set(0x11);
      client.fan_enable.set(0x60);
      client.fan_counts.set([[675; 2], [450; 2], [900; 2]]);
      client
    }

    /// Synthetic fixture built from the S19 IT8686E bytes: base `0x0A40`,
    /// `CR22=0x02`, EC `0x00=0x19`, `0x13=0x77`, bank 0 at both checks.
    fn for_banked_modern(chip_id: u16) -> Self {
      let client = Self::with_chip_id(chip_id);
      client.base_high.set(0x0A);
      client.base_low.set(0x40);
      client.revision.set(Some(0x02));
      client.ec_configuration.set(0x19);
      client.fan_enable.set(0x77);
      client
        .fan_counts
        .set([[0x04AB; 2], [0x04CB; 2], [0x0892; 2]]);
      client.temperature_values.set([0x27, 0x31, 0x35]);
      client
    }

    /// `superio-ite-primary-lpc-expansion.md` rev 8, "Synthetic cases for
    /// implementation review", first IT8718F row: slot-0 `0x8718`,
    /// `CR22=0x05`, `CR27=CR29=0x00`, active LDN `0x04`, raw base `0x02/0x90`,
    /// vendor byte `0x90`, EC `0x00=0x11`, `0x13=0x70`, `0x0C=0x07`, FAN1-3
    /// pairs `0xC2/0x01`, `0x84/0x03` and `0xFF/0xFF`, each read twice.
    fn for_it8718f() -> Self {
      let client = Self::with_chip_id(0x8718);
      client.revision.set(Some(0x05));
      client.routing.set([Some(0x00), Some(0x00)]);
      client.ec_configuration.set(0x11);
      client.fan_enable.set(0x70);
      client.fan_mode.set(0x07);
      client
        .fan_counts
        .set([[0x01C2; 2], [0x0384; 2], [0xFFFF; 2]]);
      client
    }

    fn chip_id(&self) -> u16 {
      u16::from_be_bytes([self.chip_id_high.get(), self.chip_id_low.get()])
    }

    fn is_banked_modern(&self) -> bool {
      matches!(self.chip_id(), 0x8686 | 0x8688 | 0x8689)
    }

    fn ec_base(&self) -> u16 {
      u16::from_be_bytes([self.base_high.get(), self.base_low.get()])
    }

    fn require_ec_bars(&self) -> Result<(), String> {
      if self.ec_bars_authorized.get() {
        Ok(())
      } else {
        Err("EC ports are not authorized".to_string())
      }
    }
  }

  impl LpcIoOps for FakeIteLpcIo {
    fn select_lpc_slot(&self, _slot: u64) -> Result<(), String> {
      self
        .selected_slot_calls
        .set(self.selected_slot_calls.get() + 1);
      self.ec_bars_authorized.set(false);
      Ok(())
    }

    fn find_lpc_bars(&self) -> Result<(), String> {
      self.find_bars_calls.set(self.find_bars_calls.get() + 1);
      if self.fail_find_bars.get() {
        return Err("simulated LPC BAR discovery failure".to_string());
      }
      if self.selected_ldn.get() != Some(ITE_ENVIRONMENT_CONTROLLER_LDN) {
        return Err("find_lpc_bars called before ITE LDN 4 selection".to_string());
      }
      if !self.base_high_read.get() || !self.base_low_read.get() {
        return Err("find_lpc_bars called before EC base discovery".to_string());
      }
      self.ec_bars_authorized.set(!self.deny_ec_bars.get());
      self.selected_ldn.set(None);
      Ok(())
    }

    fn pio_inb(&self, port: u16) -> Result<u8, String> {
      if port != self.ec_base().wrapping_add(6) {
        return Err(format!("unexpected EC data port 0x{port:04X}"));
      }
      self.require_ec_bars()?;
      if self.config_exit_calls.get() == 0 {
        return Err("EC read attempted before ITE config exit".to_string());
      }

      let register = self
        .selected_ec_register
        .get()
        .ok_or_else(|| "EC index register was not selected".to_string())?;
      let mut reads = self.read_registers.borrow_mut();
      let prior_reads = reads.iter().filter(|&&read| read == register).count();
      reads.push(register);
      if self.failed_ec_register.get() == Some(register) {
        return Err(format!("simulated EC register 0x{register:02X} failure"));
      }

      match register {
        ITE_EC_CONFIGURATION_REGISTER => Ok(self.ec_configuration.get()),
        ITE_EC_CHANNEL_ENABLE_REGISTER => Ok(self.channel_configuration.get()),
        ITE_EC_VENDOR_REGISTER => Ok(self.ec_vendor.get()),
        ITE_EC_FAN_ENABLE_REGISTER => Ok(self.fan_enable.get()),
        ITE_EC_FAN_MODE_REGISTER => Ok(self.fan_mode.get()),
        0x0D..=0x0F => {
          let count = self.fan_counts.get()[(register - 0x0D) as usize][prior_reads % 2];
          Ok(count.to_le_bytes()[0])
        }
        0x18..=0x1A => {
          let count = self.fan_counts.get()[(register - 0x18) as usize][prior_reads % 2];
          Ok(count.to_le_bytes()[1])
        }
        ITE_EC_BANK_REGISTER => self
          .bank_reads
          .borrow_mut()
          .pop_front()
          .unwrap_or(Some(0))
          .ok_or_else(|| "simulated EC bank read failure".to_string()),
        0x29..=0x2B => match self.second_temperature_read.get() {
          Some((repeated, value)) if repeated == register && prior_reads % 2 == 1 => {
            Ok(value)
          }
          _ => Ok(self.temperature_values.get()[(register - 0x29) as usize]),
        },
        _ => Err(format!("unexpected EC register 0x{register:02X}")),
      }
    }

    fn pio_outb(&self, port: u16, value: u8) -> Result<(), String> {
      match port {
        port if port == self.ec_base().wrapping_add(5) => {
          self.require_ec_bars()?;
          assert!(self.config_exit_calls.get() > 0 && !self.fail_config_exit.get());
          assert!(!(0x01..=0x03).contains(&value), "read-to-clear EC status");
          // The banked modern allow-list excludes EC 0x0C, 0x51 and every
          // index at or above 0x80.
          assert!(
            !self.is_banked_modern()
              || matches!(
                value,
                0x00 | 0x06 | 0x0D..=0x0F | 0x13 | 0x18..=0x1A | 0x29..=0x2B | 0x58
              ),
            "banked modern EC index 0x{value:02X} is outside the allow-list"
          );
          // The IT8718F allow-list: EC 0x00, 0x13, 0x0C, the FAN1-3 count
          // bytes and the discovery vendor byte. Nothing at or above 0x80.
          assert!(
            self.chip_id() != 0x8718
              || matches!(value, 0x00 | 0x0C | 0x0D..=0x0F | 0x13 | 0x18..=0x1A | 0x58),
            "IT8718F EC index 0x{value:02X} is outside the allow-list"
          );
          self.selected_ec_register.set(Some(value));
          Ok(())
        }
        0x002E | 0x004E => {
          self.config_port_writes.borrow_mut().push((port, value));
          if value == 0x01 && self.fail_ite_entry.get() {
            return Err("simulated ITE config entry failure".to_string());
          }
          Ok(())
        }
        _ => panic!("unexpected ITE write to port 0x{port:04X}"),
      }
    }

    fn superio_inb(&self, register: u8) -> Result<u8, String> {
      self
        .config_reads
        .borrow_mut()
        .push((self.selected_ldn.get(), register));
      match register {
        CHIP_ID_HIGH_REGISTER => Ok(self.chip_id_high.get()),
        CHIP_ID_LOW_REGISTER => Ok(self.chip_id_low.get()),
        ITE_REVISION_REGISTER => self
          .revision
          .get()
          .ok_or_else(|| "unreadable CR22".to_string()),
        ITE_FAN2_ROUTING_REGISTER => {
          self.routing.get()[0].ok_or_else(|| "unreadable CR29".to_string())
        }
        ITE_FAN3_ROUTING_REGISTER => {
          self.routing.get()[1].ok_or_else(|| "unreadable CR27".to_string())
        }
        LDN_ACTIVATION_REGISTER => Ok(self.activation.get()),
        HM_BASE_HIGH_REGISTER => {
          self.base_high_read.set(true);
          Ok(self.base_high.get())
        }
        HM_BASE_LOW_REGISTER => {
          self.base_low_read.set(true);
          Ok(self.base_low.get())
        }
        _ => panic!("unexpected ITE configuration read at 0x{register:02X}"),
      }
    }

    fn superio_outb(&self, register: u8, value: u8) -> Result<(), String> {
      self.config_writes.borrow_mut().push((register, value));
      match (register, value) {
        (LOGICAL_DEVICE_SELECT_REGISTER, ITE_GPIO_LDN)
          if self.fail_gpio_selection.get() =>
        {
          return Err("simulated GPIO LDN selection failure".to_string());
        }
        (LOGICAL_DEVICE_SELECT_REGISTER, ITE_ENVIRONMENT_CONTROLLER_LDN)
          if self.selected_ldn.get() == Some(ITE_GPIO_LDN)
            && self.fail_ec_reselection.get() =>
        {
          return Err("simulated EC LDN reselection failure".to_string());
        }
        (
          LOGICAL_DEVICE_SELECT_REGISTER,
          ITE_ENVIRONMENT_CONTROLLER_LDN | ITE_GPIO_LDN,
        ) => {
          self.selected_ldn.set(Some(value));
        }
        (0x02, 0x02) => {
          self.config_exit_calls.set(self.config_exit_calls.get() + 1);
          if self.fail_config_exit.get() {
            return Err("simulated ITE config exit failure".to_string());
          }
        }
        _ => panic!("unexpected ITE configuration write 0x{register:02X}=0x{value:02X}"),
      }
      Ok(())
    }
  }

  #[test]
  fn discover_slot_authorizes_hm_bars_after_base_discovery() {
    let client = FakeLpcIo::new();

    let detected = ActiveNuvotonMotherboardSensors::discover_slot(&client, 0)
      .unwrap()
      .unwrap();

    assert_eq!(detected.slot, 0);
    assert_eq!(detected.hm_base, 0x0290);
    assert_eq!(client.selected_slot_calls.get(), 1);
    assert_eq!(client.find_bars_calls.get(), 1);
    assert!(client.hm_bars_authorized.get());
  }

  #[test]
  fn discover_slot_accepts_exact_d421_id() {
    let client = FakeLpcIo::with_chip_id(D421_CHIP_ID);

    let detected = ActiveNuvotonMotherboardSensors::discover_slot(&client, 0)
      .unwrap()
      .unwrap();

    assert_eq!(detected.profile.chip_label, "NCT6796D/NCT6796D-E");
    assert_eq!(detected.profile.source_label, "Nuvoton / Super I/O");
    assert!(detected.profile.is_experimental());
    assert!(client.hm_bars_authorized.get());
  }

  #[test]
  fn discover_slot_rejects_an_id_outside_every_range() {
    for raw_id in [0xC568, 0xC56F, 0xC7FF, 0xD41F, 0xD430, 0xD808] {
      let client = FakeLpcIo::with_chip_id(raw_id);

      let detected = ActiveNuvotonMotherboardSensors::discover_slot(&client, 0).unwrap();

      assert!(detected.is_none(), "0x{raw_id:04X}");
      assert_eq!(client.find_bars_calls.get(), 0);
      assert_eq!(client.selected_ldn.get(), None);
      assert_eq!(
        client.superio_reads.borrow().as_slice(),
        &[CHIP_ID_HIGH_REGISTER, CHIP_ID_LOW_REGISTER]
      );
    }
  }

  #[test]
  fn d421_failure_is_identified_as_experimental() {
    let client = FakeLpcIo::with_chip_id(D421_CHIP_ID);
    client.activation.set(0x00);

    let error = ActiveNuvotonMotherboardSensors::discover_slot(&client, 0)
      .unwrap_err()
      .to_string();

    assert!(error.starts_with(D421_FAILURE_PREFIX));
    assert!(error.contains("logical device is inactive"));
  }

  #[test]
  fn d802_failure_keeps_the_plain_verified_reason() {
    let client = FakeLpcIo::new();
    client.activation.set(0x00);

    let error = ActiveNuvotonMotherboardSensors::discover_slot(&client, 0)
      .unwrap_err()
      .to_string();

    assert_eq!(error, "Nuvoton hardware monitor logical device is inactive");
  }

  #[test]
  fn d421_uses_the_scoped_bank4_temperature_and_seven_pair_direct_rpm_path() {
    let active = discovered_active(FakeLpcIo::with_chip_id(D421_CHIP_ID));

    let sample = active.sample_unlocked().unwrap();

    assert_eq!(sample.temperatures[0].temperature, 32.0);
    assert_eq!(sample.fan_speeds[0].rpm, Some(0x0320));
    assert_eq!(sample.temperatures[0].source, "Nuvoton / Super I/O");
    assert_eq!(sample.fan_speeds[0].source, "Nuvoton / Super I/O");
    assert!(!sample.temperatures[0].source.contains("Experimental"));
    assert!(!sample.fan_speeds[0].source.contains("Experimental"));
    assert_eq!(temperature_names(&sample), SIX_TEMPERATURE_NAMES);
    assert_eq!(fan_names(&sample), SEVEN_FAN_NAMES);
    assert_eq!(
      active.client.read_registers.borrow().as_slice(),
      &SEVEN_PAIR_READS
    );
  }

  #[test]
  fn d421_seventh_pair_failure_aborts_the_sample_as_experimental() {
    // Outside 0xD802 the seventh pair is part of the row's own set.
    let client = FakeLpcIo::with_chip_id(D421_CHIP_ID);
    client.failed_hm_register.set(Some(0xCE));
    let active = discovered_active(client);

    let error = active.sample_unlocked().unwrap_err().to_string();

    assert!(error.starts_with(D421_FAILURE_PREFIX), "{error}");
    assert!(error.contains("0xCE"));
  }

  #[test]
  fn d802_discovery_skips_the_lock_gate() {
    let client = FakeLpcIo::with_chip_id(D802_CHIP_ID);
    // A set lock bit must not matter for the Verified row without the gate.
    client.hm_io_space_lock.set(0x10);

    let detected = ActiveNuvotonMotherboardSensors::discover_slot(&client, 0)
      .unwrap()
      .unwrap();

    assert_eq!(detected.hm_base, 0x0290);
    assert!(
      !client
        .superio_reads
        .borrow()
        .contains(&NUVOTON_HM_IO_SPACE_LOCK_REGISTER)
    );
  }

  #[test]
  fn d421_discovery_reads_the_lock_gate_and_stops_when_locked() {
    // Revision 9: CR28 bit 4 gates 0xD421 on S1 p. 376; it is only read.
    let client = FakeLpcIo::with_chip_id(D421_CHIP_ID);
    let detected = ActiveNuvotonMotherboardSensors::discover_slot(&client, 0)
      .unwrap()
      .unwrap();
    assert_eq!(detected.hm_base, 0x0290);
    assert_eq!(
      &client.superio_reads.borrow()[..3],
      &[
        CHIP_ID_HIGH_REGISTER,
        CHIP_ID_LOW_REGISTER,
        NUVOTON_HM_IO_SPACE_LOCK_REGISTER
      ]
    );

    let locked = FakeLpcIo::with_chip_id(D421_CHIP_ID);
    locked.hm_io_space_lock.set(0x10);
    let failure = ActiveNuvotonMotherboardSensors::discover_slot(&locked, 0).unwrap_err();
    let error = failure.to_string();
    // An engaged lock is a hardware state, so no PawnIO guidance is implied.
    assert_eq!(
      error,
      format!(
        "{NUVOTON_EXPERIMENTAL_NON_COMPONENT_FAILURE_PREFIX} (NCT6796D/NCT6796D-E): \
         Nuvoton hardware-monitor I/O space is locked (CR28=0x10, bit 4 set)"
      )
    );
    assert!(!failure.is_eligible_for_rediscovery());
    assert_eq!(locked.selected_ldn.get(), None);
    assert!(locked.superio_writes.borrow().is_empty());
    assert_eq!(locked.find_bars_calls.get(), 0);
  }

  #[test]
  fn d421_sample_failure_is_identified_as_experimental() {
    let active = discovered_active(FakeLpcIo::with_chip_id(D421_CHIP_ID));
    active.client.hm_bars_authorized.set(false);

    let error = active.sample_unlocked().unwrap_err().to_string();

    assert!(error.starts_with(D421_FAILURE_PREFIX));
    assert!(error.contains("hm ports are not authorized"));
  }

  #[test]
  fn sample_preserves_discovered_hm_bar_authorization() {
    let active = authorized_active(d802_profile());

    let sample = active.sample_unlocked().unwrap();

    assert_eq!(active.client.selected_slot_calls.get(), 0);
    assert_eq!(sample.temperatures.len(), 7);
    assert_eq!(sample.fan_speeds.len(), 7);
    assert_eq!(sample.temperatures[0].source, "NCT6799D / Super I/O");
    assert_eq!(
      active.client.read_registers.borrow().as_slice(),
      &D802_READS
    );
  }

  #[test]
  fn d802_output_order_appends_rev8_inputs_after_the_rev7_inputs() {
    let active = authorized_active(d802_profile());

    let (sample, partial_failures) = active.collect_sample_unlocked().unwrap();

    assert_eq!(
      temperature_names(&sample),
      [
        "SYSTIN",
        "CPUTIN",
        "AUXTIN0",
        "AUXTIN1",
        "AUXTIN2",
        "AUXTIN3",
        "Temperature 7"
      ]
    );
    assert_eq!(fan_names(&sample), SEVEN_FAN_NAMES);
    // Sub-scope successes carry the ordinary source label (ADR 0011).
    assert_eq!(sample.temperatures[6].temperature, 32.0);
    assert_eq!(sample.temperatures[6].source, "NCT6799D / Super I/O");
    assert_eq!(sample.fan_speeds[6].rpm, Some(0x0320));
    assert_eq!(sample.fan_speeds[6].source, "NCT6799D / Super I/O");
    assert!(partial_failures.is_empty());
    assert_eq!(
      active.client.read_registers.borrow().as_slice(),
      &D802_READS
    );
  }

  #[test]
  fn d802_seventh_pair_failure_keeps_the_verified_values_and_reports_experimental() {
    let active = authorized_active(d802_profile());
    active.client.failed_hm_register.set(Some(0xCE));

    let (sample, partial_failures) = active.collect_sample_unlocked().unwrap();

    assert_eq!(temperature_names(&sample), SIX_TEMPERATURE_NAMES);
    assert_eq!(fan_names(&sample), &SEVEN_FAN_NAMES[..6]);
    assert_eq!(partial_failures.len(), 1);
    assert!(
      partial_failures[0]
        .starts_with("Experimental NCT6799D motherboard sensor path failed: "),
      "{}",
      partial_failures[0]
    );
    assert!(partial_failures[0].contains(NUVOTON_EXPERIMENTAL_SUB_SCOPE_FAILURE_CONTEXT));
    assert!(partial_failures[0].contains("Fan 7 read failed"));
    // Further sub-scope registers (0xCF, 0x96) are not read in this sample.
    assert_eq!(
      active.client.read_registers.borrow().as_slice(),
      &D802_READS[..19]
    );
  }

  #[test]
  fn d802_0x96_failure_keeps_fan_7_and_the_verified_values() {
    let active = authorized_active(d802_profile());
    active.client.failed_hm_register.set(Some(0x96));

    let (sample, partial_failures) = active.collect_sample_unlocked().unwrap();

    assert_eq!(temperature_names(&sample), SIX_TEMPERATURE_NAMES);
    assert_eq!(fan_names(&sample), SEVEN_FAN_NAMES);
    assert_eq!(partial_failures.len(), 1);
    assert!(partial_failures[0].contains("Temperature 7 read failed"));
    assert!(partial_failures[0].starts_with("Experimental NCT6799D"));
  }

  #[test]
  fn d802_verified_read_failure_still_fails_the_sample_with_a_plain_reason() {
    let active = authorized_active(d802_profile());
    active.client.failed_hm_register.set(Some(0xC0));

    let error = active.sample_unlocked().unwrap_err().to_string();

    assert_eq!(error, "simulated HM register 0xC0 failure");
  }

  #[test]
  fn d802_sample_logs_sub_scope_failures_once_and_still_returns_the_sample() {
    let mut active = authorized_active(d802_profile());
    active.client.failed_hm_register.set(Some(0xCE));

    let sample = active.sample_unlocked_logged(&Instant::now).unwrap();
    assert_eq!(sample.fan_speeds.len(), 6);
    assert!(active.partial_failure_logged);

    // A later clean sample resets the once-per-run logging state.
    active.client.failed_hm_register.set(None);
    let sample = active.sample_unlocked_logged(&Instant::now).unwrap();
    assert_eq!(sample.fan_speeds.len(), 7);
    assert!(!active.partial_failure_logged);
  }

  #[test]
  fn seven_temperature_rows_read_bank4_0x96_as_temperature_7() {
    for raw_id in [0xD429, 0xD42B, 0xD801] {
      let active = discovered_active(FakeLpcIo::with_chip_id(raw_id));

      let sample = active.sample_unlocked().unwrap();

      assert_eq!(sample.temperatures.len(), 7, "0x{raw_id:04X}");
      assert_eq!(sample.temperatures[6].name, "Temperature 7");
      assert_eq!(sample.temperatures[6].temperature, 32.0);
      assert_eq!(sample.temperatures[6].source, "Nuvoton / Super I/O");
      assert_eq!(fan_names(&sample), SEVEN_FAN_NAMES, "0x{raw_id:04X}");
      assert_eq!(sample.fan_speeds[6].rpm, Some(0x0320));
      assert_eq!(
        active.client.read_registers.borrow().as_slice(),
        &SEVEN_TEMPERATURE_SEVEN_PAIR_READS,
        "0x{raw_id:04X}"
      );
    }
  }

  #[test]
  fn seven_input_rows_without_0x96_read_six_temperatures_and_seven_pairs() {
    for raw_id in [0xD423, 0xD451, 0xD806] {
      let active = discovered_active(FakeLpcIo::with_chip_id(raw_id));

      let sample = active.sample_unlocked().unwrap();

      assert_eq!(
        temperature_names(&sample),
        SIX_TEMPERATURE_NAMES,
        "0x{raw_id:04X}"
      );
      assert_eq!(fan_names(&sample), SEVEN_FAN_NAMES, "0x{raw_id:04X}");
      assert!(!active.client.read_registers.borrow().contains(&0x96));
      assert_eq!(
        active.client.read_registers.borrow().as_slice(),
        &SEVEN_PAIR_READS,
        "0x{raw_id:04X}"
      );
    }
  }

  #[test]
  fn six_input_lead_only_rows_do_not_read_the_seventh_pair() {
    for raw_id in [0xC803, 0xC911, 0xC913, 0xD121, 0xD352] {
      let active = discovered_active(FakeLpcIo::with_chip_id(raw_id));

      let sample = active.sample_unlocked().unwrap();

      assert_eq!(sample.fan_speeds.len(), 6, "0x{raw_id:04X}");
      assert_eq!(
        active.client.read_registers.borrow().as_slice(),
        &SIX_PAIR_READS,
        "0x{raw_id:04X}"
      );
    }
  }

  #[test]
  fn nct6779d_range_reads_five_pairs_and_skips_the_lock_gate() {
    for raw_id in [0xC560, 0xC567] {
      let client = FakeLpcIo::with_chip_id(raw_id);
      client.hm_io_space_lock.set(0x10);
      let active = discovered_active(client);

      let sample = active.sample_unlocked().unwrap();

      assert_eq!(active.profile.chip_label, "NCT6779D");
      assert!(
        !active
          .client
          .superio_reads
          .borrow()
          .contains(&NUVOTON_HM_IO_SPACE_LOCK_REGISTER)
      );
      assert_eq!(sample.fan_speeds.len(), 5, "0x{raw_id:04X}");
      assert_eq!(
        active.client.read_registers.borrow().as_slice(),
        &SIX_PAIR_READS[..16],
        "0x{raw_id:04X}"
      );
    }
  }

  #[test]
  fn d42a_keeps_auxtin1_and_auxtin3_first_and_appends_the_rev8_temperatures() {
    let active = discovered_active(FakeLpcIo::with_chip_id(0xD42A));

    let sample = active.sample_unlocked().unwrap();

    assert_eq!(
      temperature_names(&sample),
      [
        "AUXTIN1",
        "AUXTIN3",
        "SYSTIN",
        "CPUTIN",
        "AUXTIN0",
        "AUXTIN2",
        "Temperature 7"
      ]
    );
    assert_eq!(fan_names(&sample), SEVEN_FAN_NAMES);
    assert_eq!(
      active.client.read_registers.borrow().as_slice(),
      &[
        0x93, 0x95, 0x90, 0x91, 0x92, 0x94, 0x96, 0xC0, 0xC1, 0xC2, 0xC3, 0xC4, 0xC5,
        0xC6, 0xC7, 0xC8, 0xC9, 0xCA, 0xCB, 0xCE, 0xCF
      ]
    );
  }

  #[test]
  fn unrecognized_versions_discover_with_the_family_label_and_lock_gate() {
    // (unnamed raw id, family label, fan count, temperature count)
    for (raw_id, label, fans, temperatures) in [
      (0xC800, "NCT6791D family (unrecognized version)", 6, 6),
      (0xC805, "NCT6791D family (unrecognized version)", 6, 6),
      (0xC912, "NCT6792D family (unrecognized version)", 6, 6),
      (0xD120, "NCT6793D family (unrecognized version)", 6, 6),
      (0xD350, "NCT6795D family (unrecognized version)", 6, 6),
      (0xD427, "NCT6796D family (unrecognized version)", 7, 6),
      (0xD42F, "NCT6798D family (unrecognized version)", 7, 7),
      (0xD450, "NCT6797D family (unrecognized version)", 7, 6),
      (0xD800, "NCT6799D family (unrecognized version)", 7, 6),
      (0xD807, "NCT6799D family (unrecognized version)", 7, 6),
    ] {
      let active = discovered_active(FakeLpcIo::with_chip_id(raw_id));

      let sample = active.sample_unlocked().unwrap();

      assert_eq!(active.profile.chip_label, label, "0x{raw_id:04X}");
      assert!(active.profile.is_experimental());
      assert!(
        active
          .client
          .superio_reads
          .borrow()
          .contains(&NUVOTON_HM_IO_SPACE_LOCK_REGISTER),
        "0x{raw_id:04X}"
      );
      assert_eq!(sample.fan_speeds.len(), fans, "0x{raw_id:04X}");
      assert_eq!(sample.temperatures.len(), temperatures, "0x{raw_id:04X}");
      assert_eq!(
        active.client.read_registers.borrow().contains(&0x96),
        temperatures == 7,
        "0x{raw_id:04X}"
      );
    }
  }

  #[test]
  fn unrecognized_version_lock_bit_stops_with_the_family_label() {
    let client = FakeLpcIo::with_chip_id(0xD422);
    client.hm_io_space_lock.set(0x10);

    let error = ActiveNuvotonMotherboardSensors::discover_slot(&client, 0)
      .unwrap_err()
      .to_string();

    assert!(
      error.starts_with(&format!(
        "{NUVOTON_EXPERIMENTAL_NON_COMPONENT_FAILURE_PREFIX} (NCT6796D family (unrecognized version)): "
      )),
      "{error}"
    );
    assert!(error.contains("CR28=0x10"));
    assert_eq!(client.selected_ldn.get(), None);
  }

  #[test]
  fn unrecognized_d800_versions_inherit_the_nct6701d_quirks() {
    for invalid in [0x00, 0xA0] {
      let client = FakeLpcIo::with_chip_id(0xD803);
      client.temperature_override.set(Some((0x90, invalid)));
      let active = discovered_active(client);

      let sample = active.sample_unlocked().unwrap();

      assert_eq!(
        temperature_names(&sample),
        &SIX_TEMPERATURE_NAMES[1..],
        "0x{invalid:02X}"
      );
    }

    let client = FakeLpcIo::with_chip_id(0xD803);
    client.hm_base.set((0x00, 0x90));
    let error = ActiveNuvotonMotherboardSensors::discover_slot(&client, 0)
      .unwrap_err()
      .to_string();
    assert!(
      error.contains("invalid Nuvoton hardware-monitor base"),
      "{error}"
    );
    assert!(!client.superio_reads.borrow().contains(&0x64));
  }

  #[test]
  fn implausible_temperature_bytes_are_unavailable_on_every_row() {
    // 0x7E (+126 C) and 0xC8 (-56 C) bound the rejected range; Verified
    // 0xD802 is filtered as well.
    for raw_id in [D802_CHIP_ID, D421_CHIP_ID, 0xD42B, 0xD800] {
      for raw in [0x7E, 0xC8, 0x80] {
        let client = FakeLpcIo::with_chip_id(raw_id);
        client.temperature_override.set(Some((0x91, raw)));
        let active = discovered_active(client);

        let (sample, partial_failures) = active.collect_sample_unlocked().unwrap();

        assert!(
          !temperature_names(&sample).contains(&"CPUTIN"),
          "0x{raw_id:04X} 0x{raw:02X}"
        );
        assert!(
          sample
            .temperatures
            .iter()
            .all(|temperature| temperature.temperature != 0.0
              && (-55.0..=125.0).contains(&temperature.temperature)),
          "0x{raw_id:04X} 0x{raw:02X}"
        );
        assert_eq!(sample.temperatures[0].name, "SYSTIN");
        assert_eq!(partial_failures.len(), 1, "0x{raw_id:04X} 0x{raw:02X}");
        assert!(partial_failures[0].contains("CPUTIN"));
        assert!(partial_failures[0].contains(&format!("0x{raw:02X}")));
        assert!(!partial_failures[0].contains("Experimental"));
      }
    }
  }

  #[test]
  fn plausibility_bounds_are_inclusive_on_the_verified_row() {
    for (raw, expected) in [(0x7D, 125.0), (0xC9, -55.0), (0x00, 0.0)] {
      let client = FakeLpcIo::new();
      client.temperature_override.set(Some((0x91, raw)));
      let active = discovered_active(client);

      let sample = active.sample_unlocked().unwrap();

      assert_eq!(sample.temperatures[1].name, "CPUTIN");
      assert_eq!(sample.temperatures[1].temperature, expected, "0x{raw:02X}");
    }
  }

  #[test]
  fn implausible_experimental_sub_scope_byte_is_unavailable_without_a_failure() {
    let active = authorized_active(d802_profile());
    active.client.temperature_override.set(Some((0x96, 0x7F)));

    let (sample, partial_failures) = active.collect_sample_unlocked().unwrap();

    assert_eq!(temperature_names(&sample), SIX_TEMPERATURE_NAMES);
    assert_eq!(fan_names(&sample), SEVEN_FAN_NAMES);
    assert_eq!(partial_failures.len(), 1);
    assert!(partial_failures[0].contains("Temperature 7"));
    assert!(!partial_failures[0].contains("Experimental"));
  }

  #[test]
  fn lock_gate_reads_cr28_in_configuration_mode_before_ldn_selection() {
    let client = FakeLpcIo::with_chip_id(0xD42B);

    ActiveNuvotonMotherboardSensors::discover_slot(&client, 0)
      .unwrap()
      .unwrap();

    let reads = client.superio_reads.borrow();
    assert_eq!(
      &reads[..3],
      &[
        CHIP_ID_HIGH_REGISTER,
        CHIP_ID_LOW_REGISTER,
        NUVOTON_HM_IO_SPACE_LOCK_REGISTER
      ]
    );
    let writes = client.superio_writes.borrow();
    assert_eq!(
      writes.as_slice(),
      &[(LOGICAL_DEVICE_SELECT_REGISTER, NUVOTON_HARDWARE_MONITOR_LDN)]
    );
  }

  #[test]
  fn set_lock_bit_stops_before_ldn_selection_with_an_experimental_failure() {
    let client = FakeLpcIo::with_chip_id(0xD42B);
    client.hm_io_space_lock.set(0x10);

    let failure = ActiveNuvotonMotherboardSensors::discover_slot(&client, 0).unwrap_err();
    let error = failure.to_string();

    assert_eq!(
      error,
      "Experimental Nuvoton motherboard sensor path failed: hardware state (NCT6798D): \
       Nuvoton hardware-monitor I/O space is locked (CR28=0x10, bit 4 set)"
    );
    assert!(error.starts_with(NUVOTON_EXPERIMENTAL_NON_COMPONENT_FAILURE_PREFIX));
    assert!(!failure.is_eligible_for_rediscovery());
    assert_eq!(client.selected_ldn.get(), None);
    assert!(client.superio_writes.borrow().is_empty());
    assert!(!client.hm_base_high_read.get());
    assert_eq!(client.find_bars_calls.get(), 0);
    assert!(client.read_registers.borrow().is_empty());
  }

  #[test]
  fn lock_gate_transport_failures_keep_the_component_failure_wording() {
    // A failed CR28 read is a PawnIO/transport problem, not a hardware state.
    struct FailingCr28(FakeLpcIo);
    impl LpcIoOps for FailingCr28 {
      fn select_lpc_slot(&self, slot: u64) -> Result<(), String> {
        self.0.select_lpc_slot(slot)
      }
      fn find_lpc_bars(&self) -> Result<(), String> {
        self.0.find_lpc_bars()
      }
      fn pio_inb(&self, port: u16) -> Result<u8, String> {
        self.0.pio_inb(port)
      }
      fn pio_outb(&self, port: u16, value: u8) -> Result<(), String> {
        self.0.pio_outb(port, value)
      }
      fn superio_inb(&self, register: u8) -> Result<u8, String> {
        if register == NUVOTON_HM_IO_SPACE_LOCK_REGISTER {
          return Err("pawnio_execute ioctl_superio_inb failed".to_string());
        }
        self.0.superio_inb(register)
      }
      fn superio_outb(&self, register: u8, value: u8) -> Result<(), String> {
        self.0.superio_outb(register, value)
      }
    }

    let client = FailingCr28(FakeLpcIo::with_chip_id(0xD42B));

    let error = ActiveNuvotonMotherboardSensors::discover_slot(&client, 0)
      .unwrap_err()
      .to_string();

    assert!(error.starts_with("Experimental NCT6798D motherboard sensor path failed: "));
    assert!(!error.starts_with(NUVOTON_EXPERIMENTAL_NON_COMPONENT_FAILURE_PREFIX));
    assert!(error.contains("ioctl_superio_inb failed"));
  }

  #[test]
  fn other_cr28_bits_do_not_engage_the_lock_gate() {
    let client = FakeLpcIo::with_chip_id(0xC803);
    client.hm_io_space_lock.set(0xEF);

    let detected = ActiveNuvotonMotherboardSensors::discover_slot(&client, 0)
      .unwrap()
      .unwrap();

    assert_eq!(detected.profile.chip_label, "NCT6791D");
  }

  #[test]
  fn nct6701d_invalid_temperature_byte_is_reported_unavailable() {
    for invalid in [0x00, 0xA0, 0x7E, 0x7F, 0x80] {
      let client = FakeLpcIo::with_chip_id(0xD806);
      client.temperature_override.set(Some((0x91, invalid)));
      let active = discovered_active(client);

      let sample = active.sample_unlocked().unwrap();

      assert_eq!(
        sample
          .temperatures
          .iter()
          .map(|temperature| temperature.name.as_str())
          .collect::<Vec<_>>(),
        ["SYSTIN", "AUXTIN0", "AUXTIN1", "AUXTIN2", "AUXTIN3"],
        "0x{invalid:02X}"
      );
      assert_eq!(sample.fan_speeds.len(), 7);
    }
  }

  #[test]
  fn other_rows_decode_a_zero_temperature_byte() {
    let client = FakeLpcIo::with_chip_id(0xD801);
    client.temperature_override.set(Some((0x91, 0x00)));
    let active = discovered_active(client);

    let sample = active.sample_unlocked().unwrap();

    assert_eq!(sample.temperatures.len(), 7);
    assert_eq!(sample.temperatures[1].temperature, 0.0);
  }

  #[test]
  fn nct6701d_inactive_ldn_is_unavailable_and_never_activated() {
    let client = FakeLpcIo::with_chip_id(0xD806);
    client.activation.set(0x00);

    let error = ActiveNuvotonMotherboardSensors::discover_slot(&client, 0)
      .unwrap_err()
      .to_string();

    assert_eq!(
      error,
      "Experimental Nuvoton motherboard sensor path failed: hardware state (NCT6701D): \
       Nuvoton hardware monitor logical device is inactive"
    );
    assert!(error.starts_with(NUVOTON_EXPERIMENTAL_NON_COMPONENT_FAILURE_PREFIX));
    assert_eq!(
      client.superio_writes.borrow().as_slice(),
      &[(LOGICAL_DEVICE_SELECT_REGISTER, NUVOTON_HARDWARE_MONITOR_LDN)]
    );
    assert_eq!(client.find_bars_calls.get(), 0);
  }

  #[test]
  fn nct6701d_invalid_base_is_unavailable_without_a_cr64_fallback() {
    for (high, low) in [(0x00, 0x90), (0x02, 0x91), (0x02, 0x94), (0x12, 0x90)] {
      let client = FakeLpcIo::with_chip_id(0xD806);
      client.hm_base.set((high, low));

      let error = ActiveNuvotonMotherboardSensors::discover_slot(&client, 0)
        .unwrap_err()
        .to_string();

      assert!(
        error.starts_with(
          "Experimental Nuvoton motherboard sensor path failed: hardware state (NCT6701D): "
        ),
        "{error}"
      );
      assert!(error.contains("invalid Nuvoton hardware-monitor base"));
      assert!(!client.superio_reads.borrow().contains(&0x64));
      assert!(!client.superio_reads.borrow().contains(&0x65));
      assert_eq!(client.find_bars_calls.get(), 0);
    }
  }

  #[test]
  fn other_experimental_rows_keep_inactive_ldn_as_a_component_failure() {
    // Only the NCT6701D row documents an inactive LDN B as a firmware state.
    let client = FakeLpcIo::with_chip_id(0xD801);
    client.activation.set(0x00);

    let error = ActiveNuvotonMotherboardSensors::discover_slot(&client, 0)
      .unwrap_err()
      .to_string();

    assert!(
      error.starts_with("Experimental NCT6796D-S motherboard sensor path failed: ")
    );
    assert!(!error.starts_with(NUVOTON_EXPERIMENTAL_NON_COMPONENT_FAILURE_PREFIX));
    assert!(error.contains("logical device is inactive"));
  }

  #[test]
  fn other_rows_keep_the_standard_base_check() {
    let client = FakeLpcIo::with_chip_id(0xD801);
    client.hm_base.set((0x00, 0x90));

    let detected = ActiveNuvotonMotherboardSensors::discover_slot(&client, 0)
      .unwrap()
      .unwrap();

    assert_eq!(detected.hm_base, 0x0090);
  }

  #[test]
  fn experimental_nuvoton_configuration_exit_failure_requires_rediscovery() {
    let client = FakeLpcIo::with_chip_id(D421_CHIP_ID);
    client.fail_config_exit.set(true);

    let failure = ActiveNuvotonMotherboardSensors::discover_slot(&client, 0).unwrap_err();

    assert_eq!(
      failure.to_string(),
      format!(
        "{D421_FAILURE_PREFIX}: {NUVOTON_CONFIGURATION_EXIT_FAILURE_CONTEXT}: \
         simulated Nuvoton config exit failure"
      )
    );
    assert!(failure.is_eligible_for_rediscovery());
    assert!(failure.offers_pawnio_guidance());
  }

  /// `superio-access.md` rev 5 shared table: a timed-out or failed mutex wait
  /// is eligible; a mutex that could not be created or opened is not.
  #[test]
  fn only_a_timed_out_or_failed_mutex_wait_is_eligible() {
    let retryable = |error: MutexError| {
      MotherboardSensorError::from(error).is_eligible_for_rediscovery()
    };

    assert!(retryable(MutexError::Timeout {
      name: ACCESS_ISABUS_MUTEX
    }));
    assert!(retryable(MutexError::Wait {
      name: ACCESS_ISABUS_MUTEX,
      wait: windows::Win32::Foundation::WAIT_FAILED,
    }));
    let error = windows::core::Error::from_hresult(windows::core::HRESULT(-1));
    assert!(!retryable(MutexError::OpenOrCreate {
      name: ACCESS_ISABUS_MUTEX,
      open: error.clone(),
      create: error,
    }));
  }

  #[test]
  fn motherboard_errors_map_to_the_reason_of_the_fact_they_record() {
    let mutex = MotherboardSensorError::from(MutexError::Timeout {
      name: ACCESS_ISABUS_MUTEX,
    });
    let cases = [
      (
        MotherboardSensorError::NoChip,
        MotherboardNotAnswered::NoChip,
      ),
      (
        MotherboardSensorError::UnrecognizedChip(ConfigurationSequence::NuvotonLineage),
        MotherboardNotAnswered::UnrecognizedChip(ConfigurationSequence::NuvotonLineage),
      ),
      (
        MotherboardSensorError::UnrecognizedChip(ConfigurationSequence::Ite),
        MotherboardNotAnswered::UnrecognizedChip(ConfigurationSequence::Ite),
      ),
      (
        MotherboardSensorError::PawnIoUnavailable("open failed".to_string()),
        MotherboardNotAnswered::PawnIoUnavailable,
      ),
      (
        MotherboardSensorError::AccessFailed("port".to_string()),
        MotherboardNotAnswered::AccessFailed,
      ),
      // A profile matched and PawnIO read the state that refused it.
      (
        MotherboardSensorError::synthetic_nuvoton_failure(true, "CR28 locked"),
        MotherboardNotAnswered::Refused,
      ),
      (
        MotherboardSensorError::synthetic_ite_failure(true, "inactive LDN"),
        MotherboardNotAnswered::Refused,
      ),
      // A profile matched, but the access itself failed.
      (
        MotherboardSensorError::synthetic_nuvoton_failure(false, "port"),
        MotherboardNotAnswered::AccessFailed,
      ),
      (mutex.clone(), MotherboardNotAnswered::AccessFailed),
      (
        MotherboardSensorError::AccessFailed("exit".to_string()).exit_unconfirmed(),
        MotherboardNotAnswered::AccessFailed,
      ),
      // An unconfirmed exit is an access failure even over a refusal.
      (
        MotherboardSensorError::synthetic_nuvoton_failure(true, "locked")
          .exit_unconfirmed(),
        MotherboardNotAnswered::AccessFailed,
      ),
    ];

    for (error, expected) in cases {
      assert_eq!(
        error.attempt_result(),
        AttemptResult::NotAnswered(expected),
        "{error}"
      );
    }
  }

  /// A path discarded without a failure has had no attempt since, so it is
  /// pending, not a not-answered attempt.
  #[test]
  fn a_discarded_path_without_a_failure_is_pending() {
    assert_eq!(
      MotherboardSensorError::RediscoveryPending.attempt_result(),
      AttemptResult::Pending
    );
  }

  #[test]
  fn probe_failures_keep_an_earlier_eligible_error() {
    let retryable = || {
      MotherboardSensorError::from(MutexError::Timeout {
        name: ACCESS_ISABUS_MUTEX,
      })
    };
    let plain = |detail: &str| MotherboardSensorError::AccessFailed(detail.to_string());
    let mut last_error = None;

    record_probe_failure(&mut last_error, plain("first"));
    assert_eq!(last_error, Some(plain("first")));
    record_probe_failure(&mut last_error, plain("second"));
    assert_eq!(last_error, Some(plain("second")));
    record_probe_failure(&mut last_error, retryable());
    assert_eq!(last_error, Some(retryable()));
    // A later non-retryable failure does not replace the retryable one.
    record_probe_failure(&mut last_error, plain("later"));
    assert_eq!(last_error, Some(retryable()));
  }

  #[test]
  fn verified_nuvoton_configuration_exit_failure_keeps_its_plain_reason() {
    let client = FakeLpcIo::new();
    client.fail_config_exit.set(true);

    let failure = ActiveNuvotonMotherboardSensors::discover_slot(&client, 0).unwrap_err();

    assert_eq!(
      failure.to_string(),
      format!(
        "{NUVOTON_CONFIGURATION_EXIT_FAILURE_CONTEXT}: simulated Nuvoton config exit failure"
      )
    );
    // `superio-nuvoton-nct67xx.md` rev 10: the class does not depend on
    // whether a row is Verified or Experimental.
    assert!(failure.is_eligible_for_rediscovery());
  }

  /// `superio-nuvoton-nct67xx.md` rev 10 "Rediscovery eligibility": a failed
  /// entry-key or exit write is eligible on all rows, matched or not, and
  /// owes cleanup. Absent and out-of-scope IDs, a `CR28` lock, an inactive
  /// LDN B and an invalid base are not eligible.
  #[test]
  fn nct67xx_discovery_eligibility_follows_the_rediscovery_table() {
    let unconfirmed: [fn() -> FakeLpcIo; 4] = [
      || {
        let client = FakeLpcIo::new();
        client.fail_config_entry.set(true);
        client
      },
      || {
        let client = FakeLpcIo::new();
        client.fail_config_exit.set(true);
        client
      },
      || {
        let client = FakeLpcIo::with_chip_id(D421_CHIP_ID);
        client.fail_config_exit.set(true);
        client
      },
      || {
        let client = FakeLpcIo::with_chip_id(0x1234);
        client.fail_config_exit.set(true);
        client
      },
    ];
    for make in unconfirmed {
      let probe = ActiveNuvotonMotherboardSensors::probe_slot(&make(), 0);
      assert!(probe.owes_cleanup());
      assert!(
        probe
          .into_result()
          .unwrap_err()
          .is_eligible_for_rediscovery()
      );
    }

    let refused: [fn() -> FakeLpcIo; 3] = [
      || {
        let client = FakeLpcIo::with_chip_id(D421_CHIP_ID);
        client.hm_io_space_lock.set(0x10);
        client
      },
      || {
        let client = FakeLpcIo::new();
        client.activation.set(0x00);
        client
      },
      || {
        let client = FakeLpcIo::new();
        client.hm_base.set((0x00, 0x00));
        client
      },
    ];
    for make in refused {
      let probe = ActiveNuvotonMotherboardSensors::probe_slot(&make(), 0);
      assert!(!probe.owes_cleanup());
      let failure = probe.into_result().unwrap_err();
      assert!(!failure.is_eligible_for_rediscovery(), "{failure}");
    }

    for chip_id in [0xFFFF, 0x0000, 0x1234] {
      let probe =
        ActiveNuvotonMotherboardSensors::probe_slot(&FakeLpcIo::with_chip_id(chip_id), 0);
      assert!(!probe.owes_cleanup());
      assert!(probe.into_result().unwrap().is_none());
    }
  }

  #[test]
  fn fan_support_follows_the_selected_provider_path() {
    let nuvoton = ActiveMotherboardSensors::Nuvoton(authorized_active(d802_profile()));
    let ite = ActiveMotherboardSensors::Ite(discover_ite_fixture(
      FakeIteLpcIo::for_it8728_temperatures_only(),
    ));
    let ite_dx_ex =
      ActiveMotherboardSensors::Ite(discover_ite_fixture(FakeIteLpcIo::new()));

    assert_eq!(nuvoton.fan_support(), SensorSupport::Supported);
    assert_eq!(ite.fan_support(), SensorSupport::Unsupported);
    assert_eq!(ite_dx_ex.fan_support(), SensorSupport::Supported);
    for id in [0x8620, 0x8628, 0x8716] {
      let client = FakeIteLpcIo::with_chip_id(id);
      client.fan_enable.set(0);
      let mut active = discover_ite_fixture(client);
      let sample = active.sample_unlocked_at(Instant::now());
      if id == 0x8716 {
        assert!(sample.is_err());
      } else {
        assert!(sample.unwrap().fan_speeds.is_empty());
      }
      assert_eq!(
        ActiveMotherboardSensors::Ite(active).fan_support(),
        SensorSupport::Supported
      );
    }
  }

  fn discover_ite_fixture(
    client: FakeIteLpcIo,
  ) -> ActiveIteMotherboardSensors<FakeIteLpcIo> {
    let detected = ActiveIteMotherboardSensors::discover_slot(&client, 0)
      .unwrap()
      .unwrap();
    client.read_registers.borrow_mut().clear();
    ActiveIteMotherboardSensors::new(client, detected)
  }

  #[test]
  fn ite_discovery_authorizes_ec_ports_only_after_config_exit() {
    let client = FakeIteLpcIo::new();

    let detected = ActiveIteMotherboardSensors::discover_slot(&client, 0)
      .unwrap()
      .unwrap();

    assert_eq!(detected.slot, 0);
    assert_eq!(detected.ec_base, 0x0290);
    assert_eq!(client.selected_slot_calls.get(), 1);
    assert_eq!(client.find_bars_calls.get(), 1);
    assert_eq!(client.config_exit_calls.get(), 1);
    assert!(client.ec_bars_authorized.get());
    assert_eq!(client.read_registers.borrow().as_slice(), &[0x00]);
    assert_eq!(
      client.config_port_writes.borrow().as_slice(),
      &[
        (0x002E, 0x87),
        (0x002E, 0x01),
        (0x002E, 0x55),
        (0x002E, 0x55)
      ]
    );
  }

  #[test]
  fn ite_discovery_uses_the_slot_one_entry_key() {
    let client = FakeIteLpcIo::new();

    let detected = ActiveIteMotherboardSensors::discover_slot(&client, 1)
      .unwrap()
      .unwrap();

    assert_eq!(detected.slot, 1);
    assert_eq!(
      client.config_port_writes.borrow().as_slice(),
      &[
        (0x004E, 0x87),
        (0x004E, 0x01),
        (0x004E, 0x55),
        (0x004E, 0xAA)
      ]
    );
  }

  #[test]
  fn ite_discovery_withholds_the_slot_one_exit_for_hazard_ids() {
    for id in [0x8733_u16, 0x8790, 0x8695, 0x8883] {
      let client = FakeIteLpcIo::new();
      client.chip_id_high.set((id >> 8) as u8);
      client.chip_id_low.set(id as u8);

      let detected = ActiveIteMotherboardSensors::discover_slot(&client, 1);

      assert!(matches!(detected, Ok(None)), "id 0x{id:04X}");
      assert_eq!(client.config_exit_calls.get(), 0, "id 0x{id:04X}");
      assert_eq!(client.find_bars_calls.get(), 0);
      assert_eq!(client.selected_ldn.get(), None);
    }
  }

  #[test]
  fn ite_discovery_still_exits_on_slot_one_for_a_non_hazard_id() {
    let client = FakeIteLpcIo::new();
    client.chip_id_low.set(0x34);

    let detected = ActiveIteMotherboardSensors::discover_slot(&client, 1).unwrap();

    assert!(detected.is_none());
    assert_eq!(client.config_exit_calls.get(), 1);
  }

  #[test]
  fn ite_discovery_still_exits_on_slot_zero_for_a_hazard_id() {
    let client = FakeIteLpcIo::new();
    client.chip_id_low.set(0x33);

    let detected = ActiveIteMotherboardSensors::discover_slot(&client, 0).unwrap();

    assert!(detected.is_none());
    assert_eq!(client.config_exit_calls.get(), 1);
  }

  #[test]
  fn ite_discovery_does_not_cache_when_the_post_exit_probe_fails() {
    let client = FakeIteLpcIo::new();
    client
      .failed_ec_register
      .set(Some(ITE_EC_CONFIGURATION_REGISTER));

    let failure = ActiveIteMotherboardSensors::discover_slot(&client, 0).unwrap_err();
    let error = failure.to_string();

    assert!(error.starts_with(ITE_EXPERIMENTAL_FAILURE_PREFIX));
    assert!(error.contains("EC port authorization probe failed"));
    assert!(failure.is_eligible_for_rediscovery());
    assert_eq!(client.find_bars_calls.get(), 1);
    assert_eq!(client.config_exit_calls.get(), 1);
    assert_eq!(client.read_registers.borrow().as_slice(), &[0x00]);
  }

  #[test]
  fn ite_configuration_exit_failure_after_discovery_requires_rediscovery() {
    let client = FakeIteLpcIo::new();
    client.fail_config_exit.set(true);

    let failure = ActiveIteMotherboardSensors::discover_slot(&client, 0).unwrap_err();
    let error = failure.to_string();

    assert!(
      error.starts_with(ITE_EXPERIMENTAL_FAILURE_PREFIX),
      "{error}"
    );
    assert!(
      error.contains(ITE_CONFIGURATION_EXIT_FAILURE_CONTEXT),
      "{error}"
    );
    assert!(failure.is_eligible_for_rediscovery());
  }

  #[test]
  fn ite_discovery_and_configuration_exit_failure_requires_rediscovery() {
    let client = FakeIteLpcIo::new();
    client.activation.set(0x00);
    client.fail_config_exit.set(true);

    let failure = ActiveIteMotherboardSensors::discover_slot(&client, 0).unwrap_err();
    let error = failure.to_string();

    assert!(error.starts_with(ITE_EXPERIMENTAL_FAILURE_PREFIX));
    assert!(error.contains(ITE_CONFIGURATION_EXIT_FAILURE_CONTEXT));
    assert!(failure.is_eligible_for_rediscovery());
    assert_eq!(client.config_exit_calls.get(), 1);
  }

  #[test]
  fn ite_discovery_rejects_the_conflicting_8721_id() {
    let client = FakeIteLpcIo::new();
    client.chip_id_low.set(0x21);

    let detected = ActiveIteMotherboardSensors::discover_slot(&client, 0).unwrap();

    assert!(detected.is_none());
    assert_eq!(client.find_bars_calls.get(), 0);
    assert_eq!(client.config_exit_calls.get(), 1);
    assert!(client.read_registers.borrow().is_empty());
  }

  #[test]
  fn ite_discovery_rejects_invalid_raw_base_bits_before_bar_authorization() {
    let client = FakeIteLpcIo::new();
    client.base_high.set(0xF2);

    let error = ActiveIteMotherboardSensors::discover_slot(&client, 0)
      .unwrap_err()
      .to_string();

    assert!(error.starts_with(ITE_EXPERIMENTAL_FAILURE_PREFIX));
    assert!(error.contains("CR60/61=0xF2/0x90"));
    assert_eq!(client.find_bars_calls.get(), 0);
    assert_eq!(client.config_exit_calls.get(), 1);
    assert!(client.read_registers.borrow().is_empty());
  }

  #[test]
  fn ite_base_validation_rejects_alignment_reserved_bits_and_absent_value() {
    assert!(is_valid_ite_ec_base(0x02, 0x90, 0x0290));
    assert!(!is_valid_ite_ec_base(0xF2, 0x90, 0x0290));
    assert!(!is_valid_ite_ec_base(0x02, 0x91, 0x0290));
    assert!(!is_valid_ite_ec_base(0x00, 0x00, 0x0000));
    assert!(!is_valid_ite_ec_base(0x0F, 0xF8, ITE_ABSENT_EC_BASE));
  }

  #[test]
  fn ite_expansion_rejects_unlisted_ids_and_secondary_slots() {
    for (slot, id) in [
      (0, 0x8622),
      (0, 0x8726),
      (1, 0x8620),
      (1, 0x8628),
      (1, 0x8716),
    ] {
      let client = FakeIteLpcIo::with_chip_id(id);

      assert!(
        ActiveIteMotherboardSensors::discover_slot(&client, slot)
          .unwrap()
          .is_none()
      );
      assert_eq!(*client.config_reads.borrow(), [(None, 0x20), (None, 0x21)]);
      assert_eq!(*client.config_writes.borrow(), [(0x02, 0x02)]);
      assert_eq!(client.find_bars_calls.get(), 0);
      assert!(client.selected_ec_register.get().is_none());
    }
  }

  #[test]
  fn ite_legacy_fan_profile_requires_the_exact_d_revision() {
    for revision in [Some(0x00), Some(0x02), None] {
      let client = FakeIteLpcIo::with_chip_id(0x8716);
      client.revision.set(revision);

      let detected = ActiveIteMotherboardSensors::discover_slot(&client, 0);

      if revision.is_some() {
        assert!(detected.unwrap().is_none());
      } else {
        assert!(
          detected
            .unwrap_err()
            .to_string()
            .contains("CR22 read failed")
        );
      }
      assert_eq!(
        *client.config_reads.borrow(),
        [(None, 0x20), (None, 0x21), (None, 0x22)]
      );
      assert_eq!(*client.config_writes.borrow(), [(0x02, 0x02)]);
      assert_eq!(client.find_bars_calls.get(), 0);
      assert!(client.selected_ec_register.get().is_none());
    }

    for revision in [0x01, 0x81] {
      let client = FakeIteLpcIo::with_chip_id(0x8716);
      client.revision.set(Some(revision));
      client.fan_mode.set(0x04);
      let mut active = discover_ite_fixture(client);

      let sample = active.sample_unlocked_at(Instant::now()).unwrap();

      assert!(sample.temperatures.is_empty());
      assert_eq!(
        sample.fan_speeds,
        [MotherboardFanSpeed {
          name: "FAN3".to_string(),
          rpm: Some(500),
          status: FanSpeedStatus::Active,
          source: "IT8716F D / Super I/O".to_string(),
        }]
      );
      let reads = active.client.config_reads.borrow();
      assert_eq!(reads[2], (None, 0x22));
      assert_eq!(reads[6..], [(Some(0x04), 0x29), (Some(0x04), 0x27)]);
      assert_eq!(
        *active.client.config_writes.borrow(),
        [(0x07, 0x04), (0x02, 0x02)]
      );
      assert_eq!(
        *active.client.read_registers.borrow(),
        [0x00, 0x13, 0x0C, 0x0F, 0x1A, 0x0F, 0x1A]
      );
    }
  }

  #[test]
  fn it8772e_fx_uses_only_primary_fan2_and_fan3_with_their_own_labels() {
    for (revision, enabled) in [(0x02, 0x60), (0x82, 0x70)] {
      let client = FakeIteLpcIo::for_it8772e_fx();
      client.revision.set(Some(revision));
      client.fan_enable.set(enabled);
      let detected = ActiveIteMotherboardSensors::discover_slot(&client, 0)
        .unwrap()
        .unwrap();
      assert_eq!(detected.profile, &IT8772E_FX);
      assert_eq!(detected.ec_base, 0x0700);
      assert_eq!(
        *client.config_reads.borrow(),
        [
          (None, 0x20),
          (None, 0x21),
          (None, 0x22),
          (Some(0x04), 0x30),
          (Some(0x04), 0x60),
          (Some(0x04), 0x61),
          (Some(0x04), 0x29),
          (Some(0x04), 0x27),
        ]
      );
      assert_eq!(*client.config_writes.borrow(), [(0x07, 0x04), (0x02, 0x02)]);
      assert_eq!(*client.read_registers.borrow(), [0x00, 0x58]);
      assert_eq!(client.find_bars_calls.get(), 1);
      client.read_registers.borrow_mut().clear();
      let mut active = ActiveIteMotherboardSensors::new(client, detected);

      let sample = active.sample_unlocked_at(Instant::now()).unwrap();

      assert!(sample.temperatures.is_empty());
      assert_eq!(fan_names(&sample), ["FAN2", "FAN3"]);
      assert_eq!(sample.fan_speeds[0].rpm, Some(1_500));
      assert_eq!(sample.fan_speeds[1].rpm, Some(750));
      assert_eq!(sample.fan_speeds[0].source, "IT8772E FX / Super I/O");
      assert_eq!(
        *active.client.read_registers.borrow(),
        [0x00, 0x13, 0x0E, 0x19, 0x0E, 0x19, 0x0F, 0x1A, 0x0F, 0x1A]
      );
    }
  }

  #[test]
  fn it8772e_fx_rejects_other_revisions_ids_and_the_secondary_slot_before_ldn_selection()
  {
    for (slot, id, revision) in [
      (0, 0x8772_u16, Some(0x00)),
      (0, 0x8772, Some(0x01)),
      (0, 0x8772, Some(0x03)),
      (0, 0x8772, None),
      (0, 0x8771, Some(0x02)),
      (1, 0x8772, Some(0x02)),
    ] {
      let client = FakeIteLpcIo::with_chip_id(id);
      client.revision.set(revision);

      let result = ActiveIteMotherboardSensors::discover_slot(&client, slot);

      if revision.is_none() {
        assert!(result.unwrap_err().to_string().contains("CR22 read failed"));
      } else {
        assert!(result.unwrap().is_none());
      }
      let config_reads = client.config_reads.borrow();
      assert_eq!(&config_reads[..2], &[(None, 0x20), (None, 0x21)]);
      let revision_reads = if slot == 0 && id == 0x8772 {
        &[(None, 0x22)][..]
      } else {
        &[]
      };
      assert_eq!(&config_reads[2..], revision_reads);
      assert_eq!(*client.config_writes.borrow(), [(0x02, 0x02)]);
      assert_eq!(client.find_bars_calls.get(), 0);
      assert!(client.selected_ec_register.get().is_none());
    }
  }

  #[test]
  fn it8772e_fx_routes_and_enables_each_physical_fan_independently() {
    for (routing, enable, name, count_registers) in [
      ([Some(0x04), Some(0)], 0x40, "FAN3", [0x0F, 0x1A]),
      ([Some(0x04), Some(0)], 0x60, "FAN3", [0x0F, 0x1A]),
      ([None, Some(0)], 0x60, "FAN3", [0x0F, 0x1A]),
      ([Some(0), Some(0x80)], 0x60, "FAN2", [0x0E, 0x19]),
      ([Some(0), None], 0x60, "FAN2", [0x0E, 0x19]),
      ([Some(0), Some(0)], 0x20, "FAN2", [0x0E, 0x19]),
      ([Some(0), Some(0)], 0x40, "FAN3", [0x0F, 0x1A]),
    ] {
      let client = FakeIteLpcIo::for_it8772e_fx();
      client.routing.set(routing);
      client.fan_enable.set(enable);
      let mut active = discover_ite_fixture(client);

      let sample = active.sample_unlocked_at(Instant::now()).unwrap();

      assert_eq!(fan_names(&sample), [name]);
      let [low, high] = count_registers;
      assert_eq!(
        *active.client.read_registers.borrow(),
        [0x00, 0x13, low, high, low, high]
      );
    }
  }

  #[test]
  fn it8772e_fx_counter_failures_keep_successful_siblings_and_gate_failure_reads_none() {
    for (failed_register, fan3_unstable, expected) in [
      (Some(0x19), false, Some("FAN3")),
      (None, true, Some("FAN2")),
      (Some(0x13), false, None),
    ] {
      let client = FakeIteLpcIo::for_it8772e_fx();
      client.failed_ec_register.set(failed_register);
      if fan3_unstable {
        client.fan_counts.set([[675; 2], [450; 2], [900, 901]]);
      }
      let mut active = discover_ite_fixture(client);

      let sample = active.sample_unlocked_at(Instant::now());

      if let Some(name) = expected {
        assert_eq!(fan_names(&sample.unwrap()), [name]);
      } else {
        assert!(
          sample
            .unwrap_err()
            .to_string()
            .contains("fan enable read failed")
        );
        assert_eq!(*active.client.read_registers.borrow(), [0x00, 0x13]);
      }
      assert_eq!(
        ActiveMotherboardSensors::Ite(active).fan_support(),
        SensorSupport::Supported
      );
    }
  }

  #[test]
  fn it8772e_fx_uses_shared_counter_boundaries() {
    for (count, rpm, status) in [
      (0x0000, None, FanSpeedStatus::Invalid),
      (0x003F, None, FanSpeedStatus::Invalid),
      (0x0040, Some(10_546), FanSpeedStatus::Active),
      (0xFFFE, Some(10), FanSpeedStatus::Active),
      (0xFFFF, Some(0), FanSpeedStatus::Inactive),
    ] {
      let client = FakeIteLpcIo::for_it8772e_fx();
      client.fan_enable.set(0x20);
      client.fan_counts.set([[0; 2], [count; 2], [0; 2]]);
      let mut active = discover_ite_fixture(client);

      let sample = active.sample_unlocked_at(Instant::now()).unwrap();

      assert_eq!(fan_names(&sample), ["FAN2"]);
      assert_eq!(sample.fan_speeds[0].rpm, rpm);
      assert_eq!(sample.fan_speeds[0].status, status);
    }
  }

  #[test]
  fn it8772e_fx_requires_bar_exit_and_vendor_proofs_before_collecting() {
    for (activation, deny_ports, fail_exit, vendor, expected_reads) in [
      (0x00, false, false, 0x90, &[][..]),
      (0x01, true, false, 0x90, &[][..]),
      (0x01, false, true, 0x90, &[][..]),
      (0x01, false, false, 0xFF, &[0x00, 0x58][..]),
    ] {
      let client = FakeIteLpcIo::for_it8772e_fx();
      client.activation.set(activation);
      client.deny_ec_bars.set(deny_ports);
      client.fail_config_exit.set(fail_exit);
      client.ec_vendor.set(vendor);

      let error = ActiveIteMotherboardSensors::discover_slot(&client, 0)
        .unwrap_err()
        .to_string();

      assert!(error.contains("IT8772E FX"));
      assert_eq!(client.config_exit_calls.get(), 1);
      assert_eq!(client.read_registers.borrow().as_slice(), expected_reads);
    }
  }

  #[test]
  fn it8772e_fx_refuses_all_fan_reads_when_the_runtime_monitor_is_unready() {
    for state in [None, Some(0x00), Some(0x09), Some(0x81)] {
      let mut active = discover_ite_fixture(FakeIteLpcIo::for_it8772e_fx());
      if let Some(configuration) = state {
        active.client.ec_configuration.set(configuration);
      } else {
        active.client.failed_ec_register.set(Some(0x00));
      }

      assert!(active.sample_unlocked_at(Instant::now()).is_err());
      assert_eq!(*active.client.read_registers.borrow(), [0x00]);
    }
  }

  #[test]
  fn ite_8728_fan_path_stays_unsupported_outside_the_dx_ex_revision_code() {
    // AX-CX (0x0), an unlisted nibble, and an unreadable CR22 keep only the
    // temperature row: no CR29, EC 0x13 or count read.
    for revision in [Some(0x00), Some(0x02), None] {
      let client = FakeIteLpcIo::new();
      client.revision.set(revision);
      let mut active = discover_ite_fixture(client);
      assert_eq!(active.profile, &IT8728F);

      let sample = active.sample_unlocked_at(Instant::now()).unwrap();

      assert_eq!(temperature_names(&sample), ["TMPIN1", "TMPIN3"]);
      assert!(sample.fan_speeds.is_empty());
      assert_eq!(
        *active.client.read_registers.borrow(),
        [0x00, 0x51, 0x29, 0x2B]
      );
      assert_eq!(
        *active.client.config_reads.borrow(),
        [
          (None, 0x20),
          (None, 0x21),
          (Some(0x04), 0x30),
          (Some(0x04), 0x60),
          (Some(0x04), 0x61),
          (Some(0x04), 0x22),
        ]
      );
      assert_eq!(
        ActiveMotherboardSensors::Ite(active).fan_support(),
        SensorSupport::Unsupported
      );
    }
  }

  /// Discover the qualified IT8728F DX/EX fan profile on slot 0 and check the
  /// post-exit proof was the only EC access during discovery.
  fn it8728f_dx_ex_active(
    client: FakeIteLpcIo,
  ) -> ActiveIteMotherboardSensors<FakeIteLpcIo> {
    let detected = ActiveIteMotherboardSensors::discover_slot(&client, 0)
      .unwrap()
      .unwrap();
    assert_eq!(detected.profile, &IT8728F_DX_EX);
    assert_eq!(*client.read_registers.borrow(), [0x00]);
    client.read_registers.borrow_mut().clear();
    ActiveIteMotherboardSensors::new(client, detected)
  }

  const IT8728F_DX_EX_SAMPLE_READS: [u8; 13] = [
    0x00, 0x51, 0x29, 0x2B, 0x13, 0x0D, 0x18, 0x0D, 0x18, 0x0E, 0x19, 0x0E, 0x19,
  ];

  #[test]
  fn it8728f_dx_ex_best_evidenced_member_collects_fan1_and_fan2() {
    // Synthetic counts. The observed member's board strings (Gigabyte
    // Technology Co., Ltd. / B75M-D3H / x.x) are evidence only; no baseboard
    // input reaches discovery. The upper CR22 bits carry no identity.
    for revision in [0x01, 0x81] {
      let client = FakeIteLpcIo::for_it8728f_dx_ex();
      client.revision.set(Some(revision));
      let mut active = it8728f_dx_ex_active(client);

      assert_eq!(active.ec_base, 0x0A30);
      assert_eq!(
        *active.client.config_reads.borrow(),
        [
          (None, 0x20),
          (None, 0x21),
          (Some(0x04), 0x30),
          (Some(0x04), 0x60),
          (Some(0x04), 0x61),
          (Some(0x04), 0x22),
          (Some(0x04), 0x29),
        ]
      );
      assert_eq!(
        *active.client.config_writes.borrow(),
        [(0x07, 0x04), (0x02, 0x02)]
      );
      assert_eq!(active.client.find_bars_calls.get(), 1);

      let first_at = Instant::now();
      let sample = active.sample_unlocked_at(first_at).unwrap();
      assert_eq!(temperature_names(&sample), ["TMPIN1", "TMPIN3"]);
      assert_eq!(
        sample.fan_speeds,
        [
          MotherboardFanSpeed {
            name: "Fan 1".to_string(),
            rpm: Some(1_500),
            status: FanSpeedStatus::Active,
            source: "IT8728F/EX / Super I/O".to_string(),
          },
          MotherboardFanSpeed {
            name: "Fan 2".to_string(),
            rpm: Some(750),
            status: FanSpeedStatus::Active,
            source: "IT8728F/EX / Super I/O".to_string(),
          },
        ]
      );
      assert_eq!(
        active
          .sample_unlocked_at(first_at + Duration::from_secs(1))
          .unwrap(),
        sample
      );
      assert_eq!(
        *active.client.read_registers.borrow(),
        IT8728F_DX_EX_SAMPLE_READS
      );
      active.client.fan_enable.set(0x00);
      assert!(
        active
          .sample_unlocked_at(first_at + ITE_SAMPLE_MIN_INTERVAL)
          .unwrap()
          .fan_speeds
          .is_empty()
      );
      assert_eq!(
        ActiveMotherboardSensors::Ite(active).fan_support(),
        SensorSupport::Supported
      );
    }
  }

  #[test]
  fn it8728f_dx_ex_fans_follow_the_live_base_on_any_board() {
    // The same controller state at raw base 0x02/0x90. The fake accepts EC
    // index writes only at 0x0295 and data reads only at 0x0296.
    let client = FakeIteLpcIo::for_it8728f_dx_ex();
    client.base_high.set(0x02);
    client.base_low.set(0x90);
    let mut active = it8728f_dx_ex_active(client);

    assert_eq!(active.ec_base, 0x0290);
    let sample = active.sample_unlocked_at(Instant::now()).unwrap();

    assert_eq!(fan_names(&sample), ["Fan 1", "Fan 2"]);
    assert_eq!(sample.fan_speeds[0].rpm, Some(1_500));
    assert_eq!(sample.fan_speeds[1].rpm, Some(750));
    assert_eq!(
      *active.client.read_registers.borrow(),
      IT8728F_DX_EX_SAMPLE_READS
    );
  }

  #[test]
  fn it8728f_fans_are_not_read_on_slot_one_or_for_other_chip_ids() {
    let client = FakeIteLpcIo::for_it8728f_dx_ex();
    let detected = ActiveIteMotherboardSensors::discover_slot(&client, 1)
      .unwrap()
      .unwrap();
    assert_eq!(detected.profile, &IT8728F);
    assert!(
      !client
        .config_reads
        .borrow()
        .iter()
        .any(|(_, register)| [0x22, 0x29].contains(register))
    );
    client.read_registers.borrow_mut().clear();
    let mut active = ActiveIteMotherboardSensors::new(client, detected);
    let sample = active.sample_unlocked_at(Instant::now()).unwrap();
    assert!(sample.fan_speeds.is_empty());
    assert_eq!(
      *active.client.read_registers.borrow(),
      [0x00, 0x51, 0x29, 0x2B]
    );

    let client = FakeIteLpcIo::for_it8728f_dx_ex();
    client.chip_id_low.set(0x21);
    assert!(
      ActiveIteMotherboardSensors::discover_slot(&client, 0)
        .unwrap()
        .is_none()
    );
    assert_eq!(*client.config_reads.borrow(), [(None, 0x20), (None, 0x21)]);
    assert!(client.read_registers.borrow().is_empty());

    let client = FakeIteLpcIo::for_it8728f_dx_ex();
    client.chip_id_low.set(0x16);
    let detected = ActiveIteMotherboardSensors::discover_slot(&client, 0)
      .unwrap()
      .unwrap();
    assert_eq!(detected.profile, &IT8716F_D);
  }

  #[test]
  fn it8728f_dx_ex_inactive_device_or_invalid_base_prevents_fan_ec_access() {
    for (activation, base) in [
      (0x00, (0x0A, 0x30)),
      (0x01, (0xFF, 0xFF)),
      (0x01, (0x00, 0x00)),
      (0x01, (0xF2, 0x90)),
      (0x01, (0x0A, 0x31)),
    ] {
      let client = FakeIteLpcIo::for_it8728f_dx_ex();
      client.activation.set(activation);
      client.base_high.set(base.0);
      client.base_low.set(base.1);

      assert!(ActiveIteMotherboardSensors::discover_slot(&client, 0).is_err());

      assert_eq!(client.find_bars_calls.get(), 0);
      assert_eq!(client.config_exit_calls.get(), 1);
      assert!(client.selected_ec_register.get().is_none());
      assert!(
        !client
          .config_reads
          .borrow()
          .iter()
          .any(|(_, register)| [0x22, 0x29].contains(register))
      );
    }
  }

  #[test]
  fn it8728f_dx_ex_fan_profile_is_discarded_without_post_exit_port_proof() {
    for (fail_bars, fail_exit, deny_index, deny_data, expected_reads) in [
      (true, false, false, false, &[][..]),
      (false, true, false, false, &[][..]),
      (false, false, true, false, &[][..]),
      (false, false, false, true, &[0x00][..]),
    ] {
      let client = FakeIteLpcIo::for_it8728f_dx_ex();
      client.fail_find_bars.set(fail_bars);
      client.fail_config_exit.set(fail_exit);
      client.deny_ec_bars.set(deny_index);
      client.failed_ec_register.set(deny_data.then_some(0x00));

      let failure = ActiveIteMotherboardSensors::discover_slot(&client, 0).unwrap_err();

      assert!(failure.to_string().contains("IT8728F/EX"), "{failure}");
      assert_eq!(client.config_exit_calls.get(), 1);
      assert_eq!(client.read_registers.borrow().as_slice(), expected_reads);
      assert!(
        !client
          .read_registers
          .borrow()
          .iter()
          .any(|register| [0x13, 0x0D, 0x0E, 0x18, 0x19].contains(register))
      );
    }
  }

  #[test]
  fn it8728f_dx_ex_replacement_executor_needs_its_own_port_proof() {
    let active = it8728f_dx_ex_active(FakeIteLpcIo::for_it8728f_dx_ex());
    drop(active);
    let replacement = FakeIteLpcIo::for_it8728f_dx_ex();
    replacement.deny_ec_bars.set(true);

    let error = ActiveIteMotherboardSensors::discover_slot(&replacement, 0)
      .unwrap_err()
      .to_string();

    assert!(error.contains(ITE_EC_AUTHORIZATION_PROBE_FAILURE_CONTEXT));
    assert_eq!(replacement.find_bars_calls.get(), 1);
    assert!(replacement.selected_ec_register.get().is_none());
  }

  #[test]
  fn it8728f_dx_ex_sample_monitor_state_blocks_all_fan_reads() {
    for state in [Some(0x00), Some(0x09), None] {
      let mut active = it8728f_dx_ex_active(FakeIteLpcIo::for_it8728f_dx_ex());
      if let Some(configuration) = state {
        active.client.ec_configuration.set(configuration);
      } else {
        active.client.failed_ec_register.set(Some(0x00));
      }

      assert!(active.sample_unlocked_at(Instant::now()).is_err());
      assert_eq!(*active.client.read_registers.borrow(), [0x00]);
    }
  }

  #[test]
  fn it8728f_dx_ex_fan_inputs_keep_their_names_when_a_sibling_is_disabled_or_routed() {
    for (enable, route, expected_name, expected_counts) in [
      (0x20, Some(0x00), "Fan 2", [0x0E, 0x19, 0x0E, 0x19]),
      (0x30, Some(0x04), "Fan 1", [0x0D, 0x18, 0x0D, 0x18]),
      (0x30, None, "Fan 1", [0x0D, 0x18, 0x0D, 0x18]),
    ] {
      let client = FakeIteLpcIo::for_it8728f_dx_ex();
      client.fan_enable.set(enable);
      client.routing.set([route, Some(0x00)]);
      let mut active = it8728f_dx_ex_active(client);

      let sample = active.sample_unlocked_at(Instant::now()).unwrap();

      assert_eq!(fan_names(&sample), [expected_name]);
      assert_eq!(
        *active.client.read_registers.borrow(),
        [&[0x00, 0x51, 0x29, 0x2B, 0x13][..], &expected_counts].concat()
      );
    }
  }

  #[test]
  fn it8728f_dx_ex_sample_preserves_fans_and_temperatures_after_local_failures() {
    for (failed_register, fan1_unstable, expected_fans, expected_temperature_count) in [
      (Some(0x13), false, &[][..], 2),
      (Some(0x18), false, &["Fan 2"][..], 2),
      (None, true, &["Fan 2"][..], 2),
      (Some(0x51), false, &["Fan 1", "Fan 2"][..], 0),
    ] {
      let client = FakeIteLpcIo::for_it8728f_dx_ex();
      client.failed_ec_register.set(failed_register);
      if fan1_unstable {
        client
          .fan_counts
          .set([[0x01C2, 0x01C3], [0x0384; 2], [0; 2]]);
      }
      let mut active = it8728f_dx_ex_active(client);

      let sample = active.sample_unlocked_at(Instant::now()).unwrap();

      assert_eq!(sample.temperatures.len(), expected_temperature_count);
      assert_eq!(fan_names(&sample), expected_fans);
      if let Some(fan2) = sample.fan_speeds.iter().find(|fan| fan.name == "Fan 2") {
        assert_eq!(fan2.rpm, Some(750));
      }
      if failed_register == Some(0x51) {
        assert_eq!(sample.fan_speeds[0].rpm, Some(1_500));
      }
      let reads = active.client.read_registers.borrow();
      if failed_register == Some(0x13) {
        assert_eq!(*reads, [0x00, 0x51, 0x29, 0x2B, 0x13]);
      }
    }
  }

  #[test]
  fn it8728f_dx_ex_fan_status_uses_the_shared_counter_boundaries() {
    for (count, rpm, status) in [
      (0x0000, None, FanSpeedStatus::Invalid),
      (0x003F, None, FanSpeedStatus::Invalid),
      (0x0040, Some(10_546), FanSpeedStatus::Active),
      (0xFFFE, Some(10), FanSpeedStatus::Active),
      (0xFFFF, Some(0), FanSpeedStatus::Inactive),
    ] {
      let client = FakeIteLpcIo::for_it8728f_dx_ex();
      client.fan_enable.set(0x10);
      client.fan_counts.set([[count; 2], [0; 2], [0; 2]]);
      let mut active = it8728f_dx_ex_active(client);

      let sample = active.sample_unlocked_at(Instant::now()).unwrap();

      assert_eq!(fan_names(&sample), ["Fan 1"]);
      assert_eq!(sample.fan_speeds[0].rpm, rpm);
      assert_eq!(sample.fan_speeds[0].status, status);
    }
  }

  #[test]
  fn it8728f_dx_ex_never_reads_fan3_its_mode_or_interrupt_status() {
    // FAN3's firmware enable is set. The fake also panics on an EC index write
    // of 0x01-0x03 and on any EC data-port write.
    let client = FakeIteLpcIo::for_it8728f_dx_ex();
    client.fan_enable.set(0x70);
    let mut active = it8728f_dx_ex_active(client);

    let sample = active.sample_unlocked_at(Instant::now()).unwrap();

    assert_eq!(fan_names(&sample), ["Fan 1", "Fan 2"]);
    assert_eq!(
      *active.client.read_registers.borrow(),
      IT8728F_DX_EX_SAMPLE_READS
    );
    assert!(
      !active
        .client
        .config_reads
        .borrow()
        .iter()
        .any(|(_, register)| *register == 0x27)
    );
  }

  #[test]
  fn ite_modern_profiles_check_gpio_ldn_and_report_exact_source_labels() {
    for (id, label) in [(0x8620, "IT8620E"), (0x8628, "IT8628E")] {
      let client = FakeIteLpcIo::with_chip_id(id);
      client.channel_configuration.set(0x94);
      client.temperature_values.set([0xC9, 0x19, 0x7D]);
      let detected = ActiveIteMotherboardSensors::discover_slot(&client, 0)
        .unwrap()
        .unwrap();
      assert_eq!(detected.profile.chip_label, label);
      assert_eq!(
        *client.config_writes.borrow(),
        [(0x07, 0x04), (0x07, 0x07), (0x07, 0x04), (0x02, 0x02)]
      );
      assert_eq!(
        client.config_reads.borrow()[5..],
        [(Some(0x07), 0x29), (Some(0x07), 0x27)]
      );
      assert_eq!(*client.read_registers.borrow(), [0x00, 0x58]);
      client.read_registers.borrow_mut().clear();
      let mut active = ActiveIteMotherboardSensors::new(client, detected);

      let sample = active.sample_unlocked_at(Instant::now()).unwrap();

      let source = format!("{label} / Super I/O");
      assert_eq!(
        sample.temperatures,
        [MotherboardTemperature {
          name: "TMPIN3".to_string(),
          temperature: 125.0,
          source: source.clone(),
        }]
      );
      assert_eq!(sample.fan_speeds.len(), 3);
      assert_eq!(
        sample.fan_speeds[0],
        MotherboardFanSpeed {
          name: "FAN1".to_string(),
          rpm: Some(1_500),
          status: FanSpeedStatus::Active,
          source,
        }
      );
      assert_eq!(
        *active.client.read_registers.borrow(),
        [
          0x00, 0x51, 0x2B, 0x13, 0x0D, 0x18, 0x0D, 0x18, 0x0E, 0x19, 0x0E, 0x19, 0x0F,
          0x1A, 0x0F, 0x1A
        ]
      );
    }
  }

  #[test]
  fn ite_modern_temperature_boundaries_preserve_signed_and_zero_readings() {
    for (config, values, expected) in [
      (
        0x15,
        [0xC9, 0x19, 0x7D],
        vec![("TMPIN1", -55.0), ("TMPIN2", 25.0), ("TMPIN3", 125.0)],
      ),
      (0x07, [0xC8, 0, 0x7E], vec![("TMPIN2", 0.0)]),
    ] {
      let client = FakeIteLpcIo::with_chip_id(0x8628);
      client.channel_configuration.set(config);
      client.temperature_values.set(values);
      let mut active = discover_ite_fixture(client);

      let sample = active.sample_unlocked_at(Instant::now()).unwrap();

      assert_eq!(
        sample
          .temperatures
          .iter()
          .map(|reading| (reading.name.as_str(), reading.temperature))
          .collect::<Vec<_>>(),
        expected
      );
    }
  }

  #[test]
  fn ite_fan_counts_preserve_invalid_inactive_and_active_boundaries() {
    for (counts, expected) in [
      (
        [0x0000, 0xFFFF, 0xFFFE],
        [
          (None, FanSpeedStatus::Invalid),
          (Some(0), FanSpeedStatus::Inactive),
          (Some(10), FanSpeedStatus::Active),
        ],
      ),
      (
        [0x003F, 0x0040, 0x01C2],
        [
          (None, FanSpeedStatus::Invalid),
          (Some(10_546), FanSpeedStatus::Active),
          (Some(1_500), FanSpeedStatus::Active),
        ],
      ),
    ] {
      let client = FakeIteLpcIo::with_chip_id(0x8716);
      client.fan_counts.set(counts.map(|count| [count; 2]));
      let mut active = discover_ite_fixture(client);

      let sample = active.sample_unlocked_at(Instant::now()).unwrap();

      assert_eq!(
        sample
          .fan_speeds
          .iter()
          .map(|reading| (reading.name.as_str(), (reading.rpm, reading.status)))
          .collect::<Vec<_>>(),
        ["FAN1", "FAN2", "FAN3"]
          .into_iter()
          .zip(expected)
          .collect::<Vec<_>>()
      );
    }
  }

  #[test]
  fn ite_fans_omit_gpio_routed_disabled_and_unreadable_inputs_before_counter_reads() {
    for (id, routing, fan_enable, fail_gpio_selection) in [
      (0x8716, [Some(0x04), Some(0)], 0x30, false),
      (0x8620, [None, Some(0)], 0x30, false),
      (0x8628, [Some(0), Some(0x80)], 0x50, false),
      (0x8628, [Some(0), Some(0)], 0x70, true),
    ] {
      let client = FakeIteLpcIo::with_chip_id(id);
      client.routing.set(routing);
      client.fail_gpio_selection.set(fail_gpio_selection);
      client.fan_enable.set(fan_enable);
      client.fan_counts.set([[0xFFFF; 2], [450; 2], [450; 2]]);
      let mut active = discover_ite_fixture(client);

      let sample = active.sample_unlocked_at(Instant::now()).unwrap();

      assert_eq!(sample.fan_speeds.len(), 1);
      assert_eq!(sample.fan_speeds[0].name, "FAN1");
      assert_eq!(sample.fan_speeds[0].rpm, Some(0));
      assert_eq!(sample.fan_speeds[0].status, FanSpeedStatus::Inactive);
      assert!(
        !active
          .client
          .read_registers
          .borrow()
          .iter()
          .any(|register| [0x0E, 0x19, 0x0F, 0x1A].contains(register))
      );
      if fail_gpio_selection {
        assert!(
          !active
            .client
            .config_reads
            .borrow()
            .iter()
            .any(|(_, register)| [0x29, 0x27].contains(register))
        );
      }
    }
  }

  #[test]
  fn ite_modern_sample_preserves_usable_siblings_on_gate_and_counter_failures() {
    let client = FakeIteLpcIo::with_chip_id(0x8620);
    client.failed_ec_register.set(Some(0x51));
    client.fan_counts.set([[450; 2], [675, 676], [1_350; 2]]);
    let mut active = discover_ite_fixture(client);
    let first_at = Instant::now();

    let sample = active.sample_unlocked_at(first_at).unwrap();
    assert!(sample.temperatures.is_empty());
    assert_eq!(
      sample
        .fan_speeds
        .iter()
        .map(|reading| reading.name.as_str())
        .collect::<Vec<_>>(),
      ["FAN1", "FAN3"]
    );

    active.client.failed_ec_register.set(Some(0x18));
    let sample = active
      .sample_unlocked_at(first_at + ITE_SAMPLE_MIN_INTERVAL)
      .unwrap();
    assert_eq!(sample.temperatures.len(), 2);
    assert_eq!(sample.fan_speeds.len(), 1);
    assert_eq!(sample.fan_speeds[0].name, "FAN3");

    active.client.failed_ec_register.set(Some(0x13));
    let sample = active
      .sample_unlocked_at(first_at + 2 * ITE_SAMPLE_MIN_INTERVAL)
      .unwrap();
    assert_eq!(sample.temperatures.len(), 2);
    assert!(sample.fan_speeds.is_empty());
  }

  #[test]
  fn ite_legacy_mode_read_failure_prevents_all_fan_counters() {
    let client = FakeIteLpcIo::with_chip_id(0x8716);
    client.failed_ec_register.set(Some(0x0C));
    let mut active = discover_ite_fixture(client);

    let error = active
      .sample_unlocked_at(Instant::now())
      .unwrap_err()
      .to_string();

    assert!(error.contains("fan counter mode read failed"));
    assert_eq!(*active.client.read_registers.borrow(), [0x00, 0x13, 0x0C]);
  }

  #[test]
  fn ite_modern_discovery_rejects_invalid_base_inactive_device_and_failed_ldn_restore() {
    for base in [0x00F8_u16, 0x0291, 0x0CF8, 0x0FF8, 0x1000] {
      let client = FakeIteLpcIo::with_chip_id(0x8628);
      let [high, low] = base.to_be_bytes();
      client.base_high.set(high);
      client.base_low.set(low);

      let error = ActiveIteMotherboardSensors::discover_slot(&client, 0)
        .unwrap_err()
        .to_string();

      assert!(error.contains("invalid Environment Controller base"));
      assert_eq!(client.find_bars_calls.get(), 0);
      assert_eq!(client.config_exit_calls.get(), 1);
      assert!(client.selected_ec_register.get().is_none());
    }

    for activation in [0x00, 0x01] {
      let client = FakeIteLpcIo::with_chip_id(0x8620);
      client.activation.set(activation);
      client.fail_ec_reselection.set(true);

      let error = ActiveIteMotherboardSensors::discover_slot(&client, 0)
        .unwrap_err()
        .to_string();

      assert!(error.contains(if activation == 0 {
        "logical device is inactive"
      } else {
        "LDN selection failed"
      }));
      assert_eq!(client.find_bars_calls.get(), 0);
      assert_eq!(client.config_exit_calls.get(), 1);
      assert!(client.selected_ec_register.get().is_none());
    }
  }

  #[test]
  fn ite_modern_discovery_requires_exit_port_proof_and_vendor_signature() {
    for (fail_exit, deny_ports, state, vendor, expected_error, expected_reads) in [
      (
        true,
        false,
        0x01,
        0x90,
        ITE_CONFIGURATION_EXIT_FAILURE_CONTEXT,
        vec![],
      ),
      (
        false,
        true,
        0x01,
        0x90,
        ITE_EC_AUTHORIZATION_PROBE_FAILURE_CONTEXT,
        vec![],
      ),
      (
        false,
        false,
        0x81,
        0x90,
        "configuration bit 7 is set",
        vec![0x00],
      ),
      (
        false,
        false,
        0x01,
        0xFF,
        "unexpected Environment Controller vendor byte",
        vec![0x00, 0x58],
      ),
    ] {
      let client = FakeIteLpcIo::with_chip_id(0x8620);
      client.fail_config_exit.set(fail_exit);
      client.deny_ec_bars.set(deny_ports);
      client.ec_configuration.set(state);
      client.ec_vendor.set(vendor);

      let failure = ActiveIteMotherboardSensors::discover_slot(&client, 0).unwrap_err();
      let error = failure.to_string();

      assert!(error.contains(expected_error), "{error}");
      assert!(error.contains("IT8620E"));
      assert_eq!(
        failure.is_eligible_for_rediscovery(),
        fail_exit || deny_ports
      );
      assert_eq!(*client.read_registers.borrow(), expected_reads);
    }
  }

  #[test]
  fn ite_modern_sample_gates_all_inputs_on_each_new_ec_state() {
    for state in [None, Some(0x00), Some(0x09), Some(0x81)] {
      let mut active = discover_ite_fixture(FakeIteLpcIo::with_chip_id(0x8628));
      if let Some(state) = state {
        active.client.ec_configuration.set(state);
      } else {
        active.client.failed_ec_register.set(Some(0x00));
      }

      let error = active
        .sample_unlocked_at(Instant::now())
        .unwrap_err()
        .to_string();

      assert!(error.contains("IT8628E"));
      assert_eq!(
        error.starts_with(ITE_EXPERIMENTAL_NON_COMPONENT_FAILURE_PREFIX),
        state.is_some()
      );
      assert_eq!(*active.client.read_registers.borrow(), [0x00]);
    }
  }

  #[test]
  fn ite_sample_keeps_successful_siblings_and_never_reads_fans() {
    let client = FakeIteLpcIo::for_it8728_temperatures_only();
    client.channel_configuration.set(0b0010_1010);
    client.temperature_values.set([25, 30, 0x80]);
    client.failed_ec_register.set(Some(0x2A));
    let mut active = discover_ite_fixture(client);

    let sample = active.sample_unlocked_at(Instant::now()).unwrap();

    assert_eq!(
      sample.temperatures,
      vec![MotherboardTemperature {
        name: "TMPIN1".to_string(),
        temperature: 25.0,
        source: "IT8728F/EX / Super I/O".to_string(),
      }]
    );
    assert!(sample.fan_speeds.is_empty());
    assert_eq!(
      active.client.read_registers.borrow().as_slice(),
      &[0x00, 0x51, 0x29, 0x2A, 0x2B]
    );
    assert!(!sample.temperatures[0].source.contains("Experimental"));
  }

  #[test]
  fn ite_sample_stops_when_the_monitoring_state_is_not_running() {
    let client = FakeIteLpcIo::new();
    client.channel_configuration.set(0b0000_1000);
    client.ec_configuration.set(0x09);
    let mut active = discover_ite_fixture(client);

    let error = active
      .sample_unlocked_at(Instant::now())
      .unwrap_err()
      .to_string();

    assert!(error.starts_with(ITE_EXPERIMENTAL_FAILURE_PREFIX));
    assert!(error.contains("stopped by INT_Clear"));
    assert_eq!(active.client.read_registers.borrow().as_slice(), &[0x00]);
  }

  #[test]
  fn ite_sample_reuses_the_last_result_inside_the_minimum_interval() {
    let client = FakeIteLpcIo::for_it8728_temperatures_only();
    client.channel_configuration.set(0b0000_1000);
    let mut active = discover_ite_fixture(client);
    let first_at = Instant::now();

    let first = active.sample_unlocked_at(first_at).unwrap();
    let cached = active
      .sample_unlocked_at(first_at + Duration::from_secs(1))
      .unwrap();

    assert_eq!(cached, first);
    assert_eq!(
      active.client.read_registers.borrow().as_slice(),
      &[0x00, 0x51, 0x29]
    );

    active
      .sample_unlocked_at(first_at + ITE_SAMPLE_MIN_INTERVAL)
      .unwrap();
    assert_eq!(
      active.client.read_registers.borrow().as_slice(),
      &[0x00, 0x51, 0x29, 0x00, 0x51, 0x29]
    );
  }

  // Banked modern profile (IT8686E / IT8688E / IT8689E). Every fixture below is
  // synthetic; the byte patterns follow the rev 7 fixtures, which take them
  // from the S19 IT8686E report.

  /// The sample's full read order with every input eligible.
  const BANKED_SAMPLE_READS: [u8; 23] = [
    0x00, 0x06, 0x58, 0x13, 0x0D, 0x18, 0x0D, 0x18, 0x0E, 0x19, 0x0E, 0x19, 0x0F, 0x1A,
    0x0F, 0x1A, 0x29, 0x29, 0x2A, 0x2A, 0x2B, 0x2B, 0x06,
  ];

  fn temperature_readings(sample: &MotherboardSensorSample) -> Vec<(&str, f32)> {
    sample
      .temperatures
      .iter()
      .map(|reading| (reading.name.as_str(), reading.temperature))
      .collect()
  }

  fn fan_readings(
    sample: &MotherboardSensorSample,
  ) -> Vec<(&str, Option<u32>, FanSpeedStatus)> {
    sample
      .fan_speeds
      .iter()
      .map(|reading| (reading.name.as_str(), reading.rpm, reading.status))
      .collect()
  }

  #[test]
  fn banked_modern_s19_fixture_reads_six_inputs_in_one_bracketed_sample() {
    for (id, label, revision) in [
      (0x8686, "IT8686E", 0x02),
      (0x8688, "IT8688E", 0x01),
      (0x8689, "IT8689E", 0x02),
    ] {
      let client = FakeIteLpcIo::for_banked_modern(id);
      client.revision.set(Some(revision));

      let detected = ActiveIteMotherboardSensors::discover_slot(&client, 0)
        .unwrap()
        .unwrap();

      assert_eq!(detected.profile.chip_label, label);
      assert_eq!(detected.ec_base, 0x0A40);
      assert_eq!(detected.diagnostic_revision, Some(revision));
      assert_eq!(
        *client.config_reads.borrow(),
        [
          (None, 0x20),
          (None, 0x21),
          (None, 0x22),
          (Some(0x04), 0x30),
          (Some(0x04), 0x60),
          (Some(0x04), 0x61),
          (Some(0x07), 0x29),
          (Some(0x07), 0x27),
        ]
      );
      assert_eq!(
        *client.config_writes.borrow(),
        [(0x07, 0x04), (0x07, 0x07), (0x07, 0x04), (0x02, 0x02)]
      );
      assert_eq!(*client.read_registers.borrow(), [0x00, 0x06, 0x58]);
      client.read_registers.borrow_mut().clear();
      let config_port_writes = client.config_port_writes.borrow().clone();
      let mut active = ActiveIteMotherboardSensors::new(client, detected);

      let sample = active.sample_unlocked_at(Instant::now()).unwrap();

      assert_eq!(
        fan_readings(&sample),
        [
          ("FAN1", Some(564), FanSpeedStatus::Active),
          ("FAN2", Some(550), FanSpeedStatus::Active),
          ("FAN3", Some(307), FanSpeedStatus::Active),
        ]
      );
      assert_eq!(
        temperature_readings(&sample),
        [("TMPIN1", 39.0), ("TMPIN2", 49.0), ("TMPIN3", 53.0)]
      );
      let source = format!("{label} / Super I/O");
      assert!(sample.temperatures.iter().all(|t| t.source == source));
      assert!(sample.fan_speeds.iter().all(|f| f.source == source));
      // EC 0x00 bit 3 (0x19) does not block the sample.
      assert_eq!(*active.client.read_registers.borrow(), BANKED_SAMPLE_READS);
      // No configuration entry, CR access or EC data write while sampling.
      assert_eq!(
        *active.client.config_port_writes.borrow(),
        config_port_writes
      );
      assert_eq!(active.client.config_writes.borrow().len(), 4);
      assert_eq!(active.client.config_reads.borrow().len(), 8);

      let active = ActiveMotherboardSensors::Ite(active);
      assert_eq!(active.fan_support(), SensorSupport::Supported);
      assert_eq!(
        active.diagnostic_summary(),
        format!("active chip={label} slot=0 ec_base=0x0A40 cr22=0x{revision:02X}")
      );
    }
  }

  #[test]
  fn banked_modern_cr22_never_gates_the_profile() {
    for revision in [Some(0x00), Some(0x0F), Some(0x81), None] {
      let client = FakeIteLpcIo::for_banked_modern(0x8686);
      client.revision.set(revision);

      let mut active = discover_ite_fixture(client);

      assert_eq!(active.diagnostic_revision, revision);
      assert_eq!(
        active
          .sample_unlocked_at(Instant::now())
          .unwrap()
          .fan_speeds
          .len(),
        3
      );
      let expected = revision.map_or("cr22=unreadable".to_string(), |value| {
        format!("cr22=0x{value:02X}")
      });
      let summary = ActiveMotherboardSensors::Ite(active).diagnostic_summary();
      assert!(summary.ends_with(&expected), "{summary}");
    }
  }

  #[test]
  fn banked_modern_opening_bank_check_stops_before_any_banked_read() {
    for bank in [0x20, 0x40, 0x60, 0x80] {
      let mut active = discover_ite_fixture(FakeIteLpcIo::for_banked_modern(0x8688));
      active.client.bank_reads.borrow_mut().push_back(Some(bank));
      let first_at = Instant::now();

      let failure = active.sample_unlocked_at(first_at).unwrap_err();
      let error = failure.to_string();

      assert!(
        error.starts_with(ITE_EXPERIMENTAL_NON_COMPONENT_FAILURE_PREFIX),
        "{error}"
      );
      assert!(
        error.contains("IT8688E") && error.contains("before"),
        "{error}"
      );
      assert!(!failure.offers_pawnio_guidance());
      assert_eq!(*active.client.read_registers.borrow(), [0x00, 0x06]);

      // The next sample starts independently.
      active.client.read_registers.borrow_mut().clear();
      let next = active
        .sample_unlocked_at(first_at + ITE_SAMPLE_MIN_INTERVAL)
        .unwrap();
      assert_eq!(next.fan_speeds.len() + next.temperatures.len(), 6);
      assert_eq!(*active.client.read_registers.borrow(), BANKED_SAMPLE_READS);
    }

    let mut active = discover_ite_fixture(FakeIteLpcIo::for_banked_modern(0x8686));
    active.client.bank_reads.borrow_mut().push_back(None);
    let error = active
      .sample_unlocked_at(Instant::now())
      .unwrap_err()
      .to_string();
    assert!(
      error.starts_with(ITE_EXPERIMENTAL_FAILURE_PREFIX),
      "{error}"
    );
    assert!(error.contains("before"), "{error}");
    assert_eq!(*active.client.read_registers.borrow(), [0x00, 0x06]);
  }

  #[test]
  fn banked_modern_closing_bank_check_discards_every_value() {
    for closing in [Some(0x20), None] {
      let mut active = discover_ite_fixture(FakeIteLpcIo::for_banked_modern(0x8689));
      active
        .client
        .bank_reads
        .borrow_mut()
        .extend([Some(0x00), closing]);

      let error = active
        .sample_unlocked_at(Instant::now())
        .unwrap_err()
        .to_string();

      assert!(
        error.contains("IT8689E") && error.contains("after"),
        "{error}"
      );
      assert_eq!(
        error.starts_with(ITE_EXPERIMENTAL_NON_COMPONENT_FAILURE_PREFIX),
        closing.is_some()
      );
      assert_eq!(*active.client.read_registers.borrow(), BANKED_SAMPLE_READS);
    }
  }

  #[test]
  fn banked_modern_monitor_and_vendor_gates_stop_the_sample() {
    for (configuration, vendor, expected_error, expected_reads) in [
      (0x19, 0x00, "vendor byte 0x00", vec![0x00, 0x06, 0x58]),
      (0x18, 0x90, "standby", vec![0x00]),
      (0x99, 0x90, "configuration bit 7 is set", vec![0x00]),
    ] {
      let mut active = discover_ite_fixture(FakeIteLpcIo::for_banked_modern(0x8686));
      active.client.ec_configuration.set(configuration);
      active.client.ec_vendor.set(vendor);

      let error = active
        .sample_unlocked_at(Instant::now())
        .unwrap_err()
        .to_string();

      assert!(
        error.starts_with(ITE_EXPERIMENTAL_NON_COMPONENT_FAILURE_PREFIX),
        "{error}"
      );
      assert!(error.contains(expected_error), "{error}");
      assert_eq!(*active.client.read_registers.borrow(), expected_reads);
    }
  }

  #[test]
  fn banked_modern_temperatures_accept_only_plus_1_to_plus_125() {
    for (values, expected) in [
      ([0xC9, 0x00, 0x80], vec![]),
      ([0x7E, 0x7D, 0x01], vec![("TMPIN2", 125.0), ("TMPIN3", 1.0)]),
    ] {
      let client = FakeIteLpcIo::for_banked_modern(0x8686);
      client.temperature_values.set(values);
      let mut active = discover_ite_fixture(client);

      let sample = active.sample_unlocked_at(Instant::now()).unwrap();

      assert_eq!(temperature_readings(&sample), expected);
      assert_eq!(sample.fan_speeds.len(), 3);
    }
  }

  #[test]
  fn banked_modern_mismatched_or_failed_reads_invalidate_only_their_input() {
    let client = FakeIteLpcIo::for_banked_modern(0x8686);
    client.second_temperature_read.set(Some((0x2A, 0x32)));
    client
      .fan_counts
      .set([[0x04AB, 0x04AC], [0x04CB; 2], [0x0892; 2]]);
    let mut active = discover_ite_fixture(client);
    let first_at = Instant::now();

    let sample = active.sample_unlocked_at(first_at).unwrap();

    assert_eq!(
      temperature_readings(&sample),
      [("TMPIN1", 39.0), ("TMPIN3", 53.0)]
    );
    assert_eq!(fan_names(&sample), ["FAN2", "FAN3"]);
    assert_eq!(*active.client.read_registers.borrow(), BANKED_SAMPLE_READS);

    // A failed fan-enable read leaves the temperatures usable.
    active.client.second_temperature_read.set(None);
    active.client.failed_ec_register.set(Some(0x13));
    let sample = active
      .sample_unlocked_at(first_at + ITE_SAMPLE_MIN_INTERVAL)
      .unwrap();
    assert!(sample.fan_speeds.is_empty());
    assert_eq!(temperature_names(&sample), ["TMPIN1", "TMPIN2", "TMPIN3"]);

    // A failed temperature byte affects that input only.
    active.client.failed_ec_register.set(Some(0x29));
    active
      .client
      .fan_counts
      .set([[0x04AB; 2], [0x04CB; 2], [0x0892; 2]]);
    let sample = active
      .sample_unlocked_at(first_at + 2 * ITE_SAMPLE_MIN_INTERVAL)
      .unwrap();
    assert_eq!(temperature_names(&sample), ["TMPIN2", "TMPIN3"]);
    assert_eq!(fan_names(&sample), ["FAN1", "FAN2", "FAN3"]);
  }

  #[test]
  fn banked_modern_fans_follow_routing_and_enable_per_channel() {
    const FAN_COUNT_REGISTERS: [(&str, u8, u8); 3] = [
      ("FAN1", 0x0D, 0x18),
      ("FAN2", 0x0E, 0x19),
      ("FAN3", 0x0F, 0x1A),
    ];
    for (routing, fan_enable, expected_fans) in [
      ([Some(0x04), Some(0)], 0x37, vec!["FAN1"]),
      ([Some(0), Some(0)], 0x10, vec!["FAN1"]),
      ([Some(0), Some(0)], 0x20, vec!["FAN2"]),
      ([Some(0), Some(0)], 0x40, vec!["FAN3"]),
      ([Some(0), Some(0x80)], 0x70, vec!["FAN1", "FAN2"]),
      ([None, Some(0)], 0x70, vec!["FAN1", "FAN3"]),
      ([Some(0), None], 0x70, vec!["FAN1", "FAN2"]),
    ] {
      let client = FakeIteLpcIo::for_banked_modern(0x8688);
      client.routing.set(routing);
      client.fan_enable.set(fan_enable);
      client
        .fan_counts
        .set([[0xFFFF; 2], [0x04CB; 2], [0x0892; 2]]);
      let mut active = discover_ite_fixture(client);

      let sample = active.sample_unlocked_at(Instant::now()).unwrap();

      assert_eq!(fan_names(&sample), expected_fans);
      let reads = active.client.read_registers.borrow();
      for (name, low, high) in FAN_COUNT_REGISTERS {
        let count_reads = reads
          .iter()
          .filter(|&&register| register == low || register == high)
          .count();
        let expected_reads = if expected_fans.contains(&name) { 4 } else { 0 };
        assert_eq!(count_reads, expected_reads, "{name}");
      }
    }

    // CR29[2]=1, EC 0x13=0x37 and saturated FAN1 pairs.
    let client = FakeIteLpcIo::for_banked_modern(0x8686);
    client.routing.set([Some(0x04), Some(0)]);
    client.fan_enable.set(0x37);
    client
      .fan_counts
      .set([[0xFFFF; 2], [0x04CB; 2], [0x0892; 2]]);
    let mut active = discover_ite_fixture(client);
    let sample = active.sample_unlocked_at(Instant::now()).unwrap();
    assert_eq!(
      fan_readings(&sample),
      [("FAN1", Some(0), FanSpeedStatus::Inactive)]
    );
  }

  #[test]
  fn banked_modern_discovery_checks_bank_before_the_vendor_byte_and_caches_nothing() {
    for (configuration, bank, vendor, expected_error, expected_reads) in [
      (
        0x99,
        Some(0x00),
        0x90,
        "configuration bit 7 is set",
        vec![0x00],
      ),
      (0x19, Some(0x20), 0x90, "bank is not 0", vec![0x00, 0x06]),
      (0x19, Some(0x80), 0x90, "bank is not 0", vec![0x00, 0x06]),
      (
        0x19,
        None,
        0x90,
        ITE_EC_AUTHORIZATION_PROBE_FAILURE_CONTEXT,
        vec![0x00, 0x06],
      ),
      (
        0x19,
        Some(0x00),
        0x00,
        "vendor byte 0x00",
        vec![0x00, 0x06, 0x58],
      ),
    ] {
      let client = FakeIteLpcIo::for_banked_modern(0x8686);
      client.ec_configuration.set(configuration);
      client.bank_reads.borrow_mut().push_back(bank);
      client.ec_vendor.set(vendor);

      let failure = ActiveIteMotherboardSensors::discover_slot(&client, 0).unwrap_err();
      let error = failure.to_string();

      assert!(error.contains(expected_error), "{error}");
      assert!(error.contains("IT8686E"), "{error}");
      // An unreadable or non-zero bank reruns discovery; the other gates stay.
      assert_eq!(failure.is_eligible_for_rediscovery(), bank != Some(0x00));
      assert_eq!(*client.read_registers.borrow(), expected_reads);
    }
  }

  #[test]
  fn banked_modern_discovery_bank_failure_is_retried_by_a_later_discovery_only() {
    let client = FakeIteLpcIo::for_banked_modern(0x8688);
    client.bank_reads.borrow_mut().push_back(Some(0x40));

    let failure = ActiveIteMotherboardSensors::discover_slot(&client, 0).unwrap_err();

    assert!(failure.is_eligible_for_rediscovery());
    assert!(!failure.offers_pawnio_guidance());
    assert!(
      failure
        .to_string()
        .starts_with(ITE_EXPERIMENTAL_NON_COMPONENT_FAILURE_PREFIX)
    );
    assert_eq!(*client.read_registers.borrow(), [0x00, 0x06]);

    // The later discovery runs as its own transaction and sees bank 0.
    client.read_registers.borrow_mut().clear();
    let entries_before_rediscovery = client.config_port_writes.borrow().len();
    let detected = ActiveIteMotherboardSensors::discover_slot(&client, 0)
      .unwrap()
      .unwrap();
    assert_eq!(detected.profile.chip_label, "IT8688E");
    assert_eq!(*client.read_registers.borrow(), [0x00, 0x06, 0x58]);
    assert!(client.config_port_writes.borrow().len() > entries_before_rediscovery);

    // The sample that follows makes no configuration entry or CR access.
    client.read_registers.borrow_mut().clear();
    let config_port_writes = client.config_port_writes.borrow().clone();
    let config_writes = client.config_writes.borrow().len();
    let config_reads = client.config_reads.borrow().len();
    let mut active = ActiveIteMotherboardSensors::new(client, detected);
    let sample = active.sample_unlocked_at(Instant::now()).unwrap();

    assert_eq!(sample.fan_speeds.len() + sample.temperatures.len(), 6);
    assert_eq!(*active.client.read_registers.borrow(), BANKED_SAMPLE_READS);
    assert_eq!(
      *active.client.config_port_writes.borrow(),
      config_port_writes
    );
    assert_eq!(active.client.config_writes.borrow().len(), config_writes);
    assert_eq!(active.client.config_reads.borrow().len(), config_reads);
  }

  #[test]
  fn banked_modern_discovery_rejects_base_and_device_before_any_ec_index_write() {
    for base in [0x0CF8_u16, 0x0A41, 0x00F8, 0x1000] {
      let client = FakeIteLpcIo::for_banked_modern(0x8689);
      let [high, low] = base.to_be_bytes();
      client.base_high.set(high);
      client.base_low.set(low);

      let error = ActiveIteMotherboardSensors::discover_slot(&client, 0)
        .unwrap_err()
        .to_string();

      assert!(
        error.contains("invalid Environment Controller base"),
        "{error}"
      );
      assert_eq!(client.find_bars_calls.get(), 0);
      assert_eq!(client.config_exit_calls.get(), 1);
      assert!(client.selected_ec_register.get().is_none());
    }

    let client = FakeIteLpcIo::for_banked_modern(0x8689);
    client.activation.set(0x00);
    let error = ActiveIteMotherboardSensors::discover_slot(&client, 0)
      .unwrap_err()
      .to_string();
    assert!(error.contains("logical device is inactive"), "{error}");
    assert!(client.selected_ec_register.get().is_none());

    for (fail_exit, deny_ports) in [(true, false), (false, true)] {
      let client = FakeIteLpcIo::for_banked_modern(0x8686);
      client.fail_config_exit.set(fail_exit);
      client.deny_ec_bars.set(deny_ports);

      let failure = ActiveIteMotherboardSensors::discover_slot(&client, 0).unwrap_err();

      assert!(failure.is_eligible_for_rediscovery());
      assert!(client.read_registers.borrow().is_empty());
    }
  }

  #[test]
  fn banked_modern_profile_is_slot_zero_and_exact_id_only() {
    for (slot, id) in [
      (1, 0x8686),
      (1, 0x8688),
      (1, 0x8689),
      (0, 0x8696),
      (0, 0x8698),
      (0, 0x8665),
      (0, 0x8655),
      (0, 0x8625),
      (0, 0x8613),
    ] {
      let client = FakeIteLpcIo::for_banked_modern(id);

      assert!(
        ActiveIteMotherboardSensors::discover_slot(&client, slot)
          .unwrap()
          .is_none(),
        "slot {slot} id 0x{id:04X}"
      );
      assert_eq!(*client.config_reads.borrow(), [(None, 0x20), (None, 0x21)]);
      assert_eq!(*client.config_writes.borrow(), [(0x02, 0x02)]);
      assert_eq!(client.find_bars_calls.get(), 0);
      assert!(client.selected_ec_register.get().is_none());
    }
  }

  // --- Rediscovery eligibility and cadence on the ITE paths ---

  /// Lets a fake backend hand out shared executors that a test inspects
  /// after the sampler has used or dropped them.
  impl LpcIoOps for Rc<FakeIteLpcIo> {
    fn select_lpc_slot(&self, slot: u64) -> Result<(), String> {
      (**self).select_lpc_slot(slot)
    }

    fn find_lpc_bars(&self) -> Result<(), String> {
      (**self).find_lpc_bars()
    }

    fn pio_inb(&self, port: u16) -> Result<u8, String> {
      (**self).pio_inb(port)
    }

    fn pio_outb(&self, port: u16, value: u8) -> Result<(), String> {
      (**self).pio_outb(port, value)
    }

    fn superio_inb(&self, register: u8) -> Result<u8, String> {
      (**self).superio_inb(register)
    }

    fn superio_outb(&self, register: u8, value: u8) -> Result<(), String> {
      (**self).superio_outb(register, value)
    }
  }

  type IteBackend = TestBackend<Rc<FakeIteLpcIo>>;

  /// A backend whose attempts open the prepared executors in order.
  fn ite_backend(clients: Vec<FakeIteLpcIo>) -> (IteBackend, Vec<Rc<FakeIteLpcIo>>) {
    let clients: Vec<Rc<FakeIteLpcIo>> = clients.into_iter().map(Rc::new).collect();
    let queue = RefCell::new(clients.iter().map(Rc::clone).collect::<VecDeque<_>>());
    let backend = TestBackend::new(Rc::new(RefCell::new(Vec::new())), move || {
      queue
        .borrow_mut()
        .pop_front()
        .expect("a prepared executor for every attempt")
    });
    (backend, clients)
  }

  fn ite_sampler(backend: &IteBackend) -> MotherboardSamplerCore<IteBackend> {
    MotherboardSamplerCore::new(backend.clone(), SharedRediscovery::new())
  }

  fn request_ite(
    backend: &IteBackend,
    sampler: &mut MotherboardSamplerCore<IteBackend>,
    ms: u64,
  ) -> Result<MotherboardSensorSample, MotherboardSensorError> {
    backend.set_ms(ms);
    sampler.sample()
  }

  /// `superio-ite-primary-lpc-expansion.md` rev 9 "Rediscovery eligibility":
  /// a failed post-exit port proof, a failed EC `0x58` read and a failed or
  /// non-zero EC `0x06` are eligible; EC `0x00` bit 7 and an EC `0x58`
  /// mismatch are not. None of them leaves the exit unconfirmed.
  #[test]
  fn primary_lpc_discovery_eligibility_follows_the_rediscovery_table() {
    let cases: [(fn() -> FakeIteLpcIo, bool); 7] = [
      (
        || {
          let client = FakeIteLpcIo::with_chip_id(0x8620);
          client.deny_ec_bars.set(true);
          client
        },
        true,
      ),
      (
        || {
          let client = FakeIteLpcIo::with_chip_id(0x8628);
          client.failed_ec_register.set(Some(ITE_EC_VENDOR_REGISTER));
          client
        },
        true,
      ),
      (
        || {
          let client = FakeIteLpcIo::for_banked_modern(0x8686);
          client.bank_reads.borrow_mut().push_back(None);
          client
        },
        true,
      ),
      (
        || {
          let client = FakeIteLpcIo::for_banked_modern(0x8688);
          client.bank_reads.borrow_mut().push_back(Some(0x20));
          client
        },
        true,
      ),
      (
        || {
          let client = FakeIteLpcIo::for_banked_modern(0x8689);
          client.failed_ec_register.set(Some(ITE_EC_VENDOR_REGISTER));
          client
        },
        true,
      ),
      (
        || {
          let client = FakeIteLpcIo::with_chip_id(0x8620);
          client.ec_configuration.set(0x81);
          client
        },
        false,
      ),
      (
        || {
          let client = FakeIteLpcIo::for_banked_modern(0x8686);
          client.ec_vendor.set(0x00);
          client
        },
        false,
      ),
    ];
    for (make, eligible) in cases {
      let client = make();
      let probe = ActiveIteMotherboardSensors::probe_slot(&client, 0);
      assert!(!probe.owes_cleanup());
      let failure = probe.into_result().unwrap_err();
      assert_eq!(failure.is_eligible_for_rediscovery(), eligible, "{failure}");
    }
  }

  /// `superio-ite-it86xx-it87xx.md` rev 3 "Rediscovery eligibility" and the
  /// `superio-access.md` rev 5 shared table: a failed configuration exit or
  /// entry key is eligible and owes cleanup; a failed post-exit EC `0x00`
  /// proof is eligible; an inactive LDN `0x04` or a refused base is not; any
  /// other chip ID is no failure at all.
  #[test]
  fn it8728_discovery_eligibility_follows_the_rediscovery_table() {
    let unconfirmed: [fn(&FakeIteLpcIo); 3] = [
      |client| client.fail_config_exit.set(true),
      |client| client.fail_ite_entry.set(true),
      |client| {
        client.activation.set(0x00);
        client.fail_config_exit.set(true);
      },
    ];
    for configure in unconfirmed {
      let client = FakeIteLpcIo::for_it8728_temperatures_only();
      configure(&client);
      let probe = ActiveIteMotherboardSensors::probe_slot(&client, 0);
      assert!(probe.owes_cleanup());
      assert!(
        probe
          .into_result()
          .unwrap_err()
          .is_eligible_for_rediscovery()
      );
    }

    type Configure = fn(&FakeIteLpcIo);
    let completed: [(Configure, bool); 3] = [
      (
        |client| {
          client
            .failed_ec_register
            .set(Some(ITE_EC_CONFIGURATION_REGISTER))
        },
        true,
      ),
      (|client| client.activation.set(0x00), false),
      (
        |client| {
          client.base_high.set(0xFF);
          client.base_low.set(0xFF);
        },
        false,
      ),
    ];
    for (configure, eligible) in completed {
      let client = FakeIteLpcIo::for_it8728_temperatures_only();
      configure(&client);
      let probe = ActiveIteMotherboardSensors::probe_slot(&client, 0);
      assert!(!probe.owes_cleanup());
      let failure = probe.into_result().unwrap_err();
      assert_eq!(failure.is_eligible_for_rediscovery(), eligible, "{failure}");
    }

    let client = FakeIteLpcIo::with_chip_id(0x8721);
    let probe = ActiveIteMotherboardSensors::probe_slot(&client, 0);
    assert!(!probe.owes_cleanup());
    assert!(probe.into_result().unwrap().is_none());
  }

  /// `superio-ite-primary-lpc-expansion.md` rev 9 Fixtures: "Banked modern
  /// discovery: on the first attempt EC `0x06` reads `0x20` after the port
  /// proof and bit-7 check, and on a later attempt `0x00`".
  #[test]
  fn banked_nonzero_discovery_bank_is_retried_by_a_separate_later_attempt() {
    let first = FakeIteLpcIo::for_banked_modern(0x8686);
    first.bank_reads.borrow_mut().push_back(Some(0x20));
    let (backend, clients) =
      ite_backend(vec![first, FakeIteLpcIo::for_banked_modern(0x8686)]);
    let mut sampler = ite_sampler(&backend);

    let failure = request_ite(&backend, &mut sampler, 0).unwrap_err();
    assert!(failure.is_eligible_for_rediscovery());
    assert!(sampler.active.is_none());
    // No EC 0x58 read; the fake rejects any EC data-port write.
    assert_eq!(*clients[0].read_registers.borrow(), [0x00, 0x06]);
    for ms in (100..2_000).step_by(100) {
      assert_eq!(
        request_ite(&backend, &mut sampler, ms).unwrap_err(),
        failure
      );
    }
    assert_eq!(backend.open_times_ms(), [0]);

    let sample = request_ite(&backend, &mut sampler, 2_000).unwrap();
    assert_eq!(sample.fan_speeds.len() + sample.temperatures.len(), 6);
    assert_eq!(
      sample.super_io_identification,
      Some(SuperIoIdentification::Chip("IT8686E".into()))
    );
    assert_eq!(backend.open_times_ms(), [0, 2_000]);
    // The later attempt and its sample each hold their own acquisition.
    let attempt = backend.events_of_last_attempt();
    assert_eq!(
      attempt,
      [
        BusEvent::Open { at_ms: 2_000 },
        BusEvent::Acquire,
        BusEvent::Release,
        BusEvent::Acquire,
        BusEvent::Release,
      ]
    );

    // Later sample bursts make no configuration entry, exit or CR access.
    let port_writes = clients[1].config_port_writes.borrow().len();
    let config_writes = clients[1].config_writes.borrow().len();
    let config_reads = clients[1].config_reads.borrow().len();
    assert!(request_ite(&backend, &mut sampler, 3_600).is_ok());
    assert_eq!(clients[1].config_port_writes.borrow().len(), port_writes);
    assert_eq!(clients[1].config_writes.borrow().len(), config_writes);
    assert_eq!(clients[1].config_reads.borrow().len(), config_reads);
    assert_eq!(backend.open_times_ms(), [0, 2_000]);
  }

  /// `superio-ite-primary-lpc-expansion.md` rev 9 Fixtures: "Banked modern
  /// discovery, EC `0x06` reads `0x60` on every attempt".
  #[test]
  fn persistent_nonzero_discovery_bank_follows_the_backoff() {
    let clients = (0..6)
      .map(|_| {
        let client = FakeIteLpcIo::for_banked_modern(0x8689);
        client.bank_reads.borrow_mut().push_back(Some(0x60));
        client
      })
      .collect();
    let (backend, clients) = ite_backend(clients);
    let mut sampler = ite_sampler(&backend);

    for ms in (0..=60_000).step_by(100) {
      assert!(request_ite(&backend, &mut sampler, ms).is_err());
    }

    assert_eq!(
      backend.open_times_ms(),
      [0, 2_000, 6_000, 14_000, 30_000, 60_000]
    );
    assert!(sampler.active.is_none());
    for client in &clients {
      assert_eq!(*client.read_registers.borrow(), [0x00, 0x06]);
    }
  }

  /// `superio-ite-primary-lpc-expansion.md` rev 9 Fixtures: "Banked modern
  /// discovery, EC `0x06` = `0x00` and EC `0x58` = `0x00`".
  #[test]
  fn banked_vendor_mismatch_at_discovery_stops_the_sampler() {
    let client = FakeIteLpcIo::for_banked_modern(0x8686);
    client.ec_vendor.set(0x00);
    let (backend, _clients) = ite_backend(vec![client]);
    let mut sampler = ite_sampler(&backend);

    let failure = request_ite(&backend, &mut sampler, 0).unwrap_err();
    assert!(!failure.is_eligible_for_rediscovery());
    for ms in (1_600..=120_000).step_by(1_600) {
      assert_eq!(
        request_ite(&backend, &mut sampler, ms).unwrap_err(),
        failure
      );
    }

    assert_eq!(backend.open_times_ms(), [0]);
  }

  /// `superio-access.md` rev 5 Fixtures: "A cached path whose samples fail as
  /// a whole on several requests, for example a banked ITE opening check
  /// that reads EC `0x06` = `0x20`, while the path stays cached".
  #[test]
  fn banked_sample_bank_refusals_start_no_discovery_attempt() {
    let client = FakeIteLpcIo::for_banked_modern(0x8686);
    // The discovery check reads bank 0; every sample opening check 0x20.
    client.bank_reads.borrow_mut().push_back(Some(0x00));
    client.bank_reads.borrow_mut().extend([Some(0x20); 8]);
    let (backend, clients) = ite_backend(vec![client]);
    let mut sampler = ite_sampler(&backend);

    assert!(request_ite(&backend, &mut sampler, 0).is_err());
    assert!(sampler.active.is_some());
    let port_writes = clients[0].config_port_writes.borrow().len();
    let config_writes = clients[0].config_writes.borrow().len();

    for ms in (1_600..=11_200).step_by(1_600) {
      assert!(request_ite(&backend, &mut sampler, ms).is_err());
    }

    assert_eq!(backend.open_times_ms(), [0]);
    assert_eq!(clients[0].config_port_writes.borrow().len(), port_writes);
    assert_eq!(clients[0].config_writes.borrow().len(), config_writes);
    // Each request ran its own sample burst.
    assert_eq!(backend.count(|event| *event == BusEvent::Acquire), 1 + 8);
  }

  /// `superio-access.md` rev 5 Fixtures: "ITE: a successful attempt and a
  /// first sample burst at 0, then requests at 1.0 and 1.5" (R8).
  #[test]
  fn ite_sample_minimum_is_independent_of_discovery() {
    let (backend, _clients) = ite_backend(vec![FakeIteLpcIo::for_it8728f_dx_ex()]);
    let mut sampler = ite_sampler(&backend);

    let first = request_ite(&backend, &mut sampler, 0).unwrap();
    let acquisitions =
      |backend: &IteBackend| backend.count(|event| *event == BusEvent::Acquire);
    // The attempt and the first burst in the same request.
    assert_eq!(acquisitions(&backend), 2);

    assert_eq!(request_ite(&backend, &mut sampler, 1_000).unwrap(), first);
    assert_eq!(acquisitions(&backend), 2);
    assert!(request_ite(&backend, &mut sampler, 1_500).is_ok());
    assert_eq!(acquisitions(&backend), 3);
    assert_eq!(backend.open_times_ms(), [0]);
  }

  /// `superio-ite-it8728f-ex-ga-b75m-d3h-fans.md` rev 3 Fixture cases:
  /// "Configuration exit or post-exit proof fails on the first discovery
  /// attempt and succeeds on a later one".
  #[test]
  fn it8728f_fans_are_read_only_after_a_later_successful_attempt() {
    for fails_exit in [true, false] {
      let first = FakeIteLpcIo::for_it8728f_dx_ex();
      if fails_exit {
        first.fail_config_exit.set(true);
      } else {
        first.deny_ec_bars.set(true);
      }
      let (backend, clients) =
        ite_backend(vec![first, FakeIteLpcIo::for_it8728f_dx_ex()]);
      let mut sampler = ite_sampler(&backend);

      let failure = request_ite(&backend, &mut sampler, 0).unwrap_err();
      assert!(failure.is_eligible_for_rediscovery());
      assert!(
        !clients[0]
          .read_registers
          .borrow()
          .contains(&ITE_EC_FAN_ENABLE_REGISTER)
      );
      assert!(request_ite(&backend, &mut sampler, 1_999).is_err());
      assert_eq!(backend.open_times_ms(), [0]);

      let sample = request_ite(&backend, &mut sampler, 2_000).unwrap();
      assert_eq!(fan_names(&sample), ["Fan 1", "Fan 2"]);
      assert_eq!(backend.open_times_ms(), [0, 2_000]);
      if fails_exit {
        // The failed exit owed a slot-0 ITE cleanup, which the later attempt
        // ran first: keys, then the exit, then the scan.
        assert_eq!(
          clients[1].config_port_writes.borrow()[..4],
          [(0x2E, 0x87), (0x2E, 0x01), (0x2E, 0x55), (0x2E, 0x55)]
        );
        assert_eq!(clients[1].config_writes.borrow()[0], (0x02, 0x02));
      }
    }
  }

  /// `superio-ite-it8728f-ex-ga-b75m-d3h-fans.md` rev 3 Fixture cases:
  /// "`CR29` unreadable at discovery, everything else qualified".
  #[test]
  fn it8728f_unreadable_cr29_keeps_the_path_without_rediscovery() {
    let client = FakeIteLpcIo::for_it8728f_dx_ex();
    client.routing.set([None, Some(0)]);
    let (backend, _clients) = ite_backend(vec![client]);
    let mut sampler = ite_sampler(&backend);

    let sample = request_ite(&backend, &mut sampler, 0).unwrap();
    assert_eq!(fan_names(&sample), ["Fan 1"]);
    for ms in (1_600..=32_000).step_by(1_600) {
      assert!(request_ite(&backend, &mut sampler, ms).is_ok());
    }

    assert_eq!(backend.open_times_ms(), [0]);
  }

  // IT8718F fixtures. Each test names its row in
  // `superio-ite-primary-lpc-expansion.md` rev 8, "Synthetic cases for
  // implementation review".

  /// Slot-0 configuration keys, the only configuration-port writes.
  const ITE_SLOT0_ENTRY_KEYS: [(u16, u8); 4] = [
    (0x002E, 0x87),
    (0x002E, 0x01),
    (0x002E, 0x55),
    (0x002E, 0x55),
  ];

  /// Discovery configuration reads for the IT8718F: chip ID, diagnostic CR22
  /// before LDN selection, then CR30, CR60/61 and the CR29/CR27 routing
  /// fields with LDN `0x04` selected.
  const IT8718F_DISCOVERY_CONFIG_READS: [(Option<u8>, u8); 8] = [
    (None, 0x20),
    (None, 0x21),
    (None, 0x22),
    (Some(0x04), 0x30),
    (Some(0x04), 0x60),
    (Some(0x04), 0x61),
    (Some(0x04), 0x29),
    (Some(0x04), 0x27),
  ];

  /// EC reads of one full IT8718F sample: the monitor gate, EC `0x13`, EC
  /// `0x0C`, then each FAN1-3 low/high pair twice.
  const IT8718F_FULL_SAMPLE_READS: [u8; 15] = [
    0x00, 0x13, 0x0C, 0x0D, 0x18, 0x0D, 0x18, 0x0E, 0x19, 0x0E, 0x19, 0x0F, 0x1A, 0x0F,
    0x1A,
  ];

  const IT8718F_SOURCE: &str = "IT8718F / Super I/O";

  fn it8718f_full_readings() -> [(&'static str, Option<u32>, FanSpeedStatus); 3] {
    [
      ("FAN1", Some(1_500), FanSpeedStatus::Active),
      ("FAN2", Some(750), FanSpeedStatus::Active),
      ("FAN3", Some(0), FanSpeedStatus::Inactive),
    ]
  }

  /// Row: "IT8718F, synthetic: slot 0 exact `0x8718`, `CR22=0x05`, ...".
  #[test]
  fn it8718f_synthetic_fixture_reads_fan1_to_fan3_in_one_sample() {
    let client = FakeIteLpcIo::for_it8718f();

    let detected = ActiveIteMotherboardSensors::probe_slot(&client, 0)
      .into_result()
      .unwrap()
      .unwrap();

    assert_eq!(detected.profile, &IT8718F);
    assert_eq!(detected.ec_base, 0x0290);
    assert_eq!(detected.ec_base + ITE_EC_INDEX_OFFSET, 0x0295);
    assert_eq!(detected.ec_base + ITE_EC_DATA_OFFSET, 0x0296);
    assert_eq!(detected.fan_routes, [true, true, true]);
    assert_eq!(detected.diagnostic_revision, Some(0x05));
    assert_eq!(
      *client.config_reads.borrow(),
      IT8718F_DISCOVERY_CONFIG_READS
    );
    assert_eq!(*client.config_writes.borrow(), [(0x07, 0x04), (0x02, 0x02)]);
    assert_eq!(*client.config_port_writes.borrow(), ITE_SLOT0_ENTRY_KEYS);
    assert_eq!(client.find_bars_calls.get(), 1);
    // The post-exit EC 0x00 port proof, then the vendor byte.
    assert_eq!(*client.read_registers.borrow(), [0x00, 0x58]);
    client.read_registers.borrow_mut().clear();
    let mut active = ActiveIteMotherboardSensors::new(client, detected);

    // The production `sample` wraps this body in one ISA mutex acquisition.
    let sample = active.sample_unlocked_at(Instant::now()).unwrap();

    assert!(sample.temperatures.is_empty());
    assert_eq!(fan_readings(&sample), it8718f_full_readings());
    assert!(sample.fan_speeds.iter().all(|f| f.source == IT8718F_SOURCE));
    assert_eq!(
      *active.client.read_registers.borrow(),
      IT8718F_FULL_SAMPLE_READS
    );
    // No configuration access while sampling.
    assert_eq!(
      *active.client.config_port_writes.borrow(),
      ITE_SLOT0_ENTRY_KEYS
    );
    assert_eq!(active.client.config_writes.borrow().len(), 2);
    assert_eq!(active.client.config_reads.borrow().len(), 8);

    let active = ActiveMotherboardSensors::Ite(active);
    assert_eq!(active.fan_support(), SensorSupport::Supported);
    assert_eq!(
      active.diagnostic_summary(),
      "active chip=IT8718F slot=0 ec_base=0x0290 cr22=0x05"
    );
  }

  /// Row: "Same IT8718F transaction with `CR22=0x00`, `0x01`, `0x02`, `0x04`,
  /// `0x81`, or a failed `CR22` read".
  #[test]
  fn it8718f_cr22_is_reported_for_diagnostics_and_never_gates_or_is_written() {
    for revision in [
      Some(0x00),
      Some(0x01),
      Some(0x02),
      Some(0x04),
      Some(0x81),
      None,
    ] {
      let client = FakeIteLpcIo::for_it8718f();
      client.revision.set(revision);

      let mut active = discover_ite_fixture(client);
      let sample = active.sample_unlocked_at(Instant::now()).unwrap();

      assert_eq!(active.diagnostic_revision, revision);
      assert_eq!(fan_readings(&sample), it8718f_full_readings());
      assert_eq!(
        *active.client.config_reads.borrow(),
        IT8718F_DISCOVERY_CONFIG_READS
      );
      assert_eq!(
        *active.client.config_writes.borrow(),
        [(0x07, 0x04), (0x02, 0x02)]
      );
      let expected = revision.map_or("cr22=unreadable".to_string(), |value| {
        format!("cr22=0x{value:02X}")
      });
      let summary = ActiveMotherboardSensors::Ite(active).diagnostic_summary();
      assert!(summary.ends_with(&expected), "{summary}");
    }
  }

  /// Row: "IT8718F with `EC 0x0C=0x04` and `EC 0x13=0x70`".
  #[test]
  fn it8718f_omits_8_bit_inputs_before_their_count_reads() {
    let client = FakeIteLpcIo::for_it8718f();
    client.fan_mode.set(0x04);
    let mut active = discover_ite_fixture(client);

    let sample = active.sample_unlocked_at(Instant::now()).unwrap();

    assert_eq!(
      fan_readings(&sample),
      [("FAN3", Some(0), FanSpeedStatus::Inactive)]
    );
    assert_eq!(
      *active.client.read_registers.borrow(),
      [0x00, 0x13, 0x0C, 0x0F, 0x1A, 0x0F, 0x1A]
    );

    // With every input left in 8-bit mode no count is read at all.
    let client = FakeIteLpcIo::for_it8718f();
    client.fan_mode.set(0x00);
    let mut active = discover_ite_fixture(client);

    let error = active
      .sample_unlocked_at(Instant::now())
      .unwrap_err()
      .to_string();

    assert!(
      error.starts_with(ITE_EXPERIMENTAL_NON_COMPONENT_FAILURE_PREFIX),
      "{error}"
    );
    assert_eq!(*active.client.read_registers.borrow(), [0x00, 0x13, 0x0C]);
  }

  /// Row: "IT8718F with `EC 0x0C` bits 4-5 also set (`0x37`)".
  #[test]
  fn it8718f_uses_only_ec_0x0c_bits_0_to_2() {
    let client = FakeIteLpcIo::for_it8718f();
    client.fan_mode.set(0x37);
    let mut active = discover_ite_fixture(client);

    let sample = active.sample_unlocked_at(Instant::now()).unwrap();

    assert_eq!(fan_readings(&sample), it8718f_full_readings());
    let reads = active.client.read_registers.borrow();
    assert_eq!(*reads, IT8718F_FULL_SAMPLE_READS);
    assert!(reads.iter().all(|&register| register < 0x80));
  }

  /// Row: "IT8718F with `CR29[2]=1`, `CR27[7]=1`, or an unreadable `CR27` or
  /// `CR29`".
  #[test]
  fn it8718f_routed_away_or_unreadable_routing_omits_only_that_fan() {
    for (routing, names, count_reads) in [
      (
        [Some(0x04), Some(0x00)],
        ["FAN1", "FAN3"],
        [0x0D, 0x18, 0x0D, 0x18, 0x0F, 0x1A, 0x0F, 0x1A],
      ),
      (
        [None, Some(0x00)],
        ["FAN1", "FAN3"],
        [0x0D, 0x18, 0x0D, 0x18, 0x0F, 0x1A, 0x0F, 0x1A],
      ),
      (
        [Some(0x00), Some(0x80)],
        ["FAN1", "FAN2"],
        [0x0D, 0x18, 0x0D, 0x18, 0x0E, 0x19, 0x0E, 0x19],
      ),
      (
        [Some(0x00), None],
        ["FAN1", "FAN2"],
        [0x0D, 0x18, 0x0D, 0x18, 0x0E, 0x19, 0x0E, 0x19],
      ),
    ] {
      let client = FakeIteLpcIo::for_it8718f();
      client.routing.set(routing);
      let mut active = discover_ite_fixture(client);

      let sample = active.sample_unlocked_at(Instant::now()).unwrap();

      assert_eq!(fan_names(&sample), names);
      assert_eq!(sample.fan_speeds[0].rpm, Some(1_500));
      let reads = active.client.read_registers.borrow();
      assert_eq!(reads[..3], [0x00, 0x13, 0x0C]);
      assert_eq!(reads[3..], count_reads);
    }
  }

  /// Row: "IT8718F with a failed `EC 0x0C` or `EC 0x13` read".
  #[test]
  fn it8718f_failed_enable_or_mode_read_leaves_fan1_to_fan3_unavailable() {
    for (failed_register, reason, expected_reads) in [
      (0x13, "fan enable read failed", &[0x00, 0x13][..]),
      (
        0x0C,
        "fan counter mode read failed",
        &[0x00, 0x13, 0x0C][..],
      ),
    ] {
      let mut active = discover_ite_fixture(FakeIteLpcIo::for_it8718f());
      active.client.failed_ec_register.set(Some(failed_register));
      let first_at = Instant::now();

      let error = active.sample_unlocked_at(first_at).unwrap_err().to_string();

      assert!(error.contains(reason), "{error}");
      assert_eq!(*active.client.read_registers.borrow(), expected_reads);
      assert_eq!(
        ActiveMotherboardSensors::Ite(active).fan_support(),
        SensorSupport::Supported
      );

      // The next sample starts independently once the read succeeds.
      let mut active = discover_ite_fixture(FakeIteLpcIo::for_it8718f());
      active.client.failed_ec_register.set(Some(failed_register));
      assert!(active.sample_unlocked_at(first_at).is_err());
      active.client.failed_ec_register.set(None);
      active.client.read_registers.borrow_mut().clear();

      let sample = active
        .sample_unlocked_at(first_at + ITE_SAMPLE_MIN_INTERVAL)
        .unwrap();

      assert_eq!(fan_readings(&sample), it8718f_full_readings());
      assert_eq!(
        *active.client.read_registers.borrow(),
        IT8718F_FULL_SAMPLE_READS
      );
    }
  }

  /// Row: "IT8718F with vendor byte other than `0x90` after the port proof".
  #[test]
  fn it8718f_wrong_vendor_byte_caches_no_path() {
    for vendor in [0x00, 0x91, 0xFF] {
      let client = FakeIteLpcIo::for_it8718f();
      client.ec_vendor.set(vendor);

      let failure = ActiveIteMotherboardSensors::probe_slot(&client, 0)
        .into_result()
        .unwrap_err();
      let error = failure.to_string();

      assert!(error.contains("IT8718F"), "{error}");
      assert!(
        error.contains(&format!("vendor byte 0x{vendor:02X}")),
        "{error}"
      );
      assert_eq!(client.config_exit_calls.get(), 1);
      assert_eq!(*client.read_registers.borrow(), [0x00, 0x58]);
      // Rev 9 "Rediscovery eligibility": an EC `0x58` mismatch is not
      // eligible.
      assert!(!failure.is_eligible_for_rediscovery(), "{error}");
    }
  }

  /// `superio-ite-primary-lpc-expansion.md` rev 9 "Rediscovery eligibility"
  /// on the IT8718F row: a failed configuration exit or entry key is eligible
  /// and owes cleanup; a failed post-exit EC `0x00` proof and a failed EC
  /// `0x58` read are eligible; an inactive LDN `0x04` and a refused base are
  /// not. A failed or unexpected `CR22` never refuses the row.
  #[test]
  fn it8718f_discovery_eligibility_follows_the_rediscovery_table() {
    type Configure = fn(&FakeIteLpcIo);
    let unconfirmed: [Configure; 2] = [
      |client| client.fail_config_exit.set(true),
      |client| client.fail_ite_entry.set(true),
    ];
    for configure in unconfirmed {
      let client = FakeIteLpcIo::for_it8718f();
      configure(&client);
      let probe = ActiveIteMotherboardSensors::probe_slot(&client, 0);
      assert!(probe.owes_cleanup());
      assert!(
        probe
          .into_result()
          .unwrap_err()
          .is_eligible_for_rediscovery()
      );
    }

    let completed: [(Configure, bool); 5] = [
      (|client| client.deny_ec_bars.set(true), true),
      (
        |client| {
          client
            .failed_ec_register
            .set(Some(ITE_EC_CONFIGURATION_REGISTER))
        },
        true,
      ),
      (
        |client| client.failed_ec_register.set(Some(ITE_EC_VENDOR_REGISTER)),
        true,
      ),
      (|client| client.activation.set(0x00), false),
      (
        |client| {
          client.base_high.set(0xFF);
          client.base_low.set(0xFF);
        },
        false,
      ),
    ];
    for (configure, eligible) in completed {
      let client = FakeIteLpcIo::for_it8718f();
      configure(&client);
      let probe = ActiveIteMotherboardSensors::probe_slot(&client, 0);
      assert!(!probe.owes_cleanup());
      let failure = probe.into_result().unwrap_err();
      assert!(failure.to_string().contains("IT8718F"), "{failure}");
      assert_eq!(failure.is_eligible_for_rediscovery(), eligible, "{failure}");
    }

    for revision in [None, Some(0x00), Some(0x7F)] {
      let client = FakeIteLpcIo::for_it8718f();
      client.revision.set(revision);
      let probe = ActiveIteMotherboardSensors::probe_slot(&client, 0);
      assert!(!probe.owes_cleanup());
      assert!(probe.into_result().unwrap().is_some(), "CR22 {revision:?}");
    }
  }

  /// Row: "IT8718F with `EC 0x00` equal to `0x18` (stopped, `INT_Clear` set),
  /// `0x91` (initialization set) or `0x10` (Start clear)".
  #[test]
  fn it8718f_unready_monitor_state_blocks_every_fan_read() {
    for state in [0x18, 0x91, 0x10, 0x19] {
      let mut active = discover_ite_fixture(FakeIteLpcIo::for_it8718f());
      active.client.ec_configuration.set(state);

      let error = active
        .sample_unlocked_at(Instant::now())
        .unwrap_err()
        .to_string();

      assert!(
        error.starts_with(ITE_EXPERIMENTAL_NON_COMPONENT_FAILURE_PREFIX),
        "0x{state:02X}: {error}"
      );
      assert_eq!(*active.client.read_registers.borrow(), [0x00]);
    }
  }

  /// Row: "IT8718F, one fan with a failed high byte or mismatched pairs and a
  /// valid sibling".
  #[test]
  fn it8718f_failed_or_mismatched_fan_keeps_its_siblings() {
    for (failed_register, fan2_counts) in
      [(Some(0x19), [0x0384, 0x0384]), (None, [0x0384, 0x0385])]
    {
      let client = FakeIteLpcIo::for_it8718f();
      client.failed_ec_register.set(failed_register);
      client
        .fan_counts
        .set([[0x01C2; 2], fan2_counts, [0xFFFF; 2]]);
      let mut active = discover_ite_fixture(client);

      let sample = active.sample_unlocked_at(Instant::now()).unwrap();

      assert_eq!(
        fan_readings(&sample),
        [
          ("FAN1", Some(1_500), FanSpeedStatus::Active),
          ("FAN3", Some(0), FanSpeedStatus::Inactive),
        ]
      );
    }
  }

  /// Row: "IT8718F recorded transaction".
  #[test]
  fn it8718f_recorded_transaction_stays_inside_the_documented_writes_and_reads() {
    let client = FakeIteLpcIo::for_it8718f();
    let mut active = discover_ite_fixture(client);
    let first_at = Instant::now();

    active.sample_unlocked_at(first_at).unwrap();
    active
      .sample_unlocked_at(first_at + ITE_SAMPLE_MIN_INTERVAL)
      .unwrap();

    // Configuration writes: the slot-0 keys, one CR07 selection and the exit.
    // No CR22, CR27 or CR29 write. EC data-port writes panic in the fake, so
    // EC 0x0C is never written.
    assert_eq!(
      *active.client.config_port_writes.borrow(),
      ITE_SLOT0_ENTRY_KEYS
    );
    assert_eq!(
      *active.client.config_writes.borrow(),
      [(0x07, 0x04), (0x02, 0x02)]
    );
    let reads = active.client.read_registers.borrow();
    assert_eq!(reads.len(), 2 * IT8718F_FULL_SAMPLE_READS.len());
    assert!(
      reads
        .iter()
        .all(|&register| !(0x01..=0x03).contains(&register) && register < 0x80),
      "{reads:02X?}"
    );
  }

  /// Row: "Slot 0 exact `0x8721` with any `CR22` value, including `0x03`".
  #[test]
  fn it8721f_dx_candidate_exits_right_after_the_chip_id_read() {
    for revision in [Some(0x03), Some(0x83), Some(0x00), None] {
      let client = FakeIteLpcIo::with_chip_id(0x8721);
      client.revision.set(revision);

      assert!(
        ActiveIteMotherboardSensors::probe_slot(&client, 0)
          .into_result()
          .unwrap()
          .is_none()
      );
      assert_eq!(*client.config_port_writes.borrow(), ITE_SLOT0_ENTRY_KEYS);
      assert_eq!(*client.config_reads.borrow(), [(None, 0x20), (None, 0x21)]);
      assert_eq!(*client.config_writes.borrow(), [(0x02, 0x02)]);
      assert_eq!(client.find_bars_calls.get(), 0);
      assert!(client.selected_ec_register.get().is_none());
      assert!(client.read_registers.borrow().is_empty());
    }
  }

  /// Row: "Slot 1 with `0x8718` or `0x8721`".
  #[test]
  fn it8718f_and_it8721f_on_slot_one_have_no_profile() {
    for id in [0x8718, 0x8721] {
      let client = FakeIteLpcIo::for_it8718f();
      let [high, low] = u16::to_be_bytes(id);
      client.chip_id_high.set(high);
      client.chip_id_low.set(low);

      assert!(
        ActiveIteMotherboardSensors::probe_slot(&client, 1)
          .into_result()
          .unwrap()
          .is_none(),
        "0x{id:04X}"
      );
      assert_eq!(*client.config_reads.borrow(), [(None, 0x20), (None, 0x21)]);
      assert_eq!(*client.config_writes.borrow(), [(0x02, 0x02)]);
      assert_eq!(client.find_bars_calls.get(), 0);
      assert!(client.selected_ec_register.get().is_none());
    }
  }
}
