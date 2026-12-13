//! Cooling Insight before/after comparison around a recorded Hardware Change
//! (#2543, slice 2).
//!
//! For each Hardware Change, every CPU-load band's temperature over the days
//! just before the change is compared with the days just after it:
//!
//! - **before**: the last [`HARDWARE_CHANGE_COMPARISON_WINDOW_DAYS`] recorded
//!   days ending the day before the change;
//! - **after**: the first [`HARDWARE_CHANGE_COMPARISON_WINDOW_DAYS`] recorded
//!   days starting the day after the change.
//!
//! The change day itself belongs to neither window, because it mixes both
//! configurations. A window never reaches past a neighbouring change: it
//! stops short and says which change cut it, rather than borrowing days from
//! another configuration. While the after window is still filling, no delta
//! is computed at all (DP-02); the caller reports progress instead.
//!
//! A recorded day is a day the cooling daily rollup has a row for, the same
//! unit the load-band comparison's recent window counts in (#2332), so a
//! machine that runs a few days a week fills both windows at its own pace.
//!
//! Hardware Change records never expire, but the rollup rows a window is
//! read from do, after
//! [`crate::cooling_rollup::COOLING_DAILY_SUMMARY_RETENTION_DAYS`]. A window
//! only reads days the retention keeps, so a row a pinned baseline exempts
//! from cleanup never stands in for the deleted days next to a change. Once the
//! days right after a change may have been deleted, the comparison reports
//! that its evidence expired, rather than reading later days as the first
//! ones after the change.
//!
//! This reads the existing rollups only. The absolute temperature comes from
//! `cooling_daily_summary` and always includes whatever the room temperature
//! did between the two windows; the Thermal Delta from
//! `cooling_thermal_delta_daily_summary` is offered beside it only when one
//! ambient source dominates both windows (#2062). The pinned cooling
//! baselines are not read or moved here (#2544).

use std::collections::BTreeSet;
use std::ops::Bound;

use chrono::NaiveDate;

use crate::cooling_band_comparison::{
  BandComparability, BandDeltaWindowSummary, BandWindowSummary,
  band_delta_window_summary, band_window_summary, dominant_delta_source,
};
use crate::cooling_baseline::COOLING_BASELINE_RECENT_WINDOW_DAYS;
use crate::cooling_rollup::{CpuLoadBand, DailyCoolingSummary, oldest_kept_date};
use crate::cooling_thermal_delta_rollup::ThermalDeltaDailySummary;
use crate::database::dispatch::{DispatchError, NativeOnly};

/// Recorded days in each full window. The same length as the load-band
/// comparison's recent window, so a before/after delta and a
/// baseline/recent delta are both week against week.
pub const HARDWARE_CHANGE_COMPARISON_WINDOW_DAYS: u32 =
  COOLING_BASELINE_RECENT_WINDOW_DAYS;

const BANDS: [CpuLoadBand; 4] = [
  CpuLoadBand::Idle,
  CpuLoadBand::Low,
  CpuLoadBand::Mid,
  CpuLoadBand::High,
];

/// One side of a before/after comparison: the recorded days it covers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChangeWindow {
  /// The first and last recorded day in the window, inclusive, or `None`
  /// when no day was recorded on that side of the change.
  pub dates: Option<(NaiveDate, NaiveDate)>,
  /// How many recorded days the window holds, at most
  /// [`HARDWARE_CHANGE_COMPARISON_WINDOW_DAYS`].
  pub recorded_days: u32,
  /// The neighbouring Hardware Change that stopped the window before it
  /// reached full length. `None` when the window is full, or when it is
  /// short for another reason (history starts later, or the after window
  /// is still filling).
  pub cut_by: Option<NaiveDate>,
}

/// One band's absolute temperature before and after a change.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ChangeBandComparison {
  pub band: CpuLoadBand,
  pub before: BandWindowSummary,
  pub after: BandWindowSummary,
  /// Both sides must carry the load-band comparison's minimum sample
  /// minutes, or the band reports why it is withheld instead of a delta.
  pub comparability: BandComparability,
}

/// One band's Thermal Delta before and after a change, both sides read from
/// the same ambient source.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ChangeBandDeltaComparison {
  pub band: CpuLoadBand,
  pub before: BandDeltaWindowSummary,
  pub after: BandDeltaWindowSummary,
  pub comparability: BandComparability,
}

/// What the ambient sensor can add to one comparison.
#[derive(Debug, Clone, PartialEq)]
pub enum ChangeAmbientReading {
  /// Neither window paired a single ambient minute: the machine has no
  /// ambient sensor, or it was not reporting.
  NoAmbientReading,
  /// One ambient source dominates both windows, so their Thermal Delta can
  /// be compared.
  SameSource {
    source: String,
    bands: Box<[ChangeBandDeltaComparison; 4]>,
  },
  /// The windows are dominated by different sources, or only one of them
  /// has any. Thermal Deltas from two sensor placements are not one
  /// measurement, so none is compared (#2062).
  SourceDiffers {
    before: Option<String>,
    after: Option<String>,
  },
}

/// Whether a comparison has its numbers yet.
#[derive(Debug, Clone, PartialEq)]
pub enum ChangeComparisonState {
  /// The day after the change is older than the oldest day the daily
  /// rollup keeps, so the first days after the change may have been
  /// deleted. Reading the days that survive instead would attribute days
  /// measured long after the change to it, so no window is read.
  EvidenceExpired,
  /// The after window holds fewer than
  /// [`HARDWARE_CHANGE_COMPARISON_WINDOW_DAYS`] recorded days and no later
  /// change has cut it, so it is still filling. No delta is computed
  /// (DP-02); the after window's `recorded_days` is the progress.
  Collecting {
    before: ChangeWindow,
    after: ChangeWindow,
  },
  /// Both windows are final.
  Compared {
    before: ChangeWindow,
    after: ChangeWindow,
    /// Boxed for the same reason as the load-band comparison's bands: the
    /// array dwarfs the other variants.
    bands: Box<[ChangeBandComparison; 4]>,
    ambient: ChangeAmbientReading,
  },
}

/// The before/after comparison of one Hardware Change.
#[derive(Debug, Clone, PartialEq)]
pub struct HardwareChangeComparison {
  pub change_date: NaiveDate,
  pub state: ChangeComparisonState,
}

/// The comparison of every change in `change_dates`, oldest change first.
///
/// `days` and `delta_days` are the whole cooling daily and Thermal Delta
/// rollups; their rows need not arrive sorted. `oldest_kept_date` is the
/// oldest day the rollup retention keeps ([`oldest_kept_date`]): a row before
/// it is not read, whether or not cleanup has deleted it yet.
pub fn derive_hardware_change_comparisons(
  days: &[DailyCoolingSummary],
  delta_days: &[ThermalDeltaDailySummary],
  change_dates: &[NaiveDate],
  oldest_kept_date: NaiveDate,
) -> Vec<HardwareChangeComparison> {
  let recorded: BTreeSet<NaiveDate> = days
    .iter()
    .map(|day| day.date)
    .filter(|date| *date >= oldest_kept_date)
    .collect();
  let changes: BTreeSet<NaiveDate> = change_dates.iter().copied().collect();

  changes
    .iter()
    .map(|&change_date| {
      if change_date
        .succ_opt()
        .is_none_or(|after| after < oldest_kept_date)
      {
        return HardwareChangeComparison {
          change_date,
          state: ChangeComparisonState::EvidenceExpired,
        };
      }
      let previous = changes.range(..change_date).next_back().copied();
      let next = changes
        .range((Bound::Excluded(change_date), Bound::Unbounded))
        .next()
        .copied();
      let before = change_window(
        recorded
          .range((
            previous.map_or(Bound::Unbounded, Bound::Excluded),
            Bound::Excluded(change_date),
          ))
          .rev()
          .copied(),
        previous,
      );
      let after = change_window(
        recorded
          .range((
            Bound::Excluded(change_date),
            next.map_or(Bound::Unbounded, Bound::Excluded),
          ))
          .copied(),
        next,
      );
      let state = if after.recorded_days < HARDWARE_CHANGE_COMPARISON_WINDOW_DAYS
        && after.cut_by.is_none()
      {
        ChangeComparisonState::Collecting { before, after }
      } else {
        ChangeComparisonState::Compared {
          bands: Box::new(BANDS.map(|band| band_comparison(days, band, &before, &after))),
          ambient: ambient_reading(delta_days, &before, &after),
          before,
          after,
        }
      };
      HardwareChangeComparison { change_date, state }
    })
    .collect()
}

/// The window made of the first [`HARDWARE_CHANGE_COMPARISON_WINDOW_DAYS`]
/// of `nearest_first` - the recorded days on one side of a change, nearest
/// to it first, already stopped short of `neighbour`, the next change on
/// that side.
fn change_window(
  nearest_first: impl Iterator<Item = NaiveDate>,
  neighbour: Option<NaiveDate>,
) -> ChangeWindow {
  let taken: Vec<NaiveDate> = nearest_first
    .take(HARDWARE_CHANGE_COMPARISON_WINDOW_DAYS as usize)
    .collect();
  let recorded_days = taken.len() as u32;
  ChangeWindow {
    dates: taken.iter().min().copied().zip(taken.iter().max().copied()),
    recorded_days,
    cut_by: neighbour.filter(|_| recorded_days < HARDWARE_CHANGE_COMPARISON_WINDOW_DAYS),
  }
}

fn band_comparison(
  days: &[DailyCoolingSummary],
  band: CpuLoadBand,
  before: &ChangeWindow,
  after: &ChangeWindow,
) -> ChangeBandComparison {
  let summary = |window: &ChangeWindow| {
    window
      .dates
      .map_or_else(BandWindowSummary::default, |(start, end)| {
        band_window_summary(days, band, start, end)
      })
  };
  let (before, after) = (summary(before), summary(after));
  ChangeBandComparison {
    band,
    comparability: BandComparability::from_sides(
      before.is_comparable(),
      after.is_comparable(),
    ),
    before,
    after,
  }
}

/// The Thermal Delta reading, compared only when the same ambient source
/// dominates both windows, by the rule the load-band comparison reads its
/// recent window with ([`dominant_delta_source`]).
fn ambient_reading(
  delta_days: &[ThermalDeltaDailySummary],
  before: &ChangeWindow,
  after: &ChangeWindow,
) -> ChangeAmbientReading {
  let source = |window: &ChangeWindow| {
    window
      .dates
      .and_then(|(start, end)| dominant_delta_source(delta_days, start, end))
  };
  match (source(before), source(after)) {
    (None, None) => ChangeAmbientReading::NoAmbientReading,
    (Some(before_source), Some(after_source)) if before_source == after_source => {
      let summary = |window: &ChangeWindow, band| {
        window
          .dates
          .map_or_else(BandDeltaWindowSummary::default, |(start, end)| {
            band_delta_window_summary(delta_days, before_source, band, start, end)
          })
      };
      ChangeAmbientReading::SameSource {
        source: before_source.to_owned(),
        bands: Box::new(BANDS.map(|band| {
          let (before, after) = (summary(before, band), summary(after, band));
          ChangeBandDeltaComparison {
            band,
            comparability: BandComparability::from_sides(
              before.is_comparable(),
              after.is_comparable(),
            ),
            before,
            after,
          }
        })),
      }
    }
    (before, after) => ChangeAmbientReading::SourceDiffers {
      before: before.map(str::to_owned),
      after: after.map(str::to_owned),
    },
  }
}

/// [`derive_hardware_change_comparisons`] over every recorded Hardware
/// Change. Native-only, because the records are (ADR 0030): while SQLite is
/// authoritative this answers [`NativeOnly::NeedsNativeDatabase`] without
/// reading the rollups.
pub async fn load_hardware_change_comparisons()
-> Result<NativeOnly<Vec<HardwareChangeComparison>>, DispatchError> {
  use crate::database::dispatch;

  let NativeOnly::Available(changes) = crate::hardware_change::list().await? else {
    return Ok(NativeOnly::NeedsNativeDatabase);
  };
  // Nothing to compare: skip reading two whole rollup tables.
  if changes.is_empty() {
    return Ok(NativeOnly::Available(Vec::new()));
  }
  let days =
    dispatch::cooling_daily_summary::select_all_daily_cooling_summaries().await?;
  let delta_days =
    dispatch::cooling_thermal_delta_daily_summary::select_all_thermal_delta_daily_summaries()
      .await?;
  let change_dates: Vec<_> = changes.iter().map(|change| change.date).collect();
  let today = chrono::Local::now().date_naive();
  Ok(NativeOnly::Available(derive_hardware_change_comparisons(
    &days,
    &delta_days,
    &change_dates,
    oldest_kept_date(today),
  )))
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::cooling_band_comparison::COOLING_BAND_COMPARISON_MINIMUM_SAMPLE_MINUTES;
  use crate::cooling_rollup::{BandSummary, PowerSummary};

  const FULL: u32 = HARDWARE_CHANGE_COMPARISON_WINDOW_DAYS;
  const ENOUGH: u32 = COOLING_BAND_COMPARISON_MINIMUM_SAMPLE_MINUTES;

  fn date(text: &str) -> NaiveDate {
    text.parse().unwrap()
  }

  fn band(avg: f32, minutes: u32) -> BandSummary {
    BandSummary {
      avg: Some(avg),
      max: Some(avg + 1.0),
      min: Some(avg - 1.0),
      sample_minutes: minutes,
    }
  }

  /// A recorded day whose idle band read `idle_temperature` for `ENOUGH`
  /// minutes and whose other bands are empty.
  fn idle_day(day: NaiveDate, idle_temperature: f32) -> DailyCoolingSummary {
    DailyCoolingSummary {
      date: day,
      coverage_minutes: 1440,
      idle: band(idle_temperature, ENOUGH),
      low: BandSummary::default(),
      mid: BandSummary::default(),
      high: BandSummary::default(),
      power: PowerSummary::default(),
    }
  }

  /// Recorded days `first..=last`, each reading `idle_temperature`.
  fn idle_days(
    first: &str,
    last: &str,
    idle_temperature: f32,
  ) -> Vec<DailyCoolingSummary> {
    date(first)
      .iter_days()
      .take_while(|day| *day <= date(last))
      .map(|day| idle_day(day, idle_temperature))
      .collect()
  }

  fn delta_day(
    day: NaiveDate,
    source: &str,
    idle_delta: f32,
  ) -> ThermalDeltaDailySummary {
    ThermalDeltaDailySummary {
      date: day,
      source: source.to_owned(),
      coverage_minutes: ENOUGH,
      idle: band(idle_delta, ENOUGH),
      low: BandSummary::default(),
      mid: BandSummary::default(),
      high: BandSummary::default(),
    }
  }

  fn delta_days(
    first: &str,
    last: &str,
    source: &str,
    idle_delta: f32,
  ) -> Vec<ThermalDeltaDailySummary> {
    date(first)
      .iter_days()
      .take_while(|day| *day <= date(last))
      .map(|day| delta_day(day, source, idle_delta))
      .collect()
  }

  fn window(first: &str, last: &str, recorded_days: u32) -> ChangeWindow {
    ChangeWindow {
      dates: Some((date(first), date(last))),
      recorded_days,
      cut_by: None,
    }
  }

  fn only(comparisons: Vec<HardwareChangeComparison>) -> HardwareChangeComparison {
    let [comparison] =
      <[_; 1]>::try_from(comparisons).expect("one change, one comparison");
    comparison
  }

  /// Long before every fixture, so retention plays no part unless a test
  /// says so.
  const KEPT_SINCE: &str = "2025-01-01";

  fn derive(
    days: &[DailyCoolingSummary],
    delta_days: &[ThermalDeltaDailySummary],
    change_dates: &[NaiveDate],
  ) -> Vec<HardwareChangeComparison> {
    derive_hardware_change_comparisons(days, delta_days, change_dates, date(KEPT_SINCE))
  }

  /// The before and after windows of a comparison that has them.
  fn windows(comparison: &HardwareChangeComparison) -> (ChangeWindow, ChangeWindow) {
    match &comparison.state {
      ChangeComparisonState::Collecting { before, after }
      | ChangeComparisonState::Compared { before, after, .. } => (*before, *after),
      ChangeComparisonState::EvidenceExpired => panic!("expected windows"),
    }
  }

  fn compared(
    comparison: &HardwareChangeComparison,
  ) -> (&[ChangeBandComparison; 4], &ChangeAmbientReading) {
    match &comparison.state {
      ChangeComparisonState::Compared { bands, ambient, .. } => (bands, ambient),
      _ => panic!("expected a final comparison"),
    }
  }

  fn idle(bands: &[ChangeBandComparison; 4]) -> ChangeBandComparison {
    bands[0]
  }

  #[test]
  fn the_change_day_belongs_to_neither_window() {
    let mut days = idle_days("2026-10-10", "2026-10-23", 40.0);
    days.push(idle_day(date("2026-10-24"), 99.0));
    days.extend(idle_days("2026-10-25", "2026-11-07", 35.0));

    let comparison = only(derive(&days, &[], &[date("2026-10-24")]));

    assert_eq!(
      windows(&comparison).0,
      window("2026-10-17", "2026-10-23", FULL)
    );
    assert_eq!(
      windows(&comparison).1,
      window("2026-10-25", "2026-10-31", FULL)
    );
    let idle = idle(compared(&comparison).0);
    assert_eq!(idle.before.temperature_avg, Some(40.0));
    assert_eq!(idle.after.temperature_avg, Some(35.0));
    assert_eq!(idle.before.sample_minutes, FULL * ENOUGH);
    assert_eq!(idle.comparability, BandComparability::Comparable);
  }

  #[test]
  fn windows_count_recorded_days_not_calendar_days() {
    // Every other day recorded, rows out of order.
    let mut days: Vec<_> = date("2026-09-01")
      .iter_days()
      .step_by(2)
      .take_while(|day| *day <= date("2026-11-30"))
      .map(|day| idle_day(day, 40.0))
      .collect();
    days.reverse();

    let comparison = only(derive(&days, &[], &[date("2026-10-24")]));

    assert_eq!(
      windows(&comparison).0,
      window("2026-10-11", "2026-10-23", FULL)
    );
    assert_eq!(
      windows(&comparison).1,
      window("2026-10-25", "2026-11-06", FULL)
    );
  }

  #[test]
  fn windows_stop_at_a_neighbouring_change() {
    let days = idle_days("2026-10-01", "2026-11-30", 40.0);

    let comparisons = derive(
      &days,
      &[],
      // Out of order on purpose: the result is oldest first.
      &[date("2026-10-27"), date("2026-10-20"), date("2026-10-24")],
    );

    let dates: Vec<_> = comparisons.iter().map(|c| c.change_date).collect();
    assert_eq!(
      dates,
      vec![date("2026-10-20"), date("2026-10-24"), date("2026-10-27")]
    );
    let middle = &comparisons[1];
    assert_eq!(
      windows(middle).0,
      ChangeWindow {
        cut_by: Some(date("2026-10-20")),
        ..window("2026-10-21", "2026-10-23", 3)
      }
    );
    assert_eq!(
      windows(middle).1,
      ChangeWindow {
        cut_by: Some(date("2026-10-27")),
        ..window("2026-10-25", "2026-10-26", 2)
      }
    );
    // A cut after window is final, not still filling.
    let idle = idle(compared(middle).0);
    assert_eq!(idle.after.sample_minutes, 2 * ENOUGH);
  }

  #[test]
  fn a_change_on_the_next_day_leaves_an_empty_window_that_is_final() {
    let days = idle_days("2026-10-01", "2026-11-30", 40.0);

    let comparisons = derive(&days, &[], &[date("2026-10-24"), date("2026-10-25")]);

    let first = &comparisons[0];
    assert_eq!(
      windows(first).1,
      ChangeWindow {
        dates: None,
        recorded_days: 0,
        cut_by: Some(date("2026-10-25")),
      }
    );
    let idle = idle(compared(first).0);
    assert_eq!(idle.after, BandWindowSummary::default());
    assert_eq!(idle.comparability, BandComparability::TooFewSampleMinutes);
  }

  #[test]
  fn the_after_window_is_collecting_until_it_is_full() {
    let days = idle_days("2026-10-01", "2026-10-27", 40.0);

    let comparison = only(derive(&days, &[], &[date("2026-10-24")]));

    assert_eq!(
      windows(&comparison).1,
      window("2026-10-25", "2026-10-27", 3)
    );
    assert!(matches!(
      comparison.state,
      ChangeComparisonState::Collecting { .. }
    ));
  }

  #[test]
  fn a_change_today_has_an_empty_after_window_that_is_collecting() {
    let days = idle_days("2026-10-01", "2026-10-23", 40.0);

    let comparison = only(derive(&days, &[], &[date("2026-10-24")]));

    assert_eq!(
      windows(&comparison).1,
      ChangeWindow {
        dates: None,
        recorded_days: 0,
        cut_by: None,
      }
    );
    assert!(matches!(
      comparison.state,
      ChangeComparisonState::Collecting { .. }
    ));
  }

  #[test]
  fn history_that_starts_late_shortens_the_before_window_without_a_cut() {
    let days = idle_days("2026-10-21", "2026-11-30", 40.0);

    let comparison = only(derive(&days, &[], &[date("2026-10-24")]));

    assert_eq!(
      windows(&comparison).0,
      window("2026-10-21", "2026-10-23", 3)
    );
    assert!(matches!(
      comparison.state,
      ChangeComparisonState::Compared { .. }
    ));
  }

  #[test]
  fn a_band_short_of_minutes_on_either_side_is_withheld() {
    let mut days = idle_days("2026-10-17", "2026-10-31", 40.0);
    // One mid-band day before the change carries enough minutes; after it,
    // the mid band falls one minute short.
    days[0].mid = band(60.0, ENOUGH);
    days[10].mid = band(55.0, ENOUGH - 1);

    let comparison = only(derive(&days, &[], &[date("2026-10-24")]));

    let (bands, _) = compared(&comparison);
    let mid = bands[2];
    assert_eq!(mid.band, CpuLoadBand::Mid);
    assert_eq!(mid.before.sample_minutes, ENOUGH);
    assert_eq!(mid.after.sample_minutes, ENOUGH - 1);
    assert_eq!(mid.comparability, BandComparability::TooFewSampleMinutes);
    assert_eq!(idle(bands).comparability, BandComparability::Comparable);
  }

  #[test]
  fn without_ambient_data_there_is_no_ambient_reading() {
    let days = idle_days("2026-10-17", "2026-10-31", 40.0);

    let comparison = only(derive(&days, &[], &[date("2026-10-24")]));

    assert_eq!(
      compared(&comparison).1,
      &ChangeAmbientReading::NoAmbientReading
    );
  }

  #[test]
  fn one_source_on_both_sides_compares_the_thermal_delta() {
    let days = idle_days("2026-10-17", "2026-10-31", 40.0);
    let mut deltas = delta_days("2026-10-17", "2026-10-23", "Room", 15.0);
    deltas.extend(delta_days("2026-10-25", "2026-10-31", "Room", 11.0));
    // The change day's ΔT is excluded like its temperature.
    deltas.push(delta_day(date("2026-10-24"), "Room", 99.0));

    let comparison = only(derive(&days, &deltas, &[date("2026-10-24")]));

    let ChangeAmbientReading::SameSource { source, bands } = compared(&comparison).1
    else {
      panic!("expected a same-source reading");
    };
    assert_eq!(source, "Room");
    let idle = bands[0];
    assert_eq!(idle.band, CpuLoadBand::Idle);
    assert_eq!(idle.before.delta_avg, Some(15.0));
    assert_eq!(idle.after.delta_avg, Some(11.0));
    assert_eq!(idle.comparability, BandComparability::Comparable);
    assert_eq!(
      bands[3].comparability,
      BandComparability::TooFewSampleMinutes
    );
  }

  #[test]
  fn different_dominant_sources_compare_no_thermal_delta() {
    let days = idle_days("2026-10-17", "2026-10-31", 40.0);
    let mut deltas = delta_days("2026-10-17", "2026-10-23", "Room", 15.0);
    deltas.extend(delta_days("2026-10-25", "2026-10-31", "Desk", 11.0));
    // A little of "Room" after the change does not make it the after
    // window's source.
    deltas.push(ThermalDeltaDailySummary {
      coverage_minutes: 1,
      ..delta_day(date("2026-10-26"), "Room", 15.0)
    });

    let comparison = only(derive(&days, &deltas, &[date("2026-10-24")]));

    assert_eq!(
      compared(&comparison).1,
      &ChangeAmbientReading::SourceDiffers {
        before: Some("Room".to_owned()),
        after: Some("Desk".to_owned()),
      }
    );
  }

  #[test]
  fn ambient_data_on_one_side_only_compares_no_thermal_delta() {
    let days = idle_days("2026-10-17", "2026-10-31", 40.0);
    let deltas = delta_days("2026-10-25", "2026-10-31", "Room", 11.0);

    let comparison = only(derive(&days, &deltas, &[date("2026-10-24")]));

    assert_eq!(
      compared(&comparison).1,
      &ChangeAmbientReading::SourceDiffers {
        before: None,
        after: Some("Room".to_owned()),
      }
    );
  }

  #[test]
  fn a_change_whose_next_day_retention_no_longer_keeps_has_expired_evidence() {
    // Rows a pinned baseline exempted survive cleanup on every day here.
    let days = idle_days("2026-10-01", "2026-11-30", 40.0);
    let oldest_kept = date("2026-10-26");

    let comparisons = derive_hardware_change_comparisons(
      &days,
      &[],
      &[date("2026-10-24"), date("2026-10-25")],
      oldest_kept,
    );

    assert_eq!(comparisons[0].state, ChangeComparisonState::EvidenceExpired);
    // The day after 10-25 is still kept, so its after window is the real
    // one. The expired change still bounds its before window.
    let (before, after) = windows(&comparisons[1]);
    assert_eq!(
      before,
      ChangeWindow {
        dates: None,
        recorded_days: 0,
        cut_by: Some(date("2026-10-24")),
      }
    );
    assert_eq!(after, window("2026-10-26", "2026-11-01", FULL));
  }

  #[test]
  fn rows_older_than_the_oldest_kept_day_never_fill_a_window() {
    // Early-October rows a baseline exempts from cleanup, then a gap the
    // cleanup deleted, then the days it keeps.
    let mut days = idle_days("2026-10-01", "2026-10-05", 90.0);
    days.extend(idle_days("2026-10-21", "2026-11-30", 40.0));

    let comparison = only(derive_hardware_change_comparisons(
      &days,
      &[],
      &[date("2026-10-24")],
      date("2026-10-21"),
    ));

    assert_eq!(
      windows(&comparison).0,
      window("2026-10-21", "2026-10-23", 3)
    );
    assert_eq!(
      idle(compared(&comparison).0).before.temperature_avg,
      Some(40.0)
    );
  }

  #[test]
  fn the_oldest_kept_day_is_the_retention_period_before_today() {
    let today = date("2026-12-14");

    assert_eq!(
      (today - oldest_kept_date(today)).num_days(),
      i64::from(crate::cooling_rollup::COOLING_DAILY_SUMMARY_RETENTION_DAYS)
    );
  }

  /// Nothing in this crate's unit tests selects a native database through
  /// the process-wide boundary, so SQLite answers, and the comparison needs
  /// the native database like the records it is built on.
  #[tokio::test]
  async fn while_sqlite_answers_the_comparison_needs_the_native_database() {
    assert_eq!(
      load_hardware_change_comparisons().await.unwrap(),
      NativeOnly::NeedsNativeDatabase
    );
  }
}
