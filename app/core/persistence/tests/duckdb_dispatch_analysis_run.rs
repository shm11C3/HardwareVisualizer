//! Saved Analysis Runs through the dispatch boundary.
//!
//! In a file of its own, because the boundary's state is process-wide.

mod selected_database;

use std::collections::BTreeMap;
use std::time::Duration;

use chrono::{DateTime, Utc};
use hardviz_persistence::analysis_run::{
  self, AnalysisGoal, AnalysisRunId, AnalysisRunRejection, AnalysisRunWriteError,
  ConditionValue, EnvironmentPart, Recording, RecordingEnd, RunCondition, RunOutcome,
  RunResult, StatedCondition, ValueSource,
};
use hardviz_persistence::database::dispatch;
use selected_database::SelectedDatabase;

fn recording(goal: AnalysisGoal, process_name: &str, started_at: &str) -> Recording {
  Recording {
    goal,
    process_name: process_name.to_owned(),
    started_at: started_at.parse::<DateTime<Utc>>().unwrap(),
    duration: Duration::from_millis(297_700),
    end: RecordingEnd::Stopped,
    lost: Some(0),
    environment: BTreeMap::new(),
  }
}

fn result(name: &str, value: f64, unit: Option<&str>) -> RunResult {
  RunResult {
    name: name.to_owned(),
    value,
    unit: unit.map(str::to_owned),
    higher_is_better: true,
    source: ValueSource::Program,
  }
}

fn score(value: f64) -> RunOutcome {
  let program = |value| StatedCondition {
    value,
    source: ValueSource::Program,
  };
  RunOutcome {
    conditions: BTreeMap::from([
      (
        RunCondition::Workload,
        program(ConditionValue::Text("Cinebench".to_owned())),
      ),
      (
        RunCondition::Settings,
        program(ConditionValue::NotApplicable),
      ),
    ]),
    results: vec![result("CPU (Multi Thread)", value, Some("pts"))],
  }
}

fn rejection<T: std::fmt::Debug>(
  result: Result<T, AnalysisRunWriteError>,
) -> AnalysisRunRejection {
  match result.unwrap_err() {
    AnalysisRunWriteError::Rejected(rejection) => rejection,
    AnalysisRunWriteError::Database(error) => panic!("{error}"),
  }
}

async fn ids() -> Vec<AnalysisRunId> {
  let runs = analysis_run::list().await.unwrap();
  runs.into_iter().map(|run| run.id).collect()
}

#[tokio::test]
async fn runs_are_saved_with_an_outcome_listed_and_deleted() {
  let _database = SelectedDatabase::open().await;
  assert_eq!(analysis_run::list().await.unwrap(), []);

  let benchmark = recording(
    AnalysisGoal::Benchmark,
    "Cinebench.exe",
    "2027-01-01T08:35:06.123Z",
  );
  // Each run keeps its own environment, end and loss. An unknown loss stays unknown.
  let part = |name: &str| format!("{name} 1");
  let game = Recording {
    end: RecordingEnd::SystemSuspended,
    lost: None,
    environment: EnvironmentPart::ALL
      .map(|known| (known, part(&format!("{known:?}"))))
      .into(),
    ..recording(AnalysisGoal::FrameRate, "game.exe", "2027-01-01T09:00:00Z")
  };
  let app = Recording {
    end: RecordingEnd::RecorderFailed,
    lost: Some(3),
    environment: BTreeMap::from([(EnvironmentPart::Cpu, part("another CPU"))]),
    ..recording(AnalysisGoal::Latency, "app.exe", "2026-12-31T09:00:00Z")
  };
  let benchmark_id = analysis_run::save(benchmark.clone()).await.unwrap();
  let game_id = analysis_run::save(game.clone()).await.unwrap();
  let app_id = analysis_run::save(app.clone()).await.unwrap();

  // The latest first, and a run without an outcome is still there.
  let runs = analysis_run::list().await.unwrap();
  let recordings: Vec<_> = runs.iter().map(|run| &run.recording).collect();
  assert_eq!(recordings, [&game, &benchmark, &app]);
  assert!(runs.iter().all(|run| run.outcome == RunOutcome::default()));

  // A second outcome replaces the first one, with names that it no longer has.
  let mut mistyped = score(1.0);
  mistyped.results[0].name = "CPU (Single Thread)".to_owned();
  mistyped.conditions.insert(
    RunCondition::Device,
    StatedCondition {
      value: ConditionValue::Text("GPU".to_owned()),
      source: ValueSource::User,
    },
  );
  analysis_run::save_outcome(benchmark_id, mistyped)
    .await
    .unwrap();
  for value in [403.0, 4030.85] {
    analysis_run::save_outcome(benchmark_id, score(value))
      .await
      .unwrap();
  }
  let runs = analysis_run::list().await.unwrap();
  assert_eq!(runs.len(), 3);
  assert_eq!(runs[1].outcome, score(4030.85));
  assert_eq!(runs[0].outcome, RunOutcome::default());

  // The other goals use the same form, with several results for one run.
  let frames = RunOutcome {
    conditions: BTreeMap::new(),
    results: vec![
      result("Average frame rate", 78.4, Some("fps")),
      RunResult {
        higher_is_better: false,
        ..result("Slow frames", 0.02, None)
      },
    ],
  };
  analysis_run::save_outcome(game_id, frames.clone())
    .await
    .unwrap();
  let runs = analysis_run::list().await.unwrap();
  assert_eq!(runs[0].outcome, frames);
  assert_eq!(runs[1].outcome, score(4030.85));

  analysis_run::delete(benchmark_id).await.unwrap();
  assert_eq!(ids().await, [game_id, app_id]);
  let refused = analysis_run::delete(benchmark_id).await;
  assert_eq!(rejection(refused), AnalysisRunRejection::NotFound);
  let refused = analysis_run::save_outcome(benchmark_id, score(1.0)).await;
  assert_eq!(rejection(refused), AnalysisRunRejection::NotFound);

  // The id of a deleted run does not come back, and neither does its outcome.
  analysis_run::delete(app_id).await.unwrap();
  let next = analysis_run::save(benchmark).await.unwrap();
  assert!(![benchmark_id, app_id].contains(&next));
  let runs = analysis_run::list().await.unwrap();
  let saved = runs.iter().find(|run| run.id == next).unwrap();
  assert_eq!(saved.outcome, RunOutcome::default());

  dispatch::shutdown().await.unwrap();
}
