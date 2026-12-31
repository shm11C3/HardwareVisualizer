#![cfg(feature = "duckdb-archive")]
//! Baseline Periods (#2544, ADR 0034) through the dispatch boundary: a
//! recorded Hardware Change starts the cooling baseline over from the days
//! after it, the recent window stays after it, and deleting or moving the
//! change hands the present to the right period. With the time of the change
//! known, its own day is divided between the two periods.
//!
//! One sequential test, like `duckdb_dispatch.rs`, because the boundary's
//! state is process-wide and each step builds on the one before it.

mod native_support;

use chrono::{DateTime, Duration, Local, NaiveDate, NaiveTime, Utc};
use hardviz_persistence::archive;
use hardviz_persistence::archive_data::{HardwareArchiveRow, HardwareData};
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
use hardviz_persistence::hardware_change_comparison::{
  ChangeComparisonState, load_hardware_change_comparisons,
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

fn local(date: NaiveDate, time: NaiveTime) -> DateTime<Utc> {
  let moment = date.and_time(time).and_local_timezone(Local);
  moment.earliest().unwrap().with_timezone(&Utc)
}

/// Archive an hour of idle minutes from `start`.
async fn archive_idle_hour(start: DateTime<Utc>, temperature: f32) {
  let reading = |value| HardwareData {
    avg: Some(value),
    max: Some(value),
    min: Some(value),
  };
  let none = || HardwareData {
    avg: None,
    max: None,
    min: None,
  };
  for minute in 0..60 {
    let row = HardwareArchiveRow {
      cpu: reading(2.0),
      memory: reading(50.0),
      cpu_temperature: reading(temperature),
      cpu_power: none(),
      gpu_power: none(),
      ane_power: none(),
      package_power: none(),
    };
    dispatch::data_archive::insert(row, start + Duration::minutes(minute))
      .await
      .unwrap();
  }
}

async fn archived_minutes(date: NaiveDate) -> usize {
  let start = local(date, NaiveTime::MIN);
  let end = local(date + Duration::days(1), NaiveTime::MIN);
  dispatch::cooling_daily_summary::select_archive_minutes_for_range(&start, &end)
    .await
    .unwrap()
    .len()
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

  // --- With the time of the change, the part of its day after the change is
  // the first day of the new period. Entering the time later is enough. ---
  let clock = |hour| NaiveTime::from_hms_opt(hour, 0, 0).unwrap();
  archive_idle_hour(local(moved_to, clock(8)), 40.0).await;
  archive_idle_hour(local(moved_to, clock(14)), 25.0).await;
  let timed = cooler_change(moved_to).at(Some(clock(12)));
  hardware_change::update(moved_to, timed.clone())
    .await
    .unwrap();
  assert_eq!(
    hardware_change::list().await.unwrap(),
    dispatch::NativeOnly::Available(vec![timed])
  );
  let divided = load_cooling_baseline().await.unwrap();
  assert_eq!(
    divided.state,
    BaselineState::Establishing {
      qualifying_days: 5,
      required_days: COOLING_BASELINE_REQUIRED_QUALIFYING_DAYS,
    }
  );
  let dispatch::NativeOnly::Available(comparisons) =
    load_hardware_change_comparisons().await.unwrap()
  else {
    panic!("the selected native database answers the comparison");
  };
  let ChangeComparisonState::Collecting { before, after, .. } = comparisons[0].state
  else {
    panic!("four whole days and a part are fewer than a full window");
  };
  assert_eq!(before.dates.unwrap().1, moved_to);
  assert_eq!(after.dates.unwrap().0, moved_to);
  assert_eq!(after.recorded_days, 5);

  // --- A pinned baseline that starts on the change day is derived again when
  // the time of the change is corrected, and only then. ---
  roll_up_days(moved_to + Duration::days(5), 3, 32.0).await;
  let pinned = load_cooling_baseline().await.unwrap();
  assert_eq!(established_temperature(&pinned), Some(31.0));
  let timed = |hour| cooler_change(moved_to).at(Some(clock(hour)));
  let baseline = || async {
    let periods = baseline_period::load_period_baselines().await.unwrap();
    periods.last().unwrap().baseline
  };
  hardware_change::update(moved_to, timed(12)).await.unwrap();
  assert!(baseline().await.is_some());
  hardware_change::update(moved_to, timed(16)).await.unwrap();
  assert!(baseline().await.is_none());
  let corrected = load_cooling_baseline().await.unwrap();
  assert_eq!(established_temperature(&corrected), Some(32.0));

  // --- Nothing would derive the baseline of an earlier period again, so it
  // stays when the time is corrected after a later change. ---
  let later = today - Duration::days(2);
  hardware_change::record(cooler_change(later)).await.unwrap();
  hardware_change::update(moved_to, timed(12)).await.unwrap();
  let periods = baseline_period::load_period_baselines().await.unwrap();
  let earlier = periods
    .iter()
    .find(|entry| entry.period == BaselinePeriod::AfterChange(moved_to))
    .unwrap();
  assert_eq!(earlier.baseline.unwrap().idle_temperature_avg, 32.0);
  hardware_change::delete(later).await.unwrap();

  // --- The minutes of the change day outlive the Retention Period, those of
  // the days around it do not. ---
  let next_day = moved_to + Duration::days(1);
  archive_idle_hour(local(next_day, clock(8)), 32.0).await;
  archive::cleanup_old_data(7).await;
  assert_eq!(archived_minutes(moved_to).await, 120);
  assert_eq!(archived_minutes(next_day).await, 0);
  hardware_change::delete(moved_to).await.unwrap();
  archive::cleanup_old_data(7).await;
  assert_eq!(archived_minutes(moved_to).await, 0);

  dispatch::shutdown().await.unwrap();
}
