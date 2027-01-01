//! The `cooling_fan_daily_summary` projection against a finalized native
//! database.
//!
//! Keyed by `(date, source)` rather than by `date` alone: how many fans a
//! machine exposes is configuration-dependent, so each fan gets its own row and
//! a fan with no reading that day is simply absent.

use chrono::NaiveDate;
use duckdb::params;

use super::NativeDatabaseError;
use super::archive_sql::{date_key, local_retention_cutoff};
use super::binding::required_real;
use super::runtime::{NativeCancellation, NativeDatabase, NativeTransactionContext};
use super::stored_text;
use crate::cooling_fan_rollup::FanDailySummary;

const TABLE: &str = "cooling_fan_daily_summary";

/// `MAX(date)` - the fan projection's own catch-up cursor.
pub async fn max_summarized_date(
  database: &NativeDatabase,
  cancellation: NativeCancellation,
) -> Result<Option<NaiveDate>, NativeDatabaseError> {
  database
    .request_read(cancellation, move |context| {
      context.check_cancelled()?;
      let latest: Option<String> = context
        .connection()
        .query_row(
          "SELECT MAX(date) FROM cooling_fan_daily_summary",
          [],
          |row| row.get(0),
        )
        .map_err(|error| {
          NativeDatabaseError::duckdb("read the latest summarized fan day", error)
        })?;
      latest
        .map(|text| stored_text::date(TABLE, "date", &text))
        .transpose()
    })
    .await
}

/// Every summarized fan-day, oldest first and grouped by fan within a day.
pub async fn select_all_fan_daily_summaries(
  database: &NativeDatabase,
  cancellation: NativeCancellation,
) -> Result<Vec<FanDailySummary>, NativeDatabaseError> {
  database
    .request_read(cancellation, move |context| {
      context.check_cancelled()?;
      let mut statement = context
        .connection()
        .prepare(
          "SELECT date, source, rpm_avg, rpm_max, rpm_min, sample_minutes
           FROM cooling_fan_daily_summary
           ORDER BY date ASC, source ASC",
        )
        .map_err(|error| {
          NativeDatabaseError::duckdb("prepare the fan daily summary query", error)
        })?;
      let rows = statement
        .query_map([], |row| {
          Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, f64>(2)?,
            row.get::<_, i64>(3)?,
            row.get::<_, i64>(4)?,
            row.get::<_, i64>(5)?,
          ))
        })
        .map_err(|error| {
          NativeDatabaseError::duckdb("run the fan daily summary query", error)
        })?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| {
          NativeDatabaseError::duckdb("decode a fan daily summary row", error)
        })?;
      rows
        .into_iter()
        .map(
          |(date, source, rpm_avg, rpm_max, rpm_min, sample_minutes)| {
            Ok(FanDailySummary {
              date: stored_text::date(TABLE, "date", &date)?,
              source,
              rpm_avg: rpm_avg as f32,
              rpm_max: stored_text::count(rpm_max),
              rpm_min: stored_text::count(rpm_min),
              sample_minutes: stored_text::count(sample_minutes),
            })
          },
        )
        .collect()
    })
    .await
}

const UPSERT_SQL: &str = "INSERT INTO cooling_fan_daily_summary
     (date, source, rpm_avg, rpm_max, rpm_min, sample_minutes)
   VALUES (?, ?, ?, ?, ?, ?)
   ON CONFLICT (date, source) DO UPDATE SET
     rpm_avg = excluded.rpm_avg,
     rpm_max = excluded.rpm_max,
     rpm_min = excluded.rpm_min,
     sample_minutes = excluded.sample_minutes";

/// Upsert a batch of fan-days inside a caller's transaction with one prepared
/// statement.
pub(super) fn upsert_all_in(
  transaction: &NativeTransactionContext<'_, '_>,
  summaries: &[FanDailySummary],
) -> Result<(), NativeDatabaseError> {
  if summaries.is_empty() {
    return Ok(());
  }
  let mut statement = transaction
    .connection()
    .prepare(UPSERT_SQL)
    .map_err(|error| {
      NativeDatabaseError::duckdb("prepare a fan daily summary upsert", error)
    })?;
  for summary in summaries {
    transaction.check_cancelled()?;
    statement
      .execute(params![
        date_key(summary.date),
        summary.source.as_str(),
        required_real(TABLE, "rpm_avg", f64::from(summary.rpm_avg))?,
        i64::from(summary.rpm_max),
        i64::from(summary.rpm_min),
        i64::from(summary.sample_minutes),
      ])
      .map_err(|error| {
        NativeDatabaseError::duckdb("upsert a fan daily summary", error)
      })?;
  }
  Ok(())
}

/// Delete rows older than `retention_days`.
///
/// No preserved window: no pinned baseline is derived from this table, so
/// there is nothing here a comparison would keep reading past the cutoff.
pub async fn delete_old_data(
  database: &NativeDatabase,
  cancellation: NativeCancellation,
  retention_days: u32,
) -> Result<(), NativeDatabaseError> {
  let cutoff = local_retention_cutoff(retention_days);
  database
    .request_write(cancellation, move |context| {
      context.with_transaction(|transaction| {
        transaction
          .connection()
          .execute(
            "DELETE FROM cooling_fan_daily_summary WHERE date < ?",
            params![cutoff.as_str()],
          )
          .map_err(|error| {
            NativeDatabaseError::duckdb("delete expired fan daily summaries", error)
          })?;
        Ok(())
      })
    })
    .await
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::cooling_rollup::DayRollup;
  use crate::database::native_database::cooling_rollup::persist_day_rollup;
  use crate::database::test_database::{RetentionEdges, TestDatabase, day};

  fn summary(date: NaiveDate, source: &str, rpm: u32) -> FanDailySummary {
    FanDailySummary {
      date,
      source: source.to_owned(),
      rpm_avg: rpm as f32,
      rpm_max: rpm + 100,
      rpm_min: rpm,
      sample_minutes: 600,
    }
  }

  fn rollup(fans: Vec<FanDailySummary>) -> DayRollup {
    DayRollup {
      fans,
      ..DayRollup::default()
    }
  }

  async fn rows(database: &NativeDatabase) -> Vec<FanDailySummary> {
    select_all_fan_daily_summaries(database, NativeCancellation::new())
      .await
      .unwrap()
  }

  #[tokio::test]
  async fn rows_read_back_as_written_by_date_and_fan() {
    let database = TestDatabase::open().await;
    assert_eq!(
      max_summarized_date(&database, NativeCancellation::new())
        .await
        .unwrap(),
      None
    );
    // A fan that stood still reported 0, which is not the same as no report.
    let still = FanDailySummary {
      rpm_max: 0,
      ..summary(day("2026-08-15"), "Fan 2", 0)
    };
    let in_order = vec![
      summary(day("2026-08-10"), "Fan 1", 800),
      summary(day("2026-08-15"), "Fan 1", 900),
      still,
    ];
    let reversed = in_order.iter().rev().cloned().collect();
    database.roll_up(rollup(reversed)).await;

    assert_eq!(rows(&database).await, in_order);
    assert_eq!(
      max_summarized_date(&database, NativeCancellation::new())
        .await
        .unwrap(),
      Some(day("2026-08-15"))
    );
  }

  #[tokio::test]
  async fn a_day_that_is_rolled_up_again_replaces_its_row() {
    let database = TestDatabase::open().await;
    for rpm in [900, 1200] {
      let row = summary(day("2026-08-15"), "Fan 1", rpm);
      database.roll_up(rollup(vec![row])).await;
    }

    assert_eq!(
      rows(&database).await,
      [summary(day("2026-08-15"), "Fan 1", 1200)]
    );
  }

  /// Nothing else of that day is written either, so the next pass tries again.
  #[tokio::test]
  async fn a_nan_is_refused_with_its_whole_day() {
    let database = TestDatabase::open().await;
    let nan = FanDailySummary {
      rpm_avg: f32::NAN,
      ..summary(day("2026-08-15"), "Fan 2", 900)
    };
    let rollup = rollup(vec![summary(day("2026-08-15"), "Fan 1", 900), nan]);

    let result = persist_day_rollup(&database, NativeCancellation::new(), rollup).await;

    assert!(matches!(
      result,
      Err(NativeDatabaseError::NotANumberInRequiredColumn {
        table: "cooling_fan_daily_summary",
        column: "rpm_avg"
      })
    ));
    assert_eq!(rows(&database).await, []);
  }

  #[tokio::test]
  async fn expiry_keeps_the_oldest_day() {
    let database = TestDatabase::open().await;
    let edges = RetentionEdges::of(400);
    let written = edges.all().map(|date| summary(date, "Fan 1", 900));
    database.roll_up(rollup(written.to_vec())).await;

    delete_old_data(&database, NativeCancellation::new(), 400)
      .await
      .unwrap();

    assert_eq!(
      rows(&database).await,
      [summary(edges.oldest_kept, "Fan 1", 900)]
    );
  }
}
