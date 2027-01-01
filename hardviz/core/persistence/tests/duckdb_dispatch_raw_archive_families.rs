//! The four raw archive families through the dispatch boundary (#2134):
//! `DATA_ARCHIVE`, `GPU_DATA_ARCHIVE`, Ambient and Fan. The arithmetic of each is
//! in `duckdb_data_archive.rs`, `duckdb_gpu_archive.rs` and
//! `duckdb_ambient_fan.rs`.

mod selected_database;

use chrono::{DateTime, Utc};
use hardviz_persistence::archive_data::{
  AmbientData, FanArchiveRow, GpuData, HardwareArchiveRow, HardwareData,
};
use hardviz_persistence::database::archive_queries::{
  ArchiveBucketTimestamp, DataArchiveColumn, GpuArchiveColumn,
};
use hardviz_persistence::database::dispatch;
use selected_database::SelectedDatabase;

fn at(text: &str) -> DateTime<Utc> {
  text.parse().unwrap()
}

fn reading(avg: f32) -> HardwareData {
  HardwareData {
    avg: Some(avg),
    max: Some(avg + 1.0),
    min: Some(avg - 1.0),
  }
}

fn hardware_row(cpu_avg: f32) -> HardwareArchiveRow {
  HardwareArchiveRow {
    cpu: reading(cpu_avg),
    memory: reading(50.0),
    cpu_temperature: reading(60.0),
    cpu_power: reading(10.0),
    gpu_power: reading(20.0),
    ane_power: reading(1.0),
    package_power: reading(30.0),
  }
}

fn gpu_data(usage_avg: f32) -> GpuData {
  GpuData {
    gpu_id: Some("gpu-0".to_owned()),
    gpu_name: "Test GPU".to_owned(),
    usage_avg: Some(usage_avg),
    usage_max: Some(usage_avg + 1.0),
    usage_min: Some(usage_avg - 1.0),
    temperature_avg: Some(55.0),
    temperature_max: Some(60),
    temperature_min: Some(50),
    dedicated_memory_avg: Some(1024),
    dedicated_memory_max: Some(1100),
    dedicated_memory_min: Some(900),
    core_clock_avg: Some(1800),
    core_clock_max: Some(2505),
    core_clock_min: Some(210),
    memory_clock_avg: Some(6500),
    memory_clock_max: Some(7001),
    memory_clock_min: Some(405),
  }
}

// The window brackets both seeded rows with margin on each side: endpoints
// are compared as raw bytes (see `archive_queries::format_datetime`'s doc),
// so a bound landing exactly on a stored spelling can exclude that row - the
// margin here sidesteps that rather than depending on it.
const ROW_TIME: &str = "2026-09-01T00:00:00Z";
const SECOND_ROW_TIME: &str = "2026-09-01T00:05:00Z";
const WINDOW_START: &str = "2026-08-31T23:59:00Z";
const WINDOW_END: &str = "2026-09-01T00:10:00Z";
const BUCKET_WIDTH_MS: i64 = 60_000;

#[tokio::test]
async fn dispatch_routes_every_raw_archive_family_to_the_native_database() {
  let _database = SelectedDatabase::open().await;

  let timestamp = at(ROW_TIME);

  dispatch::data_archive::insert(hardware_row(10.0), timestamp)
    .await
    .unwrap();
  dispatch::gpu_archive::insert(gpu_data(40.0), timestamp)
    .await
    .unwrap();
  dispatch::ambient_archive::insert(
    vec![AmbientData {
      source: "Sensor A".to_owned(),
      temperature: 22.0,
      humidity: Some(45.0),
    }],
    timestamp,
  )
  .await
  .unwrap();
  dispatch::fan_archive::insert(
    vec![FanArchiveRow {
      source: "Fan 1".to_owned(),
      rpm: 1200,
    }],
    timestamp,
  )
  .await
  .unwrap();

  let start = at(WINDOW_START);
  let end = at(WINDOW_END);

  let data_first = dispatch::data_archive::select_data_archive_series(
    DataArchiveColumn::CpuAvg,
    &start,
    &end,
    BUCKET_WIDTH_MS,
    ArchiveBucketTimestamp::Start,
  )
  .await
  .unwrap();
  assert_eq!(data_first.iter().filter_map(|p| p.value).count(), 1);

  let gpu_first = dispatch::gpu_archive::select_gpu_archive_series(
    GpuArchiveColumn::UsageAvg,
    "Test GPU",
    &start,
    &end,
    BUCKET_WIDTH_MS,
    ArchiveBucketTimestamp::Start,
  )
  .await
  .unwrap();
  assert_eq!(gpu_first.iter().filter_map(|p| p.value).count(), 1);
  assert_eq!(
    dispatch::gpu_archive::select_gpu_names().await.unwrap(),
    vec!["Test GPU".to_owned()]
  );

  let ambient_first = dispatch::ambient_archive::select_ambient_archive_series(
    &start,
    &end,
    BUCKET_WIDTH_MS,
    ArchiveBucketTimestamp::Start,
  )
  .await
  .unwrap();
  assert_eq!(ambient_first.sources, vec!["Sensor A".to_owned()]);

  let fan_first = dispatch::fan_archive::select_fan_archive_series(
    &start,
    &end,
    BUCKET_WIDTH_MS,
    ArchiveBucketTimestamp::Start,
  )
  .await
  .unwrap();
  assert_eq!(fan_first.len(), 1);
  assert_eq!(fan_first[0].source, "Fan 1");

  let second_timestamp = at(SECOND_ROW_TIME);
  dispatch::data_archive::insert(hardware_row(20.0), second_timestamp)
    .await
    .unwrap();
  dispatch::gpu_archive::insert(gpu_data(50.0), second_timestamp)
    .await
    .unwrap();
  dispatch::ambient_archive::insert(
    vec![AmbientData {
      source: "Sensor A".to_owned(),
      temperature: 23.0,
      humidity: Some(44.0),
    }],
    second_timestamp,
  )
  .await
  .unwrap();
  dispatch::fan_archive::insert(
    vec![FanArchiveRow {
      source: "Fan 1".to_owned(),
      rpm: 1300,
    }],
    second_timestamp,
  )
  .await
  .unwrap();

  let data_final = dispatch::data_archive::select_data_archive_series(
    DataArchiveColumn::CpuAvg,
    &start,
    &end,
    BUCKET_WIDTH_MS,
    ArchiveBucketTimestamp::Start,
  )
  .await
  .unwrap();
  assert_eq!(data_final.iter().filter_map(|p| p.value).count(), 2);
}
