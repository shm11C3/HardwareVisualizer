#![cfg(feature = "duckdb-archive")]
//! The minutes of a change day outlive the daily rollup (ADR 0034). The
//! catch-up must not take them for a day that a projection has missed: it would
//! roll up the whole archive again on every start, and replace the row of the
//! oldest ordinary day by what is left of its minutes.

mod native_support;

use chrono::{DateTime, Duration, Local, NaiveDate, NaiveTime, Utc};
use hardviz_persistence::CoolingRollupController;
use hardviz_persistence::archive_data::{
  FanArchiveRow, HardwareArchiveRow, HardwareData,
};
use hardviz_persistence::cooling_covariate_rollup::CovariateDaySummary;
use hardviz_persistence::cooling_rollup::{
  BandSummary, COOLING_DAILY_SUMMARY_RETENTION_DAYS, DailyCoolingSummary, PowerSummary,
};
use hardviz_persistence::database::db;
use hardviz_persistence::database::dispatch::{self, NativeOnly};
use hardviz_persistence::database::native_database::{
  AuthorityState, select_native_database,
};
use hardviz_persistence::database::native_schema;
use native_support::NativeFixture;

fn whole_day(date: NaiveDate) -> DailyCoolingSummary {
  DailyCoolingSummary {
    date,
    coverage_minutes: 1440,
    idle: BandSummary::default(),
    low: BandSummary::default(),
    mid: BandSummary::default(),
    high: BandSummary::default(),
    power: PowerSummary {
      avg: None,
      max: None,
      min: None,
      sample_minutes: 0,
    },
  }
}

/// Archive ten minutes of `date`, with a fan if there is one.
async fn archive_minutes(date: NaiveDate, fan: Option<&str>) {
  let noon = NaiveTime::from_hms_opt(12, 0, 0).unwrap();
  let noon = date.and_time(noon).and_local_timezone(Local);
  let noon: DateTime<Utc> = noon.earliest().unwrap().with_timezone(&Utc);
  let reading = |value: Option<f32>| HardwareData {
    avg: value,
    max: value,
    min: value,
  };
  for minute in 0..10 {
    let timestamp = noon + Duration::minutes(minute);
    let row = HardwareArchiveRow {
      cpu: reading(Some(2.)),
      memory: reading(Some(50.)),
      cpu_temperature: reading(None),
      cpu_power: reading(None),
      gpu_power: reading(None),
      ane_power: reading(None),
      package_power: reading(None),
    };
    dispatch::data_archive::insert(row, timestamp)
      .await
      .unwrap();
    if let Some(source) = fan {
      let source = source.to_owned();
      let rows = vec![FanArchiveRow { source, rpm: 900 }];
      dispatch::fan_archive::insert(rows, timestamp)
        .await
        .unwrap();
    }
  }
}

#[tokio::test]
async fn the_minutes_of_an_old_change_day_do_not_rewind_the_rollup() {
  let fixture = NativeFixture::new();
  assert!(db::init(fixture.source.clone()));
  fixture.migrated_pool().await.close().await;
  fixture.finalize().await;
  let (_, verified) = fixture.try_reconcile().await.unwrap();
  let paths = fixture.authority_paths();
  assert!(dispatch::init(
    paths.clone(),
    native_schema::NATIVE_SCHEMA_VERSION
  ));
  select_native_database(paths, verified).await.unwrap();
  assert_eq!(
    dispatch::reobserve_authority().await.unwrap(),
    AuthorityState::NativeSelected
  );

  // The fan was removed long ago. Its daily rows have expired, its minutes of
  // the change day have not.
  let today = Local::now().date_naive();
  let retention = i64::from(COOLING_DAILY_SUMMARY_RETENTION_DAYS);
  archive_minutes(today - Duration::days(retention + 50), Some("Removed fan")).await;
  // The archive holds only the end of the oldest ordinary day.
  let oldest_ordinary_day = today - Duration::days(5);
  archive_minutes(oldest_ordinary_day, None).await;
  let days: Vec<_> = (1..=5)
    .rev()
    .map(|ago| whole_day(today - Duration::days(ago)))
    .collect();
  for day in &days {
    dispatch::cooling_rollup::persist_day_rollup(
      Some(day),
      &[],
      &[],
      &[],
      &CovariateDaySummary::default(),
      &Default::default(),
    )
    .await
    .unwrap();
  }

  let (rollup, first_catch_up) =
    CoolingRollupController::setup(tokio::runtime::Handle::current());
  assert!(first_catch_up.await.unwrap());
  rollup.terminate().await;

  assert_eq!(
    dispatch::cooling_daily_summary::select_all_daily_cooling_summaries()
      .await
      .unwrap(),
    days,
    "the summarized days keep their rows, and the expired day gets none"
  );
  assert_eq!(
    dispatch::cooling_fan_daily_summary::select_all_fan_daily_summaries()
      .await
      .unwrap(),
    Vec::new()
  );
  assert_eq!(
    dispatch::cooling_band_power_fan_daily_summary::max_summarized_date()
      .await
      .unwrap(),
    NativeOnly::Available(None)
  );

  dispatch::shutdown().await.unwrap();
}
