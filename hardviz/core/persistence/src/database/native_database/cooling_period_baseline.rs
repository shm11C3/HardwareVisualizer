//! The pinned baselines of the periods after Hardware Changes (#2544,
//! ADR 0034), native-only (ADR 0030).
//!
//! `cooling_period_baseline` and `cooling_period_delta_baseline` hold one
//! row per Hardware Change whose period has established that baseline, keyed
//! by the change's local date. They have the same columns and the same
//! write-once rule as the single-row `cooling_baseline` and
//! `cooling_delta_baseline`, which stay the baselines of the period before
//! the first change: a row is inserted once and never updated
//! (`ON CONFLICT DO NOTHING`). The Hardware Change writes remove a change's
//! rows in their own transaction when the change moves or is deleted
//! ([`delete_for_change`]), so a moved change re-derives its period and a
//! deleted one hands the present back to the period before it.

use chrono::{DateTime, NaiveDate, NaiveTime, Utc};
use duckdb::{OptionalExt, params};

use super::NativeDatabaseError;
use super::archive_sql::date_key;
use super::binding::required_real;
use super::hardware_change::time_text;
use super::process_stats::sqlite_timestamp_text;
use super::runtime::{NativeCancellation, NativeDatabase, NativeTransactionContext};
use super::stored_text;
use crate::baseline_period::PinnedPeriodWindows;
use crate::cooling_baseline::EstablishedBaseline;
use crate::cooling_delta_baseline::EstablishedDeltaBaseline;

const TABLE: &str = "cooling_period_baseline";
const DELTA_TABLE: &str = "cooling_period_delta_baseline";

/// The cooling baseline pinned for the period after the change on
/// `change_date`, if it has established.
pub async fn select_established_baseline(
  database: &NativeDatabase,
  cancellation: NativeCancellation,
  change_date: NaiveDate,
) -> Result<Option<EstablishedBaseline>, NativeDatabaseError> {
  let change_date = date_key(change_date);
  database
    .request_read(cancellation, move |context| {
      context.check_cancelled()?;
      let row: Option<(String, String, f64, i64)> = context
        .connection()
        .query_row(
          "SELECT window_start_date, window_end_date, idle_temperature_avg, sample_minutes
           FROM cooling_period_baseline
           WHERE change_date = ?",
          params![change_date.as_str()],
          |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .optional()
        .map_err(|error| {
          NativeDatabaseError::duckdb("read a period's pinned cooling baseline", error)
        })?;
      row
        .map(|(start, end, idle_temperature_avg, sample_minutes)| {
          Ok(EstablishedBaseline {
            idle_temperature_avg: idle_temperature_avg as f32,
            window_start_date: stored_text::date(TABLE, "window_start_date", &start)?,
            window_end_date: stored_text::date(TABLE, "window_end_date", &end)?,
            sample_minutes: stored_text::count(sample_minutes),
          })
        })
        .transpose()
    })
    .await
}

/// Pin `baseline` for the period after the change on `change_date`, unless
/// that period already has one. Nothing is pinned when no Hardware Change
/// holds `change_date` by the time the write runs: a move or delete that ran
/// after the baseline was derived has already ended that period, and a pin
/// left under its date would come back if a change were recorded there
/// again. Nor is it when the change no longer has `change_time`, the time the
/// baseline was derived with: the edit asked for another baseline.
pub async fn insert_established_baseline(
  database: &NativeDatabase,
  cancellation: NativeCancellation,
  change_date: NaiveDate,
  change_time: Option<NaiveTime>,
  baseline: &EstablishedBaseline,
  established_at: DateTime<Utc>,
) -> Result<(), NativeDatabaseError> {
  let change_date = date_key(change_date);
  let change_time = time_text(change_time);
  let window_start = date_key(baseline.window_start_date);
  let window_end = date_key(baseline.window_end_date);
  let idle_temperature_avg = required_real(
    TABLE,
    "idle_temperature_avg",
    f64::from(baseline.idle_temperature_avg),
  )?;
  let sample_minutes = i64::from(baseline.sample_minutes);
  let established_at = sqlite_timestamp_text(&established_at);
  database
    .request_write(cancellation, move |context| {
      context.with_transaction(|transaction| {
        transaction
          .connection()
          .execute(
            "INSERT INTO cooling_period_baseline
               (change_date, window_start_date, window_end_date, idle_temperature_avg, sample_minutes, established_at)
             SELECT ?, ?, ?, ?, ?, ?
             WHERE EXISTS (
               SELECT 1 FROM hardware_changes
               WHERE date = ? AND time IS NOT DISTINCT FROM ?
             )
             ON CONFLICT DO NOTHING",
            params![
              change_date.as_str(),
              window_start.as_str(),
              window_end.as_str(),
              idle_temperature_avg,
              sample_minutes,
              established_at.as_str(),
              change_date.as_str(),
              change_time
            ],
          )
          .map_err(|error| {
            NativeDatabaseError::duckdb("pin a period's cooling baseline", error)
          })?;
        Ok(())
      })
    })
    .await
}

/// The Thermal Delta Baseline pinned for the period after the change on
/// `change_date`, if it has established.
pub async fn select_established_delta_baseline(
  database: &NativeDatabase,
  cancellation: NativeCancellation,
  change_date: NaiveDate,
) -> Result<Option<EstablishedDeltaBaseline>, NativeDatabaseError> {
  let change_date = date_key(change_date);
  database
    .request_read(cancellation, move |context| {
      context.check_cancelled()?;
      let row: Option<(String, String, String, f64, i64)> = context
        .connection()
        .query_row(
          "SELECT source, window_start_date, window_end_date, delta_temperature_avg, sample_minutes
           FROM cooling_period_delta_baseline
           WHERE change_date = ?",
          params![change_date.as_str()],
          |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?))
          },
        )
        .optional()
        .map_err(|error| {
          NativeDatabaseError::duckdb("read a period's pinned ΔT cooling baseline", error)
        })?;
      row
        .map(|(source, start, end, delta_temperature_avg, sample_minutes)| {
          Ok(EstablishedDeltaBaseline {
            source,
            delta_temperature_avg: delta_temperature_avg as f32,
            window_start_date: stored_text::date(
              DELTA_TABLE,
              "window_start_date",
              &start,
            )?,
            window_end_date: stored_text::date(DELTA_TABLE, "window_end_date", &end)?,
            sample_minutes: stored_text::count(sample_minutes),
          })
        })
        .transpose()
    })
    .await
}

/// Pin `baseline` as the Thermal Delta Baseline of the period after the
/// change on `change_date`, unless that period already has one. As with the
/// cooling baseline, nothing is pinned once no Hardware Change holds
/// `change_date` and `change_time`.
pub async fn insert_established_delta_baseline(
  database: &NativeDatabase,
  cancellation: NativeCancellation,
  change_date: NaiveDate,
  change_time: Option<NaiveTime>,
  baseline: &EstablishedDeltaBaseline,
  established_at: DateTime<Utc>,
) -> Result<(), NativeDatabaseError> {
  let change_date = date_key(change_date);
  let source = baseline.source.clone();
  let change_time = time_text(change_time);
  let window_start = date_key(baseline.window_start_date);
  let window_end = date_key(baseline.window_end_date);
  let delta_temperature_avg = required_real(
    DELTA_TABLE,
    "delta_temperature_avg",
    f64::from(baseline.delta_temperature_avg),
  )?;
  let sample_minutes = i64::from(baseline.sample_minutes);
  let established_at = sqlite_timestamp_text(&established_at);
  database
    .request_write(cancellation, move |context| {
      context.with_transaction(|transaction| {
        transaction
          .connection()
          .execute(
            "INSERT INTO cooling_period_delta_baseline
               (change_date, source, window_start_date, window_end_date, delta_temperature_avg, sample_minutes, established_at)
             SELECT ?, ?, ?, ?, ?, ?, ?
             WHERE EXISTS (
               SELECT 1 FROM hardware_changes
               WHERE date = ? AND time IS NOT DISTINCT FROM ?
             )
             ON CONFLICT DO NOTHING",
            params![
              change_date.as_str(),
              source.as_str(),
              window_start.as_str(),
              window_end.as_str(),
              delta_temperature_avg,
              sample_minutes,
              established_at.as_str(),
              change_date.as_str(),
              change_time
            ],
          )
          .map_err(|error| {
            NativeDatabaseError::duckdb("pin a period's ΔT cooling baseline", error)
          })?;
        Ok(())
      })
    })
    .await
}

/// The collection windows of every period's pinned baselines, as
/// `(cooling, thermal delta)` date ranges. The retention cleanup keeps the
/// rollup rows inside them, as it does for the first period's pinned rows.
pub async fn select_pinned_windows(
  database: &NativeDatabase,
  cancellation: NativeCancellation,
) -> Result<PinnedPeriodWindows, NativeDatabaseError> {
  database
    .request_read(cancellation, move |context| {
      context.check_cancelled()?;
      let mut read = |table: &'static str| -> Result<Vec<(NaiveDate, NaiveDate)>, NativeDatabaseError> {
        let mut statement = context
          .connection()
          .prepare(&format!(
            "SELECT window_start_date, window_end_date FROM {table} ORDER BY change_date"
          ))
          .map_err(|error| {
            NativeDatabaseError::duckdb("prepare the period baseline window query", error)
          })?;
        let rows = statement
          .query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))
          .map_err(|error| {
            NativeDatabaseError::duckdb("run the period baseline window query", error)
          })?
          .collect::<Result<Vec<_>, _>>()
          .map_err(|error| {
            NativeDatabaseError::duckdb("read a period baseline window", error)
          })?;
        rows
          .into_iter()
          .map(|(start, end)| {
            Ok((
              stored_text::date(table, "window_start_date", &start)?,
              stored_text::date(table, "window_end_date", &end)?,
            ))
          })
          .collect()
      };
      Ok(PinnedPeriodWindows {
        cooling: read(TABLE)?,
        thermal_delta: read(DELTA_TABLE)?,
      })
    })
    .await
}

/// Remove the pinned baselines of the period after the change on `date`,
/// inside the Hardware Change write that moves or deletes that change.
pub(super) fn delete_for_change(
  transaction: &NativeTransactionContext<'_, '_>,
  date: &str,
) -> Result<(), NativeDatabaseError> {
  for table in [TABLE, DELTA_TABLE] {
    transaction.check_cancelled()?;
    transaction
      .connection()
      .execute(
        &format!("DELETE FROM {table} WHERE change_date = ?"),
        params![date],
      )
      .map_err(|error| {
        NativeDatabaseError::duckdb("remove a period's pinned baseline", error)
      })?;
  }
  Ok(())
}
