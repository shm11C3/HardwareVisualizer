//! Cooling Insight before/after comparison around a recorded Hardware Change
//! (#2543, slice 2).
//!
//! For each Hardware Change, every CPU-load band's temperature over the days
//! just before the change is compared with the days just after it:
//!
//! - **before**: the last [`HARDWARE_CHANGE_COMPARISON_WINDOW_DAYS`] recorded
//!   days up to the change;
//! - **after**: the first [`HARDWARE_CHANGE_COMPARISON_WINDOW_DAYS`] recorded
//!   days from the change on.
//!
//! The change day mixes both configurations. When the time of the change is
//! known, the day is divided there and each part is a recorded day of its own
//! side ([`ChangeDay`]); otherwise it belongs to neither window. A window never
//! reaches past a neighbouring change: it
//! stops short and says which change cut it, rather than borrowing days from
//! another configuration. While the after window is still filling, neither
//! its values nor a delta are computed (DP-02); the caller reports progress
//! and the before window's own readings, which are final (#3459).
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

use std::collections::{BTreeMap, BTreeSet};

use chrono::NaiveDate;

use crate::change_day::ChangeDay;
use crate::cooling_band_comparison::{
  BandComparability, BandDeltaWindowSummary, BandWindowSummary,
  COOLING_BAND_COMPARISON_MINIMUM_SAMPLE_MINUTES, band_delta_window_summary,
  band_window_summary, dominant_delta_source,
};
use crate::cooling_band_power_fan_rollup::{
  BandFanDailySummary, BandPowerDailySummary, BandPowerFanDaySummary,
};
use crate::cooling_baseline::COOLING_BASELINE_RECENT_WINDOW_DAYS;
use crate::cooling_covariate_comparison::{
  COOLING_COVARIATE_COMPARISON_MINIMUM_PAIRED_MINUTES, LeastSquaresFit,
};
use crate::cooling_covariate_rollup::{CovariateDailySummary, PairedFitStatistics};
use crate::cooling_rollup::{
  CpuLoadBand, DailyCoolingSummary, DayRollup, oldest_kept_date,
};
use crate::cooling_thermal_delta_rollup::ThermalDeltaDailySummary;
use crate::database::dispatch::{DispatchError, NativeOnly};
use crate::hardware_change::{HardwareChange, HardwareChangePart};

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
  /// The same band's ΔT per watt on each side, from the co-variate rollup's
  /// fit of the Thermal Delta against package power over the same source
  /// (#2068).
  pub delta_per_watt: ChangeDeltaPerWatt,
}

/// One band's ΔT-per-watt fit on each side of a change. A side has no fit
/// when it paired fewer than two minutes or its readings did not spread.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ChangeDeltaPerWatt {
  pub before: Option<LeastSquaresFit>,
  pub after: Option<LeastSquaresFit>,
  /// Comparable only when both sides have a fit over at least
  /// [`COOLING_COVARIATE_COMPARISON_MINIMUM_PAIRED_MINUTES`] paired minutes,
  /// the bar the co-variate comparison holds its own fits to. A side
  /// without a fit counts as too few.
  pub comparability: BandComparability,
}

/// One side of a per-band power or fan comparison: the minute-weighted mean
/// and how many minutes it covers. `avg` is `None` exactly when
/// `sample_minutes` is zero.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct MetricWindowSummary {
  pub avg: Option<f32>,
  pub sample_minutes: u32,
}

impl MetricWindowSummary {
  /// Whether the window holds enough sample minutes to show its mean.
  pub fn is_comparable(&self) -> bool {
    self.sample_minutes >= COOLING_BAND_COMPARISON_MINIMUM_SAMPLE_MINUTES
  }
}

/// One band's package power (watts) or one fan's speed (rpm) before and
/// after a change, under the same sample-minute gate as the temperature.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ChangeBandMetricComparison {
  pub band: CpuLoadBand,
  pub before: MetricWindowSummary,
  pub after: MetricWindowSummary,
  pub comparability: BandComparability,
}

/// The package power side of a comparison.
#[derive(Debug, Clone, PartialEq)]
pub enum ChangePower {
  /// Neither window holds a single powered minute: the machine does not
  /// report package power, or did not archive it then. Not zero watts.
  NotArchived,
  Compared(Box<[ChangeBandMetricComparison; 4]>),
}

/// One fan seen in both windows, compared per band.
#[derive(Debug, Clone, PartialEq)]
pub struct ChangeFanComparison {
  /// The fan's stable channel-derived identifier, as archived.
  pub fan_source: String,
  pub bands: [ChangeBandMetricComparison; 4],
}

/// The fan side of a comparison. Fans listed by source are in source order.
#[derive(Debug, Clone, PartialEq)]
pub enum ChangeFans {
  /// Neither window holds a fan reading.
  NotArchived,
  /// The change includes the motherboard, so the fan sensor chip and its
  /// headers changed: a fan with the same identifier before and after is a
  /// different reading. Fans are only listed per side, never paired, and
  /// no fan delta exists (DP-02).
  NotPaired {
    before: Vec<String>,
    after: Vec<String>,
  },
  /// Every fan seen on both sides is compared; fans seen on one side only
  /// are listed.
  Paired {
    fans: Vec<ChangeFanComparison>,
    before_only: Vec<String>,
    after_only: Vec<String>,
  },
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

/// What the before window of a change that is still collecting reads: the
/// same summaries its finished comparison has on that side, each array in
/// load-band order from idle to high. A band below its minimum sample minutes
/// is `!is_comparable()`, and its mean is not to be shown.
#[derive(Debug, Clone, PartialEq)]
pub struct ChangeBeforeReadings {
  pub bands: [BandWindowSummary; 4],
  /// `None` when no ambient source paired a minute in the window.
  pub ambient: Option<ChangeBeforeAmbient>,
  /// `None` when the window holds no powered minute.
  pub power: Option<[MetricWindowSummary; 4]>,
  pub fans: ChangeBeforeFans,
}

/// The Thermal Delta from the ambient source that dominates the before
/// window.
#[derive(Debug, Clone, PartialEq)]
pub struct ChangeBeforeAmbient {
  pub source: String,
  pub bands: [BandDeltaWindowSummary; 4],
}

/// The fans of the before window, in source order.
#[derive(Debug, Clone, PartialEq)]
pub enum ChangeBeforeFans {
  NotArchived,
  /// The change includes the motherboard, so the finished comparison will
  /// only list these ([`ChangeFans::NotPaired`]).
  NotPaired(Vec<String>),
  Measured(Vec<ChangeBeforeFan>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct ChangeBeforeFan {
  /// The fan's stable channel-derived identifier, as archived.
  pub fan_source: String,
  pub bands: [MetricWindowSummary; 4],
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
  /// change has cut it, so it is still filling. No after value and no delta
  /// is computed (DP-02); the after window's `recorded_days` is the progress.
  Collecting {
    before: ChangeWindow,
    after: ChangeWindow,
    before_readings: Box<ChangeBeforeReadings>,
  },
  /// Both windows are final.
  Compared {
    before: ChangeWindow,
    after: ChangeWindow,
    /// Boxed for the same reason as the load-band comparison's bands: the
    /// array dwarfs the other variants.
    bands: Box<[ChangeBandComparison; 4]>,
    ambient: ChangeAmbientReading,
    power: ChangePower,
    fans: ChangeFans,
  },
}

/// The rollups a comparison reads, each a whole table. Rows need not arrive
/// sorted.
#[derive(Debug, Clone, Copy, Default)]
pub struct ComparisonRollups<'a> {
  pub days: &'a [DailyCoolingSummary],
  pub delta_days: &'a [ThermalDeltaDailySummary],
  /// The co-variate rollup's per-source band rows, for ΔT per watt.
  pub covariates: &'a [CovariateDailySummary],
  /// The native-only per-band power and fan rollup (#2543 slice 3).
  pub band_power: &'a [BandPowerDailySummary],
  pub band_fans: &'a [BandFanDailySummary],
  /// The change days that could be divided at the time of the change.
  pub change_days: &'a [ChangeDay],
}

/// The rows of one configuration: the whole days between two changes, with its
/// own part of each change day.
#[derive(Default)]
struct Configuration {
  days: Vec<DailyCoolingSummary>,
  delta_days: Vec<ThermalDeltaDailySummary>,
  covariates: Vec<CovariateDailySummary>,
  band_power: Vec<BandPowerDailySummary>,
  band_fans: Vec<BandFanDailySummary>,
}

impl Configuration {
  /// The configuration from the change on `since` to the one on `until`. The
  /// first one has no start, the last one no end.
  fn between(
    rollups: ComparisonRollups<'_>,
    since: Option<NaiveDate>,
    until: Option<NaiveDate>,
  ) -> Self {
    let is_within = |date: NaiveDate| {
      since.is_none_or(|change| date > change) && until.is_none_or(|change| date < change)
    };
    fn select<T: Clone>(rows: &[T], is_own: impl Fn(&T) -> bool) -> Vec<T> {
      rows.iter().filter(|row| is_own(row)).cloned().collect()
    }
    let mut own = Self {
      days: select(rollups.days, |row| is_within(row.date)),
      delta_days: select(rollups.delta_days, |row| is_within(row.date)),
      covariates: select(rollups.covariates, |row| is_within(row.date)),
      band_power: select(rollups.band_power, |row| is_within(row.date)),
      band_fans: select(rollups.band_fans, |row| is_within(row.date)),
    };
    for day in rollups.change_days {
      if since == Some(day.date) {
        own.add(&day.after);
      } else if until == Some(day.date) {
        own.add(&day.before);
      }
    }
    own
  }

  fn add(&mut self, part: &DayRollup) {
    self.days.extend(part.summary.clone());
    self.delta_days.extend_from_slice(&part.thermal_deltas);
    self.covariates.extend_from_slice(&part.covariates.bands);
    self
      .band_power
      .extend_from_slice(&part.band_power_fans.power);
    self.band_fans.extend_from_slice(&part.band_power_fans.fans);
  }

  /// The recorded days that retention keeps, oldest first.
  fn recorded_days(&self, oldest_kept_date: NaiveDate) -> BTreeSet<NaiveDate> {
    let dates = self.days.iter().map(|day| day.date);
    dates.filter(|date| *date >= oldest_kept_date).collect()
  }
}

/// One side of a change: its configuration, and the days read of it.
struct Side<'a> {
  rows: &'a Configuration,
  window: ChangeWindow,
}

impl Side<'_> {
  fn contains(&self, date: NaiveDate) -> bool {
    self
      .window
      .dates
      .is_some_and(|(start, end)| date >= start && date <= end)
  }
}

/// The before/after comparison of one Hardware Change.
#[derive(Debug, Clone, PartialEq)]
pub struct HardwareChangeComparison {
  pub change_date: NaiveDate,
  pub state: ChangeComparisonState,
}

/// The comparison of every change in `records`, oldest change first.
///
/// `oldest_kept_date` is the oldest day the rollup retention keeps
/// ([`oldest_kept_date`]): a row before it is not read, whether or not
/// cleanup has deleted it yet.
pub fn derive_hardware_change_comparisons(
  rollups: ComparisonRollups<'_>,
  records: &[HardwareChange],
  oldest_kept_date: NaiveDate,
) -> Vec<HardwareChangeComparison> {
  let motherboard_changed: BTreeMap<NaiveDate, bool> = records
    .iter()
    .map(|record| {
      (
        record.date,
        record
          .parts
          .iter()
          .any(|part| part == HardwareChangePart::Motherboard),
      )
    })
    .collect();
  let changes: Vec<NaiveDate> = motherboard_changed.keys().copied().collect();
  let configurations: Vec<_> = (0..=changes.len())
    .map(|index| {
      let since = index.checked_sub(1).map(|before| changes[before]);
      Configuration::between(rollups, since, changes.get(index).copied())
    })
    .collect();

  changes
    .iter()
    .enumerate()
    .map(|(index, &change_date)| {
      if change_date
        .succ_opt()
        .is_none_or(|after| after < oldest_kept_date)
      {
        return HardwareChangeComparison {
          change_date,
          state: ChangeComparisonState::EvidenceExpired,
        };
      }
      let previous = index.checked_sub(1).map(|before| changes[before]);
      let next = changes.get(index + 1).copied();
      let (old, new) = (&configurations[index], &configurations[index + 1]);
      let days_before = old.recorded_days(oldest_kept_date);
      let days_after = new.recorded_days(oldest_kept_date);
      let before = Side {
        rows: old,
        window: change_window(days_before.into_iter().rev(), previous),
      };
      let after = Side {
        rows: new,
        window: change_window(days_after.into_iter(), next),
      };
      let state = if after.window.recorded_days < HARDWARE_CHANGE_COMPARISON_WINDOW_DAYS
        && after.window.cut_by.is_none()
      {
        ChangeComparisonState::Collecting {
          before_readings: Box::new(before_readings(
            &before,
            motherboard_changed[&change_date],
          )),
          before: before.window,
          after: after.window,
        }
      } else {
        ChangeComparisonState::Compared {
          bands: Box::new(BANDS.map(|band| band_comparison(band, &before, &after))),
          ambient: ambient_reading(&before, &after),
          power: power_reading(&before, &after),
          fans: fan_reading(&before, &after, motherboard_changed[&change_date]),
          before: before.window,
          after: after.window,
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

/// Everything the before window reads by itself.
fn before_readings(before: &Side<'_>, motherboard_changed: bool) -> ChangeBeforeReadings {
  let fans = fans_in(before);
  ChangeBeforeReadings {
    bands: BANDS.map(|band| band_summary(before, band)),
    ambient: delta_source(before).map(|source| ChangeBeforeAmbient {
      source: source.to_owned(),
      bands: BANDS.map(|band| delta_summary(before, source, band)),
    }),
    power: has_power(before).then(|| BANDS.map(|band| power_summary(before, band))),
    fans: if fans.is_empty() {
      ChangeBeforeFans::NotArchived
    } else if motherboard_changed {
      ChangeBeforeFans::NotPaired(fans.into_iter().map(str::to_owned).collect())
    } else {
      let measured = fans.into_iter().map(|fan| ChangeBeforeFan {
        fan_source: fan.to_owned(),
        bands: BANDS.map(|band| fan_summary(before, fan, band)),
      });
      ChangeBeforeFans::Measured(measured.collect())
    },
  }
}

fn band_summary(side: &Side<'_>, band: CpuLoadBand) -> BandWindowSummary {
  let dates = side.window.dates;
  dates.map_or_else(BandWindowSummary::default, |(start, end)| {
    band_window_summary(&side.rows.days, band, start, end)
  })
}

/// The ambient source that dominates the window, by the rule the load-band
/// comparison reads its recent window with ([`dominant_delta_source`]).
fn delta_source<'a>(side: &Side<'a>) -> Option<&'a str> {
  let (start, end) = side.window.dates?;
  dominant_delta_source(&side.rows.delta_days, start, end)
}

fn delta_summary(
  side: &Side<'_>,
  source: &str,
  band: CpuLoadBand,
) -> BandDeltaWindowSummary {
  let dates = side.window.dates;
  dates.map_or_else(BandDeltaWindowSummary::default, |(start, end)| {
    band_delta_window_summary(&side.rows.delta_days, source, band, start, end)
  })
}

fn has_power(side: &Side<'_>) -> bool {
  let mut rows = side.rows.band_power.iter();
  rows.any(|row| side.contains(row.date))
}

fn power_summary(side: &Side<'_>, band: CpuLoadBand) -> MetricWindowSummary {
  let rows = side.rows.band_power.iter();
  weighted_mean(
    rows
      .filter(|row| row.band == band && side.contains(row.date))
      .map(|row| (row.power_avg, row.power_minutes)),
  )
}

fn fan_summary(side: &Side<'_>, fan: &str, band: CpuLoadBand) -> MetricWindowSummary {
  let rows = side.rows.band_fans.iter();
  weighted_mean(
    rows
      .filter(|row| row.fan_source == fan && row.band == band && side.contains(row.date))
      .map(|row| (row.rpm_avg, row.rpm_minutes)),
  )
}

fn fans_in<'a>(side: &Side<'a>) -> BTreeSet<&'a str> {
  let rows = side.rows.band_fans.iter();
  rows
    .filter(|row| side.contains(row.date))
    .map(|row| row.fan_source.as_str())
    .collect()
}

fn band_comparison(
  band: CpuLoadBand,
  before: &Side<'_>,
  after: &Side<'_>,
) -> ChangeBandComparison {
  let (before, after) = (band_summary(before, band), band_summary(after, band));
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
/// dominates both windows.
fn ambient_reading(before: &Side<'_>, after: &Side<'_>) -> ChangeAmbientReading {
  match (delta_source(before), delta_source(after)) {
    (None, None) => ChangeAmbientReading::NoAmbientReading,
    (Some(before_source), Some(after_source)) if before_source == after_source => {
      let summary = |side: &Side<'_>, band| delta_summary(side, before_source, band);
      let fit = |side: &Side<'_>, band| delta_per_watt_fit(before_source, band, side);
      ChangeAmbientReading::SameSource {
        source: before_source.to_owned(),
        bands: Box::new(BANDS.map(|band| {
          let (before_delta, after_delta) = (summary(before, band), summary(after, band));
          let (before_fit, after_fit) = (fit(before, band), fit(after, band));
          ChangeBandDeltaComparison {
            band,
            comparability: BandComparability::from_sides(
              before_delta.is_comparable(),
              after_delta.is_comparable(),
            ),
            before: before_delta,
            after: after_delta,
            delta_per_watt: ChangeDeltaPerWatt {
              comparability: BandComparability::from_sides(
                fit_is_comparable(before_fit),
                fit_is_comparable(after_fit),
              ),
              before: before_fit,
              after: after_fit,
            },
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

/// `source`'s ΔT-per-watt fit for `band` over one side: the co-variate rows'
/// sufficient statistics summed across the window's days, so the line is
/// fitted over every paired minute in it.
fn delta_per_watt_fit(
  source: &str,
  band: CpuLoadBand,
  side: &Side<'_>,
) -> Option<LeastSquaresFit> {
  let mut statistics = PairedFitStatistics::default();
  for row in side
    .rows
    .covariates
    .iter()
    .filter(|row| row.source == source && row.band == band && side.contains(row.date))
  {
    statistics.merge(&row.delta_per_watt);
  }
  LeastSquaresFit::from_statistics(&statistics)
}

fn fit_is_comparable(fit: Option<LeastSquaresFit>) -> bool {
  fit.is_some_and(|fit| {
    fit.paired_minutes >= COOLING_COVARIATE_COMPARISON_MINIMUM_PAIRED_MINUTES
  })
}

/// The minute-weighted mean of `(value, minutes)` rows.
fn weighted_mean(rows: impl Iterator<Item = (f32, u32)>) -> MetricWindowSummary {
  let (mut weighted_sum, mut sample_minutes) = (0.0f64, 0u64);
  for (value, minutes) in rows {
    weighted_sum += f64::from(value) * f64::from(minutes);
    sample_minutes += u64::from(minutes);
  }
  MetricWindowSummary {
    avg: (sample_minutes > 0).then_some((weighted_sum / sample_minutes as f64) as f32),
    sample_minutes: sample_minutes as u32,
  }
}

fn metric_comparison(
  band: CpuLoadBand,
  before: MetricWindowSummary,
  after: MetricWindowSummary,
) -> ChangeBandMetricComparison {
  ChangeBandMetricComparison {
    band,
    comparability: BandComparability::from_sides(
      before.is_comparable(),
      after.is_comparable(),
    ),
    before,
    after,
  }
}

fn power_reading(before: &Side<'_>, after: &Side<'_>) -> ChangePower {
  if !has_power(before) && !has_power(after) {
    return ChangePower::NotArchived;
  }
  ChangePower::Compared(Box::new(BANDS.map(|band| {
    metric_comparison(
      band,
      power_summary(before, band),
      power_summary(after, band),
    )
  })))
}

fn fan_reading(
  before: &Side<'_>,
  after: &Side<'_>,
  motherboard_changed: bool,
) -> ChangeFans {
  let (seen_before, seen_after) = (fans_in(before), fans_in(after));
  let owned = |fans: &mut dyn Iterator<Item = &&str>| -> Vec<String> {
    fans.map(|fan| (*fan).to_owned()).collect()
  };
  if seen_before.is_empty() && seen_after.is_empty() {
    return ChangeFans::NotArchived;
  }
  if motherboard_changed {
    return ChangeFans::NotPaired {
      before: owned(&mut seen_before.iter()),
      after: owned(&mut seen_after.iter()),
    };
  }
  ChangeFans::Paired {
    fans: seen_before
      .intersection(&seen_after)
      .map(|fan| ChangeFanComparison {
        fan_source: (*fan).to_owned(),
        bands: BANDS.map(|band| {
          metric_comparison(
            band,
            fan_summary(before, fan, band),
            fan_summary(after, fan, band),
          )
        }),
      })
      .collect(),
    before_only: owned(&mut seen_before.difference(&seen_after)),
    after_only: owned(&mut seen_after.difference(&seen_before)),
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
  let covariates =
    dispatch::cooling_covariate_daily_summary::select_all_covariate_daily_summaries()
      .await?;
  // The records came from the native database, so this one answers too; a
  // conversion that swapped the backend in between would leave the rows
  // empty, which the comparison reports as not archived.
  let band_power_fans =
    match dispatch::cooling_band_power_fan_daily_summary::select_all().await? {
      NativeOnly::Available(rows) => rows,
      NativeOnly::NeedsNativeDatabase => BandPowerFanDaySummary::default(),
    };
  let oldest_kept_date = oldest_kept_date(chrono::Local::now().date_naive());
  let mut change_days = Vec::new();
  for change in &changes {
    // An expired change is not compared, so its day is not read either.
    if change.date >= oldest_kept_date {
      change_days.extend(ChangeDay::load(change).await?);
    }
  }
  Ok(NativeOnly::Available(derive_hardware_change_comparisons(
    ComparisonRollups {
      days: &days,
      delta_days: &delta_days,
      covariates: &covariates,
      band_power: &band_power_fans.power,
      band_fans: &band_power_fans.fans,
      change_days: &change_days,
    },
    &changes,
    oldest_kept_date,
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
    derive_kept(days, delta_days, change_dates, date(KEPT_SINCE))
  }

  /// A cooler change on each of `dates`.
  fn cooler_changes(dates: &[NaiveDate]) -> Vec<HardwareChange> {
    dates
      .iter()
      .map(|date| HardwareChange::new(*date, parts(&[HardwareChangePart::Cooler]), None))
      .collect()
  }

  fn parts(parts: &[HardwareChangePart]) -> crate::hardware_change::HardwareChangeParts {
    crate::hardware_change::HardwareChangeParts::new(parts.iter().copied()).unwrap()
  }

  /// With the time of the change known, the change day is two recorded days, one
  /// on each side, and neither side sees the other's part or the mixed row.
  #[test]
  fn a_divided_change_day_counts_on_both_sides() {
    let change = date("2026-10-24");
    let mut days = idle_days("2026-10-10", "2026-10-23", 40.0);
    days.push(idle_day(change, 99.0));
    days.extend(idle_days("2026-10-25", "2026-10-30", 32.0));
    let part = |temperature: f32| DayRollup {
      summary: Some(idle_day(change, temperature)),
      thermal_deltas: vec![delta_day(change, "room", temperature - 25.0)],
      ..DayRollup::default()
    };
    let change_days = [ChangeDay {
      date: change,
      before: part(47.0),
      after: part(25.0),
    }];
    let rollups = |change_days| ComparisonRollups {
      days: &days,
      change_days,
      ..ComparisonRollups::default()
    };
    let compare = |change_days| {
      let changes = cooler_changes(&[change]);
      only(derive_hardware_change_comparisons(
        rollups(change_days),
        &changes,
        date(KEPT_SINCE),
      ))
    };

    let ChangeComparisonState::Compared {
      before,
      after,
      bands,
      ambient,
      ..
    } = compare(&change_days).state
    else {
      panic!("the change day completes the window after the change");
    };
    assert_eq!(before, window("2026-10-18", "2026-10-24", 7));
    assert_eq!(after, window("2026-10-24", "2026-10-30", 7));
    assert_eq!(bands[0].before.temperature_avg, Some(41.0));
    assert_eq!(bands[0].after.temperature_avg, Some(31.0));
    let ChangeAmbientReading::SameSource { bands, .. } = ambient else {
      panic!("both parts of the change day have the same room sensor");
    };
    assert_eq!(bands[0].before.delta_avg, Some(22.0));
    assert_eq!(bands[0].after.delta_avg, Some(0.0));

    let undivided = compare(&[]).state;
    let ChangeComparisonState::Collecting { before, after, .. } = undivided else {
      panic!("without a time the change day is not a day after the change");
    };
    assert_eq!(before, window("2026-10-17", "2026-10-23", 7));
    assert_eq!(after, window("2026-10-25", "2026-10-30", 6));
  }

  fn derive_kept(
    days: &[DailyCoolingSummary],
    delta_days: &[ThermalDeltaDailySummary],
    change_dates: &[NaiveDate],
    oldest_kept: NaiveDate,
  ) -> Vec<HardwareChangeComparison> {
    derive_hardware_change_comparisons(
      ComparisonRollups {
        days,
        delta_days,
        ..ComparisonRollups::default()
      },
      &cooler_changes(change_dates),
      oldest_kept,
    )
  }

  /// The before and after windows of a comparison that has them.
  fn windows(comparison: &HardwareChangeComparison) -> (ChangeWindow, ChangeWindow) {
    match &comparison.state {
      ChangeComparisonState::Collecting { before, after, .. }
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

  /// The before readings of a change that is still collecting.
  fn before(comparison: &HardwareChangeComparison) -> &ChangeBeforeReadings {
    match &comparison.state {
      ChangeComparisonState::Collecting {
        before_readings, ..
      } => before_readings,
      _ => panic!("expected a comparison that is still collecting"),
    }
  }

  #[test]
  fn the_before_readings_are_those_of_the_finished_comparison() {
    let mut days = idle_days("2026-10-10", "2026-10-23", 40.0);
    days.extend(idle_days("2026-10-25", "2026-10-31", 35.0));
    let mut deltas = delta_days("2026-10-17", "2026-10-23", "Room", 15.0);
    deltas.extend(delta_days("2026-10-25", "2026-10-31", "Room", 11.0));
    let idle = CpuLoadBand::Idle;
    let mut power = power_rows("2026-10-10", "2026-10-23", idle, 20.0, ENOUGH);
    power.extend(power_rows("2026-10-25", "2026-10-31", idle, 18.0, ENOUGH));
    let mut fans = fan_rows("2026-10-10", "2026-10-23", "cpu_fan", 900.0);
    fans.extend(fan_rows("2026-10-25", "2026-10-31", "cpu_fan", 700.0));
    let rollups = |days| ComparisonRollups {
      days,
      delta_days: &deltas,
      band_power: &power,
      band_fans: &fans,
      ..ComparisonRollups::default()
    };

    // The last day is not recorded yet.
    let collecting = compare(
      rollups(&days[..days.len() - 1]),
      &[HardwareChangePart::Cooler],
    );
    let finished = compare(rollups(&days), &[HardwareChangePart::Cooler]);

    let before = before(&collecting);
    assert_eq!(windows(&collecting).0, windows(&finished).0);
    assert_eq!(windows(&collecting).1.recorded_days, FULL - 1);
    let (bands, ambient) = compared(&finished);
    assert_eq!(before.bands, bands.map(|band| band.before));
    assert_eq!(before.bands[0].temperature_avg, Some(40.0));
    assert!(before.bands[0].is_comparable());
    assert!(!before.bands[3].is_comparable());
    let ChangeAmbientReading::SameSource { source, bands } = ambient else {
      panic!("expected a same-source reading");
    };
    let room = before.ambient.as_ref().unwrap();
    assert_eq!(&room.source, source);
    assert_eq!(room.bands, bands.map(|band| band.before));
    assert_eq!(room.bands[0].delta_avg, Some(15.0));
    let (ChangePower::Compared(power), ChangeFans::Paired { fans, .. }) =
      power_and_fans(&finished)
    else {
      panic!("expected power and paired fans");
    };
    assert_eq!(before.power, Some(power.map(|band| band.before)));
    assert_eq!(before.power.unwrap()[0].avg, Some(20.0));
    let ChangeBeforeFans::Measured(measured) = &before.fans else {
      panic!("expected measured fans");
    };
    assert_eq!(measured.len(), 1);
    assert_eq!(measured[0].fan_source, fans[0].fan_source);
    assert_eq!(measured[0].bands, fans[0].bands.map(|band| band.before));
    assert_eq!(measured[0].bands[0].avg, Some(900.0));
  }

  #[test]
  fn a_motherboard_change_only_lists_the_fans_while_it_collects() {
    let days = idle_days("2026-10-17", "2026-10-23", 40.0);
    let fans = fans_on_both_sides();
    let rollups = ComparisonRollups {
      days: &days,
      band_fans: &fans,
      ..ComparisonRollups::default()
    };

    let comparison = compare(rollups, &[HardwareChangePart::Motherboard]);

    let listed = vec!["case_fan".to_owned(), "cpu_fan".to_owned()];
    assert_eq!(
      before(&comparison).fans,
      ChangeBeforeFans::NotPaired(listed)
    );
  }

  #[test]
  fn a_change_without_earlier_records_has_no_before_readings() {
    let days = idle_days("2026-10-25", "2026-10-27", 40.0);
    let deltas = delta_days("2026-10-25", "2026-10-27", "Room", 15.0);
    let idle = CpuLoadBand::Idle;
    // Readings from after the change must not stand in for those before it.
    let power = power_rows("2026-10-25", "2026-10-27", idle, 20.0, ENOUGH);
    let fans = fan_rows("2026-10-25", "2026-10-27", "cpu_fan", 900.0);

    let comparison = compare(
      ComparisonRollups {
        days: &days,
        delta_days: &deltas,
        band_power: &power,
        band_fans: &fans,
        ..ComparisonRollups::default()
      },
      &[HardwareChangePart::Cooler],
    );

    assert_eq!(windows(&comparison).0.dates, None);
    let nothing = ChangeBeforeReadings {
      bands: [BandWindowSummary::default(); 4],
      ambient: None,
      power: None,
      fans: ChangeBeforeFans::NotArchived,
    };
    assert_eq!(before(&comparison), &nothing);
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

    let comparisons = derive_kept(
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

    let comparison = only(derive_kept(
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

  // ── power, fans and ΔT per watt (#2543 slice 3) ──

  /// Calendar days `first..=last`.
  fn each_day(first: &str, last: &str) -> impl Iterator<Item = NaiveDate> {
    let last = date(last);
    date(first).iter_days().take_while(move |day| *day <= last)
  }

  fn power_rows(
    first: &str,
    last: &str,
    band: CpuLoadBand,
    watts: f32,
    minutes: u32,
  ) -> Vec<BandPowerDailySummary> {
    each_day(first, last)
      .map(|date| BandPowerDailySummary {
        date,
        band,
        power_avg: watts,
        power_minutes: minutes,
      })
      .collect()
  }

  fn fan_rows(first: &str, last: &str, fan: &str, rpm: f32) -> Vec<BandFanDailySummary> {
    each_day(first, last)
      .map(|date| BandFanDailySummary {
        date,
        band: CpuLoadBand::Idle,
        fan_source: fan.to_owned(),
        rpm_avg: rpm,
        rpm_minutes: ENOUGH,
      })
      .collect()
  }

  /// A full week on each side of a change on 2026-10-24.
  fn two_full_weeks() -> Vec<DailyCoolingSummary> {
    idle_days("2026-10-17", "2026-10-31", 40.0)
  }

  fn compare(
    rollups: ComparisonRollups<'_>,
    parts_changed: &[HardwareChangePart],
  ) -> HardwareChangeComparison {
    only(derive_hardware_change_comparisons(
      rollups,
      &[HardwareChange::new(
        date("2026-10-24"),
        parts(parts_changed),
        None,
      )],
      date(KEPT_SINCE),
    ))
  }

  fn power_and_fans(
    comparison: &HardwareChangeComparison,
  ) -> (&ChangePower, &ChangeFans) {
    match &comparison.state {
      ChangeComparisonState::Compared { power, fans, .. } => (power, fans),
      _ => panic!("expected a final comparison"),
    }
  }

  #[test]
  fn power_is_compared_per_band_and_the_change_day_is_left_out() {
    let days = two_full_weeks();
    let mut power =
      power_rows("2026-10-17", "2026-10-23", CpuLoadBand::Idle, 20.0, ENOUGH);
    power.extend(power_rows(
      "2026-10-24",
      "2026-10-24",
      CpuLoadBand::Idle,
      99.0,
      600,
    ));
    power.extend(power_rows(
      "2026-10-25",
      "2026-10-31",
      CpuLoadBand::Idle,
      15.0,
      ENOUGH,
    ));
    // The mid band ran briefly before the change and not after it.
    power.extend(power_rows(
      "2026-10-20",
      "2026-10-20",
      CpuLoadBand::Mid,
      55.0,
      20,
    ));

    let comparison = compare(
      ComparisonRollups {
        days: &days,
        band_power: &power,
        ..ComparisonRollups::default()
      },
      &[HardwareChangePart::Cooler],
    );

    let ChangePower::Compared(bands) = power_and_fans(&comparison).0 else {
      panic!("expected compared power");
    };
    assert_eq!(
      bands[0],
      ChangeBandMetricComparison {
        band: CpuLoadBand::Idle,
        before: MetricWindowSummary {
          avg: Some(20.0),
          sample_minutes: FULL * ENOUGH,
        },
        after: MetricWindowSummary {
          avg: Some(15.0),
          sample_minutes: FULL * ENOUGH,
        },
        comparability: BandComparability::Comparable,
      }
    );
    assert_eq!(bands[2].before.sample_minutes, 20);
    assert_eq!(bands[2].after, MetricWindowSummary::default());
    assert_eq!(
      bands[2].comparability,
      BandComparability::TooFewSampleMinutes
    );
  }

  #[test]
  fn power_nobody_archived_is_not_archived_rather_than_zero() {
    let days = two_full_weeks();
    // Power only on the change day, which neither window reads.
    let power = power_rows("2026-10-24", "2026-10-24", CpuLoadBand::Idle, 30.0, 600);

    let comparison = compare(
      ComparisonRollups {
        days: &days,
        band_power: &power,
        ..ComparisonRollups::default()
      },
      &[HardwareChangePart::Cooler],
    );

    assert_eq!(
      power_and_fans(&comparison),
      (&ChangePower::NotArchived, &ChangeFans::NotArchived)
    );
  }

  fn fans_on_both_sides() -> Vec<BandFanDailySummary> {
    let mut fans = fan_rows("2026-10-17", "2026-10-23", "cpu_fan", 900.0);
    fans.extend(fan_rows("2026-10-25", "2026-10-31", "cpu_fan", 700.0));
    fans.extend(fan_rows("2026-10-17", "2026-10-23", "case_fan", 600.0));
    fans.extend(fan_rows("2026-10-25", "2026-10-31", "pump", 2400.0));
    fans
  }

  #[test]
  fn fans_seen_on_both_sides_are_compared_and_the_rest_are_listed() {
    let days = two_full_weeks();
    let fans = fans_on_both_sides();

    let comparison = compare(
      ComparisonRollups {
        days: &days,
        band_fans: &fans,
        ..ComparisonRollups::default()
      },
      &[HardwareChangePart::Cooler, HardwareChangePart::Fan],
    );

    let ChangeFans::Paired {
      fans,
      before_only,
      after_only,
    } = power_and_fans(&comparison).1
    else {
      panic!("expected paired fans");
    };
    assert_eq!(fans.len(), 1);
    assert_eq!(fans[0].fan_source, "cpu_fan");
    assert_eq!(fans[0].bands[0].before.avg, Some(900.0));
    assert_eq!(fans[0].bands[0].after.avg, Some(700.0));
    assert_eq!(
      fans[0].bands[0].comparability,
      BandComparability::Comparable
    );
    assert_eq!(
      fans[0].bands[3].comparability,
      BandComparability::TooFewSampleMinutes
    );
    assert_eq!(before_only, &vec!["case_fan".to_owned()]);
    assert_eq!(after_only, &vec!["pump".to_owned()]);
  }

  #[test]
  fn a_motherboard_change_lists_the_fans_of_each_side_without_pairing_them() {
    let days = two_full_weeks();
    let fans = fans_on_both_sides();

    let comparison = compare(
      ComparisonRollups {
        days: &days,
        band_fans: &fans,
        ..ComparisonRollups::default()
      },
      &[HardwareChangePart::Motherboard, HardwareChangePart::Cpu],
    );

    assert_eq!(
      power_and_fans(&comparison).1,
      &ChangeFans::NotPaired {
        before: vec!["case_fan".to_owned(), "cpu_fan".to_owned()],
        after: vec!["cpu_fan".to_owned(), "pump".to_owned()],
      }
    );
  }

  /// One day of `source`'s co-variate row for `band`, its ΔT-power sums over
  /// `minutes` paired minutes alternating 10 W and 20 W on the line
  /// `ΔT = slope × W + 5`.
  fn covariate_day(
    day: NaiveDate,
    band: CpuLoadBand,
    slope: f64,
    minutes: u32,
  ) -> CovariateDailySummary {
    let mut delta_per_watt = PairedFitStatistics::default();
    for minute in 0..minutes {
      let watts = if minute % 2 == 0 { 10.0 } else { 20.0 };
      delta_per_watt.push(watts, slope * watts + 5.0);
    }
    CovariateDailySummary {
      date: day,
      source: "Room".to_owned(),
      band,
      sample_minutes: minutes,
      band_share: 1.0,
      ambient_temperature_median: 22.0,
      delta_minutes: minutes,
      delta_temperature_median: Some(12.0),
      power_minutes: minutes,
      cpu_power_median: Some(15.0),
      delta_per_watt,
    }
  }

  #[test]
  fn delta_per_watt_is_fitted_on_each_side_of_one_ambient_source() {
    let days = two_full_weeks();
    let mut deltas = delta_days("2026-10-17", "2026-10-23", "Room", 15.0);
    deltas.extend(delta_days("2026-10-25", "2026-10-31", "Room", 11.0));
    let mut covariates: Vec<_> = each_day("2026-10-17", "2026-10-23")
      .map(|day| covariate_day(day, CpuLoadBand::Idle, 0.5, 10))
      .chain(
        each_day("2026-10-25", "2026-10-31")
          .map(|day| covariate_day(day, CpuLoadBand::Idle, 0.4, 10)),
      )
      .collect();
    // Seven paired minutes on each side of the low band: under the bar.
    covariates.push(covariate_day(date("2026-10-20"), CpuLoadBand::Low, 0.6, 7));
    covariates.push(covariate_day(date("2026-10-27"), CpuLoadBand::Low, 0.6, 7));

    let comparison = compare(
      ComparisonRollups {
        days: &days,
        delta_days: &deltas,
        covariates: &covariates,
        ..ComparisonRollups::default()
      },
      &[HardwareChangePart::Cooler],
    );

    let ChangeAmbientReading::SameSource { bands, .. } = compared(&comparison).1 else {
      panic!("expected a same-source reading");
    };
    let idle = bands[0].delta_per_watt;
    assert_eq!(idle.comparability, BandComparability::Comparable);
    assert!((idle.before.unwrap().slope - 0.5).abs() < 1e-4);
    assert!((idle.after.unwrap().slope - 0.4).abs() < 1e-4);
    assert_eq!(idle.before.unwrap().paired_minutes, 70);
    let low = bands[1].delta_per_watt;
    assert_eq!(low.before.unwrap().paired_minutes, 7);
    assert_eq!(low.comparability, BandComparability::TooFewSampleMinutes);
    assert_eq!(bands[3].delta_per_watt.before, None);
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
