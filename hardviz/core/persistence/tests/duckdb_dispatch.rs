#![cfg(feature = "duckdb-archive")]
//! The dispatch boundary itself (#2134): which backend answers, and when the
//! answer is allowed to change.
//!
//! One sequential test walks the whole lifecycle a real App session would
//! drive: not-selected, the window after a durable selection commits but
//! before this boundary has been told, and selected. It is one test rather
//! than several because the boundary's state (`db::init`'s `OnceLock`
//! included) is process-wide, and every step depends on the one before it -
//! splitting it would just reintroduce the ordering dependency as shared
//! fixture state.

mod native_support;

use chrono::{DateTime, Utc};
use hardviz_persistence::archive_data::{
  ProcessExecutable, ProcessGpuStatData, ProcessStatData, VolumeCapacitySampleRow,
};
use hardviz_persistence::database::db;
use hardviz_persistence::database::dispatch;
use hardviz_persistence::database::native_database::{
  AuthorityState, select_native_database,
};
use hardviz_persistence::database::native_schema;
use hardviz_persistence::hardware_change::{
  self, HardwareChange, HardwareChangePart, HardwareChangeParts,
};
use hardviz_persistence::hardware_change_comparison;
use hardviz_persistence::period_temperature;
use hardviz_persistence::volume_capacity::{
  VolumeCapacityHistory, VolumeCapacityHistoryRange,
};
use native_support::NativeFixture;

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

async fn select_all()
-> Vec<hardviz_persistence::database::archive_queries::ProcessStatRecord> {
  dispatch::process_stats::select_process_stats(WINDOW_START, WINDOW_END, false)
    .await
    .unwrap()
}

#[tokio::test]
async fn dispatch_answers_from_the_durably_selected_backend_and_only_when_told() {
  let fixture = NativeFixture::new();
  // The one and only `db::init` call this test binary makes - see the module
  // doc on why this has to be a single test.
  assert!(db::init(fixture.source.clone()));
  fixture.migrated_pool().await.close().await;

  // --- Not selected: nothing has configured or selected a native database
  // yet, so every dispatch call answers from SQLite exactly as
  // `hardviz_persistence::database::process_stats` would. ---
  dispatch::process_stats::insert(
    vec![process(1, "sqlite-proc", 10.0)],
    at("2026-09-01T00:00:00Z"),
  )
  .await
  .unwrap();
  let before_selection = select_all().await;
  assert_eq!(before_selection.len(), 1);
  assert_eq!(before_selection[0].process_name, "sqlite-proc");

  // The native-only GPU family has no SQLite engine: while SQLite answers,
  // its writes store nothing and its read needs the native database.
  assert!(!dispatch::process_gpu_stats::available().await.unwrap());
  dispatch::process_gpu_stats::insert(
    vec![gpu(1, "sqlite-proc", 25.0)],
    60.0,
    at("2026-09-01T00:00:00Z"),
  )
  .await
  .unwrap();
  dispatch::process_gpu_stats::delete_old_data(30)
    .await
    .unwrap();
  assert_eq!(
    select_gpu().await,
    dispatch::NativeOnly::NeedsNativeDatabase
  );
  dispatch::process_executables::record(vec![executable("sqlite-proc")])
    .await
    .unwrap();
  assert_eq!(
    dispatch::process_executables::select_all().await.unwrap(),
    dispatch::NativeOnly::NeedsNativeDatabase
  );
  dispatch::volume_capacity::record_samples(
    vec![volume(400)],
    at("2026-09-01T00:00:00Z"),
    "2026-09-01".parse().unwrap(),
  )
  .await
  .unwrap();
  dispatch::volume_capacity::delete_old_data(1_095)
    .await
    .unwrap();
  assert_eq!(
    hardware_change::list().await.unwrap(),
    dispatch::NativeOnly::NeedsNativeDatabase
  );

  // Build a verified, reconciled native database from the same source, but
  // do not yet tell the dispatch boundary anything about it.
  fixture.finalize().await;
  let (_, verified) = fixture.try_reconcile().await.unwrap();
  let paths = fixture.authority_paths();
  assert!(dispatch::init(
    paths.clone(),
    native_schema::NATIVE_SCHEMA_VERSION
  ));

  // --- The window while selection is being recorded: the marker and the
  // native database's own metadata now durably agree the database is
  // selected, but this boundary has not been told to look again. It must
  // keep answering from SQLite - not poll disk per call - or a consumer
  // racing the lifecycle owner's `select_native_database` call could read a
  // half-adopted backend. ---
  select_native_database(paths, verified).await.unwrap();
  assert_eq!(fixture.authority_state(), AuthorityState::NativeSelected);
  let still_not_told = select_all().await;
  assert_eq!(
    still_not_told, before_selection,
    "a durable selection alone must not change what dispatch answers"
  );

  // --- Selected: once the lifecycle owner calls the seam, the boundary
  // closes nothing (it never opened anything of its own yet), observes the
  // durable state, and adopts the one live native owner. ---
  let state = dispatch::reobserve_authority().await.unwrap();
  assert_eq!(state, AuthorityState::NativeSelected);
  let after_reobserve = select_all().await;
  assert_eq!(
    after_reobserve, before_selection,
    "native must answer exactly what SQLite recorded before the conversion"
  );

  // A write issued through the boundary after selection is now native, not
  // SQLite: reopening the SQLite source directly must not see it.
  dispatch::process_stats::insert(
    vec![process(2, "native-proc", 20.0)],
    at("2026-09-01T00:05:00Z"),
  )
  .await
  .unwrap();
  let after_native_write = select_all().await;
  assert_eq!(after_native_write.len(), 2);
  let sqlite_pool = native_support::open_pool(&fixture.source, false).await;
  let sqlite_row_count: i64 =
    sqlx::query_scalar("SELECT COUNT(*) FROM PROCESS_STATS WHERE pid = 2")
      .fetch_one(&sqlite_pool)
      .await
      .unwrap();
  sqlite_pool.close().await;
  assert_eq!(
    sqlite_row_count, 0,
    "a post-selection write must land in the native database, not SQLite"
  );

  // Once native answers, the GPU family is available. The row written while
  // SQLite answered was dropped, so this write is the first one recorded.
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

  // The volume capacity family writes to the production tables once native
  // answers. The sample written while SQLite answered was dropped.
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
  // under the write permit, into the production table.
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
  dispatch::shutdown().await.unwrap();
  let native = native_support::read_only(&fixture.finalized);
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
