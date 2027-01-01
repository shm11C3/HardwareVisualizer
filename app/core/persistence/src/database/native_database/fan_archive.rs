//! The `FAN_ARCHIVE` table: one row per fan and minute.
//!
//! Only a fan that reported an archivable reading gets a row, and a real 0 RPM
//! Inactive Fan Reading is stored as the observation it is rather than treated
//! as a gap.

use chrono::{DateTime, Duration, Utc};
use duckdb::params;

use super::NativeDatabaseError;
use super::archive_sql::{
  FAN_EPOCH_MS, bucket_of_epoch, delete_expired_minutes, minute_key,
};
use super::runtime::{NativeCancellation, NativeDatabase};
use super::stored_text;
use super::write_stamp::write_stamp;
use crate::archive_data::FanArchiveRow;
use crate::cooling_fan_rollup::FanArchiveMinuteSample;
use crate::database::archive_queries::{
  AggregatedArchiveBucket, ArchiveBucketTimestamp, ArchiveSeriesBounds, FanArchiveSeries,
  fill_archive_series,
};

const TABLE: &str = "FAN_ARCHIVE";

/// Write one archive interval's fan rows, all stamped `timestamp`, in a single
/// transaction: a partially written minute would show some fans dropping out of
/// the lane for a single bucket, which reads as a sensor glitch that never
/// happened.
pub async fn insert(
  database: &NativeDatabase,
  cancellation: NativeCancellation,
  rows: Vec<FanArchiveRow>,
  timestamp: DateTime<Utc>,
) -> Result<(), NativeDatabaseError> {
  if rows.is_empty() {
    return Ok(());
  }
  let (timestamp_text, timestamp_epoch_ms) = write_stamp(&timestamp);
  database
    .request_write(cancellation, move |context| {
      context.with_transaction(|transaction| {
        let connection = transaction.connection();
        let mut statement = connection
          .prepare(
            "INSERT INTO FAN_ARCHIVE \
             (id, source, rpm, timestamp, __hv_timestamp_epoch_ms) \
             VALUES (?, ?, ?, ?, ?)",
          )
          .map_err(|error| {
            NativeDatabaseError::duckdb("prepare the fan archive insert", error)
          })?;
        let first_id = transaction.next_id_range(TABLE, rows.len())?;
        for (offset, row) in rows.iter().enumerate() {
          transaction.check_cancelled()?;
          let id = first_id + offset as i64;
          statement
            .execute(params![
              id,
              row.source.as_str(),
              i64::from(row.rpm),
              timestamp_text.as_str(),
              timestamp_epoch_ms
            ])
            .map_err(|error| {
              NativeDatabaseError::duckdb("insert a fan archive row", error)
            })?;
        }
        Ok(())
      })
    })
    .await
}

/// Delete rows older than the Retention Period, returning how many went.
///
/// The minutes in `kept` stay, whatever their age.
pub async fn delete_old_data(
  database: &NativeDatabase,
  cancellation: NativeCancellation,
  retention_days: u32,
  kept: &[(DateTime<Utc>, DateTime<Utc>)],
) -> Result<u64, NativeDatabaseError> {
  let cutoff = Utc::now() - Duration::days(i64::from(retention_days));
  let kept = kept.to_vec();
  database
    .request_write(cancellation, move |context| {
      context.with_transaction(|transaction| {
        delete_expired_minutes(transaction, "FAN_ARCHIVE", &cutoff, &kept)
      })
    })
    .await
}

/// Every archived fan reading in `[start, end)`, oldest first, for the daily
/// rollup's own pass.
pub async fn select_fan_minutes_for_range(
  database: &NativeDatabase,
  cancellation: NativeCancellation,
  start: &DateTime<Utc>,
  end: &DateTime<Utc>,
) -> Result<Vec<FanArchiveMinuteSample>, NativeDatabaseError> {
  let (start_ms, end_ms) = (start.timestamp_millis(), end.timestamp_millis());
  let sql = format!(
    "SELECT timestamp, source, CAST(rpm AS BIGINT) AS rpm
     FROM FAN_ARCHIVE
     WHERE {FAN_EPOCH_MS} >= {start_ms} AND {FAN_EPOCH_MS} < {end_ms}
     ORDER BY timestamp ASC, id ASC"
  );
  database
    .request_read(cancellation, move |context| {
      context.check_cancelled()?;
      let mut statement = context.connection().prepare(&sql).map_err(|error| {
        NativeDatabaseError::duckdb("prepare the fan minute query", error)
      })?;
      let rows = statement
        .query_map([], |row| {
          Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, i64>(2)?,
          ))
        })
        .map_err(|error| NativeDatabaseError::duckdb("run the fan minute query", error))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| NativeDatabaseError::duckdb("decode a fan minute row", error))?;
      rows
        .into_iter()
        .map(|(timestamp, source, rpm)| {
          Ok(FanArchiveMinuteSample {
            timestamp: stored_text::datetime(TABLE, "timestamp", &timestamp)?,
            source,
            // The column is only ever written from a `u32`; clamp rather than
            // wrap if a hand-edited database ever carries a negative.
            rpm: rpm.max(0) as u32,
          })
        })
        .collect()
    })
    .await
}

/// Whether the one-minute fan archive currently holds any reading at all - the
/// evidence that separates "this machine has no readable fan" from "the daily
/// rollup has not summarized the fan yet" (#2022).
///
/// Deliberately unbounded in time: any archived reading is proof that the fan is
/// readable, and retention already removes the readings of a sensor that has been
/// gone long enough to be reported as absent honestly.
pub async fn has_any_reading(
  database: &NativeDatabase,
  cancellation: NativeCancellation,
) -> Result<bool, NativeDatabaseError> {
  database
    .request_read(cancellation, move |context| {
      context.check_cancelled()?;
      context
        .connection()
        .query_row("SELECT EXISTS(SELECT 1 FROM FAN_ARCHIVE)", [], |row| {
          row.get::<_, bool>(0)
        })
        .map_err(|error| {
          NativeDatabaseError::duckdb("look for any archived fan reading", error)
        })
    })
    .await
}

/// The most recent archived fan timestamp strictly before `before`.
///
/// `before` is the start of today in local time, so the answer only ever names a
/// *completed* day - see `cooling_fan_rollup::fan_rollup_is_behind` for why
/// today's readings must not count as evidence that the rollup fell behind.
pub async fn max_fan_archive_timestamp_before(
  database: &NativeDatabase,
  cancellation: NativeCancellation,
  before: &DateTime<Utc>,
) -> Result<Option<DateTime<Utc>>, NativeDatabaseError> {
  let before_ms = before.timestamp_millis();
  let sql =
    format!("SELECT MAX(timestamp) FROM FAN_ARCHIVE WHERE {FAN_EPOCH_MS} < {before_ms}");
  database
    .request_read(cancellation, move |context| {
      context.check_cancelled()?;
      let latest: Option<String> = context
        .connection()
        .query_row(&sql, [], |row| row.get(0))
        .map_err(|error| {
          NativeDatabaseError::duckdb("read the latest archived fan timestamp", error)
        })?;
      latest
        .map(|text| stored_text::datetime(TABLE, "timestamp", &text))
        .transpose()
    })
    .await
}

/// Every archived fan's average RPM over `[start, end]`, on the bucket grid of the
/// CPU series.
///
/// One round trip for every fan, grouped in Rust: the rows already arrive
/// ordered by source, and each source's buckets then go through the same
/// gap-filling every other archive series uses.
pub async fn select_fan_archive_series(
  database: &NativeDatabase,
  cancellation: NativeCancellation,
  start: &DateTime<Utc>,
  end: &DateTime<Utc>,
  bucket_width_ms: i64,
  bucket_timestamp: ArchiveBucketTimestamp,
) -> Result<Vec<FanArchiveSeries>, NativeDatabaseError> {
  let bounds = ArchiveSeriesBounds::new(start, end, bucket_width_ms, bucket_timestamp)
    .map_err(|source| NativeDatabaseError::ArchiveSeries { source })?;
  let (start_ms, end_ms) = (start.timestamp_millis(), end.timestamp_millis());
  let bucket = bucket_of_epoch(bucket_timestamp, FAN_EPOCH_MS, bucket_width_ms);
  let minute = minute_key(FAN_EPOCH_MS);
  let sql = format!(
    "SELECT source,
            {bucket} AS timestamp,
            AVG(CAST(rpm AS DOUBLE)) AS value,
            COUNT(DISTINCT {minute}) FILTER (rpm IS NOT NULL) AS minute_count
     FROM FAN_ARCHIVE
     WHERE {FAN_EPOCH_MS} BETWEEN {start_ms} AND {end_ms}
     GROUP BY source, 2
     ORDER BY source ASC, 2 ASC"
  );
  database
    .request_read(cancellation, move |context| {
      context.check_cancelled()?;
      let mut statement = context.connection().prepare(&sql).map_err(|error| {
        NativeDatabaseError::duckdb("prepare the fan series query", error)
      })?;
      let rows = statement
        .query_map([], |row| {
          Ok((
            row.get::<_, String>(0)?,
            AggregatedArchiveBucket {
              timestamp: row.get(1)?,
              value: row.get(2)?,
              minute_count: row.get(3)?,
            },
          ))
        })
        .map_err(|error| NativeDatabaseError::duckdb("run the fan series query", error))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| {
          NativeDatabaseError::duckdb("decode a fan series bucket", error)
        })?;

      let mut series: Vec<FanArchiveSeries> = Vec::new();
      let mut current: Vec<AggregatedArchiveBucket> = Vec::new();
      let mut current_source: Option<String> = None;
      for (source, bucket) in rows {
        if current_source.as_deref() != Some(source.as_str()) {
          if let Some(previous) = current_source.take() {
            series.push(FanArchiveSeries {
              source: previous,
              points: fill_archive_series(std::mem::take(&mut current), bounds),
            });
          }
          current_source = Some(source);
        }
        current.push(bucket);
      }
      if let Some(source) = current_source {
        series.push(FanArchiveSeries {
          source,
          points: fill_archive_series(current, bounds),
        });
      }
      Ok(series)
    })
    .await
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::database::test_database::{TestDatabase, utc};

  impl TestDatabase {
    async fn insert_fans(&self, at: DateTime<Utc>, fans: &[(&str, u32)]) {
      let rows = fans
        .iter()
        .map(|(source, rpm)| FanArchiveRow {
          source: (*source).to_owned(),
          rpm: *rpm,
        })
        .collect();
      insert(self, NativeCancellation::new(), rows, at)
        .await
        .unwrap();
    }

    /// The fans and their values in the minutes from `start` to `end`.
    async fn fan_minutes(
      &self,
      start: &str,
      end: &str,
    ) -> Vec<(String, Vec<Option<f64>>)> {
      let series = select_fan_archive_series(
        self,
        NativeCancellation::new(),
        &utc(start),
        &utc(end),
        60_000,
        ArchiveBucketTimestamp::Start,
      )
      .await
      .unwrap();
      series
        .into_iter()
        .map(|fan| {
          let values = fan.points.iter().map(|point| point.value).collect();
          (fan.source, values)
        })
        .collect()
    }

    async fn has_a_fan(&self) -> bool {
      has_any_reading(self, NativeCancellation::new())
        .await
        .unwrap()
    }

    async fn latest_before(&self, before: &str) -> Option<DateTime<Utc>> {
      max_fan_archive_timestamp_before(self, NativeCancellation::new(), &utc(before))
        .await
        .unwrap()
    }
  }

  #[tokio::test]
  async fn each_fan_has_its_own_series_with_gaps_and_real_zeros() {
    let database = TestDatabase::open().await;
    database
      .insert_fans(utc("2026-06-08T00:00:10Z"), &[("Fan 2", 0), ("Fan 1", 900)])
      .await;
    database
      .insert_fans(utc("2026-06-08T00:00:50Z"), &[("Fan 1", 1_100)])
      .await;
    database
      .insert_fans(utc("2026-06-08T00:02:10Z"), &[("Fan 1", 1_200)])
      .await;

    let found = database
      .fan_minutes("2026-06-08T00:00:00Z", "2026-06-08T00:02:59Z")
      .await;
    assert_eq!(
      found,
      vec![
        ("Fan 1".to_owned(), vec![Some(1_000.0), None, Some(1_200.0)]),
        ("Fan 2".to_owned(), vec![Some(0.0), None, None]),
      ]
    );
  }

  #[tokio::test]
  async fn a_series_includes_both_ends_of_its_range() {
    let database = TestDatabase::open().await;
    for (at, rpm) in [
      ("2026-06-07T23:59:59.999Z", 100),
      ("2026-06-08T00:00:00Z", 800),
      ("2026-06-08T00:01:00Z", 1_200),
      ("2026-06-08T00:01:00.001Z", 9_000),
    ] {
      database.insert_fans(utc(at), &[("Fan 1", rpm)]).await;
    }

    let found = database
      .fan_minutes("2026-06-08T00:00:00Z", "2026-06-08T00:01:00Z")
      .await;
    assert_eq!(
      found,
      vec![("Fan 1".to_owned(), vec![Some(800.0), Some(1_200.0)])]
    );
  }

  #[tokio::test]
  async fn a_machine_without_a_fan_has_no_series_and_no_reading() {
    let database = TestDatabase::open().await;
    database.insert_fans(Utc::now(), &[]).await;

    let found = database
      .fan_minutes("2026-06-08T00:00:00Z", "2026-06-08T00:01:00Z")
      .await;
    assert_eq!(found, Vec::new());
    assert!(!database.has_a_fan().await);
    assert_eq!(database.latest_before("2026-08-20T00:00:00Z").await, None);

    // A fan that stands still is a fan.
    database.insert_fans(Utc::now(), &[("Fan 1", 0)]).await;
    assert!(database.has_a_fan().await);
  }

  #[tokio::test]
  async fn the_minutes_of_a_range_do_not_include_its_end() {
    let database = TestDatabase::open().await;
    for (at, source, rpm) in [
      ("2026-08-14T23:59:59.999Z", "Fan 1", 100),
      ("2026-08-15T00:00:00Z", "Fan 1", 200),
      ("2026-08-15T23:59:59.999Z", "Fan 2", 300),
      ("2026-08-16T00:00:00Z", "Fan 1", 400),
    ] {
      database.insert_fans(utc(at), &[(source, rpm)]).await;
    }

    let found = select_fan_minutes_for_range(
      &database,
      NativeCancellation::new(),
      &utc("2026-08-15T00:00:00Z"),
      &utc("2026-08-16T00:00:00Z"),
    )
    .await
    .unwrap();

    let sample = |at: &str, source: &str, rpm| FanArchiveMinuteSample {
      timestamp: utc(at),
      source: source.to_owned(),
      rpm,
    };
    assert_eq!(
      found,
      vec![
        sample("2026-08-15T00:00:00Z", "Fan 1", 200),
        sample("2026-08-15T23:59:59.999Z", "Fan 2", 300),
      ]
    );
  }

  /// With the minutes of today, a machine that records its fans right now would
  /// look permanently behind.
  #[tokio::test]
  async fn the_latest_minute_is_the_one_before_the_bound() {
    let database = TestDatabase::open().await;
    for at in ["2026-08-19T23:59:59Z", "2026-08-20T00:00:00Z"] {
      database.insert_fans(utc(at), &[("Fan 1", 100)]).await;
    }

    assert_eq!(
      database.latest_before("2026-08-20T00:00:00Z").await,
      Some(utc("2026-08-19T23:59:59Z"))
    );
  }

  /// The minutes to keep are found by their instant. The order of the text would
  /// put the second spelling before the day.
  #[tokio::test]
  async fn a_cleanup_keeps_the_minutes_asked_for_however_they_are_spelled() {
    let database = TestDatabase::open().await;
    database
      .execute(
        "INSERT INTO FAN_ARCHIVE
         SELECT id, 'fan', 900, text, epoch_ms(instant) FROM (VALUES
           (1, '2026-09-01T00:01:00+00:00', TIMESTAMP '2026-09-01 00:01:00'),
           (2, '2026-09-01 00:02:00', TIMESTAMP '2026-09-01 00:02:00'),
           (3, '2026-09-02 00:00:00', TIMESTAMP '2026-09-02 00:00:00'),
           (4, '2026-08-45', NULL)
         ) AS minutes (id, text, instant)",
      )
      .await;
    database
      .insert_fans(Utc::now() + Duration::days(1), &[("fan", 900)])
      .await;

    let kept = [(utc("2026-09-01T00:00:00Z"), utc("2026-09-02T00:00:00Z"))];
    let deleted = delete_old_data(&database, NativeCancellation::new(), 0, &kept).await;

    assert_eq!(deleted.unwrap(), 2);
    let left = database
      .rows("SELECT id FROM FAN_ARCHIVE ORDER BY id", |row| {
        row.get::<_, i64>(0)
      })
      .await;
    assert_eq!(left, vec![1, 2, 5]);
  }
}
