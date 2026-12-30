//! What the hardware compatibility report says. It holds models, which sensors
//! answered and why others did not: never a reading, a serial number or an error
//! text.

use std::fmt::Write as _;

use hardviz_core::models::{
  ConfigurationSequence, CpuTemperatureNotAnswered, ExternalComponentReasonKind,
  ExternalComponentUsage, ExternalSensorDeviceCollection,
  ExternalSensorDeviceEnumeration, ExternalSensorDeviceKind,
  ExternalSensorDeviceProviderKind, ExternalSensorQuantity, ExternalSensorValue,
  FanSpeedStatus, MetricsSnapshot, MotherboardNotAnswered, ProviderAttemptOutcome,
  SuperIoIdentification,
};

use crate::live::Inventory;

/// What the providers found out so far, beside the snapshots. Asking for it does
/// not read a sensor.
#[derive(Debug, Clone, Copy, Default)]
pub struct Evidence {
  pub has_thermal_zones: bool,
  /// Why smartctl last failed to answer since the app started. A later check that
  /// works does not clear it.
  pub smartctl: Option<ExternalComponentReasonKind>,
  pub has_room_sensor: bool,
  pub devices: DeviceEvidence,
}

/// Which providers of USB coolers and power supplies listed a device, and whether
/// one of each kind had a reading.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DeviceEvidence {
  nzxt_kraken2_listed: bool,
  corsair_psu_listed: bool,
  nzxt_kraken_elite_listed: bool,
  cooling_readings: bool,
  power_readings: bool,
}

impl From<&ExternalSensorDeviceCollection> for DeviceEvidence {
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

impl DeviceEvidence {
  /// A provider that did not answer says nothing about its devices, so only a
  /// complete pass forgets what an earlier one saw.
  pub fn record(&mut self, collection: &ExternalSensorDeviceCollection) {
    let seen = Self::from(collection);
    *self = match collection.enumeration {
      ExternalSensorDeviceEnumeration::Complete => seen,
      ExternalSensorDeviceEnumeration::Partial => Self {
        nzxt_kraken2_listed: self.nzxt_kraken2_listed || seen.nzxt_kraken2_listed,
        corsair_psu_listed: self.corsair_psu_listed || seen.corsair_psu_listed,
        nzxt_kraken_elite_listed: self.nzxt_kraken_elite_listed
          || seen.nzxt_kraken_elite_listed,
        cooling_readings: self.cooling_readings || seen.cooling_readings,
        power_readings: self.power_readings || seen.power_readings,
      },
      ExternalSensorDeviceEnumeration::Failed => *self,
    };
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

/// The report from what the app already knows, in English because it is meant for
/// a public issue.
pub fn render(
  inventory: &Inventory,
  snapshot: Option<&MetricsSnapshot>,
  evidence: Evidence,
) -> String {
  let mut report = String::from("# Hardware Compatibility Report\n\n");
  let gpus = inventory.gpus.ready().map(|gpus| {
    let names: Vec<_> = gpus.iter().map(|gpu| gpu.name.as_str()).collect();
    names.join(", ")
  });
  let board = inventory.motherboard.ready();
  for (label, value) in [
    ("App version", Some(env!("CARGO_PKG_VERSION"))),
    ("OS family", Some(std::env::consts::OS)),
    (
      "OS version",
      inventory.platform.ready().map(|os| os.version.as_str()),
    ),
    ("CPU architecture", Some(std::env::consts::ARCH)),
    (
      "CPU model",
      inventory.cpu.ready().map(|cpu| cpu.info.name.as_str()),
    ),
    ("GPU models", gpus.as_deref()),
    (
      "Motherboard vendor",
      board.map(|board| board.manufacturer.as_str()),
    ),
    (
      "Motherboard model",
      board.map(|board| board.product.as_str()),
    ),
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
    evidence.has_thermal_zones.then_some("Available"),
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
    evidence
      .smartctl
      .map(|reason| format!("Unavailable ({})", reason_text(reason)))
      .as_deref(),
  );
  field(
    &mut report,
    "SwitchBot Meter",
    evidence.has_room_sensor.then_some("Available"),
  );

  let devices = evidence.devices;
  for (label, listed) in [
    ("Linux nzxt-kraken2 hwmon", devices.nzxt_kraken2_listed),
    ("Linux corsair-psu hwmon", devices.corsair_psu_listed),
    (
      "Windows NZXT Kraken Elite HID",
      devices.nzxt_kraken_elite_listed,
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
    ("Thermal zone temperatures", evidence.has_thermal_zones),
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
    ("External cooling device readings", devices.cooling_readings),
    ("External power device readings", devices.power_readings),
  ];
  for (label, visible) in readings {
    field(&mut report, label, visible.then_some("Yes"));
  }
  field(
    &mut report,
    "Storage Health records",
    inventory.storage_health.ready().map(|health| {
      if health.records.is_empty() {
        "No"
      } else {
        "Yes"
      }
    }),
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
  use hardviz_core::models::{
    ExternalComponentGuidanceCandidate, MotherboardTemperature,
    OptionalSensorProviderOutcomes, PowerDraw, hardware::MotherboardInfo,
  };

  use super::*;
  use crate::{backend::StorageHealth, live::Loadable};

  fn snapshot() -> MetricsSnapshot {
    MetricsSnapshot {
      cpu_usage: 43.21,
      cpu_fastest_core_clock_mhz: Some(5432),
      memory_usage: 12.34,
      processors_usage: vec![],
      gpus: vec![],
      power_draw: PowerDraw {
        cpu_watts: Some(78.91),
        ..Default::default()
      },
      cpu_power_support: Default::default(),
      processes: vec![],
      process_gpu_collected_seconds: 0.,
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
          r"Access denied on PRIVATE-HOST at C:\private\sensor.dll".into(),
        ),
      ],
      optional_sensor_providers: OptionalSensorProviderOutcomes {
        cpu_package_temperature: Some(ProviderAttemptOutcome::NotAnswered(
          CpuTemperatureNotAnswered::PawnIoUnavailable,
        )),
        motherboard_sensors: Some(ProviderAttemptOutcome::Answered),
      },
    }
  }

  #[test]
  fn it_tells_models_and_answers_but_no_readings_or_identifiers() {
    let mut inventory = Inventory::empty();
    inventory.motherboard = Loadable::Ready(MotherboardInfo {
      manufacturer: "Example vendor".into(),
      product: "Example_board".into(),
      version: String::new(),
      serial_number: "PRIVATE-SERIAL".into(),
      bios_vendor: "private BIOS vendor".into(),
      bios_version: String::new(),
      bios_release_date: String::new(),
    });
    inventory.storage_health = Loadable::Ready(StorageHealth::default());
    let evidence = Evidence {
      smartctl: Some(ExternalComponentReasonKind::Missing),
      ..Evidence::default()
    };
    let report = render(&inventory, Some(&snapshot()), evidence);
    for line in [
      "- CPU model: Not recorded",
      "- Motherboard vendor: Example vendor",
      r"- Motherboard model: Example\_board",
      "- Super I/O identification: NCT6799D",
      "- PawnIO CPU package temperature: Unavailable (PawnIO or its module unavailable; access denied)",
      "- Super I/O: Available",
      "- smartctl (recorded guidance): Unavailable (component missing)",
      "- CPU temperature: Yes",
      "- Motherboard temperatures: Yes",
      "- Motherboard fans: Not recorded",
      "- Storage Health records: No",
    ] {
      assert!(
        report.lines().any(|found| found == line),
        "{line}\n{report}"
      );
    }
    for left_out in [
      "PRIVATE",
      "private",
      "sensor.dll",
      "5432",
      "43.21",
      "12.34",
      "78.91",
      "54.32",
      "65.43",
    ] {
      assert!(!report.contains(left_out), "{left_out}\n{report}");
    }
  }

  #[test]
  fn a_device_is_only_forgotten_after_a_complete_look() {
    let collection = |enumeration| ExternalSensorDeviceCollection {
      enumeration,
      ..ExternalSensorDeviceCollection::unsupported()
    };
    let before = DeviceEvidence {
      corsair_psu_listed: true,
      ..DeviceEvidence::default()
    };
    for (enumeration, after) in [
      (ExternalSensorDeviceEnumeration::Failed, before),
      (ExternalSensorDeviceEnumeration::Partial, before),
      (
        ExternalSensorDeviceEnumeration::Complete,
        DeviceEvidence::default(),
      ),
    ] {
      let mut evidence = before;
      evidence.record(&collection(enumeration));
      assert_eq!(evidence, after);
    }
  }

  #[test]
  fn nothing_is_claimed_before_the_first_reading() {
    let report = render(&Inventory::empty(), None, Evidence::default());
    assert!(report.contains("- PawnIO CPU package temperature: Not recorded"));
    assert!(report.contains("- CPU temperature: Not recorded"));
    assert!(report.contains("- Storage Health records: Not recorded"));
  }

  #[test]
  fn guidance_explains_only_a_missing_component() {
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
}
