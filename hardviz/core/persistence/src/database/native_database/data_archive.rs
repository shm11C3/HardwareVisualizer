//! The `DATA_ARCHIVE` table: one row per minute with the readings of the whole
//! machine.

use chrono::{DateTime, Duration, Utc};
use duckdb::types::Value;

use super::NativeDatabaseError;
use super::archive_sql::delete_expired_minutes;
use super::binding::real_binding;
use super::metadata::quote_identifier;
use super::runtime::{NativeCancellation, NativeDatabase};
use super::series::{EPOCH_COLUMN, NativeSeriesQuery, NativeSeriesWindow, select_series};
use super::write_stamp::write_stamp;
use crate::archive_data::HardwareArchiveRow;
use crate::database::archive_queries::{
  ArchiveSeriesPoint, DataArchiveColumn, format_datetime,
};

const TABLE: &str = "DATA_ARCHIVE";

/// The measurement columns the schema holds as `UNION(i BIGINT, r DOUBLE)`.
///
/// 1.x declared them INTEGER in SQLite and wrote `Option<f32>` into them, so its
/// database held integers and reals in one column, and a converted one still
/// does. Every other measurement column is a DOUBLE.
const TAGGED_COLUMNS: [&str; 6] = [
  "cpu_avg", "cpu_max", "cpu_min", "ram_avg", "ram_max", "ram_min",
];

/// A tagged column as a DOUBLE, whichever member holds the value.
pub(super) fn union_member_expression(column: &str) -> String {
  let name = quote_identifier(column);
  format!(
    "COALESCE(CAST(union_extract({name}, 'i') AS DOUBLE), union_extract({name}, 'r'))"
  )
}

pub(super) fn value_expression(column: &str) -> String {
  if TAGGED_COLUMNS.contains(&column) {
    union_member_expression(column)
  } else {
    quote_identifier(column)
  }
}

/// The integer a reading in a tagged column is stored as, if it is one exactly.
/// `-0.0` is the integer 0.
///
/// This is the rule of an INTEGER column in SQLite, kept so that the new rows
/// have the same form as the converted ones.
pub(super) fn exact_integer(value: f64) -> Option<i64> {
  if !(-9_223_372_036_854_775_808.0..9_223_372_036_854_775_808.0).contains(&value) {
    return None;
  }
  let candidate = value as i64;
  (candidate as f64 == value).then_some(candidate)
}

/// The placeholder and bound parameter for one reading going into a tagged
/// column, under the rule above.
///
/// A NaN is an absent reading (see [`super::binding`]). `±Infinity` is a value.
pub(super) fn tagged_reading_placeholder(
  reading: f32,
  parameters: &mut Vec<Value>,
) -> String {
  let Some(value) = real_binding(f64::from(reading)) else {
    return "NULL".to_owned();
  };
  match exact_integer(value) {
    Some(integer) => {
      parameters.push(Value::BigInt(integer));
      "union_value(i := CAST(? AS BIGINT))".to_owned()
    }
    None => {
      parameters.push(Value::Double(value));
      "union_value(r := CAST(? AS DOUBLE))".to_owned()
    }
  }
}

/// Insert one archived minute, stamped with the write cycle's own `timestamp`.
///
/// Every table of the cycle gets the same instant, so the rows of one snapshot
/// never land in adjacent buckets.
pub async fn insert(
  database: &NativeDatabase,
  cancellation: NativeCancellation,
  row: HardwareArchiveRow,
  timestamp: DateTime<Utc>,
) -> Result<(), NativeDatabaseError> {
  let measurements = [
    ("cpu_avg", row.cpu.avg),
    ("cpu_max", row.cpu.max),
    ("cpu_min", row.cpu.min),
    ("ram_avg", row.memory.avg),
    ("ram_max", row.memory.max),
    ("ram_min", row.memory.min),
    ("cpu_temperature_avg", row.cpu_temperature.avg),
    ("cpu_temperature_max", row.cpu_temperature.max),
    ("cpu_temperature_min", row.cpu_temperature.min),
    ("cpu_power_avg", row.cpu_power.avg),
    ("cpu_power_max", row.cpu_power.max),
    ("cpu_power_min", row.cpu_power.min),
    ("gpu_power_avg", row.gpu_power.avg),
    ("gpu_power_max", row.gpu_power.max),
    ("gpu_power_min", row.gpu_power.min),
    ("ane_power_avg", row.ane_power.avg),
    ("ane_power_max", row.ane_power.max),
    ("ane_power_min", row.ane_power.min),
    ("package_power_avg", row.package_power.avg),
    ("package_power_max", row.package_power.max),
    ("package_power_min", row.package_power.min),
  ];

  let mut columns = vec!["id".to_owned()];
  let mut placeholders = vec!["?".to_owned()];
  let mut parameters = Vec::new();
  for (column, reading) in measurements {
    columns.push(quote_identifier(column));
    placeholders.push(reading_placeholder(column, reading, &mut parameters));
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
            NativeDatabaseError::duckdb("insert a hardware archive row", error)
          })?;
        Ok(())
      })
    })
    .await
}

/// An absent reading is written as a literal `NULL` rather than as a bound
/// parameter, because a tagged column's non-null values go in through
/// `union_value` and a NULL union is not a union of a NULL member.
///
/// A NaN reading is absent too (see [`super::binding`]).
fn reading_placeholder(
  column: &str,
  reading: Option<f32>,
  parameters: &mut Vec<Value>,
) -> String {
  let Some(reading) = reading else {
    return "NULL".to_owned();
  };
  if TAGGED_COLUMNS.contains(&column) {
    return tagged_reading_placeholder(reading, parameters);
  }
  let Some(value) = real_binding(f64::from(reading)) else {
    return "NULL".to_owned();
  };
  // A negative zero is stored as a plain one, as in the converted rows.
  parameters.push(Value::Double(if value == 0.0 { 0.0 } else { value }));
  "?".to_owned()
}

/// Delete rows older than the Retention Period, returning how many went.
///
/// The comparison is byte-wise on the stored text.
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

/// One column over a range, as one point per bucket.
///
/// The rows are found by a byte-wise comparison of their stored text and put in
/// their bucket by the derived epoch key.
pub async fn select_data_archive_series(
  database: &NativeDatabase,
  cancellation: NativeCancellation,
  column: DataArchiveColumn,
  window: NativeSeriesWindow<'_>,
) -> Result<Vec<ArchiveSeriesPoint>, NativeDatabaseError> {
  let bounds = window.bounds()?;
  let query = NativeSeriesQuery {
    table: TABLE,
    value_expression: value_expression(column.sql()),
    shares_minutes: false,
    aggregation: column.aggregation(),
    predicate: "\"timestamp\" BETWEEN ? AND ?".to_owned(),
    parameters: vec![
      Value::Text(format_datetime(window.start)),
      Value::Text(format_datetime(window.end)),
    ],
    bucket_timestamp: window.bucket_timestamp,
    bucket_width_ms: window.bucket_width_ms,
  };
  select_series(database, cancellation, query, bounds).await
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::archive_data::HardwareData;
  use crate::database::archive_queries::{ArchiveBucketTimestamp, ArchiveSeriesError};
  use crate::database::test_database::{TestDatabase, empty_minute, steady, utc};

  #[test]
  fn only_the_mixed_class_columns_extract_union_members() {
    assert_eq!(
      value_expression("cpu_avg"),
      "COALESCE(CAST(union_extract(\"cpu_avg\", 'i') AS DOUBLE), \
       union_extract(\"cpu_avg\", 'r'))"
    );
    assert_eq!(
      value_expression("cpu_temperature_avg"),
      "\"cpu_temperature_avg\""
    );
  }

  #[test]
  fn a_missing_reading_is_a_null_column_not_a_union_of_null() {
    let mut parameters = Vec::new();
    assert_eq!(
      reading_placeholder("cpu_avg", None, &mut parameters),
      "NULL"
    );
    assert!(parameters.is_empty());
    assert_eq!(
      reading_placeholder("cpu_avg", Some(0.5), &mut parameters),
      "union_value(r := CAST(? AS DOUBLE))"
    );
    assert_eq!(parameters, vec![Value::Double(0.5)]);
  }

  #[test]
  fn a_whole_reading_in_a_tagged_column_is_stored_as_an_integer() {
    let mut parameters = Vec::new();
    assert_eq!(
      reading_placeholder("cpu_avg", Some(-0.0), &mut parameters),
      "union_value(i := CAST(? AS BIGINT))"
    );
    assert_eq!(parameters, vec![Value::BigInt(0)]);

    assert_eq!(exact_integer(2.0), Some(2));
    assert_eq!(exact_integer(-0.0), Some(0));
    assert_eq!(exact_integer(0.5), None);
    assert_eq!(exact_integer(f64::from(f32::MAX)), None);
    assert_eq!(exact_integer(f64::NAN), None);
    assert_eq!(exact_integer(f64::INFINITY), None);

    // A DOUBLE column is untouched by the rule, except for the negative zero.
    let mut parameters = Vec::new();
    assert_eq!(
      reading_placeholder("cpu_temperature_avg", Some(2.0), &mut parameters),
      "?"
    );
    assert_eq!(
      reading_placeholder("cpu_temperature_avg", Some(-0.0), &mut parameters),
      "?"
    );
    assert_eq!(parameters, vec![Value::Double(2.0), Value::Double(0.0)]);
    let Value::Double(stored) = parameters[1] else {
      panic!("a reading of a DOUBLE column must bind as a double");
    };
    assert!(stored.is_sign_positive());
  }

  #[test]
  fn a_nan_reading_is_absent_and_an_infinite_one_is_not() {
    for column in ["cpu_avg", "cpu_temperature_avg"] {
      let mut parameters = Vec::new();
      assert_eq!(
        reading_placeholder(column, Some(f32::NAN), &mut parameters),
        "NULL",
        "{column}"
      );
      assert_eq!(
        reading_placeholder(column, Some(-f32::NAN), &mut parameters),
        "NULL",
        "{column}"
      );
      // A literal NULL and no bound parameter, exactly as an absent reading.
      assert!(parameters.is_empty(), "{column}");

      assert_ne!(
        reading_placeholder(column, Some(f32::INFINITY), &mut parameters),
        "NULL",
        "{column}"
      );
      assert_ne!(
        reading_placeholder(column, Some(f32::NEG_INFINITY), &mut parameters),
        "NULL",
        "{column}"
      );
      assert_eq!(
        parameters,
        vec![
          Value::Double(f64::INFINITY),
          Value::Double(f64::NEG_INFINITY)
        ],
        "{column}"
      );
    }
  }

  impl TestDatabase {
    async fn data_series(
      &self,
      column: DataArchiveColumn,
      (start, end): (&str, &str),
      bucket_width_ms: i64,
      bucket_timestamp: ArchiveBucketTimestamp,
    ) -> Vec<ArchiveSeriesPoint> {
      let window = NativeSeriesWindow {
        start: &utc(start),
        end: &utc(end),
        bucket_width_ms,
        bucket_timestamp,
      };
      select_data_archive_series(self, NativeCancellation::new(), column, window)
        .await
        .unwrap()
    }

    /// The values of the minutes from `start` to `end`.
    async fn minutes(
      &self,
      column: DataArchiveColumn,
      range: (&str, &str),
    ) -> Vec<Option<f64>> {
      let series = self
        .data_series(column, range, 60_000, ArchiveBucketTimestamp::Start)
        .await;
      series.into_iter().map(|point| point.value).collect()
    }
  }

  fn reading(avg: f32, max: f32, min: f32) -> HardwareData {
    HardwareData {
      avg: Some(avg),
      max: Some(max),
      min: Some(min),
    }
  }

  #[tokio::test]
  async fn every_column_answers_with_its_own_reading() {
    let database = TestDatabase::open().await;
    let row = HardwareArchiveRow {
      cpu: reading(1.0, 2.0, 3.0),
      memory: reading(4.0, 5.0, 6.0),
      cpu_temperature: reading(7.0, 8.0, 9.0),
      cpu_power: reading(10.0, 11.0, 12.0),
      gpu_power: reading(13.0, 14.0, 15.0),
      ane_power: reading(16.0, 17.0, 18.0),
      package_power: reading(19.0, 20.0, 21.0),
    };
    database
      .insert_minute(utc("2026-06-08T00:00:10Z"), row)
      .await;

    let columns = [
      DataArchiveColumn::CpuAvg,
      DataArchiveColumn::CpuMax,
      DataArchiveColumn::CpuMin,
      DataArchiveColumn::RamAvg,
      DataArchiveColumn::RamMax,
      DataArchiveColumn::RamMin,
      DataArchiveColumn::CpuTemperatureAvg,
      DataArchiveColumn::CpuTemperatureMax,
      DataArchiveColumn::CpuTemperatureMin,
      DataArchiveColumn::CpuPowerAvg,
      DataArchiveColumn::CpuPowerMax,
      DataArchiveColumn::CpuPowerMin,
      DataArchiveColumn::GpuPowerAvg,
      DataArchiveColumn::GpuPowerMax,
      DataArchiveColumn::GpuPowerMin,
      DataArchiveColumn::AnePowerAvg,
      DataArchiveColumn::AnePowerMax,
      DataArchiveColumn::AnePowerMin,
      DataArchiveColumn::PackagePowerAvg,
      DataArchiveColumn::PackagePowerMax,
      DataArchiveColumn::PackagePowerMin,
    ];
    for (index, column) in columns.into_iter().enumerate() {
      let range = ("2026-06-08T00:00:00Z", "2026-06-08T00:00:59Z");
      let found = database.minutes(column, range).await;
      assert_eq!(found, vec![Some(index as f64 + 1.0)], "{}", column.sql());
    }
  }

  /// Whole numbers and fractions are in different members of the same column.
  #[tokio::test]
  async fn a_bucket_has_the_average_the_highest_and_the_lowest_of_its_minutes() {
    let database = TestDatabase::open().await;
    for (at, avg, max, min) in [
      ("2026-06-08T00:00:10Z", 10.0, 70.0, 8.5),
      ("2026-06-08T00:01:10Z", 30.5, 90.5, 5.0),
    ] {
      let row = HardwareArchiveRow {
        cpu: reading(avg, max, min),
        ..empty_minute()
      };
      database.insert_minute(utc(at), row).await;
    }

    for (column, expected) in [
      (DataArchiveColumn::CpuAvg, 20.25),
      (DataArchiveColumn::CpuMax, 90.5),
      (DataArchiveColumn::CpuMin, 5.0),
    ] {
      let range = ("2026-06-08T00:00:00Z", "2026-06-08T00:04:59Z");
      let series = database
        .data_series(column, range, 300_000, ArchiveBucketTimestamp::Start)
        .await;
      assert_eq!(series.len(), 1);
      assert_eq!(series[0].value, Some(expected), "{}", column.sql());
      assert_eq!(series[0].value_count, 2);
    }
  }

  #[tokio::test]
  async fn a_bucket_without_a_reading_is_a_gap() {
    let database = TestDatabase::open().await;
    database
      .insert_idle_minute(utc("2026-06-08T00:00:10Z"), 52.5)
      .await;
    database
      .insert_minute(utc("2026-06-08T00:01:10Z"), empty_minute())
      .await;
    let nan = HardwareArchiveRow {
      cpu_temperature: steady(f32::NAN),
      ..empty_minute()
    };
    database
      .insert_minute(utc("2026-06-08T00:03:10Z"), nan)
      .await;

    let range = ("2026-06-08T00:00:00Z", "2026-06-08T00:03:59Z");
    assert_eq!(
      database
        .minutes(DataArchiveColumn::CpuTemperatureAvg, range)
        .await,
      vec![Some(52.5), None, None, None]
    );
  }

  #[tokio::test]
  async fn a_bucket_named_by_its_end_includes_that_instant() {
    let database = TestDatabase::open().await;
    for (at, cpu) in [
      ("2026-06-08T00:00:30Z", 10.0),
      ("2026-06-08T00:01:00Z", 20.0),
      ("2026-06-08T00:01:00.001Z", 30.0),
    ] {
      let row = HardwareArchiveRow {
        cpu: steady(cpu),
        ..empty_minute()
      };
      database.insert_minute(utc(at), row).await;
    }

    let series = database
      .data_series(
        DataArchiveColumn::CpuAvg,
        ("2026-06-08T00:00:00.001Z", "2026-06-08T00:02:00.001Z"),
        60_000,
        ArchiveBucketTimestamp::End,
      )
      .await;

    let point = |at: &str, value, value_count| ArchiveSeriesPoint {
      timestamp: utc(at).timestamp_millis(),
      value: Some(value),
      value_count,
      minute_count: value_count,
    };
    // Nothing was recorded after 00:02:00 yet, so that bucket is left out.
    assert_eq!(
      series,
      vec![
        point("2026-06-08T00:01:00Z", 15.0, 2),
        point("2026-06-08T00:02:00Z", 30.0, 1),
      ]
    );
  }

  /// A 1.x database that was converted can hold spellings that the writer does
  /// not use, and a timestamp that is none.
  #[tokio::test]
  async fn a_row_is_in_the_bucket_of_its_instant_however_it_is_spelled() {
    let database = TestDatabase::open().await;
    database
      .execute(
        "INSERT INTO DATA_ARCHIVE
           (id, cpu_temperature_avg, timestamp, __hv_timestamp_epoch_ms)
         SELECT id, temperature, text, epoch_ms(instant) FROM (VALUES
           (1, 10.0, '2026-06-08T00:00:10Z', TIMESTAMP '2026-06-08 00:00:10'),
           (2, 20.0, '2026-06-08T09:01:20+09:00', TIMESTAMP '2026-06-08 00:01:20'),
           (3, 30.0, '2026-06-08T25:61:61+00:00', NULL)
         ) AS minutes (id, temperature, text, instant)",
      )
      .await;

    let range = ("2026-06-08T00:00:00Z", "2026-06-08T23:59:59Z");
    let found = database
      .minutes(DataArchiveColumn::CpuTemperatureAvg, range)
      .await;
    let values: Vec<_> = found.into_iter().enumerate().collect();
    assert_eq!(values[..2], [(0, Some(10.0)), (1, Some(20.0))]);
    assert!(values[2..].iter().all(|(_, value)| value.is_none()));
  }

  #[tokio::test]
  async fn a_request_that_cannot_be_answered_is_refused() {
    let database = TestDatabase::open().await;
    let start = utc("2026-06-08T00:00:00Z");
    let end = utc("2026-07-08T00:00:00Z");
    let refusal = async |start: &DateTime<Utc>, end: &DateTime<Utc>, width| {
      let window = NativeSeriesWindow {
        start,
        end,
        bucket_width_ms: width,
        bucket_timestamp: ArchiveBucketTimestamp::Start,
      };
      let refused = select_data_archive_series(
        &database,
        NativeCancellation::new(),
        DataArchiveColumn::CpuAvg,
        window,
      )
      .await;
      match refused {
        Err(NativeDatabaseError::ArchiveSeries { source }) => source,
        other => panic!("{other:?}"),
      }
    };

    assert!(matches!(
      refusal(&end, &start, 60_000).await,
      ArchiveSeriesError::InvalidTimeRange
    ));
    assert!(matches!(
      refusal(&start, &end, 0).await,
      ArchiveSeriesError::InvalidBucketWidth
    ));
    assert!(matches!(
      refusal(&start, &end, 1).await,
      ArchiveSeriesError::TooManyPoints { .. }
    ));
  }

  #[tokio::test]
  async fn a_cleanup_keeps_the_retention_period_and_the_minutes_asked_for() {
    let database = TestDatabase::open().await;
    let now = Utc::now();
    let ages = [40, 35, 31, 29].map(Duration::days);
    for age in ages {
      database.insert_idle_minute(now - age, 40.0).await;
    }

    let kept = [(now - Duration::days(36), now - Duration::days(34))];
    let deleted = delete_old_data(&database, NativeCancellation::new(), 30, &kept).await;

    assert_eq!(deleted.unwrap(), 2);
    let left = database
      .rows("SELECT id FROM DATA_ARCHIVE ORDER BY id", |row| {
        row.get::<_, i64>(0)
      })
      .await;
    assert_eq!(left, vec![2, 4]);
  }
}
