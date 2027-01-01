//! What apps and their processes used in some archive minutes
//! ([`crate::process_usage`]), read from a selected native database.
//!
//! The minutes are the stored stamps from one bound up to another, compared as
//! text, byte-wise, the rule the archive families share (see
//! [`super::process_stats::select_process_stats`]). `PROCESS_STATS`,
//! `PROCESS_GPU_STATS` and `PROCESS_GPU_COVERAGE` rows of one archive minute have
//! the same stamp, so the three join on it.

use duckdb::types::FromSql;
use duckdb::{Connection, ToSql, params};

use super::NativeDatabaseError;
use super::runtime::{NativeCancellation, NativeDatabase};
use super::stored_text::datetime;
use crate::HARDWARE_ARCHIVE_INTERVAL_SECONDS;
use crate::process_usage::UsageTotals;

pub(crate) async fn select_app_totals(
  database: &NativeDatabase,
  cancellation: NativeCancellation,
  from: String,
  to: String,
) -> Result<Vec<(String, UsageTotals)>, NativeDatabaseError> {
  database
    .request_read(cancellation, move |context| {
      context.check_cancelled()?;
      select(
        context.connection(),
        &totals_sql("process_name", ""),
        params![from, to],
      )
    })
    .await
}

pub(crate) async fn select_process_totals(
  database: &NativeDatabase,
  cancellation: NativeCancellation,
  process_name: String,
  from: String,
  to: String,
) -> Result<Vec<(i64, UsageTotals)>, NativeDatabaseError> {
  database
    .request_read(cancellation, move |context| {
      context.check_cancelled()?;
      select(
        context.connection(),
        &totals_sql("pid", "AND process_name = $3"),
        params![from, to, process_name],
      )
    })
    .await
}

/// One row per `key` over the stamps from `$1` up to `$2`: first each minute is added
/// up, then the minutes.
///
/// The memory of a minute is not the plain sum of its rows. A row holds the
/// average while its process ran, so hundreds of compilers that ran one after
/// another would add up to more memory than the PC has. Processes that had already
/// run for a whole interval were all there when the minute began, so only those
/// are added up. A single larger process, such as one that just started, counts
/// alone. A running time of 0 stands for an unknown one and falls under that.
///
/// The seconds in which a minute's GPU use is known are those GPU collection
/// worked. Minutes from before coverage was recorded have only the readings
/// themselves.
fn totals_sql(key: &str, filter: &str) -> String {
  format!(
    "WITH process AS (
       SELECT timestamp, {key} AS key,
         SUM(cpu_usage) AS cpu_usage,
         GREATEST(
           MAX(memory_usage),
           COALESCE(SUM(memory_usage) FILTER (
             WHERE execution_sec >= {HARDWARE_ARCHIVE_INTERVAL_SECONDS}
           ), 0)
         ) AS memory_usage
       FROM PROCESS_STATS
       WHERE timestamp >= $1 AND timestamp < $2 {filter}
       GROUP BY timestamp, {key}
     ), gpu AS (
       SELECT timestamp, {key} AS key,
         SUM(gpu_usage * covered_seconds) AS weighted,
         MAX(covered_seconds) AS covered_seconds
       FROM PROCESS_GPU_STATS
       WHERE timestamp >= $1 AND timestamp < $2 {filter}
       GROUP BY timestamp, {key}
     ), minute AS (
       SELECT process.*, gpu.weighted AS gpu_weighted,
         COALESCE(coverage.collected_seconds, gpu.covered_seconds)
           AS gpu_known_seconds
       FROM process
       LEFT JOIN gpu
         ON gpu.timestamp = process.timestamp AND gpu.key = process.key
       LEFT JOIN (
         SELECT * FROM PROCESS_GPU_COVERAGE
         WHERE timestamp >= $1 AND timestamp < $2
       ) AS coverage
         ON coverage.timestamp = process.timestamp
     )
     SELECT key, SUM(cpu_usage), COUNT(*), CAST(SUM(memory_usage) AS DOUBLE),
       COALESCE(SUM(gpu_weighted), 0), COALESCE(SUM(gpu_known_seconds), 0),
       COUNT(gpu_known_seconds), MAX(timestamp)
     FROM minute
     GROUP BY key"
  )
}

fn select<K: FromSql>(
  connection: &Connection,
  sql: &str,
  parameters: &[&dyn ToSql],
) -> Result<Vec<(K, UsageTotals)>, NativeDatabaseError> {
  let mut statement = connection.prepare(sql).map_err(|error| {
    NativeDatabaseError::duckdb("prepare the process usage query", error)
  })?;
  let mut rows = statement
    .query(parameters)
    .map_err(|error| NativeDatabaseError::duckdb("run the process usage query", error))?;
  let decode = |error| NativeDatabaseError::duckdb("decode a process usage row", error);
  let mut totals = Vec::new();
  while let Some(row) = rows.next().map_err(decode)? {
    let last_stamp: String = row.get(7).map_err(decode)?;
    totals.push((
      row.get(0).map_err(decode)?,
      UsageTotals {
        cpu_usage: row.get(1).map_err(decode)?,
        minutes: row.get(2).map_err(decode)?,
        memory_kib: row.get(3).map_err(decode)?,
        gpu_weighted: row.get(4).map_err(decode)?,
        gpu_known_seconds: row.get(5).map_err(decode)?,
        gpu_known_minutes: row.get(6).map_err(decode)?,
        last_seen: datetime("PROCESS_STATS", "timestamp", &last_stamp)?,
      },
    ));
  }
  Ok(totals)
}
