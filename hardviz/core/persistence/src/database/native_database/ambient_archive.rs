//! The `AMBIENT_ARCHIVE` table: one row per ambient sensor and minute.

use chrono::{DateTime, Duration, Utc};
use duckdb::params;

use super::NativeDatabaseError;
use super::archive_sql::{
  AMBIENT_EPOCH_MS, DATA_EPOCH_MS, bucket_of_epoch, delete_expired_minutes, minute_key,
};
use super::binding::{required_real, sqlite_real_binding};
use super::runtime::{NativeCancellation, NativeDatabase};
use super::write_stamp::write_stamp;
use crate::archive_data::AmbientData;
use crate::database::archive_queries::{
  AggregatedAmbientBucket, AmbientArchiveSeries, ArchiveBucketTimestamp,
  ArchiveSeriesBounds, fill_ambient_archive_series,
};

const TABLE: &str = "AMBIENT_ARCHIVE";

/// One archive minute's ambient rows, all stamped with the cycle's own
/// `timestamp`, in a single transaction.
///
/// A minute with no usable reading writes no row: nothing here fills a gap, and
/// a NULL humidity stays NULL rather than becoming a measured 0%.
pub async fn insert(
  database: &NativeDatabase,
  cancellation: NativeCancellation,
  rows: Vec<AmbientData>,
  timestamp: DateTime<Utc>,
) -> Result<(), NativeDatabaseError> {
  if rows.is_empty() {
    return Ok(());
  }
  let (timestamp_text, timestamp_epoch_ms) = write_stamp(timestamp).await?;
  database
    .request_write(cancellation, move |context| {
      context.with_transaction(|transaction| {
        let connection = transaction.connection();
        let mut statement = connection
          .prepare(
            "INSERT INTO AMBIENT_ARCHIVE \
             (id, source, temperature, humidity, timestamp, __hv_timestamp_epoch_ms) \
             VALUES (?, ?, ?, ?, ?, ?)",
          )
          .map_err(|error| {
            NativeDatabaseError::duckdb("prepare the ambient archive insert", error)
          })?;
        let first_id = transaction.next_id_range(TABLE, rows.len())?;
        for (offset, row) in rows.iter().enumerate() {
          transaction.check_cancelled()?;
          let id = first_id + offset as i64;
          statement
            .execute(params![
              id,
              row.source.as_str(),
              required_real(TABLE, "temperature", f64::from(row.temperature))?,
              row
                .humidity
                .and_then(|humidity| { sqlite_real_binding(f64::from(humidity)) }),
              timestamp_text.as_str(),
              timestamp_epoch_ms
            ])
            .map_err(|error| {
              NativeDatabaseError::duckdb("insert an ambient archive row", error)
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
        delete_expired_minutes(transaction, TABLE, &cutoff, &kept)
      })
    })
    .await
}

/// The archived ambient temperature and its thermal delta over `[start, end]`, on
/// the bucket grid of the CPU series (#2046).
///
/// Samples are paired before they are aggregated: each side collapses to one
/// value per minute *before* the `LEFT JOIN`, so a bucket ΔT is the mean of
/// per-minute differences and never the difference of two independently
/// aggregated means, which differ whenever the two archives cover different
/// minutes. `AVG` skips NULLs, so an ambient minute with no CPU temperature
/// beside it still counts towards `ambient_avg` while dropping out of
/// `delta_avg`. See `docs/architecture/backend.md`.
///
/// A minute's ambient value is the unweighted mean across its sources: nothing
/// known about them would justify preferring one.
///
/// The readings and the labels are read in one transaction, because the lane
/// reads `sources` as evidence that a sensor contributed to this window, and two
/// independent reads could straddle an archive commit and report a label whose
/// rows the bucket query never saw.
pub async fn select_ambient_archive_series(
  database: &NativeDatabase,
  cancellation: NativeCancellation,
  start: &DateTime<Utc>,
  end: &DateTime<Utc>,
  bucket_width_ms: i64,
  bucket_timestamp: ArchiveBucketTimestamp,
) -> Result<AmbientArchiveSeries, NativeDatabaseError> {
  let bounds = ArchiveSeriesBounds::new(start, end, bucket_width_ms, bucket_timestamp)
    .map_err(|source| NativeDatabaseError::ArchiveSeries { source })?;
  let (start_ms, end_ms) = (start.timestamp_millis(), end.timestamp_millis());
  let ambient_minute_key = minute_key(AMBIENT_EPOCH_MS);
  let data_minute_key = minute_key(DATA_EPOCH_MS);
  let bucket =
    bucket_of_epoch(bucket_timestamp, "ambient.minute_epoch_ms", bucket_width_ms);
  let buckets_sql = format!(
    "WITH ambient AS (
       SELECT {ambient_minute_key} AS minute_key,
              MIN({AMBIENT_EPOCH_MS}) AS minute_epoch_ms,
              AVG(CAST(AMBIENT_ARCHIVE.temperature AS DOUBLE)) AS ambient_value
       FROM AMBIENT_ARCHIVE
       WHERE {AMBIENT_EPOCH_MS} BETWEEN {start_ms} AND {end_ms}
       GROUP BY minute_key
     ),
     cpu AS (
       SELECT {data_minute_key} AS minute_key,
              AVG(CAST(DATA_ARCHIVE.cpu_temperature_avg AS DOUBLE)) AS cpu_value
       FROM DATA_ARCHIVE
       WHERE {DATA_EPOCH_MS} BETWEEN {start_ms} AND {end_ms}
         AND DATA_ARCHIVE.cpu_temperature_avg IS NOT NULL
       GROUP BY minute_key
     )
     SELECT {bucket} AS timestamp,
            AVG(ambient.ambient_value) AS ambient_avg,
            AVG(cpu.cpu_value - ambient.ambient_value) AS delta_avg,
            COUNT(ambient.ambient_value) AS minute_count
     FROM ambient
     LEFT JOIN cpu ON cpu.minute_key = ambient.minute_key
     GROUP BY 1
     ORDER BY 1 ASC"
  );
  let sources_sql = format!(
    "SELECT DISTINCT source
     FROM AMBIENT_ARCHIVE
     WHERE {AMBIENT_EPOCH_MS} BETWEEN {start_ms} AND {end_ms}
     ORDER BY source ASC"
  );

  database
    .request_read(cancellation, move |context| {
      context.with_transaction(|transaction| {
        let connection = transaction.connection();
        let mut statement = connection.prepare(&buckets_sql).map_err(|error| {
          NativeDatabaseError::duckdb("prepare the ambient series query", error)
        })?;
        let rows = statement
          .query_map([], |row| {
            Ok(AggregatedAmbientBucket {
              timestamp: row.get(0)?,
              ambient_avg: row.get(1)?,
              delta_avg: row.get(2)?,
              minute_count: row.get(3)?,
            })
          })
          .map_err(|error| {
            NativeDatabaseError::duckdb("run the ambient series query", error)
          })?
          .collect::<Result<Vec<_>, _>>()
          .map_err(|error| {
            NativeDatabaseError::duckdb("decode an ambient series bucket", error)
          })?;

        transaction.check_cancelled()?;
        let mut statement = connection.prepare(&sources_sql).map_err(|error| {
          NativeDatabaseError::duckdb("prepare the ambient source query", error)
        })?;
        let sources = statement
          .query_map([], |row| row.get::<_, String>(0))
          .map_err(|error| {
            NativeDatabaseError::duckdb("run the ambient source query", error)
          })?
          .collect::<Result<Vec<_>, _>>()
          .map_err(|error| {
            NativeDatabaseError::duckdb("decode an ambient source label", error)
          })?;

        Ok(AmbientArchiveSeries {
          sources,
          buckets: fill_ambient_archive_series(rows, bounds),
        })
      })
    })
    .await
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::database::test_database::{TestDatabase, utc};

  impl TestDatabase {
    async fn insert_cpu_temperature(&self, at: &str, temperature: f32) {
      self.insert_idle_minute(utc(at), temperature).await;
    }

    async fn ambient_series(
      &self,
      start: &str,
      end: &str,
      bucket_width_ms: i64,
    ) -> AmbientArchiveSeries {
      select_ambient_archive_series(
        self,
        NativeCancellation::new(),
        &utc(start),
        &utc(end),
        bucket_width_ms,
        ArchiveBucketTimestamp::Start,
      )
      .await
      .unwrap()
    }

    /// One bucket over the minutes the tests below write into.
    async fn ambient_bucket(&self) -> (Option<f64>, Option<f64>) {
      let series = self
        .ambient_series("2026-06-08T00:00:00Z", "2026-06-08T00:04:59Z", 300_000)
        .await;
      assert_eq!(series.buckets.len(), 1);
      (series.buckets[0].ambient_avg, series.buckets[0].delta_avg)
    }
  }

  const MINUTE_0: &str = "2026-06-08T00:00:10Z";
  const MINUTE_1: &str = "2026-06-08T00:01:10Z";
  const MINUTE_2: &str = "2026-06-08T00:02:10Z";
  const MINUTE_3: &str = "2026-06-08T00:03:10Z";

  #[tokio::test]
  async fn each_sensor_gets_its_own_row_for_the_same_minute() {
    let database = TestDatabase::open().await;
    let row = |source: &str, temperature, humidity| AmbientData {
      source: source.to_owned(),
      temperature,
      humidity,
    };
    let rows = vec![
      row("Living room", 24.5, Some(48.0)),
      row("Desk", 26.0, None),
      row("Window", 20.0, Some(f32::NAN)),
    ];
    insert(&database, NativeCancellation::new(), rows, utc(MINUTE_0))
      .await
      .unwrap();

    let stored = database
      .rows(
        "SELECT source, temperature, humidity, timestamp
         FROM AMBIENT_ARCHIVE ORDER BY source",
        |row| {
          Ok((
            row.get::<_, String>(0)?,
            row.get::<_, f64>(1)?,
            row.get::<_, Option<f64>>(2)?,
            row.get::<_, String>(3)?,
          ))
        },
      )
      .await;
    let at = || "2026-06-08T00:00:10+00:00".to_owned();
    assert_eq!(
      stored,
      vec![
        ("Desk".to_owned(), 26.0, None, at()),
        ("Living room".to_owned(), 24.5, Some(48.0), at()),
        ("Window".to_owned(), 20.0, None, at()),
      ]
    );
  }

  #[tokio::test]
  async fn a_minute_without_a_usable_temperature_writes_no_row() {
    let database = TestDatabase::open().await;
    insert(
      &database,
      NativeCancellation::new(),
      Vec::new(),
      utc(MINUTE_0),
    )
    .await
    .unwrap();

    let rows = [25.0, f32::NAN]
      .map(|temperature| AmbientData {
        source: "Desk".to_owned(),
        temperature,
        humidity: None,
      })
      .to_vec();
    let refused = insert(&database, NativeCancellation::new(), rows, utc(MINUTE_0)).await;

    assert!(matches!(
      refused,
      Err(NativeDatabaseError::NotANumberInRequiredColumn {
        table: "AMBIENT_ARCHIVE",
        column: "temperature"
      })
    ));
    assert_eq!(database.count(TABLE).await, 0);
  }

  /// An average over the rows would answer 30.0 instead of 32.5.
  #[tokio::test]
  async fn the_sensors_of_a_minute_are_averaged_before_the_bucket() {
    let database = TestDatabase::open().await;
    database.insert_ambient(utc(MINUTE_0), "Desk", 20.0).await;
    database.insert_ambient(utc(MINUTE_0), "Window", 30.0).await;
    database.insert_ambient(utc(MINUTE_1), "Desk", 40.0).await;
    database.insert_cpu_temperature(MINUTE_0, 65.0).await;
    database.insert_cpu_temperature(MINUTE_1, 60.0).await;

    // The deltas of the minutes are 65 - 25 and 60 - 40.
    assert_eq!(database.ambient_bucket().await, (Some(32.5), Some(30.0)));
  }

  /// Minute 1 has only an ambient reading and minute 2 only a CPU temperature.
  /// The difference of the two averages would be 68 - 26 instead of 36.
  #[tokio::test]
  async fn a_delta_is_the_mean_of_the_minutes_with_both_readings() {
    let database = TestDatabase::open().await;
    database.insert_ambient(utc(MINUTE_0), "Desk", 20.0).await;
    database.insert_cpu_temperature(MINUTE_0, 60.0).await;
    database.insert_ambient(utc(MINUTE_1), "Desk", 32.0).await;
    database.insert_cpu_temperature(MINUTE_2, 86.0).await;
    database.insert_ambient(utc(MINUTE_3), "Desk", 26.0).await;
    database.insert_cpu_temperature(MINUTE_3, 58.0).await;

    assert_eq!(database.ambient_bucket().await, (Some(26.0), Some(36.0)));
  }

  #[tokio::test]
  async fn a_bucket_nobody_recorded_is_a_gap() {
    let database = TestDatabase::open().await;
    database.insert_ambient(utc(MINUTE_0), "Desk", 20.0).await;
    database.insert_cpu_temperature(MINUTE_0, 60.0).await;
    database.insert_ambient(utc(MINUTE_3), "Desk", 22.0).await;

    let series = database
      .ambient_series("2026-06-08T00:00:00Z", "2026-06-08T00:03:59Z", 60_000)
      .await;
    let found: Vec<_> = series
      .buckets
      .iter()
      .map(|bucket| (bucket.ambient_avg, bucket.delta_avg))
      .collect();
    assert_eq!(
      found,
      vec![
        (Some(20.0), Some(40.0)),
        (None, None),
        (None, None),
        (Some(22.0), None),
      ]
    );
  }

  #[tokio::test]
  async fn the_sensors_of_the_range_are_listed_once_and_sorted() {
    let database = TestDatabase::open().await;
    database.insert_ambient(utc(MINUTE_0), "Window", 21.0).await;
    database.insert_ambient(utc(MINUTE_0), "Desk", 20.0).await;
    database.insert_ambient(utc(MINUTE_1), "Desk", 20.5).await;
    database
      .insert_ambient(utc("2026-06-07T23:00:10Z"), "Balcony", 15.0)
      .await;

    let sources = async |start, end| {
      let series = database.ambient_series(start, end, 300_000).await;
      series.sources
    };
    assert_eq!(
      sources("2026-06-08T00:00:00Z", "2026-06-08T00:04:59Z").await,
      ["Desk", "Window"]
    );
    assert!(
      sources("2026-06-09T00:00:00Z", "2026-06-09T00:04:59Z")
        .await
        .is_empty()
    );
  }

  #[tokio::test]
  async fn a_cleanup_keeps_the_retention_period_and_the_minutes_asked_for() {
    let database = TestDatabase::open().await;
    let now = Utc::now();
    for days in [40, 35, 31, 29] {
      let at = now - Duration::days(days);
      database.insert_ambient(at, &days.to_string(), 20.0).await;
    }

    let kept = [(now - Duration::days(36), now - Duration::days(34))];
    let deleted = delete_old_data(&database, NativeCancellation::new(), 30, &kept).await;

    assert_eq!(deleted.unwrap(), 2);
    let left = database
      .rows("SELECT source FROM AMBIENT_ARCHIVE ORDER BY id", |row| {
        row.get::<_, String>(0)
      })
      .await;
    assert_eq!(left, ["35", "29"]);
  }
}
