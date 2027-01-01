//! Whether the results of saved Analysis Runs can be compared (#3221).
//!
//! This is the first step of every Run Comparison, whatever the Analysis Goal is.
//! Whether a difference is larger than the variability of the runs, and what
//! explains it, is not judged here.

use crate::analysis_run::{AnalysisRun, ConditionValue, RunCondition, RunResult};

/// What has to be the same in every run before their results are compared.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ComparedPart {
  /// The executable. Two applications can have a workload of the same name.
  Application,
  Condition(RunCondition),
  /// The result itself. It is unknown when a run has none of that name.
  Result,
  Unit,
  /// Whether a higher or a lower value is better.
  Direction,
}

/// Why a part does not match.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MismatchReason {
  /// At least two runs state different values.
  Different,
  /// No two runs contradict each other, but at least one does not state its value.
  Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mismatch {
  pub part: ComparedPart,
  pub reason: MismatchReason,
}

/// Everything that keeps the result called `name` from being compared between these
/// runs. It can be compared when this is empty.
///
/// Takes the runs of both sides together, because repeated runs of one side have
/// to match each other too. Text is compared as it was stated: a guess that two
/// spellings mean the same could compare different workloads, while the user can
/// correct an outcome.
pub fn mismatches(name: &str, runs: &[&AnalysisRun]) -> Vec<Mismatch> {
  let application = mismatch(runs.iter().map(|run| Some(&run.recording.process_name)));
  let conditions = RunCondition::ALL.map(|condition| {
    let values = runs.iter().map(|run| stated(run, condition));
    (ComparedPart::Condition(condition), mismatch(values))
  });
  let results: Vec<_> = runs.iter().map(|run| result(name, run)).collect();
  // A run without the result says nothing about its unit and direction.
  let found = || results.iter().flatten();

  [(ComparedPart::Application, application)]
    .into_iter()
    .chain(conditions)
    .chain([
      (
        ComparedPart::Result,
        mismatch(results.iter().map(|result| result.map(|_| ()))),
      ),
      (
        ComparedPart::Unit,
        mismatch(found().map(|result| Some(&result.unit))),
      ),
      (
        ComparedPart::Direction,
        mismatch(found().map(|result| Some(result.higher_is_better))),
      ),
    ])
    .filter_map(|(part, reason)| {
      Some(Mismatch {
        part,
        reason: reason?,
      })
    })
    .collect()
}

/// Who stated a value does not matter, so the source is left out.
fn stated(run: &AnalysisRun, condition: RunCondition) -> Option<&ConditionValue> {
  let stated = run.outcome.conditions.get(&condition)?;
  Some(&stated.value)
}

fn result<'a>(name: &str, run: &'a AnalysisRun) -> Option<&'a RunResult> {
  run
    .outcome
    .results
    .iter()
    .find(|result| result.name == name)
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
  use crate::analysis_run::{
    AnalysisGoal, AnalysisRunId, Recording, RunOutcome, StatedCondition, ValueSource,
  };
  use chrono::DateTime;
  use std::time::Duration;

  const SCORE: &str = "CPU (Multiple Threads)";

  fn text(text: &str) -> StatedCondition {
    StatedCondition {
      value: ConditionValue::Text(text.to_owned()),
      source: ValueSource::User,
    }
  }

  fn run() -> AnalysisRun {
    AnalysisRun {
      id: AnalysisRunId(1),
      recording: Recording {
        goal: AnalysisGoal::Benchmark,
        process_name: "Cinebench.exe".to_owned(),
        started_at: DateTime::UNIX_EPOCH,
        duration: Duration::from_secs(600),
      },
      outcome: RunOutcome {
        conditions: RunCondition::ALL
          .map(|condition| (condition, text("stated")))
          .into(),
        results: vec![RunResult {
          name: SCORE.to_owned(),
          value: 1_000.0,
          unit: Some("pts".to_owned()),
          higher_is_better: true,
          source: ValueSource::Program,
        }],
      },
    }
  }

  fn changed(change: impl FnOnce(&mut AnalysisRun)) -> AnalysisRun {
    let mut run = run();
    change(&mut run);
    run
  }

  fn found(runs: &[&AnalysisRun]) -> Vec<(ComparedPart, MismatchReason)> {
    mismatches(SCORE, runs)
      .into_iter()
      .map(|mismatch| (mismatch.part, mismatch.reason))
      .collect()
  }

  #[test]
  fn results_under_the_same_conditions_can_be_compared() {
    let other = changed(|run| {
      run.outcome.results[0].value = 800.0;
      run.outcome.results[0].source = ValueSource::User;
      for stated in run.outcome.conditions.values_mut() {
        stated.source = ValueSource::Program;
      }
      run.outcome.results.push(RunResult {
        name: "Another test".to_owned(),
        value: 1.0,
        unit: None,
        higher_is_better: false,
        source: ValueSource::User,
      });
    });

    assert_eq!(found(&[&run(), &other]), []);
  }

  #[test]
  fn each_condition_has_to_be_the_same() {
    for condition in RunCondition::ALL {
      let part = ComparedPart::Condition(condition);
      let different = changed(|run| {
        run.outcome.conditions.insert(condition, text("other"));
      });
      let inapplicable = changed(|run| {
        let stated = run.outcome.conditions.get_mut(&condition).unwrap();
        stated.value = ConditionValue::NotApplicable;
      });
      let unknown = changed(|run| {
        run.outcome.conditions.remove(&condition);
      });

      assert_eq!(found(&[&run(), &different]), [(part, Different)]);
      assert_eq!(found(&[&run(), &inapplicable]), [(part, Different)]);
      assert_eq!(found(&[&inapplicable, &inapplicable]), []);
      assert_eq!(found(&[&run(), &unknown]), [(part, Unknown)]);
      assert_eq!(found(&[&inapplicable, &unknown]), [(part, Unknown)]);
      // What nobody stated is never the same.
      assert_eq!(found(&[&unknown, &unknown]), [(part, Unknown)]);
    }
  }

  #[test]
  fn the_application_and_the_form_of_the_result_have_to_be_the_same() {
    for (part, different) in [
      (
        ComparedPart::Application,
        changed(|run| run.recording.process_name = "7z.exe".to_owned()),
      ),
      (
        ComparedPart::Unit,
        changed(|run| run.outcome.results[0].unit = None),
      ),
      (
        ComparedPart::Direction,
        changed(|run| run.outcome.results[0].higher_is_better = false),
      ),
    ] {
      assert_eq!(found(&[&run(), &different]), [(part, Different)]);
    }

    let without_unit = changed(|run| run.outcome.results[0].unit = None);
    assert_eq!(found(&[&without_unit, &without_unit]), []);
  }

  #[test]
  fn every_run_needs_the_result() {
    let without = changed(|run| run.outcome.results.clear());
    let expected = [(ComparedPart::Result, Unknown)];

    assert_eq!(found(&[&run(), &without]), expected);
    assert_eq!(found(&[&without, &without]), expected);
  }

  #[test]
  fn every_repeated_run_has_to_match() {
    let version = ComparedPart::Condition(RunCondition::Version);
    let unknown = changed(|run| {
      run.outcome.conditions.remove(&RunCondition::Version);
    });
    let newer = changed(|run| {
      run
        .outcome
        .conditions
        .insert(RunCondition::Version, text("newer"));
    });

    assert_eq!(found(&[&run(), &run(), &newer]), [(version, Different)]);
    // A contradiction says more than a gap, wherever the gap is.
    for runs in [
      [&unknown, &run(), &newer],
      [&run(), &unknown, &newer],
      [&run(), &newer, &unknown],
    ] {
      assert_eq!(found(&runs), [(version, Different)]);
    }
  }
}
