//! The rows of an Archive Export ([`crate::archive_export`]) read from a
//! selected native database.
//!
//! The period is compared with the stored timestamp text, byte-wise, the rule
//! the archive families share (see
//! [`super::process_stats::select_process_stats`]).

use duckdb::params;
use duckdb::types::Value;

use super::NativeDatabaseError;
use super::data_archive::union_member_expression;
use super::runtime::{NativeCancellation, NativeDatabase};
use super::stored_text::datetime;
use crate::archive_export::{
  ArchiveExportCell, ArchiveExportKind, ArchiveExportRow, RecordedStamps,
};

/// The table that decides which minutes a kind has.
fn table(kind: ArchiveExportKind) -> &'static str {
  match kind {
    ArchiveExportKind::Hardware => "DATA_ARCHIVE",
    ArchiveExportKind::Gpu => "GPU_DATA_ARCHIVE",
    ArchiveExportKind::Fan => "FAN_ARCHIVE",
    ArchiveExportKind::Ambient => "AMBIENT_ARCHIVE",
    ArchiveExportKind::Process => "PROCESS_STATS",
  }
}

/// A column stored as `UNION(i BIGINT, r DOUBLE)` is read through its members.
fn select_list(plain_or_tagged: &[(&str, bool)]) -> String {
  plain_or_tagged
    .iter()
    .flat_map(|(metric, tagged)| {
      ["avg", "min", "max"].map(|statistic| {
        let column = format!("{metric}_{statistic}");
        if *tagged {
          union_member_expression(&column)
        } else {
          column
        }
      })
    })
    .collect::<Vec<_>>()
    .join(", ")
}

/// The timestamp and then the cells in the order of
/// [`ArchiveExportKind::columns`], for the stamps from `$1` up to `$2`.
fn rows_sql(kind: ArchiveExportKind) -> String {
  let columns = match kind {
    ArchiveExportKind::Hardware => select_list(&[
      ("cpu", true),
      ("ram", true),
      ("cpu_temperature", false),
      ("cpu_power", false),
      ("gpu_power", false),
      ("ane_power", false),
      ("package_power", false),
    ]),
    // The temperature's average is tagged, its minimum and maximum are not.
    ArchiveExportKind::Gpu => format!(
      "gpu_name, {}, {}, temperature_min, temperature_max, {}",
      select_list(&[("usage", true)]),
      union_member_expression("temperature_avg"),
      select_list(&[
        ("dedicated_memory", false),
        ("core_clock", false),
        ("memory_clock", false),
      ]),
    ),
    ArchiveExportKind::Fan => "source, rpm".to_owned(),
    ArchiveExportKind::Ambient => "source, temperature, humidity".to_owned(),
    ArchiveExportKind::Process => return PROCESS_SQL.to_owned(),
  };
  format!(
    "SELECT timestamp, {columns}
     FROM {}
     WHERE timestamp >= $1 AND timestamp < $2
     ORDER BY timestamp, id",
    table(kind)
  )
}

/// A process without a GPU row used no GPU in a minute that GPU collection
/// covered. In any other minute its GPU use is unknown (#3169).
/// A running time of 0 stands for an unknown one (#3312).
const PROCESS_SQL: &str = "
SELECT process.timestamp, process.process_name, process.pid, process.cpu_usage,
  process.memory_usage, NULLIF(process.execution_sec, 0),
  CASE
    WHEN gpu.gpu_usage IS NOT NULL THEN gpu.gpu_usage
    WHEN coverage.timestamp IS NOT NULL THEN CAST(0 AS DOUBLE)
  END
FROM (
  SELECT * FROM PROCESS_STATS WHERE timestamp >= $1 AND timestamp < $2
) AS process
LEFT JOIN (
  SELECT * FROM PROCESS_GPU_STATS WHERE timestamp >= $1 AND timestamp < $2
) AS gpu
  ON gpu.timestamp = process.timestamp
  AND gpu.pid = process.pid
  AND gpu.process_name = process.process_name
LEFT JOIN PROCESS_GPU_COVERAGE AS coverage
  ON coverage.timestamp = process.timestamp
ORDER BY process.timestamp, process.id";

/// The first and last stamp of `kind` from `start` up to `end`, or `None` when
/// the period has no row.
pub async fn recorded_stamps(
  database: &NativeDatabase,
  cancellation: NativeCancellation,
  kind: ArchiveExportKind,
  start: String,
  end: String,
) -> Result<Option<RecordedStamps>, NativeDatabaseError> {
  let table = table(kind);
  database
    .request_read(cancellation, move |context| {
      context.check_cancelled()?;
      let (first, last) = context
        .connection()
        .query_row(
          &format!(
            "SELECT MIN(timestamp), MAX(timestamp) FROM {table} \
             WHERE timestamp >= ? AND timestamp < ?"
          ),
          params![start, end],
          |row| {
            Ok((
              row.get::<_, Option<String>>(0)?,
              row.get::<_, Option<String>>(1)?,
            ))
          },
        )
        .map_err(|error| {
          NativeDatabaseError::duckdb("read the recorded range of an export", error)
        })?;
      first
        .zip(last)
        .map(|(first, last)| {
          Ok(RecordedStamps {
            first_at: datetime(table, "timestamp", &first)?,
            first,
            last,
          })
        })
        .transpose()
    })
    .await
}

/// The rows of `kind` whose stored stamp is from `from` up to `to`.
pub async fn select_rows(
  database: &NativeDatabase,
  cancellation: NativeCancellation,
  kind: ArchiveExportKind,
  from: String,
  to: String,
) -> Result<Vec<ArchiveExportRow>, NativeDatabaseError> {
  database
    .request_read(cancellation, move |context| {
      context.check_cancelled()?;
      let mut statement =
        context
          .connection()
          .prepare(&rows_sql(kind))
          .map_err(|error| {
            NativeDatabaseError::duckdb("prepare the archive export query", error)
          })?;
      let width = kind.columns().len();
      let rows = statement
        .query_map(params![from, to], |row| {
          let stamp = row.get::<_, String>(0)?;
          let values = (1..=width)
            .map(|index| row.get::<_, Value>(index))
            .collect::<Result<Vec<_>, _>>()?;
          Ok((stamp, values))
        })
        .map_err(|error| {
          NativeDatabaseError::duckdb("run the archive export query", error)
        })?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| {
          NativeDatabaseError::duckdb("decode an archive export row", error)
        })?;
      rows
        .into_iter()
        .map(|(stamp, values)| {
          Ok(ArchiveExportRow {
            at: datetime(table(kind), "timestamp", &stamp)?,
            cells: values.into_iter().map(cell).collect::<Result<_, _>>()?,
          })
        })
        .collect()
    })
    .await
}

fn cell(value: Value) -> Result<ArchiveExportCell, NativeDatabaseError> {
  match value {
    Value::Null => Ok(ArchiveExportCell::Missing),
    Value::BigInt(value) => Ok(ArchiveExportCell::Integer(value)),
    Value::Double(value) => Ok(ArchiveExportCell::Reading(value)),
    Value::Text(value) => Ok(ArchiveExportCell::Name(value)),
    other => Err(NativeDatabaseError::Worker {
      message: format!("an archive export column has an unexpected type: {other:?}"),
    }),
  }
}
