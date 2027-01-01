//! The `GPU_DATA_ARCHIVE` table: one row per GPU and minute.
//!
//! GPU series stay **name-based** and `gpu_id` stays an opaque stored value:
//! ADR 0019 keeps the archived name as the subject a user picked, and two
//! adapters that once reported the same name are already one archived subject.
//! Nothing here reconstructs a live inventory id or splits history by one.

use chrono::{DateTime, Duration, Utc};
use duckdb::params;
use duckdb::types::Value;

use super::NativeDatabaseError;
use super::data_archive::{tagged_reading_placeholder, union_member_expression};
use super::metadata::quote_identifier;
use super::process_stats::timestamp_text;
use super::runtime::{NativeCancellation, NativeDatabase};
use super::series::{EPOCH_COLUMN, NativeSeriesQuery, NativeSeriesWindow, select_series};
use super::write_stamp::write_stamp;
use crate::archive_data::GpuData;
use crate::database::archive_queries::{
  ArchiveSeriesPoint, GpuArchiveColumn, format_datetime,
};

const TABLE: &str = "GPU_DATA_ARCHIVE";

/// The measurement columns written from `Option<f32>`, which the schema holds as
/// `UNION(i BIGINT, r DOUBLE)` for the reason in [`super::data_archive`]. The
/// others are written from `Option<i32>` and are a BIGINT.
const TAGGED_COLUMNS: [&str; 4] =
  ["usage_avg", "usage_max", "usage_min", "temperature_avg"];

pub(super) fn value_expression(column: &str) -> String {
  if TAGGED_COLUMNS.contains(&column) {
    union_member_expression(column)
  } else {
    format!("CAST({} AS DOUBLE)", quote_identifier(column))
  }
}

/// Insert one archived GPU minute - see [`super::data_archive::insert`] for the
/// shared instant, the stored timestamp bytes and the derived epoch key.
pub async fn insert(
  database: &NativeDatabase,
  cancellation: NativeCancellation,
  data: GpuData,
  timestamp: DateTime<Utc>,
) -> Result<(), NativeDatabaseError> {
  let readings = [
    ("usage_avg", data.usage_avg),
    ("usage_max", data.usage_max),
    ("usage_min", data.usage_min),
    ("temperature_avg", data.temperature_avg),
  ];
  let counts = [
    ("temperature_max", data.temperature_max),
    ("temperature_min", data.temperature_min),
    ("dedicated_memory_avg", data.dedicated_memory_avg),
    ("dedicated_memory_max", data.dedicated_memory_max),
    ("dedicated_memory_min", data.dedicated_memory_min),
    ("core_clock_avg", data.core_clock_avg),
    ("core_clock_max", data.core_clock_max),
    ("core_clock_min", data.core_clock_min),
    ("memory_clock_avg", data.memory_clock_avg),
    ("memory_clock_max", data.memory_clock_max),
    ("memory_clock_min", data.memory_clock_min),
  ];

  let mut columns = vec!["id".to_owned(), "gpu_id".to_owned(), "gpu_name".to_owned()];
  let mut placeholders = vec!["?".to_owned(), "?".to_owned(), "?".to_owned()];
  let mut parameters = vec![
    data.gpu_id.map_or(Value::Null, Value::Text),
    Value::Text(data.gpu_name),
  ];
  for (column, reading) in readings {
    columns.push(quote_identifier(column));
    match reading {
      // An absent reading stays a NULL column rather than becoming a union of a
      // NULL member.
      Some(reading) => {
        placeholders.push(tagged_reading_placeholder(reading, &mut parameters));
      }
      None => placeholders.push("NULL".to_owned()),
    }
  }
  for (column, count) in counts {
    columns.push(quote_identifier(column));
    placeholders.push("?".to_owned());
    parameters.push(count.map_or(Value::Null, |count| Value::BigInt(i64::from(count))));
  }
  columns.push("\"timestamp\"".to_owned());
  placeholders.push("?".to_owned());
  columns.push(quote_identifier(EPOCH_COLUMN));
  placeholders.push("?".to_owned());

  let sql = format!(
    "INSERT INTO {TABLE} ({}) VALUES ({})",
    columns.join(", "),
    placeholders.join(", ")
  );
  let (stamp, epoch_milliseconds) = write_stamp(&timestamp);
  database
    .request_write(cancellation, move |context| {
      context.with_transaction(|transaction| {
        let id = transaction.next_id(TABLE)?;
        let mut bound = Vec::with_capacity(parameters.len() + 3);
        bound.push(Value::BigInt(id));
        bound.extend(parameters.iter().cloned());
        bound.push(Value::Text(stamp.clone()));
        bound.push(Value::BigInt(epoch_milliseconds));
        transaction
          .connection()
          .execute(&sql, duckdb::params_from_iter(bound))
          .map_err(|error| {
            NativeDatabaseError::duckdb("insert a GPU archive row", error)
          })?;
        Ok(())
      })
    })
    .await
}

/// Delete rows older than the Retention Period, returning how many went.
pub async fn delete_old_data(
  database: &NativeDatabase,
  cancellation: NativeCancellation,
  retention_days: u32,
) -> Result<u64, NativeDatabaseError> {
  let bound = timestamp_text(&(Utc::now() - Duration::days(i64::from(retention_days))));
  database
    .request_write(cancellation, move |context| {
      context.with_transaction(|transaction| {
        let deleted = transaction
          .connection()
          .execute(
            &format!("DELETE FROM {TABLE} WHERE \"timestamp\" < ?"),
            params![bound.as_str()],
          )
          .map_err(|error| {
            NativeDatabaseError::duckdb("delete expired GPU archive rows", error)
          })?;
        Ok(deleted as u64)
      })
    })
    .await
}

/// Move the history of one GPU name to another, returning how many rows moved.
pub async fn rename_gpu_name(
  database: &NativeDatabase,
  cancellation: NativeCancellation,
  from: &str,
  to: &str,
) -> Result<u64, NativeDatabaseError> {
  let (from, to) = (from.to_owned(), to.to_owned());
  database
    .request_write(cancellation, move |context| {
      context.with_transaction(|transaction| {
        let renamed = transaction
          .connection()
          .execute(
            &format!("UPDATE {TABLE} SET gpu_name = ? WHERE gpu_name = ?"),
            params![to.as_str(), from.as_str()],
          )
          .map_err(|error| {
            NativeDatabaseError::duckdb("rename a GPU archive subject", error)
          })?;
        Ok(renamed as u64)
      })
    })
    .await
}

/// One column of one GPU over a range, as one point per bucket.
///
/// `gpu_name` is matched by its exact stored bytes, including an embedded NUL.
pub async fn select_gpu_archive_series(
  database: &NativeDatabase,
  cancellation: NativeCancellation,
  column: GpuArchiveColumn,
  gpu_name: &str,
  window: NativeSeriesWindow<'_>,
) -> Result<Vec<ArchiveSeriesPoint>, NativeDatabaseError> {
  let bounds = window.bounds()?;
  let query = NativeSeriesQuery {
    table: TABLE,
    value_expression: value_expression(column.sql()),
    aggregation: column.aggregation(),
    predicate: "gpu_name = ? AND \"timestamp\" BETWEEN ? AND ?".to_owned(),
    parameters: vec![
      Value::Text(gpu_name.to_owned()),
      Value::Text(format_datetime(window.start)),
      Value::Text(format_datetime(window.end)),
    ],
    bucket_timestamp: window.bucket_timestamp,
    bucket_width_ms: window.bucket_width_ms,
  };
  select_series(database, cancellation, query, bounds).await
}

/// The names with a history, in byte order.
///
/// `'Unknown'` is left out: it is a stored value that names no adapter.
pub async fn select_gpu_names(
  database: &NativeDatabase,
  cancellation: NativeCancellation,
) -> Result<Vec<String>, NativeDatabaseError> {
  database
    .request_read(cancellation, move |context| {
      context.check_cancelled()?;
      let mut statement = context
        .connection()
        .prepare(
          "SELECT DISTINCT gpu_name
           FROM GPU_DATA_ARCHIVE
           WHERE gpu_name IS NOT NULL
             AND gpu_name != 'Unknown'
           ORDER BY gpu_name ASC",
        )
        .map_err(|error| {
          NativeDatabaseError::duckdb("prepare the GPU name query", error)
        })?;
      statement
        .query_map([], |row| row.get::<_, String>(0))
        .map_err(|error| NativeDatabaseError::duckdb("run the GPU name query", error))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| NativeDatabaseError::duckdb("decode a GPU name", error))
    })
    .await
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::database::archive_queries::ArchiveBucketTimestamp;
  use crate::database::test_database::{TestDatabase, utc};

  #[test]
  fn single_class_gpu_columns_convert_instead_of_extracting_a_member() {
    assert_eq!(
      value_expression("usage_avg"),
      "COALESCE(CAST(union_extract(\"usage_avg\", 'i') AS DOUBLE), \
       union_extract(\"usage_avg\", 'r'))"
    );
    assert_eq!(
      value_expression("dedicated_memory_max"),
      "CAST(\"dedicated_memory_max\" AS DOUBLE)"
    );
  }

  /// A GPU minute whose readings are `first`, `first + 1` and so on, in the
  /// order of the columns.
  fn numbered(gpu_name: &str, first: i32) -> GpuData {
    GpuData {
      gpu_id: None,
      gpu_name: gpu_name.to_owned(),
      usage_avg: Some(first as f32),
      usage_max: Some((first + 1) as f32),
      usage_min: Some((first + 2) as f32),
      temperature_avg: Some((first + 3) as f32),
      temperature_max: Some(first + 4),
      temperature_min: Some(first + 5),
      dedicated_memory_avg: Some(first + 6),
      dedicated_memory_max: Some(first + 7),
      dedicated_memory_min: Some(first + 8),
      core_clock_avg: Some(first + 9),
      core_clock_max: Some(first + 10),
      core_clock_min: Some(first + 11),
      memory_clock_avg: Some(first + 12),
      memory_clock_max: Some(first + 13),
      memory_clock_min: Some(first + 14),
    }
  }

  impl TestDatabase {
    async fn insert_gpu(&self, at: &str, data: GpuData) {
      insert(self, NativeCancellation::new(), data, utc(at))
        .await
        .unwrap();
    }

    /// One bucket over the five minutes the tests below write into.
    async fn gpu_bucket(
      &self,
      column: GpuArchiveColumn,
      gpu_name: &str,
    ) -> ArchiveSeriesPoint {
      let window = NativeSeriesWindow {
        start: &utc("2026-06-08T00:00:00Z"),
        end: &utc("2026-06-08T00:04:59Z"),
        bucket_width_ms: 300_000,
        bucket_timestamp: ArchiveBucketTimestamp::Start,
      };
      let series = select_gpu_archive_series(
        self,
        NativeCancellation::new(),
        column,
        gpu_name,
        window,
      )
      .await
      .unwrap();
      series.into_iter().next().unwrap()
    }

    async fn gpu_names(&self) -> Vec<String> {
      select_gpu_names(self, NativeCancellation::new())
        .await
        .unwrap()
    }
  }

  #[tokio::test]
  async fn every_column_answers_with_its_own_reading() {
    let database = TestDatabase::open().await;
    database
      .insert_gpu("2026-06-08T00:00:10Z", numbered("GPU", 1))
      .await;

    let columns = [
      GpuArchiveColumn::UsageAvg,
      GpuArchiveColumn::UsageMax,
      GpuArchiveColumn::UsageMin,
      GpuArchiveColumn::TemperatureAvg,
      GpuArchiveColumn::TemperatureMax,
      GpuArchiveColumn::TemperatureMin,
      GpuArchiveColumn::DedicatedMemoryAvg,
      GpuArchiveColumn::DedicatedMemoryMax,
      GpuArchiveColumn::DedicatedMemoryMin,
      GpuArchiveColumn::CoreClockAvg,
      GpuArchiveColumn::CoreClockMax,
      GpuArchiveColumn::CoreClockMin,
      GpuArchiveColumn::MemoryClockAvg,
      GpuArchiveColumn::MemoryClockMax,
      GpuArchiveColumn::MemoryClockMin,
    ];
    for (index, column) in columns.into_iter().enumerate() {
      let found = database.gpu_bucket(column, "GPU").await;
      assert_eq!(found.value, Some(index as f64 + 1.0), "{}", column.sql());
    }
  }

  #[tokio::test]
  async fn a_series_has_the_minutes_of_one_name_whichever_adapter_reported_it() {
    let database = TestDatabase::open().await;
    let from = |gpu_id: &str, data: GpuData| GpuData {
      gpu_id: Some(gpu_id.to_owned()),
      ..data
    };
    let first = from("adapter-1", numbered("GPU A", 40));
    let second = from("adapter-2", numbered("GPU A", 70));
    database.insert_gpu("2026-06-08T00:00:10Z", first).await;
    database.insert_gpu("2026-06-08T00:01:10Z", second).await;
    database
      .insert_gpu("2026-06-08T00:01:10Z", numbered("GPU B", 99))
      .await;

    for (column, expected) in [
      (GpuArchiveColumn::UsageAvg, 55.0),
      (GpuArchiveColumn::UsageMax, 71.0),
      (GpuArchiveColumn::UsageMin, 42.0),
    ] {
      let found = database.gpu_bucket(column, "GPU A").await;
      assert_eq!(found.value, Some(expected), "{}", column.sql());
    }
  }

  #[tokio::test]
  async fn a_minute_counts_once_however_often_it_was_recorded() {
    let database = TestDatabase::open().await;
    let without_usage = GpuData {
      usage_avg: None,
      ..numbered("GPU", 1)
    };
    for (at, data) in [
      ("2026-06-08T00:00:10Z", numbered("GPU", 40)),
      ("2026-06-08T00:00:10Z", numbered("GPU", 70)),
      ("2026-06-08T00:01:10Z", numbered("GPU", 10)),
      ("2026-06-08T00:01:30Z", numbered("GPU", 10)),
      ("2026-06-08T00:02:10Z", without_usage),
    ] {
      database.insert_gpu(at, data).await;
    }

    let found = database.gpu_bucket(GpuArchiveColumn::UsageAvg, "GPU").await;
    assert_eq!(found.minute_count, 2);
  }

  #[tokio::test]
  async fn a_nan_does_not_hide_the_reading_beside_it() {
    let database = TestDatabase::open().await;
    let nan = GpuData {
      usage_avg: Some(f32::NAN),
      temperature_max: None,
      ..numbered("GPU", 1)
    };
    database.insert_gpu("2026-06-08T00:00:10Z", nan).await;
    assert_eq!(
      database
        .gpu_bucket(GpuArchiveColumn::UsageAvg, "GPU")
        .await
        .value,
      None
    );

    database
      .insert_gpu("2026-06-08T00:01:10Z", numbered("GPU", 30))
      .await;
    for (column, expected, minutes) in [
      (GpuArchiveColumn::UsageAvg, 30.0, 1),
      (GpuArchiveColumn::TemperatureMax, 34.0, 0),
    ] {
      let found = database.gpu_bucket(column, "GPU").await;
      assert_eq!((found.value, found.minute_count), (Some(expected), minutes));
    }
  }

  #[tokio::test]
  async fn the_names_are_listed_once_without_the_unknown_one() {
    let database = TestDatabase::open().await;
    for name in ["GPU B", "a\0b", "GPU A", "Unknown", "GPU B"] {
      database
        .insert_gpu("2026-06-08T00:00:10Z", numbered(name, 1))
        .await;
    }

    assert_eq!(database.gpu_names().await, ["GPU A", "GPU B", "a\0b"]);
  }

  #[tokio::test]
  async fn a_rename_moves_only_the_rows_of_that_exact_name() {
    let database = TestDatabase::open().await;
    for name in ["GPU", "GPU", "GPU 2"] {
      database
        .insert_gpu("2026-06-08T00:00:10Z", numbered(name, 1))
        .await;
    }

    let renamed =
      rename_gpu_name(&database, NativeCancellation::new(), "GPU", "GPU 3").await;

    assert_eq!(renamed.unwrap(), 2);
    assert_eq!(database.gpu_names().await, ["GPU 2", "GPU 3"]);
  }

  #[tokio::test]
  async fn a_cleanup_deletes_what_is_older_than_the_retention_period() {
    let database = TestDatabase::open().await;
    for (name, days) in [("expired", 31), ("kept", 29)] {
      let at = Utc::now() - Duration::days(days);
      insert(&database, NativeCancellation::new(), numbered(name, 1), at)
        .await
        .unwrap();
    }

    let deleted = delete_old_data(&database, NativeCancellation::new(), 30).await;

    assert_eq!(deleted.unwrap(), 1);
    assert_eq!(database.gpu_names().await, ["kept"]);
  }
}
