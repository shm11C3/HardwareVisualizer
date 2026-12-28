//! Workload Periods (#3162) read from a selected native database.
//!
//! Nothing is stored: [`select_workload_periods`] reads the name-minutes from
//! `PROCESS_STATS` and `PROCESS_GPU_STATS`, hands them to
//! [`crate::workload_period::detect_periods`], and then reads the machine-wide
//! `DATA_ARCHIVE` and `GPU_DATA_ARCHIVE` readings of each period, all inside
//! one read transaction so every part sees the same committed archive.
//!
//! Every range and period bound is compared with the stored timestamp text,
//! byte-wise, the rule the archive families share (see
//! [`super::process_stats::select_process_stats`]). A period's own bounds are
//! the stored stamps of its first and last minute, so its readings are
//! selected by exactly the bytes the archive wrote.

use duckdb::types::Value;
use duckdb::{Connection, params};

use super::NativeDatabaseError;
use super::data_archive::value_expression as data_value;
use super::gpu_archive::value_expression as gpu_value;
use super::runtime::{NativeCancellation, NativeDatabase};
use super::stored_text::datetime;
use crate::HARDWARE_ARCHIVE_INTERVAL_SECONDS;
use crate::workload_period::{
  DetectedPeriod, GpuMinute, GpuRecording, GpuSummary, MetricSummary, NameMinute,
  PROCESS_GPU_THRESHOLD_PERCENT, SystemSummary, WorkloadPeriods, detect_periods,
  process_cpu_threshold_percent,
};

/// The Workload Periods between `start` and `end`, both inclusive.
pub async fn select_workload_periods(
  database: &NativeDatabase,
  cancellation: NativeCancellation,
  start: String,
  end: String,
  logical_processors: usize,
) -> Result<WorkloadPeriods, NativeDatabaseError> {
  let cpu_threshold = process_cpu_threshold_percent(logical_processors);
  database
    .request_read(cancellation, move |context| {
      context.with_transaction(|transaction| {
        transaction.check_cancelled()?;
        let connection = transaction.connection();
        let recording = gpu_recording(connection)?;
        let minutes = high_load_name_minutes(connection, &start, &end, cpu_threshold)?;
        transaction.check_cancelled()?;
        let detected = detect_periods(minutes, recording, logical_processors);
        let mut systems = system_summaries(connection, &detected)?;
        let mut gpus = gpu_summaries(connection, &detected)?;
        let periods = detected
          .into_iter()
          .enumerate()
          .map(|(index, period)| {
            period.into_period(
              std::mem::take(&mut systems[index]),
              std::mem::take(&mut gpus[index]),
            )
          })
          .collect();
        Ok(WorkloadPeriods {
          logical_processors,
          periods,
        })
      })
    })
    .await
}

/// When the archive first stored a GPU row and a coverage row (#3169).
fn gpu_recording(connection: &Connection) -> Result<GpuRecording, NativeDatabaseError> {
  Ok(GpuRecording {
    rows_since: earliest_stamp(connection, "PROCESS_GPU_STATS")?,
    coverage_since: earliest_stamp(connection, "PROCESS_GPU_COVERAGE")?,
  })
}

fn earliest_stamp(
  connection: &Connection,
  table: &'static str,
) -> Result<Option<chrono::DateTime<chrono::Utc>>, NativeDatabaseError> {
  // An aggregate always yields one row; it is NULL for an empty table.
  let stamp = connection
    .query_row(&format!("SELECT MIN(timestamp) FROM {table}"), [], |row| {
      row.get::<_, Option<String>>(0)
    })
    .map_err(|error| {
      NativeDatabaseError::duckdb("read when process GPU usage was first recorded", error)
    })?;
  stamp
    .as_deref()
    .map(|stamp| datetime(table, "timestamp", stamp))
    .transpose()
}

/// The name-minutes in the range that could count, summed per stamp and name.
///
/// The thresholds are applied here only to keep the result small; the
/// detection applies them again with the GPU-recording rule, so a minute
/// passing this filter is not yet a high-load minute.
///
/// A `PROCESS_GPU_STATS` row is the companion of the `PROCESS_STATS` row
/// written for the same process in the same cycle, with the same stamp, so
/// the two join on the stamp and name. Its `gpu_usage` averages the part of
/// the minute its readings covered, so the name keeps the coverage-weighted
/// sum and its longest coverage: over the whole interval they give the
/// minute's average, comparable to `cpu_usage`, and over the coverage the
/// figure Process Insight shows.
///
/// A `PROCESS_GPU_COVERAGE` row under the same stamp says collection covered
/// the minute, so a name without a GPU row in it used no GPU (#3169).
fn high_load_name_minutes(
  connection: &Connection,
  start: &str,
  end: &str,
  cpu_threshold: f64,
) -> Result<Vec<NameMinute>, NativeDatabaseError> {
  let mut statement = connection
    .prepare(
      "SELECT cpu.timestamp, cpu.process_name, cpu.cpu_usage,
         gpu.gpu_weighted, gpu.gpu_covered_seconds,
         coverage.timestamp IS NOT NULL AS gpu_collected
       FROM (
         SELECT timestamp, process_name, SUM(cpu_usage) AS cpu_usage
         FROM PROCESS_STATS
         WHERE timestamp BETWEEN ? AND ?
         GROUP BY timestamp, process_name
       ) AS cpu
       LEFT JOIN (
         SELECT timestamp, process_name,
           SUM(gpu_usage * covered_seconds) AS gpu_weighted,
           MAX(covered_seconds) AS gpu_covered_seconds
         FROM PROCESS_GPU_STATS
         WHERE timestamp BETWEEN ? AND ?
         GROUP BY timestamp, process_name
       ) AS gpu
         ON gpu.timestamp = cpu.timestamp AND gpu.process_name = cpu.process_name
       LEFT JOIN PROCESS_GPU_COVERAGE AS coverage
         ON coverage.timestamp = cpu.timestamp
       WHERE cpu.cpu_usage >= ? OR gpu.gpu_weighted / ? >= ?",
    )
    .map_err(|error| {
      NativeDatabaseError::duckdb("prepare the workload minute query", error)
    })?;
  let rows = statement
    .query_map(
      params![
        start,
        end,
        start,
        end,
        cpu_threshold,
        HARDWARE_ARCHIVE_INTERVAL_SECONDS as f64,
        PROCESS_GPU_THRESHOLD_PERCENT
      ],
      |row| {
        Ok((
          row.get::<_, String>(0)?,
          row.get::<_, String>(1)?,
          row.get::<_, f64>(2)?,
          row.get::<_, Option<f64>>(3)?,
          row.get::<_, Option<f64>>(4)?,
          row.get::<_, bool>(5)?,
        ))
      },
    )
    .map_err(|error| NativeDatabaseError::duckdb("run the workload minute query", error))?
    .collect::<Result<Vec<_>, _>>()
    .map_err(|error| {
      NativeDatabaseError::duckdb("decode a workload minute row", error)
    })?;
  rows
    .into_iter()
    .map(
      |(
        stamp,
        process_name,
        cpu_usage,
        gpu_weighted,
        gpu_covered_seconds,
        gpu_collected,
      )| {
        Ok(NameMinute {
          at: datetime("PROCESS_STATS", "timestamp", &stamp)?,
          stamp,
          process_name,
          cpu_usage,
          gpu: gpu_weighted.zip(gpu_covered_seconds).map(
            |(weighted, covered_seconds)| GpuMinute {
              weighted,
              covered_seconds,
            },
          ),
          gpu_collected,
        })
      },
    )
    .collect()
}

/// A `VALUES` list naming each period by its index and stored bounds, and the
/// parameters it binds.
fn period_bounds(periods: &[DetectedPeriod]) -> (String, Vec<Value>) {
  let rows =
    vec!["(CAST(? AS BIGINT), CAST(? AS VARCHAR), CAST(? AS VARCHAR))"; periods.len()];
  let mut parameters = Vec::with_capacity(periods.len() * 3);
  for (index, period) in periods.iter().enumerate() {
    parameters.push(Value::BigInt(index as i64));
    parameters.push(Value::Text(period.first_stamp.clone()));
    parameters.push(Value::Text(period.last_stamp.clone()));
  }
  (
    format!(
      "WITH periods(period_index, first_stamp, last_stamp) AS (VALUES {})",
      rows.join(", ")
    ),
    parameters,
  )
}

/// `AVG` of each minute's average, `MAX` of each minute's maximum, and how many
/// minutes recorded the average.
fn summary_columns(columns: &[(&str, &str)], value: fn(&str) -> String) -> String {
  columns
    .iter()
    .map(|(avg, max)| {
      format!(
        "AVG({avg}), MAX({max}), COUNT({avg})",
        avg = value(avg),
        max = value(max)
      )
    })
    .collect::<Vec<_>>()
    .join(", ")
}

fn summary(row: &duckdb::Row<'_>, first_column: usize) -> duckdb::Result<MetricSummary> {
  Ok(MetricSummary {
    avg: row.get(first_column)?,
    max: row.get(first_column + 1)?,
    recorded_minutes: u32::try_from(row.get::<_, i64>(first_column + 2)?)
      .unwrap_or(u32::MAX),
  })
}

const SYSTEM_COLUMNS: [(&str, &str); 7] = [
  ("cpu_avg", "cpu_max"),
  ("ram_avg", "ram_max"),
  ("cpu_temperature_avg", "cpu_temperature_max"),
  ("cpu_power_avg", "cpu_power_max"),
  ("gpu_power_avg", "gpu_power_max"),
  ("ane_power_avg", "ane_power_max"),
  ("package_power_avg", "package_power_max"),
];

fn system_summaries(
  connection: &Connection,
  periods: &[DetectedPeriod],
) -> Result<Vec<SystemSummary>, NativeDatabaseError> {
  let mut summaries = vec![SystemSummary::default(); periods.len()];
  if periods.is_empty() {
    return Ok(summaries);
  }
  let (periods_sql, parameters) = period_bounds(periods);
  let sql = format!(
    "{periods_sql}
     SELECT periods.period_index, {}
     FROM periods
     JOIN DATA_ARCHIVE AS archive
       ON archive.\"timestamp\" BETWEEN periods.first_stamp AND periods.last_stamp
     GROUP BY periods.period_index",
    summary_columns(&SYSTEM_COLUMNS, data_value)
  );
  let mut statement = connection.prepare(&sql).map_err(|error| {
    NativeDatabaseError::duckdb("prepare the workload system summary query", error)
  })?;
  let rows = statement
    .query_map(duckdb::params_from_iter(parameters), |row| {
      Ok((
        row.get::<_, i64>(0)?,
        SystemSummary {
          cpu_usage: summary(row, 1)?,
          memory_usage: summary(row, 4)?,
          cpu_temperature: summary(row, 7)?,
          cpu_power: summary(row, 10)?,
          gpu_power: summary(row, 13)?,
          ane_power: summary(row, 16)?,
          package_power: summary(row, 19)?,
        },
      ))
    })
    .map_err(|error| {
      NativeDatabaseError::duckdb("run the workload system summary query", error)
    })?;
  for row in rows {
    let (index, system) = row.map_err(|error| {
      NativeDatabaseError::duckdb("decode a workload system summary row", error)
    })?;
    summaries[index as usize] = system;
  }
  Ok(summaries)
}

const GPU_COLUMNS: [(&str, &str); 3] = [
  ("usage_avg", "usage_max"),
  ("temperature_avg", "temperature_max"),
  ("dedicated_memory_avg", "dedicated_memory_max"),
];

/// `'Unknown'` names no adapter, so it is left out the way the GPU name query
/// leaves it out ([`super::gpu_archive::select_gpu_names`]).
fn gpu_summaries(
  connection: &Connection,
  periods: &[DetectedPeriod],
) -> Result<Vec<Vec<GpuSummary>>, NativeDatabaseError> {
  let mut summaries = vec![Vec::new(); periods.len()];
  if periods.is_empty() {
    return Ok(summaries);
  }
  let (periods_sql, parameters) = period_bounds(periods);
  let sql = format!(
    "{periods_sql}
     SELECT periods.period_index, archive.gpu_name, {}
     FROM periods
     JOIN GPU_DATA_ARCHIVE AS archive
       ON archive.\"timestamp\" BETWEEN periods.first_stamp AND periods.last_stamp
     WHERE archive.gpu_name IS NOT NULL AND archive.gpu_name != 'Unknown'
     GROUP BY periods.period_index, archive.gpu_name
     ORDER BY periods.period_index, archive.gpu_name",
    summary_columns(&GPU_COLUMNS, gpu_value)
  );
  let mut statement = connection.prepare(&sql).map_err(|error| {
    NativeDatabaseError::duckdb("prepare the workload GPU summary query", error)
  })?;
  let rows = statement
    .query_map(duckdb::params_from_iter(parameters), |row| {
      Ok((
        row.get::<_, i64>(0)?,
        GpuSummary {
          gpu_name: row.get(1)?,
          usage: summary(row, 2)?,
          temperature: summary(row, 5)?,
          dedicated_memory: summary(row, 8)?,
        },
      ))
    })
    .map_err(|error| {
      NativeDatabaseError::duckdb("run the workload GPU summary query", error)
    })?;
  for row in rows {
    let (index, gpu) = row.map_err(|error| {
      NativeDatabaseError::duckdb("decode a workload GPU summary row", error)
    })?;
    summaries[index as usize].push(gpu);
  }
  Ok(summaries)
}
