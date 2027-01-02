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
  /// The result itself. It is unknown when a side has no run with one of that name.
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
  /// Both sides state the same value for the condition that the user changed.
  Unchanged,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mismatch {
  pub part: ComparedPart,
  pub reason: MismatchReason,
}

/// Everything that keeps the result called `name` from being compared between the two
/// sides. It can be compared when this is empty.
///
/// `change` is the condition that the user changed on purpose. It has to differ between
/// the sides, and everything else has to be the same in all runs. `None` stands for a
/// change that is none of the conditions, such as another graphics card.
///
/// A run without the result is left out, as long as its side has another one. Text is
/// compared as it was stated: a guess that two spellings mean the same could compare
/// different workloads, while the user can correct an outcome.
pub fn mismatches(
  name: &str,
  baseline: &[&AnalysisRun],
  changed: &[&AnalysisRun],
  change: Option<RunCondition>,
) -> Vec<Mismatch> {
  let baseline = with_result(name, baseline);
  let changed = with_result(name, changed);
  let all = || baseline.iter().chain(&changed);

  let application = mismatch(all().map(|(run, _)| Some(&run.recording.process_name)));
  let conditions = RunCondition::ALL.map(|condition| {
    let reason = if change == Some(condition) {
      change_mismatch(condition, &baseline, &changed)
    } else {
      mismatch(all().map(|(run, _)| stated(run, condition)))
    };
    (ComparedPart::Condition(condition), reason)
  });
  let has_both_sides = !baseline.is_empty() && !changed.is_empty();
  let result = (!has_both_sides).then_some(MismatchReason::Unknown);
  let unit = mismatch(all().map(|(_, result)| Some(&result.unit)));
  let direction = mismatch(all().map(|(_, result)| Some(result.higher_is_better)));

  [(ComparedPart::Application, application)]
    .into_iter()
    .chain(conditions)
    .chain([
      (ComparedPart::Result, result),
      (ComparedPart::Unit, unit),
      (ComparedPart::Direction, direction),
    ])
    .filter_map(|(part, reason)| {
      Some(Mismatch {
        part,
        reason: reason?,
      })
    })
    .collect()
}

type RunWithResult<'a> = (&'a AnalysisRun, &'a RunResult);

fn with_result<'a>(name: &str, runs: &[&'a AnalysisRun]) -> Vec<RunWithResult<'a>> {
  runs
    .iter()
    .filter_map(|run| {
      let results = &run.outcome.results;
      Some((*run, results.iter().find(|result| result.name == name)?))
    })
    .collect()
}

/// Repeated runs of one side have to match each other, but not those of the other side.
fn change_mismatch(
  condition: RunCondition,
  baseline: &[RunWithResult],
  changed: &[RunWithResult],
) -> Option<MismatchReason> {
  let values =
    |side: &[RunWithResult]| mismatch(side.iter().map(|(run, _)| stated(run, condition)));
  let within = [values(baseline), values(changed)];
  for reason in [MismatchReason::Different, MismatchReason::Unknown] {
    if within.contains(&Some(reason)) {
      return Some(reason);
    }
  }
  let (before, _) = baseline.first()?;
  let (after, _) = changed.first()?;
  (stated(before, condition) == stated(after, condition))
    .then_some(MismatchReason::Unchanged)
}

/// Who stated a value does not matter, so the source is left out.
fn stated(run: &AnalysisRun, condition: RunCondition) -> Option<&ConditionValue> {
  let stated = run.outcome.conditions.get(&condition)?;
  Some(&stated.value)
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
  use super::MismatchReason::{Different, Unchanged, Unknown};
  use super::*;
  use crate::analysis_run::{
    AnalysisGoal, AnalysisRunId, Recording, RecordingEnd, RunOutcome, StatedCondition,
    ValueSource,
  };
  use chrono::DateTime;
  use std::collections::BTreeMap;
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
        end: RecordingEnd::Stopped,
        lost: Some(0),
        environment: BTreeMap::new(),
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

  /// The first run is the baseline, and no condition was changed on purpose.
  fn found(runs: &[&AnalysisRun]) -> Vec<(ComparedPart, MismatchReason)> {
    found_with(&runs[..1], &runs[1..], None)
  }

  fn found_with(
    baseline: &[&AnalysisRun],
    changed: &[&AnalysisRun],
    change: Option<RunCondition>,
  ) -> Vec<(ComparedPart, MismatchReason)> {
    mismatches(SCORE, baseline, changed, change)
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
  fn a_run_without_the_result_does_not_block_the_others() {
    let without = changed(|run| {
      run.outcome.results.clear();
      run.outcome.conditions.clear();
    });

    assert_eq!(found(&[&run(), &without, &run()]), []);
  }

  #[test]
  fn each_side_needs_a_run_with_the_result() {
    let without = changed(|run| run.outcome.results.clear());
    let run = run();
    let expected = [(ComparedPart::Result, Unknown)];

    for (baseline, changed) in [
      (&[&run][..], &[&without][..]),
      (&[&without], &[&run]),
      (&[&without], &[&without]),
      (&[&run], &[]),
      (&[], &[]),
    ] {
      assert_eq!(found_with(baseline, changed, None), expected);
      let change = Some(RunCondition::Settings);
      assert_eq!(found_with(baseline, changed, change), expected);
    }
  }

  #[test]
  fn the_condition_that_the_user_changed_has_to_differ_between_the_sides() {
    let settings = |value: &str| {
      changed(|run| {
        run
          .outcome
          .conditions
          .insert(RunCondition::Settings, text(value));
      })
    };
    let (before, after, other) = (settings("4K"), settings("1440p"), settings("1080p"));
    let unknown = changed(|run| {
      run.outcome.conditions.remove(&RunCondition::Settings);
    });
    let part = ComparedPart::Condition(RunCondition::Settings);
    let check = |baseline: &[&AnalysisRun], changed: &[&AnalysisRun]| {
      found_with(baseline, changed, Some(RunCondition::Settings))
    };

    assert_eq!(check(&[&before, &before], &[&after, &after]), []);
    assert_eq!(
      check(&[&before], &[&after, &other]),
      [(part, Different)],
      "the runs of one side differ"
    );
    assert_eq!(check(&[&before], &[&before]), [(part, Unchanged)]);
    assert_eq!(check(&[&before], &[&after, &unknown]), [(part, Unknown)]);
    assert_eq!(check(&[&unknown], &[&after]), [(part, Unknown)]);
    assert_eq!(check(&[&unknown], &[&after, &other]), [(part, Different)]);
  }

  #[test]
  fn nothing_else_may_change_together_with_the_named_condition() {
    let both = changed(|run| {
      for condition in [RunCondition::Settings, RunCondition::Version] {
        run.outcome.conditions.insert(condition, text("other"));
      }
    });

    assert_eq!(
      found_with(&[&run()], &[&both], Some(RunCondition::Settings)),
      [(ComparedPart::Condition(RunCondition::Version), Different)]
    );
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
