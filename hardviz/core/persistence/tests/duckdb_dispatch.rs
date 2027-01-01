//! The native-only families through the process-wide dispatch boundary (#2134),
//! written to and read from the production tables.
//!
//! One sequential test, because the boundary's state is process-wide.

mod selected_database;

use chrono::{DateTime, Utc};
use hardviz_persistence::archive_data::{
  ProcessExecutable, ProcessGpuStatData, ProcessStatData, VolumeCapacitySampleRow,
};
use hardviz_persistence::database::dispatch;
use hardviz_persistence::hardware_change::{
  self, HardwareChange, HardwareChangePart, HardwareChangeParts,
};
use hardviz_persistence::hardware_change_comparison;
use hardviz_persistence::period_temperature;
use hardviz_persistence::volume_capacity::{
  VolumeCapacityHistory, VolumeCapacityHistoryRange,
};
use selected_database::SelectedDatabase;

fn at(text: &str) -> DateTime<Utc> {
  text.parse().unwrap()
}

fn process(pid: i32, name: &str, cpu: f32) -> ProcessStatData {
  ProcessStatData {
    pid,
    process_name: name.to_owned(),
    cpu_usage: cpu,
    memory_usage: 1024,
    execution_sec: 10,
  }
}

const WINDOW_START: &str = "2026-08-31T00:00:00Z";
const WINDOW_END: &str = "2026-09-02T00:00:00Z";

#[tokio::test]
async fn every_native_only_family_is_served_through_the_boundary() {
  let database = SelectedDatabase::open().await;

  dispatch::process_stats::insert(
    vec![process(2, "native-proc", 20.0)],
    at("2026-09-01T00:05:00Z"),
  )
  .await
  .unwrap();
  let processes =
    dispatch::process_stats::select_process_stats(WINDOW_START, WINDOW_END, false)
      .await
      .unwrap();
  assert_eq!(processes.len(), 1);
  assert_eq!(processes[0].process_name, "native-proc");

  assert!(dispatch::process_gpu_stats::available().await.unwrap());
  dispatch::process_gpu_stats::insert(
    vec![gpu(2, "native-proc", 40.0)],
    60.0,
    at("2026-09-01T00:05:00Z"),
  )
  .await
  .unwrap();
  let dispatch::NativeOnly::Available(stats) = select_gpu().await else {
    panic!("the selected native database answers the GPU family");
  };
  assert_eq!(
    stats.recorded_since.as_deref(),
    Some("2026-09-01T00:05:00+00:00")
  );
  assert_eq!(stats.records.len(), 1);
  assert_eq!(stats.records[0].process_name, "native-proc");
  assert_eq!(stats.records[0].avg_gpu_usage, 40.0);

  // An executable path lives as long as its name has process records.
  dispatch::process_executables::record(vec![
    executable("native-proc"),
    executable("never-archived"),
  ])
  .await
  .unwrap();
  dispatch::process_executables::delete_unarchived()
    .await
    .unwrap();
  assert_eq!(
    dispatch::process_executables::select_all().await.unwrap(),
    dispatch::NativeOnly::Available(vec![executable("native-proc")])
  );

  dispatch::volume_capacity::record_samples(
    vec![volume(500)],
    at("2026-09-01T00:10:00Z"),
    "2026-09-01".parse().unwrap(),
  )
  .await
  .unwrap();
  dispatch::volume_capacity::record_samples(
    vec![volume(600)],
    at("2026-09-01T00:20:00Z"),
    "2026-09-01".parse().unwrap(),
  )
  .await
  .unwrap();
  // Storage Insight reads both tiers back through the same boundary.
  // Both tiers carry the daily records of the trend window as well.
  let dispatch::NativeOnly::Available(VolumeCapacityHistory::Samples {
    volumes: samples,
    trend_records,
  }) = dispatch::volume_capacity::history(
    VolumeCapacityHistoryRange::SamplesSince(at("2026-09-01T00:15:00Z")),
    "2026-09-01".parse().unwrap(),
  )
  .await
  .unwrap()
  else {
    panic!("the selected native database answers the sample tier");
  };
  assert_eq!(samples.len(), 1);
  assert!(samples[0].is_current);
  assert_eq!(samples[0].points.len(), 1);
  assert_eq!(samples[0].points[0].used_bytes, 600);
  assert_eq!(trend_records.len(), 1);
  assert_eq!(trend_records[0].points[0].end_used_bytes, 600);
  let dispatch::NativeOnly::Available(VolumeCapacityHistory::Records {
    volumes: records,
    trend_records,
  }) = dispatch::volume_capacity::history(
    VolumeCapacityHistoryRange::RecordsSince("2026-09-01".parse().unwrap()),
    "2026-09-02".parse().unwrap(),
  )
  .await
  .unwrap()
  else {
    panic!("the selected native database answers the record tier");
  };
  assert_eq!(records[0].points[0].end_used_bytes, 600);
  assert!(
    trend_records.is_empty(),
    "the trend window reads its own dates, not the period's"
  );

  // Hardware Change records are written and read through the same boundary,
  // into the production table.
  let today = chrono::Local::now().date_naive();
  let cooler = HardwareChange::new(
    today,
    HardwareChangeParts::new([HardwareChangePart::Cooler]).unwrap(),
    Some("new AIO".to_owned()),
  );
  assert_eq!(
    hardware_change::record(cooler.clone()).await.unwrap(),
    dispatch::NativeOnly::Available(())
  );
  assert_eq!(
    hardware_change::list().await.unwrap(),
    dispatch::NativeOnly::Available(vec![cooler])
  );
  // The before/after comparison reads those records through the same
  // boundary: a change recorded today has no day after it yet.
  let dispatch::NativeOnly::Available(comparisons) =
    hardware_change_comparison::load_hardware_change_comparisons()
      .await
      .unwrap()
  else {
    panic!("the selected native database answers the comparison");
  };
  assert_eq!(comparisons.len(), 1);
  assert_eq!(comparisons[0].change_date, today);
  assert!(matches!(
    comparisons[0].state,
    hardware_change_comparison::ChangeComparisonState::Collecting { .. }
  ));
  // The same record starts the period whose temperatures are current.
  let dispatch::NativeOnly::Available(temperatures) =
    period_temperature::load_period_temperatures()
      .await
      .unwrap()
  else {
    panic!("the selected native database answers the period temperatures");
  };
  let current = temperatures.periods.last().unwrap();
  assert_eq!(current.period.change_date(), Some(today));
  assert_eq!(current.recorded_days, 0);
  let native = database.read_closed().await;
  assert_eq!(
    native
      .query_row("SELECT count(*) FROM volume_capacity_samples", [], |row| {
        row.get::<_, i64>(0)
      })
      .unwrap(),
    2
  );
  assert_eq!(
    native
      .query_row(
        "SELECT start_used_bytes, end_used_bytes, sample_count \
         FROM volume_capacity_daily_records",
        [],
        |row| Ok((
          row.get::<_, u64>(0)?,
          row.get::<_, u64>(1)?,
          row.get::<_, i64>(2)?
        )),
      )
      .unwrap(),
    (500, 600, 2)
  );
  assert_eq!(
    native
      .query_row("SELECT parts, note FROM hardware_changes", [], |row| Ok((
        row.get::<_, String>(0)?,
        row.get::<_, String>(1)?
      )))
      .unwrap(),
    ("cooler".to_owned(), "new AIO".to_owned())
  );
}

fn volume(used_bytes: u64) -> VolumeCapacitySampleRow {
  VolumeCapacitySampleRow {
    volume_id: "volume:hmac-sha256:v1:0000".to_owned(),
    mount_point: "/".to_owned(),
    total_bytes: 1_000,
    used_bytes,
  }
}

fn executable(name: &str) -> ProcessExecutable {
  ProcessExecutable {
    process_name: name.to_owned(),
    path: format!("C:\\Apps\\{name}"),
  }
}

fn gpu(pid: i32, name: &str, usage: f64) -> ProcessGpuStatData {
  ProcessGpuStatData {
    pid,
    process_name: name.to_owned(),
    gpu_usage: usage,
    covered_seconds: 60.0,
  }
}

async fn select_gpu()
-> dispatch::NativeOnly<hardviz_persistence::database::archive_queries::ProcessGpuStats> {
  dispatch::process_gpu_stats::select_process_gpu_stats(
    "2026-08-31T00:00:00+00:00".to_owned(),
    "2026-09-02T00:00:00+00:00".to_owned(),
  )
  .await
  .unwrap()
}
