//! The tables of saved Analysis Runs. The rules are on [`crate::analysis_run`].

use std::collections::{BTreeMap, HashMap};
use std::time::Duration;

use chrono::{DateTime, Utc};
use duckdb::{Connection, Row, params};

use super::NativeDatabaseError;
use super::runtime::{NativeCancellation, NativeDatabase, NativeTransactionContext};
use crate::analysis_run::{
  AnalysisGoal, AnalysisRun, AnalysisRunId, AnalysisRunRejection, ConditionValue,
  EnvironmentPart, Recording, RecordingEnd, RunCondition, RunOutcome, RunResult,
  StatedCondition, ValueSource,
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

/// A run without its environment and its outcome, which [`list`] adds.
fn decode(row: &Row<'_>) -> duckdb::Result<AnalysisRun> {
  let goal: String = row.get(1)?;
  let started_at: String = row.get(3)?;
  let end: String = row.get(5)?;
  Ok(AnalysisRun {
    id: AnalysisRunId(row.get(0)?),
    recording: Recording {
      goal: AnalysisGoal::from_key(&goal).ok_or_else(|| unreadable(1, "goal"))?,
      process_name: row.get(2)?,
      started_at: started_at
        .parse::<DateTime<Utc>>()
        .map_err(|_| unreadable(3, "start"))?,
      duration: Duration::from_millis(row.get(4)?),
      end: RecordingEnd::from_key(&end).ok_or_else(|| unreadable(5, "end"))?,
      lost: row.get(6)?,
      environment: BTreeMap::new(),
    },
    outcome: RunOutcome::default(),
  })
}

fn decode_environment(row: &Row<'_>) -> duckdb::Result<(i64, (EnvironmentPart, String))> {
  let part: String = row.get(1)?;
  let part =
    EnvironmentPart::from_key(&part).ok_or_else(|| unreadable(1, "environment part"))?;
  Ok((row.get(0)?, (part, row.get(2)?)))
}

fn decode_source(row: &Row<'_>, column: usize) -> duckdb::Result<ValueSource> {
  let source: String = row.get(column)?;
  ValueSource::from_key(&source).ok_or_else(|| unreadable(column, "value source"))
}

fn decode_condition(
  row: &Row<'_>,
) -> duckdb::Result<(i64, (RunCondition, StatedCondition))> {
  let condition: String = row.get(1)?;
  let condition =
    RunCondition::from_key(&condition).ok_or_else(|| unreadable(1, "condition"))?;
  let value = if row.get(2)? {
    ConditionValue::Text(row.get(3)?)
  } else {
    ConditionValue::NotApplicable
  };
  let source = decode_source(row, 4)?;
  Ok((row.get(0)?, (condition, StatedCondition { value, source })))
}

fn decode_result(row: &Row<'_>) -> duckdb::Result<(i64, RunResult)> {
  Ok((
    row.get(0)?,
    RunResult {
      name: row.get(1)?,
      value: row.get(2)?,
      unit: row.get(3)?,
      higher_is_better: row.get(4)?,
      source: decode_source(row, 5)?,
    },
  ))
}

fn query<T>(
  connection: &Connection,
  sql: &str,
  decode: fn(&Row<'_>) -> duckdb::Result<T>,
) -> Result<Vec<T>, NativeDatabaseError> {
  connection
    .prepare(sql)
    .and_then(|mut statement| statement.query_map([], decode)?.collect())
    .map_err(|error| NativeDatabaseError::duckdb("read the analysis runs", error))
}

pub async fn list(
  database: &NativeDatabase,
  cancellation: NativeCancellation,
) -> Result<Vec<AnalysisRun>, NativeDatabaseError> {
  database
    .request_read(cancellation, |context| {
      // One transaction, so a run and what belongs to it come from the same committed
      // state. Otherwise a write in between could pair new results with the
      // conditions of the old ones.
      context.with_transaction(|transaction| {
        let connection = transaction.connection();
        let mut runs = query(
          connection,
          "SELECT id, goal, process_name, started_at, duration_ms, recording_end, lost \
         FROM analysis_runs ORDER BY started_at DESC, id DESC",
          decode,
        )?;
        let conditions = query(
          connection,
          "SELECT run_id, condition, applies, value, source FROM analysis_run_conditions",
          decode_condition,
        )?;
        let results = query(
          connection,
          "SELECT run_id, name, value, unit, higher_is_better, source \
         FROM analysis_run_results ORDER BY name",
          decode_result,
        )?;

        let parts = query(
          connection,
          "SELECT run_id, part, value FROM analysis_run_environment",
          decode_environment,
        )?;

        let mut environments: HashMap<i64, BTreeMap<_, _>> = HashMap::new();
        for (run, (part, value)) in parts {
          environments.entry(run).or_default().insert(part, value);
        }
        let mut outcomes: HashMap<i64, RunOutcome> = HashMap::new();
        for (run, (condition, stated)) in conditions {
          let outcome = outcomes.entry(run).or_default();
          outcome.conditions.insert(condition, stated);
        }
        for (run, result) in results {
          outcomes.entry(run).or_default().results.push(result);
        }
        for run in &mut runs {
          run.outcome = outcomes.remove(&run.id.0).unwrap_or_default();
          run.recording.environment = environments.remove(&run.id.0).unwrap_or_default();
        }
        Ok(runs)
      })
    })
    .await
}

pub async fn save(
  database: &NativeDatabase,
  cancellation: NativeCancellation,
  recording: Recording,
) -> Result<AnalysisRunId, NativeDatabaseError> {
  let duration_ms = i64::try_from(recording.duration.as_millis()).unwrap_or(i64::MAX);
  let lost = recording
    .lost
    .map(|lost| i64::try_from(lost).unwrap_or(i64::MAX));
  database
    .request_write(cancellation, move |context| {
      context.with_transaction(|transaction| {
        let id = transaction.next_id(RUNS)?;
        let failed = |error| NativeDatabaseError::duckdb("save an analysis run", error);
        let connection = transaction.connection();
        connection
          .execute(
            "INSERT INTO analysis_runs \
             (id, goal, process_name, started_at, duration_ms, recording_end, lost) \
             VALUES (?, ?, ?, ?, ?, ?, ?)",
            params![
              id,
              recording.goal.key(),
              recording.process_name,
              format_datetime(&recording.started_at),
              duration_ms,
              recording.end.key(),
              lost
            ],
          )
          .map_err(failed)?;
        for (part, value) in &recording.environment {
          connection
            .execute(
              "INSERT INTO analysis_run_environment (run_id, part, value) \
               VALUES (?, ?, ?)",
              params![id, part.key(), value],
            )
            .map_err(failed)?;
        }
        Ok(AnalysisRunId(id))
      })
    })
    .await
}

/// Delete the outcome of a run.
fn clear_outcome(
  transaction: &NativeTransactionContext<'_, '_>,
  id: AnalysisRunId,
) -> Result<(), NativeDatabaseError> {
  for sql in [
    "DELETE FROM analysis_run_conditions WHERE run_id = ?",
    "DELETE FROM analysis_run_results WHERE run_id = ?",
  ] {
    transaction
      .connection()
      .execute(sql, params![id.0])
      .map_err(|error| NativeDatabaseError::duckdb("delete a run outcome", error))?;
  }
  Ok(())
}

fn write_outcome(
  transaction: &NativeTransactionContext<'_, '_>,
  id: AnalysisRunId,
  outcome: &RunOutcome,
) -> duckdb::Result<()> {
  let connection = transaction.connection();
  for (condition, stated) in &outcome.conditions {
    let text = match &stated.value {
      ConditionValue::Text(text) => Some(text),
      ConditionValue::NotApplicable => None,
    };
    connection.execute(
      "INSERT INTO analysis_run_conditions (run_id, condition, applies, value, source) \
       VALUES (?, ?, ?, ?, ?)",
      params![
        id.0,
        condition.key(),
        text.is_some(),
        text,
        stated.source.key()
      ],
    )?;
  }
  for result in &outcome.results {
    connection.execute(
      "INSERT INTO analysis_run_results \
       (run_id, name, value, unit, higher_is_better, source) VALUES (?, ?, ?, ?, ?, ?)",
      params![
        id.0,
        result.name,
        result.value,
        result.unit,
        result.higher_is_better,
        result.source.key()
      ],
    )?;
  }
  Ok(())
}

pub async fn save_outcome(
  database: &NativeDatabase,
  cancellation: NativeCancellation,
  id: AnalysisRunId,
  outcome: RunOutcome,
) -> Result<Result<(), AnalysisRunRejection>, NativeDatabaseError> {
  database
    .request_write(cancellation, move |context| {
      context.with_transaction(|transaction| {
        let saved: bool = transaction
          .connection()
          .query_row(
            "SELECT EXISTS (SELECT 1 FROM analysis_runs WHERE id = ?)",
            params![id.0],
            |row| row.get(0),
          )
          .map_err(|error| NativeDatabaseError::duckdb("find an analysis run", error))?;
        if !saved {
          return Ok(Err(AnalysisRunRejection::NotFound));
        }
        clear_outcome(transaction, id)?;
        write_outcome(transaction, id, &outcome)
          .map_err(|error| NativeDatabaseError::duckdb("save a run outcome", error))?;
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
        clear_outcome(transaction, id)?;
        let connection = transaction.connection();
        let runs = connection
          .execute(
            "DELETE FROM analysis_run_environment WHERE run_id = ?",
            params![id.0],
          )
          .and_then(|_| {
            connection.execute("DELETE FROM analysis_runs WHERE id = ?", params![id.0])
          })
          .map_err(|error| {
            NativeDatabaseError::duckdb("delete an analysis run", error)
          })?;
        Ok(if runs == 0 {
          Err(AnalysisRunRejection::NotFound)
        } else {
          Ok(())
        })
      })
    })
    .await
}
