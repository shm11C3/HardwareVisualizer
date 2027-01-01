//! Whether the scores of saved Analysis Runs can be compared (#3221).
//!
//! Two scores say something about a change only when both come from the same
//! test. This is the first step of the
//! [benchmark logic](../../../../docs/design/performance-analysis.md#from-score-to-answer).
//! How much the scores differ is not judged here.

use crate::analysis_run::BenchmarkResult;

/// What has to be the same in every run before their scores are compared.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScoreCondition {
  Benchmark,
  Version,
  Test,
  Settings,
  Device,
  Unit,
  /// Whether a higher or a lower score is better.
  Direction,
}

/// Why a condition does not hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MismatchReason {
  /// At least two runs state different values.
  Different,
  /// No two runs contradict each other, but at least one does not state its value.
  Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConditionMismatch {
  pub condition: ScoreCondition,
  pub reason: MismatchReason,
}

/// Every condition that keeps these scores from being compared. They can be
/// compared when it is empty.
///
/// Takes the runs of both sides together, because repeated runs of one side have
/// to match each other too. Text is compared as it was stated: a guess that two
/// spellings mean the same could compare different tests, while the user can
/// correct a result.
pub fn mismatches(results: &[&BenchmarkResult]) -> Vec<ConditionMismatch> {
  use ScoreCondition::*;

  let text = |condition, value: fn(&BenchmarkResult) -> Option<&str>| {
    let reason = mismatch(results.iter().map(|result| value(result)))?;
    Some(ConditionMismatch { condition, reason })
  };
  let direction = mismatch(results.iter().map(|result| Some(result.higher_is_better)))
    .map(|reason| ConditionMismatch {
      condition: Direction,
      reason,
    });

  [
    text(Benchmark, |result| Some(&result.benchmark)),
    text(Version, |result| result.version.as_deref()),
    text(Test, |result| result.test.as_deref()),
    text(Settings, |result| result.settings.as_deref()),
    text(Device, |result| result.device.as_deref()),
    text(Unit, |result| result.unit.as_deref()),
    direction,
  ]
  .into_iter()
  .flatten()
  .collect()
}

fn mismatch<T: PartialEq>(
  values: impl Iterator<Item = Option<T>>,
) -> Option<MismatchReason> {
  let mut first = None;
  let mut unknown = false;
  for value in values {
    match (value, &first) {
      (None, _) => unknown = true,
      (Some(value), None) => first = Some(value),
      (Some(value), Some(first)) if value != *first => {
        return Some(MismatchReason::Different);
      }
      (Some(_), Some(_)) => {}
    }
  }
  unknown.then_some(MismatchReason::Unknown)
}

#[cfg(test)]
mod tests {
  use super::MismatchReason::{Different, Unknown};
  use super::*;
  use crate::analysis_run::ScoreSource;

  fn result() -> BenchmarkResult {
    BenchmarkResult {
      benchmark: "Cinebench".to_owned(),
      version: Some("2026".to_owned()),
      test: Some("CPU (Multiple Threads)".to_owned()),
      settings: Some("10 minutes".to_owned()),
      device: Some("Ryzen 7 9800X3D".to_owned()),
      score: 1_000.0,
      unit: Some("pts".to_owned()),
      higher_is_better: true,
      source: ScoreSource::Program,
    }
  }

  fn changed(change: impl FnOnce(&mut BenchmarkResult)) -> BenchmarkResult {
    let mut result = result();
    change(&mut result);
    result
  }

  fn found(results: &[&BenchmarkResult]) -> Vec<(ScoreCondition, MismatchReason)> {
    mismatches(results)
      .into_iter()
      .map(|mismatch| (mismatch.condition, mismatch.reason))
      .collect()
  }

  #[test]
  fn scores_of_the_same_test_can_be_compared() {
    let other = changed(|result| {
      result.score = 800.0;
      result.source = ScoreSource::User;
    });

    assert_eq!(found(&[&result(), &other]), []);
  }

  #[test]
  fn each_condition_has_to_be_the_same() {
    let other = || Some("other".to_owned());
    for (condition, different) in [
      (
        ScoreCondition::Benchmark,
        changed(|result| result.benchmark = "7-Zip".to_owned()),
      ),
      (
        ScoreCondition::Version,
        changed(|result| result.version = other()),
      ),
      (
        ScoreCondition::Test,
        changed(|result| result.test = other()),
      ),
      (
        ScoreCondition::Settings,
        changed(|result| result.settings = other()),
      ),
      (
        ScoreCondition::Device,
        changed(|result| result.device = other()),
      ),
      (
        ScoreCondition::Unit,
        changed(|result| result.unit = other()),
      ),
      (
        ScoreCondition::Direction,
        changed(|result| result.higher_is_better = false),
      ),
    ] {
      assert_eq!(found(&[&result(), &different]), [(condition, Different)]);
    }
  }

  #[test]
  fn a_value_that_nobody_stated_is_never_the_same() {
    let unknown = changed(|result| {
      result.version = None;
      result.test = None;
      result.settings = None;
      result.device = None;
      result.unit = None;
    });
    let expected = [
      (ScoreCondition::Version, Unknown),
      (ScoreCondition::Test, Unknown),
      (ScoreCondition::Settings, Unknown),
      (ScoreCondition::Device, Unknown),
      (ScoreCondition::Unit, Unknown),
    ];

    assert_eq!(found(&[&result(), &unknown]), expected);
    assert_eq!(found(&[&unknown, &unknown]), expected);
  }

  #[test]
  fn every_repeated_run_has_to_match() {
    let unknown = changed(|result| result.version = None);
    let newer = changed(|result| result.version = Some("2027".to_owned()));

    assert_eq!(
      found(&[&result(), &result(), &newer]),
      [(ScoreCondition::Version, Different)]
    );
    // A contradiction says more than a gap, wherever the gap is.
    for runs in [
      [&unknown, &result(), &newer],
      [&result(), &unknown, &newer],
      [&result(), &newer, &unknown],
    ] {
      assert_eq!(found(&runs), [(ScoreCondition::Version, Different)]);
    }
  }
}
