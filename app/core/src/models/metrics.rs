use super::{
  CpuTemperatureNotAnswered, ExternalComponentGuidanceCandidate, MotherboardNotAnswered,
  ProviderAttemptOutcome,
};

/// One GPU sample collected per physical GPU.
///
/// `None` means the metric is unavailable for this GPU vendor / platform.
#[derive(Debug, Clone, PartialEq)]
pub struct GpuSample {
  pub gpu_id: String,
  pub name: String,
  pub usage: Option<f32>,
  pub temperature: Option<f32>,
  pub dedicated_memory_kb: Option<f32>,
  pub cooler_level: Option<u32>,
  pub clocks: GpuClocks,
  pub clock_limits: GpuClockLimits,
  pub power: GpuPower,
  pub source: String,
}

/// One GPU's current clocks in MHz, as its driver reports them.
///
/// `None` means the driver gave no reading for that clock domain. `support`
/// tells a GPU whose clocks this app cannot read from one that has not
/// answered yet.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GpuClocks {
  pub support: SensorSupport,
  /// The graphics (core) clock.
  pub core_mhz: Option<u32>,
  pub memory_mhz: Option<u32>,
}

impl GpuClocks {
  /// A GPU sampled through a source that cannot read clocks.
  pub const UNSUPPORTED: Self = Self {
    support: SensorSupport::Unsupported,
    core_mhz: None,
    memory_mhz: None,
  };

  /// A driver that answers 0 MHz has no reading, so 0 becomes `None` instead
  /// of being shown as a stopped clock. Only a reading proves support.
  pub fn from_driver_mhz(core: Option<u32>, memory: Option<u32>) -> Self {
    let core_mhz = core.filter(|&mhz| mhz > 0);
    let memory_mhz = memory.filter(|&mhz| mhz > 0);
    Self {
      support: if core_mhz.is_some() || memory_mhz.is_some() {
        SensorSupport::Supported
      } else {
        SensorSupport::Unknown
      },
      core_mhz,
      memory_mhz,
    }
  }
}

/// Why a GPU is holding its clocks down, in terms that do not depend on the
/// vendor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GpuClockLimitReason {
  PowerLimit,
  Thermal,
  /// The hardware cut the clocks itself for a reason other than temperature,
  /// such as a power-supply signal.
  HardwareSlowdown,
  /// The voltage or reliability limit of the GPU or its board.
  VoltageReliability,
  /// A clock the user, an application or the display setup asked for.
  ClockSetting,
  /// Clocks follow another GPU in the same sync boost group.
  SyncBoost,
  Idle,
  /// The driver reports a reason this app does not know.
  Other,
}

/// One GPU's current clock limits.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum GpuClockLimits {
  /// The GPU has not answered.
  #[default]
  Unknown,
  /// This app cannot read the reasons from this GPU.
  Unsupported,
  /// The active reasons; empty when nothing limits the clocks.
  Reported(Vec<GpuClockLimitReason>),
}

/// The power one GPU and its board draw.
///
/// macOS reports the power of its one GPU for the whole system, in
/// [`PowerDraw::gpu_watts`].
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub enum GpuPower {
  /// The GPU has not answered.
  #[default]
  Unknown,
  /// This app cannot read this GPU's own power.
  Unsupported,
  Watts(f32),
}

/// One CCD slot in the current single-package topology. Slot numbers are
/// one-based register identities and stay fixed when a sibling is unavailable.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct CpuCcdTemperature {
  pub package_index: u8,
  pub ccd_slot: u8,
  pub temperature_celsius: Option<f32>,
}

/// One physical core's live temperature. The representative logical processor
/// and its group identify this slot only within the current topology.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct CpuCoreTemperature {
  pub processor_group: u16,
  pub logical_processor: u8,
  pub temperature_celsius: Option<f32>,
}

/// Live package-level Intel thermal and power-limitation status.
///
/// This value is present only when the package status register was read
/// successfully. The fields are current-state bits; sticky/log history bits
/// are intentionally not represented here.
#[derive(
  Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize,
)]
pub struct CpuPackageThermalStatus {
  /// Intel package Thermal Status (`0`).
  pub thermal_status: bool,
  /// Intel package PROCHOT# or FORCEPR# event status (`2`).
  pub prochot_or_forcepr_asserted: bool,
  /// Intel package Power Limitation Status (`10`).
  pub power_limitation_status: bool,
}

/// Live platform power readings in watts.
///
/// `package_watts`, when available, is the derived CPU + GPU + ANE total;
/// a CPU package-domain reading belongs in `cpu_watts`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PowerDraw {
  pub cpu_watts: Option<f32>,
  pub gpu_watts: Option<f32>,
  pub ane_watts: Option<f32>,
  pub package_watts: Option<f32>,
}

/// Whether the current hardware has a supported path for a sensor family.
///
/// This is deliberately separate from a reading: supported hardware may not
/// have produced a value yet, while an absent historical value does not prove
/// that the hardware is unsupported.
#[derive(
  Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize,
)]
pub enum SensorSupport {
  #[default]
  Unknown,
  Supported,
  Unsupported,
}

/// One sample of per-GPU metrics, normalized across vendors and platforms.
///
/// `None` indicates the metric is unavailable for this vendor/platform.
#[derive(Debug, Clone, PartialEq)]
pub struct GpuMetric {
  pub gpu_id: String,
  pub gpu_name: String,
  pub gpu_usage: Option<f32>,
  pub gpu_temperature: Option<f32>,
  pub gpu_source: String,
  pub gpu_dedicated_memory_usage_kb: Option<f32>,
  pub gpu_cooler_level: Option<u32>,
  pub gpu_clocks: GpuClocks,
  pub gpu_clock_limits: GpuClockLimits,
  pub gpu_power: GpuPower,
}

/// Availability state for best-effort live sensor sampling.
///
/// Unsupported means the platform or hardware path is not available by design.
/// Unavailable means the platform supports the path, but the current sample
/// could not produce user-visible values.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum SensorAvailability {
  #[default]
  Available,
  Unsupported {
    reason: String,
  },
  Unavailable {
    reason: String,
  },
}

impl SensorAvailability {
  pub fn unsupported(reason: impl Into<String>) -> Self {
    Self::Unsupported {
      reason: reason.into(),
    }
  }

  pub fn unavailable(reason: impl Into<String>) -> Self {
    Self::Unavailable {
      reason: reason.into(),
    }
  }
}

/// Runtime enablement decision for a native sensor path.
///
/// Prefer `Experimental` when an existing read-only access path recognizes the
/// hardware and an existing plausibility-gated decode can be attempted safely.
/// Use `Unsupported` when attempting the path would require guessing hardware
/// facts such as an address, register map, or chip selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SensorEnablement {
  Verified,
  Experimental,
  Unsupported,
}

/// One named temperature sensor reading (e.g. an ACPI thermal zone),
/// always in raw °C.
///
/// `name` is a short zone label such as `TZ00` or `CPUZ`. Presentation
/// conversion (Celsius/Fahrenheit) is the App's responsibility — Core
/// never reads the user's preferred unit.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SensorTemperature {
  pub name: String,
  pub temperature: f32,
}

/// One named motherboard temperature reading, always in raw degrees C.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct MotherboardTemperature {
  pub name: String,
  pub temperature: f32,
  pub source: String,
}

/// Display classification for one fan-speed reading.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum FanSpeedStatus {
  Active,
  Inactive,
  Invalid,
}

/// One named motherboard fan-speed reading.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct MotherboardFanSpeed {
  pub name: String,
  pub rpm: Option<u32>,
  pub status: FanSpeedStatus,
  pub source: String,
}

/// One motherboard voltage input, in raw millivolts at the measured chip pin.
///
/// `name` is the input's stable channel identity, bound to one register (for
/// a Super I/O supply pin, the vendor pin mnemonic such as `3VSB`). It never
/// names a motherboard rail, and no rail name may be derived from it. `source`
/// names the chip. An input that is read but has no value in this sample keeps
/// its slot, with `millivolts: None` and an `Unavailable` reason, so consumers
/// that depend on list position keep the later inputs in place. Raw ADC codes
/// are diagnostic only and are not part of the reading.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct MotherboardVoltage {
  pub name: String,
  pub millivolts: Option<u32>,
  pub availability: SensorAvailability,
  pub source: String,
}

impl MotherboardVoltage {
  /// A published reading.
  pub fn measured(
    name: impl Into<String>,
    millivolts: u32,
    source: impl Into<String>,
  ) -> Self {
    Self {
      name: name.into(),
      millivolts: Some(millivolts),
      availability: SensorAvailability::Available,
      source: source.into(),
    }
  }

  /// An input without a value in this sample, with the reason.
  pub fn unavailable(
    name: impl Into<String>,
    reason: impl Into<String>,
    source: impl Into<String>,
  ) -> Self {
    Self {
      name: name.into(),
      millivolts: None,
      availability: SensorAvailability::unavailable(reason),
      source: source.into(),
    }
  }
}

/// One round of motherboard sensor readings.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct MotherboardSensorSample {
  pub temperatures: Vec<MotherboardTemperature>,
  pub fan_speeds: Vec<MotherboardFanSpeed>,
  /// Voltage inputs, a kind separate from temperatures and fans: they never
  /// share labels or positions with them. Absent in replies from a sensor
  /// service that predates the field.
  #[serde(default)]
  pub voltages: Vec<MotherboardVoltage>,
  /// The Super I/O chip whose profile produced this sample. `None` when no
  /// Super I/O profile answered, and in replies from a sensor service that
  /// predates the field.
  #[serde(default)]
  pub super_io_identification: Option<SuperIoIdentification>,
}

/// How far the Super I/O profile that answered identifies its chip.
///
/// The report names the chip from this value; the `source` text of a reading
/// is display text and is never parsed for it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum SuperIoIdentification {
  /// The profile names the chip, for example `NCT6799D` or `IT8728F/EX`.
  Chip(String),
  /// The profile identifies only the Nuvoton family: its rows publish the
  /// generic Nuvoton source label because the chip ID does not settle the
  /// part name.
  NuvotonFamily,
}

/// One round of CPU / sensor temperature readings, always in raw °C.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct TemperatureSample {
  pub cpu_temperature: Option<f32>,
  pub sensor_temperatures: Vec<SensorTemperature>,
  pub cpu_package_thermal_status: Option<CpuPackageThermalStatus>,
  pub availability: SensorAvailability,
  pub guidance_candidates: Vec<ExternalComponentGuidanceCandidate>,
}

impl TemperatureSample {
  pub fn unsupported(reason: impl Into<String>) -> Self {
    Self {
      availability: SensorAvailability::unsupported(reason),
      ..Self::default()
    }
  }

  pub fn unavailable(reason: impl Into<String>) -> Self {
    Self {
      availability: SensorAvailability::unavailable(reason),
      ..Self::default()
    }
  }
}

#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct MotherboardSensorCollection {
  pub sample: MotherboardSensorSample,
  pub availability: SensorAvailability,
  pub fan_support: SensorSupport,
  pub guidance_candidates: Vec<ExternalComponentGuidanceCandidate>,
}

impl MotherboardSensorCollection {
  pub fn unsupported(reason: impl Into<String>) -> Self {
    Self {
      availability: SensorAvailability::unsupported(reason),
      fan_support: SensorSupport::Unsupported,
      ..Self::default()
    }
  }

  pub fn unavailable(reason: impl Into<String>) -> Self {
    Self {
      availability: SensorAvailability::unavailable(reason),
      fan_support: SensorSupport::Unknown,
      ..Self::default()
    }
  }

  /// Combine the collections of independent providers, keeping every
  /// reading in provider order. The result is available when any provider
  /// is; otherwise it carries the first unavailable reason, then the first
  /// unsupported one. Fans are supported when any provider supports them.
  #[cfg(any(target_os = "linux", test))]
  pub fn combine(collections: impl IntoIterator<Item = Self>) -> Self {
    let mut combined = Self::unsupported("No motherboard sensor provider");
    let mut first_unsupported = None;
    let mut first_unavailable = None;
    let mut available = false;
    let mut fan_support = SensorSupport::Unsupported;
    for collection in collections {
      combined
        .sample
        .temperatures
        .extend(collection.sample.temperatures);
      combined
        .sample
        .fan_speeds
        .extend(collection.sample.fan_speeds);
      combined.sample.voltages.extend(collection.sample.voltages);
      combined
        .guidance_candidates
        .extend(collection.guidance_candidates);
      fan_support = match (fan_support, collection.fan_support) {
        (SensorSupport::Supported, _) | (_, SensorSupport::Supported) => {
          SensorSupport::Supported
        }
        (SensorSupport::Unknown, _) | (_, SensorSupport::Unknown) => {
          SensorSupport::Unknown
        }
        _ => SensorSupport::Unsupported,
      };
      match collection.availability {
        SensorAvailability::Available => available = true,
        unavailable @ SensorAvailability::Unavailable { .. } => {
          first_unavailable.get_or_insert(unavailable);
        }
        unsupported @ SensorAvailability::Unsupported { .. } => {
          first_unsupported.get_or_insert(unsupported);
        }
      }
    }
    combined.fan_support = fan_support;
    if available {
      combined.availability = SensorAvailability::Available;
    } else if let Some(availability) = first_unavailable.or(first_unsupported) {
      combined.availability = availability;
    }
    combined
  }
}

/// One sample of per-process metrics carried inside [`MetricsSnapshot`].
///
/// Persistence subscribers consume these to build per-process rolling
/// stats without sharing the collector's `Arc<Mutex<...>>` history maps.
/// The window adapter ignores them.
#[derive(Debug, Clone, PartialEq)]
pub struct ProcessSample {
  pub pid: u32,
  pub name: String,
  /// Raw per-tick CPU usage as reported by sysinfo (sum across all cores).
  pub cpu_usage: f32,
  /// Memory usage in KB, matching the existing on-disk archive format.
  pub memory_kb: f32,
  /// Process run time in seconds.
  pub run_time_secs: u64,
  /// GPU usage accumulated for this process since the previous snapshot,
  /// while a background consumer demands it (#2720). `None` when no reading
  /// covered the process: no demand, no refresh since the previous snapshot,
  /// or no value from the platform. Never a stand-in for zero.
  pub gpu_usage: Option<ProcessGpuUsageSpan>,
}

/// Per-process GPU usage accumulated over one or more refresh intervals.
///
/// Each interval contributes its reading (the sum across all GPUs and
/// engines, in percent, which may exceed 100) weighted by its length, so
/// [`Self::average_percent`] is the time-weighted average over the covered
/// time. An interval without a reading adds to neither field.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ProcessGpuUsageSpan {
  pub usage_percent_seconds: f64,
  pub covered_seconds: f64,
}

impl ProcessGpuUsageSpan {
  /// Adds one refresh interval's reading.
  pub fn add(&mut self, usage_percent: f32, interval_seconds: f64) {
    self.usage_percent_seconds += f64::from(usage_percent) * interval_seconds;
    self.covered_seconds += interval_seconds;
  }

  /// Adds another span covering a different period.
  pub fn merge(&mut self, other: Self) {
    self.usage_percent_seconds += other.usage_percent_seconds;
    self.covered_seconds += other.covered_seconds;
  }

  /// Time-weighted average usage, or `None` when nothing was covered.
  pub fn average_percent(&self) -> Option<f64> {
    (self.covered_seconds > 0.0)
      .then_some(self.usage_percent_seconds / self.covered_seconds)
  }
}

/// One real-time snapshot of system + GPU metrics, fanned out via
/// [`crate::event_bus::EventBus`] to all in-process subscribers
/// (window adapter, persistence, future tray/overlay/alert consumers).
#[derive(Debug, Clone, PartialEq)]
pub struct MetricsSnapshot {
  pub cpu_usage: f32,
  pub memory_usage: f32,
  pub processors_usage: Vec<f32>,
  pub gpus: Vec<GpuMetric>,
  /// Live platform power readings in watts. All fields are `None` when
  /// unsupported, not sampled yet, or invalid for the current tick.
  pub power_draw: PowerDraw,
  /// Whether CPU package-power collection is supported by this hardware.
  pub cpu_power_support: SensorSupport,
  /// The clock of the fastest core in MHz, averaged since the previous
  /// snapshot where the source allows it. `None` when the platform has no
  /// trustworthy live source or did not answer this tick; the static
  /// `CpuInfo::clock` must never stand in for it (#3313).
  pub cpu_fastest_core_clock_mhz: Option<u32>,
  /// Every process. Linux threads are left out, because their process's own
  /// entry already includes them.
  pub processes: Vec<ProcessSample>,
  /// Seconds since the previous snapshot in which per-process GPU usage was
  /// collected (`BackgroundGpuUsage::collected_seconds`). A process without
  /// `gpu_usage` used no GPU only within these seconds; 0 when no background
  /// consumer demands GPU usage or collection read nothing (#3169).
  pub process_gpu_collected_seconds: f64,
  /// Headline CPU temperature in raw °C. `None` when no readable sensor
  /// exists on this platform (currently collected on Windows only).
  pub cpu_temperature: Option<f32>,
  /// Live Intel package thermal and power-limitation status. `None` when
  /// the package status register is unavailable or the platform is not Intel.
  pub cpu_package_thermal_status: Option<CpuPackageThermalStatus>,
  /// All named temperature sensors in raw °C (ACPI thermal zones on
  /// Windows). Empty when unsupported.
  pub sensor_temperatures: Vec<SensorTemperature>,
  /// Live motherboard temperature readings in raw degrees C. Empty when
  /// unsupported or unavailable.
  pub motherboard_temperatures: Vec<MotherboardTemperature>,
  /// Live motherboard fan-speed readings. Empty when unsupported or unavailable.
  pub motherboard_fan_speeds: Vec<MotherboardFanSpeed>,
  /// Whether motherboard fan-speed collection is supported by this hardware.
  pub motherboard_fan_support: SensorSupport,
  /// The Super I/O chip identified by the motherboard sample, if any.
  pub super_io_identification: Option<SuperIoIdentification>,
  /// Diagnostic side data for optional runtime components that were
  /// attempted but unavailable while user-visible data remains missing.
  pub external_component_guidance_candidates: Vec<ExternalComponentGuidanceCandidate>,
  /// Latest attempt outcome of each optional native sensor provider, taken
  /// before any fallback fills the same readings.
  pub optional_sensor_providers: OptionalSensorProviderOutcomes,
}

/// Attempt outcomes of the optional native sensor providers. `None` means
/// the platform has no such provider; unlike guidance candidates, an
/// outcome is neither cleared by a fallback nor suppressed by the user.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct OptionalSensorProviderOutcomes {
  /// PawnIO CPU package temperature.
  pub cpu_package_temperature: Option<ProviderAttemptOutcome<CpuTemperatureNotAnswered>>,
  /// Super I/O motherboard temperatures and fans.
  pub motherboard_sensors: Option<ProviderAttemptOutcome<MotherboardNotAnswered>>,
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_zero_clock_is_no_reading_and_leaves_the_other_domain_alone() {
    assert_eq!(
      GpuClocks::from_driver_mhz(Some(0), Some(405)),
      GpuClocks {
        support: SensorSupport::Supported,
        core_mhz: None,
        memory_mhz: Some(405),
      }
    );
    assert_eq!(
      GpuClocks::from_driver_mhz(Some(0), None),
      GpuClocks::default(),
      "no reading does not prove that clocks are unsupported"
    );
  }

  fn collection(
    temperature: &str,
    fan: &str,
    source: &str,
  ) -> MotherboardSensorCollection {
    MotherboardSensorCollection {
      sample: MotherboardSensorSample {
        temperatures: vec![MotherboardTemperature {
          name: temperature.to_owned(),
          temperature: 40.0,
          source: source.to_owned(),
        }],
        fan_speeds: vec![MotherboardFanSpeed {
          name: fan.to_owned(),
          rpm: Some(900),
          status: FanSpeedStatus::Active,
          source: source.to_owned(),
        }],
        voltages: vec![MotherboardVoltage::measured(
          format!("{temperature} voltage"),
          3296,
          source,
        )],
        super_io_identification: None,
      },
      availability: SensorAvailability::Available,
      fan_support: SensorSupport::Supported,
      ..MotherboardSensorCollection::default()
    }
  }

  #[test]
  fn combine_keeps_the_only_admitted_provider_unchanged() {
    let super_io = collection("Temperature 2", "Fan 1", "NCT6687D (hwmon)");
    let ec = collection("Chipset", "PCH_FAN", "ASUS EC (hwmon)");
    let unsupported = MotherboardSensorCollection::unsupported("Not this board");
    assert_eq!(
      MotherboardSensorCollection::combine([super_io.clone(), unsupported.clone()]),
      super_io
    );
    assert_eq!(
      MotherboardSensorCollection::combine([unsupported, ec.clone()]),
      ec
    );
  }

  #[test]
  fn combine_keeps_every_reading_when_several_providers_answer() {
    let first = collection("Temperature 2", "Fan 1", "first");
    let second = collection("Chipset", "PCH_FAN", "second");
    let unavailable = MotherboardSensorCollection::unavailable("Lock timeout");
    let combined =
      MotherboardSensorCollection::combine([first.clone(), unavailable, second.clone()]);
    assert_eq!(combined.availability, SensorAvailability::Available);
    assert_eq!(combined.fan_support, SensorSupport::Supported);
    assert_eq!(
      combined.sample.temperatures,
      [
        first.sample.temperatures[0].clone(),
        second.sample.temperatures[0].clone()
      ]
    );
    assert_eq!(
      combined.sample.fan_speeds,
      [
        first.sample.fan_speeds[0].clone(),
        second.sample.fan_speeds[0].clone()
      ]
    );
    assert_eq!(
      combined.sample.voltages,
      [
        first.sample.voltages[0].clone(),
        second.sample.voltages[0].clone()
      ]
    );
  }

  #[test]
  fn combine_prefers_the_first_unavailable_reason_over_unsupported() {
    let combined = MotherboardSensorCollection::combine([
      MotherboardSensorCollection::unsupported("Not this board"),
      MotherboardSensorCollection::unavailable("Endpoint missing"),
      MotherboardSensorCollection::unavailable("Second reason"),
    ]);
    assert_eq!(
      combined,
      MotherboardSensorCollection::unavailable("Endpoint missing")
    );
  }

  #[test]
  fn combine_is_unsupported_only_when_every_provider_is() {
    assert_eq!(
      MotherboardSensorCollection::combine([
        MotherboardSensorCollection::unsupported("First"),
        MotherboardSensorCollection::unsupported("Second"),
      ]),
      MotherboardSensorCollection::unsupported("First")
    );
    assert_eq!(
      MotherboardSensorCollection::combine([]),
      MotherboardSensorCollection::unsupported("No motherboard sensor provider")
    );
  }
}
