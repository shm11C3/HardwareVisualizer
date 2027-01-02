//! Saved Analysis Runs of Performance Analysis (#3216).
//!
//! An Analysis Run is a recording that the user started on purpose. This module
//! keeps what describes a run: its Analysis Goal, its application and its
//! interval, and its outcome. The Performance Evidence of a run gets tables of its
//! own once its form is settled.
//!
//! - **One form of outcome serves every goal.** A frame rate, a response time and a
//!   benchmark score are all named values with a unit and a direction, so that a
//!   Run Comparison needs to know only one form.
//! - **A run without an outcome stays.** The user may enter it later, and a score
//!   that could not be read from the program must not cost the recording (#3218).
//! - **What nobody stated stays unknown.** Outcomes are only comparable when their
//!   conditions are the same, so an unknown version is missing and never a guess.
//!   It is not the same as a condition that does not apply.
//! - **Only the user deletes a run.** Comparisons need old runs, and a run cannot
//!   be recorded again. The Retention Period of the Hardware Archive does not
//!   apply.
//! - **The application is known by its executable's name.** A path can contain the
//!   user name (DP-01), so a name that is a path is refused.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use chrono::{DateTime, Utc};

use crate::database::dispatch::{self, DispatchError};

/// What the user wants to explain or improve with a run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnalysisGoal {
  /// The application is slow to respond.
  Latency,
  /// A benchmark score, its throughput or its completion time.
  Benchmark,
  /// The frame rate and how steady it is.
  FrameRate,
}

impl AnalysisGoal {
  const ALL: [Self; 3] = [Self::Latency, Self::Benchmark, Self::FrameRate];

  /// The stored spelling. Stable: it is written into the native database.
  pub(crate) const fn key(self) -> &'static str {
    match self {
      Self::Latency => "latency",
      Self::Benchmark => "benchmark",
      Self::FrameRate => "frame_rate",
    }
  }

  pub(crate) fn from_key(key: &str) -> Option<Self> {
    Self::ALL.into_iter().find(|goal| goal.key() == key)
  }
}

/// Where a stored value comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValueSource {
  /// Measured by this app, or read from the program that ran.
  Program,
  /// Entered by the user.
  User,
}

impl ValueSource {
  const ALL: [Self; 2] = [Self::Program, Self::User];

  /// The stored spelling. Stable: it is written into the native database.
  pub(crate) const fn key(self) -> &'static str {
    match self {
      Self::Program => "program",
      Self::User => "user",
    }
  }

  pub(crate) fn from_key(key: &str) -> Option<Self> {
    Self::ALL.into_iter().find(|source| source.key() == key)
  }
}

/// What has to be the same before the results of two runs are compared.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RunCondition {
  /// What ran: the benchmark, the scene of a game, or the operation that was slow.
  Workload,
  /// The version of the benchmark or the application.
  Version,
  /// The preset of the benchmark, or the settings of the application.
  Settings,
  /// The device that did the work, when there was a choice.
  Device,
}

impl RunCondition {
  pub const ALL: [Self; 4] =
    [Self::Workload, Self::Version, Self::Settings, Self::Device];

  /// The stored spelling. Stable: it is written into the native database.
  pub(crate) const fn key(self) -> &'static str {
    match self {
      Self::Workload => "workload",
      Self::Version => "version",
      Self::Settings => "settings",
      Self::Device => "device",
    }
  }

  pub(crate) fn from_key(key: &str) -> Option<Self> {
    Self::ALL
      .into_iter()
      .find(|condition| condition.key() == key)
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConditionValue {
  Text(String),
  /// The run has no such condition, for example a benchmark without settings. This
  /// is known, unlike a condition that nobody stated.
  NotApplicable,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatedCondition {
  pub value: ConditionValue,
  pub source: ValueSource,
}

/// One measured value of a run, such as an average frame rate or a score.
#[derive(Debug, Clone, PartialEq)]
pub struct RunResult {
  /// What was measured. A run has each name once.
  pub name: String,
  pub value: f64,
  /// `None` when the value has no unit. An unknown unit cannot be saved, because a
  /// time in minutes would look comparable with one in seconds.
  pub unit: Option<String>,
  /// `false` for a result such as a completion time.
  pub higher_is_better: bool,
  pub source: ValueSource,
}

/// What a run achieved, and under which conditions.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RunOutcome {
  /// A condition that is missing here is one that nobody stated.
  pub conditions: BTreeMap<RunCondition, StatedCondition>,
  /// Ordered by name when read.
  pub results: Vec<RunResult>,
}

impl RunOutcome {
  /// The outcome without surrounding spaces, and with a blank condition as one that
  /// nobody stated.
  fn checked(self) -> Result<Self, AnalysisRunRejection> {
    let conditions = self
      .conditions
      .into_iter()
      .filter_map(|(condition, stated)| {
        let value = match stated.value {
          ConditionValue::Text(text) => ConditionValue::Text(filled(&text)?),
          ConditionValue::NotApplicable => ConditionValue::NotApplicable,
        };
        Some((condition, StatedCondition { value, ..stated }))
      })
      .collect();

    let mut names = BTreeSet::new();
    let mut results = Vec::with_capacity(self.results.len());
    for result in self.results {
      let name = filled(&result.name).ok_or(AnalysisRunRejection::NoResultName)?;
      let unit = result
        .unit
        .map(|unit| filled(&unit).ok_or(AnalysisRunRejection::UnknownUnit))
        .transpose()?;
      if !result.value.is_finite() {
        return Err(AnalysisRunRejection::ResultNotANumber);
      }
      if !names.insert(name.clone()) {
        return Err(AnalysisRunRejection::RepeatedResultName);
      }
      results.push(RunResult {
        name,
        unit,
        ..result
      });
    }
    Ok(Self {
      conditions,
      results,
    })
  }
}

pub(crate) fn filled(text: &str) -> Option<String> {
  let text = text.trim();
  (!text.is_empty()).then(|| text.to_owned())
}

/// A part of the PC that can change a result without being a condition of the run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum EnvironmentPart {
  Cpu,
  /// Every graphics card, because the one that did the work is not always known.
  GraphicsCards,
  Memory,
  Motherboard,
  GraphicsDriver,
  OperatingSystem,
}

impl EnvironmentPart {
  pub const ALL: [Self; 6] = [
    Self::Cpu,
    Self::GraphicsCards,
    Self::Memory,
    Self::Motherboard,
    Self::GraphicsDriver,
    Self::OperatingSystem,
  ];

  /// The stored spelling. Stable: it is written into the native database.
  pub(crate) const fn key(self) -> &'static str {
    match self {
      Self::Cpu => "cpu",
      Self::GraphicsCards => "graphics_cards",
      Self::Memory => "memory",
      Self::Motherboard => "motherboard",
      Self::GraphicsDriver => "graphics_driver",
      Self::OperatingSystem => "operating_system",
    }
  }

  pub(crate) fn from_key(key: &str) -> Option<Self> {
    Self::ALL.into_iter().find(|part| part.key() == key)
  }
}

/// Why a recording ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordingEnd {
  Stopped,
  TimeLimit,
  SystemSuspended,
  RecorderFailed,
}

impl RecordingEnd {
  const ALL: [Self; 4] = [
    Self::Stopped,
    Self::TimeLimit,
    Self::SystemSuspended,
    Self::RecorderFailed,
  ];

  /// The stored spelling. Stable: it is written into the native database.
  pub(crate) const fn key(self) -> &'static str {
    match self {
      Self::Stopped => "stopped",
      Self::TimeLimit => "time_limit",
      Self::SystemSuspended => "system_suspended",
      Self::RecorderFailed => "recorder_failed",
    }
  }

  pub(crate) fn from_key(key: &str) -> Option<Self> {
    Self::ALL.into_iter().find(|end| end.key() == key)
  }
}

/// Whether a recording can count in a comparison: nothing cut it short, and it is known
/// that nothing was lost.
pub(crate) fn is_usable(end: RecordingEnd, lost: Option<u64>) -> bool {
  matches!(end, RecordingEnd::Stopped | RecordingEnd::TimeLimit) && lost == Some(0)
}

/// A recording that has ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recording {
  pub goal: AnalysisGoal,
  /// The name of the executable, as in the process records of the Hardware
  /// Archive.
  pub process_name: String,
  /// Kept to the millisecond.
  pub started_at: DateTime<Utc>,
  /// Kept to the millisecond. Not an end time, because the clock of the PC can be
  /// set while a recording runs.
  pub duration: Duration,
  pub end: RecordingEnd,
  /// What the recorders lost, whatever they count. `None` when that is not known,
  /// which is not the same as no loss.
  pub lost: Option<u64>,
  /// As the application read it at the start. A part that could not be read is
  /// missing here and never a guess.
  pub environment: BTreeMap<EnvironmentPart, String>,
}

impl Recording {
  /// The recording without surrounding spaces in its environment, and with a blank
  /// part as one that could not be read.
  fn checked(self) -> Result<Self, AnalysisRunRejection> {
    let name = &self.process_name;
    if name.trim().is_empty() || name.contains(['/', '\\']) {
      return Err(AnalysisRunRejection::NotAnExecutableName);
    }
    let environment = self
      .environment
      .into_iter()
      .filter_map(|(part, text)| Some((part, filled(&text)?)))
      .collect();
    Ok(Self {
      environment,
      ..self
    })
  }
}

/// Names one saved run. The id of a deleted run is never given out again.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct AnalysisRunId(pub(crate) i64);

#[derive(Debug, Clone, PartialEq)]
pub struct AnalysisRun {
  pub id: AnalysisRunId,
  pub recording: Recording,
  /// Empty until one is saved.
  pub outcome: RunOutcome,
}

/// Why a write was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum AnalysisRunRejection {
  #[error("the application of a run is the name of an executable, not a path")]
  NotAnExecutableName,
  #[error("a result needs a name")]
  NoResultName,
  #[error("two results of the run have the same name")]
  RepeatedResultName,
  #[error("the unit of a result is blank")]
  UnknownUnit,
  #[error("the value of a result is not a finite number")]
  ResultNotANumber,
  /// The run does not exist (any more).
  #[error("the run is not saved")]
  NotFound,
}

#[derive(Debug, thiserror::Error)]
pub enum AnalysisRunWriteError {
  #[error(transparent)]
  Rejected(#[from] AnalysisRunRejection),
  #[error(transparent)]
  Database(#[from] DispatchError),
}

/// Every saved run, the latest first.
pub async fn list() -> Result<Vec<AnalysisRun>, DispatchError> {
  dispatch::analysis_run::list().await
}

/// Save a recording that has ended.
pub async fn save(recording: Recording) -> Result<AnalysisRunId, AnalysisRunWriteError> {
  let recording = recording.checked()?;
  Ok(dispatch::analysis_run::save(recording).await?)
}

/// Save the outcome of a run. It replaces the whole outcome that the run already
/// has, so that a mistyped name or value can be corrected.
pub async fn save_outcome(
  id: AnalysisRunId,
  outcome: RunOutcome,
) -> Result<(), AnalysisRunWriteError> {
  let outcome = outcome.checked()?;
  Ok(dispatch::analysis_run::save_outcome(id, outcome).await??)
}

/// Delete a run with everything that belongs to it.
pub async fn delete(id: AnalysisRunId) -> Result<(), AnalysisRunWriteError> {
  Ok(dispatch::analysis_run::delete(id).await??)
}

#[cfg(test)]
mod tests {
  use super::*;

  fn result(name: &str, value: f64) -> RunResult {
    RunResult {
      name: name.to_owned(),
      value,
      unit: Some(" MIPS ".to_owned()),
      higher_is_better: true,
      source: ValueSource::User,
    }
  }

  fn outcome(results: Vec<RunResult>) -> RunOutcome {
    RunOutcome {
      results,
      ..RunOutcome::default()
    }
  }

  #[test]
  fn a_blank_condition_is_unknown_and_not_inapplicable() {
    let text = |text: &str| ConditionValue::Text(text.to_owned());
    let stated = |value| StatedCondition {
      value,
      source: ValueSource::User,
    };
    let checked = RunOutcome {
      conditions: BTreeMap::from([
        (RunCondition::Workload, stated(text(" 7-Zip "))),
        (RunCondition::Version, stated(text("  "))),
        (
          RunCondition::Settings,
          stated(ConditionValue::NotApplicable),
        ),
      ]),
      results: vec![],
    }
    .checked()
    .unwrap();

    assert_eq!(
      checked.conditions,
      BTreeMap::from([
        (RunCondition::Workload, stated(text("7-Zip"))),
        (
          RunCondition::Settings,
          stated(ConditionValue::NotApplicable),
        ),
      ])
    );
  }

  #[test]
  fn a_result_has_a_name_a_number_and_a_known_unit() {
    let checked = outcome(vec![result(" Compressing ", 0.0)])
      .checked()
      .unwrap();
    assert_eq!(checked.results[0].name, "Compressing");
    assert_eq!(checked.results[0].unit.as_deref(), Some("MIPS"));

    let without_unit = |unit: Option<&str>| {
      outcome(vec![RunResult {
        unit: unit.map(str::to_owned),
        ..result("Total", 1.0)
      }])
      .checked()
    };
    assert_eq!(without_unit(None).unwrap().results[0].unit, None);
    assert_eq!(
      without_unit(Some(" ")),
      Err(AnalysisRunRejection::UnknownUnit)
    );

    for (results, rejection) in [
      (vec![result(" ", 1.0)], AnalysisRunRejection::NoResultName),
      (
        vec![result("Total", f64::NAN)],
        AnalysisRunRejection::ResultNotANumber,
      ),
      (
        vec![result("Total", f64::INFINITY)],
        AnalysisRunRejection::ResultNotANumber,
      ),
      (
        vec![result("Total", 1.0), result("Total ", 2.0)],
        AnalysisRunRejection::RepeatedResultName,
      ),
    ] {
      assert_eq!(outcome(results).checked(), Err(rejection));
    }
  }

  fn recording(process_name: &str) -> Recording {
    Recording {
      goal: AnalysisGoal::Latency,
      process_name: process_name.to_owned(),
      started_at: DateTime::UNIX_EPOCH,
      duration: Duration::ZERO,
      end: RecordingEnd::Stopped,
      lost: Some(0),
      environment: BTreeMap::new(),
    }
  }

  #[test]
  fn a_blank_part_of_the_environment_is_unknown() {
    let text = |part, text: &str| (part, text.to_owned());
    let recording = Recording {
      environment: BTreeMap::from([
        text(EnvironmentPart::Cpu, " Fixture CPU "),
        text(EnvironmentPart::GraphicsDriver, " "),
      ]),
      ..recording("game.exe")
    };

    assert_eq!(
      recording.checked().unwrap().environment,
      BTreeMap::from([text(EnvironmentPart::Cpu, "Fixture CPU")])
    );
  }

  #[test]
  fn a_recording_that_is_cut_short_or_lost_something_is_not_usable() {
    assert!(is_usable(RecordingEnd::Stopped, Some(0)));
    assert!(is_usable(RecordingEnd::TimeLimit, Some(0)));
    assert!(!is_usable(RecordingEnd::SystemSuspended, Some(0)));
    assert!(!is_usable(RecordingEnd::RecorderFailed, Some(0)));
    assert!(!is_usable(RecordingEnd::Stopped, Some(1)));
    assert!(!is_usable(RecordingEnd::Stopped, None));
  }

  #[test]
  fn stored_keys_are_read_back() {
    for part in EnvironmentPart::ALL {
      assert_eq!(EnvironmentPart::from_key(part.key()), Some(part));
    }
    for end in RecordingEnd::ALL {
      assert_eq!(RecordingEnd::from_key(end.key()), Some(end));
    }
  }

  #[test]
  fn the_application_is_a_name_and_not_a_path() {
    let check = |name: &str| recording(name).checked().map(|_| ());

    assert_eq!(check("My Game.exe"), Ok(()));
    for name in ["", " ", r"C:\Users\me\game.exe", "/home/me/game"] {
      assert_eq!(check(name), Err(AnalysisRunRejection::NotAnExecutableName));
    }
  }
}
