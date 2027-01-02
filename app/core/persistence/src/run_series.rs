//! Planned series of Analysis Runs, the only way to confirm a difference (#3221).
//!
//! - **The plan is saved before the first run** and never changes. A number of runs
//!   that is chosen after looking at the results finds differences that do not exist.
//! - **The application gives the order**, so that the sides alternate and a PC that
//!   warms up does not look like an effect.
//! - **One thing changes.** Everything else of the plan is stated once for both sides.
//! - **A repetition is another round of the same series.** Nothing has to find out later
//!   whether two series ask the same question, and no earlier round gets lost.
//! - **Runs outlive their series.** Deleting a series keeps them as saved runs. A
//!   deleted run stays known to its series, which can no longer be confirmed.

use std::collections::BTreeMap;

use chrono::{DateTime, Utc};

use crate::analysis_run::{
  AnalysisGoal, AnalysisRunId, ConditionValue, EnvironmentPart, RunCondition, filled,
};
use crate::database::dispatch::{self, DispatchError};

/// Fewer runs on a side give no verdict.
pub const MIN_RUNS_PER_SIDE: u32 = 4;

/// The rate of wrong differences was calculated for up to this many rounds.
pub const MAX_ROUNDS: u32 = 3;

/// The version of the rules that new series are planned with.
pub const RULES_VERSION: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
  Baseline,
  Changed,
}

/// What the user changes between the sides.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangedPart {
  Condition(RunCondition),
  Environment(EnvironmentPart),
}

impl ChangedPart {
  /// The stored spelling. The keys of both kinds are different.
  pub(crate) const fn key(self) -> &'static str {
    match self {
      Self::Condition(condition) => condition.key(),
      Self::Environment(part) => part.key(),
    }
  }

  pub(crate) fn from_key(key: &str) -> Option<Self> {
    let condition = RunCondition::from_key(key).map(Self::Condition);
    condition.or_else(|| EnvironmentPart::from_key(key).map(Self::Environment))
  }
}

/// The question that a series answers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Comparison {
  pub goal: AnalysisGoal,
  /// The name of the executable, as in the runs.
  pub process_name: String,
  /// Every condition except the one that changes.
  pub conditions: BTreeMap<RunCondition, ConditionValue>,
  pub changed_part: ChangedPart,
  pub baseline: String,
  pub changed: String,
  /// The name of the result that decides.
  pub result: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeriesPlan {
  pub comparison: Comparison,
  /// In each round.
  pub runs_per_side: u32,
}

impl SeriesPlan {
  fn checked(self) -> Result<Self, SeriesRejection> {
    let Comparison {
      goal,
      process_name,
      conditions,
      changed_part,
      baseline,
      changed,
      result,
    } = self.comparison;
    if self.runs_per_side < MIN_RUNS_PER_SIDE {
      return Err(SeriesRejection::TooFewRuns);
    }
    let text = |text: String| filled(&text).ok_or(SeriesRejection::Blank);
    let (baseline, changed) = (text(baseline)?, text(changed)?);
    if baseline == changed {
      return Err(SeriesRejection::NothingChanges);
    }

    let mut stated = BTreeMap::new();
    for condition in RunCondition::ALL {
      if changed_part == ChangedPart::Condition(condition) {
        continue;
      }
      let value = match conditions.get(&condition) {
        Some(ConditionValue::Text(value)) => ConditionValue::Text(text(value.clone())?),
        Some(ConditionValue::NotApplicable) => ConditionValue::NotApplicable,
        None => return Err(SeriesRejection::UnknownCondition(condition)),
      };
      stated.insert(condition, value);
    }
    Ok(Self {
      comparison: Comparison {
        goal,
        process_name: text(process_name)?,
        conditions: stated,
        changed_part,
        baseline,
        changed,
        result: text(result)?,
      },
      ..self
    })
  }
}

/// The side of each place, counted from zero: A B B A, and so on.
///
/// Every two runs hold one of each side, and neither side is always the first.
pub const fn side_at(place: u32) -> Side {
  match place % 4 {
    0 | 3 => Side::Baseline,
    _ => Side::Changed,
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SeriesId(pub(crate) i64);

/// A run that was recorded for a place of the series.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SeriesRun {
  pub place: u32,
  /// The run may have been deleted since.
  pub run: AnalysisRunId,
  /// The recording was not cut short and lost nothing. Otherwise, the place is
  /// recorded again.
  pub usable: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Series {
  pub id: SeriesId,
  pub plan: SeriesPlan,
  pub rules_version: u32,
  /// Kept to the millisecond.
  pub planned_at: DateTime<Utc>,
  /// How many times the plan is recorded: once, and once more for each repetition.
  pub rounds: u32,
  /// When the latest round was planned.
  pub round_planned_at: DateTime<Utc>,
  /// Ordered by place, and within a place by the time of recording.
  pub runs: Vec<SeriesRun>,
}

impl Series {
  pub(crate) const fn places_per_round(&self) -> u32 {
    self.plan.runs_per_side.saturating_mul(2)
  }

  /// The place to record next. `None` when every place has a usable run.
  pub fn next_place(&self) -> Option<u32> {
    (0..self.places_per_round().saturating_mul(self.rounds)).find(|place| {
      let mut runs = self.runs.iter();
      !runs.any(|run| run.place == *place && run.usable)
    })
  }

  /// The rounds without a place to record.
  pub fn complete_rounds(&self) -> u32 {
    let next = self.next_place();
    next.map_or(self.rounds, |place| place / self.places_per_round())
  }
}

/// Why a write was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum SeriesRejection {
  #[error("a series needs at least four runs on each side")]
  TooFewRuns,
  #[error("a part of the plan is blank")]
  Blank,
  #[error("both sides of the series are the same")]
  NothingChanges,
  /// A difference in an unknown condition would go unnoticed.
  #[error("a condition of the series is unknown")]
  UnknownCondition(RunCondition),
  /// It is continued instead of repeated.
  #[error("the series is unfinished")]
  Unfinished,
  #[error("the series was repeated too often")]
  TooManyRounds,
  #[error("the series is complete")]
  Complete,
  #[error("the run is of another application or goal")]
  AnotherApplication,
  /// A result that is already known must not decide which runs count.
  #[error("the run was recorded before its round was planned")]
  RecordedBeforePlan,
  #[error("the run already belongs to a series")]
  AlreadyInSeries,
  /// The series does not exist (any more).
  #[error("the series is not saved")]
  SeriesNotFound,
  /// The run does not exist (any more).
  #[error("the run is not saved")]
  RunNotFound,
}

#[derive(Debug, thiserror::Error)]
pub enum SeriesWriteError {
  #[error(transparent)]
  Rejected(#[from] SeriesRejection),
  #[error(transparent)]
  Database(#[from] DispatchError),
}

/// Every series, the latest first.
pub async fn list() -> Result<Vec<Series>, DispatchError> {
  dispatch::run_series::list().await
}

/// Save a plan before its first run.
pub async fn plan(
  plan: SeriesPlan,
  now: DateTime<Utc>,
) -> Result<SeriesId, SeriesWriteError> {
  let plan = plan.checked()?;
  Ok(dispatch::run_series::plan(plan, now).await??)
}

/// Plan another round of a complete series, and answer how many it has now.
pub async fn repeat(id: SeriesId, now: DateTime<Utc>) -> Result<u32, SeriesWriteError> {
  Ok(dispatch::run_series::repeat(id, now).await??)
}

/// Give a saved run the next place of the series, and answer which one it was.
pub async fn add_run(id: SeriesId, run: AnalysisRunId) -> Result<u32, SeriesWriteError> {
  Ok(dispatch::run_series::add_run(id, run).await??)
}

/// Delete a series and keep its runs.
pub async fn delete(id: SeriesId) -> Result<(), SeriesWriteError> {
  Ok(dispatch::run_series::delete(id).await??)
}

#[cfg(test)]
mod tests {
  use super::*;

  fn text(text: &str) -> ConditionValue {
    ConditionValue::Text(text.to_owned())
  }

  fn plan() -> SeriesPlan {
    SeriesPlan {
      comparison: Comparison {
        goal: AnalysisGoal::FrameRate,
        process_name: "game.exe".to_owned(),
        conditions: BTreeMap::from([
          (RunCondition::Workload, text(" Harbor ")),
          (RunCondition::Version, text("1.2")),
          (RunCondition::Device, ConditionValue::NotApplicable),
        ]),
        changed_part: ChangedPart::Condition(RunCondition::Settings),
        baseline: " 4K".to_owned(),
        changed: "1440p ".to_owned(),
        result: "Mean frame time".to_owned(),
      },
      runs_per_side: 4,
    }
  }

  fn rejected(change: impl FnOnce(&mut SeriesPlan)) -> SeriesRejection {
    let mut plan = plan();
    change(&mut plan);
    plan.checked().unwrap_err()
  }

  #[test]
  fn text_is_kept_without_surrounding_spaces() {
    let comparison = plan().checked().unwrap().comparison;

    assert_eq!(
      comparison.conditions[&RunCondition::Workload],
      text("Harbor")
    );
    assert_eq!(
      (&*comparison.baseline, &*comparison.changed),
      ("4K", "1440p")
    );
  }

  #[test]
  fn a_plan_that_cannot_confirm_anything_is_refused() {
    assert_eq!(
      rejected(|plan| plan.runs_per_side = 3),
      SeriesRejection::TooFewRuns
    );
    assert_eq!(
      rejected(|plan| plan.comparison.changed = "4K".to_owned()),
      SeriesRejection::NothingChanges
    );
    assert_eq!(
      rejected(|plan| plan.comparison.result = " ".to_owned()),
      SeriesRejection::Blank
    );
    assert_eq!(
      rejected(|plan| {
        plan.comparison.conditions.remove(&RunCondition::Version);
      }),
      SeriesRejection::UnknownCondition(RunCondition::Version)
    );
  }

  #[test]
  fn the_condition_that_changes_is_stated_by_the_sides_only() {
    let mut stated_twice = plan();
    let conditions = &mut stated_twice.comparison.conditions;
    conditions.insert(RunCondition::Settings, text("8K"));

    assert_eq!(stated_twice.checked(), plan().checked());

    // When a part of the PC changes, every condition has to be stated.
    let driver = ChangedPart::Environment(EnvironmentPart::GraphicsDriver);
    assert_eq!(
      rejected(|plan| plan.comparison.changed_part = driver),
      SeriesRejection::UnknownCondition(RunCondition::Settings)
    );
  }

  #[test]
  fn every_two_places_hold_both_sides() {
    use Side::{Baseline, Changed};
    let sides: Vec<_> = (0..8).map(side_at).collect();

    assert_eq!(
      sides,
      [
        Baseline, Changed, Changed, Baseline, Baseline, Changed, Changed, Baseline
      ]
    );
  }

  #[test]
  fn a_place_without_a_usable_run_is_recorded_again() {
    let mut series = Series {
      id: SeriesId(1),
      plan: plan(),
      rules_version: RULES_VERSION,
      planned_at: DateTime::UNIX_EPOCH,
      rounds: 1,
      round_planned_at: DateTime::UNIX_EPOCH,
      runs: Vec::new(),
    };
    let run = |place, usable| SeriesRun {
      place,
      run: AnalysisRunId(0),
      usable,
    };
    assert_eq!(series.next_place(), Some(0));

    series.runs = vec![run(0, true), run(1, false)];
    assert_eq!(series.next_place(), Some(1));

    series.runs = (0..8).map(|place| run(place, true)).collect();
    assert_eq!(series.next_place(), None);
    assert_eq!(series.complete_rounds(), 1);

    series.rounds = 2;
    assert_eq!(series.next_place(), Some(8));
    assert_eq!(series.complete_rounds(), 1);
    series.runs.remove(7);
    assert_eq!(series.complete_rounds(), 0);
  }

  #[test]
  fn stored_keys_name_one_changed_part() {
    let conditions = RunCondition::ALL.map(ChangedPart::Condition);
    let parts = EnvironmentPart::ALL.map(ChangedPart::Environment);
    for part in conditions.into_iter().chain(parts) {
      assert_eq!(ChangedPart::from_key(part.key()), Some(part));
    }
  }
}
