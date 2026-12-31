use std::fmt::Write as _;
use std::sync::Mutex;

use hardviz_core::models::{
  ConfigurationSequence, CpuTemperatureNotAnswered, ExternalComponentReasonKind,
  ExternalComponentUsage, ExternalSensorDeviceCollection,
  ExternalSensorDeviceEnumeration, ExternalSensorDeviceKind,
  ExternalSensorDeviceProviderKind, ExternalSensorQuantity, ExternalSensorValue,
  FanSpeedStatus, MetricsSnapshot, MotherboardNotAnswered, ProviderAttemptOutcome,
  SuperIoIdentification,
};
use hardviz_core::utils::sync::lock_unpoisoned;
use tauri_plugin_dialog::DialogExt as _;

use crate::models::hardware::SysInfo;
use crate::services::external_component_guidance_service::ExternalComponentGuidanceState;
use crate::workers::WorkersState;

#[derive(Clone, Default)]
struct ReportInventory {
  cpu_model: Option<String>,
  gpu_models: Vec<String>,
  board_vendor: Option<String>,
  board_model: Option<String>,
}

impl From<&SysInfo> for ReportInventory {
  fn from(info: &SysInfo) -> Self {
    Self {
      cpu_model: info.cpu.as_ref().map(|cpu| cpu.name.clone()),
      gpu_models: info
        .gpus
        .iter()
        .flatten()
        .map(|gpu| gpu.name.clone())
        .collect(),
      board_vendor: info
        .motherboard
        .as_ref()
        .map(|board| board.manufacturer.clone()),
      board_model: info.motherboard.as_ref().map(|board| board.product.clone()),
    }
  }
}

/// Presence evidence from the External Sensor Device reads so far (see
/// [`ReportEvidenceCache::record_external_sensor_devices`]): which providers
/// listed a device, and whether a device class had at least
/// one channel value. It holds no key, value or device count.
#[derive(Clone, Copy, Default)]
struct ExternalSensorDeviceEvidence {
  nzxt_kraken2_listed: bool,
  corsair_psu_listed: bool,
  nzxt_kraken_elite_listed: bool,
  cooling_readings: bool,
  power_readings: bool,
}

impl From<&ExternalSensorDeviceCollection> for ExternalSensorDeviceEvidence {
  fn from(collection: &ExternalSensorDeviceCollection) -> Self {
    let mut evidence = Self::default();
    for device in &collection.devices {
      match device.provider {
        ExternalSensorDeviceProviderKind::LinuxNzxtKraken2Hwmon => {
          evidence.nzxt_kraken2_listed = true;
        }
        ExternalSensorDeviceProviderKind::LinuxCorsairPsuHwmon => {
          evidence.corsair_psu_listed = true;
        }
        ExternalSensorDeviceProviderKind::WindowsNzxtKrakenEliteHid => {
          evidence.nzxt_kraken_elite_listed = true;
        }
      }
      if device
        .channels()
        .iter()
        .any(|channel| has_value(channel.quantity))
      {
        match device.kind {
          ExternalSensorDeviceKind::Cooler => evidence.cooling_readings = true,
          ExternalSensorDeviceKind::PowerSupply => evidence.power_readings = true,
        }
      }
    }
    evidence
  }
}

impl ExternalSensorDeviceEvidence {
  /// Keeps what either pass saw, so a provider that failed in this pass does
  /// not erase what it listed before.
  fn union(self, other: Self) -> Self {
    Self {
      nzxt_kraken2_listed: self.nzxt_kraken2_listed || other.nzxt_kraken2_listed,
      corsair_psu_listed: self.corsair_psu_listed || other.corsair_psu_listed,
      nzxt_kraken_elite_listed: self.nzxt_kraken_elite_listed
        || other.nzxt_kraken_elite_listed,
      cooling_readings: self.cooling_readings || other.cooling_readings,
      power_readings: self.power_readings || other.power_readings,
    }
  }
}

fn has_value(quantity: ExternalSensorQuantity) -> bool {
  use ExternalSensorValue::Reading;

  matches!(
    quantity,
    ExternalSensorQuantity::Temperature(Reading(_))
      | ExternalSensorQuantity::RotationalSpeed(Reading(_))
      | ExternalSensorQuantity::Voltage(Reading(_))
      | ExternalSensorQuantity::Current(Reading(_))
      | ExternalSensorQuantity::Power(Reading(_))
  )
}

/// Populated by the existing inventory, Storage Health and External Sensor
/// Device reads. Opening a compatibility report never initiates any of
/// those reads or a sensor probe.
#[derive(Default)]
pub struct ReportEvidenceCache(Mutex<ReportEvidence>);

#[derive(Clone, Default)]
struct ReportEvidence {
  inventory: ReportInventory,
  storage_records: Option<bool>,
  external_sensor_devices: ExternalSensorDeviceEvidence,
}

impl ReportEvidenceCache {
  /// A complete pass replaces the evidence. A partial pass only adds to it,
  /// and a failed pass leaves it as it was, because a provider that did not
  /// answer says nothing about its devices.
  pub(crate) fn record_external_sensor_devices(
    &self,
    collection: &ExternalSensorDeviceCollection,
  ) {
    let mut cached = lock_unpoisoned(&self.0);
    let seen = ExternalSensorDeviceEvidence::from(collection);
    cached.external_sensor_devices = match collection.enumeration {
      ExternalSensorDeviceEnumeration::Complete => seen,
      ExternalSensorDeviceEnumeration::Partial => {
        cached.external_sensor_devices.union(seen)
      }
      ExternalSensorDeviceEnumeration::Failed => cached.external_sensor_devices,
    };
  }

  pub(crate) fn record_inventory(&self, inventory: &SysInfo) {
    lock_unpoisoned(&self.0).inventory = inventory.into();
  }

  pub(crate) fn record_storage(&self, available: bool) {
    lock_unpoisoned(&self.0).storage_records = Some(available);
  }
}

#[derive(Default)]
struct ProviderEvidence {
  thermal_zones: bool,
  smartctl_guidance: Option<ExternalComponentReasonKind>,
  switchbot: bool,
}

/// Render the report from the observations already held by the App and providers.
pub(crate) fn build(
  version: &str,
  evidence: &ReportEvidenceCache,
  workers: &WorkersState,
  guidance: &ExternalComponentGuidanceState,
) -> Result<String, String> {
  let snapshot = lock_unpoisoned(&workers.window_adapter)
    .as_ref()
    .and_then(|adapter| adapter.latest_snapshot());
  #[cfg(target_os = "windows")]
  let (thermal_zones, switchbot) = {
    use hardviz_core::providers::windows::thermal_zone::read_thermal_zones_cached;

    let switchbot = lock_unpoisoned(&workers.switchbot_provider)
      .as_ref()
      .is_some_and(|provider| {
        !provider.discovered_sensors(chrono::Utc::now()).is_empty()
      });
    (!read_thermal_zones_cached().is_empty(), switchbot)
  };
  #[cfg(not(target_os = "windows"))]
  let (thermal_zones, switchbot) = (false, false);
  let providers = ProviderEvidence {
    thermal_zones,
    smartctl_guidance: guidance.recorded_storage_reason(),
    switchbot,
  };

  let cached = lock_unpoisoned(&evidence.0).clone();
  Ok(render(version, &cached, snapshot.as_deref(), providers))
}

/// Save the reviewed text to the destination chosen in the native dialog.
pub(crate) async fn save(
  window: tauri::WebviewWindow,
  report: String,
) -> Result<(), String> {
  tauri::async_runtime::spawn_blocking(move || {
    let file = window
      .dialog()
      .file()
      .set_parent(&window)
      .set_file_name("hardware-compatibility-report.md")
      .add_filter("Markdown", &["md"])
      .blocking_save_file();
    if let Some(file) = file {
      let path = file
        .into_path()
        .map_err(|_| "Invalid report file".to_owned())?;
      std::fs::write(path, report)
        .map_err(|_| "Could not write report file".to_owned())?;
    }
    Ok(())
  })
  .await
  .map_err(|_| "Could not save report".to_owned())?
}

fn render(
  version: &str,
  evidence: &ReportEvidence,
  snapshot: Option<&MetricsSnapshot>,
  providers: ProviderEvidence,
) -> String {
  let inventory = &evidence.inventory;
  let mut report = String::from("# Hardware Compatibility Report\n\n");
  let os_version = sysinfo::System::os_version().ok();
  let gpu_models = inventory.gpu_models.join(", ");
  for (label, value) in [
    ("App version", Some(version)),
    ("OS family", Some(std::env::consts::OS)),
    ("OS version", os_version.as_deref()),
    ("CPU architecture", Some(std::env::consts::ARCH)),
    ("CPU model", inventory.cpu_model.as_deref()),
    ("GPU models", Some(gpu_models.as_str())),
    ("Motherboard vendor", inventory.board_vendor.as_deref()),
    ("Motherboard model", inventory.board_model.as_deref()),
    (
      "Super I/O identification",
      snapshot.and_then(super_io_identification),
    ),
  ] {
    field(&mut report, label, value);
  }

  report.push_str("\n## Sensor providers\n\n");
  let guidance_reason = |usage| {
    snapshot?
      .external_component_guidance_candidates
      .iter()
      .find(|candidate| candidate.usage == usage)
      .map(|candidate| candidate.reason_kind)
  };
  provider(
    &mut report,
    "PawnIO CPU package temperature",
    snapshot.and_then(|sample| sample.optional_sensor_providers.cpu_package_temperature),
    guidance_reason(ExternalComponentUsage::CpuPackageTemperature),
  );
  provider(
    &mut report,
    "Super I/O",
    snapshot.and_then(|sample| sample.optional_sensor_providers.motherboard_sensors),
    guidance_reason(ExternalComponentUsage::MotherboardSensors),
  );
  field(
    &mut report,
    "Platform thermal zones",
    providers.thermal_zones.then_some("Available"),
  );
  let gpus = snapshot.map_or(&[][..], |sample| sample.gpus.as_slice());
  for (label, source) in [
    ("NVIDIA NVAPI", "NVAPI"),
    ("AMD ADL", "ADL"),
    ("Windows GPU performance counters", "PDH"),
    ("AMD DRM/hwmon", "DRM (AMD)"),
    ("intel_gpu_top", "DRM (Intel)"),
    ("macOS IOKit", "IOKit"),
  ] {
    let observed = gpus.iter().any(|gpu| {
      gpu.gpu_source == source
        && (gpu.gpu_usage.is_some() || gpu.gpu_temperature.is_some())
    });
    field(&mut report, label, observed.then_some("Available"));
  }
  field(
    &mut report,
    "smartctl (recorded guidance)",
    providers
      .smartctl_guidance
      .map(|reason| format!("Unavailable ({})", reason_text(reason)))
      .as_deref(),
  );
  field(
    &mut report,
    "SwitchBot Meter",
    providers.switchbot.then_some("Available"),
  );
  let external = evidence.external_sensor_devices;
  for (label, listed) in [
    ("Linux nzxt-kraken2 hwmon", external.nzxt_kraken2_listed),
    ("Linux corsair-psu hwmon", external.corsair_psu_listed),
    (
      "Windows NZXT Kraken Elite HID",
      external.nzxt_kraken_elite_listed,
    ),
  ] {
    field(&mut report, label, listed.then_some("Available"));
  }

  report.push_str("\n## Readings available to the app\n\n");
  let readings = [
    (
      "CPU temperature",
      snapshot.is_some_and(|sample| sample.cpu_temperature.is_some()),
    ),
    (
      "CPU power",
      snapshot.is_some_and(|sample| sample.power_draw.cpu_watts.is_some()),
    ),
    ("Thermal zone temperatures", providers.thermal_zones),
    ("GPU usage", gpus.iter().any(|gpu| gpu.gpu_usage.is_some())),
    (
      "GPU temperature",
      gpus.iter().any(|gpu| gpu.gpu_temperature.is_some()),
    ),
    (
      "Motherboard temperatures",
      snapshot.is_some_and(|sample| !sample.motherboard_temperatures.is_empty()),
    ),
    (
      "Motherboard fans",
      snapshot.is_some_and(|sample| {
        sample
          .motherboard_fan_speeds
          .iter()
          .any(|fan| fan.status != FanSpeedStatus::Invalid && fan.rpm.is_some())
      }),
    ),
    (
      "External cooling device readings",
      external.cooling_readings,
    ),
    ("External power device readings", external.power_readings),
  ];
  for (label, visible) in readings {
    field(&mut report, label, visible.then_some("Yes"));
  }
  field(
    &mut report,
    "Storage Health records",
    evidence
      .storage_records
      .map(|present| if present { "Yes" } else { "No" }),
  );
  report
}

fn super_io_identification(snapshot: &MetricsSnapshot) -> Option<&str> {
  // Report only the identification normal monitoring already publishes.
  snapshot
    .super_io_identification
    .as_ref()
    .map(|identification| match identification {
      SuperIoIdentification::Chip(chip) => chip.as_str(),
      SuperIoIdentification::NuvotonFamily => "Nuvoton (family only)",
    })
}

fn provider<R: Into<NotAnsweredReason>>(
  report: &mut String,
  label: &str,
  outcome: Option<ProviderAttemptOutcome<R>>,
  guidance: Option<ExternalComponentReasonKind>,
) {
  field(report, label, Some(&provider_status(outcome, guidance)));
}

fn provider_status<R: Into<NotAnsweredReason>>(
  outcome: Option<ProviderAttemptOutcome<R>>,
  guidance: Option<ExternalComponentReasonKind>,
) -> String {
  match outcome {
    Some(ProviderAttemptOutcome::Answered) => "Available".to_owned(),
    Some(ProviderAttemptOutcome::Pending) => "Pending".to_owned(),
    Some(ProviderAttemptOutcome::NotAnswered(reason)) => {
      let NotAnsweredReason { text, component } = reason.into();
      match guidance.filter(|_| component) {
        Some(kind) => format!("Unavailable ({text}; {})", reason_text(kind)),
        None => format!("Unavailable ({text})"),
      }
    }
    None => "Not recorded".to_owned(),
  }
}

/// A provider's typed reason as the report prints it.
struct NotAnsweredReason {
  text: &'static str,
  /// An external component is unavailable, so the recorded guidance can say
  /// why. Other reasons come from the hardware and are already complete.
  component: bool,
}

const SERVICE_UNAVAILABLE: NotAnsweredReason = NotAnsweredReason {
  text: "sensor service unavailable",
  component: true,
};
const PAWNIO_UNAVAILABLE: NotAnsweredReason = NotAnsweredReason {
  text: "PawnIO or its module unavailable",
  component: true,
};

const fn hardware_reason(text: &'static str) -> NotAnsweredReason {
  NotAnsweredReason {
    text,
    component: false,
  }
}

impl From<CpuTemperatureNotAnswered> for NotAnsweredReason {
  fn from(reason: CpuTemperatureNotAnswered) -> Self {
    match reason {
      CpuTemperatureNotAnswered::ServiceUnavailable => SERVICE_UNAVAILABLE,
      CpuTemperatureNotAnswered::PawnIoUnavailable => PAWNIO_UNAVAILABLE,
      CpuTemperatureNotAnswered::UnsupportedCpu => hardware_reason("CPU not supported"),
      CpuTemperatureNotAnswered::AccessFailed => {
        hardware_reason("hardware access failed")
      }
    }
  }
}

impl From<MotherboardNotAnswered> for NotAnsweredReason {
  fn from(reason: MotherboardNotAnswered) -> Self {
    match reason {
      MotherboardNotAnswered::ServiceUnavailable => SERVICE_UNAVAILABLE,
      MotherboardNotAnswered::PawnIoUnavailable => PAWNIO_UNAVAILABLE,
      MotherboardNotAnswered::NoChip => hardware_reason("no chip found"),
      MotherboardNotAnswered::UnrecognizedChip(ConfigurationSequence::NuvotonLineage) => {
        hardware_reason("chip not recognized, Winbond/Nuvoton configuration sequence")
      }
      MotherboardNotAnswered::UnrecognizedChip(ConfigurationSequence::Ite) => {
        hardware_reason("chip not recognized, ITE configuration sequence")
      }
      MotherboardNotAnswered::Refused => {
        hardware_reason("chip recognized, but its state is not supported")
      }
      MotherboardNotAnswered::AccessFailed => hardware_reason("hardware access failed"),
    }
  }
}

fn reason_text(reason: ExternalComponentReasonKind) -> &'static str {
  match reason {
    ExternalComponentReasonKind::Missing => "component missing",
    ExternalComponentReasonKind::Permission => "access denied",
    ExternalComponentReasonKind::Misconfigured => "invalid or unsupported configuration",
    ExternalComponentReasonKind::Failed => "provider failed",
  }
}

fn field(report: &mut String, label: &str, value: Option<&str>) {
  let value = value
    .unwrap_or_default()
    .split_whitespace()
    .collect::<Vec<_>>()
    .join(" ");
  let value = if value.is_empty() {
    "Not recorded"
  } else {
    &value
  };
  // Keep inventory text literal in Markdown and prevent it adding rows or links.
  let escaped = value
    .replace('&', "&amp;")
    .replace('<', "&lt;")
    .replace('>', "&gt;")
    .replace('\\', "\\\\")
    .replace('[', "\\[")
    .replace(']', "\\]")
    .replace('`', "\\`")
    .replace('*', "\\*")
    .replace('_', "\\_");
  let _ = writeln!(report, "- {label}: {escaped}");
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::models::hardware::{CpuInfo, GraphicInfo, MotherboardInfo};
  use hardviz_core::models::{
    ExternalComponentGuidanceCandidate, GpuClockLimits, GpuClocks, GpuMetric,
    MotherboardTemperature, OptionalSensorProviderOutcomes, PowerDraw,
  };

  #[test]
  fn report_only_exports_models_enumerated_diagnostics_and_reading_presence() {
    let inventory = SysInfo {
      cpu: Some(CpuInfo {
        name: "Example CPU".into(),
        vendor: "Example".into(),
        core_count: 8,
        clock: 5432,
        clock_unit: "MHz".into(),
        cpu_name: "internal CPU description".into(),
      }),
      memory: None,
      gpus: Some(vec![GraphicInfo {
        id: "private PCI identifier".into(),
        name: "Example GPU".into(),
        vendor_name: "Example".into(),
        clock: 7654,
        memory_size: "private memory size".into(),
        memory_size_dedicated: String::new(),
        core_count: None,
      }]),
      storage: vec![],
      motherboard: Some(MotherboardInfo {
        manufacturer: "Example vendor".into(),
        product: "Example board".into(),
        version: String::new(),
        serial_number: "PRIVATE-SERIAL".into(),
        bios_vendor: "private BIOS vendor".into(),
        bios_version: String::new(),
        bios_release_date: String::new(),
      }),
    };
    let mut snapshot = MetricsSnapshot {
      cpu_usage: 43.21,
      memory_usage: 12.34,
      processors_usage: vec![],
      gpus: vec![GpuMetric {
        gpu_id: "private GPU id".into(),
        gpu_name: "Example GPU".into(),
        gpu_usage: Some(56.78),
        gpu_temperature: None,
        gpu_source: "NVAPI".into(),
        gpu_dedicated_memory_usage_kb: None,
        gpu_cooler_level: None,
        gpu_clocks: GpuClocks::default(),
        gpu_clock_limits: GpuClockLimits::default(),
      }],
      power_draw: PowerDraw { cpu_watts: Some(78.91), ..Default::default() },
      cpu_power_support: Default::default(),
      cpu_fastest_core_clock_mhz: None,
      processes: vec![],
      process_gpu_collected_seconds: 0.0,
      cpu_temperature: Some(54.32),
      cpu_package_thermal_status: None,
      sensor_temperatures: vec![],
      motherboard_temperatures: vec![MotherboardTemperature {
        name: "private sensor label".into(),
        temperature: 65.43,
        source: "NCT6799D / Super I/O".into(),
      }],
      motherboard_fan_speeds: vec![],
      motherboard_fan_support: Default::default(),
      super_io_identification: Some(SuperIoIdentification::Chip("NCT6799D".into())),
      external_component_guidance_candidates: vec![
        ExternalComponentGuidanceCandidate::pawnio_cpu_package_temperature(
          r"Access denied on PRIVATE-HOST for PRIVATE-USER at C:\private\sensor.dll (00:11:22:33:44:55)".into(),
        ),
      ],
      optional_sensor_providers: OptionalSensorProviderOutcomes {
        cpu_package_temperature: Some(ProviderAttemptOutcome::NotAnswered(
          CpuTemperatureNotAnswered::PawnIoUnavailable,
        )),
        motherboard_sensors: Some(ProviderAttemptOutcome::Answered),
      },
    };

    let report = render(
      "1.2.3",
      &ReportEvidence {
        inventory: (&inventory).into(),
        storage_records: Some(false),
        ..Default::default()
      },
      Some(&snapshot),
      ProviderEvidence {
        smartctl_guidance: Some(ExternalComponentReasonKind::Missing),
        ..Default::default()
      },
    );
    for expected in [
      "CPU model: Example CPU",
      "GPU models: Example GPU",
      "Motherboard vendor: Example vendor",
      "Motherboard model: Example board",
      "Super I/O identification: NCT6799D",
      "PawnIO CPU package temperature: Unavailable (PawnIO or its module unavailable; access denied)",
      "CPU temperature: Yes",
      "CPU power: Yes",
      "Motherboard temperatures: Yes",
      "Motherboard fans: Not recorded",
      "Thermal zone temperatures: Not recorded",
      "GPU temperature: Not recorded",
      "Storage Health records: No",
      "smartctl (recorded guidance): Unavailable (component missing)",
    ] {
      assert!(report.contains(expected), "{expected}\n{report}");
    }
    for excluded in [
      "PRIVATE-SERIAL",
      "PRIVATE-HOST",
      "PRIVATE-USER",
      "sensor.dll",
      "00:11:22:33:44:55",
      "private ",
      "5432",
      "7654",
      "43.21",
      "12.34",
      "56.78",
      "78.91",
      "54.32",
      "65.43",
    ] {
      assert!(!report.contains(excluded), "{excluded}\n{report}");
    }
    snapshot.super_io_identification = Some(SuperIoIdentification::NuvotonFamily);
    assert_eq!(
      super_io_identification(&snapshot),
      Some("Nuvoton (family only)")
    );
    // The source text of a reading never decides the identification.
    snapshot.super_io_identification = None;
    assert_eq!(super_io_identification(&snapshot), None);
  }

  #[test]
  fn every_not_answered_reason_is_named_without_guidance() {
    use ConfigurationSequence::{Ite, NuvotonLineage};

    let line = |status: String| {
      let mut report = String::new();
      field(&mut report, "Provider", Some(&status));
      report
    };
    for (reason, expected) in [
      (
        CpuTemperatureNotAnswered::ServiceUnavailable,
        "sensor service unavailable",
      ),
      (
        CpuTemperatureNotAnswered::PawnIoUnavailable,
        "PawnIO or its module unavailable",
      ),
      (
        CpuTemperatureNotAnswered::UnsupportedCpu,
        "CPU not supported",
      ),
      (
        CpuTemperatureNotAnswered::AccessFailed,
        "hardware access failed",
      ),
    ] {
      assert_eq!(
        line(provider_status(
          Some(ProviderAttemptOutcome::NotAnswered(reason)),
          None
        )),
        format!("- Provider: Unavailable ({expected})\n")
      );
    }
    for (reason, expected) in [
      (
        MotherboardNotAnswered::ServiceUnavailable,
        "sensor service unavailable",
      ),
      (
        MotherboardNotAnswered::PawnIoUnavailable,
        "PawnIO or its module unavailable",
      ),
      (MotherboardNotAnswered::NoChip, "no chip found"),
      (
        MotherboardNotAnswered::UnrecognizedChip(NuvotonLineage),
        "chip not recognized, Winbond/Nuvoton configuration sequence",
      ),
      (
        MotherboardNotAnswered::UnrecognizedChip(Ite),
        "chip not recognized, ITE configuration sequence",
      ),
      (
        MotherboardNotAnswered::Refused,
        "chip recognized, but its state is not supported",
      ),
      (
        MotherboardNotAnswered::AccessFailed,
        "hardware access failed",
      ),
    ] {
      assert_eq!(
        line(provider_status(
          Some(ProviderAttemptOutcome::NotAnswered(reason)),
          None
        )),
        format!("- Provider: Unavailable ({expected})\n")
      );
    }
  }

  #[test]
  fn guidance_explains_only_an_unavailable_component() {
    let status = |reason| {
      provider_status(
        Some(ProviderAttemptOutcome::NotAnswered(reason)),
        Some(ExternalComponentReasonKind::Missing),
      )
    };
    assert_eq!(
      status(MotherboardNotAnswered::ServiceUnavailable),
      "Unavailable (sensor service unavailable; component missing)"
    );
    assert_eq!(
      status(MotherboardNotAnswered::NoChip),
      "Unavailable (no chip found)"
    );
  }

  #[test]
  fn report_keeps_cached_evidence_before_the_monitor_starts() {
    let evidence = ReportEvidenceCache(Mutex::new(ReportEvidence {
      inventory: ReportInventory {
        cpu_model: Some("Example CPU".into()),
        ..Default::default()
      },
      storage_records: Some(true),
      ..Default::default()
    }));
    let report = build(
      "1.2.3",
      &evidence,
      &WorkersState::default(),
      &ExternalComponentGuidanceState::default(),
    )
    .unwrap();

    assert!(report.contains("CPU model: Example CPU"));
    assert!(report.contains("Storage Health records: Yes"));
    assert!(report.contains("PawnIO CPU package temperature: Not recorded"));
    assert!(report.contains("CPU temperature: Not recorded"));
  }

  mod external_sensor_devices {
    use super::*;
    use crate::enums::settings::TemperatureUnit;
    use crate::services::external_sensor_device_service;
    use hardviz_core::collector::ExternalSensorDeviceCollector;
    use hardviz_core::models::{
      ExternalSensorChannel, ExternalSensorChannelRole, ExternalSensorDevice,
      ExternalSensorDeviceAvailability, ExternalSensorDeviceKey,
      ExternalSensorDeviceUnavailableReason, MotherboardFanSpeed, SensorSupport,
    };
    use hardviz_core::providers::external_sensor_device::ExternalSensorDeviceProvider;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    const EXTERNAL_LINES: [&str; 5] = [
      "Linux nzxt-kraken2 hwmon",
      "Linux corsair-psu hwmon",
      "Windows NZXT Kraken Elite HID",
      "External cooling device readings",
      "External power device readings",
    ];

    fn kraken() -> ExternalSensorDevice {
      ExternalSensorDevice::new(
        ExternalSensorDeviceKey::new("linux-hid:0003:1E71:170E.0003"),
        ExternalSensorDeviceProviderKind::LinuxNzxtKraken2Hwmon,
        ExternalSensorDeviceKind::Cooler,
        "NZXT Kraken X42–X72",
        "kraken2 / Linux hwmon",
        ExternalSensorDeviceAvailability::Available,
        [
          ExternalSensorChannel {
            role: ExternalSensorChannelRole::Coolant,
            quantity: ExternalSensorQuantity::Temperature(ExternalSensorValue::Reading(
              31.7,
            )),
          },
          ExternalSensorChannel {
            role: ExternalSensorChannelRole::Pump,
            quantity: ExternalSensorQuantity::RotationalSpeed(
              ExternalSensorValue::Reading(2817),
            ),
          },
        ],
      )
      .unwrap()
    }

    fn kraken_elite() -> ExternalSensorDevice {
      ExternalSensorDevice::new(
        ExternalSensorDeviceKey::new("windows-hid:synthetic-kraken-elite"),
        ExternalSensorDeviceProviderKind::WindowsNzxtKrakenEliteHid,
        ExternalSensorDeviceKind::Cooler,
        "NZXT Kraken 2023 Elite",
        "CAM status report / Windows HID",
        ExternalSensorDeviceAvailability::Unavailable {
          reason: ExternalSensorDeviceUnavailableReason::AwaitingFreshReadings,
        },
        [ExternalSensorChannel {
          role: ExternalSensorChannelRole::Coolant,
          quantity: ExternalSensorQuantity::Temperature(ExternalSensorValue::Unavailable),
        }],
      )
      .unwrap()
    }

    fn psu(
      suffix: &str,
      availability: ExternalSensorDeviceAvailability,
      watts: ExternalSensorValue<f32>,
    ) -> ExternalSensorDevice {
      ExternalSensorDevice::new(
        ExternalSensorDeviceKey::new(format!("linux-hid:0003:1B1C:1C05.{suffix}")),
        ExternalSensorDeviceProviderKind::LinuxCorsairPsuHwmon,
        ExternalSensorDeviceKind::PowerSupply,
        "Corsair HX750i",
        "corsairpsu / Linux hwmon",
        availability,
        [ExternalSensorChannel {
          role: ExternalSensorChannelRole::TotalOutput,
          quantity: ExternalSensorQuantity::Power(watts),
        }],
      )
      .unwrap()
    }

    fn collection(devices: Vec<ExternalSensorDevice>) -> ExternalSensorDeviceCollection {
      ExternalSensorDeviceCollection {
        platform_support: SensorSupport::Supported,
        enumeration: ExternalSensorDeviceEnumeration::Complete,
        devices,
      }
    }

    fn pass(
      enumeration: ExternalSensorDeviceEnumeration,
      devices: Vec<ExternalSensorDevice>,
    ) -> ExternalSensorDeviceCollection {
      ExternalSensorDeviceCollection {
        enumeration,
        ..collection(devices)
      }
    }

    /// The report after recording `passes` in order.
    fn report_after(passes: &[ExternalSensorDeviceCollection]) -> String {
      let evidence = ReportEvidenceCache::default();
      for collection in passes {
        evidence.record_external_sensor_devices(collection);
      }
      build(
        "1.2.3",
        &evidence,
        &WorkersState::default(),
        &ExternalComponentGuidanceState::default(),
      )
      .unwrap()
    }

    fn psu_reading() -> ExternalSensorDevice {
      psu(
        "0007",
        ExternalSensorDeviceAvailability::Available,
        ExternalSensorValue::Reading(312.5),
      )
    }

    fn motherboard_snapshot() -> MetricsSnapshot {
      MetricsSnapshot {
        cpu_usage: 0.0,
        memory_usage: 0.0,
        processors_usage: vec![],
        gpus: vec![],
        power_draw: PowerDraw::default(),
        cpu_power_support: Default::default(),
        cpu_fastest_core_clock_mhz: None,
        processes: vec![],
        process_gpu_collected_seconds: 0.0,
        cpu_temperature: None,
        cpu_package_thermal_status: None,
        sensor_temperatures: vec![],
        motherboard_temperatures: vec![MotherboardTemperature {
          name: "SYSTIN".into(),
          temperature: 36.0,
          source: "NCT6799D / Super I/O".into(),
        }],
        motherboard_fan_speeds: vec![MotherboardFanSpeed {
          name: "CPU fan".into(),
          rpm: Some(980),
          status: FanSpeedStatus::Active,
          source: "NCT6799D / Super I/O".into(),
        }],
        motherboard_fan_support: SensorSupport::Supported,
        super_io_identification: Some(SuperIoIdentification::Chip("NCT6799D".into())),
        external_component_guidance_candidates: vec![],
        optional_sensor_providers: OptionalSensorProviderOutcomes {
          cpu_package_temperature: None,
          motherboard_sensors: Some(ProviderAttemptOutcome::Answered),
        },
      }
    }

    fn render_with(
      snapshot: Option<&MetricsSnapshot>,
      external: Option<&ExternalSensorDeviceCollection>,
    ) -> String {
      let evidence = ReportEvidence {
        external_sensor_devices: external.map(Into::into).unwrap_or_default(),
        ..Default::default()
      };
      render("1.2.3", &evidence, snapshot, ProviderEvidence::default())
    }

    fn line<'a>(report: &'a str, label: &str) -> &'a str {
      let prefix = format!("- {label}: ");
      report
        .lines()
        .find(|line| line.starts_with(&prefix))
        .unwrap_or_else(|| panic!("{label} missing\n{report}"))
    }

    /// Counts provider samples, to prove opening the report reads nothing.
    struct CountingProvider(Arc<AtomicUsize>);

    impl ExternalSensorDeviceProvider for CountingProvider {
      fn sample(&mut self) -> Result<Vec<ExternalSensorDevice>, String> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(vec![kraken()])
      }
    }

    #[test]
    fn an_external_device_leaves_the_motherboard_and_super_io_lines_and_adds_only_presence_lines()
     {
      let snapshot = motherboard_snapshot();
      let external = collection(vec![
        kraken(),
        psu(
          "0007",
          ExternalSensorDeviceAvailability::Available,
          ExternalSensorValue::Reading(312.5),
        ),
        psu(
          "0008",
          ExternalSensorDeviceAvailability::Available,
          ExternalSensorValue::Reading(287.25),
        ),
      ]);

      let without = render_with(Some(&snapshot), None);
      let with = render_with(Some(&snapshot), Some(&external));

      for label in [
        "Super I/O identification",
        "Super I/O",
        "Motherboard temperatures",
        "Motherboard fans",
        "CPU power",
      ] {
        assert_eq!(line(&without, label), line(&with, label), "{label}");
      }
      assert_eq!(
        line(&with, "Super I/O identification"),
        "- Super I/O identification: NCT6799D"
      );

      let changed: Vec<_> = without
        .lines()
        .zip(with.lines())
        .filter(|(before, after)| before != after)
        .map(|(_, after)| after)
        .collect();
      assert_eq!(without.lines().count(), with.lines().count());
      assert_eq!(
        changed,
        [
          "- Linux nzxt-kraken2 hwmon: Available",
          "- Linux corsair-psu hwmon: Available",
          "- External cooling device readings: Yes",
          "- External power device readings: Yes",
        ]
      );

      // Presence only: no key, reading value or device count.
      for excluded in [
        "linux-hid",
        "1C05",
        "170E",
        "31.7",
        "2817",
        "312.5",
        "287.25",
      ] {
        assert!(!with.contains(excluded), "{excluded}\n{with}");
      }
    }

    #[test]
    fn an_external_device_never_turns_motherboard_readings_on() {
      let external = collection(vec![kraken()]);

      let report = render_with(None, Some(&external));

      assert_eq!(
        line(&report, "Super I/O identification"),
        "- Super I/O identification: Not recorded"
      );
      assert_eq!(
        line(&report, "Motherboard fans"),
        "- Motherboard fans: Not recorded"
      );
      assert_eq!(
        line(&report, "Motherboard temperatures"),
        "- Motherboard temperatures: Not recorded"
      );
      assert_eq!(
        line(&report, "External cooling device readings"),
        "- External cooling device readings: Yes"
      );
    }

    #[test]
    fn a_listed_device_without_values_is_available_without_readings() {
      let external = collection(vec![psu(
        "0007",
        ExternalSensorDeviceAvailability::Unavailable {
          reason: ExternalSensorDeviceUnavailableReason::NotResponding,
        },
        ExternalSensorValue::Unavailable,
      )]);

      let report = render_with(None, Some(&external));

      assert_eq!(
        line(&report, "Linux corsair-psu hwmon"),
        "- Linux corsair-psu hwmon: Available"
      );
      assert_eq!(
        line(&report, "External power device readings"),
        "- External power device readings: Not recorded"
      );
      assert_eq!(
        line(&report, "Linux nzxt-kraken2 hwmon"),
        "- Linux nzxt-kraken2 hwmon: Not recorded"
      );
    }

    #[test]
    fn nothing_is_recorded_before_a_read_and_opening_the_report_reads_nothing() {
      let reads = Arc::new(AtomicUsize::new(0));
      let workers = WorkersState::default();
      workers
        .external_sensor_devices
        .lock()
        .unwrap()
        .replace(Arc::new(ExternalSensorDeviceCollector::new(vec![
          Box::new(CountingProvider(Arc::clone(&reads))),
        ])));

      let report = build(
        "1.2.3",
        &ReportEvidenceCache::default(),
        &workers,
        &ExternalComponentGuidanceState::default(),
      )
      .unwrap();

      assert_eq!(reads.load(Ordering::SeqCst), 0);
      for label in EXTERNAL_LINES {
        assert_eq!(line(&report, label), format!("- {label}: Not recorded"));
      }
    }

    #[tokio::test]
    async fn a_successful_panel_read_records_presence_for_the_report() {
      let reads = Arc::new(AtomicUsize::new(0));
      let collector = Arc::new(ExternalSensorDeviceCollector::new(vec![Box::new(
        CountingProvider(Arc::clone(&reads)),
      )]));
      let evidence = ReportEvidenceCache::default();

      external_sensor_device_service::get_external_sensor_devices(
        Some(collector),
        TemperatureUnit::Celsius,
        &evidence,
      )
      .await
      .unwrap();
      let report = build(
        "1.2.3",
        &evidence,
        &WorkersState::default(),
        &ExternalComponentGuidanceState::default(),
      )
      .unwrap();

      assert_eq!(reads.load(Ordering::SeqCst), 1);
      assert!(report.contains("- Linux nzxt-kraken2 hwmon: Available"));
      assert!(report.contains("- External cooling device readings: Yes"));
      assert!(report.contains("- Linux corsair-psu hwmon: Not recorded"));
      assert!(report.contains("- External power device readings: Not recorded"));
    }

    #[test]
    fn a_failed_pass_keeps_the_evidence_of_the_last_pass() {
      use ExternalSensorDeviceEnumeration::{Complete, Failed};

      let report = report_after(&[
        pass(Complete, vec![kraken(), kraken_elite(), psu_reading()]),
        pass(Failed, vec![]),
      ]);

      for label in EXTERNAL_LINES {
        assert!(!line(&report, label).ends_with("Not recorded"), "{label}");
      }
    }

    #[test]
    fn a_partial_pass_adds_to_the_evidence_without_erasing_it() {
      use ExternalSensorDeviceEnumeration::{Complete, Partial};

      let report = report_after(&[
        pass(Complete, vec![psu_reading()]),
        pass(Partial, vec![kraken(), kraken_elite()]),
      ]);

      for label in EXTERNAL_LINES {
        assert!(!line(&report, label).ends_with("Not recorded"), "{label}");
      }
    }

    #[test]
    fn a_complete_pass_replaces_the_evidence() {
      use ExternalSensorDeviceEnumeration::Complete;

      let report = report_after(&[
        pass(Complete, vec![kraken(), psu_reading()]),
        pass(Complete, vec![kraken()]),
      ]);

      assert_eq!(
        line(&report, "Linux nzxt-kraken2 hwmon"),
        "- Linux nzxt-kraken2 hwmon: Available"
      );
      assert_eq!(
        line(&report, "Linux corsair-psu hwmon"),
        "- Linux corsair-psu hwmon: Not recorded"
      );
      assert_eq!(
        line(&report, "External power device readings"),
        "- External power device readings: Not recorded"
      );
    }

    #[test]
    fn a_listed_kraken_elite_without_readings_records_presence_only() {
      use ExternalSensorDeviceEnumeration::Complete;

      let report = report_after(&[pass(Complete, vec![kraken_elite()])]);

      assert_eq!(
        line(&report, "Windows NZXT Kraken Elite HID"),
        "- Windows NZXT Kraken Elite HID: Available"
      );
      assert_eq!(
        line(&report, "External cooling device readings"),
        "- External cooling device readings: Not recorded"
      );
    }
  }
}
