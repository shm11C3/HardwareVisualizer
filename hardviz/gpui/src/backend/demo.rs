//! Generated data for `--demo`: a fictional machine that exercises every
//! screen without showing anything about the one it runs on.
//!
//! Values are functions of time, so a history chart and the live screen agree
//! and two screenshots of the same moment match.

use std::{f32::consts::TAU, time::Duration};

use chrono::{
  DateTime, Local, NaiveDate, NaiveTime, SecondsFormat, TimeZone, Timelike, Utc,
};
use hardviz_core::{
  enums::hardware::DiskKind,
  event_bus::EventBus,
  external_component_setup::{
    ExternalComponentSetupStatus, ExternalComponentSetupSupport, ModuleFileCondition,
    RuntimeInstallState, setup_plan,
  },
  models::{
    CpuCcdTemperature, CpuCoreTemperature, ExternalComponent, ExternalSensorChannel,
    ExternalSensorChannelRole, ExternalSensorDevice, ExternalSensorDeviceAvailability,
    ExternalSensorDeviceCollection, ExternalSensorDeviceEnumeration,
    ExternalSensorDeviceKey, ExternalSensorDeviceKind, ExternalSensorDeviceProviderKind,
    ExternalSensorQuantity, ExternalSensorValue, FanSpeedStatus, GpuClockLimitReason,
    GpuClockLimits, GpuClocks, GpuMetric, GpuPower, MetricsSnapshot, MotherboardFanSpeed,
    MotherboardTemperature, OptionalSensorProviderOutcomes, PowerDraw, Rail,
    SensorSupport, SensorTemperature,
    hardware::{
      CpuInfo, DimmTemperature, GraphicInfo, LiveStorageHealth, MemoryDetails,
      MemoryInfo, MotherboardInfo, NetworkInfo, ProcessInfo, SmartHealthStatus,
      StorageHealthDeviceHistory, StorageHealthRecord, StorageHealthStatus, StorageInfo,
      StorageWarningLevel,
    },
  },
  platform::{
    process_executable::{AppIcon, ProcessKey},
    traits::ElevationAvailability,
  },
  providers::switchbot_meter::DiscoveredSensor,
  utils::formatter::SizeUnit,
};
use hardviz_persistence::{
  archive_export::ArchiveExportKind,
  backup::{BackupContents, BackupLabel, KeptHistory, KeptReason, RecordedPeriod},
  baseline_period::{BaselinePeriod, PeriodBaseline},
  cooling_band_comparison::{
    AmbientAdjustedBandComparison, BandComparability, BandComparison,
    BandDeltaWindowSummary, BandWindowSummary, CoolingBandComparison,
  },
  cooling_baseline::EstablishedBaseline,
  cooling_covariate_comparison::{
    CoolingCovariateComparison, CovariateComparability, EstablishedCovariateComparison,
    FactorComparison, FactorJudgement, FanCovariateComparison, LeastSquaresFit,
  },
  cooling_delta_baseline::DeltaBaselineState,
  cooling_rollup::CpuLoadBand,
  cooling_verdict::{CoolingVerdict, Level, Reading, Window},
  detected_hardware::{DetectedChange, ReplacedPart},
  hardware_change::{HardwareChange, HardwareChangePart, HardwareChangeParts},
  hardware_change_comparison::{
    ChangeAmbientReading, ChangeBandComparison, ChangeBandDeltaComparison,
    ChangeBandMetricComparison, ChangeComparisonState, ChangeDeltaPerWatt,
    ChangeFanComparison, ChangeFans, ChangePower, ChangeWindow, HardwareChangeComparison,
    MetricWindowSummary,
  },
  period_temperature::{PeriodTemperature, PeriodTemperatures},
  process_usage::{AppProcessUsage, AppUsage, PeriodGpuUsage, PeriodUsage},
  volume_capacity::{
    SAMPLE_RETENTION_DAYS, TREND_RECORD_DAYS, VolumeCapacityHistory,
    VolumeCapacityRecordPoint, VolumeCapacitySamplePoint, VolumeCapacitySeries,
  },
  workload_period::{
    GpuSummary, MetricSummary, SystemSummary, WorkloadPeriod, WorkloadPeriods,
  },
};
use serde_json::json;

use super::{
  AppHistory, Cooling, Cpu, CpuTemperatures, FoundIcons, MemoryBytes, Platform,
  Processes, Sensors, StorageCheck, StorageHealth,
};
use crate::insights::{
  cooling_timeline::{CoolingPeriod, Fan, Load, Timeline, local_time},
  hardware_changes::HardwareChanges,
  history::{Band, GpuHistory, History, PowerHistory, Range, Selection},
  storage_history::StorageHistory,
  volume_capacity::VolumeCapacity,
};

/// A year of history, of which the retention period of the backup keeps 90 days.
pub fn backup_contents() -> BackupContents {
  let last = crate::clock::now() - chrono::Duration::days(3);
  let settings = json!({ "hardwareArchive": { "retentionDays": 90 } });
  BackupContents {
    label: BackupLabel {
      app_version: env!("CARGO_PKG_VERSION").to_owned(),
      created_at: last,
      settings: serde_json::from_value(settings).unwrap_or_default(),
      panels: None,
    },
    bytes: 132 << 20,
    recorded: Some(RecordedPeriod {
      first: last - chrono::Duration::days(365),
      last,
    }),
  }
}

pub fn kept_histories() -> Vec<KeptHistory> {
  let kept = [
    (KeptReason::Restore, 2, 128 << 20),
    (KeptReason::Upgrade, 9, 126 << 20),
    (KeptReason::Unopened, 40, 118 << 20),
  ];
  let kept = kept.map(|(reason, days, bytes)| KeptHistory {
    path: format!("{reason:?}").into(),
    reason,
    at: crate::clock::now() - chrono::Duration::days(days),
    bytes,
  });
  kept.into()
}

/// The demo PC has no room sensor.
pub fn exported_rows(kind: ArchiveExportKind, range: Range) -> u64 {
  let minutes = (range.end - range.start).num_minutes().unsigned_abs();
  minutes
    * match kind {
      ArchiveExportKind::Hardware => 1,
      ArchiveExportKind::Gpu | ArchiveExportKind::Fan => 2,
      ArchiveExportKind::Ambient => 0,
      ArchiveExportKind::Process => 5,
    }
}

const THREADS: usize = 16;
const GPU_NAME: &str = "NVIDIA GeForce RTX 5070";
const INTEGRATED_GPU_NAME: &str = "AMD Radeon Graphics";
const GPU_MEMORY_GIB: f32 = 12.;
const GIB: u64 = 1024 * 1024 * 1024;

/// PawnIO is missing at first, so that its setup can be seen.
pub fn sensors(is_installed: bool) -> Sensors {
  let plan = setup_plan(ExternalComponent::Pawnio).expect("PawnIO has a setup");
  let mut pawnio = ExternalComponentSetupStatus::unsupported_platform(plan);
  pawnio.support = ExternalComponentSetupSupport::Supported;
  if is_installed {
    pawnio.runtime = RuntimeInstallState::Installed {
      version: Some(pawnio.pinned_runtime_version.clone()),
      install_location: None,
    };
    for file in &mut pawnio.module_files {
      file.condition = ModuleFileCondition::Current;
    }
  }
  Sensors {
    has_service: true,
    pawnio,
    elevation: ElevationAvailability::Available,
  }
}

/// As long as it takes to see that something happens.
pub async fn set_up_pawnio() {
  tokio::time::sleep(Duration::from_secs(3)).await;
}

pub fn room_sensors() -> Vec<DiscoveredSensor> {
  [("a4c138d1f27e", 23.8, 46.), ("d051fa0f2cd0", 25.2, 41.)]
    .map(|(id, temperature, humidity)| DiscoveredSensor {
      device_id: id.into(),
      temperature_celsius: temperature,
      humidity_percent: Some(humidity),
      last_seen: crate::clock::now(),
    })
    .into()
}

/// Smooth noise in `-1..=1` that repeats the same for the same `time`.
fn wave(time: f32, seed: f32) -> f32 {
  ((time * TAU / 47. + seed).sin()
    + (time * TAU / 19. + seed * 2.3).sin() * 0.6
    + (time * TAU / 7.3 + seed * 5.1).sin() * 0.3)
    / 1.9
}

/// How busy the machine is at `time` seconds since the epoch, `0..=1`: idle at
/// night, two working blocks, and a heavier evening.
fn load(time: i64) -> f32 {
  let local = Utc
    .timestamp_opt(time, 0)
    .single()
    .unwrap_or_default()
    .with_timezone(&Local);
  let hour = local.num_seconds_from_midnight() as f32 / 3600.;
  let bump = |center: f32, width: f32| (-((hour - center) / width).powi(2)).exp();
  let day = 0.45 * bump(10.5, 1.8) + 0.4 * bump(15., 2.) + 0.8 * bump(21., 1.4);
  // Keep the live screen moving whatever the hour is.
  (0.12 + day + 0.12 * wave((time % 86_400) as f32 / 60., 1.)).clamp(0.03, 1.)
}

struct Moment {
  cpu: f32,
  memory: f32,
  cpu_temperature: f32,
  gpu: f32,
  gpu_temperature: f32,
  gpu_memory_gib: f32,
  integrated_gpu: f32,
}

fn moment(time: i64) -> Moment {
  let busy = load(time);
  let seconds = (time % 86_400) as f32;
  let cpu = (busy * 70. + 9. * wave(seconds, 0.) + 6.).clamp(1., 100.);
  let gpu = (busy * busy * 95. + 8. * wave(seconds, 4.) + 4.).clamp(0., 100.);
  Moment {
    cpu,
    memory: (38. + busy * 26. + 1.5 * wave(seconds / 3., 2.)).clamp(0., 100.),
    cpu_temperature: 36. + cpu * 0.42 + wave(seconds / 4., 3.),
    gpu,
    gpu_temperature: 34. + gpu * 0.38 + wave(seconds / 5., 6.),
    gpu_memory_gib: 1.4 + gpu * 0.07,
    integrated_gpu: 3. + 3. * wave(seconds, 8.),
  }
}

pub async fn publish(bus: EventBus) {
  // Fill the charts at once instead of making a viewer wait a minute.
  let now = crate::clock::now().timestamp();
  for time in now - 59..now {
    bus.publish(snapshot(time));
  }
  let mut ticker = tokio::time::interval(Duration::from_secs(1));
  loop {
    ticker.tick().await;
    bus.publish(snapshot(crate::clock::now().timestamp()));
  }
}

fn snapshot(time: i64) -> MetricsSnapshot {
  let now = moment(time);
  let seconds = (time % 86_400) as f32;
  let temperature = |name: &str, value: f32| MotherboardTemperature {
    name: name.into(),
    temperature: value.round(),
    source: "Demo".into(),
  };
  let fan = |name: &str, rpm: u32, status| MotherboardFanSpeed {
    name: name.into(),
    rpm: Some(rpm),
    status,
    source: "Demo".into(),
  };
  let supported = SensorSupport::Supported;
  MetricsSnapshot {
    cpu_usage: now.cpu.round(),
    memory_usage: now.memory.round(),
    processors_usage: (0..THREADS)
      .map(|core| {
        let share = if core % 5 == 0 { 1.5 } else { 0.85 };
        (now.cpu * share + 14. * wave(seconds, core as f32)).clamp(0., 100.)
      })
      .collect(),
    gpus: vec![
      GpuMetric {
        gpu_id: "demo:0".into(),
        gpu_name: GPU_NAME.into(),
        gpu_usage: Some(now.gpu.round()),
        gpu_temperature: Some(now.gpu_temperature.round()),
        gpu_source: "Demo".into(),
        gpu_dedicated_memory_usage_kb: Some(now.gpu_memory_gib * 1024. * 1024.),
        gpu_cooler_level: Some((now.gpu * 0.7) as u32),
        gpu_clocks: GpuClocks {
          support: supported,
          core_mhz: Some(300 + (now.gpu * 24.) as u32),
          memory_mhz: Some(if now.gpu > 10. { 14_000 } else { 810 }),
        },
        gpu_clock_limits: GpuClockLimits::Reported(
          (now.gpu > 60.)
            .then_some(GpuClockLimitReason::PowerLimit)
            .into_iter()
            .collect(),
        ),
        gpu_power: GpuPower::Watts(22. + now.gpu * 1.8),
      },
      GpuMetric {
        gpu_id: "demo:1".into(),
        gpu_name: INTEGRATED_GPU_NAME.into(),
        gpu_usage: Some(now.integrated_gpu.round()),
        gpu_temperature: None,
        gpu_source: "Demo".into(),
        gpu_dedicated_memory_usage_kb: None,
        gpu_cooler_level: None,
        gpu_clocks: GpuClocks::UNSUPPORTED,
        gpu_clock_limits: GpuClockLimits::Unsupported,
        gpu_power: GpuPower::Unsupported,
      },
    ],
    power_draw: PowerDraw {
      cpu_watts: Some(18. + now.cpu * 1.1),
      gpu_watts: Some(22. + now.gpu * 1.8),
      ..PowerDraw::default()
    },
    cpu_power_support: supported,
    cpu_fastest_core_clock_mhz: Some(3_800 + (now.cpu * 9.) as u32),
    processes: Vec::new(),
    process_gpu_collected_seconds: 0.,
    cpu_temperature: Some(now.cpu_temperature.round()),
    cpu_package_thermal_status: None,
    sensor_temperatures: vec![
      SensorTemperature {
        name: "CPU Package (PawnIO AMD SMN)".into(),
        temperature: now.cpu_temperature.round(),
      },
      SensorTemperature {
        name: "TZ00".into(),
        temperature: 28.,
      },
    ],
    motherboard_temperatures: vec![
      temperature("System", 33. + wave(seconds / 9., 1.)),
      temperature("VRM", 41. + now.cpu * 0.2),
      temperature("Chipset", 48. + wave(seconds / 9., 2.)),
    ],
    motherboard_fan_speeds: vec![
      fan(
        "CPU Fan",
        700 + (now.cpu * 9.) as u32,
        FanSpeedStatus::Active,
      ),
      fan(
        "System Fan 1",
        620 + (now.cpu * 3.) as u32,
        FanSpeedStatus::Active,
      ),
      fan("System Fan 2", 0, FanSpeedStatus::Inactive),
    ],
    motherboard_fan_support: supported,
    super_io_identification: None,
    external_component_guidance_candidates: Vec::new(),
    optional_sensor_providers: OptionalSensorProviderOutcomes::default(),
  }
}

pub fn cpu_temperatures() -> CpuTemperatures {
  let time = crate::clock::now().timestamp();
  let now = moment(time);
  let near = |seed: u8| {
    let offset = 2. * wave((time % 86_400) as f32 / 4., f32::from(seed));
    Some(now.cpu_temperature - 3. + offset)
  };
  CpuTemperatures {
    cores: (0..THREADS as u8)
      .step_by(2)
      .map(|logical_processor| CpuCoreTemperature {
        processor_group: 0,
        logical_processor,
        temperature_celsius: near(logical_processor),
      })
      .collect(),
    ccds: vec![CpuCcdTemperature {
      package_index: 0,
      ccd_slot: 1,
      temperature_celsius: near(1),
    }],
  }
}

pub fn cooling_devices() -> ExternalSensorDeviceCollection {
  use ExternalSensorChannelRole as Role;
  use ExternalSensorQuantity as Quantity;
  use ExternalSensorValue::Reading;

  let now = moment(crate::clock::now().timestamp());
  let output = 60. + now.cpu * 1.1 + now.gpu * 1.8;
  let device = |provider, kind, name: &str, channels: Vec<(Role, Quantity)>| {
    ExternalSensorDevice::new(
      ExternalSensorDeviceKey::new(name),
      provider,
      kind,
      name,
      "Demo",
      ExternalSensorDeviceAvailability::Available,
      channels
        .into_iter()
        .map(|(role, quantity)| ExternalSensorChannel { role, quantity }),
    )
    .ok()
  };
  let rail = |rail, volts: f32, watts: f32| {
    [
      Quantity::Voltage(Reading(volts)),
      Quantity::Current(Reading(watts / volts)),
      Quantity::Power(Reading(watts)),
    ]
    .map(|quantity| (Role::RailOutput(rail), quantity))
  };
  let cooler = device(
    ExternalSensorDeviceProviderKind::WindowsNzxtKrakenEliteHid,
    ExternalSensorDeviceKind::Cooler,
    "NZXT Kraken 2023 Elite",
    vec![
      (
        Role::Coolant,
        Quantity::Temperature(Reading(29. + now.cpu * 0.08)),
      ),
      (
        Role::Fan,
        Quantity::RotationalSpeed(Reading(640 + (now.cpu * 8.) as u32)),
      ),
      (
        Role::Pump,
        Quantity::RotationalSpeed(Reading(1_900 + (now.cpu * 6.) as u32)),
      ),
    ],
  );
  let mut channels = vec![
    (
      Role::PsuVrm,
      Quantity::Temperature(Reading(38. + output * 0.02)),
    ),
    (
      Role::PsuCase,
      Quantity::Temperature(Reading(33. + output * 0.01)),
    ),
    (Role::Fan, Quantity::RotationalSpeed(Reading(0))),
    (Role::AcInput, Quantity::Voltage(Reading(101.2))),
    (Role::TotalOutput, Quantity::Power(Reading(output))),
  ];
  channels.extend(rail(Rail::Plus12V, 12.04, output - 18.));
  channels.extend(rail(Rail::Plus5V, 5.02, 12.));
  channels.extend(rail(Rail::Plus3V3, 3.31, 6.));
  let power_supply = device(
    ExternalSensorDeviceProviderKind::LinuxCorsairPsuHwmon,
    ExternalSensorDeviceKind::PowerSupply,
    "Corsair HX750i",
    channels,
  );
  ExternalSensorDeviceCollection {
    platform_support: SensorSupport::Supported,
    enumeration: ExternalSensorDeviceEnumeration::Complete,
    devices: cooler.into_iter().chain(power_supply).collect(),
  }
}

/// Name, share of CPU, share of GPU, and memory in MiB.
const PROCESSES: [(&str, f32, Option<f32>, f32); 14] = [
  ("game-client.exe", 0.42, Some(0.82), 6_420.),
  ("browser.exe", 0.12, Some(0.05), 1_830.),
  ("video-editor.exe", 0.1, Some(0.04), 2_410.),
  ("compiler.exe", 0.09, None, 940.),
  ("code-editor.exe", 0.06, Some(0.02), 1_120.),
  ("chat.exe", 0.03, Some(0.01), 512.),
  ("music-player.exe", 0.02, Some(0.), 288.),
  ("window-manager.exe", 0.02, Some(0.03), 164.),
  ("file-sync.exe", 0.01, None, 142.),
  ("mail.exe", 0.01, None, 236.),
  ("terminal.exe", 0.01, Some(0.), 88.),
  ("system-service.exe", 0.01, None, 64.),
  ("updater.exe", 0., None, 41.),
  ("print-service.exe", 0., None, 12.),
];

/// More processes of the same apps.
const SIBLINGS: [(&str, f32, Option<f32>, f32); 4] = [
  ("browser.exe", 0.05, Some(0.02), 640.),
  ("browser.exe", 0.02, None, 210.),
  ("code-editor.exe", 0.03, None, 380.),
  ("chat.exe", 0.01, Some(0.), 180.),
];

/// The color and the white shape of the icons. The other processes have none.
const PROCESS_ICONS: [(&str, &str, &str); 9] = [
  ("game-client.exe", "#7c3aed", "M5 8h6M8 5v6"),
  (
    "browser.exe",
    "#2563eb",
    "M8 4.5a3.5 3.5 0 1 0 .01 0M4.5 8h7",
  ),
  ("video-editor.exe", "#db2777", "M6 5l5 3l-5 3z"),
  (
    "code-editor.exe",
    "#0891b2",
    "M6.5 5l-3 3l3 3M9.5 5l3 3l-3 3",
  ),
  ("chat.exe", "#16a34a", "M4 5h8v5h-5l-2 2v-2h-1z"),
  (
    "music-player.exe",
    "#ea580c",
    "M6.5 11V5l4.5-1v6M6.5 11a1 1 0 1 1-.01 0M11 10a1 1 0 1 1-.01 0",
  ),
  (
    "file-sync.exe",
    "#0d9488",
    "M8 4v7M5.5 6.5l2.5-2.5l2.5 2.5M5 12h6",
  ),
  ("mail.exe", "#dc2626", "M4 5h8v6h-8zM4 5l4 3.5l4-3.5"),
  (
    "terminal.exe",
    "#475569",
    "M4.5 5.5l2.5 2.5l-2.5 2.5M8.5 11h3",
  ),
];

fn process_pid(index: usize) -> i32 {
  1_204 + index as i32 * 772
}

pub fn process_icons(asked: &[ProcessKey]) -> FoundIcons {
  let mut found = FoundIcons::default();
  for (index, (name, ..)) in PROCESSES.iter().chain(&SIBLINGS).enumerate() {
    let key = (process_pid(index) as u32, 0);
    let drawn = PROCESS_ICONS.iter().find(|(app, ..)| app == name);
    let Some((_, color, shape)) = drawn.filter(|_| asked.contains(&key)) else {
      continue;
    };
    let icon = format!(
      r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16">
        <rect width="16" height="16" rx="3.5" fill="{color}"/>
        <path d="{shape}" fill="none" stroke="white" stroke-width="1.4"
          stroke-linecap="round" stroke-linejoin="round"/></svg>"#
    );
    found.files.insert(key, name.into());
    found.icons.insert(name.into(), AppIcon::Svg(icon.into()));
  }
  found
}

pub fn processes() -> Processes {
  let time = crate::clock::now().timestamp();
  let now = moment(time);
  let list = PROCESSES
    .iter()
    .chain(&SIBLINGS)
    .enumerate()
    .map(|(index, (name, cpu, gpu, memory))| {
      let jitter = 1. + 0.2 * wave((time % 1_000) as f32, index as f32);
      ProcessInfo {
        pid: process_pid(index),
        start_time: 0,
        name: (*name).into(),
        cpu_usage: (now.cpu * cpu * jitter * 10.).round() / 10.,
        memory_usage: *memory,
        gpu_usage: gpu.map(|gpu| (now.gpu * gpu * jitter * 10.).round() / 10.),
      }
    })
    .collect();
  Processes {
    list,
    memory: Some(memory_bytes()),
  }
}

pub fn memory_bytes() -> MemoryBytes {
  let now = moment(crate::clock::now().timestamp());
  MemoryBytes {
    used: (now.memory / 100. * (32 * GIB) as f32) as u64,
    total: 32 * GIB,
  }
}

pub fn cpu() -> Cpu {
  Cpu {
    info: CpuInfo {
      name: "AMD Ryzen 7 9700X 8-Core Processor".into(),
      vendor: "AMD".into(),
      core_count: 8,
      clock: 3_800,
      clock_unit: "MHz".into(),
      cpu_name: "CPU 1".into(),
    },
    threads: THREADS,
  }
}

pub fn memory() -> MemoryInfo {
  MemoryInfo {
    size: "32.0 GB".into(),
    clock: 6_000,
    clock_unit: "MHz".into(),
    memory_count: 2,
    total_slots: 4,
    memory_type: "DDR5".into(),
    is_detailed: true,
  }
}

pub fn memory_details() -> MemoryDetails {
  MemoryDetails {
    memory: memory(),
    dimm_temperature: DimmTemperature::Available {
      locator: "DIMM_A2".into(),
      temperature_celsius: 41.,
    },
  }
}

pub fn gpus() -> Vec<GraphicInfo> {
  let gpu = |name: &str, vendor: &str, dedicated: u32| GraphicInfo {
    id: name.into(),
    name: name.into(),
    vendor_name: vendor.into(),
    clock: 0,
    memory_size: "16253 MB".into(),
    memory_size_dedicated: format!("{dedicated} MB"),
    core_count: None,
  };
  vec![
    gpu(GPU_NAME, "NVIDIA", (GPU_MEMORY_GIB * 1024.) as u32),
    gpu(INTEGRATED_GPU_NAME, "AMD", 512),
  ]
}

pub fn storage() -> Vec<StorageInfo> {
  let volume = |name: &str, size: f32, free: f32| StorageInfo {
    name: name.into(),
    size,
    size_unit: SizeUnit::GBytes,
    free,
    free_unit: SizeUnit::GBytes,
    storage_type: DiskKind::Ssd,
    file_system: "NTFS".into(),
  };
  vec![
    volume("C:\\", 952.87, 388.4),
    volume("D:\\", 1_863.01, 214.6),
  ]
}

/// Not shown while the motherboard sensors answer, as they do here.
pub fn motherboard_sensor_blocker()
-> Option<hardviz_core::models::MotherboardSensorBlocker> {
  Some(hardviz_core::models::MotherboardSensorBlocker {
    program: Some("Other Monitor".to_owned()),
  })
}

pub fn motherboard() -> MotherboardInfo {
  MotherboardInfo {
    manufacturer: "Example Boards".into(),
    product: "B850 DEMO".into(),
    version: "1.0".into(),
    serial_number: "DEMO-0000".into(),
    bios_vendor: "Example BIOS".into(),
    bios_version: "2.10".into(),
    bios_release_date: "2026-09-01".into(),
  }
}

pub fn network() -> Vec<NetworkInfo> {
  vec![NetworkInfo {
    description: Some("2.5GbE Controller".into()),
    mac_address: Some("02:00:00:00:00:01".into()),
    ipv4: vec!["192.0.2.10".into()],
    ipv6: vec!["2001:db8::10".into()],
    link_local_ipv6: vec!["fe80::10".into()],
    ip_subnet: vec!["255.255.255.0".into()],
    default_ipv4_gateway: vec!["192.0.2.1".into()],
    default_ipv6_gateway: vec!["2001:db8::1".into()],
    receive_link_speed_bps: Some(2_500_000_000),
    transmit_link_speed_bps: Some(2_500_000_000),
  }]
}

pub fn platform() -> Platform {
  Platform {
    name: "Windows 11 Pro".into(),
    version: "11 (26200)".into(),
    architecture: "x86_64".into(),
  }
}

pub fn storage_health() -> StorageHealth {
  let today = crate::clock::local_now().format("%Y-%m-%d").to_string();
  let collected_at = crate::clock::now().to_rfc3339_opts(SecondsFormat::Millis, true);
  let record = |id: &str, name: &str, wear: f32, status, level| StorageHealthRecord {
    device_id: id.into(),
    display_name: name.into(),
    model: Some(name.into()),
    protocol: Some("NVMe".into()),
    capacity_bytes: Some(1_000_204_886_016),
    date: today.clone(),
    health_status: status,
    warning_level: level,
    temperature_celsius: Some(41.),
    power_on_hours: Some(6_312),
    percentage_used: Some(wear),
    available_spare_percent: Some(100.),
    reallocated_sector_count: None,
    current_pending_sector_count: None,
    offline_uncorrectable_count: None,
    media_errors: Some(0),
    error_log_entries: Some(0),
    unsafe_shutdown_count: Some(14),
    host_writes_bytes: Some(38_400_000_000_000),
    warning_reasons: Vec::new(),
    collected_at: collected_at.clone(),
  };
  let mut worn = record(
    "demo:b",
    "Example SSD 2TB",
    83.,
    StorageHealthStatus::Warning,
    StorageWarningLevel::Warning,
  );
  worn.warning_reasons = vec!["NVMe percentage used is high (83%)".into()];
  let good = record(
    "demo:a",
    "Example SSD 1TB",
    7.,
    StorageHealthStatus::Good,
    StorageWarningLevel::None,
  );
  let live = LiveStorageHealth {
    device_id: "demo:a".into(),
    display_name: "Example SSD 1TB".into(),
    smart_health_status: SmartHealthStatus::Passed,
    temperature_celsius: Some(
      44. + 4. * wave((crate::clock::now().timestamp() % 86_400) as f32, 7.),
    ),
    available_spare_percent: Some(100.),
    percentage_used: Some(7.),
    media_errors: Some(0),
    unsafe_shutdown_count: Some(14),
    power_on_hours: Some(6_312),
    power_cycle_count: Some(820),
    collected_at,
  };
  let read = [&worn, &good].map(|record| record.device_id.clone());
  StorageHealth {
    records: vec![worn, good],
    live: vec![live],
    check: StorageCheck::Done {
      smartctl: None,
      read: read.into(),
      unread: Vec::new(),
    },
  }
}

/// The drives of [`storage_health`] over time, and one that was taken out.
pub fn storage_history(days: u32) -> StorageHistory {
  /// Days since the hard drive was taken out.
  const GONE: u32 = 24;
  /// Days for which the worn drive has been a warning.
  const WARNED: u32 = 21;

  let today = crate::clock::local_now().date_naive();
  let current = storage_health().records;
  let device = |newest: &StorageHealthRecord, back_from: u32| {
    // Off for a few days now and then.
    let recorded = (back_from..days.min(500))
      .rev()
      .filter(|back| back % 47 > 2);
    StorageHealthDeviceHistory {
      device_id: newest.device_id.clone(),
      is_active: back_from == 0,
      last_seen_at: None,
      records: std::iter::empty()
        .chain(recorded)
        .chain((back_from == 0 && days > 0).then_some(0))
        .map(|back| StorageHealthRecord {
          date: (today - chrono::Days::new(back.into())).to_string(),
          ..newest.clone()
        })
        .collect(),
    }
  };
  let back = |record: &StorageHealthRecord| {
    let date: NaiveDate = record.date.parse().unwrap_or(today);
    (today - date).num_days() as u32
  };

  let mut worn = device(&current[0], 0);
  for record in &mut worn.records {
    let back = back(record);
    record.percentage_used = Some((83.4 - 0.11 * back as f32).floor());
    record.host_writes_bytes = Some(written(38_400, 95., back));
    record.power_on_hours = Some(6_312 - u64::from(back) * 9);
    record.unsafe_shutdown_count = Some(14 - u64::from(back / 60));
    if back > WARNED {
      record.health_status = StorageHealthStatus::Good;
      record.warning_level = StorageWarningLevel::None;
      record.warning_reasons.clear();
    }
  }
  let mut good = device(&current[1], 0);
  for record in &mut good.records {
    let back = back(record);
    record.percentage_used = Some((7.6 - 0.008 * back as f32).floor());
    record.host_writes_bytes = Some(written(21_700, 24., back));
    record.power_on_hours = Some(6_312 - u64::from(back) * 9);
  }
  let disk = StorageHealthRecord {
    device_id: "demo:c".into(),
    display_name: "Example HDD 500GB".into(),
    protocol: Some("SATA".into()),
    percentage_used: None,
    host_writes_bytes: None,
    available_spare_percent: None,
    media_errors: None,
    error_log_entries: None,
    unsafe_shutdown_count: None,
    power_on_hours: Some(31_480),
    current_pending_sector_count: Some(0),
    offline_uncorrectable_count: Some(0),
    ..current[1].clone()
  };
  let mut disk = device(&disk, GONE);
  for record in &mut disk.records {
    let is_failing = back(record) < GONE + 9;
    record.reallocated_sector_count = Some(if is_failing { 24 } else { 8 });
  }
  StorageHistory::new(vec![good, worn, disk], days, today)
}

/// All a drive has written, `back` days ago, with quiet and busy days.
fn written(gigabytes: u64, per_day: f32, back: u32) -> u64 {
  let amounts = (0..back).map(|day| per_day * (1. + 0.7 * wave(day as f32 * 97., 2.)));
  let since = amounts.sum::<f32>() as u64;
  gigabytes.saturating_sub(since) * 1_000_000_000
}

pub fn gpu_names() -> Vec<String> {
  vec![GPU_NAME.into(), INTEGRATED_GPU_NAME.into()]
}

pub fn history(range: Range, gpu: Option<&str>) -> History {
  let buckets = range.buckets();
  let now = crate::clock::now().timestamp_millis();
  // The machine was off for a while in the small hours, which must read as a
  // gap and not as zero.
  let recorded = |bucket: i64| {
    let hour = Utc
      .timestamp_millis_opt(bucket)
      .single()
      .unwrap_or_default()
      .with_timezone(&Local)
      .hour();
    bucket <= now && !(2..6).contains(&hour)
  };
  let band = |spread: f32, limit: f32, value: fn(&Moment) -> f32| {
    let points: Vec<Option<(f32, f32, f32)>> = buckets
      .iter()
      .map(|bucket| {
        let whole_days = range.bucket_ms >= 86_400_000;
        (whole_days || recorded(*bucket)).then(|| {
          let average = value(&moment(bucket / 1000));
          let reach = spread * (0.6 + 0.4 * wave(*bucket as f32 / 6e7, 9.).abs());
          (
            average,
            (average - reach).max(0.),
            (average + reach * 1.6).min(limit),
          )
        })
      })
      .collect();
    Band {
      average: points
        .iter()
        .map(|p| p.map(|(average, ..)| average))
        .collect(),
      range: points
        .iter()
        .map(|p| p.map(|(_, min, max)| (min, max)))
        .collect(),
      minutes: points
        .iter()
        .map(|p| p.map_or(0, |_| range.bucket_ms / 60_000))
        .collect(),
    }
  };
  // Reports nothing, as some hardware does.
  let missing = || Band {
    average: vec![None; buckets.len()],
    range: vec![None; buckets.len()],
    minutes: vec![0; buckets.len()],
  };
  let gpu = gpu.map(|name| {
    if name == INTEGRATED_GPU_NAME {
      // Reports usage and nothing else, as on the live screen.
      GpuHistory {
        usage: Ok(band(2., 100., |m| m.integrated_gpu)),
        temperature: Ok(missing()),
        memory: Ok(missing()),
        core_clock: Ok(missing()),
        memory_clock: Ok(missing()),
      }
    } else {
      GpuHistory {
        usage: Ok(band(8., 100., |m| m.gpu)),
        temperature: Ok(band(3., 90., |m| m.gpu_temperature)),
        memory: Ok(band(0.4, GPU_MEMORY_GIB, |m| m.gpu_memory_gib)),
        core_clock: Ok(band(60., 2_900., |m| 700. + m.gpu * 21.)),
        memory_clock: Ok(band(
          0.,
          14_000.,
          |m| if m.gpu > 12. { 14_000. } else { 810. },
        )),
      }
    }
  });
  History {
    range,
    read_at: crate::clock::now(),
    cpu: Ok(band(9., 100., |m| m.cpu)),
    memory: Ok(band(2., 100., |m| m.memory)),
    cpu_temperature: Ok(band(4., 95., |m| m.cpu_temperature)),
    power: PowerHistory {
      cpu: Ok(band(6., 142., |m| 14. + m.cpu * 1.1)),
      gpu: Ok(band(9., 250., |m| 16. + m.gpu * 2.1)),
      ane: Ok(missing()),
      package: Ok(band(7., 162., |m| 28. + m.cpu * 1.2)),
    },
    gpu,
    buckets,
  }
}

/// Used space `days` days ago: a drive that fills up, one that hardly changes,
/// and one that was unplugged.
fn used_bytes(volume: usize, days: f32) -> u64 {
  let gigabytes = match volume {
    0 => 905. - 1.4 * days + 6. * wave(days * 9., 3.),
    1 => 1_240. + 25. * wave(days * 2., 5.),
    _ => 310. - 0.5 * days,
  };
  (f64::from(gigabytes.max(20.)) * 1e9) as u64
}

pub fn volume_capacity(days: u32) -> VolumeCapacity {
  const VOLUMES: [(&str, u64); 3] = [
    ("C:", 1_000_000_000_000),
    ("D:", 2_000_000_000_000),
    ("E:", 500_000_000_000),
  ];
  /// How long ago the last one was unplugged.
  const GONE: u32 = 12;

  let now = crate::clock::now();
  let today = now.with_timezone(&Local).date_naive();
  let since = |volume| if volume == 2 { GONE } else { 0 };
  let records = |days: u32| {
    let series = VOLUMES.iter().enumerate().map(|(volume, (name, total))| {
      let points = (since(volume)..days.min(400)).rev().map(|back| {
        let used = used_bytes(volume, back as f32);
        VolumeCapacityRecordPoint {
          date: (today - chrono::Days::new(back.into())).to_string(),
          start_used_bytes: used,
          end_used_bytes: used,
          min_used_bytes: used,
          max_used_bytes: used,
          sample_count: 100,
        }
      });
      capacity_series(name, *total, volume != 2, points.collect())
    });
    series.collect::<Vec<_>>()
  };
  let history = if days <= SAMPLE_RETENTION_DAYS {
    let volumes = VOLUMES.iter().enumerate().map(|(volume, (name, total))| {
      let samples = (since(volume) * 144..days * 144).rev().filter_map(|back| {
        let time = now - chrono::Duration::minutes(i64::from(back) * 10);
        // Off for a while in the small hours, as in the other history.
        let is_off = (2..6).contains(&time.with_timezone(&Local).hour());
        (!is_off).then(|| VolumeCapacitySamplePoint {
          sampled_at: time.to_rfc3339_opts(SecondsFormat::Secs, true),
          used_bytes: used_bytes(volume, back as f32 / 144.),
        })
      });
      let samples: Vec<_> = samples.collect();
      let last = samples.last().map(|sample| sample.sampled_at.clone());
      VolumeCapacitySeries {
        last_sampled_at: last,
        ..capacity_series(name, *total, volume != 2, samples)
      }
    });
    VolumeCapacityHistory::Samples {
      volumes: volumes.filter(|volume| !volume.points.is_empty()).collect(),
      trend_records: records(TREND_RECORD_DAYS),
    }
  } else {
    VolumeCapacityHistory::Records {
      volumes: records(days),
      trend_records: records(TREND_RECORD_DAYS),
    }
  };
  VolumeCapacity::new(history, days, now)
}

fn capacity_series<P>(
  name: &str,
  total_bytes: u64,
  is_current: bool,
  points: Vec<P>,
) -> VolumeCapacitySeries<P> {
  VolumeCapacitySeries {
    volume_id: name.into(),
    mount_point: name.into(),
    total_bytes,
    is_current,
    last_sampled_at: None,
    points,
  }
}

pub fn apps(range: Range) -> AppHistory {
  let recorded = (range.end - range.start).num_minutes() as f64 * 0.84;
  let apps = PROCESSES
    .iter()
    .enumerate()
    .map(|(index, (name, cpu, gpu, memory))| {
      let minutes = recorded * (14 - index) as f64 / 14.;
      let (cpu, memory) = (f64::from(cpu * 48.), f64::from(*memory));
      AppUsage {
        process_name: (*name).into(),
        usage: usage(
          range,
          minutes,
          cpu,
          gpu.map(|gpu| f64::from(gpu * 61.)),
          memory,
        ),
      }
    })
    .collect();
  AppHistory {
    apps,
    gpu_since: Some(crate::clock::now() - chrono::Duration::days(120)),
  }
}

pub fn app_processes(name: &str, range: Range) -> Vec<AppProcessUsage> {
  let app = apps(range)
    .apps
    .into_iter()
    .find(|app| app.process_name == name);
  let Some(AppUsage { usage: app, .. }) = app else {
    return Vec::new();
  };
  [0.6, 0.3, 0.1]
    .into_iter()
    .enumerate()
    .map(|(index, share)| AppProcessUsage {
      pid: 1_204 + index as i64 * 772,
      usage: usage(
        range,
        f64::from(app.recorded_minutes),
        app.avg_cpu_usage * share,
        app.gpu.map(|gpu| gpu.avg_usage * share),
        app.avg_memory_kib / 1024. * share,
      ),
    })
    .collect()
}

fn usage(
  range: Range,
  minutes: f64,
  cpu: f64,
  gpu: Option<f64>,
  memory_mib: f64,
) -> PeriodUsage {
  PeriodUsage {
    cpu_minutes: minutes * cpu / 100.,
    avg_cpu_usage: cpu,
    recorded_minutes: minutes as u32,
    avg_memory_kib: memory_mib * 1024.,
    gpu: gpu.map(|gpu| PeriodGpuUsage {
      gpu_minutes: minutes * gpu / 100.,
      avg_usage: gpu,
      known_minutes: minutes as u32,
    }),
    last_seen: range.end - chrono::Duration::minutes(minutes as i64 % 50),
  }
}

/// Name, minutes after midnight, minutes of load, and use of CPU and GPU.
const ACTIVITIES: [(&str, i64, u32, f64, Option<f64>); 5] = [
  ("compiler.exe", 582, 47, 38.4, None),
  ("python.exe", 700, 26, 7.1, Some(12.)),
  ("video-editor.exe", 845, 95, 24.6, Some(31.2)),
  ("compiler.exe", 868, 12, 51.8, None),
  ("game-client.exe", 1_175, 142, 19.7, Some(81.4)),
];

pub fn workload_periods(start: DateTime<Utc>, end: DateTime<Utc>) -> WorkloadPeriods {
  let summary = |average: f64, peak: f64, minutes| MetricSummary {
    avg: Some(average),
    max: Some(peak.min(100.)),
    recorded_minutes: minutes,
  };
  let first = start.with_timezone(&Local).date_naive();
  let days = first.iter_days().enumerate();
  let days = days.take_while(|(_, date)| *date <= end.with_timezone(&Local).date_naive());
  let mut periods = Vec::new();
  for (day, date) in days {
    let midnight = date.and_time(chrono::NaiveTime::MIN);
    let Some(midnight) = midnight.and_local_timezone(Local).earliest() else {
      continue;
    };
    for (index, (name, minute, minutes, cpu, gpu)) in ACTIVITIES.into_iter().enumerate() {
      let begins = midnight + chrono::Duration::minutes(minute + day as i64 * 7 % 40);
      let begins = begins.with_timezone(&Utc);
      let ends = begins + chrono::Duration::minutes(i64::from(minutes) + 3);
      if (day + index) % 3 == 1 || begins < start || ends > end {
        continue;
      }
      let busy = moment(begins.timestamp() + 1_800);
      let temperature = f64::from(busy.cpu_temperature);
      periods.push(WorkloadPeriod {
        process_name: name.into(),
        generic_runtime: name == "python.exe",
        start: begins,
        end: ends,
        high_load_minutes: minutes,
        process_cpu_usage: summary(cpu, cpu * 1.7, minutes),
        process_gpu_usage: gpu.map_or_else(MetricSummary::default, |gpu| {
          summary(gpu, gpu * 1.2, minutes)
        }),
        gpu_usage_recorded: (day + index) % 5 != 0,
        overlapping_process_names: Vec::new(),
        system: SystemSummary {
          cpu_temperature: summary(temperature, temperature + 9., minutes),
          cpu_power: summary(14. + cpu * 1.1, 22. + cpu * 1.6, minutes),
          gpu_power: summary(16. + gpu.unwrap_or(1.), 24. + gpu.unwrap_or(1.), minutes),
          ..SystemSummary::default()
        },
        gpus: [
          (GPU_NAME, busy.gpu, Some(busy.gpu_temperature)),
          (INTEGRATED_GPU_NAME, busy.integrated_gpu, None),
        ]
        .map(|(name, usage, temperature)| GpuSummary {
          gpu_name: name.into(),
          usage: summary(usage.into(), usage.into(), minutes),
          temperature: temperature.map_or_else(MetricSummary::default, |value| {
            summary(value.into(), f64::from(value) + 5., minutes)
          }),
          dedicated_memory: MetricSummary::default(),
        })
        .into(),
      });
    }
  }
  let spans: Vec<_> = periods
    .iter()
    .map(|period| (period.process_name.clone(), period.start, period.end))
    .collect();
  for period in &mut periods {
    let others = spans.iter().filter(|(name, start, end)| {
      *name != period.process_name && *start < period.end && period.start < *end
    });
    period.overlapping_process_names = others.map(|(name, ..)| name.clone()).collect();
  }
  WorkloadPeriods {
    logical_processors: THREADS,
    periods,
  }
}

/// The daily periods start 75 days ago, and the PC was off for three days.
pub fn cooling_timeline(period: CoolingPeriod) -> Timeline {
  let range = Selection::Latest(period.period()).resolve(crate::clock::now());
  let is_daily = period.days().is_some();
  let today = crate::clock::local_now().date_naive();
  let times: Vec<_> = match period.days() {
    Some(days) => (1..=u64::from(days))
      .rev()
      .map(|back| (today - chrono::Days::new(back)).and_time(NaiveTime::MIN))
      .collect(),
    None => range.buckets().into_iter().map(local_time).collect(),
  };
  let width = if is_daily {
    chrono::Duration::days(1)
  } else {
    chrono::Duration::milliseconds(range.bucket_ms)
  };
  timeline(times, width, is_daily)
}

pub fn cooling_day(date: chrono::NaiveDate) -> Timeline {
  let range = Range::day(date, crate::clock::now());
  let times = range.buckets().into_iter().map(local_time).collect();
  let width = chrono::Duration::milliseconds(range.bucket_ms);
  timeline(times, width, false)
}

fn timeline(
  times: Vec<chrono::NaiveDateTime>,
  width: chrono::Duration,
  is_daily: bool,
) -> Timeline {
  // Days before now, and `None` while nothing was recorded.
  let recorded: Vec<Option<f32>> = times
    .iter()
    .map(|time| {
      let age =
        (crate::clock::local_now().naive_local() - *time).num_minutes() as f32 / 1_440.;
      (age < 76. && !(31. ..34.).contains(&age)).then_some(age)
    })
    .collect();
  let read = |value: &dyn Fn(f32) -> f32| -> Vec<Option<f32>> {
    recorded.iter().map(|age| age.map(value)).collect()
  };
  let load = |age: f32| 34. + wave(age * 31., 2.) * 24.;
  let warm = |age: f32| (75. - age) * 0.03 + wave(age * 3., 2.) * 1.6;
  let temperature = |age: f32| 40. + load(age) * 0.24 + warm(age);
  let room = |age: f32| 22.5 + wave(age * 24., 4.) * 1.8;
  let band = |average: &dyn Fn(f32) -> f32, below: f32, above: f32| Band {
    average: read(average),
    range: read(average)
      .into_iter()
      .map(|average| average.map(|value| (value - below, value + above)))
      .collect(),
    ..Band::default()
  };
  let daily = |values: Vec<Option<f32>>| if is_daily { values } else { Vec::new() };
  let recent = |values: Vec<Option<f32>>| if is_daily { Vec::new() } else { values };
  let shares = |age: f32| {
    let high = 8. + wave(age * 3., 1.) * 6.;
    let middle = 17. + wave(age * 5., 3.) * 8.;
    [100. - high - middle - 22., 22., middle, high]
  };
  Timeline {
    temperature: band(&temperature, 10., 24.),
    load: if is_daily {
      Load::Shares(recorded.iter().map(|age| age.map(shares)).collect())
    } else {
      Load::Usage(read(&load))
    },
    power: band(&|age| 28. + load(age) * 0.9, 14., 45.),
    fans: vec![
      Fan {
        name: "CPU Fan".into(),
        rpm: read(&|age| 700. + load(age) * 9.),
      },
      Fan {
        name: "Chassis Fan 1".into(),
        rpm: read(&|age| 620. + load(age) * 3.),
      },
    ],
    room: recent(read(&room)),
    above_room: recent(read(&|age| temperature(age) - room(age))),
    idle: daily(read(&|age| 39.5 + warm(age))),
    coverage: daily(read(&|age| 62. + wave(age * 9., 5.) * 30.)),
    width,
    times,
  }
}

/// High load was rare at first, so its baseline took longer.
fn cooling_bands() -> CoolingBandComparison {
  let today = crate::clock::local_now().date_naive();
  let day = |back: u64| today - chrono::Days::new(back);
  let bands = [
    (CpuLoadBand::Idle, 53, (40.2, 1_260), (41.7, 1_845)),
    (CpuLoadBand::Low, 53, (47.9, 610), (48.8, 794)),
    (CpuLoadBand::Mid, 53, (57.3, 214), (58.7, 402)),
    (CpuLoadBand::High, 46, (71.4, 34), (73.1, 126)),
  ];
  let bands = bands.map(|(band, end, baseline, recent)| {
    let absolute = |(average, sample_minutes): (f32, u32)| BandWindowSummary {
      temperature_avg: Some(average),
      sample_minutes,
    };
    let above = |(average, sample_minutes): (f32, u32), room: f32| {
      let delta_avg = Some(average - room);
      BandDeltaWindowSummary {
        delta_avg,
        sample_minutes,
      }
    };
    BandComparison {
      band,
      baseline: absolute(baseline),
      baseline_window_start_date: day(60),
      baseline_window_end_date: day(end),
      recent: absolute(recent),
      comparability: BandComparability::Comparable,
      ambient_adjusted: Some(AmbientAdjustedBandComparison {
        baseline: above(baseline, 22.6),
        baseline_window_start_date: day(60),
        baseline_window_end_date: day(end),
        recent: above(recent, 23.),
        comparability: BandComparability::Comparable,
      }),
    }
  });
  CoolingBandComparison::Established {
    baseline_window_start_date: day(60),
    baseline_window_end_date: day(54),
    recent_window_start_date: day(7),
    recent_window_end_date: day(1),
    bands: Box::new(bands),
    ambient_adjusted_baseline: DeltaBaselineState::Established {
      source: "Desk".into(),
      delta_temperature_avg: 17.6,
      window_start_date: day(60),
      window_end_date: day(54),
      sample_minutes: 1_260,
    },
  }
}

/// The PC cools as before; the fan runs a little faster.
fn cooling_covariates() -> CoolingCovariateComparison {
  let today = crate::clock::local_now().date_naive();
  let day = |back: u64| today - chrono::Days::new(back);
  let factor = |baseline, recent, judgement| FactorComparison {
    baseline: Some(baseline),
    recent: Some(recent),
    change: Some(recent - baseline),
    judgement,
  };
  let fit = |slope, intercept, paired_minutes| LeastSquaresFit {
    slope,
    intercept,
    pearson_r: 0.91,
    paired_minutes,
  };
  let fan = |name: &str, baseline, recent, judgement| FanCovariateComparison {
    fan_source: name.into(),
    speed: factor(baseline, recent, judgement),
    baseline_fit: None,
    recent_fit: None,
  };
  let within = FactorJudgement::WithinRange;
  let (power, baseline, recent) = (21.4, fit(0.62, 4.33, 1_260), fit(0.66, 4.25, 1_845));
  CoolingCovariateComparison::Established(Box::new(EstablishedCovariateComparison {
    band: CpuLoadBand::Idle,
    baseline_source: "Desk".into(),
    baseline_window_start_date: day(60),
    baseline_window_end_date: day(54),
    recent_source: Some("Desk".into()),
    recent_window_start_date: day(7),
    recent_window_end_date: day(1),
    baseline_paired_minutes: baseline.paired_minutes,
    recent_paired_minutes: recent.paired_minutes,
    package_power: factor(power, 21.9, within),
    ambient_temperature: factor(22.6, 23., FactorJudgement::Moved),
    load_band_share: factor(0.595, 0.583, within),
    fans: vec![
      fan("CPU Fan", 702., 731., FactorJudgement::Moved),
      fan("Chassis Fan 1", 648., 652., within),
    ],
    baseline_fit: Some(baseline),
    recent_fit: Some(recent),
    delta_at_baseline_median_power: Some(recent.at(power) - baseline.at(power)),
    comparable: true,
    comparability: CovariateComparability::Comparable,
  }))
}

/// The day of the change is a part of both windows if its time is known.
fn change_window(
  change: chrono::NaiveDate,
  has_time: bool,
  is_after: bool,
) -> ChangeWindow {
  let own = i64::from(!has_time);
  let days = if is_after {
    own..=own + 6
  } else {
    -own - 6..=-own
  };
  let day = |days| change + chrono::Duration::days(days);
  ChangeWindow {
    dates: Some((day(*days.start()), day(*days.end()))),
    recorded_days: 7,
    cut_by: None,
  }
}

const CHANGE_LOADS: [CpuLoadBand; 4] = [
  CpuLoadBand::Idle,
  CpuLoadBand::Low,
  CpuLoadBand::Mid,
  CpuLoadBand::High,
];
/// Recorded at each load, before and after.
const CHANGE_MINUTES: [(u32, u32); 4] =
  [(1_710, 1_480), (690, 742), (318, 296), (22, 74)];

fn change_metric(values: [(f32, f32); 4]) -> [ChangeBandMetricComparison; 4] {
  std::array::from_fn(|index| {
    let side = |average, sample_minutes| MetricWindowSummary {
      avg: Some(average),
      sample_minutes,
    };
    let minutes = CHANGE_MINUTES[index];
    ChangeBandMetricComparison {
      band: CHANGE_LOADS[index],
      before: side(values[index].0, minutes.0),
      after: side(values[index].1, minutes.1),
      comparability: change_comparability(index),
    }
  })
}

/// High load was too rare before the changes.
fn change_comparability(index: usize) -> BandComparability {
  if CHANGE_MINUTES[index].0 < 30 {
    BandComparability::TooFewSampleMinutes
  } else {
    BandComparability::Comparable
  }
}

fn change_temperatures(values: [(f32, f32); 4]) -> Box<[ChangeBandComparison; 4]> {
  Box::new(change_metric(values).map(|metric| {
    let side = |side: MetricWindowSummary| BandWindowSummary {
      temperature_avg: side.avg,
      sample_minutes: side.sample_minutes,
    };
    ChangeBandComparison {
      band: metric.band,
      before: side(metric.before),
      after: side(metric.after),
      comparability: metric.comparability,
    }
  }))
}

/// Recorded before there was a room sensor.
fn fan_change(date: chrono::NaiveDate) -> HardwareChangeComparison {
  let temperatures = [(43.1, 42.6), (52.9, 51.7), (64.2, 62.5), (79.8, 77.4)];
  let power = [(21.4, 21.6), (38.2, 38.9), (63.5, 62.8), (104.1, 105.3)];
  HardwareChangeComparison {
    change_date: date,
    state: ChangeComparisonState::Compared {
      before: change_window(date, false, false),
      after: change_window(date, false, true),
      bands: change_temperatures(temperatures),
      ambient: ChangeAmbientReading::NoAmbientReading,
      power: ChangePower::Compared(Box::new(change_metric(power))),
      fans: ChangeFans::Paired {
        fans: Vec::new(),
        before_only: Vec::new(),
        after_only: vec!["Chassis Fan 1".into()],
      },
    },
  }
}

fn cooler_change(date: chrono::NaiveDate) -> HardwareChangeComparison {
  let temperatures = [(42.8, 40.2), (51.9, 47.9), (62.7, 57.3), (77.6, 71.4)];
  let power = [(21.5, 21.3), (38.7, 38.1), (62.9, 64.2), (105.0, 112.4)];
  let cpu_fan = [
    (815., 702.),
    (985., 858.),
    (1_260., 1_065.),
    (1_610., 1_390.),
  ];
  let chassis_fan = [(655., 648.), (724., 719.), (806., 801.), (912., 905.)];
  let above = change_metric(temperatures).map(|metric| {
    let index = CHANGE_LOADS
      .iter()
      .position(|load| *load == metric.band)
      .unwrap_or(0);
    let side = |side: MetricWindowSummary| BandDeltaWindowSummary {
      delta_avg: side.avg.map(|average| average - 22.4),
      sample_minutes: side.sample_minutes,
    };
    let fit = |slope, paired_minutes| LeastSquaresFit {
      slope,
      intercept: 11.,
      pearson_r: 0.93,
      paired_minutes,
    };
    let minutes = CHANGE_MINUTES[index];
    let is_idle = metric.band == CpuLoadBand::Idle;
    ChangeBandDeltaComparison {
      band: metric.band,
      before: side(metric.before),
      after: side(metric.after),
      comparability: metric.comparability,
      delta_per_watt: ChangeDeltaPerWatt {
        before: (!is_idle).then(|| fit(0.62, minutes.0)),
        after: (!is_idle).then(|| fit(0.51, minutes.1)),
        comparability: metric.comparability,
      },
    }
  });
  let fan = |name: &str, speeds| ChangeFanComparison {
    fan_source: name.into(),
    bands: change_metric(speeds),
  };
  HardwareChangeComparison {
    change_date: date,
    state: ChangeComparisonState::Compared {
      before: change_window(date, true, false),
      after: change_window(date, true, true),
      bands: change_temperatures(temperatures),
      ambient: ChangeAmbientReading::SameSource {
        source: "Desk".into(),
        bands: Box::new(above),
      },
      power: ChangePower::Compared(Box::new(change_metric(power))),
      fans: ChangeFans::Paired {
        fans: vec![fan("CPU Fan", cpu_fan), fan("Chassis Fan 1", chassis_fan)],
        before_only: Vec::new(),
        after_only: Vec::new(),
      },
    },
  }
}

/// The state of the cooler change three days after it. No change of the demo is that
/// recent, because its verdict needs an established baseline.
#[cfg(test)]
pub fn collecting_change(date: chrono::NaiveDate) -> HardwareChangeComparison {
  use hardviz_persistence::hardware_change_comparison::{
    ChangeBeforeAmbient, ChangeBeforeFan, ChangeBeforeFans, ChangeBeforeReadings,
  };

  let ChangeComparisonState::Compared {
    before,
    bands,
    ambient: ChangeAmbientReading::SameSource {
      source,
      bands: above,
    },
    power: ChangePower::Compared(power),
    fans: ChangeFans::Paired { fans, .. },
    ..
  } = cooler_change(date).state
  else {
    unreachable!("the cooler change is complete");
  };
  let measured = fans.into_iter().map(|fan| ChangeBeforeFan {
    fan_source: fan.fan_source,
    bands: fan.bands.map(|band| band.before),
  });
  HardwareChangeComparison {
    change_date: date,
    state: ChangeComparisonState::Collecting {
      before,
      after: ChangeWindow {
        dates: Some((date + chrono::Days::new(1), date + chrono::Days::new(3))),
        recorded_days: 3,
        cut_by: None,
      },
      before_readings: Box::new(ChangeBeforeReadings {
        bands: bands.map(|band| band.before),
        ambient: Some(ChangeBeforeAmbient {
          source,
          bands: above.map(|band| band.before),
        }),
        power: Some(power.map(|band| band.before)),
        fans: ChangeBeforeFans::Measured(measured.collect()),
      }),
    },
  }
}

/// Before the fans, with them, and with the cooler. The room sensor came with the
/// fans, and high load was too rare before.
fn period_temperatures(day: impl Fn(u64) -> chrono::NaiveDate) -> PeriodTemperatures {
  let period = |period, (first, last), recorded_days, bands: [(f32, u32); 4], room| {
    PeriodTemperature {
      period,
      dates: Some((day(first), day(last))),
      recorded_days,
      has_expired_days: false,
      bands: bands.map(|(average, sample_minutes)| BandWindowSummary {
        temperature_avg: Some(average),
        sample_minutes,
      }),
      above_ambient: bands_above(bands, room),
    }
  };
  PeriodTemperatures {
    ambient_source: Some("Desk".into()),
    periods: vec![
      period(
        BaselinePeriod::FromHistoryStart,
        (118, 69),
        47,
        [(43.6, 22_290), (53.4, 8_340), (65.1, 3_120), (80.2, 22)],
        None,
      ),
      period(
        BaselinePeriod::AfterChange(day(68)),
        (67, 61),
        7,
        [(42.8, 3_410), (51.9, 1_290), (62.7, 410), (77.6, 22)],
        Some(22.4),
      ),
      period(
        BaselinePeriod::AfterChange(day(60)),
        (59, 1),
        56,
        [(40.7, 24_720), (48.3, 11_160), (57.9, 3_660), (71.8, 1_140)],
        Some(22.9),
      ),
    ],
  }
}

fn bands_above(
  bands: [(f32, u32); 4],
  room: Option<f32>,
) -> Option<[BandDeltaWindowSummary; 4]> {
  let room = room?;
  Some(
    bands.map(|(average, sample_minutes)| BandDeltaWindowSummary {
      delta_avg: Some(average - room),
      sample_minutes,
    }),
  )
}

pub fn cooling() -> Cooling {
  let today = crate::clock::local_now().date_naive();
  let day = |back: u64| today - chrono::Days::new(back);
  let change = |days, parts: &[HardwareChangePart], note: Option<&str>| {
    let parts = HardwareChangeParts::new(parts.iter().copied())?;
    let note = note.map(str::to_owned);
    Some(HardwareChange::new(day(days), parts, note))
  };
  let cooler = [HardwareChangePart::Cooler, HardwareChangePart::ThermalPaste];
  let cooler = change(60, &cooler, Some("240 mm AIO"));
  let changes = [
    change(68, &[HardwareChangePart::Fan], None),
    cooler.map(|change| change.at(NaiveTime::from_hms_opt(14, 30, 0))),
  ];
  let baseline = EstablishedBaseline {
    idle_temperature_avg: 40.2,
    window_start_date: day(60),
    window_end_date: day(54),
    sample_minutes: 1_260,
  };
  let periods = [
    (BaselinePeriod::FromHistoryStart, None),
    (BaselinePeriod::AfterChange(day(68)), None),
    (BaselinePeriod::AfterChange(day(60)), Some(baseline)),
  ];
  let replaced = ReplacedPart {
    part: HardwareChangePart::Cpu,
    before: "AMD Ryzen 5 7600 6-Core Processor".into(),
    after: cpu().info.name,
  };
  let detected = day(2).and_hms_opt(18, 20, 0).map(|moment| DetectedChange {
    moment,
    parts: vec![replaced],
  });
  Cooling {
    detected: detected.into_iter().collect(),
    has_no_temperature: false,
    bands: cooling_bands(),
    covariates: cooling_covariates(),
    comparisons: vec![fan_change(day(68)), cooler_change(day(60))],
    temperatures: period_temperatures(day),
    changes: HardwareChanges {
      list: changes.into_iter().flatten().collect(),
      periods: periods
        .map(|(period, baseline)| PeriodBaseline { period, baseline })
        .to_vec(),
    },
    verdict: CoolingVerdict {
      level: Level::Steady,
      reading: Reading::IdleAboveRoom,
      baseline: Some(Window {
        start: day(60),
        end: day(54),
        average: 17.6,
      }),
      recent: Some(Window {
        start: day(7),
        end: day(1),
        average: 18.7,
      }),
      year_ago: None,
      days: 0,
    },
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::insights::history::Period;

  #[test]
  fn generated_values_stay_in_range_all_day() {
    for time in (1_800_000_000..1_800_086_400).step_by(613) {
      let snapshot = snapshot(time);
      assert!((0. ..=100.).contains(&snapshot.cpu_usage));
      assert!((0. ..=100.).contains(&snapshot.memory_usage));
      assert!(
        snapshot
          .processors_usage
          .iter()
          .all(|v| (0. ..=100.).contains(v))
      );
    }
  }

  #[test]
  fn generated_history_covers_every_bucket() {
    let range = Selection::Latest(Period::Day).resolve(crate::clock::now());
    let history = history(range, Some(GPU_NAME));
    let cpu = history.cpu.unwrap();
    assert_eq!(cpu.average.len(), history.buckets.len());
    assert_eq!(cpu.range.len(), history.buckets.len());
    assert!(cpu.average.iter().any(Option::is_none));
  }

  #[test]
  fn each_adapter_has_its_own_history() {
    let range = Selection::Latest(Period::Day).resolve(crate::clock::now());
    let read = |name| history(range, Some(name)).gpu.unwrap();
    let (discrete, integrated) = (read(GPU_NAME), read(INTEGRATED_GPU_NAME));
    assert_ne!(discrete.usage, integrated.usage);
    assert!(!integrated.usage.unwrap().is_empty());
    assert!(integrated.temperature.unwrap().is_empty());
    assert!(integrated.memory.unwrap().is_empty());
    assert_eq!(history(range, None).gpu, None);
  }
}
