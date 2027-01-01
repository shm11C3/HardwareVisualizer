//! A native database of its own for one test, without the process-wide dispatch
//! boundary.

use std::ops::Deref;

use chrono::{DateTime, Duration, Local, NaiveDate, Utc};
use tempfile::TempDir;

#[cfg(target_os = "linux")]
use super::dispatch;
use super::native_database::{
  AuthorityPaths, NativeCancellation, NativeDatabase, NativeDatabaseError,
  NativeDatabaseOptions, ambient_archive, cooling_rollup, create_empty_native_database,
  data_archive,
};
use super::native_schema::{NATIVE_SCHEMA_VERSION, get_native_schema};
use crate::archive_data::{AmbientData, HardwareArchiveRow, HardwareData};
use crate::cooling_baseline::{
  COOLING_BASELINE_QUALIFYING_IDLE_MINUTES, COOLING_BASELINE_REQUIRED_QUALIFYING_DAYS,
};
use crate::cooling_rollup::DayRollup;

pub(crate) const NO_READING: HardwareData = HardwareData {
  avg: None,
  max: None,
  min: None,
};

/// A minute's reading that did not change.
pub(crate) fn steady(value: f32) -> HardwareData {
  HardwareData {
    avg: Some(value),
    max: Some(value),
    min: Some(value),
  }
}

/// A minute without readings, to fill in with the ones a test needs.
pub(crate) fn empty_minute() -> HardwareArchiveRow {
  HardwareArchiveRow {
    cpu: NO_READING,
    memory: NO_READING,
    cpu_temperature: NO_READING,
    cpu_power: NO_READING,
    gpu_power: NO_READING,
    ane_power: NO_READING,
    package_power: NO_READING,
  }
}

pub(crate) fn utc(text: &str) -> DateTime<Utc> {
  text.parse().unwrap()
}

pub(crate) fn day(text: &str) -> NaiveDate {
  text.parse().unwrap()
}

/// The dates around a Retention Period that is over, for a cleanup that keeps
/// `days` and the window from `window_start` to `window_end`.
pub(crate) struct RetentionEdges {
  pub before_window: NaiveDate,
  pub window_start: NaiveDate,
  pub window_end: NaiveDate,
  pub expired: NaiveDate,
  pub oldest_kept: NaiveDate,
}

impl RetentionEdges {
  pub(crate) fn of(days: u32) -> Self {
    let oldest_kept = Local::now().date_naive() - Duration::days(days.into());
    let window_start = oldest_kept - Duration::days(100);
    Self {
      before_window: window_start - Duration::days(1),
      window_start,
      window_end: window_start + Duration::days(6),
      expired: oldest_kept - Duration::days(1),
      oldest_kept,
    }
  }

  pub(crate) fn all(&self) -> [NaiveDate; 5] {
    [
      self.before_window,
      self.window_start,
      self.window_end,
      self.expired,
      self.oldest_kept,
    ]
  }

  pub(crate) fn kept(&self) -> [NaiveDate; 3] {
    [self.window_start, self.window_end, self.oldest_kept]
  }

  pub(crate) fn window(&self) -> (NaiveDate, NaiveDate) {
    (self.window_start, self.window_end)
  }
}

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

  pub(crate) async fn rows<T: Send + 'static>(
    &self,
    sql: impl Into<String>,
    decode: fn(&duckdb::Row<'_>) -> duckdb::Result<T>,
  ) -> Vec<T> {
    let sql = sql.into();
    self
      .request_read(NativeCancellation::new(), move |context| {
        let mut statement = context.connection().prepare(&sql).unwrap();
        let rows = statement.query_map([], decode).unwrap();
        Ok(rows.collect::<Result<_, _>>().unwrap())
      })
      .await
      .unwrap()
  }

  pub(crate) async fn insert_minute(&self, at: DateTime<Utc>, row: HardwareArchiveRow) {
    data_archive::insert(self, NativeCancellation::new(), row, at)
      .await
      .unwrap();
  }

  /// An idle minute at this CPU temperature.
  pub(crate) async fn insert_idle_minute(&self, at: DateTime<Utc>, temperature: f32) {
    let row = HardwareArchiveRow {
      cpu: steady(5.0),
      cpu_temperature: steady(temperature),
      ..empty_minute()
    };
    self.insert_minute(at, row).await;
  }

  pub(crate) async fn insert_ambient(
    &self,
    at: DateTime<Utc>,
    source: &str,
    temperature: f32,
  ) {
    let row = AmbientData {
      source: source.to_owned(),
      temperature,
      humidity: None,
    };
    ambient_archive::insert(self, NativeCancellation::new(), vec![row], at)
      .await
      .unwrap();
  }

  pub(crate) async fn roll_up(&self, rollup: DayRollup) {
    cooling_rollup::persist_day_rollup(self, NativeCancellation::new(), rollup)
      .await
      .unwrap();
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
