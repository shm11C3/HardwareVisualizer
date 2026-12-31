//! Hardware Change records (#2543), native-only (ADR 0030).
//!
//! `hardware_changes` keeps one row per local date: the parts the user
//! changed that day, as their stored keys sorted in display order and joined
//! with commas, the user's note and, if known, the local time as `HH:MM`. The
//! rules are documented on [`crate::hardware_change`]; the checks that depend on
//! the stored rows run here, inside the write transaction, so a check and the
//! write it guards see the same rows.
//!
//! The table has no SQLite counterpart: while SQLite is authoritative the
//! dispatch boundary answers
//! [`crate::database::dispatch::NativeOnly::NeedsNativeDatabase`] instead of
//! reaching these functions.

use chrono::{NaiveDate, NaiveTime};
use duckdb::{OptionalExt, params};

use super::NativeDatabaseError;
use super::archive_sql::date_key;
use super::cooling_period_baseline;
use super::runtime::{NativeCancellation, NativeDatabase, NativeTransactionContext};
use crate::hardware_change::{
  HardwareChange, HardwareChangePart, HardwareChangeParts, HardwareChangeRejection,
  HardwareChangeWrite,
};

/// The stored spelling of a record's parts.
fn parts_text(parts: &HardwareChangeParts) -> String {
  parts
    .iter()
    .map(HardwareChangePart::key)
    .collect::<Vec<_>>()
    .join(",")
}

/// The parts a stored value names, or `None` when it names no part or a part
/// this build does not know.
fn parse_parts(text: &str) -> Option<HardwareChangeParts> {
  text
    .split(',')
    .map(HardwareChangePart::from_key)
    .collect::<Option<Vec<_>>>()
    .and_then(HardwareChangeParts::new)
}

fn decode_error(what: &str) -> NativeDatabaseError {
  NativeDatabaseError::duckdb(
    "decode a hardware change row",
    duckdb::Error::FromSqlConversionFailure(
      0,
      duckdb::types::Type::Text,
      format!("unreadable hardware change {what}").into(),
    ),
  )
}

const TIME_FORMAT: &str = "%H:%M";

pub(super) fn time_text(time: Option<NaiveTime>) -> Option<String> {
  time.map(|time| time.format(TIME_FORMAT).to_string())
}

/// A stored row as `(date, time, parts, note)` text.
type StoredRow = (String, Option<String>, String, Option<String>);

fn stored_row(row: &duckdb::Row<'_>) -> duckdb::Result<StoredRow> {
  Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
}

fn decode(row: StoredRow) -> Result<HardwareChange, NativeDatabaseError> {
  let (date, time, parts, note) = row;
  let date = date
    .parse::<NaiveDate>()
    .map_err(|_| decode_error("date"))?;
  let time = time
    .map(|time| NaiveTime::parse_from_str(&time, TIME_FORMAT))
    .transpose()
    .map_err(|_| decode_error("time"))?;
  let parts = parse_parts(&parts).ok_or_else(|| decode_error("parts"))?;
  Ok(HardwareChange {
    date,
    time,
    parts,
    note,
  })
}

/// Every record, oldest first.
pub async fn list(
  database: &NativeDatabase,
  cancellation: NativeCancellation,
) -> Result<Vec<HardwareChange>, NativeDatabaseError> {
  let rows = database
    .request_read(cancellation, |context| {
      context.with_transaction(|transaction| {
        transaction.check_cancelled()?;
        let mut statement = transaction
          .connection()
          .prepare("SELECT date, time, parts, note FROM hardware_changes ORDER BY date")
          .map_err(|error| {
            NativeDatabaseError::duckdb("prepare the hardware change query", error)
          })?;
        statement
          .query_map([], stored_row)
          .map_err(|error| {
            NativeDatabaseError::duckdb("run the hardware change query", error)
          })?
          .collect::<Result<Vec<StoredRow>, _>>()
          .map_err(|error| {
            NativeDatabaseError::duckdb("read a hardware change row", error)
          })
      })
    })
    .await?;
  rows.into_iter().map(decode).collect()
}

/// The record stored on `date`, if any.
fn stored(
  transaction: &NativeTransactionContext<'_, '_>,
  date: &str,
) -> Result<Option<HardwareChange>, NativeDatabaseError> {
  transaction.check_cancelled()?;
  transaction
    .connection()
    .query_row(
      "SELECT date, time, parts, note FROM hardware_changes WHERE date = ?",
      params![date],
      stored_row,
    )
    .optional()
    .map_err(|error| NativeDatabaseError::duckdb("read a hardware change", error))?
    .map(decode)
    .transpose()
}

fn insert(
  transaction: &NativeTransactionContext<'_, '_>,
  change: &HardwareChange,
) -> Result<(), NativeDatabaseError> {
  transaction.check_cancelled()?;
  transaction
    .connection()
    .execute(
      "INSERT INTO hardware_changes (date, time, parts, note) VALUES (?, ?, ?, ?)",
      params![
        date_key(change.date),
        time_text(change.time),
        parts_text(&change.parts),
        change.note.as_deref()
      ],
    )
    .map_err(|error| NativeDatabaseError::duckdb("insert a hardware change", error))?;
  Ok(())
}

/// Whether `date` has the latest record, which starts the current period.
fn is_latest(
  transaction: &NativeTransactionContext<'_, '_>,
  date: &str,
) -> Result<bool, NativeDatabaseError> {
  transaction.check_cancelled()?;
  transaction
    .connection()
    .query_row(
      "SELECT NOT EXISTS (SELECT 1 FROM hardware_changes WHERE date > ?)",
      params![date],
      |row| row.get(0),
    )
    .map_err(|error| NativeDatabaseError::duckdb("find a later hardware change", error))
}

/// Writes `change` over `existing`, the record on the same date. Another time
/// moves minutes of that day into or out of the period the change starts, so
/// that period's baselines are derived again. Only the current period derives
/// any, so an earlier one keeps those it pinned.
fn replace_content(
  transaction: &NativeTransactionContext<'_, '_>,
  existing: &HardwareChange,
  change: &HardwareChange,
) -> Result<(), NativeDatabaseError> {
  let date = date_key(change.date);
  if existing.time != change.time && is_latest(transaction, &date)? {
    cooling_period_baseline::delete_for_change(transaction, &date)?;
  }
  transaction.check_cancelled()?;
  transaction
    .connection()
    .execute(
      "UPDATE hardware_changes SET time = ?, parts = ?, note = ? WHERE date = ?",
      params![
        time_text(change.time),
        parts_text(&change.parts),
        change.note.as_deref(),
        date
      ],
    )
    .map_err(|error| NativeDatabaseError::duckdb("update a hardware change", error))?;
  Ok(())
}

fn delete_row(
  transaction: &NativeTransactionContext<'_, '_>,
  date: &str,
) -> Result<(), NativeDatabaseError> {
  transaction.check_cancelled()?;
  transaction
    .connection()
    .execute("DELETE FROM hardware_changes WHERE date = ?", params![date])
    .map_err(|error| NativeDatabaseError::duckdb("delete a hardware change", error))?;
  Ok(())
}

/// Record `change`. On a date that already has a record, its parts are added
/// to that record's and its time and note replace that record's.
pub async fn record(
  database: &NativeDatabase,
  cancellation: NativeCancellation,
  change: HardwareChange,
) -> Result<HardwareChangeWrite, NativeDatabaseError> {
  database
    .request_write(cancellation, move |context| {
      context.with_transaction(|transaction| {
        match stored(transaction, &date_key(change.date))? {
          Some(existing) => replace_content(
            transaction,
            &existing,
            &HardwareChange {
              parts: existing.parts.union(&change.parts),
              ..change
            },
          )?,
          None => insert(transaction, &change)?,
        }
        Ok(HardwareChangeWrite::Saved)
      })
    })
    .await
}

/// Replace the record on `original_date` with `change`.
///
/// Rejected with [`HardwareChangeRejection::NotFound`] when there is no
/// record on `original_date`, and with [`HardwareChangeRejection::DateTaken`]
/// when `change` moves it onto a date that already has a record.
pub async fn update(
  database: &NativeDatabase,
  cancellation: NativeCancellation,
  original_date: NaiveDate,
  change: HardwareChange,
) -> Result<HardwareChangeWrite, NativeDatabaseError> {
  database
    .request_write(cancellation, move |context| {
      context.with_transaction(|transaction| {
        let original = date_key(original_date);
        let Some(existing) = stored(transaction, &original)? else {
          return Ok(HardwareChangeWrite::Rejected(
            HardwareChangeRejection::NotFound,
          ));
        };
        if change.date == original_date {
          replace_content(transaction, &existing, &change)?;
        } else {
          if stored(transaction, &date_key(change.date))?.is_some() {
            return Ok(HardwareChangeWrite::Rejected(
              HardwareChangeRejection::DateTaken,
            ));
          }
          // The date is the key, so a move is a delete and an insert. The
          // period the change starts moves with it, so its pinned baselines
          // are derived again from the days after the new date (#2544).
          delete_row(transaction, &original)?;
          cooling_period_baseline::delete_for_change(transaction, &original)?;
          insert(transaction, &change)?;
        }
        Ok(HardwareChangeWrite::Saved)
      })
    })
    .await
}

/// Delete the record on `date`, or reject with
/// [`HardwareChangeRejection::NotFound`] when there is none.
pub async fn delete(
  database: &NativeDatabase,
  cancellation: NativeCancellation,
  date: NaiveDate,
) -> Result<HardwareChangeWrite, NativeDatabaseError> {
  database
    .request_write(cancellation, move |context| {
      context.with_transaction(|transaction| {
        let date = date_key(date);
        if stored(transaction, &date)?.is_none() {
          return Ok(HardwareChangeWrite::Rejected(
            HardwareChangeRejection::NotFound,
          ));
        }
        delete_row(transaction, &date)?;
        // The period this change started ends with it: the period before
        // takes over the present with its own pinned baselines (#2544).
        cooling_period_baseline::delete_for_change(transaction, &date)?;
        Ok(HardwareChangeWrite::Saved)
      })
    })
    .await
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::database::native_database::{
    AuthorityPaths, NativeDatabaseOptions, NativeSchemaDefinition,
    create_empty_native_database,
  };
  use HardwareChangePart::*;

  /// The columns of the schema's version 5 and 11 steps, and the period baseline
  /// tables of its version 7 step that the writes keep in step. The
  /// production DDL itself is written through dispatch in
  /// `tests/duckdb_dispatch.rs`.
  const SQL: &str = "
CREATE TABLE hardware_changes (
  date VARCHAR PRIMARY KEY,
  parts VARCHAR NOT NULL CHECK (parts <> ''),
  note VARCHAR,
  time VARCHAR
);
CREATE TABLE cooling_period_baseline (
  change_date VARCHAR PRIMARY KEY,
  window_start_date VARCHAR NOT NULL,
  window_end_date VARCHAR NOT NULL,
  idle_temperature_avg DOUBLE NOT NULL,
  sample_minutes BIGINT NOT NULL,
  established_at VARCHAR NOT NULL
);
CREATE TABLE cooling_period_delta_baseline (
  change_date VARCHAR PRIMARY KEY,
  source VARCHAR NOT NULL,
  window_start_date VARCHAR NOT NULL,
  window_end_date VARCHAR NOT NULL,
  delta_temperature_avg DOUBLE NOT NULL,
  sample_minutes BIGINT NOT NULL,
  established_at VARCHAR NOT NULL
);";

  fn schema() -> NativeSchemaDefinition {
    NativeSchemaDefinition {
      version: 1,
      sql: SQL,
      tables: &[],
      native_only_tables: &[
        "hardware_changes",
        "cooling_period_baseline",
        "cooling_period_delta_baseline",
      ],
      timestamp_columns: &[],
      identities: &[],
      upgrades: &[],
    }
  }

  async fn database(directory: &std::path::Path) -> NativeDatabase {
    let paths =
      AuthorityPaths::in_directory(directory, "hv-database.db", "hv-database.duckdb");
    create_empty_native_database(paths.clone(), schema())
      .await
      .unwrap();
    NativeDatabase::open(&paths.native_database, NativeDatabaseOptions::new(1))
      .await
      .unwrap()
  }

  fn change(
    date: &str,
    parts: &[HardwareChangePart],
    note: Option<&str>,
  ) -> HardwareChange {
    HardwareChange::new(
      date.parse().unwrap(),
      HardwareChangeParts::new(parts.iter().copied()).unwrap(),
      note.map(str::to_owned),
    )
  }

  async fn all(database: &NativeDatabase) -> Vec<HardwareChange> {
    list(database, NativeCancellation::new()).await.unwrap()
  }

  async fn record_one(database: &NativeDatabase, change: HardwareChange) {
    assert_eq!(
      record(database, NativeCancellation::new(), change)
        .await
        .unwrap(),
      HardwareChangeWrite::Saved
    );
  }

  #[tokio::test]
  async fn records_read_back_oldest_first() {
    let directory = tempfile::tempdir().unwrap();
    let database = database(directory.path()).await;

    record_one(&database, change("2026-11-20", &[Fan], None)).await;
    record_one(
      &database,
      change("2026-10-24", &[Cooler, ThermalPaste], Some("new AIO")),
    )
    .await;

    assert_eq!(
      all(&database).await,
      vec![
        change("2026-10-24", &[Cooler, ThermalPaste], Some("new AIO")),
        change("2026-11-20", &[Fan], None),
      ]
    );
    database.close().await.unwrap();
  }

  #[tokio::test]
  async fn recording_on_a_taken_date_adds_the_parts_and_replaces_the_note() {
    let directory = tempfile::tempdir().unwrap();
    let database = database(directory.path()).await;

    record_one(&database, change("2026-10-24", &[Cooler], Some("AIO"))).await;
    record_one(
      &database,
      change("2026-10-24", &[Fan, Cooler], Some("AIO and fans")),
    )
    .await;

    assert_eq!(
      all(&database).await,
      vec![change("2026-10-24", &[Cooler, Fan], Some("AIO and fans"))]
    );
    database.close().await.unwrap();
  }

  #[tokio::test]
  async fn an_edit_on_the_same_date_replaces_parts_and_note() {
    let directory = tempfile::tempdir().unwrap();
    let database = database(directory.path()).await;
    record_one(&database, change("2026-10-24", &[Cooler, Fan], Some("AIO"))).await;

    let write = update(
      &database,
      NativeCancellation::new(),
      "2026-10-24".parse().unwrap(),
      change("2026-10-24", &[Cooler], None),
    )
    .await
    .unwrap();

    assert_eq!(write, HardwareChangeWrite::Saved);
    assert_eq!(
      all(&database).await,
      vec![change("2026-10-24", &[Cooler], None)]
    );
    database.close().await.unwrap();
  }

  #[tokio::test]
  async fn an_edit_moves_a_record_to_a_free_date() {
    let directory = tempfile::tempdir().unwrap();
    let database = database(directory.path()).await;
    record_one(&database, change("2026-10-24", &[Cooler], None)).await;

    let write = update(
      &database,
      NativeCancellation::new(),
      "2026-10-24".parse().unwrap(),
      change("2026-10-23", &[Cooler], Some("it was Friday")),
    )
    .await
    .unwrap();

    assert_eq!(write, HardwareChangeWrite::Saved);
    assert_eq!(
      all(&database).await,
      vec![change("2026-10-23", &[Cooler], Some("it was Friday"))]
    );
    database.close().await.unwrap();
  }

  #[tokio::test]
  async fn an_edit_onto_another_records_date_is_rejected_and_changes_nothing() {
    let directory = tempfile::tempdir().unwrap();
    let database = database(directory.path()).await;
    record_one(&database, change("2026-10-24", &[Cooler], None)).await;
    record_one(&database, change("2026-11-20", &[Fan], None)).await;

    let write = update(
      &database,
      NativeCancellation::new(),
      "2026-11-20".parse().unwrap(),
      change("2026-10-24", &[Fan], None),
    )
    .await
    .unwrap();

    assert_eq!(
      write,
      HardwareChangeWrite::Rejected(HardwareChangeRejection::DateTaken)
    );
    assert_eq!(
      all(&database).await,
      vec![
        change("2026-10-24", &[Cooler], None),
        change("2026-11-20", &[Fan], None),
      ]
    );
    database.close().await.unwrap();
  }

  #[tokio::test]
  async fn editing_or_deleting_a_missing_record_is_rejected() {
    let directory = tempfile::tempdir().unwrap();
    let database = database(directory.path()).await;

    let edited = update(
      &database,
      NativeCancellation::new(),
      "2026-10-24".parse().unwrap(),
      change("2026-10-24", &[Cooler], None),
    )
    .await
    .unwrap();
    let deleted = delete(
      &database,
      NativeCancellation::new(),
      "2026-10-24".parse().unwrap(),
    )
    .await
    .unwrap();

    assert_eq!(
      edited,
      HardwareChangeWrite::Rejected(HardwareChangeRejection::NotFound)
    );
    assert_eq!(
      deleted,
      HardwareChangeWrite::Rejected(HardwareChangeRejection::NotFound)
    );
    assert!(all(&database).await.is_empty());
    database.close().await.unwrap();
  }

  #[tokio::test]
  async fn delete_removes_only_that_dates_record() {
    let directory = tempfile::tempdir().unwrap();
    let database = database(directory.path()).await;
    record_one(&database, change("2026-10-24", &[Cooler], None)).await;
    record_one(&database, change("2026-11-20", &[Fan], None)).await;

    let write = delete(
      &database,
      NativeCancellation::new(),
      "2026-10-24".parse().unwrap(),
    )
    .await
    .unwrap();

    assert_eq!(write, HardwareChangeWrite::Saved);
    assert_eq!(
      all(&database).await,
      vec![change("2026-11-20", &[Fan], None)]
    );
    database.close().await.unwrap();
  }

  fn day(text: &str) -> NaiveDate {
    text.parse().unwrap()
  }

  /// Pin both baselines of the period after the change on `change_date`.
  async fn pin_period(database: &NativeDatabase, change_date: &str) {
    pin_period_at(database, change_date, None).await;
  }

  /// [`pin_period`] with baselines derived while the change had `time`.
  async fn pin_period_at(
    database: &NativeDatabase,
    change_date: &str,
    time: Option<NaiveTime>,
  ) {
    let start = day(change_date).succ_opt().unwrap();
    let end = start + chrono::Duration::days(6);
    cooling_period_baseline::insert_established_baseline(
      database,
      NativeCancellation::new(),
      day(change_date),
      time,
      &crate::cooling_baseline::EstablishedBaseline {
        idle_temperature_avg: 38.0,
        window_start_date: start,
        window_end_date: end,
        sample_minutes: 420,
      },
      chrono::Utc::now(),
    )
    .await
    .unwrap();
    cooling_period_baseline::insert_established_delta_baseline(
      database,
      NativeCancellation::new(),
      day(change_date),
      time,
      &crate::cooling_delta_baseline::EstablishedDeltaBaseline {
        source: "Room sensor".to_owned(),
        delta_temperature_avg: 14.0,
        window_start_date: start,
        window_end_date: end,
        sample_minutes: 420,
      },
      chrono::Utc::now(),
    )
    .await
    .unwrap();
  }

  /// Whether the period after the change on `change_date` has each pinned
  /// baseline, as `(cooling, thermal delta)`.
  async fn pinned(database: &NativeDatabase, change_date: &str) -> (bool, bool) {
    (
      cooling_period_baseline::select_established_baseline(
        database,
        NativeCancellation::new(),
        day(change_date),
      )
      .await
      .unwrap()
      .is_some(),
      cooling_period_baseline::select_established_delta_baseline(
        database,
        NativeCancellation::new(),
        day(change_date),
      )
      .await
      .unwrap()
      .is_some(),
    )
  }

  #[tokio::test]
  async fn a_period_baseline_is_pinned_once() {
    let directory = tempfile::tempdir().unwrap();
    let database = database(directory.path()).await;
    record_one(&database, change("2026-10-24", &[Cooler], None)).await;
    pin_period(&database, "2026-10-24").await;

    // A second pin for the same period changes nothing.
    cooling_period_baseline::insert_established_baseline(
      &database,
      NativeCancellation::new(),
      day("2026-10-24"),
      None,
      &crate::cooling_baseline::EstablishedBaseline {
        idle_temperature_avg: 99.0,
        window_start_date: day("2026-11-01"),
        window_end_date: day("2026-11-07"),
        sample_minutes: 999,
      },
      chrono::Utc::now(),
    )
    .await
    .unwrap();

    let baseline = cooling_period_baseline::select_established_baseline(
      &database,
      NativeCancellation::new(),
      day("2026-10-24"),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(baseline.idle_temperature_avg, 38.0);
    assert_eq!(baseline.window_start_date, day("2026-10-25"));
    assert_eq!(
      cooling_period_baseline::select_pinned_windows(
        &database,
        NativeCancellation::new()
      )
      .await
      .unwrap(),
      crate::baseline_period::PinnedPeriodWindows {
        cooling: vec![(day("2026-10-25"), day("2026-10-31"))],
        thermal_delta: vec![(day("2026-10-25"), day("2026-10-31"))],
      }
    );
    database.close().await.unwrap();
  }

  #[tokio::test]
  async fn moving_a_change_drops_the_pins_of_the_period_it_started() {
    let directory = tempfile::tempdir().unwrap();
    let database = database(directory.path()).await;
    record_one(&database, change("2026-10-24", &[Cooler], None)).await;
    pin_period(&database, "2026-10-24").await;

    let write = update(
      &database,
      NativeCancellation::new(),
      day("2026-10-24"),
      change("2026-10-20", &[Cooler], None),
    )
    .await
    .unwrap();

    assert_eq!(write, HardwareChangeWrite::Saved);
    // The period now starts after 10/20 and derives its baselines again.
    assert_eq!(pinned(&database, "2026-10-24").await, (false, false));
    assert_eq!(pinned(&database, "2026-10-20").await, (false, false));
    database.close().await.unwrap();
  }

  #[tokio::test]
  async fn a_pin_for_a_change_that_has_moved_away_is_not_kept() {
    let directory = tempfile::tempdir().unwrap();
    let database = database(directory.path()).await;
    record_one(&database, change("2026-10-24", &[Cooler], None)).await;

    // A baseline derived for the period after 10/24 lands only after the
    // change moved to 10/20: that period no longer exists.
    update(
      &database,
      NativeCancellation::new(),
      day("2026-10-24"),
      change("2026-10-20", &[Cooler], None),
    )
    .await
    .unwrap();
    pin_period(&database, "2026-10-24").await;
    assert_eq!(pinned(&database, "2026-10-24").await, (false, false));

    // So recording a change on 10/24 again starts an unpinned period.
    record_one(&database, change("2026-10-24", &[Fan], None)).await;
    assert_eq!(pinned(&database, "2026-10-24").await, (false, false));
    database.close().await.unwrap();
  }

  #[tokio::test]
  async fn editing_a_change_in_place_keeps_its_periods_pins() {
    let directory = tempfile::tempdir().unwrap();
    let database = database(directory.path()).await;
    record_one(&database, change("2026-10-24", &[Cooler], None)).await;
    pin_period(&database, "2026-10-24").await;

    update(
      &database,
      NativeCancellation::new(),
      day("2026-10-24"),
      change("2026-10-24", &[Cooler, Fan], Some("and a fan")),
    )
    .await
    .unwrap();
    record_one(&database, change("2026-10-24", &[ThermalPaste], None)).await;

    // The boundary did not move, so the period keeps its baselines.
    assert_eq!(pinned(&database, "2026-10-24").await, (true, true));
    database.close().await.unwrap();
  }

  /// A read can derive a baseline while the user saves another time.
  #[tokio::test]
  async fn a_baseline_from_before_a_time_edit_is_not_pinned() {
    let directory = tempfile::tempdir().unwrap();
    let database = database(directory.path()).await;
    let noon = NaiveTime::from_hms_opt(12, 0, 0);
    let timed = change("2026-10-24", &[Cooler], None).at(noon);
    record_one(&database, timed).await;

    pin_period_at(&database, "2026-10-24", None).await;
    let evening = NaiveTime::from_hms_opt(18, 0, 0);
    pin_period_at(&database, "2026-10-24", evening).await;
    assert_eq!(pinned(&database, "2026-10-24").await, (false, false));

    pin_period_at(&database, "2026-10-24", noon).await;
    assert_eq!(pinned(&database, "2026-10-24").await, (true, true));
    database.close().await.unwrap();
  }

  #[tokio::test]
  async fn deleting_a_change_drops_only_the_pins_of_its_period() {
    let directory = tempfile::tempdir().unwrap();
    let database = database(directory.path()).await;
    record_one(&database, change("2026-09-02", &[Fan], None)).await;
    record_one(&database, change("2026-10-24", &[Cooler], None)).await;
    pin_period(&database, "2026-09-02").await;
    pin_period(&database, "2026-10-24").await;

    delete(&database, NativeCancellation::new(), day("2026-10-24"))
      .await
      .unwrap();

    // The period before keeps its pins and takes over the present.
    assert_eq!(pinned(&database, "2026-10-24").await, (false, false));
    assert_eq!(pinned(&database, "2026-09-02").await, (true, true));
    database.close().await.unwrap();
  }

  #[test]
  fn stored_parts_round_trip_and_unknown_keys_do_not_decode() {
    let parts = HardwareChangeParts::new(HardwareChangePart::ALL).unwrap();

    assert_eq!(parse_parts(&parts_text(&parts)), Some(parts));
    assert_eq!(parse_parts("cooler,gpu"), None);
    assert_eq!(parse_parts(""), None);
  }
}
