//! SQL fragments that restate the SQLite archive rules against the finalized
//! native schema.
//!
//! Three systematic differences, and nothing else:
//!
//! - **Epoch keys.** SQLite computes `strftime('%s', timestamp)` per row.
//!   Finalization already ran that same adapter over every stored text and
//!   stored the result in `__hv_timestamp_epoch_ms`, so the native queries read
//!   the column instead of recomputing it. A text SQLite cannot read as an
//!   instant left the column NULL, which drops the row from a range predicate
//!   exactly as the NULL from `strftime` does.
//! - **Integer division.** SQLite's `/` between integers truncates toward zero.
//!   DuckDB's `/` returns a DOUBLE, and `//` is the truncating integer
//!   division, so every minute key and bucket floor uses `//`.
//! - **Tagged numeric columns.** `CAST(cpu_avg AS REAL)` reads a column that is
//!   `UNION(i BIGINT, r DOUBLE)` natively, so the union member is extracted and
//!   the integer member converted, which is what SQLite's CAST does.
//!
//! Bucket widths and epoch bounds are `i64` and are written into the statement
//! text; only caller-supplied strings are bound as parameters.

use chrono::{DateTime, NaiveDate, Utc};
use duckdb::{params_from_iter, types::Value};

use super::NativeDatabaseError;
use super::process_stats::sqlite_timestamp_text;
use super::runtime::NativeTransactionContext;

use crate::database::archive_queries::ArchiveBucketTimestamp;

pub(super) const DATA_EPOCH_MS: &str = "DATA_ARCHIVE.__hv_timestamp_epoch_ms";
pub(super) const AMBIENT_EPOCH_MS: &str = "AMBIENT_ARCHIVE.__hv_timestamp_epoch_ms";
pub(super) const FAN_EPOCH_MS: &str = "FAN_ARCHIVE.__hv_timestamp_epoch_ms";

/// The clock minute of an epoch expression.
pub(super) fn minute_key(epoch_milliseconds: &str) -> String {
  format!("(({epoch_milliseconds}) // 60000)")
}

/// `archive_queries::bucket_of_epoch_sql` over a native epoch expression.
pub(super) fn bucket_of_epoch(
  bucket_timestamp: ArchiveBucketTimestamp,
  epoch_milliseconds: &str,
  width: i64,
) -> String {
  match bucket_timestamp {
    ArchiveBucketTimestamp::Start => {
      format!("(({epoch_milliseconds}) // {width}) * {width}")
    }
    ArchiveBucketTimestamp::End => {
      format!("((({epoch_milliseconds}) + {width} - 1) // {width}) * {width}")
    }
  }
}

/// `CAST(<column> AS REAL)` against a `UNION(i BIGINT, r DOUBLE)` column.
pub(super) fn union_real(column: &str) -> String {
  format!(
    "CASE union_tag({column}) \
     WHEN 'i' THEN CAST(union_extract({column}, 'i') AS DOUBLE) \
     ELSE union_extract({column}, 'r') END"
  )
}

/// `strftime('%Y-%m-%dT%H:%M:%S', <text>, '<offset> minutes')` rebuilt from the
/// derived epoch key.
///
/// The key already *is* what SQLite's date parser made of the stored text, so
/// shifting it and formatting the result reproduces the modifier without
/// parsing the text a second time. A NULL key formats to NULL, which is what
/// `strftime` returns for a text it cannot read - so the bracket it guards
/// excludes the row either way.
pub(super) fn shifted_seconds_text(epoch_milliseconds: &str, offset_ms: i64) -> String {
  format!(
    "strftime(make_timestamp(CAST(({epoch_milliseconds}) + {offset_ms} AS BIGINT) * 1000), \
     '%Y-%m-%dT%H:%M:%S')"
  )
}

/// Delete the rows before a bound, except those in `window_count` windows that
/// include both their ends.
pub(super) fn preserving_delete_sql(
  table: &str,
  column: &str,
  window_count: usize,
) -> String {
  let mut sql = format!("DELETE FROM {table} WHERE {column} < ?");
  for _ in 0..window_count {
    sql.push_str(&format!(" AND NOT ({column} >= ? AND {column} <= ?)"));
  }
  sql
}

/// Delete the rows of a one-minute archive table stamped before `cutoff`, except
/// those in `[start, end)` of a kept range, returning how many went.
///
/// The cutoff is SQLite's byte-wise text comparison, reproduced for the reason
/// spelled out in [`super::process_stats::delete_old_data`]. What is kept is found
/// by its instant, as the reads of those minutes do, however it is spelled.
pub(super) fn delete_expired_minutes(
  transaction: &NativeTransactionContext<'_, '_>,
  table: &'static str,
  cutoff: &DateTime<Utc>,
  kept: &[(DateTime<Utc>, DateTime<Utc>)],
) -> Result<u64, NativeDatabaseError> {
  let mut sql = format!("DELETE FROM {table} WHERE \"timestamp\" < ?");
  let mut bounds = vec![Value::Text(sqlite_timestamp_text(cutoff))];
  for (start, end) in kept {
    // Without an instant, no read finds it.
    sql.push_str(
      " AND NOT coalesce(__hv_timestamp_epoch_ms >= ? \
       AND __hv_timestamp_epoch_ms < ?, false)",
    );
    bounds.extend([start, end].map(|bound| Value::BigInt(bound.timestamp_millis())));
  }
  let deleted = transaction
    .connection()
    .execute(&sql, params_from_iter(bounds))
    .map_err(|error| NativeDatabaseError::duckdb("delete expired archive rows", error))?;
  Ok(deleted as u64)
}

/// The local-date retention cutoff every cooling projection deletes against.
pub(super) fn local_retention_cutoff(retention_days: u32) -> String {
  (chrono::Local::now().date_naive() - chrono::Duration::days(i64::from(retention_days)))
    .format("%Y-%m-%d")
    .to_string()
}

/// The stored spelling of a calendar day, as every cooling writer formats it.
pub(super) fn date_key(date: NaiveDate) -> String {
  date.format("%Y-%m-%d").to_string()
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn integer_division_is_spelled_the_way_duckdb_truncates() {
    assert_eq!(minute_key("e"), "((e) // 60000)");
    assert_eq!(
      bucket_of_epoch(ArchiveBucketTimestamp::Start, "e", 60000),
      "((e) // 60000) * 60000"
    );
    assert_eq!(
      bucket_of_epoch(ArchiveBucketTimestamp::End, "e", 60000),
      "(((e) + 60000 - 1) // 60000) * 60000"
    );
  }

  /// The rows of the years before 1970 are the ones a floor division would put
  /// into another minute.
  #[test]
  fn a_minute_key_truncates_toward_zero() {
    let duckdb = duckdb::Connection::open_in_memory().unwrap();
    for (epoch, minute) in [
      (-90_001, -1),
      (-60_000, -1),
      (-59_999, 0),
      (0, 0),
      (90_001, 1),
    ] {
      let key: i64 = duckdb
        .query_row(
          &format!("SELECT {}", minute_key(&format!("({epoch})"))),
          [],
          |row| row.get(0),
        )
        .unwrap();
      assert_eq!(key, minute, "the minute of {epoch}");
    }
  }
}
