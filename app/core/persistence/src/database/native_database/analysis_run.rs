//! The tables of saved Analysis Runs. The rules are on [`crate::analysis_run`].

use std::time::Duration;

use chrono::{DateTime, Utc};
use duckdb::{OptionalExt, Row, params};

use super::NativeDatabaseError;
use super::runtime::{NativeCancellation, NativeDatabase, NativeTransactionContext};
use crate::analysis_run::{
  AnalysisGoal, AnalysisRun, AnalysisRunId, AnalysisRunRejection, BenchmarkResult,
  Recording, ScoreSource,
};
use crate::database::archive_queries::format_datetime;

const RUNS: &str = "analysis_runs";

fn unreadable(column: usize, what: &str) -> duckdb::Error {
  duckdb::Error::FromSqlConversionFailure(
    column,
    duckdb::types::Type::Text,
    format!("unreadable analysis run {what}").into(),
  )
}

fn decode(row: &Row<'_>) -> duckdb::Result<AnalysisRun> {
  let goal: String = row.get(1)?;
  let started_at: String = row.get(3)?;
  Ok(AnalysisRun {
    id: AnalysisRunId(row.get(0)?),
    recording: Recording {
      goal: AnalysisGoal::from_key(&goal).ok_or_else(|| unreadable(1, "goal"))?,
      process_name: row.get(2)?,
      started_at: started_at
        .parse::<DateTime<Utc>>()
        .map_err(|_| unreadable(3, "start"))?,
      duration: Duration::from_millis(row.get(4)?),
    },
    benchmark_result: decode_result(row)?,
  })
}

/// The columns of the left join, which are all `NULL` for a run without a score.
fn decode_result(row: &Row<'_>) -> duckdb::Result<Option<BenchmarkResult>> {
  let Some(benchmark) = row.get(5)? else {
    return Ok(None);
  };
  let source: String = row.get(13)?;
  Ok(Some(BenchmarkResult {
    benchmark,
    version: row.get(6)?,
    test: row.get(7)?,
    settings: row.get(8)?,
    device: row.get(9)?,
    score: row.get(10)?,
    unit: row.get(11)?,
    higher_is_better: row.get(12)?,
    source: ScoreSource::from_key(&source)
      .ok_or_else(|| unreadable(13, "score source"))?,
  }))
}

pub async fn list(
  database: &NativeDatabase,
  cancellation: NativeCancellation,
) -> Result<Vec<AnalysisRun>, NativeDatabaseError> {
  database
    .request_read(cancellation, |context| {
      let mut statement = context
        .connection()
        .prepare(
          "SELECT run.id, run.goal, run.process_name, run.started_at, run.duration_ms, \
           result.benchmark, result.version, result.test, result.settings, \
           result.device, result.score, result.unit, result.higher_is_better, \
           result.source \
           FROM analysis_runs run \
           LEFT JOIN analysis_benchmark_results result ON result.run_id = run.id \
           ORDER BY run.started_at DESC, run.id DESC",
        )
        .map_err(|error| {
          NativeDatabaseError::duckdb("prepare the analysis run query", error)
        })?;
      statement
        .query_map([], decode)
        .map_err(|error| {
          NativeDatabaseError::duckdb("run the analysis run query", error)
        })?
        .collect::<Result<_, _>>()
        .map_err(|error| NativeDatabaseError::duckdb("read an analysis run", error))
    })
    .await
}

pub async fn save(
  database: &NativeDatabase,
  cancellation: NativeCancellation,
  recording: Recording,
) -> Result<AnalysisRunId, NativeDatabaseError> {
  let duration_ms = i64::try_from(recording.duration.as_millis()).unwrap_or(i64::MAX);
  database
    .request_write(cancellation, move |context| {
      context.with_transaction(|transaction| {
        let id = transaction.next_id(RUNS)?;
        transaction
          .connection()
          .execute(
            "INSERT INTO analysis_runs \
             (id, goal, process_name, started_at, duration_ms) VALUES (?, ?, ?, ?, ?)",
            params![
              id,
              recording.goal.key(),
              recording.process_name,
              format_datetime(&recording.started_at),
              duration_ms
            ],
          )
          .map_err(|error| NativeDatabaseError::duckdb("save an analysis run", error))?;
        Ok(AnalysisRunId(id))
      })
    })
    .await
}

fn goal_of(
  transaction: &NativeTransactionContext<'_, '_>,
  id: AnalysisRunId,
) -> Result<Option<String>, NativeDatabaseError> {
  transaction
    .connection()
    .query_row(
      "SELECT goal FROM analysis_runs WHERE id = ?",
      params![id.0],
      |row| row.get(0),
    )
    .optional()
    .map_err(|error| NativeDatabaseError::duckdb("find an analysis run", error))
}

pub async fn save_benchmark_result(
  database: &NativeDatabase,
  cancellation: NativeCancellation,
  id: AnalysisRunId,
  result: BenchmarkResult,
) -> Result<Result<(), AnalysisRunRejection>, NativeDatabaseError> {
  database
    .request_write(cancellation, move |context| {
      context.with_transaction(|transaction| {
        match goal_of(transaction, id)? {
          None => return Ok(Err(AnalysisRunRejection::NotFound)),
          Some(goal) if goal != AnalysisGoal::Benchmark.key() => {
            return Ok(Err(AnalysisRunRejection::OtherGoal));
          }
          Some(_) => {}
        }
        transaction
          .connection()
          .execute(
            "INSERT OR REPLACE INTO analysis_benchmark_results \
             (run_id, benchmark, version, test, settings, device, score, unit, \
             higher_is_better, source) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            params![
              id.0,
              result.benchmark,
              result.version,
              result.test,
              result.settings,
              result.device,
              result.score,
              result.unit,
              result.higher_is_better,
              result.source.key()
            ],
          )
          .map_err(|error| {
            NativeDatabaseError::duckdb("save a benchmark result", error)
          })?;
        Ok(Ok(()))
      })
    })
    .await
}

pub async fn delete(
  database: &NativeDatabase,
  cancellation: NativeCancellation,
  id: AnalysisRunId,
) -> Result<Result<(), AnalysisRunRejection>, NativeDatabaseError> {
  database
    .request_write(cancellation, move |context| {
      context.with_transaction(|transaction| {
        let delete = |sql: &str| {
          transaction
            .connection()
            .execute(sql, params![id.0])
            .map_err(|error| NativeDatabaseError::duckdb("delete an analysis run", error))
        };
        delete("DELETE FROM analysis_benchmark_results WHERE run_id = ?")?;
        let runs = delete("DELETE FROM analysis_runs WHERE id = ?")?;
        Ok(if runs == 0 {
          Err(AnalysisRunRejection::NotFound)
        } else {
          Ok(())
        })
      })
    })
    .await
}
