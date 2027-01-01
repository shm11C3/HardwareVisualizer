//! The hardware changes the user recorded, and what recording, moving or deleting
//! one would do. Core decides the same when it writes. The screen has to say it
//! before.

use std::ops::RangeInclusive;

use chrono::NaiveDate;
use hardviz_persistence::{
  baseline_period::PeriodBaseline,
  hardware_change::{HardwareChange, current_recordable_dates},
};

#[derive(Debug, Clone, Default)]
pub struct HardwareChanges {
  /// Oldest first.
  pub list: Vec<HardwareChange>,
  /// The time between changes, oldest first, each with its own baseline.
  pub periods: Vec<PeriodBaseline>,
}

#[derive(Debug, Clone)]
pub enum Edit {
  Record(HardwareChange),
  /// The date is the one the change has now.
  Replace(NaiveDate, HardwareChange),
  Delete(NaiveDate),
}

/// What a date means for the change that is being recorded or edited.
#[derive(Debug, PartialEq)]
pub enum OnDate<'a> {
  Free,
  /// A new change becomes a part of the one that this date has.
  Adds(&'a HardwareChange),
  /// An edited change cannot move onto another one.
  Taken(&'a HardwareChange),
  /// Nothing can be recorded there. A change from long ago can still be opened.
  OutOfRange(Option<&'a HardwareChange>),
}

#[derive(Debug, PartialEq)]
pub enum AfterDelete {
  /// The baseline from before the change is used again, with its first and last
  /// day if there was one.
  EarlierBaseline(Option<(NaiveDate, NaiveDate)>),
  /// A later change decides the baseline, so it stays.
  SameBaseline,
}

impl HardwareChanges {
  pub fn on(&self, date: NaiveDate) -> Option<&HardwareChange> {
    self.list.iter().find(|change| change.date == date)
  }

  /// `original` is the date of the change that is being edited.
  pub fn check(&self, date: NaiveDate, original: Option<NaiveDate>) -> OnDate<'_> {
    self.check_within(date, original, &current_recordable_dates())
  }

  fn check_within(
    &self,
    date: NaiveDate,
    original: Option<NaiveDate>,
    recordable: &RangeInclusive<NaiveDate>,
  ) -> OnDate<'_> {
    let other = self.on(date).filter(|_| original != Some(date));
    match other {
      _ if !recordable.contains(&date) => OnDate::OutOfRange(other),
      None => OnDate::Free,
      Some(change) if original.is_none() => OnDate::Adds(change),
      Some(change) => OnDate::Taken(change),
    }
  }

  pub fn after_delete(&self, date: NaiveDate) -> AfterDelete {
    match self.periods.as_slice() {
      [.., before, current] if current.period.change_date() == Some(date) => {
        let baseline = before.baseline;
        AfterDelete::EarlierBaseline(
          baseline.map(|b| (b.window_start_date, b.window_end_date)),
        )
      }
      _ => AfterDelete::SameBaseline,
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use hardviz_persistence::{
    baseline_period::BaselinePeriod,
    cooling_baseline::EstablishedBaseline,
    hardware_change::{HardwareChangePart, HardwareChangeParts},
  };

  fn day(text: &str) -> NaiveDate {
    text.parse().unwrap()
  }

  fn change(date: &str) -> HardwareChange {
    let parts = HardwareChangeParts::new([HardwareChangePart::Cooler]).unwrap();
    HardwareChange::new(day(date), parts, None)
  }

  fn changes() -> HardwareChanges {
    let baseline = |start: &str, end: &str| EstablishedBaseline {
      idle_temperature_avg: 40.,
      window_start_date: day(start),
      window_end_date: day(end),
      sample_minutes: 1_000,
    };
    HardwareChanges {
      list: vec![
        change("2024-01-05"),
        change("2026-05-10"),
        change("2026-10-24"),
      ],
      periods: vec![
        PeriodBaseline {
          period: BaselinePeriod::FromHistoryStart,
          baseline: None,
        },
        PeriodBaseline {
          period: BaselinePeriod::AfterChange(day("2026-05-10")),
          baseline: Some(baseline("2026-05-11", "2026-05-17")),
        },
        PeriodBaseline {
          period: BaselinePeriod::AfterChange(day("2026-10-24")),
          baseline: Some(baseline("2026-10-25", "2026-10-31")),
        },
      ],
    }
  }

  #[test]
  fn a_date_says_what_would_happen_to_the_change_on_it() {
    let changes = changes();
    let recordable = day("2025-12-01")..=day("2026-12-30");
    let check = |date, original| changes.check_within(day(date), original, &recordable);
    let taken = &changes.list[1];
    assert_eq!(check("2026-06-01", None), OnDate::Free);
    assert_eq!(check("2026-05-10", None), OnDate::Adds(taken));
    assert_eq!(
      check("2026-05-10", Some(day("2026-10-24"))),
      OnDate::Taken(taken)
    );
    assert_eq!(check("2026-05-10", Some(day("2026-05-10"))), OnDate::Free);
    assert_eq!(check("2026-12-31", None), OnDate::OutOfRange(None));
    // Too old to be recorded, but it can be opened.
    let old = Some(&changes.list[0]);
    assert_eq!(check("2024-01-05", None), OnDate::OutOfRange(old));
    let own = Some(day("2024-01-05"));
    assert_eq!(check("2024-01-05", own), OnDate::OutOfRange(None));
  }

  #[test]
  fn deleting_the_last_change_brings_the_baseline_before_it_back() {
    let mut changes = changes();
    let before = (day("2026-05-11"), day("2026-05-17"));
    assert_eq!(
      changes.after_delete(day("2026-10-24")),
      AfterDelete::EarlierBaseline(Some(before))
    );
    assert_eq!(
      changes.after_delete(day("2026-05-10")),
      AfterDelete::SameBaseline
    );
    changes.periods.pop();
    assert_eq!(
      changes.after_delete(day("2026-05-10")),
      AfterDelete::EarlierBaseline(None)
    );
  }
}
