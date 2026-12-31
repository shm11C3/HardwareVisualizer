#![cfg(feature = "duckdb-archive")]
//! Archive Export (#3314) through the dispatch boundary: minutes written by the
//! production archive writers, read back from the CSV files.
//!
//! One sequential test, like `duckdb_dispatch.rs`, because the boundary's state
//! is process-wide. The formatting rules are unit-tested beside
//! `hardviz_persistence::archive_export`.

use std::path::Path;

use chrono::{DateTime, Duration, Utc};
use hardviz_persistence::archive_data::{
  AmbientData, FanArchiveRow, GpuData, HardwareArchiveRow, HardwareData,
  ProcessGpuStatData, ProcessStatData,
};
use hardviz_persistence::archive_export::{ArchiveExportKind, export_csv};
use hardviz_persistence::database::dispatch::{self, NativeOnly};
use hardviz_persistence::database::native_database::{
  AuthorityPaths, AuthorityState, create_empty_native_database,
};
use hardviz_persistence::database::native_schema;

const NONE: HardwareData = HardwareData {
  avg: None,
  max: None,
  min: None,
};

fn at(text: &str) -> DateTime<Utc> {
  text.parse().unwrap()
}

fn process(pid: i32, name: &str) -> ProcessStatData {
  ProcessStatData {
    pid,
    process_name: name.to_owned(),
    cpu_usage: 12.5,
    memory_usage: 2048,
    execution_sec: 60,
  }
}

async fn write_machine(cpu_avg: f32, at: DateTime<Utc>) {
  let row = HardwareArchiveRow {
    cpu: HardwareData {
      avg: Some(cpu_avg),
      max: Some(99.5),
      min: Some(0.0),
    },
    memory: HardwareData {
      avg: Some(50.0),
      max: Some(51.0),
      min: Some(49.0),
    },
    cpu_temperature: NONE,
    cpu_power: HardwareData {
      avg: Some(65.1),
      max: Some(88.0),
      min: Some(20.0),
    },
    gpu_power: NONE,
    ane_power: NONE,
    package_power: NONE,
  };
  dispatch::data_archive::insert(row, at).await.unwrap();
}

/// The file's lines without the local time, which depends on the machine that
/// runs the test.
fn utc_lines(path: &Path) -> Vec<String> {
  let text = std::fs::read_to_string(path).unwrap();
  let text = text.strip_prefix('\u{feff}').expect("a byte order mark");
  text
    .strip_suffix("\r\n")
    .expect("a line break at the end")
    .split("\r\n")
    .map(|line| line.split_once(',').unwrap().1.to_owned())
    .collect()
}

#[tokio::test]
async fn a_period_is_exported_as_it_was_recorded() {
  let directory = tempfile::tempdir().unwrap();
  let file = directory.path().join("export.csv");
  let start = at("2026-12-01T00:00:00Z");
  let end = at("2026-12-11T00:00:00Z");
  let export = async |kind| match export_csv(kind, start, end, &file).await.unwrap() {
    NativeOnly::Available(export) => (export.rows, utc_lines(&file)),
    NativeOnly::NeedsNativeDatabase => panic!("the native database is selected"),
  };

  // --- Before a native database is selected, no file appears. ---
  assert!(matches!(
    export_csv(ArchiveExportKind::Hardware, start, end, &file)
      .await
      .unwrap(),
    NativeOnly::NeedsNativeDatabase
  ));
  assert!(!file.exists());

  let database = directory.path().join("database");
  std::fs::create_dir(&database).unwrap();
  let paths =
    AuthorityPaths::in_directory(&database, "hv-database.db", "hv-database.duckdb");
  create_empty_native_database(paths.clone(), native_schema::get_native_schema())
    .await
    .unwrap();
  assert!(dispatch::init(paths, native_schema::NATIVE_SCHEMA_VERSION));
  assert_eq!(
    dispatch::reobserve_authority().await.unwrap(),
    AuthorityState::NativeSelected
  );

  // --- An empty period gives a file with only the header, for every kind. ---
  for kind in ArchiveExportKind::ALL {
    let (rows, lines) = export(kind).await;
    assert_eq!(rows, 0);
    assert_eq!(lines, [format!("time_utc,{}", kind.columns().join(","))]);
  }

  // The first and last minute inside the period, minutes one read window (a
  // day) apart, a gap of days, and a minute just outside each end.
  let first = at("2026-12-01T00:00:00.250Z");
  write_machine(1.0, start - Duration::milliseconds(1)).await;
  write_machine(2.0, first).await;
  write_machine(3.0, first + Duration::days(1)).await;
  write_machine(0.1, end - Duration::milliseconds(1)).await;
  write_machine(5.0, end).await;

  let (rows, lines) = export(ArchiveExportKind::Hardware).await;
  assert_eq!(rows, 3);
  let rest = "0,99.5,50,49,51,,,,65.1,20,88,,,,,,,,,";
  assert_eq!(
    lines[1..],
    [
      format!("2026-12-01T00:00:00Z,2,{rest}"),
      format!("2026-12-02T00:00:00Z,3,{rest}"),
      format!("2026-12-10T23:59:59Z,0.1,{rest}"),
    ]
  );

  // --- The kinds with several rows per minute. ---
  let gpu = GpuData {
    gpu_id: Some("internal-id".to_owned()),
    gpu_name: "Test GPU".to_owned(),
    usage_avg: Some(70.5),
    usage_max: Some(95.0),
    usage_min: Some(40.0),
    temperature_avg: Some(65.5),
    temperature_max: Some(70),
    temperature_min: Some(60),
    dedicated_memory_avg: Some(25_165_825),
    dedicated_memory_max: Some(25_165_826),
    dedicated_memory_min: Some(25_165_824),
    core_clock_avg: Some(1800),
    core_clock_max: Some(2505),
    core_clock_min: Some(210),
    memory_clock_avg: None,
    memory_clock_max: None,
    memory_clock_min: None,
  };
  dispatch::gpu_archive::insert(gpu, first).await.unwrap();
  assert_eq!(
    export(ArchiveExportKind::Gpu).await.1[1..],
    ["2026-12-01T00:00:00Z,Test GPU,70.5,40,95,65.5,60,70,\
      25165825,25165824,25165826,1800,210,2505,,,"]
  );

  let fans = [("Fan 1", 900), ("Fan 2", 0)].map(|(source, rpm)| FanArchiveRow {
    source: source.to_owned(),
    rpm,
  });
  dispatch::fan_archive::insert(fans.to_vec(), first)
    .await
    .unwrap();
  assert_eq!(
    export(ArchiveExportKind::Fan).await.1[1..],
    [
      "2026-12-01T00:00:00Z,Fan 1,900",
      "2026-12-01T00:00:00Z,Fan 2,0"
    ]
  );

  let ambient = AmbientData {
    source: "Meter".to_owned(),
    temperature: 21.3,
    humidity: None,
  };
  dispatch::ambient_archive::insert(vec![ambient], first)
    .await
    .unwrap();
  assert_eq!(
    export(ArchiveExportKind::Ambient).await.1[1..],
    ["2026-12-01T00:00:00Z,Meter,21.3,"]
  );

  // GPU collection covers the first minute and not the second, so only in the
  // first is a process without a GPU row known to use none.
  let second = first + Duration::minutes(1);
  dispatch::process_stats::insert(
    vec![process(1, "game.exe"), process(2, "idle.exe")],
    first,
  )
  .await
  .unwrap();
  let used = ProcessGpuStatData {
    pid: 1,
    process_name: "game.exe".to_owned(),
    gpu_usage: 80.5,
    covered_seconds: 60.0,
  };
  dispatch::process_gpu_stats::insert(vec![used], 60.0, first)
    .await
    .unwrap();
  // A running time of 0 is one the archive could not tell.
  let unknown_time = ProcessStatData {
    execution_sec: 0,
    ..process(2, "idle.exe")
  };
  dispatch::process_stats::insert(vec![unknown_time], second)
    .await
    .unwrap();
  assert_eq!(
    export(ArchiveExportKind::Process).await.1[1..],
    [
      "2026-12-01T00:00:00Z,game.exe,1,12.5,2048,60,80.5",
      "2026-12-01T00:00:00Z,idle.exe,2,12.5,2048,60,0",
      "2026-12-01T00:01:00Z,idle.exe,2,12.5,2048,,",
    ]
  );

  // --- A failed export keeps the file that was there and leaves no other. ---
  // The complete temporary file cannot replace a folder.
  assert!(
    export_csv(ArchiveExportKind::Fan, start, end, &database)
      .await
      .is_err()
  );
  let before = std::fs::read(&file).unwrap();
  dispatch::shutdown().await.unwrap();
  assert!(
    export_csv(ArchiveExportKind::Fan, start, end, &file)
      .await
      .is_err()
  );
  assert_eq!(std::fs::read(&file).unwrap(), before);
  assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 2);
}
