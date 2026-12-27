#![cfg(feature = "duckdb-archive")]
//! Startup after an app update, on a profile where an earlier build finished a
//! conversion file but never selected it.
//!
//! Both halves of the profile are old: the native file is at an older schema
//! version, and the SQLite source has not run this build's migrations either. A
//! fixture with an up-to-date source would miss the failure, because the
//! explicit rebuild accepts one.

use hardviz_persistence::database::candidate_database::{
  build_candidate_database, verify_source_schema,
};
use hardviz_persistence::database::native_database::{
  AuthorityPaths, NativeIdentityMode, NativeSchemaDefinition, finalize_candidate_database,
};
use hardviz_persistence::database::{dispatch, migrate};
use hardware_monitor_lib::app::native_lifecycle::DatabaseLifecycleState;
use hardware_monitor_lib::database::migration::get_migrations;
use hardware_monitor_lib::database::native_paths::{
  NATIVE_DATABASE_FILE_NAME, SQLITE_DATABASE_FILE_NAME,
};
use hardware_monitor_lib::database::native_schema::get_native_schema;
use hardware_monitor_lib::prepare_startup_profile;
use sqlx::SqlitePool;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};

/// The last SQLite migration of the builds whose native schema was version 1.
const OLD_SQLITE_VERSION: i64 = 23;

async fn open(path: &std::path::Path) -> SqlitePool {
  SqlitePoolOptions::new()
    .max_connections(1)
    .connect_with(
      SqliteConnectOptions::new()
        .filename(path)
        .create_if_missing(true),
    )
    .await
    .unwrap()
}

fn version_1_native_schema() -> NativeSchemaDefinition {
  let mut schema = get_native_schema();
  schema.version = 1;
  schema.upgrades = &[];
  schema.native_only_tables = &[];
  schema.identities = Box::leak(
    schema
      .identities
      .iter()
      .copied()
      .filter(|identity| identity.mode != NativeIdentityMode::NativeOnly)
      .collect::<Vec<_>>()
      .into_boxed_slice(),
  );
  schema
}

async fn leave_an_old_unselected_conversion(paths: &AuthorityPaths) {
  let old_migrations = get_migrations()
    .into_iter()
    .filter(|step| step.version <= OLD_SQLITE_VERSION)
    .collect::<Vec<_>>();
  let pool = open(&paths.source_database).await;
  migrate::run_on_pool(&pool, old_migrations.clone())
    .await
    .unwrap();
  sqlx::query(
    "INSERT INTO DATA_ARCHIVE (cpu_avg, timestamp) VALUES (42, '2026-12-01 00:00:00')",
  )
  .execute(&pool)
  .await
  .unwrap();
  pool.close().await;

  let candidate = paths.source_database.with_file_name("candidate.duckdb");
  build_candidate_database(&paths.source_database, &candidate, old_migrations)
    .await
    .unwrap();
  finalize_candidate_database(
    &candidate,
    &paths.native_database,
    version_1_native_schema(),
  )
  .await
  .unwrap();
  std::fs::remove_file(candidate).unwrap();
}

// Its own binary because the sequence initializes Core's process-wide
// dispatch boundary.
#[test]
fn an_update_after_an_unfinished_conversion_returns_to_sqlite_with_its_history() {
  let runtime = tokio::runtime::Builder::new_current_thread()
    .enable_all()
    .build()
    .unwrap();
  let directory = tempfile::tempdir().unwrap();
  let paths = AuthorityPaths::in_directory(
    directory.path(),
    SQLITE_DATABASE_FILE_NAME,
    NATIVE_DATABASE_FILE_NAME,
  );
  runtime.block_on(leave_an_old_unselected_conversion(&paths));
  // The app was closed while it was reconciling.
  let work = directory
    .path()
    .join(".hardwarevisualizer-duckdb-reconcile-interrupted");
  std::fs::create_dir(&work).unwrap();
  let native_before = std::fs::read(&paths.native_database).unwrap();

  let profile = prepare_startup_profile(&directory.path().join("settings.json"), &paths);

  // SQLite is the live source again, which is what lets `run()` apply the
  // pending migrations and the window offer the conversion.
  assert_eq!(
    profile.native_lifecycle_state,
    DatabaseLifecycleState::SqliteAuthoritative
  );
  assert!(!paths.native_database.exists());
  assert!(!work.exists());
  let backups = std::fs::read_dir(directory.path())
    .unwrap()
    .map(|entry| entry.unwrap().path().join(NATIVE_DATABASE_FILE_NAME))
    .filter(|path| path.is_file())
    .collect::<Vec<_>>();
  assert_eq!(backups.len(), 1);
  assert_eq!(std::fs::read(&backups[0]).unwrap(), native_before);

  runtime.block_on(async {
    let pool = open(&paths.source_database).await;
    migrate::run_on_pool(&pool, get_migrations()).await.unwrap();
    let cpu: Vec<i64> = sqlx::query_scalar("SELECT cpu_avg FROM DATA_ARCHIVE")
      .fetch_all(&pool)
      .await
      .unwrap();
    pool.close().await;
    assert_eq!(cpu, [42]);
    // The check every conversion starts from.
    verify_source_schema(&paths.source_database, get_migrations())
      .await
      .unwrap();
    dispatch::shutdown().await.unwrap();
  });
}
