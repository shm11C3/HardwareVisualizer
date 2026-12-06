//! Hardware Change records for Cooling Insight (#2543, slice 1).
//!
//! A Hardware Change is the user's own record that they changed parts of
//! this machine on a local date: one or more [`HardwareChangePart`]s and an
//! optional note. Cooling Insight marks each one on its timeline.
//!
//! The rules every write follows are decided here, not in the App or the
//! frontend:
//!
//! - A record has at least one part. A rebuild is one record with every
//!   changed part, not a separate "whole PC" kind.
//! - At most one record per local date, so a date carries at most one change
//!   boundary. Recording on a date that already has a record adds the parts
//!   to that record ([`HardwareChangeParts::union`]); an edit that moves a
//!   record onto another record's date is rejected
//!   ([`HardwareChangeRejection::DateTaken`]) rather than merged, because
//!   merging would delete a record the user did not ask to delete (DP-06).
//! - The date lies between the oldest day the cooling daily rollup keeps
//!   ([`COOLING_DAILY_SUMMARY_RETENTION_DAYS`]) and today.
//!
//! The records are user-entered facts about the machine, so nothing expires
//! them and they are not Application Preferences. They are native-only
//! (ADR 0030): while SQLite is authoritative every call answers
//! [`NativeOnly::NeedsNativeDatabase`].

use std::collections::BTreeSet;
use std::ops::RangeInclusive;

use chrono::{Local, NaiveDate};

use crate::cooling_rollup::COOLING_DAILY_SUMMARY_RETENTION_DAYS;
use crate::database::dispatch::{self, DispatchError, NativeOnly};

/// A part of the machine a Hardware Change can name.
///
/// Declared in display order; [`HardwareChangeParts`] keeps that order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum HardwareChangePart {
  Cpu,
  Motherboard,
  Cooler,
  ThermalPaste,
  Fan,
  Case,
  Other,
}

impl HardwareChangePart {
  /// Every part, in display order.
  pub const ALL: [Self; 7] = [
    Self::Cpu,
    Self::Motherboard,
    Self::Cooler,
    Self::ThermalPaste,
    Self::Fan,
    Self::Case,
    Self::Other,
  ];

  /// The stored spelling. Stable: it is written into the native database.
  pub const fn key(self) -> &'static str {
    match self {
      Self::Cpu => "cpu",
      Self::Motherboard => "motherboard",
      Self::Cooler => "cooler",
      Self::ThermalPaste => "thermal_paste",
      Self::Fan => "fan",
      Self::Case => "case",
      Self::Other => "other",
    }
  }

  /// The part a stored key names, or `None` for a key this build does not
  /// know.
  pub fn from_key(key: &str) -> Option<Self> {
    Self::ALL.into_iter().find(|part| part.key() == key)
  }
}

/// The parts of one Hardware Change: a non-empty set, so a record can never
/// name no part and never names one part twice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HardwareChangeParts(BTreeSet<HardwareChangePart>);

impl HardwareChangeParts {
  /// The set of `parts`, or `None` when it is empty.
  pub fn new(parts: impl IntoIterator<Item = HardwareChangePart>) -> Option<Self> {
    let parts: BTreeSet<_> = parts.into_iter().collect();
    (!parts.is_empty()).then_some(Self(parts))
  }

  /// The parts of a record that gained `other`'s parts on the same date.
  pub fn union(&self, other: &Self) -> Self {
    Self(self.0.union(&other.0).copied().collect())
  }

  /// The parts in display order.
  pub fn iter(&self) -> impl Iterator<Item = HardwareChangePart> + '_ {
    self.0.iter().copied()
  }
}

/// One Hardware Change as it is stored and read back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HardwareChange {
  /// The local date of the change.
  pub date: NaiveDate,
  pub parts: HardwareChangeParts,
  /// The user's note, trimmed; `None` when they wrote none.
  pub note: Option<String>,
}

impl HardwareChange {
  /// A change with `note` trimmed, and dropped when nothing is left of it,
  /// so a blank note is stored as no note.
  pub fn new(date: NaiveDate, parts: HardwareChangeParts, note: Option<String>) -> Self {
    let note = note
      .map(|note| note.trim().to_owned())
      .filter(|note| !note.is_empty());
    Self { date, parts, note }
  }
}

/// Why a Hardware Change write was refused. Each is a rule the user can act
/// on, so the App passes it to the frontend as its own answer rather than as
/// an error message.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum HardwareChangeRejection {
  /// The date is before the oldest day the cooling daily rollup keeps, or
  /// after today.
  #[error("the date is outside the range a Hardware Change can be recorded for")]
  DateOutOfRange,
  /// An edit would move the record onto a date that already has one.
  #[error("another Hardware Change is already recorded on that date")]
  DateTaken,
  /// The record being edited or deleted does not exist (any more).
  #[error("no Hardware Change is recorded on that date")]
  NotFound,
}

/// A Hardware Change write that did not happen.
#[derive(Debug, thiserror::Error)]
pub enum HardwareChangeWriteError {
  #[error(transparent)]
  Rejected(#[from] HardwareChangeRejection),
  /// The conversion lifecycle closed the write gate.
  #[error(
    "the database is unavailable for writing right now (a conversion is in progress)"
  )]
  WritesPaused,
  #[error(transparent)]
  Dispatch(#[from] DispatchError),
}

/// What a write did: [`HardwareChangeWrite::Saved`] on success, or the rule
/// that refused it. Returned from the native engine inside the write
/// transaction, so a check and the write it guards see the same rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HardwareChangeWrite {
  Saved,
  Rejected(HardwareChangeRejection),
}

/// The local dates a Hardware Change can be recorded for on `today`: from
/// the oldest day the cooling daily rollup keeps to today. A record outside
/// this range could never be shown against any cooling data.
pub fn recordable_dates(today: NaiveDate) -> RangeInclusive<NaiveDate> {
  let earliest = today
    .checked_sub_days(chrono::Days::new(u64::from(
      COOLING_DAILY_SUMMARY_RETENTION_DAYS,
    )))
    .unwrap_or(NaiveDate::MIN);
  earliest..=today
}

/// [`recordable_dates`] for the current local date.
pub fn current_recordable_dates() -> RangeInclusive<NaiveDate> {
  recordable_dates(today())
}

fn check_date(date: NaiveDate, today: NaiveDate) -> Result<(), HardwareChangeRejection> {
  if recordable_dates(today).contains(&date) {
    Ok(())
  } else {
    Err(HardwareChangeRejection::DateOutOfRange)
  }
}

fn today() -> NaiveDate {
  Local::now().date_naive()
}

/// Every Hardware Change, oldest first.
pub async fn list() -> Result<NativeOnly<Vec<HardwareChange>>, DispatchError> {
  dispatch::hardware_change::list().await
}

/// Record `change`. On a date that already has a record, the parts are added
/// to that record and the note replaces its note: the caller shows the
/// existing record before saving, so the note it sends is the one the user
/// kept.
pub async fn record(
  change: HardwareChange,
) -> Result<NativeOnly<()>, HardwareChangeWriteError> {
  check_date(change.date, today())?;
  write(dispatch::hardware_change::record(change)).await
}

/// Replace the record on `original_date` with `change`, which may move it to
/// another date that has no record.
pub async fn update(
  original_date: NaiveDate,
  change: HardwareChange,
) -> Result<NativeOnly<()>, HardwareChangeWriteError> {
  check_date(change.date, today())?;
  write(dispatch::hardware_change::update(original_date, change)).await
}

/// Delete the record on `date`.
pub async fn delete(date: NaiveDate) -> Result<NativeOnly<()>, HardwareChangeWriteError> {
  write(dispatch::hardware_change::delete(date)).await
}

/// Run one guarded write. The permit is held across the write, as the
/// Storage Health writes do, because these writes come from the user at any
/// time rather than from a producer the conversion pauses.
async fn write(
  operation: impl Future<Output = Result<NativeOnly<HardwareChangeWrite>, DispatchError>>,
) -> Result<NativeOnly<()>, HardwareChangeWriteError> {
  let Some(_permit) = dispatch::acquire_write_permit().await else {
    return Err(HardwareChangeWriteError::WritesPaused);
  };
  match operation.await? {
    NativeOnly::NeedsNativeDatabase => Ok(NativeOnly::NeedsNativeDatabase),
    NativeOnly::Available(HardwareChangeWrite::Saved) => Ok(NativeOnly::Available(())),
    NativeOnly::Available(HardwareChangeWrite::Rejected(rejection)) => {
      Err(rejection.into())
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use HardwareChangePart::*;

  fn day(text: &str) -> NaiveDate {
    text.parse().unwrap()
  }

  #[test]
  fn a_record_has_at_least_one_part() {
    assert_eq!(HardwareChangeParts::new([]), None);
    assert!(HardwareChangeParts::new([Cooler]).is_some());
  }

  #[test]
  fn parts_are_a_set_in_display_order() {
    let parts = HardwareChangeParts::new([Fan, Cpu, Fan, ThermalPaste]).unwrap();

    assert_eq!(
      parts.iter().collect::<Vec<_>>(),
      vec![Cpu, ThermalPaste, Fan]
    );
  }

  #[test]
  fn recording_on_a_taken_date_adds_the_parts() {
    let existing = HardwareChangeParts::new([Cooler]).unwrap();
    let added = HardwareChangeParts::new([Fan, Cooler]).unwrap();

    assert_eq!(
      existing.union(&added).iter().collect::<Vec<_>>(),
      vec![Cooler, Fan]
    );
  }

  #[test]
  fn every_part_round_trips_through_its_stored_key() {
    for part in HardwareChangePart::ALL {
      assert_eq!(HardwareChangePart::from_key(part.key()), Some(part));
    }
    assert_eq!(HardwareChangePart::from_key("gpu"), None);
  }

  #[test]
  fn a_blank_note_is_no_note() {
    let parts = HardwareChangeParts::new([Case]).unwrap();
    let date = day("2026-10-24");

    assert_eq!(
      HardwareChange::new(date, parts.clone(), Some("  ".to_owned())).note,
      None
    );
    assert_eq!(
      HardwareChange::new(date, parts, Some(" new case \n".to_owned())).note,
      Some("new case".to_owned())
    );
  }

  #[test]
  fn dates_run_from_the_oldest_kept_cooling_day_to_today() {
    let today = day("2026-12-06");
    let dates = recordable_dates(today);

    assert_eq!(*dates.end(), today);
    assert_eq!(
      (*dates.end() - *dates.start()).num_days(),
      i64::from(COOLING_DAILY_SUMMARY_RETENTION_DAYS)
    );
    assert_eq!(check_date(today, today), Ok(()));
    assert_eq!(check_date(*dates.start(), today), Ok(()));
    assert_eq!(
      check_date(today.succ_opt().unwrap(), today),
      Err(HardwareChangeRejection::DateOutOfRange)
    );
    assert_eq!(
      check_date(dates.start().pred_opt().unwrap(), today),
      Err(HardwareChangeRejection::DateOutOfRange)
    );
  }

  /// Nothing in this crate's unit tests selects a native database through
  /// the process-wide boundary, so SQLite answers and every call reports that
  /// it needs the native database - after the date rule, which needs no
  /// database.
  #[tokio::test]
  async fn while_sqlite_answers_records_need_the_native_database() {
    // The writes take a permit, so a parallel test that closes the
    // process-wide write gate would answer `WritesPaused` instead.
    #[cfg(feature = "duckdb-archive")]
    let _guard = dispatch::test_support::lock_write_gate().await;
    let change =
      HardwareChange::new(today(), HardwareChangeParts::new([Cooler]).unwrap(), None);

    assert_eq!(list().await.unwrap(), NativeOnly::NeedsNativeDatabase);
    assert!(matches!(
      record(change.clone()).await,
      Ok(NativeOnly::NeedsNativeDatabase)
    ));
    assert!(matches!(
      update(today(), change.clone()).await,
      Ok(NativeOnly::NeedsNativeDatabase)
    ));
    assert!(matches!(
      delete(today()).await,
      Ok(NativeOnly::NeedsNativeDatabase)
    ));
    assert!(matches!(
      record(HardwareChange {
        date: today().succ_opt().unwrap(),
        ..change
      })
      .await,
      Err(HardwareChangeWriteError::Rejected(
        HardwareChangeRejection::DateOutOfRange
      ))
    ));
  }
}
