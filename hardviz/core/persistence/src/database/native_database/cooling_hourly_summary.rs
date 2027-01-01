//! The `cooling_hourly_summary` projection against a finalized native
//! database.
//!
//! `hour_start` is the local wall-clock hour string `cooling_hourly_rollup`
//! formats. Every comparison here is a byte-wise text comparison against it,
//! and a row whose `hour_start` is not in the stored format is dropped rather
//! than failing the read: one hand-edited row must not take the Explorer's
//! whole query with it.

use chrono::NaiveDate;
use duckdb::params;

use super::NativeDatabaseError;
use super::archive_sql::{date_key, local_retention_cutoff, preserving_delete_sql};
use super::binding::sqlite_real_binding;
use super::runtime::{NativeCancellation, NativeDatabase, NativeTransactionContext};
use super::stored_text;
use crate::cooling_hourly_rollup::{
  HourlyCoolingSummary, format_hour_start, parse_hour_start,
};

/// Every hourly row whose local day falls in `[start_date, end_date]`
/// (inclusive), oldest first.
///
/// Bounded rather than a whole-table read, because this table holds 24x
/// the rows of the daily projection for the same retention window, and the
/// Explorer only ever looks at two bounded windows.
pub async fn select_hours_in_date_range(
  database: &NativeDatabase,
  cancellation: NativeCancellation,
  start_date: NaiveDate,
  end_date: NaiveDate,
) -> Result<Vec<HourlyCoolingSummary>, NativeDatabaseError> {
  // `>= "YYYY-MM-DD"` includes that day's 00:00 hour, and `<` the day after
  // `end_date` includes its 23:00 hour - the half-open upper bound avoids a
  // literal that would depend on the hour format's exact width.
  let start = date_key(start_date);
  let end = date_key(end_date + chrono::Duration::days(1));
  database
    .request_read(cancellation, move |context| {
      context.check_cancelled()?;
      let mut statement = context
        .connection()
        .prepare(
          "SELECT hour_start, cpu_usage_avg, cpu_temperature_avg, sample_minutes
           FROM cooling_hourly_summary
           WHERE hour_start >= ? AND hour_start < ?
           ORDER BY hour_start ASC",
        )
        .map_err(|error| {
          NativeDatabaseError::duckdb("prepare the hourly cooling query", error)
        })?;
      let rows = statement
        .query_map(params![start.as_str(), end.as_str()], |row| {
          Ok((
            row.get::<_, String>(0)?,
            row.get::<_, Option<f64>>(1)?,
            row.get::<_, Option<f64>>(2)?,
            row.get::<_, i64>(3)?,
          ))
        })
        .map_err(|error| {
          NativeDatabaseError::duckdb("run the hourly cooling query", error)
        })?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| {
          NativeDatabaseError::duckdb("decode an hourly cooling row", error)
        })?;
      Ok(
        rows
          .into_iter()
          .filter_map(
            |(hour_start, cpu_usage_avg, cpu_temperature_avg, minutes)| {
              Some(HourlyCoolingSummary {
                hour_start: parse_hour_start(&hour_start)?,
                cpu_usage_avg: cpu_usage_avg.map(|value| value as f32),
                cpu_temperature_avg: cpu_temperature_avg.map(|value| value as f32),
                sample_minutes: stored_text::count(minutes),
              })
            },
          )
          .collect(),
      )
    })
    .await
}

/// The local day of the most recent hourly row, or `None` when the table is
/// empty - which is how the catch-up tells "hourly is behind" apart from
/// "hourly has never run".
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
          "SELECT MAX(hour_start) FROM cooling_hourly_summary",
          [],
          |row| row.get(0),
        )
        .map_err(|error| {
          NativeDatabaseError::duckdb("read the latest summarized hour", error)
        })?;
      // An unparseable `MAX` reads as "no summarized day", the same answer
      // the sqlx reader's `and_then` gives.
      Ok(latest.and_then(|raw| parse_hour_start(&raw).map(|hour| hour.date())))
    })
    .await
}

const UPSERT_SQL: &str = "INSERT INTO cooling_hourly_summary
     (hour_start, cpu_usage_avg, cpu_temperature_avg, sample_minutes)
   VALUES (?, ?, ?, ?)
   ON CONFLICT (hour_start) DO UPDATE SET
     cpu_usage_avg = excluded.cpu_usage_avg,
     cpu_temperature_avg = excluded.cpu_temperature_avg,
     sample_minutes = excluded.sample_minutes";

/// Upsert one summarized hour inside a caller's transaction.
pub(super) fn upsert_in(
  transaction: &NativeTransactionContext<'_, '_>,
  summary: &HourlyCoolingSummary,
) -> Result<(), NativeDatabaseError> {
  upsert_all_in(transaction, std::slice::from_ref(summary))
}

/// Upsert a batch of summarized hours inside a caller's transaction with one
/// prepared statement.
pub(super) fn upsert_all_in(
  transaction: &NativeTransactionContext<'_, '_>,
  summaries: &[HourlyCoolingSummary],
) -> Result<(), NativeDatabaseError> {
  if summaries.is_empty() {
    return Ok(());
  }
  let mut statement = transaction
    .connection()
    .prepare(UPSERT_SQL)
    .map_err(|error| {
      NativeDatabaseError::duckdb("prepare an hourly cooling summary upsert", error)
    })?;
  for summary in summaries {
    transaction.check_cancelled()?;
    statement
      .execute(params![
        format_hour_start(summary.hour_start),
        summary
          .cpu_usage_avg
          .and_then(|reading| sqlite_real_binding(f64::from(reading))),
        summary
          .cpu_temperature_avg
          .and_then(|reading| sqlite_real_binding(f64::from(reading))),
        i64::from(summary.sample_minutes),
      ])
      .map_err(|error| {
        NativeDatabaseError::duckdb("upsert an hourly cooling summary", error)
      })?;
  }
  Ok(())
}

/// Upsert one summarized hour on its own.
pub async fn upsert(
  database: &NativeDatabase,
  cancellation: NativeCancellation,
  summary: HourlyCoolingSummary,
) -> Result<(), NativeDatabaseError> {
  database
    .request_write(cancellation, move |context| {
      context.with_transaction(|transaction| upsert_in(transaction, &summary))
    })
    .await
}

/// Delete rows older than `retention_days`, except those inside any of
/// `preserved_windows`.
///
/// The same local-date cutoff the daily projection uses, so both tables age
/// out on exactly the same boundary. Comparing an hour key against a bare date
/// string is correct because every hour of a day sorts after that day's date
/// string; the exemption's upper bound is suffixed past any hour a day can
/// carry so `<= ?` still covers that day's 23:00 row.
pub async fn delete_old_data(
  database: &NativeDatabase,
  cancellation: NativeCancellation,
  retention_days: u32,
  preserved_windows: &[(NaiveDate, NaiveDate)],
) -> Result<(), NativeDatabaseError> {
  let sql = preserving_delete_sql(
    "cooling_hourly_summary",
    "hour_start",
    preserved_windows.len(),
  );
  let mut bounds = vec![local_retention_cutoff(retention_days)];
  for (start, end) in preserved_windows {
    bounds.push(date_key(*start));
    bounds.push(format!("{} 24", date_key(*end)));
  }
  database
    .request_write(cancellation, move |context| {
      context.with_transaction(|transaction| {
        transaction
          .connection()
          .execute(&sql, duckdb::params_from_iter(bounds.iter()))
          .map_err(|error| {
            NativeDatabaseError::duckdb("delete expired hourly cooling summaries", error)
          })?;
        Ok(())
      })
    })
    .await
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::database::test_database::{RetentionEdges, TestDatabase, day};

  fn hour(date: NaiveDate, hour: u32, temperature: f32) -> HourlyCoolingSummary {
    HourlyCoolingSummary {
      hour_start: date.and_hms_opt(hour, 0, 0).unwrap(),
      cpu_usage_avg: Some(42.5),
      cpu_temperature_avg: Some(temperature),
      sample_minutes: 60,
    }
  }

  async fn write(database: &NativeDatabase, summary: HourlyCoolingSummary) {
    upsert(database, NativeCancellation::new(), summary)
      .await
      .unwrap();
  }

  async fn hours(
    database: &NativeDatabase,
    from: NaiveDate,
    to: NaiveDate,
  ) -> Vec<HourlyCoolingSummary> {
    select_hours_in_date_range(database, NativeCancellation::new(), from, to)
      .await
      .unwrap()
  }

  #[tokio::test]
  async fn a_range_has_every_hour_of_its_first_and_last_day() {
    let database = TestDatabase::open().await;
    assert_eq!(
      max_summarized_date(&database, NativeCancellation::new())
        .await
        .unwrap(),
      None
    );
    let (first, last) = (day("2026-08-15"), day("2026-08-16"));
    for summary in [
      hour(day("2026-08-17"), 0, 40.0),
      hour(last, 23, 41.0),
      hour(first, 0, 42.0),
      hour(day("2026-08-14"), 23, 43.0),
    ] {
      write(&database, summary).await;
    }

    assert_eq!(
      hours(&database, first, last).await,
      [hour(first, 0, 42.0), hour(last, 23, 41.0)]
    );
    assert_eq!(
      max_summarized_date(&database, NativeCancellation::new())
        .await
        .unwrap(),
      Some(day("2026-08-17"))
    );
  }

  #[tokio::test]
  async fn an_hour_that_is_rolled_up_again_replaces_its_row() {
    let database = TestDatabase::open().await;
    let date = day("2026-08-15");
    write(&database, hour(date, 9, 40.0)).await;
    write(&database, hour(date, 9, 50.0)).await;

    assert_eq!(hours(&database, date, date).await, [hour(date, 9, 50.0)]);
  }

  #[tokio::test]
  async fn an_unreadable_hour_is_skipped() {
    let database = TestDatabase::open().await;
    let date = day("2026-08-15");
    write(&database, hour(date, 9, 40.0)).await;
    database
      .execute(
        "INSERT INTO cooling_hourly_summary \
           (hour_start, cpu_usage_avg, cpu_temperature_avg, sample_minutes) \
         VALUES ('2026-08-15 nonsense', 1.0, 1.0, 1)",
      )
      .await;

    assert_eq!(hours(&database, date, date).await, [hour(date, 9, 40.0)]);
  }

  #[tokio::test]
  async fn expiry_keeps_whole_days_and_the_pinned_window() {
    let database = TestDatabase::open().await;
    let edges = RetentionEdges::of(400);
    for date in edges.all() {
      write(&database, hour(date, 0, 40.0)).await;
      write(&database, hour(date, 23, 40.0)).await;
    }

    delete_old_data(&database, NativeCancellation::new(), 400, &[edges.window()])
      .await
      .unwrap();

    let kept = edges
      .kept()
      .into_iter()
      .flat_map(|date| [hour(date, 0, 40.0), hour(date, 23, 40.0)])
      .collect::<Vec<_>>();
    assert_eq!(
      hours(&database, edges.before_window, edges.oldest_kept).await,
      kept
    );
  }
}
