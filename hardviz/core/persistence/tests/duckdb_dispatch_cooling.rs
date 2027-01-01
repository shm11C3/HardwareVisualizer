//! Cooling through the dispatch boundary (#2134): the six rolled-up projections,
//! written as one transaction, and both pinned baselines. `duckdb_cooling.rs` has
//! the rules of each projection.

mod selected_database;

use chrono::NaiveDate;
use hardviz_persistence::cooling_band_power_fan_rollup::{
  BandFanDailySummary, BandPowerDailySummary, BandPowerFanDaySummary,
};
use hardviz_persistence::cooling_baseline::EstablishedBaseline;
use hardviz_persistence::cooling_covariate_rollup::{
  CovariateDailySummary, CovariateDaySummary, FanCovariateDailySummary,
  PairedFitStatistics,
};
use hardviz_persistence::cooling_delta_baseline::EstablishedDeltaBaseline;
use hardviz_persistence::cooling_fan_rollup::FanDailySummary;
use hardviz_persistence::cooling_hourly_rollup::HourlyCoolingSummary;
use hardviz_persistence::cooling_rollup::{
  BandSummary, CpuLoadBand, DailyCoolingSummary, PowerSummary,
};
use hardviz_persistence::cooling_thermal_delta_rollup::ThermalDeltaDailySummary;
use hardviz_persistence::database::dispatch;
use selected_database::SelectedDatabase;

fn day(text: &str) -> NaiveDate {
  text.parse().unwrap()
}

fn hour(text: &str) -> chrono::NaiveDateTime {
  chrono::NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M:%S").unwrap()
}

fn band(avg: f32, minutes: u32) -> BandSummary {
  BandSummary {
    avg: Some(avg),
    max: Some(avg + 2.0),
    min: Some(avg - 2.0),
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

fn power(avg: f32, minutes: u32) -> PowerSummary {
  PowerSummary {
    avg: Some(avg),
    max: Some(avg + 1.0),
    min: Some(avg - 1.0),
    sample_minutes: minutes,
  }
}

fn fit(n: u32) -> PairedFitStatistics {
  PairedFitStatistics {
    n,
    sum_x: 1.5,
    sum_y: 2.5,
    sum_xy: 3.5,
    sum_xx: 4.5,
    sum_yy: 5.5,
  }
}

/// The native-only per-band power and fan rows of `date` (#2543 slice 3).
fn band_power_fans(date: NaiveDate) -> BandPowerFanDaySummary {
  BandPowerFanDaySummary {
    power: vec![BandPowerDailySummary {
      date,
      band: CpuLoadBand::Idle,
      power_avg: 14.5,
      power_minutes: 300,
    }],
    fans: vec![BandFanDailySummary {
      date,
      band: CpuLoadBand::Idle,
      fan_source: "Exhaust".to_owned(),
      rpm_avg: 950.0,
      rpm_minutes: 290,
    }],
  }
}

/// One rolled-up day's worth of every projection `persist_day_rollup`
/// writes, for `date`.
#[allow(clippy::type_complexity)]
fn rollup_for(
  date: NaiveDate,
) -> (
  DailyCoolingSummary,
  Vec<HourlyCoolingSummary>,
  Vec<FanDailySummary>,
  Vec<ThermalDeltaDailySummary>,
  CovariateDaySummary,
) {
  let summary = DailyCoolingSummary {
    date,
    coverage_minutes: 90,
    idle: band(25.0, 30),
    low: band(35.0, 30),
    mid: empty_band(),
    high: empty_band(),
    power: power(8.0, 60),
  };
  let hours = vec![HourlyCoolingSummary {
    hour_start: hour(&format!("{date} 00:00:00")),
    cpu_usage_avg: Some(12.0),
    cpu_temperature_avg: Some(30.0),
    sample_minutes: 45,
  }];
  let fans = vec![FanDailySummary {
    date,
    source: "Fan 1".to_owned(),
    rpm_avg: 1200.0,
    rpm_max: 1300,
    rpm_min: 1100,
    sample_minutes: 60,
  }];
  let thermal_deltas = vec![ThermalDeltaDailySummary {
    date,
    source: "Sensor A".to_owned(),
    coverage_minutes: 60,
    idle: band(4.0, 20),
    low: band(6.0, 20),
    mid: empty_band(),
    high: empty_band(),
  }];
  let covariates = CovariateDaySummary {
    bands: vec![CovariateDailySummary {
      date,
      source: "Sensor A".to_owned(),
      band: CpuLoadBand::Idle,
      sample_minutes: 20,
      band_share: 0.5,
      ambient_temperature_median: 21.0,
      delta_minutes: 20,
      delta_temperature_median: Some(4.0),
      power_minutes: 20,
      cpu_power_median: Some(8.0),
      delta_per_watt: fit(20),
    }],
    fans: vec![FanCovariateDailySummary {
      date,
      source: "Sensor A".to_owned(),
      fan_source: "Fan 1".to_owned(),
      band: CpuLoadBand::Idle,
      rpm_minutes: 20,
      rpm_median: 1200.0,
      delta_per_rpm: fit(20),
    }],
  };
  (summary, hours, fans, thermal_deltas, covariates)
}

fn baseline(window_start: NaiveDate, window_end: NaiveDate) -> EstablishedBaseline {
  EstablishedBaseline {
    idle_temperature_avg: 24.0,
    window_start_date: window_start,
    window_end_date: window_end,
    sample_minutes: 210,
  }
}

fn delta_baseline(
  window_start: NaiveDate,
  window_end: NaiveDate,
) -> EstablishedDeltaBaseline {
  EstablishedDeltaBaseline {
    source: "Sensor A".to_owned(),
    delta_temperature_avg: 4.0,
    window_start_date: window_start,
    window_end_date: window_end,
    sample_minutes: 140,
  }
}

#[tokio::test]
async fn dispatch_routes_cooling_rollup_and_baselines_to_the_native_database() {
  let _database = SelectedDatabase::open().await;

  let first_day = day("2026-09-01");
  let second_day = day("2026-09-02");
  let window_start = day("2026-08-25");
  let window_end = day("2026-08-31");

  let (summary, hours, fans, thermal_deltas, covariates) = rollup_for(first_day);
  dispatch::cooling_rollup::persist_day_rollup(
    Some(&summary),
    &hours,
    &fans,
    &thermal_deltas,
    &covariates,
    &band_power_fans(first_day),
  )
  .await
  .unwrap();
  assert_eq!(
    dispatch::cooling_band_power_fan_daily_summary::select_all()
      .await
      .unwrap(),
    dispatch::NativeOnly::Available(band_power_fans(first_day))
  );
  dispatch::cooling_baseline::insert_established_baseline(&baseline(
    window_start,
    window_end,
  ))
  .await
  .unwrap();
  dispatch::cooling_delta_baseline::insert_established_delta_baseline(&delta_baseline(
    window_start,
    window_end,
  ))
  .await
  .unwrap();

  let daily_first = dispatch::cooling_daily_summary::select_all_daily_cooling_summaries()
    .await
    .unwrap();
  assert_eq!(daily_first.len(), 1);
  assert_eq!(daily_first[0].date, first_day);
  let cursor_first = dispatch::cooling_daily_summary::max_summarized_date()
    .await
    .unwrap();
  assert_eq!(cursor_first, Some(first_day));
  let hourly_first =
    dispatch::cooling_hourly_summary::select_hours_in_date_range(first_day, first_day)
      .await
      .unwrap();
  assert_eq!(hourly_first.len(), 1);
  let fans_first = dispatch::cooling_fan_daily_summary::select_all_fan_daily_summaries()
    .await
    .unwrap();
  assert_eq!(fans_first.len(), 1);
  let thermal_first =
    dispatch::cooling_thermal_delta_daily_summary::select_all_thermal_delta_daily_summaries()
      .await
      .unwrap();
  assert_eq!(thermal_first.len(), 1);
  let covariate_first =
    dispatch::cooling_covariate_daily_summary::select_all_covariate_daily_summaries()
      .await
      .unwrap();
  assert_eq!(covariate_first.len(), 1);
  let fan_covariate_first =
    dispatch::cooling_covariate_daily_summary::select_all_fan_covariate_daily_summaries()
      .await
      .unwrap();
  assert_eq!(fan_covariate_first.len(), 1);
  let baseline_first = dispatch::cooling_baseline::select_established_baseline()
    .await
    .unwrap()
    .expect("the baseline was just pinned");
  assert_eq!(baseline_first.window_start_date, window_start);
  let delta_baseline_first =
    dispatch::cooling_delta_baseline::select_established_delta_baseline()
      .await
      .unwrap()
      .expect("the ΔT baseline was just pinned");
  assert_eq!(delta_baseline_first.source, "Sensor A");

  // A second day shows up in every projection together.
  let (summary2, hours2, fans2, thermal_deltas2, covariates2) = rollup_for(second_day);
  dispatch::cooling_rollup::persist_day_rollup(
    Some(&summary2),
    &hours2,
    &fans2,
    &thermal_deltas2,
    &covariates2,
    &band_power_fans(second_day),
  )
  .await
  .unwrap();
  let daily_final = dispatch::cooling_daily_summary::select_all_daily_cooling_summaries()
    .await
    .unwrap();
  assert_eq!(
    daily_final.len(),
    2,
    "both days must be visible through dispatch"
  );
  let hourly_final =
    dispatch::cooling_hourly_summary::select_hours_in_date_range(first_day, second_day)
      .await
      .unwrap();
  assert_eq!(
    hourly_final.len(),
    2,
    "the second day's hour must be in the same transaction"
  );
  assert_eq!(
    dispatch::cooling_fan_daily_summary::select_all_fan_daily_summaries()
      .await
      .unwrap()
      .len(),
    2
  );
  assert_eq!(
    dispatch::cooling_thermal_delta_daily_summary::select_all_thermal_delta_daily_summaries()
      .await
      .unwrap()
      .len(),
    2
  );
  let mut both_days = band_power_fans(first_day);
  let of_second_day = band_power_fans(second_day);
  both_days.power.extend(of_second_day.power);
  both_days.fans.extend(of_second_day.fans);
  assert_eq!(
    dispatch::cooling_band_power_fan_daily_summary::select_all()
      .await
      .unwrap(),
    dispatch::NativeOnly::Available(both_days)
  );
  assert_eq!(
    dispatch::cooling_covariate_daily_summary::select_all_covariate_daily_summaries()
      .await
      .unwrap()
      .len(),
    2
  );
}
