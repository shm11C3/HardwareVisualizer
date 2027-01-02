//! What Core knows, as other programs get it. Every field is named here, so a new
//! one in Core stays private until somebody adds it.

use std::{
  collections::{HashMap, HashSet},
  sync::Arc,
  time::Instant,
};

use chrono::{DateTime, Utc};
use hardviz_core::{
  enums::hardware::DiskKind,
  models::{
    FanSpeedStatus, GpuClockLimitReason, GpuClockLimits, GpuMetric, GpuPower,
    MetricsSnapshot, MotherboardFanSpeed, SensorSupport,
    hardware::{GraphicInfo, MemoryInfo, MotherboardInfo, ProcessInfo, StorageInfo},
  },
};
use hardviz_mcp::query::{
  self, Capabilities, ClockLimitReason, Current, CurrentQuery, DriveKind,
  HistoryCapability, Inventory, Metric, MetricCapability, MetricReading, Name, Platform,
  ProcessUsage, ProcessUsageQuery, ProgramUsage, Reading, Subject, Support, UsageTime,
  Value,
};
use hardviz_persistence::workload_period::is_generic_runtime;

use super::archive::processes::{ranked, rounded};
use crate::{
  backend::Cpu,
  monitoring::live::{gibibytes, memory_type},
};

const GIBIBYTE: f64 = 1024. * 1024. * 1024.;

/// A snapshot does not say when it was made, so this is when it arrived.
#[derive(Clone)]
pub struct Latest {
  pub snapshot: Arc<MetricsSnapshot>,
  taken_at: DateTime<Utc>,
  arrived: Instant,
}

impl Latest {
  pub fn new(snapshot: Arc<MetricsSnapshot>) -> Self {
    Self {
      snapshot,
      taken_at: crate::clock::now(),
      arrived: Instant::now(),
    }
  }

  /// The longer of two measures: on some systems `Instant` stands still while the PC
  /// sleeps, and the clock can be set back.
  fn age_milliseconds(&self, now: DateTime<Utc>) -> u64 {
    let by_clock = (now - self.taken_at).num_milliseconds();
    let measured = self.arrived.elapsed().as_millis();
    u64::try_from(by_clock)
      .unwrap_or_default()
      .max(u64::try_from(measured).unwrap_or(u64::MAX))
  }
}

/// The collector measures the GPU use of programs every 10 seconds, and only while
/// the history is recorded.
const GPU_USE_IS_RECENT_MILLISECONDS: u64 = 30_000;

/// The programs that run now. `gpu` is the last snapshot with their GPU use.
/// `processes` also has the threads of Linux processes, each with the memory of the
/// whole process. The snapshot has none, so only what it knows counts.
pub fn process_usage(
  latest: &Latest,
  gpu: Option<&Latest>,
  processes: Vec<ProcessInfo>,
  query: &ProcessUsageQuery,
) -> ProcessUsage {
  let now = crate::clock::now();
  let gpu = gpu.filter(|gpu| gpu.age_milliseconds(now) < GPU_USE_IS_RECENT_MILLISECONDS);
  let known = latest.snapshot.processes.iter().map(|process| process.pid);
  let known: HashSet<u32> = known.collect();
  let measured = processes.iter().filter(|process| {
    // An id can be used again. The start is in seconds since 1970.
    gpu.is_some_and(|gpu| process.start_time as i64 <= gpu.taken_at.timestamp())
  });
  let measured: HashSet<u32> = measured
    .map(|process| process.pid.cast_unsigned())
    .filter(|pid| known.contains(pid))
    .collect();
  let gpu_percent = |name: &str| {
    let of_name = gpu?.snapshot.processes.iter();
    let of_name = of_name.filter(|process| process.name == name);
    let mut of_name = of_name
      .filter(|process| measured.contains(&process.pid))
      .peekable();
    // All of its processes started after the measurement.
    of_name.peek()?;
    let percents = of_name.filter_map(|process| process.gpu_usage?.average_percent());
    // Core knows that a program without a reading used no GPU meanwhile.
    Some(rounded(percents.fold(0., |sum, percent| sum + percent)))
  };
  let mut by_name: HashMap<String, (u32, f64, f64)> = HashMap::new();
  for process in processes {
    if !known.contains(&process.pid.cast_unsigned()) {
      continue;
    }
    let (count, cpu, mebibytes) = by_name.entry(process.name).or_default();
    *count += 1;
    *cpu += f64::from(process.cpu_usage);
    *mebibytes += f64::from(process.memory_usage);
  }
  let programs =
    by_name
      .into_iter()
      .map(|(name, (count, cpu, mebibytes))| ProgramUsage {
        is_shared_name: is_generic_runtime(&name),
        process_count: Some(count),
        cpu_percent: rounded(cpu),
        gpu_percent: gpu_percent(&name),
        memory_bytes: (mebibytes * 1024. * 1024.) as u64,
        recorded: None,
        name: Name::new(&name),
      });
  let programs = programs.collect();
  let age = latest.age_milliseconds(now);
  let time = UsageTime::now(latest.taken_at, age);
  ranked(query, time, programs)
}

/// What stays the same while the app runs. `None` until it has been read.
#[derive(Clone, Default)]
pub struct Parts {
  pub cpu: Option<Cpu>,
  pub memory: Option<MemoryInfo>,
  pub gpus: Option<Vec<GraphicInfo>>,
  pub motherboard: Option<MotherboardInfo>,
}

pub fn inventory(parts: &Parts, volumes: Option<&[StorageInfo]>) -> Inventory {
  let cpu = parts.cpu.as_ref().map(|cpu| query::Cpu {
    name: Name::new(&cpu.info.name),
    vendor: known(&cpu.info.vendor),
    core_count: above_zero(cpu.info.core_count),
  });
  let memory = parts.memory.as_ref().map(|memory| query::Memory {
    total_bytes: bytes(&memory.size),
    memory_type: memory_type(memory).map(Name::from),
    clock_megahertz: above_zero(memory.clock),
    module_count: above_zero(memory.memory_count),
    slot_count: above_zero(memory.total_slots),
  });
  let gpus = parts.gpus.as_ref().map(|gpus| {
    let gpus = gpus.iter().map(|gpu| query::Gpu {
      name: Name::new(&gpu.name),
      vendor: known(&gpu.vendor_name),
      dedicated_memory_bytes: bytes(&gpu.memory_size_dedicated),
    });
    gpus.collect()
  });
  let motherboard = parts.motherboard.as_ref().map(|board| query::Motherboard {
    manufacturer: known(&board.manufacturer),
    product: known(&board.product),
    bios_version: known(&board.bios_version),
  });
  let drives = volumes.map(|volumes| {
    let drives = volumes.iter().map(|volume| query::Drive {
      kind: match volume.storage_type {
        DiskKind::Ssd => DriveKind::Ssd,
        DiskKind::Hdd => DriveKind::Hdd,
        DiskKind::Unknown => DriveKind::Unknown,
      },
      // Core gives both in GB.
      size_bytes: gigabytes(volume.size).filter(|size| *size > 0),
      free_bytes: gigabytes(volume.free),
    });
    drives.collect()
  });
  Inventory {
    cpu,
    memory,
    gpus,
    motherboard,
    drives,
  }
}

/// Core has words for what the system does not tell.
fn known(text: &str) -> Option<Name> {
  let text = text.trim();
  let is_known = !["", "unknown", "n/a"].contains(&text.to_lowercase().as_str());
  is_known.then(|| Name::new(text))
}

fn above_zero(value: u32) -> Option<u32> {
  (value > 0).then_some(value)
}

fn bytes(size: &str) -> Option<u64> {
  gigabytes(gibibytes(size)?)
}

fn gigabytes(value: f32) -> Option<u64> {
  value
    .is_finite()
    .then(|| (f64::from(value) * GIBIBYTE).round() as u64)
}

pub fn capabilities(
  snapshot: &MetricsSnapshot,
  history: HistoryCapability,
) -> Capabilities {
  Capabilities {
    app_version: env!("CARGO_PKG_VERSION").to_owned(),
    platform: if cfg!(windows) {
      Platform::Windows
    } else if cfg!(target_os = "macos") {
      Platform::Macos
    } else {
      Platform::Linux
    },
    time_zone: time_zone(),
    metrics: Metric::ALL
      .map(|metric| {
        let readings = readings(metric, snapshot, &mut Vec::new());
        MetricCapability::new(metric, support(&readings))
      })
      .into(),
    history,
  }
}

fn time_zone() -> Option<String> {
  let zone = jiff::tz::TimeZone::system();
  // `jiff` has this name for a zone that it could not find.
  let name = zone.iana_name().filter(|name| *name != "Etc/Unknown")?;
  Some(name.to_owned())
}

/// What one device supports, the PC supports.
fn support(readings: &[MetricReading]) -> Support {
  let has = |wanted: fn(&Reading) -> bool| {
    readings.iter().any(|reading| wanted(&reading.reading))
  };
  if has(|reading| matches!(reading, Reading::Available { .. } | Reading::Unavailable)) {
    Support::Supported
  } else if has(|reading| *reading == Reading::Unknown) {
    Support::Unknown
  } else {
    Support::Unsupported
  }
}

/// `gpu_ids` are the ids of Core, of which the client sees only the place.
pub fn current(
  latest: &Latest,
  query: &CurrentQuery,
  gpu_ids: &mut Vec<String>,
) -> Current {
  let metrics = Metric::ALL
    .into_iter()
    .filter(|metric| query.wants(*metric));
  let readings = metrics.flat_map(|metric| readings(metric, &latest.snapshot, gpu_ids));
  let age = latest.age_milliseconds(crate::clock::now());
  Current::new(latest.taken_at, age, readings.collect())
}

/// At least one, so that a metric without a device still says why it has no value.
fn readings(
  metric: Metric,
  snapshot: &MetricsSnapshot,
  gpu_ids: &mut Vec<String>,
) -> Vec<MetricReading> {
  let power = &snapshot.power_draw;
  // Core reads the power of the other parts of an Apple chip only on macOS.
  let missing_power = if cfg!(target_os = "macos") {
    Reading::Unknown
  } else {
    Reading::Unsupported
  };
  let machine = |reading| vec![MetricReading::new(metric, Subject::Machine, reading)];
  let mut gpus = |read: fn(&GpuMetric) -> Reading| {
    if snapshot.gpus.is_empty() {
      return machine(Reading::Unknown);
    }
    let readings = snapshot.gpus.iter().map(|gpu| {
      let subject = Subject::Gpu {
        id: short_id(&gpu.gpu_id, gpu_ids),
        name: Name::new(&gpu.gpu_name),
      };
      MetricReading::new(metric, subject, read(gpu))
    });
    readings.collect()
  };
  match metric {
    Metric::CpuUsage => machine(number(Some(snapshot.cpu_usage), Reading::Unavailable)),
    Metric::MemoryUsage => {
      machine(number(Some(snapshot.memory_usage), Reading::Unavailable))
    }
    Metric::CpuTemperature => machine(number(snapshot.cpu_temperature, Reading::Unknown)),
    Metric::CpuPower => {
      let missing = missing(snapshot.cpu_power_support);
      machine(number(power.cpu_watts, missing))
    }
    Metric::GpuPower if cfg!(target_os = "macos") => {
      machine(number(power.gpu_watts, missing_power))
    }
    Metric::GpuPower => gpus(|gpu| match gpu.gpu_power {
      GpuPower::Watts(watts) => number(Some(watts), Reading::Unavailable),
      GpuPower::Unsupported => Reading::Unsupported,
      GpuPower::Unknown => Reading::Unknown,
    }),
    Metric::AnePower => machine(number(power.ane_watts, missing_power)),
    Metric::PackagePower => machine(number(power.package_watts, missing_power)),
    Metric::GpuUsage => gpus(|gpu| number(gpu.gpu_usage, Reading::Unknown)),
    Metric::GpuTemperature => gpus(|gpu| number(gpu.gpu_temperature, Reading::Unknown)),
    Metric::GpuMemoryDedicated => gpus(|gpu| {
      let kilobytes = gpu.gpu_dedicated_memory_usage_kb;
      number(kilobytes.map(|kb| kb * 1024.), Reading::Unknown)
    }),
    Metric::GpuClockCore => gpus(|gpu| {
      let clocks = &gpu.gpu_clocks;
      whole(clocks.core_mhz, missing(clocks.support))
    }),
    Metric::GpuClockMemory => gpus(|gpu| {
      let clocks = &gpu.gpu_clocks;
      whole(clocks.memory_mhz, missing(clocks.support))
    }),
    Metric::GpuClockLimits => gpus(|gpu| clock_limits(&gpu.gpu_clock_limits)),
    Metric::GpuFanLevel => gpus(|gpu| whole(gpu.gpu_cooler_level, Reading::Unknown)),
    Metric::MotherboardTemperature => {
      let sensors = snapshot.motherboard_temperatures.iter().map(|sensor| {
        let reading = number(Some(sensor.temperature), Reading::Unavailable);
        MetricReading::new(metric, sensor_of(&sensor.source, &sensor.name), reading)
      });
      let sensors: Vec<_> = sensors.collect();
      if sensors.is_empty() {
        return machine(Reading::Unknown);
      }
      sensors
    }
    Metric::MotherboardFan => {
      let fans = snapshot.motherboard_fan_speeds.iter().map(|fan| {
        MetricReading::new(metric, sensor_of(&fan.source, &fan.name), fan_speed(fan))
      });
      let fans: Vec<_> = fans.collect();
      if fans.is_empty() {
        return machine(missing(snapshot.motherboard_fan_support));
      }
      fans
    }
  }
}

fn sensor_of(source: &str, name: &str) -> Subject {
  Subject::Sensor {
    source: Name::new(source),
    name: Name::new(name),
  }
}

fn short_id(id: &str, known: &mut Vec<String>) -> String {
  let place = known.iter().position(|known| known == id);
  let place = place.unwrap_or_else(|| {
    known.push(id.to_owned());
    known.len() - 1
  });
  format!("gpu-{}", place + 1)
}

/// What a missing value means when Core knows whether the hardware has the sensor.
fn missing(support: SensorSupport) -> Reading {
  match support {
    SensorSupport::Supported => Reading::Unavailable,
    SensorSupport::Unsupported => Reading::Unsupported,
    SensorSupport::Unknown => Reading::Unknown,
  }
}

/// With two decimals: what is beyond comes from the conversion.
fn number(value: Option<f32>, missing: Reading) -> Reading {
  match value {
    Some(value) if value.is_finite() => {
      Reading::number((f64::from(value) * 100.).round() / 100.)
    }
    _ => missing,
  }
}

fn whole(value: Option<u32>, missing: Reading) -> Reading {
  value.map_or(missing, |value| Reading::number(f64::from(value)))
}

fn fan_speed(fan: &MotherboardFanSpeed) -> Reading {
  match fan.status {
    FanSpeedStatus::Active => whole(fan.rpm, Reading::Unavailable),
    // It stands still, or nothing is connected.
    FanSpeedStatus::Inactive => whole(fan.rpm.or(Some(0)), Reading::Unavailable),
    FanSpeedStatus::Invalid => Reading::Unavailable,
  }
}

fn clock_limits(limits: &GpuClockLimits) -> Reading {
  let reasons = match limits {
    GpuClockLimits::Unknown => return Reading::Unknown,
    GpuClockLimits::Unsupported => return Reading::Unsupported,
    GpuClockLimits::Reported(reasons) => reasons,
  };
  let reasons = reasons.iter().map(|reason| match reason {
    GpuClockLimitReason::PowerLimit => ClockLimitReason::PowerLimit,
    GpuClockLimitReason::Thermal => ClockLimitReason::Thermal,
    GpuClockLimitReason::HardwareSlowdown => ClockLimitReason::HardwareSlowdown,
    GpuClockLimitReason::VoltageReliability => ClockLimitReason::VoltageReliability,
    GpuClockLimitReason::ClockSetting => ClockLimitReason::ClockSetting,
    GpuClockLimitReason::SyncBoost => ClockLimitReason::SyncBoost,
    GpuClockLimitReason::Idle => ClockLimitReason::Idle,
    GpuClockLimitReason::Other => ClockLimitReason::Other,
  });
  Reading::Available {
    value: Value::Reasons(reasons.collect()),
  }
}

#[cfg(test)]
pub mod tests {
  use chrono::TimeDelta;
  use hardviz_core::{
    models::{
      GpuClocks, MotherboardTemperature, PowerDraw, ProcessGpuUsageSpan, ProcessSample,
      hardware::CpuInfo,
    },
    utils::formatter::SizeUnit,
  };

  use hardviz_mcp::query::UsageOrder;

  use super::*;

  /// Stands in everything that no answer may have.
  const SECRET: &str = "secret";

  fn gpu(id: &str) -> GpuMetric {
    GpuMetric {
      gpu_id: format!("{SECRET}-{id}"),
      gpu_name: "Some GPU".into(),
      gpu_usage: Some(0.),
      gpu_temperature: None,
      gpu_source: "NVAPI".into(),
      gpu_dedicated_memory_usage_kb: Some(1024.),
      gpu_cooler_level: Some(30),
      gpu_clocks: GpuClocks {
        support: SensorSupport::Supported,
        core_mhz: Some(210),
        memory_mhz: None,
      },
      gpu_clock_limits: GpuClockLimits::Reported(vec![GpuClockLimitReason::Idle]),
      gpu_power: GpuPower::Unknown,
    }
  }

  fn fan(name: &str, rpm: Option<u32>, status: FanSpeedStatus) -> MotherboardFanSpeed {
    MotherboardFanSpeed {
      name: name.into(),
      rpm,
      status,
      source: "Some chip".into(),
    }
  }

  pub fn snapshot() -> MetricsSnapshot {
    MetricsSnapshot {
      cpu_usage: 12.345_678,
      memory_usage: 41.,
      processors_usage: vec![10., 20.],
      gpus: vec![gpu("a"), gpu("b")],
      power_draw: PowerDraw {
        gpu_watts: Some(48.),
        ..PowerDraw::default()
      },
      cpu_power_support: SensorSupport::Supported,
      cpu_fastest_core_clock_mhz: None,
      processes: vec![ProcessSample {
        pid: 1,
        name: SECRET.into(),
        cpu_usage: 1.,
        memory_kb: 1.,
        run_time_secs: 1,
        gpu_usage: None,
      }],
      process_gpu_collected_seconds: 0.,
      cpu_temperature: None,
      cpu_package_thermal_status: None,
      sensor_temperatures: Vec::new(),
      motherboard_temperatures: vec![MotherboardTemperature {
        name: "System 1".into(),
        temperature: f32::NAN,
        source: "Some chip".into(),
      }],
      motherboard_fan_speeds: vec![
        fan("Fan 1", Some(820), FanSpeedStatus::Active),
        fan("Fan 2", None, FanSpeedStatus::Inactive),
        fan("Fan 3", Some(60_000), FanSpeedStatus::Invalid),
      ],
      motherboard_fan_support: SensorSupport::Supported,
      super_io_identification: None,
      external_component_guidance_candidates: Vec::new(),
      optional_sensor_providers: Default::default(),
    }
  }

  fn read(snapshot: &MetricsSnapshot, metric: Metric) -> Vec<Reading> {
    let readings = readings(metric, snapshot, &mut Vec::new());
    readings.into_iter().map(|it| it.reading).collect()
  }

  #[test]
  fn the_programs_of_now_are_added_up_by_name() {
    let process = |pid, name: &str, cpu_usage| ProcessInfo {
      pid,
      start_time: 1,
      name: name.into(),
      cpu_usage,
      memory_usage: 1.5,
      gpu_usage: None,
    };
    let processes = || {
      vec![
        process(1, "browser", 2.),
        process(2, "java", 5.),
        process(3, "browser", 4.5),
        // A thread.
        process(4, "browser", 4.5),
      ]
    };
    let mut measured = snapshot();
    measured.process_gpu_collected_seconds = 10.;
    measured.processes[0].name = "browser".into();
    measured.processes[0].gpu_usage = Some(ProcessGpuUsageSpan {
      usage_percent_seconds: 300.,
      covered_seconds: 10.,
    });
    let before_java = Latest::new(Arc::new(measured.clone()));
    measured.processes.push(ProcessSample {
      pid: 2,
      name: "java".into(),
      gpu_usage: None,
      ..measured.processes[0].clone()
    });
    let measured = Latest::new(Arc::new(measured));
    let mut running = snapshot();
    let sample = running.processes[0].clone();
    running.processes = [1, 2, 3]
      .map(|pid| ProcessSample {
        pid,
        ..sample.clone()
      })
      .into();
    let latest = Latest::new(Arc::new(running));
    let ask = |gpu, order_by| {
      let query = ProcessUsageQuery {
        order_by,
        ..Default::default()
      };
      let answer = process_usage(&latest, gpu, processes(), &query);
      assert_eq!(answer.program_count, 2);
      let programs = answer.programs.into_iter();
      programs
        .map(|it| (it.name.as_str().to_owned(), it.gpu_percent))
        .collect::<Vec<_>>()
    };
    let (browser, java) = ("browser".to_owned(), "java".to_owned());
    assert_eq!(
      ask(Some(&measured), UsageOrder::Cpu),
      [(browser.clone(), Some(30.)), (java.clone(), Some(0.))]
    );
    assert_eq!(
      ask(Some(&before_java), UsageOrder::Cpu),
      [(browser.clone(), Some(30.)), (java.clone(), None)]
    );
    // A process that has ended since says nothing about one that runs.
    let mut restarted = (*measured.snapshot).clone();
    restarted.processes[0].pid = 9;
    let restarted = Latest::new(Arc::new(restarted));
    assert_eq!(ask(Some(&restarted), UsageOrder::Cpu)[0].1, None);
    // Nor does one whose id is used again.
    let mut reused = processes();
    for process in &mut reused {
      process.start_time = measured.taken_at.timestamp() as u64 + 1;
    }
    let reused = process_usage(&latest, Some(&measured), reused, &Default::default());
    assert_eq!(reused.programs[0].gpu_percent, None);
    // On some systems the monotonic clock stands still while the PC sleeps.
    let mut before_sleep = measured.clone();
    before_sleep.taken_at -= chrono::TimeDelta::seconds(31);
    assert_eq!(ask(Some(&before_sleep), UsageOrder::Cpu)[0].1, None);
    // Without a measurement it is unknown.
    assert_eq!(ask(None, UsageOrder::Gpu), [(browser, None), (java, None)]);
    let answer = process_usage(&latest, None, processes(), &Default::default());
    let browser = &answer.programs[0];
    assert_eq!((browser.cpu_percent, browser.process_count), (6.5, Some(2)));
    assert_eq!(browser.memory_bytes, 3 * 1_024 * 1_024);
    assert!(answer.programs[1].is_shared_name);
  }

  fn no_history() -> HistoryCapability {
    HistoryCapability {
      available: false,
      recording: false,
      oldest_record: None,
      max_points: 0,
      max_series: 0,
    }
  }

  #[test]
  fn a_value_is_converted_and_zero_is_one() {
    let snapshot = snapshot();
    let number = Reading::number;
    for (metric, expected) in [
      (Metric::CpuUsage, vec![number(12.35)]),
      (Metric::GpuUsage, vec![number(0.); 2]),
      (Metric::GpuMemoryDedicated, vec![number(1_048_576.); 2]),
      (Metric::GpuClockCore, vec![number(210.); 2]),
      (
        Metric::GpuClockLimits,
        vec![
          Reading::Available {
            value: Value::Reasons(vec![ClockLimitReason::Idle]),
          };
          2
        ],
      ),
      (
        Metric::MotherboardFan,
        vec![number(820.), number(0.), Reading::Unavailable],
      ),
    ] {
      assert_eq!(read(&snapshot, metric), expected, "{metric:?}");
    }
  }

  #[test]
  fn a_missing_value_says_only_what_core_knows() {
    let mut snapshot = snapshot();
    use Reading::{Unavailable, Unknown, Unsupported};
    assert_eq!(read(&snapshot, Metric::CpuPower), [Unavailable]);
    assert_eq!(read(&snapshot, Metric::CpuTemperature), [Unknown]);
    assert_eq!(read(&snapshot, Metric::GpuTemperature), [Unknown, Unknown]);
    assert_eq!(
      read(&snapshot, Metric::MotherboardTemperature),
      [Unavailable]
    );

    snapshot.cpu_power_support = SensorSupport::Unsupported;
    snapshot.motherboard_fan_support = SensorSupport::Unsupported;
    snapshot.motherboard_fan_speeds.clear();
    snapshot.motherboard_temperatures.clear();
    snapshot.gpus.clear();
    assert_eq!(read(&snapshot, Metric::CpuPower), [Unsupported]);
    assert_eq!(read(&snapshot, Metric::MotherboardFan), [Unsupported]);
    assert_eq!(read(&snapshot, Metric::MotherboardTemperature), [Unknown]);
    assert_eq!(read(&snapshot, Metric::GpuUsage), [Unknown]);
  }

  #[test]
  fn the_gpu_power_is_the_one_of_each_gpu_except_on_macos() {
    let mut snapshot = snapshot();
    snapshot.gpus[0].gpu_power = GpuPower::Watts(21.5);
    snapshot.gpus[1].gpu_power = GpuPower::Unsupported;
    let expected = if cfg!(target_os = "macos") {
      vec![Reading::number(48.)]
    } else {
      vec![Reading::number(21.5), Reading::Unsupported]
    };
    assert_eq!(read(&snapshot, Metric::GpuPower), expected);
  }

  #[test]
  fn every_metric_has_a_support_state() {
    let mut snapshot = snapshot();
    snapshot.power_draw = PowerDraw::default();
    let capabilities = capabilities(&snapshot, no_history());
    assert_eq!(capabilities.metrics.len(), Metric::ALL.len());
    let of = |metric| {
      let mut metrics = capabilities.metrics.iter();
      metrics.find(|it| it.metric == metric).unwrap().support
    };
    assert_eq!(of(Metric::CpuUsage), Support::Supported);
    // It has no value now.
    assert_eq!(of(Metric::CpuPower), Support::Supported);
    assert_eq!(of(Metric::CpuTemperature), Support::Unknown);
    if !cfg!(target_os = "macos") {
      for metric in [Metric::AnePower, Metric::PackagePower] {
        assert_eq!(of(metric), Support::Unsupported, "{metric:?}");
      }
    }
  }

  #[test]
  fn a_gpu_keeps_its_id_when_another_one_goes_away() {
    let mut ids = Vec::new();
    let mut subjects = |snapshot: &MetricsSnapshot| {
      let readings = readings(Metric::GpuUsage, snapshot, &mut ids).into_iter();
      let ids = readings.map(|reading| match reading.subject {
        Subject::Gpu { id, .. } => id,
        subject => panic!("{subject:?}"),
      });
      ids.collect::<Vec<_>>()
    };
    let mut snapshot = snapshot();
    assert_eq!(subjects(&snapshot), ["gpu-1", "gpu-2"]);
    snapshot.gpus.remove(0);
    assert_eq!(subjects(&snapshot), ["gpu-2"]);
  }

  #[test]
  fn readings_from_before_the_pc_slept_are_stale() {
    let latest = Latest::new(Arc::new(snapshot()));
    let now = latest.taken_at;
    assert!(latest.age_milliseconds(now) < 5_000);
    let after_sleep = now + TimeDelta::hours(1);
    assert_eq!(latest.age_milliseconds(after_sleep), 3_600_000);
    // The clock was set back.
    assert!(latest.age_milliseconds(now - TimeDelta::hours(1)) < 5_000);
  }

  fn parts() -> Parts {
    Parts {
      cpu: Some(Cpu {
        info: CpuInfo {
          name: "Some CPU".into(),
          vendor: String::new(),
          core_count: 0,
          clock: 4_000,
          clock_unit: "MHz".into(),
          cpu_name: "cpu0".into(),
        },
        threads: 16,
      }),
      memory: Some(MemoryInfo {
        size: "32.0 GB".into(),
        clock: 0,
        clock_unit: "MHz".into(),
        memory_count: 2,
        total_slots: 0,
        memory_type: "Unknown".into(),
        is_detailed: false,
      }),
      gpus: Some(vec![GraphicInfo {
        id: SECRET.into(),
        name: "Some GPU".into(),
        vendor_name: "Unknown".into(),
        clock: 0,
        memory_size: "N/A".into(),
        memory_size_dedicated: "8192 MB".into(),
        core_count: None,
      }]),
      motherboard: Some(MotherboardInfo {
        manufacturer: "Some maker".into(),
        product: "Some board".into(),
        version: "1".into(),
        serial_number: SECRET.into(),
        bios_vendor: "Some vendor".into(),
        bios_version: "N/A".into(),
        bios_release_date: String::new(),
      }),
    }
  }

  fn volume() -> StorageInfo {
    StorageInfo {
      name: format!("/media/{SECRET}"),
      size: 100.,
      size_unit: SizeUnit::GBytes,
      free: 0.,
      free_unit: SizeUnit::GBytes,
      storage_type: DiskKind::Ssd,
      file_system: "ext4".into(),
    }
  }

  #[test]
  fn what_the_pc_does_not_tell_is_null() {
    let answer = inventory(&parts(), Some(&[volume()]));
    let cpu = answer.cpu.unwrap();
    assert_eq!((cpu.vendor, cpu.core_count), (None, None));
    let memory = answer.memory.unwrap();
    assert_eq!(memory.total_bytes, Some(34_359_738_368));
    assert_eq!(memory.memory_type, None);
    assert_eq!((memory.module_count, memory.slot_count), (Some(2), None));
    let gpu = &answer.gpus.unwrap()[0];
    assert_eq!(gpu.vendor, None);
    assert_eq!(gpu.dedicated_memory_bytes, Some(8_589_934_592));
    assert_eq!(answer.motherboard.unwrap().bios_version, None);
    let drive = &answer.drives.unwrap()[0];
    assert_eq!(drive.size_bytes, Some(107_374_182_400));
    // A full drive.
    assert_eq!(drive.free_bytes, Some(0));

    assert_eq!(inventory(&Parts::default(), None), Inventory::default());
  }

  #[test]
  fn no_answer_identifies_the_pc_or_names_a_program() {
    let latest = Latest::new(Arc::new(snapshot()));
    let answers = [
      serde_json::to_string(&inventory(&parts(), Some(&[volume()]))),
      serde_json::to_string(&capabilities(&latest.snapshot, no_history())),
      serde_json::to_string(&current(&latest, &CurrentQuery::default(), &mut Vec::new())),
    ];
    for answer in answers {
      let answer = answer.unwrap();
      assert!(!answer.contains(SECRET), "{answer}");
    }
  }
}
