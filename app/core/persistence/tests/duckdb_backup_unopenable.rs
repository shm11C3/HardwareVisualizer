//! Restoring, or starting empty, when the history cannot be opened, and the backup
//! before an upgrade (#3314).

use std::path::Path;

use chrono::{DateTime, Utc};
use hardviz_persistence::backup::{
  BackupError, BackupLabel, create_backup, read_backup, restore_unopenable,
  set_history_aside, upgrade_with_backup,
};
use hardviz_persistence::database::dispatch;
use hardviz_persistence::database::native_database::{
  AuthorityPaths, AuthorityState, NativeSchemaUpgradeOutcome,
  create_empty_native_database, inspect_authority, observe_authority,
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

/// A part of the newest upgrade step, and the SQL that takes the step back.
const NEWEST_STEP: &str = "CREATE TABLE run_series_runs";
const UNDO_NEWEST_STEP: &str = "DROP TABLE run_series; DROP TABLE run_series_conditions; \
  DROP TABLE run_series_runs; \
  DELETE FROM __hv_native_identities WHERE table_name = 'run_series'";

/// Without the shared dispatch boundary, so it can run beside the other test.
#[tokio::test]
async fn an_upgrade_keeps_the_history_from_before_it() {
  let data = tempfile::tempdir().unwrap();
  let paths = AuthorityPaths::in_directory(data.path(), "hv.db", "hv-data.duckdb");
  create_empty_native_database(paths.clone(), get_native_schema())
    .await
    .unwrap();
  let step = get_native_schema().upgrades.last().unwrap();
  assert!(step.sql.contains(NEWEST_STEP));
  let connect = |file: &Path| duckdb::Connection::open(file).unwrap();
  let make_older = |minute: u32| {
    std::fs::remove_file(&paths.marker).unwrap();
    let connection = connect(&paths.native_database);
    connection
      .execute_batch(&format!(
        "{UNDO_NEWEST_STEP}; \
         UPDATE __hv_native_metadata SET schema_version = {}; \
         INSERT INTO DATA_ARCHIVE (id, timestamp) \
           VALUES ({minute}, '2026-12-01T00:0{minute}:00+00:00'); \
         PRAGMA disable_checkpoint_on_shutdown",
        step.from
      ))
      .unwrap();
  };
  let version_and_rows = |file: &Path| -> (u32, i64) {
    connect(file)
      .query_row(
        "SELECT schema_version, (SELECT count(*) FROM DATA_ARCHIVE) \
         FROM __hv_native_metadata",
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
      )
      .unwrap()
  };
  let label = |time: &str| BackupLabel {
    app_version: "2.1.0".to_owned(),
    created_at: at(time),
    settings: Default::default(),
    panels: None,
  };
  let upgraded = NativeSchemaUpgradeOutcome::Upgraded {
    from: step.from,
    to: NATIVE_SCHEMA_VERSION,
  };
  let live = ["hv-data.duckdb", "hv-database.authority.json"];
  let kept = |time: &str| format!("hv-data-before-upgrade-{time}000Z.duckdb");

  // --- Without an upgrade there is nothing to keep. ---
  assert_eq!(
    upgrade_with_backup(&paths, &label("2026-12-01T00:00:00Z")).unwrap(),
    NativeSchemaUpgradeOutcome::NotNeeded
  );
  assert_eq!(names(data.path()), live);

  // --- The backup is of the old version, with what was only in the log. ---
  for (minute, day) in [(1, "02"), (2, "03")] {
    make_older(minute);
    let label = label(&format!("2026-12-{day}T00:00:00Z"));
    assert_eq!(upgrade_with_backup(&paths, &label).unwrap(), upgraded);
    assert_eq!(state(&paths), AuthorityState::NativeSelected);
    let rows = i64::from(minute);
    assert_eq!(
      version_and_rows(&paths.native_database),
      (NATIVE_SCHEMA_VERSION, rows)
    );
    // --- Only the newest one stays. ---
    let kept = kept(&format!("202612{day}T000000"));
    assert_eq!(names(data.path()), [kept.as_str(), live[0], live[1]]);
    let kept = data.path().join(kept);
    assert_eq!(read_backup(&kept).await.unwrap().label, label);
    assert_eq!(version_and_rows(&kept), (step.from, rows));
  }

  // --- After an upgrade that fails, the older one stays instead. ---
  make_older(3);
  connect(&paths.native_database)
    .execute_batch("ALTER TABLE GPU_DATA_ARCHIVE RENAME TO hidden")
    .unwrap();
  let before = names(data.path());
  for _ in 0..2 {
    assert!(upgrade_with_backup(&paths, &label("2026-12-03T12:00:00Z")).is_err());
    assert_eq!(names(data.path()), before);
  }
  connect(&paths.native_database)
    .execute_batch("ALTER TABLE hidden RENAME TO GPU_DATA_ARCHIVE")
    .unwrap();
  let result = upgrade_with_backup(&paths, &label("2026-12-03T18:00:00Z"));
  assert_eq!(result.unwrap(), upgraded);

  // --- When it cannot be made, the upgrade goes on and the older one stays. ---
  let taken = data.path().join(kept("20261204T000000"));
  std::fs::create_dir(&taken).unwrap();
  make_older(4);
  let result = upgrade_with_backup(&paths, &label("2026-12-04T00:00:00Z"));
  assert_eq!(result.unwrap(), upgraded);
  assert!(data.path().join(kept("20261203T180000")).is_file());

  // --- An upgrade that fails after its commit leaves the way back. ---
  make_older(5);
  let without_marker = AuthorityPaths {
    marker: data.path().join("missing").join("marker.json"),
    ..paths.clone()
  };
  assert!(upgrade_with_backup(&without_marker, &label("2026-12-05T00:00:00Z")).is_err());
  let versions = [
    paths.native_database,
    data.path().join(kept("20261205T000000")),
  ]
  .map(|file| version_and_rows(&file).0);
  assert_eq!(versions, [NATIVE_SCHEMA_VERSION, step.from]);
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
    panels: None,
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

  // --- So is one that a start repairs or upgrades. ---
  let upgrade = get_native_schema().upgrades.last().unwrap();
  assert!(upgrade.sql.contains(NEWEST_STEP));
  let older = format!(
    "{UNDO_NEWEST_STEP};
     UPDATE __hv_native_metadata SET schema_version = {}",
    upgrade.from
  );
  let edit = |sql: &str| {
    std::fs::remove_file(&paths.marker).unwrap();
    duckdb::Connection::open(&paths.native_database)
      .unwrap()
      .execute_batch(sql)
      .unwrap();
  };
  for sql in ["", &older] {
    edit(sql);
    let refused = set_history_aside(&paths, time).await;
    assert!(
      matches!(refused, Err(BackupError::HistoryUsable)),
      "{sql}: {refused:?}"
    );
    assert_eq!(state(&paths), AuthorityState::NativeSelected);
  }

  // --- And one that 1.x has not converted, or not completely. ---
  let unconverted = tempfile::tempdir().unwrap();
  let old = AuthorityPaths::in_directory(unconverted.path(), "hv.db", "hv-data.duckdb");
  std::fs::write(&old.source_database, "SQLite").unwrap();
  for native in [None, Some("incomplete")] {
    if let Some(content) = native {
      std::fs::write(&old.native_database, content).unwrap();
    }
    let before = names(unconverted.path());
    let refused = restore_unopenable(&old, &backup, time).await;
    assert!(
      matches!(refused, Err(BackupError::HistoryUsable)),
      "{refused:?}"
    );
    assert_eq!(names(unconverted.path()), before);
  }

  // --- One whose upgrade fails is not usable: here a table is missing. ---
  edit(&format!("DROP TABLE GPU_DATA_ARCHIVE; {older}"));
  let folder = set_history_aside(&paths, at("2026-12-01T12:00:00Z"))
    .await
    .unwrap();
  std::fs::remove_dir_all(folder).unwrap();
  create().await.unwrap();

  // --- Nor is one without a storage version, also when its SQLite source is left. ---
  let legacy = tempfile::tempdir().unwrap();
  let unversioned =
    AuthorityPaths::in_directory(legacy.path(), "hv.db", "hv-data.duckdb");
  create_empty_native_database(unversioned.clone(), get_native_schema())
    .await
    .unwrap();
  std::fs::remove_file(&unversioned.marker).unwrap();
  std::fs::write(&unversioned.source_database, "SQLite").unwrap();
  duckdb::Connection::open(&unversioned.native_database)
    .unwrap()
    .execute_batch("ALTER TABLE __hv_native_metadata DROP COLUMN storage_version")
    .unwrap();
  set_history_aside(&unversioned, time).await.unwrap();

  // --- Nor is one that can only be read. Root can write to it all the same. ---
  let readable = tempfile::tempdir().unwrap();
  let locked = AuthorityPaths::in_directory(readable.path(), "hv.db", "hv-data.duckdb");
  create_empty_native_database(locked.clone(), get_native_schema())
    .await
    .unwrap();
  let file = &locked.native_database;
  let mut permissions = std::fs::metadata(file).unwrap().permissions();
  permissions.set_readonly(true);
  std::fs::set_permissions(file, permissions).unwrap();
  if std::fs::OpenOptions::new().write(true).open(file).is_err() {
    set_history_aside(&locked, time).await.unwrap();
  }

  // --- Every file moves, under its own name, and the app can start empty. ---
  std::fs::write(&paths.native_database, "damaged").unwrap();
  let files = ["hv-data.duckdb.wal", "hv.db", "hv.db-shm", "hv.db-wal"];
  for file in files {
    std::fs::write(data.path().join(file), file).unwrap();
  }
  // What an interrupted conversion leaves, which keeps an empty one from being created.
  std::fs::create_dir(data.path().join(".hardwarevisualizer-duckdb-work")).unwrap();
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

  // --- When the last file cannot move, the others are put back. ---
  let stuck = tempfile::tempdir().unwrap();
  let mut blocked = AuthorityPaths::in_directory(stuck.path(), "hv.db", "hv-data.duckdb");
  // A file cannot take the place of the filled folder with its name that moved first.
  let work = ".hardwarevisualizer-duckdb-fresh-1";
  blocked.marker = stuck.path().join("marker").join(work);
  std::fs::create_dir(stuck.path().join("marker")).unwrap();
  std::fs::write(&blocked.marker, "marker").unwrap();
  std::fs::create_dir(stuck.path().join(work)).unwrap();
  std::fs::write(stuck.path().join(work).join("file"), "work").unwrap();
  std::fs::write(&blocked.source_database, "source").unwrap();
  std::fs::write(&blocked.native_database, "damaged").unwrap();
  let before = names(stuck.path());
  for refused in [
    set_history_aside(&blocked, time).await.map(drop),
    restore_unopenable(&blocked, &backup, time).await.map(drop),
  ] {
    assert!(matches!(refused, Err(BackupError::File(_))), "{refused:?}");
    assert_eq!(names(stuck.path()), before);
    assert_eq!(std::fs::read(&blocked.source_database).unwrap(), b"source");
    assert_eq!(std::fs::read(&blocked.native_database).unwrap(), b"damaged");
    assert_eq!(std::fs::read(&blocked.marker).unwrap(), b"marker");
    assert!(stuck.path().join(work).join("file").exists());
  }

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
