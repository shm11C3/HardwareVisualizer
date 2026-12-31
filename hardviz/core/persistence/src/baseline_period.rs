//! Baseline Periods (#2544, ADR 0034).
//!
//! The cooling baseline ([`crate::cooling_baseline`]) and the Thermal Delta
//! Baseline ([`crate::cooling_delta_baseline`]) describe one configuration of
//! the machine. A recorded [`HardwareChange`](crate::hardware_change) ends that
//! configuration, so it also ends the baseline period: from then on both
//! baselines establish again from the days after the change, by the same rule
//! as before, and every comparison reads only those days. Nothing is deleted;
//! the earlier days stay in the timeline and in the before/after comparison.
//!
//! A period is named by where it starts:
//!
//! - [`BaselinePeriod::FromHistoryStart`] covers every day before the first
//!   Hardware Change. Its pinned baselines are the existing single-row
//!   `cooling_baseline` and `cooling_delta_baseline`, so a machine without a
//!   Hardware Change, and every machine while SQLite is authoritative, keeps
//!   exactly the behavior it had.
//! - [`BaselinePeriod::AfterChange`] covers the days after one Hardware
//!   Change, up to the next. The change day itself mixes both
//!   configurations: its rollup row belongs to the period before, and the part
//!   of it after the change, if the time is known, to this one
//!   ([`CurrentPeriod`]). Its pinned baselines
//!   are native-only rows keyed by the change's date (ADR 0030 decision 3).
//!
//! Every recorded change starts a period; there is no per-record choice. A
//! pinned baseline is never recomputed in place: moving a change re-derives
//! the period it starts, and deleting one restores the pinned baseline of the
//! period before it. The native Hardware Change writes enforce both in the
//! same transaction as the record itself.

use chrono::{NaiveDate, NaiveTime};

use crate::change_day;
use crate::cooling_rollup::DayRollup;
use crate::database::dispatch::{DispatchError, NativeOnly};

/// Where a baseline period starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum BaselinePeriod {
  /// The days before the first Hardware Change, or every day when there is
  /// none.
  FromHistoryStart,
  /// The days after the Hardware Change on this local date.
  AfterChange(NaiveDate),
}

impl BaselinePeriod {
  /// The period `today` belongs to: the one after the latest Hardware Change
  /// on or before `today`, or the start of history when there is none.
  /// `change_dates` need not be sorted.
  pub fn current(
    change_dates: impl IntoIterator<Item = NaiveDate>,
    today: NaiveDate,
  ) -> Self {
    change_dates
      .into_iter()
      .filter(|date| *date <= today)
      .max()
      .map_or(Self::FromHistoryStart, Self::AfterChange)
  }

  /// Whether `date` can belong to this period when it is the current one:
  /// every day after the change that started it. The current period has no
  /// later boundary, so only its start is checked.
  pub fn admits(self, date: NaiveDate) -> bool {
    match self {
      Self::FromHistoryStart => true,
      Self::AfterChange(change) => date > change,
    }
  }

  /// `rows` without the days before this period, kept in order.
  pub fn retain<T>(self, mut rows: Vec<T>, date: impl Fn(&T) -> NaiveDate) -> Vec<T> {
    rows.retain(|row| self.admits(date(row)));
    rows
  }

  /// The date of the Hardware Change that started this period, if any.
  pub fn change_date(self) -> Option<NaiveDate> {
    match self {
      Self::FromHistoryStart => None,
      Self::AfterChange(change) => Some(change),
    }
  }
}

/// The days of each period that `change_dates` divide history into, as
/// `(after, through)` bounds: a day belongs to a period when it is after
/// `after` (if any) and on or before `through` (if any). The first period
/// starts at the start of history and the last has no end. `change_dates`
/// need not be sorted or unique.
///
/// The retention cleanup reads this to exempt each period's own first
/// qualifying days: a period that becomes current again after a later change
/// is deleted must still find the days its references were derived from.
pub fn period_bounds(
  change_dates: impl IntoIterator<Item = NaiveDate>,
) -> Vec<(Option<NaiveDate>, Option<NaiveDate>)> {
  let mut dates: Vec<NaiveDate> = change_dates.into_iter().collect();
  dates.sort_unstable();
  dates.dedup();
  let starts = std::iter::once(None).chain(dates.iter().copied().map(Some));
  let ends = dates.iter().copied().map(Some).chain(std::iter::once(None));
  starts.zip(ends).collect()
}

/// The collection windows of every pinned baseline of the periods after
/// Hardware Changes, as date ranges: the retention cleanup keeps the rollup
/// rows inside them, as it does for the first period's pinned rows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PinnedPeriodWindows {
  pub cooling: Vec<(NaiveDate, NaiveDate)>,
  pub thermal_delta: Vec<(NaiveDate, NaiveDate)>,
}

/// The current baseline period, from the Hardware Change records. While
/// SQLite is authoritative there are no records, so every day belongs to the
/// period that starts with history.
pub async fn load_current() -> Result<BaselinePeriod, DispatchError> {
  let today = chrono::Local::now().date_naive();
  Ok(match crate::hardware_change::list().await? {
    NativeOnly::Available(changes) => {
      BaselinePeriod::current(changes.iter().map(|change| change.date), today)
    }
    NativeOnly::NeedsNativeDatabase => BaselinePeriod::FromHistoryStart,
  })
}

/// The current period with what belongs to it of the day its change was made on.
#[derive(Debug, Clone)]
pub struct CurrentPeriod {
  pub period: BaselinePeriod,
  /// The time that divides the change day here. A baseline is pinned only while
  /// the change still has it.
  pub(crate) change_time: Option<NaiveTime>,
  change_day: DayRollup,
}

impl CurrentPeriod {
  /// The rows of this period, oldest first. `rows` are those of the whole
  /// history, and `own` picks the same kind from the change day.
  pub fn rows<T>(
    &self,
    rows: Vec<T>,
    date: impl Fn(&T) -> NaiveDate,
    own: impl FnOnce(&DayRollup) -> Vec<T>,
  ) -> Vec<T> {
    let mut all = own(&self.change_day);
    all.extend(self.period.retain(rows, date));
    all
  }

  /// The first day that can have a row in this period, or `None` for the
  /// period from the start of history.
  pub fn first_day(&self) -> Option<NaiveDate> {
    let change = self.period.change_date()?;
    match self.change_day.summary {
      Some(_) => Some(change),
      None => change.succ_opt(),
    }
  }
}

/// [`load_current`] with its part of the change day, for whoever reads rows.
pub(crate) async fn load_current_period() -> Result<CurrentPeriod, DispatchError> {
  let period = load_current().await?;
  let change = match (period, crate::hardware_change::list().await?) {
    (BaselinePeriod::AfterChange(date), NativeOnly::Available(changes)) => {
      changes.into_iter().find(|change| change.date == date)
    }
    _ => None,
  };
  let change_day = match &change {
    Some(change) => change_day::load_after(change).await?,
    None => DayRollup::default(),
  };
  Ok(CurrentPeriod {
    period,
    change_time: change.and_then(|change| change.time),
    change_day,
  })
}

/// Every Hardware Change date, oldest first, or none while SQLite is
/// authoritative.
pub(crate) async fn load_change_dates() -> Result<Vec<NaiveDate>, DispatchError> {
  Ok(match crate::hardware_change::list().await? {
    NativeOnly::Available(changes) => changes.iter().map(|change| change.date).collect(),
    NativeOnly::NeedsNativeDatabase => Vec::new(),
  })
}

/// One Baseline Period and the cooling baseline pinned for it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PeriodBaseline {
  pub period: BaselinePeriod,
  /// The pinned cooling baseline, or `None` while the period has not
  /// established one - the current period while it establishes, or an
  /// earlier one that never had enough days before the next change.
  pub baseline: Option<crate::cooling_baseline::EstablishedBaseline>,
}

/// Every Baseline Period up to today, oldest first, with the cooling
/// baseline each one pinned. The last one is the current period. The
/// timeline draws each period's baseline over its own days, and the delete
/// confirmation names the baseline the present returns to.
///
/// Reads only: a period that has established but not pinned yet is pinned
/// by the next comparison read or rollup pass, and reads as `None` here
/// until then.
pub async fn load_period_baselines() -> Result<Vec<PeriodBaseline>, DispatchError> {
  use crate::database::dispatch;

  let today = chrono::Local::now().date_naive();
  let mut periods = vec![PeriodBaseline {
    period: BaselinePeriod::FromHistoryStart,
    baseline: dispatch::cooling_baseline::select_established_baseline().await?,
  }];
  for change_date in load_change_dates().await? {
    if change_date > today {
      continue;
    }
    let baseline =
      match dispatch::cooling_period_baseline::select_established_baseline(change_date)
        .await?
      {
        NativeOnly::Available(baseline) => baseline,
        NativeOnly::NeedsNativeDatabase => None,
      };
    periods.push(PeriodBaseline {
      period: BaselinePeriod::AfterChange(change_date),
      baseline,
    });
  }
  Ok(periods)
}

#[cfg(test)]
mod tests {
  use super::*;

  fn day(text: &str) -> NaiveDate {
    text.parse().unwrap()
  }

  #[test]
  fn a_period_starts_on_the_change_day_if_a_part_of_it_was_recorded_after_the_change() {
    let period = |period, change_day| CurrentPeriod {
      period,
      change_time: None,
      change_day,
    };
    let whole = period(BaselinePeriod::FromHistoryStart, DayRollup::default());
    assert_eq!(whole.first_day(), None);
    let change = BaselinePeriod::AfterChange(day("2026-10-24"));
    let without = period(change, DayRollup::default());
    assert_eq!(without.first_day(), Some(day("2026-10-25")));

    let summary = crate::cooling_rollup::DailyCoolingSummary {
      date: day("2026-10-24"),
      coverage_minutes: 90,
      idle: Default::default(),
      low: Default::default(),
      mid: Default::default(),
      high: Default::default(),
      power: Default::default(),
    };
    let own = DayRollup {
      summary: Some(summary),
      ..DayRollup::default()
    };
    let with = period(change, own);
    assert_eq!(with.first_day(), Some(day("2026-10-24")));
    let rows = vec![
      (day("2026-10-23"), 1440),
      (day("2026-10-24"), 1440),
      (day("2026-10-25"), 1440),
    ];
    let rows = with.rows(
      rows,
      |row| row.0,
      |own| {
        let summary = own.summary.iter();
        summary
          .map(|day| (day.date, day.coverage_minutes))
          .collect()
      },
    );
    assert_eq!(rows, [(day("2026-10-24"), 90), (day("2026-10-25"), 1440)]);
  }

  #[test]
  fn without_a_change_the_period_starts_with_history() {
    assert_eq!(
      BaselinePeriod::current([], day("2026-10-01")),
      BaselinePeriod::FromHistoryStart
    );
  }

  #[test]
  fn the_latest_change_starts_the_current_period() {
    assert_eq!(
      BaselinePeriod::current(
        [day("2026-10-24"), day("2026-09-02"), day("2026-09-30")],
        day("2026-11-01")
      ),
      BaselinePeriod::AfterChange(day("2026-10-24"))
    );
  }

  #[test]
  fn a_change_recorded_today_already_starts_the_period() {
    assert_eq!(
      BaselinePeriod::current([day("2026-11-01")], day("2026-11-01")),
      BaselinePeriod::AfterChange(day("2026-11-01"))
    );
  }

  #[test]
  fn a_change_after_today_does_not_start_the_period_yet() {
    // A record can only be dated up to today, but the clock can move back.
    assert_eq!(
      BaselinePeriod::current([day("2026-09-02"), day("2026-11-02")], day("2026-11-01")),
      BaselinePeriod::AfterChange(day("2026-09-02"))
    );
  }

  #[test]
  fn the_row_of_the_change_day_belongs_to_the_period_before() {
    let period = BaselinePeriod::AfterChange(day("2026-10-24"));

    assert!(!period.admits(day("2026-10-23")));
    assert!(!period.admits(day("2026-10-24")));
    assert!(period.admits(day("2026-10-25")));
    assert!(BaselinePeriod::FromHistoryStart.admits(day("2000-01-01")));
  }

  #[test]
  fn retain_keeps_only_the_periods_days_in_order() {
    let rows = vec![
      day("2026-10-22"),
      day("2026-10-24"),
      day("2026-10-25"),
      day("2026-10-27"),
    ];

    assert_eq!(
      BaselinePeriod::AfterChange(day("2026-10-24")).retain(rows, |date| *date),
      vec![day("2026-10-25"), day("2026-10-27")]
    );
  }

  #[test]
  fn changes_divide_history_into_bounded_periods() {
    assert_eq!(period_bounds([]), vec![(None, None)]);
    assert_eq!(
      period_bounds([day("2026-10-24"), day("2026-09-02"), day("2026-10-24")]),
      vec![
        (None, Some(day("2026-09-02"))),
        (Some(day("2026-09-02")), Some(day("2026-10-24"))),
        (Some(day("2026-10-24")), None),
      ]
    );
  }
}
