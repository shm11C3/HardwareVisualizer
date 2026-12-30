#![cfg(feature = "duckdb-archive")]
//! Restoring, or starting empty, when the history cannot be opened (#3314).

use std::path::Path;

use chrono::{DateTime, Utc};
use hardviz_persistence::backup::{
  BackupError, BackupLabel, create_backup, restore_unopenable, set_history_aside,
};
use hardviz_persistence::database::dispatch;
use hardviz_persistence::database::native_database::{
  AuthorityPaths, AuthorityState, create_empty_native_database, inspect_authority,
  observe_authority,
};
use hardviz_persistence::database::native_schema::{
  NATIVE_SCHEMA_VERSION, get_native_schema,
};

fn at(text: &str) -> DateTime<Utc> {
  text.parse().unwrap()
}

fn state(paths: &AuthorityPaths) -> AuthorityState {
  inspect_authority(&observe_authority(paths, NATIVE_SCHEMA_VERSION))
}

fn names(folder: &Path) -> Vec<String> {
  let mut names: Vec<_> = std::fs::read_dir(folder)
    .unwrap()
    .map(|entry| entry.unwrap().file_name().into_string().unwrap())
    .filter(|name| name != ".hardwarevisualizer-runtime-spill")
    .collect();
  names.sort();
  names
}

#[tokio::test]
async fn a_history_that_cannot_be_opened_is_set_aside() {
  let data = tempfile::tempdir().unwrap();
  let elsewhere = tempfile::tempdir().unwrap();
  let paths = AuthorityPaths::in_directory(data.path(), "hv.db", "hv-data.duckdb");
  let backup = elsewhere.path().join("backup");
  let create = || create_empty_native_database(paths.clone(), get_native_schema());

  create().await.unwrap();
  dispatch::init(paths.clone(), NATIVE_SCHEMA_VERSION);
  dispatch::adopt_startup_native_selected().await.unwrap();
  let label = BackupLabel {
    app_version: "2.0.0".to_owned(),
    created_at: at("2026-12-01T00:00:00Z"),
    settings: Default::default(),
  };
  create_backup(label.clone(), &backup).await.unwrap();

  // --- A usable history is refused, both open and closed. ---
  let time = at("2026-12-02T00:00:00Z");
  let before = names(data.path());
  for close in [false, true] {
    if close {
      dispatch::shutdown().await.unwrap();
    }
    assert!(matches!(
      set_history_aside(&paths, time).await,
      Err(BackupError::HistoryUsable)
    ));
    assert!(matches!(
      restore_unopenable(&paths, &backup, time).await,
      Err(BackupError::HistoryUsable)
    ));
  }
  assert_eq!(names(data.path()), before);

  // --- Every file moves, under its own name, and the app can start empty. ---
  std::fs::write(&paths.native_database, "damaged").unwrap();
  let files = ["hv-data.duckdb.wal", "hv.db", "hv.db-shm", "hv.db-wal"];
  for file in files {
    std::fs::write(data.path().join(file), file).unwrap();
  }
  let all = names(data.path());
  let folder = set_history_aside(&paths, time).await.unwrap();
  assert_eq!(names(&folder), all);
  assert_eq!(
    std::fs::read(folder.join("hv-data.duckdb")).unwrap(),
    b"damaged"
  );
  assert_eq!(names(data.path()), ["hv-data-unopened-20261202T000000000Z"]);
  create().await.unwrap();
  assert_eq!(state(&paths), AuthorityState::NativeSelected);

  // --- A backup takes the place of a damaged history. ---
  std::fs::write(&paths.native_database, "damaged again").unwrap();
  let broken = names(data.path());
  let time = at("2026-12-03T00:00:00Z");
  std::fs::write(elsewhere.path().join("text"), "not a backup").unwrap();
  let refused = restore_unopenable(&paths, &elsewhere.path().join("text"), time).await;
  assert!(
    matches!(refused, Err(BackupError::Unreadable(_))),
    "{refused:?}"
  );
  assert_eq!(names(data.path()), broken);

  let restored = restore_unopenable(&paths, &backup, time).await.unwrap();
  assert_eq!(restored.contents.label, label);
  assert_eq!(
    std::fs::read(restored.previous.join("hv-data.duckdb")).unwrap(),
    b"damaged again"
  );
  assert_eq!(state(&paths), AuthorityState::NativeSelected);

  // --- The same without any database file, only a marker. ---
  std::fs::remove_file(&paths.native_database).unwrap();
  let time = at("2026-12-04T00:00:00Z");
  restore_unopenable(&paths, &backup, time).await.unwrap();
  assert_eq!(state(&paths), AuthorityState::NativeSelected);
}
