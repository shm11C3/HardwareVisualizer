//! Saved Analysis Runs of Performance Analysis (#3216).
//!
//! An Analysis Run is a recording that the user started on purpose. This module
//! keeps what describes a run: its Analysis Goal, its application and its
//! interval, and for the benchmark goal the score. The Performance Evidence of a
//! run gets tables of its own once its form is settled.
//!
//! - **A run without a score stays.** The user may enter it later, and a score
//!   that could not be read from the program must not cost the recording (#3218).
//! - **What the user does not know stays unknown.** Scores are only comparable
//!   when everything beside them is the same, so an unknown version is `None` and
//!   never a guess.
//! - **Only the user deletes a run.** Comparisons need old runs, and a run cannot
//!   be recorded again. The Retention Period of the Hardware Archive does not
//!   apply.
//! - **The application is known by its executable's name.** A path can contain the
//!   user name (DP-01), so a name that is a path is refused.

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

/// Where a score comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScoreSource {
  /// Read from the output of the benchmark.
  Program,
  /// Entered by the user.
  User,
}

impl ScoreSource {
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

/// The score of a run and what has to be the same before it is compared with
/// another one. `None` is a value that nobody stated.
#[derive(Debug, Clone, PartialEq)]
pub struct BenchmarkResult {
  pub benchmark: String,
  pub version: Option<String>,
  /// The part of the benchmark that gave the score, such as its CPU test.
  pub test: Option<String>,
  /// The preset or the options of the test.
  pub settings: Option<String>,
  /// The device that the test used.
  pub device: Option<String>,
  pub score: f64,
  pub unit: Option<String>,
  /// `false` for a result such as a completion time.
  pub higher_is_better: bool,
  pub source: ScoreSource,
}

impl BenchmarkResult {
  /// The result without surrounding spaces, and with blank text as unknown.
  fn checked(self) -> Result<Self, AnalysisRunRejection> {
    let benchmark =
      stated(Some(self.benchmark)).ok_or(AnalysisRunRejection::NoBenchmarkName)?;
    if !self.score.is_finite() {
      return Err(AnalysisRunRejection::ScoreNotANumber);
    }
    Ok(Self {
      benchmark,
      version: stated(self.version),
      test: stated(self.test),
      settings: stated(self.settings),
      device: stated(self.device),
      unit: stated(self.unit),
      ..self
    })
  }
}

fn stated(text: Option<String>) -> Option<String> {
  text
    .map(|text| text.trim().to_owned())
    .filter(|text| !text.is_empty())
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
}

impl Recording {
  fn check(&self) -> Result<(), AnalysisRunRejection> {
    let name = &self.process_name;
    if name.trim().is_empty() || name.contains(['/', '\\']) {
      return Err(AnalysisRunRejection::NotAnExecutableName);
    }
    Ok(())
  }
}

/// Names one saved run. The id of a deleted run is never given out again.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct AnalysisRunId(pub(crate) i64);

#[derive(Debug, Clone, PartialEq)]
pub struct AnalysisRun {
  pub id: AnalysisRunId,
  pub recording: Recording,
  /// `None` until a score is saved, and always for the other goals.
  pub benchmark_result: Option<BenchmarkResult>,
}

/// Why a write was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum AnalysisRunRejection {
  #[error("the application of a run is the name of an executable, not a path")]
  NotAnExecutableName,
  #[error("a score needs the name of its benchmark")]
  NoBenchmarkName,
  #[error("the score is not a finite number")]
  ScoreNotANumber,
  #[error("the run does not have the benchmark goal")]
  OtherGoal,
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
  recording.check()?;
  Ok(dispatch::analysis_run::save(recording).await?)
}

/// Save the score of a run. It replaces a score that the run already has, so that
/// a mistyped one can be corrected.
pub async fn save_benchmark_result(
  id: AnalysisRunId,
  result: BenchmarkResult,
) -> Result<(), AnalysisRunWriteError> {
  let result = result.checked()?;
  Ok(dispatch::analysis_run::save_benchmark_result(id, result).await??)
}

/// Delete a run with everything that belongs to it.
pub async fn delete(id: AnalysisRunId) -> Result<(), AnalysisRunWriteError> {
  Ok(dispatch::analysis_run::delete(id).await??)
}

#[cfg(test)]
mod tests {
  use super::*;

  fn result(benchmark: &str, score: f64) -> BenchmarkResult {
    BenchmarkResult {
      benchmark: benchmark.to_owned(),
      version: Some(" 26.03 ".to_owned()),
      test: Some("  ".to_owned()),
      settings: None,
      device: None,
      score,
      unit: Some("MIPS".to_owned()),
      higher_is_better: true,
      source: ScoreSource::User,
    }
  }

  #[test]
  fn blank_text_of_a_result_is_unknown() {
    let checked = result(" 7-Zip ", 108_498.0).checked().unwrap();

    assert_eq!(checked.benchmark, "7-Zip");
    assert_eq!(checked.version.as_deref(), Some("26.03"));
    assert_eq!(checked.test, None);
  }

  #[test]
  fn a_result_needs_a_benchmark_and_a_number() {
    assert_eq!(
      result(" ", 1.0).checked(),
      Err(AnalysisRunRejection::NoBenchmarkName)
    );
    for score in [f64::NAN, f64::INFINITY] {
      assert_eq!(
        result("7-Zip", score).checked(),
        Err(AnalysisRunRejection::ScoreNotANumber)
      );
    }
    assert!(result("7-Zip", 0.0).checked().is_ok());
  }

  #[test]
  fn the_application_is_a_name_and_not_a_path() {
    let check = |name: &str| {
      Recording {
        goal: AnalysisGoal::Latency,
        process_name: name.to_owned(),
        started_at: DateTime::UNIX_EPOCH,
        duration: Duration::ZERO,
      }
      .check()
    };

    assert_eq!(check("My Game.exe"), Ok(()));
    for name in ["", " ", r"C:\Users\me\game.exe", "/home/me/game"] {
      assert_eq!(check(name), Err(AnalysisRunRejection::NotAnExecutableName));
    }
  }
}
