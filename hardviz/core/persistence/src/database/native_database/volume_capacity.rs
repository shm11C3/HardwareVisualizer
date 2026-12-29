//! Volume capacity history, native-only (ADR 0030, #2948).
//!
//! Two tiers, the same shape as the Hardware Archive and the cooling daily
//! rollup:
//!
//! - `volume_capacity_samples`: one volume's total and used bytes at one
//!   instant, kept for [`SAMPLE_RETENTION_DAYS`].
//! - `volume_capacity_daily_records`: one volume's total bytes and its used
//!   bytes at the start, end, minimum and maximum of one local date, with the
//!   number of samples behind them, kept for the record Retention Period the
//!   caller passes.
//!
//! Every write recomputes the daily record of the date it writes samples for,
//! in the same transaction. A date's record is therefore final once its last
//! sample is written, long before that date's samples are old enough to
//! delete, and the daily series also reaches the present.
//!
//! Neither table has a SQLite counterpart: while SQLite is authoritative the
//! dispatch boundary answers
//! [`crate::database::dispatch::NativeOnly::NeedsNativeDatabase`] instead of
//! reaching these functions.

use std::collections::HashMap;

use chrono::{DateTime, Duration, NaiveDate, SecondsFormat, Utc};
use duckdb::params;

use super::NativeDatabaseError;
use super::archive_sql::{date_key, local_retention_cutoff};
use super::runtime::{NativeCancellation, NativeDatabase};
use crate::archive_data::VolumeCapacitySampleRow;
use crate::volume_capacity::{
  SAMPLE_RETENTION_DAYS, VolumeCapacityRecordPoint, VolumeCapacitySamplePoint,
  VolumeCapacitySeries,
};

/// The stored spelling of a sample instant: UTC to the second with a `Z`
/// suffix, so a byte-wise comparison orders samples by time.
fn sampled_at_text(timestamp: &DateTime<Utc>) -> String {
  timestamp.to_rfc3339_opts(SecondsFormat::Secs, true)
}

/// Write one sample per volume, all taken at `sampled_at` on the local `date`,
/// and recompute that date's daily records, in a single transaction.
///
/// A second sample of the same volume at the same second is ignored, so a
/// Storage Device Refresh that lands on the worker's tick does not fail.
pub async fn record_samples(
  database: &NativeDatabase,
  cancellation: NativeCancellation,
  rows: Vec<VolumeCapacitySampleRow>,
  sampled_at: DateTime<Utc>,
  date: NaiveDate,
) -> Result<(), NativeDatabaseError> {
  if rows.is_empty() {
    return Ok(());
  }
  let stamp = sampled_at_text(&sampled_at);
  let date = date_key(date);
  database
    .request_write(cancellation, move |context| {
      context.with_transaction(|transaction| {
        let connection = transaction.connection();
        let mut statement = connection
          .prepare(
            "INSERT INTO volume_capacity_samples \
             (volume_id, mount_point, total_bytes, used_bytes, sampled_at, date) \
             VALUES (?, ?, ?, ?, ?, ?) \
             ON CONFLICT (volume_id, sampled_at) DO NOTHING",
          )
          .map_err(|error| {
            NativeDatabaseError::duckdb(
              "prepare the volume capacity sample insert",
              error,
            )
          })?;
        for row in &rows {
          transaction.check_cancelled()?;
          statement
            .execute(params![
              row.volume_id.as_str(),
              row.mount_point.as_str(),
              row.total_bytes,
              row.used_bytes,
              stamp.as_str(),
              date.as_str()
            ])
            .map_err(|error| {
              NativeDatabaseError::duckdb("insert a volume capacity sample", error)
            })?;
        }

        transaction.check_cancelled()?;
        connection
          .execute(
            "INSERT INTO volume_capacity_daily_records \
             (volume_id, date, mount_point, total_bytes, start_used_bytes, \
              end_used_bytes, min_used_bytes, max_used_bytes, sample_count) \
             SELECT volume_id, date, \
               arg_max(mount_point, sampled_at), \
               arg_max(total_bytes, sampled_at), \
               arg_min(used_bytes, sampled_at), \
               arg_max(used_bytes, sampled_at), \
               min(used_bytes), \
               max(used_bytes), \
               count(*) \
             FROM volume_capacity_samples \
             WHERE date = ? \
             GROUP BY volume_id, date \
             ON CONFLICT (volume_id, date) DO UPDATE SET \
               mount_point = excluded.mount_point, \
               total_bytes = excluded.total_bytes, \
               start_used_bytes = excluded.start_used_bytes, \
               end_used_bytes = excluded.end_used_bytes, \
               min_used_bytes = excluded.min_used_bytes, \
               max_used_bytes = excluded.max_used_bytes, \
               sample_count = excluded.sample_count",
            params![date.as_str()],
          )
          .map_err(|error| {
            NativeDatabaseError::duckdb(
              "recompute the volume capacity daily records",
              error,
            )
          })?;
        Ok(())
      })
    })
    .await
}

/// Delete samples older than [`SAMPLE_RETENTION_DAYS`] and daily records
/// older than `record_retention_days`, returning how many rows of each went.
pub async fn delete_old_data(
  database: &NativeDatabase,
  cancellation: NativeCancellation,
  record_retention_days: u32,
) -> Result<(u64, u64), NativeDatabaseError> {
  let sample_bound =
    sampled_at_text(&(Utc::now() - Duration::days(i64::from(SAMPLE_RETENTION_DAYS))));
  let record_bound = local_retention_cutoff(record_retention_days);
  delete_before(database, cancellation, sample_bound, record_bound).await
}

async fn delete_before(
  database: &NativeDatabase,
  cancellation: NativeCancellation,
  sample_bound: String,
  record_bound: String,
) -> Result<(u64, u64), NativeDatabaseError> {
  database
    .request_write(cancellation, move |context| {
      context.with_transaction(|transaction| {
        let connection = transaction.connection();
        let samples = connection
          .execute(
            "DELETE FROM volume_capacity_samples WHERE sampled_at < ?",
            params![sample_bound.as_str()],
          )
          .map_err(|error| {
            NativeDatabaseError::duckdb("delete expired volume capacity samples", error)
          })?;
        let records = connection
          .execute(
            "DELETE FROM volume_capacity_daily_records WHERE date < ?",
            params![record_bound.as_str()],
          )
          .map_err(|error| {
            NativeDatabaseError::duckdb("delete expired volume capacity records", error)
          })?;
        Ok((samples as u64, records as u64))
      })
    })
    .await
}

/// Every volume's samples taken at or after `since`.
pub async fn samples_since(
  database: &NativeDatabase,
  cancellation: NativeCancellation,
  since: DateTime<Utc>,
) -> Result<Vec<VolumeCapacitySeries<VolumeCapacitySamplePoint>>, NativeDatabaseError> {
  let since = sampled_at_text(&since);
  read_series(
    database,
    cancellation,
    "SELECT volume_id, mount_point, total_bytes, sampled_at, used_bytes \
     FROM volume_capacity_samples WHERE sampled_at >= ? \
     ORDER BY volume_id, sampled_at",
    since,
    |row| {
      Ok(VolumeCapacitySamplePoint {
        sampled_at: row.get(3)?,
        used_bytes: row.get(4)?,
      })
    },
  )
  .await
}

/// Every volume's daily records on or after the local date `since`.
pub async fn records_since(
  database: &NativeDatabase,
  cancellation: NativeCancellation,
  since: NaiveDate,
) -> Result<Vec<VolumeCapacitySeries<VolumeCapacityRecordPoint>>, NativeDatabaseError> {
  read_series(
    database,
    cancellation,
    "SELECT volume_id, mount_point, total_bytes, date, start_used_bytes, \
       end_used_bytes, min_used_bytes, max_used_bytes, sample_count \
     FROM volume_capacity_daily_records WHERE date >= ? \
     ORDER BY volume_id, date",
    date_key(since),
    |row| {
      Ok(VolumeCapacityRecordPoint {
        date: row.get(3)?,
        start_used_bytes: row.get(4)?,
        end_used_bytes: row.get(5)?,
        min_used_bytes: row.get(6)?,
        max_used_bytes: row.get(7)?,
        sample_count: row.get::<_, i64>(8)?.unsigned_abs(),
      })
    },
  )
  .await
}

/// Run `sql`, whose first three columns are `volume_id`, `mount_point` and
/// `total_bytes` and whose rows come ordered by volume and then time, and fold
/// the rows into one series per volume. In the same transaction, read each
/// volume's newest sample, so `is_current` and the points agree.
async fn read_series<P: Send + 'static>(
  database: &NativeDatabase,
  cancellation: NativeCancellation,
  sql: &'static str,
  since: String,
  point: fn(&duckdb::Row<'_>) -> duckdb::Result<P>,
) -> Result<Vec<VolumeCapacitySeries<P>>, NativeDatabaseError> {
  database
    .request_read(cancellation, move |context| {
      context.with_transaction(|transaction| {
        transaction.check_cancelled()?;
        let connection = transaction.connection();
        let mut statement = connection.prepare(sql).map_err(|error| {
          NativeDatabaseError::duckdb("prepare the volume capacity history query", error)
        })?;
        let rows = statement
          .query_map(params![since.as_str()], |row| {
            Ok((
              row.get::<_, String>(0)?,
              row.get::<_, String>(1)?,
              row.get::<_, u64>(2)?,
              point(row)?,
            ))
          })
          .map_err(|error| {
            NativeDatabaseError::duckdb("run the volume capacity history query", error)
          })?
          .collect::<Result<Vec<_>, _>>()
          .map_err(|error| {
            NativeDatabaseError::duckdb("decode a volume capacity history row", error)
          })?;

        let mut last_sampled = connection
          .prepare(
            "SELECT volume_id, max(sampled_at) FROM volume_capacity_samples \
             GROUP BY volume_id",
          )
          .map_err(|error| {
            NativeDatabaseError::duckdb("prepare the newest volume sample query", error)
          })?;
        let last_sampled = last_sampled
          .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
          })
          .map_err(|error| {
            NativeDatabaseError::duckdb("run the newest volume sample query", error)
          })?
          .collect::<Result<HashMap<_, _>, _>>()
          .map_err(|error| {
            NativeDatabaseError::duckdb("decode a newest volume sample row", error)
          })?;

        Ok(fold_series(rows, &last_sampled))
      })
    })
    .await
}

/// One series per volume from rows ordered by volume and then time, current
/// volumes first and then by mount point. The newest sampling pass is the
/// newest `last_sampled` value; a volume is current when it was in that pass.
fn fold_series<P>(
  rows: Vec<(String, String, u64, P)>,
  last_sampled: &HashMap<String, String>,
) -> Vec<VolumeCapacitySeries<P>> {
  let newest_pass = last_sampled.values().max();
  let mut series: Vec<VolumeCapacitySeries<P>> = Vec::new();
  for (volume_id, mount_point, total_bytes, point) in rows {
    match series.last_mut() {
      Some(current) if current.volume_id == volume_id => {
        current.mount_point = mount_point;
        current.points.push(point);
      }
      _ => {
        let last_sampled_at = last_sampled.get(&volume_id).cloned();
        series.push(VolumeCapacitySeries {
          is_current: last_sampled_at.is_some()
            && last_sampled_at.as_ref() == newest_pass,
          last_sampled_at,
          volume_id,
          mount_point,
          total_bytes,
          points: vec![point],
        });
      }
    }
  }
  series.sort_by(|a, b| {
    b.is_current
      .cmp(&a.is_current)
      .then_with(|| a.mount_point.cmp(&b.mount_point))
      .then_with(|| a.volume_id.cmp(&b.volume_id))
  });
  series
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::database::native_database::{
    AuthorityPaths, NativeDatabaseOptions, NativeSchemaDefinition,
    create_empty_native_database,
  };

  /// The columns of the schema's version 4 step. The production DDL itself is
  /// written through dispatch in `tests/duckdb_dispatch.rs`.
  const SQL: &str = "
CREATE TABLE volume_capacity_samples (
  volume_id VARCHAR NOT NULL,
  mount_point VARCHAR NOT NULL,
  total_bytes UBIGINT NOT NULL,
  used_bytes UBIGINT NOT NULL,
  sampled_at VARCHAR NOT NULL,
  date VARCHAR NOT NULL,
  PRIMARY KEY (volume_id, sampled_at)
);
CREATE TABLE volume_capacity_daily_records (
  volume_id VARCHAR NOT NULL,
  date VARCHAR NOT NULL,
  mount_point VARCHAR NOT NULL,
  total_bytes UBIGINT NOT NULL,
  start_used_bytes UBIGINT NOT NULL,
  end_used_bytes UBIGINT NOT NULL,
  min_used_bytes UBIGINT NOT NULL,
  max_used_bytes UBIGINT NOT NULL,
  sample_count BIGINT NOT NULL,
  PRIMARY KEY (volume_id, date)
);";

  fn schema() -> NativeSchemaDefinition {
    NativeSchemaDefinition {
      version: 1,
      sql: SQL,
      tables: &[],
      native_only_tables: &["volume_capacity_samples", "volume_capacity_daily_records"],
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

  fn row(volume_id: &str, total_bytes: u64, used_bytes: u64) -> VolumeCapacitySampleRow {
    VolumeCapacitySampleRow {
      volume_id: volume_id.to_owned(),
      mount_point: format!("mount of {volume_id}"),
      total_bytes,
      used_bytes,
    }
  }

  fn at(text: &str) -> DateTime<Utc> {
    text.parse().unwrap()
  }

  fn day(text: &str) -> NaiveDate {
    text.parse().unwrap()
  }

  async fn record(
    database: &NativeDatabase,
    rows: Vec<VolumeCapacitySampleRow>,
    stamp: &str,
    date: &str,
  ) {
    record_samples(
      database,
      NativeCancellation::new(),
      rows,
      at(stamp),
      day(date),
    )
    .await
    .unwrap();
  }

  /// `(volume_id, date, mount_point, total, start, end, min, max, samples)`
  type RecordRow = (String, String, String, u64, u64, u64, u64, u64, i64);

  async fn records(database: &NativeDatabase) -> Vec<RecordRow> {
    database
      .request_read(NativeCancellation::new(), |context| {
        let mut statement = context
          .connection()
          .prepare(
            "SELECT volume_id, date, mount_point, total_bytes, start_used_bytes, \
             end_used_bytes, min_used_bytes, max_used_bytes, sample_count \
             FROM volume_capacity_daily_records ORDER BY volume_id, date",
          )
          .unwrap();
        Ok(
          statement
            .query_map([], |row| {
              Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
                row.get(5)?,
                row.get(6)?,
                row.get(7)?,
                row.get(8)?,
              ))
            })
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap(),
        )
      })
      .await
      .unwrap()
  }

  async fn sample_count(database: &NativeDatabase) -> i64 {
    database
      .request_read(NativeCancellation::new(), |context| {
        Ok(
          context
            .connection()
            .query_row("SELECT count(*) FROM volume_capacity_samples", [], |row| {
              row.get(0)
            })
            .unwrap(),
        )
      })
      .await
      .unwrap()
  }

  fn expected(
    volume_id: &str,
    date: &str,
    total: u64,
    [start, end, min, max]: [u64; 4],
    samples: i64,
  ) -> RecordRow {
    (
      volume_id.to_owned(),
      date.to_owned(),
      format!("mount of {volume_id}"),
      total,
      start,
      end,
      min,
      max,
      samples,
    )
  }

  #[tokio::test]
  async fn each_write_recomputes_the_daily_record_of_its_date() {
    let directory = tempfile::tempdir().unwrap();
    let database = database(directory.path()).await;

    record(
      &database,
      vec![row("a", 1_000, 400)],
      "2026-12-05T00:00:00Z",
      "2026-12-05",
    )
    .await;
    assert_eq!(
      records(&database).await,
      vec![expected("a", "2026-12-05", 1_000, [400, 400, 400, 400], 1)]
    );

    // Used space rose, fell below the start, and ended between the two.
    for (stamp, used) in [
      ("2026-12-05T00:10:00Z", 700),
      ("2026-12-05T00:20:00Z", 300),
      ("2026-12-05T00:30:00Z", 500),
    ] {
      record(&database, vec![row("a", 1_000, used)], stamp, "2026-12-05").await;
    }

    assert_eq!(
      records(&database).await,
      vec![expected("a", "2026-12-05", 1_000, [400, 500, 300, 700], 4)]
    );
    database.close().await.unwrap();
  }

  #[tokio::test]
  async fn records_are_kept_per_volume_and_per_local_date() {
    let directory = tempfile::tempdir().unwrap();
    let database = database(directory.path()).await;

    // The local date is the caller's: an instant late on 2026-12-04 in UTC
    // belongs to 2026-12-05 in a zone east of UTC.
    record(
      &database,
      vec![row("a", 1_000, 100), row("b", 2_000, 1_500)],
      "2026-12-04T23:50:00Z",
      "2026-12-05",
    )
    .await;
    record(
      &database,
      vec![row("a", 1_000, 200)],
      "2026-12-05T23:50:00Z",
      "2026-12-06",
    )
    .await;

    assert_eq!(
      records(&database).await,
      vec![
        expected("a", "2026-12-05", 1_000, [100, 100, 100, 100], 1),
        expected("a", "2026-12-06", 1_000, [200, 200, 200, 200], 1),
        expected("b", "2026-12-05", 2_000, [1_500, 1_500, 1_500, 1_500], 1),
      ]
    );
    database.close().await.unwrap();
  }

  #[tokio::test]
  async fn a_second_sample_at_the_same_second_is_ignored() {
    let directory = tempfile::tempdir().unwrap();
    let database = database(directory.path()).await;

    record(
      &database,
      vec![row("a", 1_000, 400)],
      "2026-12-05T00:00:00Z",
      "2026-12-05",
    )
    .await;
    record(
      &database,
      vec![row("a", 1_000, 900)],
      "2026-12-05T00:00:00.400Z",
      "2026-12-05",
    )
    .await;

    assert_eq!(sample_count(&database).await, 1);
    assert_eq!(
      records(&database).await,
      vec![expected("a", "2026-12-05", 1_000, [400, 400, 400, 400], 1)]
    );
    database.close().await.unwrap();
  }

  #[tokio::test]
  async fn a_completed_date_keeps_its_record_after_its_samples_expire() {
    let directory = tempfile::tempdir().unwrap();
    let database = database(directory.path()).await;
    record(
      &database,
      vec![row("a", 1_000, 100)],
      "2026-11-01T12:00:00Z",
      "2026-11-01",
    )
    .await;
    record(
      &database,
      vec![row("a", 1_000, 150)],
      "2026-11-01T12:10:00Z",
      "2026-11-01",
    )
    .await;
    record(
      &database,
      vec![row("a", 1_000, 200)],
      "2026-12-05T12:00:00Z",
      "2026-12-05",
    )
    .await;

    let deleted = delete_before(
      &database,
      NativeCancellation::new(),
      sampled_at_text(&at("2026-11-05T12:00:00Z")),
      "2026-01-01".to_owned(),
    )
    .await
    .unwrap();

    assert_eq!(deleted, (2, 0));
    assert_eq!(sample_count(&database).await, 1);
    assert_eq!(
      records(&database).await,
      vec![
        expected("a", "2026-11-01", 1_000, [100, 150, 100, 150], 2),
        expected("a", "2026-12-05", 1_000, [200, 200, 200, 200], 1),
      ]
    );
    database.close().await.unwrap();
  }

  #[tokio::test]
  async fn records_strictly_before_the_record_bound_expire() {
    let directory = tempfile::tempdir().unwrap();
    let database = database(directory.path()).await;
    for date in ["2020-12-03", "2020-12-04", "2020-12-05"] {
      record(
        &database,
        vec![row("a", 1_000, 100)],
        &format!("{date}T12:00:00Z"),
        date,
      )
      .await;
    }

    let deleted = delete_before(
      &database,
      NativeCancellation::new(),
      sampled_at_text(&at("2020-01-01T00:00:00Z")),
      "2020-12-04".to_owned(),
    )
    .await
    .unwrap();

    assert_eq!(deleted, (0, 1));
    assert_eq!(
      records(&database)
        .await
        .into_iter()
        .map(|record| record.1)
        .collect::<Vec<_>>(),
      vec!["2020-12-04", "2020-12-05"]
    );

    // The public form keeps samples for SAMPLE_RETENTION_DAYS from now:
    // everything written in 2020 is long past it, while
    // a record Retention Period of 36500 days keeps every record.
    let (samples, records_deleted) =
      delete_old_data(&database, NativeCancellation::new(), 36_500)
        .await
        .unwrap();
    assert_eq!((samples, records_deleted), (3, 0));
    database.close().await.unwrap();
  }

  #[tokio::test]
  async fn samples_since_reads_each_volume_from_the_bound_on() {
    let directory = tempfile::tempdir().unwrap();
    let database = database(directory.path()).await;
    record(
      &database,
      vec![row("b", 2_000, 900), row("a", 1_000, 100)],
      "2026-12-05T00:00:00Z",
      "2026-12-05",
    )
    .await;
    record(
      &database,
      vec![row("b", 2_000, 950), row("a", 1_000, 150)],
      "2026-12-05T00:10:00Z",
      "2026-12-05",
    )
    .await;
    record(
      &database,
      vec![row("b", 2_000, 990), row("a", 1_000, 200)],
      "2026-12-05T00:20:00Z",
      "2026-12-05",
    )
    .await;

    let series = samples_since(
      &database,
      NativeCancellation::new(),
      at("2026-12-05T00:10:00Z"),
    )
    .await
    .unwrap();

    assert_eq!(
      series,
      vec![
        VolumeCapacitySeries {
          volume_id: "a".to_owned(),
          mount_point: "mount of a".to_owned(),
          total_bytes: 1_000,
          is_current: true,
          last_sampled_at: Some("2026-12-05T00:20:00Z".to_owned()),
          points: vec![
            VolumeCapacitySamplePoint {
              sampled_at: "2026-12-05T00:10:00Z".to_owned(),
              used_bytes: 150
            },
            VolumeCapacitySamplePoint {
              sampled_at: "2026-12-05T00:20:00Z".to_owned(),
              used_bytes: 200
            },
          ],
        },
        VolumeCapacitySeries {
          volume_id: "b".to_owned(),
          mount_point: "mount of b".to_owned(),
          total_bytes: 2_000,
          is_current: true,
          last_sampled_at: Some("2026-12-05T00:20:00Z".to_owned()),
          points: vec![
            VolumeCapacitySamplePoint {
              sampled_at: "2026-12-05T00:10:00Z".to_owned(),
              used_bytes: 950
            },
            VolumeCapacitySamplePoint {
              sampled_at: "2026-12-05T00:20:00Z".to_owned(),
              used_bytes: 990
            },
          ],
        },
      ]
    );
    database.close().await.unwrap();
  }

  #[tokio::test]
  async fn a_volume_missing_from_the_newest_pass_keeps_its_history_after_current_ones() {
    let directory = tempfile::tempdir().unwrap();
    let database = database(directory.path()).await;
    record(
      &database,
      vec![row("a", 1_000, 100), row("z", 500, 50)],
      "2026-12-04T00:00:00Z",
      "2026-12-04",
    )
    .await;
    record(
      &database,
      vec![row("z", 500, 60)],
      "2026-12-05T00:00:00Z",
      "2026-12-05",
    )
    .await;

    let series = records_since(&database, NativeCancellation::new(), day("2026-12-04"))
      .await
      .unwrap();

    assert_eq!(
      series
        .iter()
        .map(|volume| (
          volume.volume_id.as_str(),
          volume.is_current,
          volume.last_sampled_at.as_deref(),
          volume.points.len()
        ))
        .collect::<Vec<_>>(),
      vec![
        ("z", true, Some("2026-12-05T00:00:00Z"), 2),
        ("a", false, Some("2026-12-04T00:00:00Z"), 1),
      ]
    );
    assert_eq!(
      series[0].points[1],
      VolumeCapacityRecordPoint {
        date: "2026-12-05".to_owned(),
        start_used_bytes: 60,
        end_used_bytes: 60,
        min_used_bytes: 60,
        max_used_bytes: 60,
        sample_count: 1,
      }
    );
    database.close().await.unwrap();
  }

  #[tokio::test]
  async fn a_record_whose_samples_expired_reads_with_no_sample_behind_it() {
    let directory = tempfile::tempdir().unwrap();
    let database = database(directory.path()).await;
    record(
      &database,
      vec![row("a", 1_000, 100)],
      "2020-01-01T00:00:00Z",
      "2020-01-01",
    )
    .await;
    delete_before(
      &database,
      NativeCancellation::new(),
      sampled_at_text(&at("2021-01-01T00:00:00Z")),
      "2019-01-01".to_owned(),
    )
    .await
    .unwrap();

    let series = records_since(&database, NativeCancellation::new(), day("2019-12-31"))
      .await
      .unwrap();

    assert_eq!(series.len(), 1);
    assert!(!series[0].is_current);
    assert_eq!(series[0].last_sampled_at, None);
    assert!(
      samples_since(
        &database,
        NativeCancellation::new(),
        at("2019-01-01T00:00:00Z")
      )
      .await
      .unwrap()
      .is_empty()
    );
    database.close().await.unwrap();
  }

  #[tokio::test]
  async fn an_empty_write_touches_nothing() {
    let directory = tempfile::tempdir().unwrap();
    let database = database(directory.path()).await;

    record(&database, Vec::new(), "2026-12-05T00:00:00Z", "2026-12-05").await;

    assert_eq!(sample_count(&database).await, 0);
    assert!(records(&database).await.is_empty());
    database.close().await.unwrap();
  }
}
