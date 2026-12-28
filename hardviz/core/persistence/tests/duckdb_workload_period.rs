#![cfg(feature = "duckdb-archive")]
//! Workload Periods (#3162) read from a native database built from App's own
//! schema and written by the production archive writers.
//!
//! The joining rules themselves are unit-tested beside
//! `hardviz_persistence::workload_period`; this proves the reads: per-name
//! summing across processes, the coverage-weighted GPU minute, the start of
//! GPU recording, the minutes GPU collection did not cover (#3169), and the machine-wide readings selected by each period's own
//! stored stamps.

mod native_support;

use chrono::{DateTime, Duration, Utc};
use hardviz_persistence::archive_data::{
  GpuData, HardwareArchiveRow, HardwareData, ProcessGpuStatData, ProcessStatData,
};
use hardviz_persistence::database::native_database::{
  AUTHORITY_MARKER_FILE_NAME, AuthorityPaths, NativeCancellation, NativeDatabase,
  NativeDatabaseOptions, create_empty_native_database, data_archive, gpu_archive,
  process_gpu_stats, process_stats, workload_period,
};
use hardviz_persistence::workload_period::{MetricSummary, WorkloadPeriods};
use native_support::app_native_schema;

/// A stamp with a fractional second, as the archive's ticks carry.
const BASE: &str = "2026-12-01T20:00:00.250Z";
const RANGE_START: &str = "2026-12-01T19:00:00.000Z";
const RANGE_END: &str = "2026-12-01T22:00:00.000Z";
/// One busy thread is 6.25 % of this CPU.
const LOGICAL_PROCESSORS: usize = 16;

fn minute(offset: i64) -> DateTime<Utc> {
  BASE.parse::<DateTime<Utc>>().unwrap() + Duration::minutes(offset)
}

fn process(pid: i32, name: &str, cpu_usage: f32) -> ProcessStatData {
  ProcessStatData {
    pid,
    process_name: name.to_owned(),
    cpu_usage,
    memory_usage: 1024,
    execution_sec: 60,
  }
}

fn reading(avg: f32, max: f32) -> HardwareData {
  HardwareData {
    avg: Some(avg),
    max: Some(max),
    min: Some(avg),
  }
}

fn machine(offset: i64) -> HardwareArchiveRow {
  let offset = offset as f32;
  HardwareArchiveRow {
    cpu: reading(40.0, 50.0),
    memory: reading(60.0, 61.0),
    cpu_temperature: reading(50.0 + offset, 60.0 + offset),
    cpu_power: reading(30.0, 45.0),
    gpu_power: HardwareData {
      avg: None,
      max: None,
      min: None,
    },
    ane_power: HardwareData {
      avg: None,
      max: None,
      min: None,
    },
    package_power: reading(80.0, 90.0),
  }
}

fn gpu(name: &str, temperature: i32) -> GpuData {
  GpuData {
    gpu_id: None,
    gpu_name: name.to_owned(),
    usage_avg: Some(70.0),
    usage_max: Some(95.0),
    usage_min: Some(40.0),
    temperature_avg: Some(temperature as f32),
    temperature_max: Some(temperature + 2),
    temperature_min: Some(temperature - 2),
    dedicated_memory_avg: Some(4000),
    dedicated_memory_max: Some(4500),
    dedicated_memory_min: Some(3500),
    core_clock_avg: Some(1800),
    core_clock_max: Some(2505),
    core_clock_min: Some(210),
    memory_clock_avg: Some(6500),
    memory_clock_max: Some(7001),
    memory_clock_min: Some(405),
  }
}

async fn open_database(directory: &std::path::Path) -> NativeDatabase {
  let paths = AuthorityPaths {
    source_database: directory.join("hv-database.db"),
    native_database: directory.join("hv-database.duckdb"),
    marker: directory.join(AUTHORITY_MARKER_FILE_NAME),
  };
  create_empty_native_database(paths.clone(), app_native_schema::get_native_schema())
    .await
    .unwrap();
  NativeDatabase::open(
    &paths.native_database,
    NativeDatabaseOptions::new(app_native_schema::NATIVE_SCHEMA_VERSION),
  )
  .await
  .unwrap()
}

/// Write one archive minute the way the archive worker writes it: every
/// family stamped with the same tick.
async fn write_minute(
  database: &NativeDatabase,
  offset: i64,
  processes: Vec<ProcessStatData>,
  gpu_rows: Vec<ProcessGpuStatData>,
  gpu_collected_seconds: f64,
) {
  let at = minute(offset);
  data_archive::insert(database, NativeCancellation::new(), machine(offset), at)
    .await
    .unwrap();
  for row in [gpu("Test GPU", 70 + offset as i32), gpu("Unknown", 99)] {
    gpu_archive::insert(database, NativeCancellation::new(), row, at)
      .await
      .unwrap();
  }
  process_stats::insert(database, NativeCancellation::new(), processes, at)
    .await
    .unwrap();
  process_gpu_stats::insert(
    database,
    NativeCancellation::new(),
    gpu_rows,
    gpu_collected_seconds,
    at,
  )
  .await
  .unwrap();
}

async fn select(database: &NativeDatabase) -> WorkloadPeriods {
  workload_period::select_workload_periods(
    database,
    NativeCancellation::new(),
    RANGE_START.to_owned(),
    RANGE_END.to_owned(),
    LOGICAL_PROCESSORS,
  )
  .await
  .unwrap()
}

#[tokio::test]
async fn an_empty_archive_has_no_periods() {
  let directory = tempfile::tempdir().unwrap();
  let database = open_database(directory.path()).await;

  let periods = select(&database).await;

  assert!(periods.periods.is_empty());
  database.close().await.unwrap();
}

#[tokio::test]
async fn periods_are_detected_per_name_with_their_machine_wide_readings() {
  let directory = tempfile::tempdir().unwrap();
  let database = open_database(directory.path()).await;

  // A GPU-bound game for ten minutes: low CPU, its GPU covering half of each
  // minute at 80 %, which is a 40 % minute average.
  for offset in 0..10 {
    write_minute(
      &database,
      offset,
      vec![
        process(100, "game.exe", 5.0),
        process(7, "explorer.exe", 1.0),
      ],
      vec![ProcessGpuStatData {
        pid: 100,
        process_name: "game.exe".to_owned(),
        gpu_usage: 80.0,
        covered_seconds: 30.0,
      }],
      60.0,
    )
    .await;
  }
  // A parallel compile: no single rustc passes the CPU threshold, their sum
  // does. It pauses at minute 23, a quiet minute inside the period.
  for offset in 20..27 {
    let cpu_usage = if offset == 23 { 2.0 } else { 4.0 };
    write_minute(
      &database,
      offset,
      vec![
        process(200, "rustc", cpu_usage),
        process(201, "rustc", cpu_usage),
      ],
      Vec::new(),
      60.0,
    )
    .await;
  }

  let periods = select(&database).await;

  assert_eq!(periods.periods.len(), 2);

  let game = &periods.periods[0];
  assert_eq!(game.process_name, "game.exe");
  assert!(!game.generic_runtime);
  assert_eq!(game.start, minute(-1));
  assert_eq!(game.end, minute(9));
  assert_eq!(game.high_load_minutes, 10);
  assert!(game.gpu_usage_recorded);
  // Each minute counted as 40 %, but the game is shown at the 80 % it used
  // while its readings covered the minute, as Process Insight shows it.
  assert_eq!(
    game.process_gpu_usage,
    MetricSummary {
      avg: Some(80.0),
      max: Some(80.0),
      recorded_minutes: 10,
    }
  );
  assert!(game.overlapping_process_names.is_empty());
  // Minutes 0-9 only: the compile's minutes are outside this period.
  assert_eq!(
    game.system.cpu_temperature,
    MetricSummary {
      avg: Some(54.5),
      max: Some(69.0),
      recorded_minutes: 10,
    }
  );
  assert_eq!(game.system.gpu_power, MetricSummary::default());
  assert_eq!(game.gpus.len(), 1, "'Unknown' names no adapter");
  assert_eq!(game.gpus[0].gpu_name, "Test GPU");
  assert_eq!(
    game.gpus[0].temperature,
    MetricSummary {
      avg: Some(74.5),
      max: Some(81.0),
      recorded_minutes: 10,
    }
  );

  let compile = &periods.periods[1];
  assert_eq!(compile.process_name, "rustc");
  assert_eq!(compile.high_load_minutes, 6);
  // The machine-wide readings cover the whole span, the quiet minute too, so
  // they record more minutes than the period has high-load minutes.
  assert_eq!(compile.system.cpu_temperature.recorded_minutes, 7);
  assert_eq!(
    compile.process_cpu_usage,
    MetricSummary {
      avg: Some(8.0),
      max: Some(8.0),
      recorded_minutes: 6,
    }
  );
  // Collection covered every minute and rustc had no GPU reading, so it used
  // no GPU. The summary still shows no reading, as Process Insight does,
  // rather than a figure of zero.
  assert!(compile.gpu_usage_recorded);
  assert_eq!(compile.process_gpu_usage, MetricSummary::default());
  database.close().await.unwrap();
}

#[tokio::test]
async fn a_benchmark_that_ends_within_a_minute_is_a_period() {
  let directory = tempfile::tempdir().unwrap();
  let database = open_database(directory.path()).await;
  write_minute(
    &database,
    0,
    vec![process(100, "benchmark", 60.0), process(7, "updater", 12.0)],
    Vec::new(),
    60.0,
  )
  .await;

  let periods = select(&database).await;

  // The updater's one minute is high load but not heavy.
  assert_eq!(periods.periods.len(), 1);
  let benchmark = &periods.periods[0];
  assert_eq!(benchmark.process_name, "benchmark");
  assert_eq!((benchmark.start, benchmark.end), (minute(-1), minute(0)));
  assert_eq!(benchmark.system.cpu_temperature.recorded_minutes, 1);
  database.close().await.unwrap();
}

#[tokio::test]
async fn a_gpu_collection_outage_is_not_read_as_zero_gpu() {
  let directory = tempfile::tempdir().unwrap();
  let database = open_database(directory.path()).await;

  // A renderer's GPU row starts GPU recording and coverage at minute 0.
  write_minute(
    &database,
    0,
    vec![process(100, "renderer", 1.0)],
    vec![ProcessGpuStatData {
      pid: 100,
      process_name: "renderer".to_owned(),
      gpu_usage: 50.0,
      covered_seconds: 60.0,
    }],
    60.0,
  )
  .await;
  // A CPU-bound encoder runs from minute 10 to 19. GPU collection read nothing
  // in minutes 13 and 14, so its GPU use there is unknown.
  for offset in 10..20 {
    let collected_seconds = if (13..15).contains(&offset) {
      0.0
    } else {
      60.0
    };
    write_minute(
      &database,
      offset,
      vec![process(300, "encoder", 40.0)],
      Vec::new(),
      collected_seconds,
    )
    .await;
  }
  // A CPU-bound compile from minute 30, with collection covering every minute.
  for offset in 30..35 {
    write_minute(
      &database,
      offset,
      vec![process(400, "compiler", 40.0)],
      Vec::new(),
      60.0,
    )
    .await;
  }

  let periods = select(&database).await;

  let encoder = periods
    .periods
    .iter()
    .find(|period| period.process_name == "encoder")
    .unwrap();
  assert_eq!(encoder.high_load_minutes, 10);
  assert!(
    !encoder.gpu_usage_recorded,
    "the outage minutes must not read as measured zero GPU"
  );
  let compiler = periods
    .periods
    .iter()
    .find(|period| period.process_name == "compiler")
    .unwrap();
  assert!(compiler.gpu_usage_recorded);
  database.close().await.unwrap();
}
