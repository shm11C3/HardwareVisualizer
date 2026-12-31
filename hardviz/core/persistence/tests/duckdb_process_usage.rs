#![cfg(feature = "duckdb-archive")]
//! The use of apps and their processes over a period (#3312) through the dispatch
//! boundary, from minutes the production archive writers wrote.
//!
//! One sequential test, like `duckdb_dispatch.rs`, because the boundary's state is
//! process-wide. Each part has minutes of its own.

use chrono::{DateTime, Duration, Utc};
use hardviz_persistence::archive_data::{ProcessGpuStatData, ProcessStatData};
use hardviz_persistence::database::dispatch::{self, NativeOnly};
use hardviz_persistence::database::native_database::{
  AuthorityPaths, AuthorityState, create_empty_native_database,
};
use hardviz_persistence::database::native_schema;
use hardviz_persistence::process_usage::{
  AppProcessUsage, AppUsage, PeriodGpuUsage, app_process_usage, app_usage,
};

/// A stamp with a fractional second, as the archive's ticks carry.
fn minute(offset: i64) -> DateTime<Utc> {
  "2026-12-01T20:00:00.250Z".parse::<DateTime<Utc>>().unwrap() + Duration::minutes(offset)
}

fn process(pid: i32, name: &str, cpu_usage: f32) -> ProcessStatData {
  ProcessStatData {
    pid,
    process_name: name.to_owned(),
    cpu_usage,
    memory_usage: 1000,
    execution_sec: 3600,
  }
}

fn with_memory(
  pid: i32,
  name: &str,
  memory_usage: i32,
  execution_sec: i32,
) -> ProcessStatData {
  ProcessStatData {
    memory_usage,
    execution_sec,
    ..process(pid, name, 1.0)
  }
}

fn gpu(pid: i32, name: &str, gpu_usage: f64, covered_seconds: f64) -> ProcessGpuStatData {
  ProcessGpuStatData {
    pid,
    process_name: name.to_owned(),
    gpu_usage,
    covered_seconds,
  }
}

async fn select_native_database(directory: &std::path::Path) {
  let paths =
    AuthorityPaths::in_directory(directory, "hv-database.db", "hv-database.duckdb");
  create_empty_native_database(paths.clone(), native_schema::get_native_schema())
    .await
    .unwrap();
  assert!(dispatch::init(paths, native_schema::NATIVE_SCHEMA_VERSION));
  assert_eq!(
    dispatch::reobserve_authority().await.unwrap(),
    AuthorityState::NativeSelected
  );
}

/// One archive minute. `collected_seconds` of 0 is a minute in which GPU
/// collection did not work, or one from before its coverage was recorded.
async fn write_minute(
  offset: i64,
  processes: Vec<ProcessStatData>,
  gpu_rows: Vec<ProcessGpuStatData>,
  collected_seconds: f64,
) {
  let at = minute(offset);
  dispatch::process_stats::insert(processes, at)
    .await
    .unwrap();
  dispatch::process_gpu_stats::insert(gpu_rows, collected_seconds, at)
    .await
    .unwrap();
}

/// From the minute `first` up to, but not including, `end`.
async fn apps(first: i64, end: i64) -> Vec<AppUsage> {
  match app_usage(minute(first), minute(end)).await.unwrap() {
    NativeOnly::Available(apps) => apps,
    NativeOnly::NeedsNativeDatabase => panic!("the native database is selected"),
  }
}

async fn processes(name: &str, first: i64, end: i64) -> Vec<AppProcessUsage> {
  match app_process_usage(name, minute(first), minute(end))
    .await
    .unwrap()
  {
    NativeOnly::Available(processes) => processes,
    NativeOnly::NeedsNativeDatabase => panic!("the native database is selected"),
  }
}

#[tokio::test]
async fn a_period_says_what_each_app_used() {
  let directory = tempfile::tempdir().unwrap();
  select_native_database(directory.path()).await;

  an_empty_archive_has_no_apps().await;
  long_use_ranks_above_a_short_peak(0).await;
  an_app_is_the_sum_of_its_processes_and_opens_to_them(100).await;
  memory_adds_up_only_processes_that_ran_side_by_side(200).await;
  unknown_gpu_use_is_never_zero(300).await;
  days_add_up(10_000).await;

  dispatch::shutdown().await.unwrap();
}

async fn an_empty_archive_has_no_apps() {
  assert!(apps(0, 10).await.is_empty());
  assert!(processes("game", 0, 10).await.is_empty());
}

async fn long_use_ranks_above_a_short_peak(t: i64) {
  for offset in 0..10 {
    let mut rows = vec![process(1, "steady", 40.0)];
    if offset == 3 {
      rows.push(process(2, "peak", 60.0));
    }
    write_minute(t + offset, rows, Vec::new(), 0.0).await;
  }

  let apps = apps(t, t + 10).await;

  assert_eq!(apps.len(), 2);
  assert_eq!(apps[0].process_name, "steady");
  assert_eq!(apps[0].usage.cpu_minutes, 4.0);
  assert_eq!(apps[0].usage.avg_cpu_usage, 40.0);
  assert_eq!(apps[0].usage.recorded_minutes, 10);
  assert_eq!(apps[0].usage.last_seen, minute(t + 9));
  assert_eq!(apps[1].process_name, "peak");
  assert_eq!(apps[1].usage.cpu_minutes, 0.6);
  assert_eq!(apps[1].usage.avg_cpu_usage, 60.0);
  assert_eq!(apps[1].usage.recorded_minutes, 1);
  assert_eq!(apps[1].usage.last_seen, minute(t + 3));
}

async fn an_app_is_the_sum_of_its_processes_and_opens_to_them(t: i64) {
  write_minute(
    t,
    vec![
      process(10, "browser", 10.0),
      process(11, "browser", 20.0),
      // The same PID under another name is another app.
      process(10, "editor", 25.0),
    ],
    Vec::new(),
    0.0,
  )
  .await;
  write_minute(t + 1, vec![process(11, "browser", 30.0)], Vec::new(), 0.0).await;
  // Outside the period.
  write_minute(t + 2, vec![process(12, "browser", 90.0)], Vec::new(), 0.0).await;

  let apps = apps(t, t + 2).await;
  let browser = processes("browser", t, t + 2).await;

  assert_eq!(apps[0].process_name, "browser");
  assert_eq!(apps[0].usage.recorded_minutes, 2);
  assert_eq!(apps[0].usage.avg_cpu_usage, 30.0);
  assert_eq!(apps[1].process_name, "editor");
  assert_eq!(apps.len(), 2);

  assert_eq!(
    browser
      .iter()
      .map(|process| (
        process.pid,
        process.usage.avg_cpu_usage,
        process.usage.recorded_minutes
      ))
      .collect::<Vec<_>>(),
    vec![(11, 25.0, 2), (10, 10.0, 1)]
  );
}

async fn memory_adds_up_only_processes_that_ran_side_by_side(t: i64) {
  write_minute(
    t,
    vec![
      // Both there for the whole minute, and one that just started.
      with_memory(1, "browser", 3000, 3600),
      with_memory(2, "browser", 2000, 60),
      with_memory(3, "browser", 1000, 59),
      // One after another.
      with_memory(4, "compiler", 5000, 20),
      with_memory(5, "compiler", 7000, 20),
      // Unknown running times.
      with_memory(6, "unknown", 400, 0),
      with_memory(7, "unknown", 300, 0),
      // One that just started is larger than the rest together.
      with_memory(8, "game", 100, 3600),
      with_memory(9, "game", 9000, 30),
    ],
    Vec::new(),
    0.0,
  )
  .await;
  write_minute(
    t + 1,
    vec![with_memory(1, "browser", 1000, 3660)],
    Vec::new(),
    0.0,
  )
  .await;

  let apps = apps(t, t + 2).await;
  let memory = |name: &str| {
    let app = apps.iter().find(|app| app.process_name == name).unwrap();
    app.usage.avg_memory_kib
  };

  assert_eq!(memory("browser"), 3000.0);
  assert_eq!(memory("compiler"), 7000.0);
  assert_eq!(memory("unknown"), 400.0);
  assert_eq!(memory("game"), 9000.0);
  let compiler = processes("compiler", t, t + 2).await;
  assert_eq!(compiler[0].usage.avg_memory_kib, 5000.0);
  assert_eq!(compiler[1].usage.avg_memory_kib, 7000.0);
}

async fn unknown_gpu_use_is_never_zero(t: i64) {
  // Before coverage was recorded: only a reading says something.
  write_minute(
    t,
    vec![process(1, "game", 1.0), process(2, "old", 1.0)],
    vec![gpu(1, "game", 50.0, 30.0)],
    0.0,
  )
  .await;
  // Covered: no row means no use. Two processes share the GPU for half of it.
  write_minute(
    t + 1,
    vec![
      process(1, "game", 1.0),
      process(3, "game", 1.0),
      process(4, "idle", 1.0),
    ],
    vec![gpu(1, "game", 100.0, 30.0), gpu(3, "game", 60.0, 30.0)],
    60.0,
  )
  .await;
  // Collection did not work.
  write_minute(t + 2, vec![process(1, "game", 1.0)], Vec::new(), 0.0).await;

  let apps = apps(t, t + 3).await;
  let gpu_of = |name: &str| {
    let app = apps.iter().find(|app| app.process_name == name).unwrap();
    app.usage.gpu
  };

  assert_eq!(gpu_of("old"), None);
  assert_eq!(
    gpu_of("idle"),
    Some(PeriodGpuUsage {
      gpu_minutes: 0.0,
      avg_usage: 0.0,
      known_minutes: 1,
    })
  );
  let used = 50.0 * 30.0 + 160.0 * 30.0;
  assert_eq!(
    gpu_of("game"),
    Some(PeriodGpuUsage {
      gpu_minutes: used / 100.0 / 60.0,
      avg_usage: used / 90.0,
      known_minutes: 2,
    })
  );
  let game = processes("game", t, t + 3).await;
  assert_eq!(game[0].pid, 1);
  assert_eq!(
    game[0].usage.gpu.unwrap().avg_usage,
    (50.0 * 30.0 + 100.0 * 30.0) / 90.0
  );
}

/// The archive is read a day at a time, with one of the minutes exactly a day
/// after the first and a gap of days before the last.
async fn days_add_up(t: i64) {
  const DAY: i64 = 24 * 60;
  for (offset, cpu_usage) in [(0, 10.0), (DAY, 20.0), (5 * DAY + 7, 60.0)] {
    write_minute(
      t + offset,
      vec![process(1, "daily", cpu_usage)],
      vec![gpu(1, "daily", 30.0, 60.0)],
      60.0,
    )
    .await;
  }
  write_minute(t + 1, vec![process(2, "once", 50.0)], Vec::new(), 0.0).await;

  let end = t + 5 * DAY + 8;
  let apps = apps(t, end).await;

  assert_eq!(apps.len(), 2);
  assert_eq!(apps[0].process_name, "daily");
  let daily = &apps[0].usage;
  assert_eq!(daily.cpu_minutes, 0.9);
  assert_eq!(daily.avg_cpu_usage, 30.0);
  assert_eq!(daily.recorded_minutes, 3);
  assert_eq!(daily.avg_memory_kib, 1000.0);
  assert_eq!(daily.last_seen, minute(end - 1));
  assert_eq!(
    daily.gpu,
    Some(PeriodGpuUsage {
      gpu_minutes: 0.9,
      avg_usage: 30.0,
      known_minutes: 3,
    })
  );
  assert_eq!(apps[1].process_name, "once");
  assert_eq!(processes("daily", t, end).await[0].usage, *daily);
}
