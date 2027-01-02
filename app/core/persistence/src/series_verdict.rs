//! What a planned series of Analysis Runs says about its change (#3221).
//!
//! Only a complete series gets a difference, so that nobody stops at a convenient
//! moment. A difference is confirmed when nothing else could have caused it, as far as
//! the application can know. Otherwise it is still shown, with every [`Doubt`].

use std::collections::HashMap;

use crate::analysis_run::{
  AnalysisRun, AnalysisRunId, ConditionValue, EnvironmentPart, RunCondition,
};
use crate::run_comparison::{
  ComparedPart, Mismatch, MismatchReason, change_mismatch, mismatch, mismatches, stated,
};
use crate::run_series::{ChangedPart, Comparison, Series, SeriesId, Side, side_at};
use crate::run_verdict::{Confidence, Difference, Verdict, compare};

/// The rate of wrong differences was calculated for up to this many series.
const MAX_SERIES: usize = 3;

/// Why a difference is not confirmed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Doubt {
  /// A run of the series was deleted.
  DeletedRun,
  /// The comparison was repeated too often.
  TooManySeries,
  /// The runs do not state the value that was planned.
  NotAsPlanned(RunCondition),
  Environment {
    part: EnvironmentPart,
    reason: MismatchReason,
  },
}

#[derive(Debug, Clone, PartialEq)]
pub enum SeriesVerdict {
  /// A place has no usable run, or a run has no value for the deciding result yet.
  Incomplete,
  /// The results cannot be compared at all.
  NotComparable(Vec<Mismatch>),
  Compared {
    /// `None` when deleted runs leave too few on a side.
    difference: Option<Difference>,
    confidence: Confidence,
    doubts: Vec<Doubt>,
  },
}

impl SeriesVerdict {
  /// Whether the change made the result better or worse, without a doubt.
  pub fn is_confirmed(&self) -> bool {
    let Self::Compared {
      difference: Some(difference),
      doubts,
      ..
    } = self
    else {
      return false;
    };
    doubts.is_empty() && matches!(difference.verdict, Verdict::Better | Verdict::Worse)
  }
}

/// Judges the series `id`, with every earlier series of the same comparison.
///
/// The earlier ones count whatever they showed. Each of them was a chance to find a
/// difference that does not exist. `None` when there is no such series.
pub fn judge(
  id: SeriesId,
  all_series: &[Series],
  runs: &[AnalysisRun],
) -> Option<SeriesVerdict> {
  let series = all_series.iter().find(|series| series.id == id)?;
  let comparison = &series.plan.comparison;
  let runs: HashMap<_, _> = runs.iter().map(|run| (run.id, run)).collect();
  // Ids grow with the time of planning.
  let pooled: Vec<_> = all_series
    .iter()
    .filter(|other| other.id.0 <= id.0)
    .filter_map(|other| Some((other, repetition(series, other, &runs)?)))
    .collect();
  if pooled
    .iter()
    .any(|(series, _)| series.next_place().is_some())
  {
    return Some(SeriesVerdict::Incomplete);
  }

  let sides = Sides::of(&pooled, &runs);
  let (Some(baseline), Some(changed)) = (
    values(&comparison.result, &sides.baseline),
    values(&comparison.result, &sides.changed),
  ) else {
    return Some(SeriesVerdict::Incomplete);
  };
  let change = match comparison.changed_part {
    ChangedPart::Condition(condition) => Some(condition),
    ChangedPart::Environment(_) => None,
  };
  let mut mismatches =
    mismatches(&comparison.result, &sides.baseline, &sides.changed, change);
  // Every run has the result by now, so it is missing only on a side without runs. Those
  // were deleted, which is a doubt and no contradiction.
  mismatches.retain(|mismatch| mismatch.part != ComparedPart::Result);
  if !mismatches.is_empty() {
    return Some(SeriesVerdict::NotComparable(mismatches));
  }

  let confidence = if pooled.len() == 1 {
    Confidence::Percent95
  } else {
    Confidence::Percent99
  };
  let higher_is_better = sides
    .baseline
    .iter()
    .flat_map(|run| &run.outcome.results)
    .find(|result| result.name == comparison.result)
    .is_some_and(|result| result.higher_is_better);
  let doubts = [
    sides.deleted.then_some(Doubt::DeletedRun),
    (pooled.len() > MAX_SERIES).then_some(Doubt::TooManySeries),
  ]
  .into_iter()
  .flatten()
  .chain(not_as_planned(comparison, &sides))
  .chain(environment_doubts(comparison.changed_part, &sides))
  .collect();
  Some(SeriesVerdict::Compared {
    difference: compare(&baseline, &changed, higher_is_better, confidence),
    confidence,
    doubts,
  })
}

type Runs<'a> = HashMap<AnalysisRunId, &'a AnalysisRun>;

/// How the sides of an earlier series relate to those of the judged one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Direction {
  Same,
  Swapped,
}

/// Whether `other` asks the same question as `series`.
///
/// Another part of the PC is known by what the application read, because users can name
/// the same driver differently. Their text decides only where nothing was read, and for
/// conditions, which the application cannot read. A plan never swaps the text.
fn repetition(series: &Series, other: &Series, runs: &Runs) -> Option<Direction> {
  let (asked, asked_before) = (&series.plan.comparison, &other.plan.comparison);
  if let ChangedPart::Environment(part) = asked.changed_part
    && let (Some([from, to]), Some(before)) = (
      values_read(series, part, runs),
      values_read(other, part, runs),
    )
  {
    let renamed = Comparison {
      baseline: asked.baseline.clone(),
      changed: asked.changed.clone(),
      ..asked_before.clone()
    };
    return match before {
      _ if renamed != *asked => None,
      before if before == [from, to] => Some(Direction::Same),
      before if before == [to, from] => Some(Direction::Swapped),
      _ => None,
    };
  }
  (asked == asked_before).then_some(Direction::Same)
}

/// What the application read for `part` on each side. Runs that contradict each other
/// are found later, so the first one of a side is enough.
fn values_read<'a>(
  series: &Series,
  part: EnvironmentPart,
  runs: &Runs<'a>,
) -> Option<[&'a String; 2]> {
  let read = |side| {
    let mut of_side = series.runs.iter().filter(|run| side_at(run.place) == side);
    of_side.find_map(|run| runs.get(&run.run)?.recording.environment.get(&part))
  };
  Some([read(Side::Baseline)?, read(Side::Changed)?])
}

struct Sides<'a> {
  baseline: Vec<&'a AnalysisRun>,
  changed: Vec<&'a AnalysisRun>,
  /// A usable run does not exist any more.
  deleted: bool,
}

impl<'a> Sides<'a> {
  fn of(pooled: &[(&Series, Direction)], runs: &Runs<'a>) -> Self {
    let mut sides = Self {
      baseline: Vec::new(),
      changed: Vec::new(),
      deleted: false,
    };
    for (series, direction) in pooled {
      for planned in series.runs.iter().filter(|run| run.usable) {
        let Some(run) = runs.get(&planned.run) else {
          sides.deleted = true;
          continue;
        };
        match (side_at(planned.place), direction) {
          (Side::Baseline, Direction::Same) | (Side::Changed, Direction::Swapped) => {
            sides.baseline.push(run);
          }
          _ => sides.changed.push(run),
        }
      }
    }
    sides
  }
}

/// One value for each run. `None` when a run does not have one yet.
fn values(result: &str, side: &[&AnalysisRun]) -> Option<Vec<f64>> {
  let value = |run: &&AnalysisRun| {
    let mut results = run.outcome.results.iter();
    Some(results.find(|found| found.name == result)?.value)
  };
  side.iter().map(value).collect()
}

/// The runs of a side match each other by now, so the first one speaks for all.
fn not_as_planned<'a>(
  comparison: &'a Comparison,
  sides: &'a Sides,
) -> impl Iterator<Item = Doubt> + 'a {
  RunCondition::ALL
    .into_iter()
    .filter(move |condition| {
      let differs = |side: &[&AnalysisRun], planned: &ConditionValue| {
        let mut runs = side.iter();
        runs.any(|run| stated(run, *condition) != Some(planned))
      };
      match comparison.conditions.get(condition) {
        Some(planned) => {
          differs(&sides.baseline, planned) || differs(&sides.changed, planned)
        }
        None => {
          let text = |text: &String| ConditionValue::Text(text.clone());
          differs(&sides.baseline, &text(&comparison.baseline))
            || differs(&sides.changed, &text(&comparison.changed))
        }
      }
    })
    .map(Doubt::NotAsPlanned)
}

/// Every part has to be known and the same, except the one that the user changed. That
/// one has to differ, but not to read as planned: before the change, the user cannot know
/// how the application will read it.
fn environment_doubts<'a>(
  changed_part: ChangedPart,
  sides: &'a Sides,
) -> impl Iterator<Item = Doubt> + 'a {
  EnvironmentPart::ALL.into_iter().filter_map(move |part| {
    let read = |side: &[&'a AnalysisRun]| -> Vec<_> {
      side
        .iter()
        .map(|run| run.recording.environment.get(&part))
        .collect()
    };
    let (baseline, changed) = (read(&sides.baseline), read(&sides.changed));
    let reason = if changed_part == ChangedPart::Environment(part) {
      change_mismatch(&baseline, &changed)
    } else {
      mismatch(baseline.into_iter().chain(changed))
    };
    Some(Doubt::Environment {
      part,
      reason: reason?,
    })
  })
}

#[cfg(test)]
mod tests {
  use std::time::Duration;

  use chrono::DateTime;

  use super::*;
  use crate::analysis_run::{
    AnalysisGoal, Recording, RecordingEnd, RunOutcome, RunResult, StatedCondition,
    ValueSource,
  };
  use crate::run_series::{RULES_VERSION, SeriesPlan, SeriesRun};

  const RESULT: &str = "Mean frame time";
  const SETTINGS: ChangedPart = ChangedPart::Condition(RunCondition::Settings);
  const DRIVER: ChangedPart = ChangedPart::Environment(EnvironmentPart::GraphicsDriver);
  /// Made-up frame times. The sides are far apart.
  const CLEAR: [[f64; 4]; 2] = [[10.0, 10.1, 9.9, 10.0], [8.0, 8.1, 7.9, 8.0]];
  const NOISY: [[f64; 4]; 2] = [[10.0, 12.0, 9.0, 11.0], [9.0, 11.5, 8.5, 10.5]];

  fn text(text: &str) -> ConditionValue {
    ConditionValue::Text(text.to_owned())
  }

  /// Series of one comparison with all their runs, as they would be saved.
  struct Saved {
    series: Vec<Series>,
    runs: Vec<AnalysisRun>,
  }

  impl Saved {
    fn new(changed_part: ChangedPart, all_values: &[[[f64; 4]; 2]]) -> Self {
      let mut saved = Self {
        series: Vec::new(),
        runs: Vec::new(),
      };
      for values in all_values {
        saved.add(changed_part, *values);
      }
      saved
    }

    fn add(&mut self, changed_part: ChangedPart, values: [[f64; 4]; 2]) {
      let conditions = RunCondition::ALL
        .into_iter()
        .filter(|condition| changed_part != ChangedPart::Condition(*condition))
        .map(|condition| (condition, text("same")))
        .collect();
      let [mut baseline, mut changed] = values.map(IntoIterator::into_iter);
      let runs = (0..8)
        .map(|place| {
          let (value, side) = match side_at(place) {
            Side::Baseline => (baseline.next(), "before"),
            Side::Changed => (changed.next(), "after"),
          };
          let id = AnalysisRunId(i64::try_from(self.runs.len()).unwrap());
          self.runs.push(run(id, changed_part, side, value.unwrap()));
          SeriesRun {
            place,
            run: id,
            usable: true,
          }
        })
        .collect();
      self.series.push(Series {
        id: SeriesId(i64::try_from(self.series.len()).unwrap()),
        plan: SeriesPlan {
          comparison: Comparison {
            goal: AnalysisGoal::FrameRate,
            process_name: "game.exe".to_owned(),
            conditions,
            changed_part,
            baseline: "before".to_owned(),
            changed: "after".to_owned(),
            result: RESULT.to_owned(),
          },
          runs_per_side: 4,
        },
        rules_version: RULES_VERSION,
        planned_at: DateTime::UNIX_EPOCH,
        runs,
      });
    }

    /// The verdict about the latest series.
    fn judge(&self) -> SeriesVerdict {
      let latest = self.series.last().unwrap().id;
      judge(latest, &self.series, &self.runs).unwrap()
    }

    fn doubts(&self) -> Vec<Doubt> {
      match self.judge() {
        SeriesVerdict::Compared { doubts, .. } => doubts,
        other => panic!("{other:?}"),
      }
    }
  }

  fn run(id: AnalysisRunId, part: ChangedPart, side: &str, value: f64) -> AnalysisRun {
    let read = |changed: bool| if changed { side } else { "same" };
    AnalysisRun {
      id,
      recording: Recording {
        goal: AnalysisGoal::FrameRate,
        process_name: "game.exe".to_owned(),
        started_at: DateTime::UNIX_EPOCH,
        duration: Duration::from_secs(60),
        end: RecordingEnd::Stopped,
        lost: Some(0),
        environment: EnvironmentPart::ALL
          .map(|known| {
            let changed = part == ChangedPart::Environment(known);
            (known, read(changed).to_owned())
          })
          .into(),
      },
      outcome: RunOutcome {
        conditions: RunCondition::ALL
          .map(|condition| {
            let changed = part == ChangedPart::Condition(condition);
            let value = text(read(changed));
            let source = ValueSource::User;
            (condition, StatedCondition { value, source })
          })
          .into(),
        results: vec![RunResult {
          name: RESULT.to_owned(),
          value,
          unit: Some("ms".to_owned()),
          higher_is_better: false,
          source: ValueSource::Program,
        }],
      },
    }
  }

  #[test]
  fn a_clear_difference_of_a_complete_series_is_confirmed() {
    for part in [SETTINGS, DRIVER] {
      let verdict = Saved::new(part, &[CLEAR]).judge();

      let SeriesVerdict::Compared {
        difference: Some(difference),
        confidence,
        doubts,
      } = &verdict
      else {
        panic!("{verdict:?}");
      };
      // A shorter frame time is better.
      assert_eq!(difference.verdict, Verdict::Better);
      assert_eq!(*confidence, Confidence::Percent95);
      assert_eq!(doubts, &[]);
      assert!(verdict.is_confirmed());
    }
  }

  #[test]
  fn an_undecided_series_is_not_confirmed() {
    let verdict = Saved::new(SETTINGS, &[NOISY]).judge();

    assert!(matches!(
      &verdict,
      SeriesVerdict::Compared { difference: Some(difference), doubts, .. }
        if difference.verdict == Verdict::Undecided && doubts.is_empty()
    ));
    assert!(!verdict.is_confirmed());
  }

  #[test]
  fn there_is_no_verdict_before_every_place_has_a_value() {
    let mut without_run = Saved::new(SETTINGS, &[CLEAR]);
    without_run.series[0].runs.pop();
    assert_eq!(without_run.judge(), SeriesVerdict::Incomplete);

    let mut without_value = Saved::new(SETTINGS, &[CLEAR]);
    without_value.runs[5].outcome.results.clear();
    assert_eq!(without_value.judge(), SeriesVerdict::Incomplete);
  }

  #[test]
  fn earlier_series_of_the_same_comparison_count() {
    let mut saved = Saved::new(SETTINGS, &[NOISY, CLEAR]);
    let verdict = saved.judge();
    let SeriesVerdict::Compared {
      difference: Some(difference),
      confidence,
      ..
    } = verdict
    else {
      panic!("{verdict:?}");
    };
    assert_eq!(confidence, Confidence::Percent99);
    // The mean of all eight baseline runs: (42 + 40) / 8.
    assert!((difference.baseline_mean - 10.25).abs() < 1e-9);

    // A later series does not change what an earlier one says.
    assert_eq!(
      judge(saved.series[0].id, &saved.series, &saved.runs),
      Some(Saved::new(SETTINGS, &[NOISY]).judge())
    );

    // Another change is another comparison.
    saved.series[0].plan.comparison.changed = "other".to_owned();
    assert!(saved.judge().is_confirmed());
  }

  #[test]
  fn another_part_of_the_pc_is_known_by_what_was_read_and_not_by_its_name() {
    let confidence = |saved: &Saved| match saved.judge() {
      SeriesVerdict::Compared { confidence, .. } => confidence,
      other => panic!("{other:?}"),
    };
    let rename = |saved: &mut Saved, baseline: &str, changed: &str| {
      let comparison = &mut saved.series[0].plan.comparison;
      comparison.baseline = baseline.to_owned();
      comparison.changed = changed.to_owned();
    };

    // The same two drivers under other names.
    let mut renamed = Saved::new(DRIVER, &[NOISY, CLEAR]);
    rename(&mut renamed, "old", "new");
    assert_eq!(confidence(&renamed), Confidence::Percent99);

    // The same two drivers with swapped sides: each run joins the side of its driver.
    let mut swapped = Saved::new(DRIVER, &[CLEAR, CLEAR]);
    rename(&mut swapped, "new", "old");
    for run in &mut swapped.runs[..8] {
      let driver = run
        .recording
        .environment
        .get_mut(&EnvironmentPart::GraphicsDriver)
        .unwrap();
      *driver = if driver == "before" {
        "after"
      } else {
        "before"
      }
      .to_owned();
      let value = &mut run.outcome.results[0].value;
      *value = 18.0 - *value;
    }
    assert_eq!(confidence(&swapped), Confidence::Percent99);
    assert!(swapped.judge().is_confirmed());

    // Another driver under the same names.
    let mut other = Saved::new(DRIVER, &[NOISY, CLEAR]);
    for run in &mut other.runs[..8] {
      let environment = &mut run.recording.environment;
      let driver = environment
        .get_mut(&EnvironmentPart::GraphicsDriver)
        .unwrap();
      driver.push_str(" 2");
    }
    assert!(other.judge().is_confirmed());

    // Nothing was read, so only the names are left.
    let mut unread = Saved::new(DRIVER, &[NOISY, CLEAR]);
    for run in &mut unread.runs {
      let environment = &mut run.recording.environment;
      environment.remove(&EnvironmentPart::GraphicsDriver);
    }
    assert_eq!(confidence(&unread), Confidence::Percent99);
  }

  #[test]
  fn the_fourth_series_confirms_nothing() {
    assert!(Saved::new(SETTINGS, &[CLEAR; 3]).judge().is_confirmed());

    let fourth = Saved::new(SETTINGS, &[CLEAR; 4]);
    assert_eq!(fourth.doubts(), [Doubt::TooManySeries]);
    assert!(!fourth.judge().is_confirmed());
  }

  #[test]
  fn a_deleted_run_leaves_a_doubt() {
    let mut saved = Saved::new(SETTINGS, &[CLEAR]);
    // An unusable run never counted, so nobody misses it.
    saved.series[0].runs.push(SeriesRun {
      place: 0,
      run: AnalysisRunId(99),
      usable: false,
    });
    assert!(saved.judge().is_confirmed());

    // Without one run, without a whole side, and without any run.
    let deletions: [fn(u32) -> bool; 3] = [
      |place| place == 2,
      |place| side_at(place) == Side::Baseline,
      |_| true,
    ];
    for deleted in deletions {
      let mut saved = Saved::new(SETTINGS, &[CLEAR]);
      let mut places = 0..;
      saved.runs.retain(|_| !deleted(places.next().unwrap()));

      assert_eq!(
        saved.judge(),
        SeriesVerdict::Compared {
          difference: None,
          confidence: Confidence::Percent95,
          doubts: vec![Doubt::DeletedRun],
        }
      );
    }
  }

  #[test]
  fn runs_with_other_conditions_than_planned_confirm_nothing() {
    let mut saved = Saved::new(SETTINGS, &[CLEAR]);
    let comparison = &mut saved.series[0].plan.comparison;
    let conditions = &mut comparison.conditions;
    conditions.insert(RunCondition::Workload, text("another scene"));
    std::mem::swap(&mut comparison.baseline, &mut comparison.changed);

    assert_eq!(
      saved.doubts(),
      [
        Doubt::NotAsPlanned(RunCondition::Workload),
        Doubt::NotAsPlanned(RunCondition::Settings),
      ]
    );
  }

  #[test]
  fn runs_that_contradict_each_other_are_not_compared() {
    let mut saved = Saved::new(SETTINGS, &[CLEAR]);
    saved.runs[3].outcome.results[0].unit = Some("s".to_owned());

    assert_eq!(
      saved.judge(),
      SeriesVerdict::NotComparable(vec![Mismatch {
        part: ComparedPart::Unit,
        reason: MismatchReason::Different,
      }])
    );
  }

  #[test]
  fn another_or_unknown_environment_leaves_a_doubt() {
    let mut saved = Saved::new(SETTINGS, &[CLEAR]);
    let environment = &mut saved.runs[7].recording.environment;
    environment.insert(EnvironmentPart::GraphicsDriver, "updated".to_owned());
    environment.remove(&EnvironmentPart::Memory);

    let doubt = |part, reason| Doubt::Environment { part, reason };
    assert_eq!(
      saved.doubts(),
      [
        doubt(EnvironmentPart::Memory, MismatchReason::Unknown),
        doubt(EnvironmentPart::GraphicsDriver, MismatchReason::Different),
      ]
    );
  }

  #[test]
  fn a_planned_driver_change_has_to_happen() {
    let mut saved = Saved::new(DRIVER, &[CLEAR]);
    for run in &mut saved.runs {
      let environment = &mut run.recording.environment;
      environment.insert(EnvironmentPart::GraphicsDriver, "old".to_owned());
    }

    assert_eq!(
      saved.doubts(),
      [Doubt::Environment {
        part: EnvironmentPart::GraphicsDriver,
        reason: MismatchReason::Unchanged,
      }]
    );
  }

  #[test]
  fn an_unknown_series_has_no_verdict() {
    assert_eq!(judge(SeriesId(1), &[], &[]), None);
  }
}
