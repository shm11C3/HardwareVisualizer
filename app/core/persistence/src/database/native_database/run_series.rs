//! The tables of planned series. The rules are on [`crate::run_series`].

use std::collections::{BTreeMap, HashMap};

use chrono::{DateTime, Utc};
use duckdb::{Connection, OptionalExt, Row, params};

use super::NativeDatabaseError;
use super::runtime::{NativeCancellation, NativeDatabase};
use crate::analysis_run::{
  AnalysisGoal, AnalysisRunId, ConditionValue, RecordingEnd, RunCondition, is_usable,
};
use crate::database::archive_queries::format_datetime;
use crate::run_series::{
  ChangedPart, Comparison, MAX_ROUNDS, RULES_VERSION, Series, SeriesId, SeriesPlan,
  SeriesRejection, SeriesRun,
};

const SERIES: &str = "run_series";

fn unreadable(column: usize, what: &str) -> duckdb::Error {
  duckdb::Error::FromSqlConversionFailure(
    column,
    duckdb::types::Type::Text,
    format!("unreadable series {what}").into(),
  )
}

fn time(row: &Row<'_>, column: usize) -> duckdb::Result<DateTime<Utc>> {
  let text: String = row.get(column)?;
  text.parse().map_err(|_| unreadable(column, "time"))
}

/// A series without its conditions and its runs, which [`read`] adds.
fn decode(row: &Row<'_>) -> duckdb::Result<Series> {
  let goal: String = row.get(1)?;
  let changed_part: String = row.get(3)?;
  Ok(Series {
    id: SeriesId(row.get(0)?),
    plan: SeriesPlan {
      comparison: Comparison {
        goal: AnalysisGoal::from_key(&goal).ok_or_else(|| unreadable(1, "goal"))?,
        process_name: row.get(2)?,
        conditions: BTreeMap::new(),
        changed_part: ChangedPart::from_key(&changed_part)
          .ok_or_else(|| unreadable(3, "changed part"))?,
        baseline: row.get(4)?,
        changed: row.get(5)?,
        result: row.get(6)?,
      },
      runs_per_side: row.get(7)?,
    },
    rules_version: row.get(8)?,
    planned_at: time(row, 9)?,
    rounds: row.get(10)?,
    round_planned_at: time(row, 11)?,
    runs: Vec::new(),
  })
}

fn decode_condition(
  row: &Row<'_>,
) -> duckdb::Result<(i64, (RunCondition, ConditionValue))> {
  let condition: String = row.get(1)?;
  let condition =
    RunCondition::from_key(&condition).ok_or_else(|| unreadable(1, "condition"))?;
  let value: Option<String> = row.get(2)?;
  let value = value.map_or(ConditionValue::NotApplicable, ConditionValue::Text);
  Ok((row.get(0)?, (condition, value)))
}

fn decode_run(row: &Row<'_>) -> duckdb::Result<(i64, SeriesRun)> {
  Ok((
    row.get(0)?,
    SeriesRun {
      place: row.get(1)?,
      run: AnalysisRunId(row.get(2)?),
      usable: row.get(3)?,
    },
  ))
}

fn query<T>(
  connection: &Connection,
  sql: &str,
  decode: fn(&Row<'_>) -> duckdb::Result<T>,
) -> duckdb::Result<Vec<T>> {
  connection.prepare(sql)?.query_map([], decode)?.collect()
}

fn read(connection: &Connection) -> duckdb::Result<Vec<Series>> {
  let mut series = query(
    connection,
    "SELECT id, goal, process_name, changed_part, baseline, changed, result, \
       runs_per_side, rules_version, planned_at, rounds, round_planned_at \
     FROM run_series ORDER BY planned_at DESC, id DESC",
    decode,
  )?;
  let mut conditions: HashMap<i64, BTreeMap<_, _>> = HashMap::new();
  for (id, (condition, value)) in query(
    connection,
    "SELECT series_id, condition, value FROM run_series_conditions",
    decode_condition,
  )? {
    conditions.entry(id).or_default().insert(condition, value);
  }
  let mut runs: HashMap<i64, Vec<_>> = HashMap::new();
  for (id, run) in query(
    connection,
    // Ids grow with the time of saving.
    "SELECT series_id, place, run_id, usable FROM run_series_runs \
     ORDER BY place, run_id",
    decode_run,
  )? {
    runs.entry(id).or_default().push(run);
  }
  for series in &mut series {
    series.plan.comparison.conditions =
      conditions.remove(&series.id.0).unwrap_or_default();
    series.runs = runs.remove(&series.id.0).unwrap_or_default();
  }
  Ok(series)
}

pub async fn list(
  database: &NativeDatabase,
  cancellation: NativeCancellation,
) -> Result<Vec<Series>, NativeDatabaseError> {
  database
    .request_read(cancellation, |context| {
      // One transaction, so a series and its runs come from the same committed state.
      context.with_transaction(|transaction| {
        read(transaction.connection())
          .map_err(|error| NativeDatabaseError::duckdb("read the run series", error))
      })
    })
    .await
}

fn insert(
  connection: &Connection,
  id: i64,
  plan: &SeriesPlan,
  planned_at: &DateTime<Utc>,
) -> duckdb::Result<()> {
  let comparison = &plan.comparison;
  connection.execute(
    "INSERT INTO run_series \
       (id, goal, process_name, changed_part, baseline, changed, result, runs_per_side, \
        rules_version, planned_at, rounds, round_planned_at) \
     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 1, ?)",
    params![
      id,
      comparison.goal.key(),
      comparison.process_name,
      comparison.changed_part.key(),
      comparison.baseline,
      comparison.changed,
      comparison.result,
      plan.runs_per_side,
      RULES_VERSION,
      format_datetime(planned_at),
      format_datetime(planned_at)
    ],
  )?;
  for (condition, value) in &comparison.conditions {
    let text = match value {
      ConditionValue::Text(text) => Some(text),
      ConditionValue::NotApplicable => None,
    };
    connection.execute(
      "INSERT INTO run_series_conditions (series_id, condition, value) VALUES (?, ?, ?)",
      params![id, condition.key(), text],
    )?;
  }
  Ok(())
}

pub async fn plan(
  database: &NativeDatabase,
  cancellation: NativeCancellation,
  plan: SeriesPlan,
  planned_at: DateTime<Utc>,
) -> Result<Result<SeriesId, SeriesRejection>, NativeDatabaseError> {
  database
    .request_write(cancellation, move |context| {
      context.with_transaction(|transaction| {
        let failed = |error| NativeDatabaseError::duckdb("plan a run series", error);
        let connection = transaction.connection();
        let id = transaction.next_id(SERIES)?;
        insert(connection, id, &plan, &planned_at).map_err(failed)?;
        Ok(Ok(SeriesId(id)))
      })
    })
    .await
}

fn find(connection: &Connection, id: SeriesId) -> duckdb::Result<Option<Series>> {
  let mut all = read(connection)?.into_iter();
  Ok(all.find(|series| series.id == id))
}

pub async fn repeat(
  database: &NativeDatabase,
  cancellation: NativeCancellation,
  id: SeriesId,
  planned_at: DateTime<Utc>,
) -> Result<Result<u32, SeriesRejection>, NativeDatabaseError> {
  database
    .request_write(cancellation, move |context| {
      context.with_transaction(|transaction| {
        let failed = |error| NativeDatabaseError::duckdb("repeat a run series", error);
        let connection = transaction.connection();
        let Some(series) = find(connection, id).map_err(failed)? else {
          return Ok(Err(SeriesRejection::SeriesNotFound));
        };
        if series.next_place().is_some() {
          return Ok(Err(SeriesRejection::Unfinished));
        }
        if series.rounds >= MAX_ROUNDS {
          return Ok(Err(SeriesRejection::TooManyRounds));
        }
        let rounds = series.rounds + 1;
        connection
          .execute(
            "UPDATE run_series SET rounds = ?, round_planned_at = ? WHERE id = ?",
            params![rounds, format_datetime(&planned_at), id.0],
          )
          .map_err(failed)?;
        Ok(Ok(rounds))
      })
    })
    .await
}

/// What the series needs to know about a run.
struct Candidate {
  goal: String,
  process_name: String,
  started_at: DateTime<Utc>,
  usable: bool,
  in_series: bool,
}

fn candidate(
  connection: &Connection,
  run: AnalysisRunId,
) -> duckdb::Result<Option<Candidate>> {
  connection
    .query_row(
      "SELECT goal, process_name, recording_end, lost, started_at, \
         EXISTS (SELECT 1 FROM run_series_runs WHERE run_id = analysis_runs.id) \
       FROM analysis_runs WHERE id = ?",
      params![run.0],
      |row| {
        let end: String = row.get(2)?;
        let end = RecordingEnd::from_key(&end).ok_or_else(|| unreadable(2, "run end"))?;
        let started_at: String = row.get(4)?;
        Ok(Candidate {
          goal: row.get(0)?,
          process_name: row.get(1)?,
          usable: is_usable(end, row.get(3)?),
          started_at: started_at.parse().map_err(|_| unreadable(4, "run time"))?,
          in_series: row.get(5)?,
        })
      },
    )
    .optional()
}

pub async fn add_run(
  database: &NativeDatabase,
  cancellation: NativeCancellation,
  id: SeriesId,
  run: AnalysisRunId,
) -> Result<Result<u32, SeriesRejection>, NativeDatabaseError> {
  database
    .request_write(cancellation, move |context| {
      context.with_transaction(|transaction| {
        let failed = |error| NativeDatabaseError::duckdb("add a run to a series", error);
        let connection = transaction.connection();
        let Some(series) = find(connection, id).map_err(failed)? else {
          return Ok(Err(SeriesRejection::SeriesNotFound));
        };
        let Some(candidate) = candidate(connection, run).map_err(failed)? else {
          return Ok(Err(SeriesRejection::RunNotFound));
        };
        if candidate.in_series {
          return Ok(Err(SeriesRejection::AlreadyInSeries));
        }
        let comparison = &series.plan.comparison;
        if candidate.goal != comparison.goal.key()
          || candidate.process_name != comparison.process_name
        {
          return Ok(Err(SeriesRejection::AnotherApplication));
        }
        if candidate.started_at < series.round_planned_at {
          return Ok(Err(SeriesRejection::RecordedBeforePlan));
        }
        let Some(place) = series.next_place() else {
          return Ok(Err(SeriesRejection::Complete));
        };
        connection
          .execute(
            "INSERT INTO run_series_runs (run_id, series_id, place, usable) \
             VALUES (?, ?, ?, ?)",
            params![run.0, id.0, place, candidate.usable],
          )
          .map_err(failed)?;
        Ok(Ok(place))
      })
    })
    .await
}

pub async fn delete(
  database: &NativeDatabase,
  cancellation: NativeCancellation,
  id: SeriesId,
) -> Result<Result<(), SeriesRejection>, NativeDatabaseError> {
  database
    .request_write(cancellation, move |context| {
      context.with_transaction(|transaction| {
        let connection = transaction.connection();
        let mut deleted = 0;
        for sql in [
          "DELETE FROM run_series_conditions WHERE series_id = ?",
          "DELETE FROM run_series_runs WHERE series_id = ?",
          "DELETE FROM run_series WHERE id = ?",
        ] {
          deleted = connection
            .execute(sql, params![id.0])
            .map_err(|error| NativeDatabaseError::duckdb("delete a run series", error))?;
        }
        Ok(if deleted == 0 {
          Err(SeriesRejection::SeriesNotFound)
        } else {
          Ok(())
        })
      })
    })
    .await
}
