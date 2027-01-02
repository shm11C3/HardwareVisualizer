//! Planned series of Analysis Runs through the dispatch boundary.
//!
//! In a file of its own, because the boundary's state is process-wide.

mod selected_database;

use std::collections::BTreeMap;
use std::time::Duration;

use chrono::{DateTime, Utc};
use hardviz_persistence::analysis_run::{
  self, AnalysisGoal, AnalysisRunId, ConditionValue, EnvironmentPart, Recording,
  RecordingEnd, RunCondition,
};
use hardviz_persistence::database::dispatch;
use hardviz_persistence::run_series::{
  self, ChangedPart, Comparison, RULES_VERSION, SeriesId, SeriesPlan, SeriesRejection,
  SeriesRun, SeriesWriteError,
};
use selected_database::SelectedDatabase;

fn at(text: &str) -> DateTime<Utc> {
  text.parse().unwrap()
}

fn plan(changed_part: ChangedPart) -> SeriesPlan {
  let text = |text: &str| ConditionValue::Text(text.to_owned());
  let mut conditions = BTreeMap::from([
    (RunCondition::Workload, text("Harbor")),
    (RunCondition::Version, text("1.2")),
    (RunCondition::Settings, text("4K")),
    (RunCondition::Device, ConditionValue::NotApplicable),
  ]);
  if let ChangedPart::Condition(condition) = changed_part {
    conditions.remove(&condition);
  }
  SeriesPlan {
    comparison: Comparison {
      goal: AnalysisGoal::FrameRate,
      process_name: "game.exe".to_owned(),
      conditions,
      changed_part,
      baseline: "before".to_owned(),
      changed: "after".to_owned(),
      result: "Mean frame time".to_owned(),
    },
    runs_per_side: 4,
  }
}

fn recording(started_at: &str) -> Recording {
  Recording {
    goal: AnalysisGoal::FrameRate,
    process_name: "game.exe".to_owned(),
    started_at: at(started_at),
    duration: Duration::from_secs(60),
    end: RecordingEnd::Stopped,
    lost: Some(0),
    environment: BTreeMap::new(),
  }
}

async fn save(recording: Recording) -> AnalysisRunId {
  analysis_run::save(recording).await.unwrap()
}

fn rejection<T: std::fmt::Debug>(result: Result<T, SeriesWriteError>) -> SeriesRejection {
  match result.unwrap_err() {
    SeriesWriteError::Rejected(rejection) => rejection,
    SeriesWriteError::Database(error) => panic!("{error}"),
  }
}

async fn ids() -> Vec<SeriesId> {
  let all = run_series::list().await.unwrap();
  all.into_iter().map(|series| series.id).collect()
}

#[tokio::test]
async fn a_series_is_planned_filled_and_deleted_without_its_runs() {
  let _database = SelectedDatabase::open().await;
  let settings = plan(ChangedPart::Condition(RunCondition::Settings));
  let driver = plan(ChangedPart::Environment(EnvironmentPart::GraphicsDriver));
  let planned_at = at("2027-01-02T09:00:00.250Z");
  const LATER: &str = "2027-01-02T10:00:00Z";

  // --- A plan is read back as it was saved. ---
  let id = run_series::plan(settings.clone(), planned_at)
    .await
    .unwrap();
  let other = run_series::plan(driver.clone(), at("2027-01-02T09:30:00Z"))
    .await
    .unwrap();
  let all = run_series::list().await.unwrap();
  assert_eq!((all[0].id, &all[0].plan), (other, &driver));
  assert_eq!((all[1].id, &all[1].plan), (id, &settings));
  assert_eq!(all[1].planned_at, planned_at);
  assert_eq!(all[1].rules_version, RULES_VERSION);
  assert_eq!((all[1].rounds, all[1].round_planned_at), (1, planned_at));
  assert_eq!(all[1].runs, []);

  // --- An unfinished series is continued instead of repeated. ---
  let refused = run_series::repeat(id, at(LATER)).await;
  assert_eq!(rejection(refused), SeriesRejection::Unfinished);

  // --- Only a new run of the same application and goal gets a place. ---
  let early = save(recording("2027-01-02T09:00:00.249Z")).await;
  let another_application = save(Recording {
    process_name: "other.exe".to_owned(),
    ..recording(LATER)
  })
  .await;
  let another_goal = save(Recording {
    goal: AnalysisGoal::Latency,
    ..recording(LATER)
  })
  .await;
  for (run, reason) in [
    (early, SeriesRejection::RecordedBeforePlan),
    (another_application, SeriesRejection::AnotherApplication),
    (another_goal, SeriesRejection::AnotherApplication),
  ] {
    assert_eq!(rejection(run_series::add_run(id, run).await), reason);
  }

  // --- A run that lost something keeps its place, which is recorded again. ---
  let lossy = save(Recording {
    lost: Some(1),
    ..recording(LATER)
  })
  .await;
  assert_eq!(run_series::add_run(id, lossy).await.unwrap(), 0);
  let refused = run_series::add_run(other, lossy).await;
  assert_eq!(rejection(refused), SeriesRejection::AlreadyInSeries);
  let mut expected = vec![SeriesRun {
    place: 0,
    run: lossy,
    usable: false,
  }];
  for place in 0..8 {
    let run = save(recording(LATER)).await;
    assert_eq!(run_series::add_run(id, run).await.unwrap(), place);
    expected.push(SeriesRun {
      place,
      run,
      usable: true,
    });
  }
  let extra = save(recording(LATER)).await;
  let refused = run_series::add_run(id, extra).await;
  assert_eq!(rejection(refused), SeriesRejection::Complete);

  // --- A deleted run stays known, and nothing takes its place. ---
  analysis_run::delete(expected[3].run).await.unwrap();
  let refused = run_series::add_run(id, extra).await;
  assert_eq!(rejection(refused), SeriesRejection::Complete);
  let all = run_series::list().await.unwrap();
  assert_eq!(all[1].runs, expected);
  assert_eq!(all[0].runs, []);
  let refused = run_series::add_run(other, expected[3].run).await;
  assert_eq!(rejection(refused), SeriesRejection::RunNotFound);

  // --- A repetition is another round of the same series, and needs new runs. ---
  const REPEATED: &str = "2027-01-02T12:00:00Z";
  let rounds = run_series::repeat(id, at(REPEATED)).await.unwrap();
  assert_eq!(rounds, 2);
  let all = run_series::list().await.unwrap();
  assert_eq!((all[1].rounds, all[1].round_planned_at), (2, at(REPEATED)));
  assert_eq!((&all[1].plan, all[1].planned_at), (&settings, planned_at));
  let refused = run_series::add_run(id, extra).await;
  assert_eq!(rejection(refused), SeriesRejection::RecordedBeforePlan);
  for place in 8..24 {
    if place == 16 {
      let rounds = run_series::repeat(id, at(REPEATED)).await.unwrap();
      assert_eq!(rounds, 3);
    }
    let run = save(recording(REPEATED)).await;
    assert_eq!(run_series::add_run(id, run).await.unwrap(), place);
  }
  let refused = run_series::repeat(id, at(REPEATED)).await;
  assert_eq!(rejection(refused), SeriesRejection::TooManyRounds);

  // --- Without the series, its runs are still saved runs. ---
  let before = analysis_run::list().await.unwrap();
  run_series::delete(id).await.unwrap();
  assert_eq!(ids().await, [other]);
  assert_eq!(analysis_run::list().await.unwrap(), before);
  let refused = run_series::delete(id).await;
  assert_eq!(rejection(refused), SeriesRejection::SeriesNotFound);
  let refused = run_series::repeat(id, at(REPEATED)).await;
  assert_eq!(rejection(refused), SeriesRejection::SeriesNotFound);
  let refused = run_series::add_run(id, extra).await;
  assert_eq!(rejection(refused), SeriesRejection::SeriesNotFound);

  dispatch::shutdown().await.unwrap();
}
