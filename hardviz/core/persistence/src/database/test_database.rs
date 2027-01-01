//! A native database of its own for one test, without the process-wide dispatch
//! boundary.

use std::ops::Deref;

use chrono::{Duration, NaiveDate};
use tempfile::TempDir;

#[cfg(target_os = "linux")]
use super::dispatch;
use super::native_database::{
  AuthorityPaths, NativeCancellation, NativeDatabase, NativeDatabaseError,
  NativeDatabaseOptions, create_empty_native_database,
};
use super::native_schema::{NATIVE_SCHEMA_VERSION, get_native_schema};
use crate::cooling_baseline::{
  COOLING_BASELINE_QUALIFYING_IDLE_MINUTES, COOLING_BASELINE_REQUIRED_QUALIFYING_DAYS,
};

pub(crate) struct TestDatabase {
  // Dropped before the folder it is in.
  database: NativeDatabase,
  _directory: TempDir,
}

impl Deref for TestDatabase {
  type Target = NativeDatabase;

  fn deref(&self) -> &NativeDatabase {
    &self.database
  }
}

/// A new database that the process-wide dispatch boundary answers from, for code
/// that goes through it. A process can do this once, and nextest runs every test in
/// a process of its own. Keep the folder until the test ends. Only tests that run on
/// Linux need it.
#[cfg(target_os = "linux")]
pub(crate) async fn open_dispatched() -> TempDir {
  let (directory, paths) = create().await;
  assert!(dispatch::init(paths, NATIVE_SCHEMA_VERSION));
  dispatch::adopt_startup_native_selected().await.unwrap();
  directory
}

async fn create() -> (TempDir, AuthorityPaths) {
  let directory = tempfile::tempdir().unwrap();
  let paths =
    AuthorityPaths::in_directory(directory.path(), "source.db", "native.duckdb");
  create_empty_native_database(paths.clone(), get_native_schema())
    .await
    .unwrap();
  (directory, paths)
}

impl TestDatabase {
  pub(crate) async fn open() -> Self {
    let (directory, paths) = create().await;
    let database = NativeDatabase::open(
      &paths.native_database,
      NativeDatabaseOptions::new(NATIVE_SCHEMA_VERSION),
    )
    .await
    .unwrap();
    Self {
      database,
      _directory: directory,
    }
  }

  pub(crate) async fn execute(&self, sql: impl Into<String>) {
    let sql = sql.into();
    self
      .request_write(NativeCancellation::new(), move |context| {
        context
          .connection()
          .execute_batch(&sql)
          .map_err(|error| NativeDatabaseError::duckdb("run the test statement", error))
      })
      .await
      .unwrap();
  }

  pub(crate) async fn count(&self, table: &str) -> i64 {
    let sql = format!("SELECT count(*) FROM {table}");
    self
      .request_read(NativeCancellation::new(), move |context| {
        context
          .connection()
          .query_row(&sql, [], |row| row.get(0))
          .map_err(|error| NativeDatabaseError::duckdb("count the test rows", error))
      })
      .await
      .unwrap()
  }

  /// A rolled-up day whose idle band has a temperature.
  pub(crate) async fn insert_idle_day(
    &self,
    date: NaiveDate,
    temperature: f32,
    minutes: u32,
  ) {
    self
      .execute(format!(
        "INSERT INTO cooling_daily_summary \
           (date, idle_cpu_temperature_avg, idle_sample_minutes, coverage_minutes) \
         VALUES ('{date}', {temperature}, {minutes}, 1440)"
      ))
      .await;
  }

  /// Enough qualifying days from `start` on to establish the cooling baseline.
  pub(crate) async fn insert_establishing_days(
    &self,
    start: NaiveDate,
    temperature: f32,
  ) {
    for offset in 0..COOLING_BASELINE_REQUIRED_QUALIFYING_DAYS {
      self
        .insert_idle_day(
          start + Duration::days(offset as i64),
          temperature,
          COOLING_BASELINE_QUALIFYING_IDLE_MINUTES,
        )
        .await;
    }
  }
}
