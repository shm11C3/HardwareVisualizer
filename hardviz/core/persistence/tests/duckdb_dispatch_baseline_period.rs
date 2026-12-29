#![cfg(feature = "duckdb-archive")]
//! Baseline Periods (#2544, ADR 0034) through the dispatch boundary: a
//! recorded Hardware Change starts the cooling baseline over from the days
//! after it, the recent window stays after it, and deleting or moving the
//! change hands the present to the right period.
//!
//! One sequential test, like `duckdb_dispatch.rs`, because the boundary's
//! state is process-wide and each step builds on the one before it.

mod native_support;

use chrono::{Duration, NaiveDate};
use hardviz_persistence::baseline_period::{self, BaselinePeriod};
use hardviz_persistence::cooling_band_power_fan_rollup::BandPowerFanDaySummary;
use hardviz_persistence::cooling_baseline::{
  BaselineState, COOLING_BASELINE_REQUIRED_QUALIFYING_DAYS, CoolingBaseline,
  load_cooling_baseline,
};
use hardviz_persistence::cooling_covariate_rollup::CovariateDaySummary;
use hardviz_persistence::cooling_rollup::{
  BandSummary, DailyCoolingSummary, PowerSummary,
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
use native_support::NativeFixture;

fn band(avg: f32, minutes: u32) -> BandSummary {
  BandSummary {
    avg: Some(avg),
    max: Some(avg + 1.0),
    min: Some(avg - 1.0),
    sample_minutes: minutes,
  }
}

fn empty_band() -> BandSummary {
  BandSummary {
    avg: None,
    max: None,
    min: None,
    sample_minutes: 0,
  }
}

/// Roll up `count` days from `first`, each a qualifying idle day at
/// `idle_temperature`.
async fn roll_up_days(first: NaiveDate, count: i64, idle_temperature: f32) {
  for offset in 0..count {
    let summary = DailyCoolingSummary {
      date: first + Duration::days(offset),
      coverage_minutes: 120,
      idle: band(idle_temperature, 60),
      low: empty_band(),
      mid: empty_band(),
      high: empty_band(),
      power: PowerSummary {
        avg: None,
        max: None,
        min: None,
        sample_minutes: 0,
      },
    };
    dispatch::cooling_rollup::persist_day_rollup(
      Some(&summary),
      &[],
      &[],
      &[],
      &CovariateDaySummary::default(),
      &BandPowerFanDaySummary::default(),
    )
    .await
    .unwrap();
  }
}

fn cooler_change(date: NaiveDate) -> HardwareChange {
  HardwareChange::new(
    date,
    HardwareChangeParts::new([HardwareChangePart::Cooler]).unwrap(),
    None,
  )
}

fn established_temperature(baseline: &CoolingBaseline) -> Option<f32> {
  match baseline.state {
    BaselineState::Established {
      idle_temperature_avg,
      ..
    } => Some(idle_temperature_avg),
    BaselineState::Establishing { .. } => None,
  }
}

#[tokio::test]
async fn a_hardware_change_starts_the_cooling_baseline_over() {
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

  let today = chrono::Local::now().date_naive();
  let change_date = today - Duration::days(20);

  // --- The first configuration establishes and pins its baseline. ---
  roll_up_days(today - Duration::days(30), 10, 40.0).await;
  let before = load_cooling_baseline().await.unwrap();
  assert_eq!(
    baseline_period::load_current().await.unwrap(),
    BaselinePeriod::FromHistoryStart
  );
  assert_eq!(established_temperature(&before), Some(40.0));

  // --- A change starts a new period: no comparison against the old
  // configuration while the new baseline establishes. ---
  assert_eq!(
    hardware_change::record(cooler_change(change_date))
      .await
      .unwrap(),
    dispatch::NativeOnly::Available(())
  );
  let establishing = load_cooling_baseline().await.unwrap();
  assert_eq!(
    baseline_period::load_current().await.unwrap(),
    BaselinePeriod::AfterChange(change_date)
  );
  assert_eq!(
    establishing.state,
    BaselineState::Establishing {
      qualifying_days: 0,
      required_days: COOLING_BASELINE_REQUIRED_QUALIFYING_DAYS,
    }
  );
  // The recent window holds nothing from before the change.
  assert_eq!(establishing.recent.sample_minutes, 0);
  assert_eq!(establishing.recent.idle_temperature_avg, None);

  // --- Days after the change establish the new period's own baseline. ---
  roll_up_days(change_date + Duration::days(1), 7, 32.0).await;
  let after = load_cooling_baseline().await.unwrap();
  assert_eq!(
    baseline_period::load_current().await.unwrap(),
    BaselinePeriod::AfterChange(change_date)
  );
  assert_eq!(established_temperature(&after), Some(32.0));
  let BaselineState::Established {
    window_start_date, ..
  } = after.state
  else {
    unreachable!()
  };
  assert_eq!(window_start_date, change_date + Duration::days(1));
  assert!(after.recent.window_start_date > change_date);
  assert_eq!(after.recent.idle_temperature_avg, Some(32.0));
  let dispatch::NativeOnly::Available(Some(pinned)) =
    dispatch::cooling_period_baseline::select_established_baseline(change_date)
      .await
      .unwrap()
  else {
    panic!("the new period pinned its baseline");
  };
  assert_eq!(pinned.idle_temperature_avg, 32.0);
  // Each period keeps its own pinned baseline, oldest first.
  let periods = baseline_period::load_period_baselines().await.unwrap();
  assert_eq!(
    periods
      .iter()
      .map(|entry| (entry.period, entry.baseline.map(|b| b.idle_temperature_avg)))
      .collect::<Vec<_>>(),
    vec![
      (BaselinePeriod::FromHistoryStart, Some(40.0)),
      (BaselinePeriod::AfterChange(change_date), Some(32.0)),
    ]
  );

  // --- Deleting the change gives the present back to the first period,
  // with the baseline it pinned. ---
  hardware_change::delete(change_date).await.unwrap();
  let restored = load_cooling_baseline().await.unwrap();
  assert_eq!(
    baseline_period::load_current().await.unwrap(),
    BaselinePeriod::FromHistoryStart
  );
  assert_eq!(established_temperature(&restored), Some(40.0));
  assert_eq!(
    baseline_period::load_period_baselines()
      .await
      .unwrap()
      .len(),
    1
  );

  // --- Moving a change re-derives its period from the new date. ---
  hardware_change::record(cooler_change(change_date))
    .await
    .unwrap();
  let moved_to = change_date + Duration::days(3);
  hardware_change::update(change_date, cooler_change(moved_to))
    .await
    .unwrap();
  let moved = load_cooling_baseline().await.unwrap();
  assert_eq!(
    baseline_period::load_current().await.unwrap(),
    BaselinePeriod::AfterChange(moved_to)
  );
  assert_eq!(
    moved.state,
    BaselineState::Establishing {
      qualifying_days: 4,
      required_days: COOLING_BASELINE_REQUIRED_QUALIFYING_DAYS,
    }
  );

  dispatch::shutdown().await.unwrap();
}
