//! Saved Analysis Runs through the dispatch boundary.
//!
//! In a file of its own, because the boundary's state is process-wide.

mod selected_database;

use std::time::Duration;

use chrono::{DateTime, Utc};
use hardviz_persistence::analysis_run::{
  self, AnalysisGoal, AnalysisRunId, AnalysisRunRejection, AnalysisRunWriteError,
  BenchmarkResult, Recording, ScoreSource,
};
use hardviz_persistence::database::dispatch;
use selected_database::SelectedDatabase;

fn recording(goal: AnalysisGoal, process_name: &str, started_at: &str) -> Recording {
  Recording {
    goal,
    process_name: process_name.to_owned(),
    started_at: started_at.parse::<DateTime<Utc>>().unwrap(),
    duration: Duration::from_millis(297_700),
  }
}

fn score(score: f64) -> BenchmarkResult {
  BenchmarkResult {
    benchmark: "Cinebench".to_owned(),
    version: Some("2026.1.6".to_owned()),
    test: Some("CPU (Multi Thread)".to_owned()),
    settings: None,
    device: None,
    score,
    unit: None,
    higher_is_better: true,
    source: ScoreSource::Program,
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
async fn runs_are_saved_scored_listed_and_deleted() {
  let _database = SelectedDatabase::open().await;
  assert_eq!(analysis_run::list().await.unwrap(), []);

  let benchmark = recording(
    AnalysisGoal::Benchmark,
    "Cinebench.exe",
    "2027-01-01T08:35:06.123Z",
  );
  let game = recording(AnalysisGoal::FrameRate, "game.exe", "2027-01-01T09:00:00Z");
  let app = recording(AnalysisGoal::Latency, "app.exe", "2026-12-31T09:00:00Z");
  let benchmark_id = analysis_run::save(benchmark.clone()).await.unwrap();
  let game_id = analysis_run::save(game.clone()).await.unwrap();
  let app_id = analysis_run::save(app.clone()).await.unwrap();

  // The latest first, and a run without a score is still there.
  let runs = analysis_run::list().await.unwrap();
  let recordings: Vec<_> = runs.iter().map(|run| &run.recording).collect();
  assert_eq!(recordings, [&game, &benchmark, &app]);
  assert!(runs.iter().all(|run| run.benchmark_result.is_none()));

  // A second score corrects the first one.
  for value in [403.0, 4030.85] {
    analysis_run::save_benchmark_result(benchmark_id, score(value))
      .await
      .unwrap();
  }
  let runs = analysis_run::list().await.unwrap();
  assert_eq!(runs.len(), 3);
  assert_eq!(runs[1].benchmark_result, Some(score(4030.85)));
  assert_eq!(runs[0].benchmark_result, None);

  let refused = analysis_run::save_benchmark_result(game_id, score(1.0)).await;
  assert_eq!(rejection(refused), AnalysisRunRejection::OtherGoal);

  analysis_run::delete(benchmark_id).await.unwrap();
  assert_eq!(ids().await, [game_id, app_id]);
  let refused = analysis_run::delete(benchmark_id).await;
  assert_eq!(rejection(refused), AnalysisRunRejection::NotFound);
  let refused = analysis_run::save_benchmark_result(benchmark_id, score(1.0)).await;
  assert_eq!(rejection(refused), AnalysisRunRejection::NotFound);

  // The id of a deleted run does not come back, and neither does its score.
  analysis_run::delete(app_id).await.unwrap();
  let next = analysis_run::save(benchmark).await.unwrap();
  assert!(![benchmark_id, app_id].contains(&next));
  let runs = analysis_run::list().await.unwrap();
  let saved = runs.iter().find(|run| run.id == next).unwrap();
  assert_eq!(saved.benchmark_result, None);

  dispatch::shutdown().await.unwrap();
}
