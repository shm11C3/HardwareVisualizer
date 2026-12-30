//! The typical CPU temperature of every Baseline Period (#3459).
//!
//! The before/after comparison ([`crate::hardware_change_comparison`]) reads
//! at most seven recorded days on each side of a Hardware Change. This reads
//! each period as a whole, so it answers how hot the PC normally runs with one
//! configuration. For every CPU-load band it gives the mean over all days of
//! the period, weighted by the recorded minutes.
//!
//! - The day of a change belongs to no period here, because its rollup row mixes
//!   both configurations. The before/after comparison divides that day at the time
//!   of the change; one more day hardly moves the mean of a whole period.
//! - Only days inside the retention period are read. A pinned baseline exempts
//!   a few older days from the cleanup, and those must not stand for a whole
//!   period ([`PeriodTemperature::has_expired_days`]).
//! - The Thermal Delta is read from one ambient source for all periods, because
//!   two sensor placements are not one measurement (#2062).
//!
//! It reads the existing rollups only, and neither reads nor moves a baseline.

use chrono::NaiveDate;

use crate::baseline_period::{BaselinePeriod, period_bounds};
use crate::cooling_band_comparison::{
  BandDeltaWindowSummary, BandWindowSummary, band_delta_window_summary,
  band_window_summary, dominant_delta_source,
};
use crate::cooling_rollup::{CpuLoadBand, DailyCoolingSummary, oldest_kept_date};
use crate::cooling_thermal_delta_rollup::ThermalDeltaDailySummary;
use crate::database::dispatch::{self, DispatchError, NativeOnly};

const BANDS: [CpuLoadBand; 4] = [
  CpuLoadBand::Idle,
  CpuLoadBand::Low,
  CpuLoadBand::Mid,
  CpuLoadBand::High,
];

/// The typical temperatures of the periods, oldest first.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PeriodTemperatures {
  /// The ambient source every [`PeriodTemperature::above_ambient`] is read
  /// from: the one that dominates the newest period with ambient readings.
  /// `None` when no period has any.
  pub ambient_source: Option<String>,
  /// Every period with a kept day. The current period is always the last
  /// entry, also while it has no recorded day yet.
  pub periods: Vec<PeriodTemperature>,
}

/// How hot the CPU ran in one period. The arrays are in load-band order from
/// idle to high. A band that is `!is_comparable()` has too few recorded
/// minutes, and its mean is not to be shown.
#[derive(Debug, Clone, PartialEq)]
pub struct PeriodTemperature {
  pub period: BaselinePeriod,
  /// The first and last recorded day that was read, inclusive.
  pub dates: Option<(NaiveDate, NaiveDate)>,
  /// How many days between them have a cooling daily rollup row.
  pub recorded_days: u32,
  /// Whether the period also covers days before the retention period. They
  /// are not part of the means.
  pub has_expired_days: bool,
  pub bands: [BandWindowSummary; 4],
  /// `None` when the period has no reading from
  /// [`PeriodTemperatures::ambient_source`].
  pub above_ambient: Option<[BandDeltaWindowSummary; 4]>,
}

/// The typical temperatures of every period that `change_dates` divide the
/// history up to `today` into. Neither the rows nor the dates need to be
/// sorted.
///
/// `oldest_kept_date` is the oldest day the rollup retention keeps
/// ([`oldest_kept_date`]): a row before it is not averaged, whether or not
/// cleanup has deleted it yet.
pub fn derive_period_temperatures(
  days: &[DailyCoolingSummary],
  delta_days: &[ThermalDeltaDailySummary],
  change_dates: impl IntoIterator<Item = NaiveDate>,
  oldest_kept_date: NaiveDate,
  today: NaiveDate,
) -> PeriodTemperatures {
  // The clock can have moved back since a change was recorded.
  let changes = change_dates.into_iter().filter(|date| *date <= today);
  let bounds = period_bounds(changes);
  let current = bounds.len() - 1;
  let mut periods: Vec<PeriodTemperature> = bounds
    .into_iter()
    .map(|(after, until)| period_temperature(days, after, until, oldest_kept_date))
    .enumerate()
    .filter(|(index, period)| *index == current || period.dates.is_some())
    .map(|(_, period)| period)
    .collect();
  let ambient_source = periods
    .iter()
    .rev()
    .filter_map(|period| period.dates)
    .find_map(|(start, end)| dominant_delta_source(delta_days, start, end))
    .map(str::to_owned);
  if let Some(source) = &ambient_source {
    for period in &mut periods {
      period.above_ambient = period
        .dates
        .and_then(|dates| above_ambient(delta_days, source, dates));
    }
  }
  PeriodTemperatures {
    ambient_source,
    periods,
  }
}

/// The period after the change on `after` and up to the one on `until`, without
/// the days of both changes.
fn period_temperature(
  days: &[DailyCoolingSummary],
  after: Option<NaiveDate>,
  until: Option<NaiveDate>,
  oldest_kept_date: NaiveDate,
) -> PeriodTemperature {
  let is_inside = |date: NaiveDate| {
    after.is_none_or(|after| date > after) && until.is_none_or(|until| date < until)
  };
  let recorded = days
    .iter()
    .map(|day| day.date)
    .filter(|date| is_inside(*date));
  let (kept, expired): (Vec<_>, Vec<_>) =
    recorded.partition(|date| *date >= oldest_kept_date);
  let dates = kept.iter().min().copied().zip(kept.iter().max().copied());
  let starts_before_kept = after
    .and_then(|after| after.succ_opt())
    .is_some_and(|first| first < oldest_kept_date);
  PeriodTemperature {
    period: after.map_or(
      BaselinePeriod::FromHistoryStart,
      BaselinePeriod::AfterChange,
    ),
    dates,
    recorded_days: kept.len() as u32,
    // The start of history is not known. The days of a pinned baseline are
    // exempt from the cleanup and tell that there was something. Without one,
    // expired days of the first period leave no trace, and this is false.
    has_expired_days: starts_before_kept || !expired.is_empty(),
    bands: BANDS.map(|band| {
      dates.map_or_else(BandWindowSummary::default, |(start, end)| {
        band_window_summary(days, band, start, end)
      })
    }),
    above_ambient: None,
  }
}

fn above_ambient(
  delta_days: &[ThermalDeltaDailySummary],
  source: &str,
  (start, end): (NaiveDate, NaiveDate),
) -> Option<[BandDeltaWindowSummary; 4]> {
  delta_days
    .iter()
    .any(|day| day.source == source && (start..=end).contains(&day.date))
    .then(|| {
      BANDS.map(|band| band_delta_window_summary(delta_days, source, band, start, end))
    })
}

/// [`derive_period_temperatures`] over the recorded history. Native-only,
/// because the Hardware Change records that divide it are (ADR 0030).
pub async fn load_period_temperatures()
-> Result<NativeOnly<PeriodTemperatures>, DispatchError> {
  let NativeOnly::Available(changes) = crate::hardware_change::list().await? else {
    return Ok(NativeOnly::NeedsNativeDatabase);
  };
  let days =
    dispatch::cooling_daily_summary::select_all_daily_cooling_summaries().await?;
  let delta_days =
    dispatch::cooling_thermal_delta_daily_summary::select_all_thermal_delta_daily_summaries()
      .await?;
  let today = chrono::Local::now().date_naive();
  Ok(NativeOnly::Available(derive_period_temperatures(
    &days,
    &delta_days,
    changes.iter().map(|change| change.date),
    oldest_kept_date(today),
    today,
  )))
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::cooling_band_comparison::COOLING_BAND_COMPARISON_MINIMUM_SAMPLE_MINUTES;
  use crate::cooling_rollup::{BandSummary, PowerSummary};

  const ENOUGH: u32 = COOLING_BAND_COMPARISON_MINIMUM_SAMPLE_MINUTES;

  fn date(text: &str) -> NaiveDate {
    text.parse().unwrap()
  }

  fn band(avg: f32, minutes: u32) -> BandSummary {
    BandSummary {
      avg: Some(avg),
      max: Some(avg),
      min: Some(avg),
      sample_minutes: minutes,
    }
  }

  /// A day with idle minutes only.
  fn day(text: &str, idle: f32, minutes: u32) -> DailyCoolingSummary {
    DailyCoolingSummary {
      date: date(text),
      coverage_minutes: 1440,
      idle: band(idle, minutes),
      low: BandSummary::default(),
      mid: BandSummary::default(),
      high: BandSummary::default(),
      power: PowerSummary::default(),
    }
  }

  fn delta(
    text: &str,
    source: &str,
    idle: f32,
    minutes: u32,
  ) -> ThermalDeltaDailySummary {
    ThermalDeltaDailySummary {
      date: date(text),
      source: source.to_owned(),
      coverage_minutes: minutes,
      idle: band(idle, minutes),
      low: BandSummary::default(),
      mid: BandSummary::default(),
      high: BandSummary::default(),
    }
  }

  fn derive(
    days: &[DailyCoolingSummary],
    delta_days: &[ThermalDeltaDailySummary],
    changes: &[&str],
  ) -> PeriodTemperatures {
    derive_period_temperatures(
      days,
      delta_days,
      changes.iter().map(|text| date(text)),
      date("2026-01-01"),
      date("2026-12-31"),
    )
  }

  fn idle(period: &PeriodTemperature) -> (Option<f32>, u32) {
    let idle = period.bands[0];
    (idle.temperature_avg, idle.sample_minutes)
  }

  #[test]
  fn without_a_change_one_period_covers_everything() {
    let days = [day("2026-10-03", 50., 90), day("2026-10-01", 40., 30)];
    let result = derive(&days, &[], &[]);

    assert_eq!(result.ambient_source, None);
    let [period] = &result.periods[..] else {
      panic!("one period: {:?}", result.periods);
    };
    assert_eq!(period.period, BaselinePeriod::FromHistoryStart);
    assert_eq!(period.dates, Some((date("2026-10-01"), date("2026-10-03"))));
    assert_eq!(period.recorded_days, 2);
    assert!(!period.has_expired_days);
    // Weighted by the minutes, not by the days.
    assert_eq!(idle(period), (Some(47.5), 120));
    assert_eq!(period.bands[3], BandWindowSummary::default());
    assert_eq!(period.above_ambient, None);
  }

  #[test]
  fn a_change_divides_the_days_and_its_own_day_counts_for_neither() {
    let days = [
      day("2026-10-09", 44., ENOUGH),
      day("2026-10-10", 99., ENOUGH),
      day("2026-10-11", 40., ENOUGH),
      day("2026-10-20", 99., ENOUGH),
      day("2026-10-21", 38., ENOUGH),
    ];
    let result = derive(&days, &[], &["2026-10-20", "2026-10-10"]);

    let after = |text| BaselinePeriod::AfterChange(date(text));
    let periods: Vec<_> = result
      .periods
      .iter()
      .map(|period| (period.period, idle(period).0))
      .collect();
    assert_eq!(
      periods,
      [
        (BaselinePeriod::FromHistoryStart, Some(44.)),
        (after("2026-10-10"), Some(40.)),
        (after("2026-10-20"), Some(38.)),
      ]
    );
  }

  #[test]
  fn only_the_current_period_stays_without_a_recorded_day() {
    let days = [day("2026-10-09", 44., ENOUGH)];
    let result = derive(&days, &[], &["2026-10-10", "2026-10-11"]);

    let periods: Vec<_> = result
      .periods
      .iter()
      .map(|period| (period.period, period.recorded_days, period.dates.is_some()))
      .collect();
    assert_eq!(
      periods,
      [
        (BaselinePeriod::FromHistoryStart, 1, true),
        (BaselinePeriod::AfterChange(date("2026-10-11")), 0, false),
      ]
    );
  }

  #[test]
  fn a_change_after_today_divides_nothing_yet() {
    let days = [day("2026-10-09", 44., ENOUGH)];
    let result = derive(&days, &[], &["2027-01-01"]);

    assert_eq!(result.periods.len(), 1);
    assert_eq!(result.periods[0].period, BaselinePeriod::FromHistoryStart);
  }

  #[test]
  fn days_before_the_retention_period_are_not_averaged() {
    // Kept for a pinned baseline.
    let exempt = day("2025-06-01", 90., 1_000);
    let days = [
      exempt.clone(),
      day("2026-01-01", 40., ENOUGH),
      day("2026-02-02", 42., ENOUGH),
    ];
    let result = derive(&days, &[], &["2026-02-01"]);

    let [first, second] = &result.periods[..] else {
      panic!("two periods: {:?}", result.periods);
    };
    assert!(first.has_expired_days);
    assert_eq!(idle(first), (Some(40.), ENOUGH));
    assert_eq!(first.dates, Some((date("2026-01-01"), date("2026-01-01"))));
    assert!(!second.has_expired_days);

    // A period of which only exempt days are left has nothing typical to say.
    let result = derive(&[exempt], &[], &["2025-07-01"]);
    assert_eq!(result.periods.len(), 1);
    assert_eq!(result.periods[0].dates, None);
  }

  #[test]
  fn a_period_that_started_before_the_retention_period_says_so() {
    let days = [day("2026-03-01", 40., ENOUGH)];
    let has_expired = |change| derive(&days, &[], &[change]).periods[0].has_expired_days;

    assert!(has_expired("2025-12-30"));
    // The first day after this change is the oldest one that is kept.
    assert!(!has_expired("2025-12-31"));
  }

  #[test]
  fn every_period_reads_the_ambient_source_of_the_newest_one() {
    let days = [
      day("2026-10-01", 44., ENOUGH),
      day("2026-10-06", 42., ENOUGH),
      day("2026-10-11", 40., ENOUGH),
    ];
    let delta_days = [
      delta("2026-10-01", "Shelf", 24., 1_000),
      delta("2026-10-06", "Shelf", 22., 1_000),
      delta("2026-10-06", "Desk", 20., ENOUGH),
      // The day of a change.
      delta("2026-10-10", "Shelf", 99., 1_000),
      delta("2026-10-11", "Desk", 18., ENOUGH),
    ];
    let result = derive(&days, &delta_days, &["2026-10-05", "2026-10-10"]);

    assert_eq!(result.ambient_source.as_deref(), Some("Desk"));
    let idle: Vec<_> = result
      .periods
      .iter()
      .map(|period| period.above_ambient.map(|bands| bands[0].delta_avg))
      .collect();
    assert_eq!(idle, [None, Some(Some(20.)), Some(Some(18.))]);
  }

  #[test]
  fn an_older_period_names_the_source_while_the_current_one_has_none() {
    let days = [
      day("2026-10-01", 44., ENOUGH),
      day("2026-10-11", 40., ENOUGH),
    ];
    let delta_days = [delta("2026-10-01", "Shelf", 24., ENOUGH)];
    let result = derive(&days, &delta_days, &["2026-10-10"]);

    assert_eq!(result.ambient_source.as_deref(), Some("Shelf"));
    assert!(result.periods[0].above_ambient.is_some());
    assert_eq!(result.periods[1].above_ambient, None);
  }
}
