//! Backup and restore (#3314) through the dispatch boundary.
//!
//! One sequential test, like `duckdb_dispatch.rs`, because the boundary's state
//! is process-wide.

use std::path::{Path, PathBuf};

use chrono::{DateTime, Duration, Utc};
use hardviz_persistence::archive_data::{
  HardwareArchiveRow, HardwareData, ProcessStatData,
};
use hardviz_persistence::archive_export::{
  ArchiveExportError, ArchiveExportKind, export_csv,
};
use hardviz_persistence::backup::{
  BackupContents, BackupError, BackupLabel, RecordedPeriod, Restored, create_backup,
  read_backup, restore_backup,
};
use hardviz_persistence::database::dispatch;
use hardviz_persistence::database::native_database::{
  AuthorityPaths, AuthorityState, create_empty_native_database, inspect_authority,
  observe_authority,
};
use hardviz_persistence::database::native_schema::{
  NATIVE_SCHEMA_VERSION, get_native_schema,
};
use serde_json::json;

const NONE: HardwareData = HardwareData {
  avg: None,
  max: None,
  min: None,
};

fn at(text: &str) -> DateTime<Utc> {
  text.parse().unwrap()
}

fn label(created_at: &str) -> BackupLabel {
  let serde_json::Value::Object(settings) =
    json!({ "theme": "dark", "made": created_at })
  else {
    unreachable!()
  };
  BackupLabel {
    app_version: "2.0.0".to_owned(),
    created_at: at(created_at),
    settings,
    panels: Some(json!({ "order": ["power"] })),
  }
}

/// One recorded minute, with a name to find it by.
async fn record(name: &str, at: DateTime<Utc>) {
  let machine = HardwareArchiveRow {
    cpu: NONE,
    memory: NONE,
    cpu_temperature: NONE,
    cpu_power: NONE,
    gpu_power: NONE,
    ane_power: NONE,
    package_power: NONE,
  };
  dispatch::data_archive::insert(machine, at).await.unwrap();
  let process = ProcessStatData {
    pid: 1,
    process_name: name.to_owned(),
    cpu_usage: 12.5,
    memory_usage: 2048,
    execution_sec: 60,
  };
  dispatch::process_stats::insert(vec![process], at)
    .await
    .unwrap();
}

async fn recorded_names() -> Vec<String> {
  let mut names: Vec<_> = dispatch::process_stats::select_process_stats(
    "2026-01-01T00:00:00+00:00",
    "2027-01-01T00:00:00+00:00",
    true,
  )
  .await
  .unwrap()
  .into_iter()
  .map(|row| row.process_name)
  .collect();
  names.sort();
  names
}

async fn back_up(created_at: &str, destination: &Path) {
  create_backup(label(created_at), destination).await.unwrap();
}

async fn restore(backup: &Path, now: &str) -> Restored {
  restore_backup(backup, label(now)).await.unwrap()
}

fn edited(backup: &Path, name: &str, sql: &str) -> PathBuf {
  let copy = backup.with_file_name(name);
  std::fs::copy(backup, &copy).unwrap();
  duckdb::Connection::open(&copy)
    .unwrap()
    .execute_batch(sql)
    .unwrap();
  copy
}

/// Every table, column and constraint, to compare two databases.
fn schema(database: &Path) -> Vec<String> {
  duckdb::Connection::open(database)
    .unwrap()
    .prepare(
      "SELECT concat_ws(' ', table_name, column_name, data_type, is_nullable, \
         column_default) FROM duckdb_columns() WHERE NOT internal \
       UNION ALL SELECT concat_ws(' ', table_name, constraint_text) \
         FROM duckdb_constraints() ORDER BY ALL",
    )
    .unwrap()
    .query_map([], |row| row.get(0))
    .unwrap()
    .collect::<Result<_, _>>()
    .unwrap()
}

/// Whether a process holds a lock on `file`, which is what keeps others out.
#[cfg(target_os = "linux")]
fn is_locked(file: &Path) -> bool {
  use std::os::unix::fs::MetadataExt;
  let inode = format!(":{} ", std::fs::metadata(file).unwrap().ino());
  std::fs::read_to_string("/proc/locks")
    .unwrap()
    .contains(&inode)
}

#[tokio::test]
async fn a_backup_brings_the_history_back() {
  let data = tempfile::tempdir().unwrap();
  // An apostrophe, because the paths become part of SQL text.
  let elsewhere = tempfile::Builder::new()
    .prefix("user's ")
    .tempdir()
    .unwrap();
  let paths = AuthorityPaths::in_directory(data.path(), "hv.db", "hv-data.duckdb");
  let backup = elsewhere.path().join("backup.hvbackup");
  let first = at("2026-12-01T00:00:00Z");
  let second = at("2026-12-02T00:00:00Z");

  assert!(
    create_backup(label("2026-12-01T00:00:00Z"), &backup)
      .await
      .is_err()
  );

  create_empty_native_database(paths.clone(), get_native_schema())
    .await
    .unwrap();
  let fresh_schema = schema(&paths.native_database);
  dispatch::init(paths.clone(), NATIVE_SCHEMA_VERSION);
  dispatch::adopt_startup_native_selected().await.unwrap();

  // --- An empty history can be backed up. ---
  let empty = elsewhere.path().join("empty.hvbackup");
  back_up("2026-12-01T00:00:00Z", &empty).await;
  assert_eq!(read_backup(&empty).await.unwrap().recorded, None);

  // --- A backup is made while recording continues. ---
  record("before", first).await;
  let mut minute = second + Duration::days(1);
  let recording = async {
    loop {
      record("during", minute).await;
      minute += Duration::minutes(1);
    }
  };
  tokio::select! {
    () = back_up("2026-12-02T00:00:00Z", &backup) => {}
    () = recording => {}
  }
  assert!(recorded_names().await.contains(&"during".to_owned()));

  // The rest needs a backup with known contents. It replaces the file.
  std::fs::write(&backup, "an older file").unwrap();
  let previous = restore(&empty, "2026-12-02T00:00:01Z").await.previous;
  std::fs::remove_file(previous).unwrap();
  record("first", first).await;
  record("second", second).await;
  back_up("2026-12-03T00:00:00Z", &backup).await;
  let expected = BackupContents {
    label: label("2026-12-03T00:00:00Z"),
    bytes: std::fs::metadata(&backup).unwrap().len(),
    recorded: Some(RecordedPeriod {
      first,
      last: second,
    }),
  };
  assert_eq!(read_backup(&backup).await.unwrap(), expected);

  // --- A backup that is given up leaves the database free for the next one. ---
  let given_up = elsewhere.path().join("given-up.hvbackup");
  tokio::select! {
    biased;
    _ = create_backup(label("2026-12-03T00:00:00Z"), &given_up) => {}
    () = tokio::time::sleep(std::time::Duration::from_millis(5)) => {}
  }
  assert!(!given_up.exists());
  back_up("2026-12-03T00:00:00Z", &backup).await;

  // --- A restore replaces the history and keeps the replaced one. ---
  record("later", second + Duration::days(1)).await;
  let restored = restore(&backup, "2026-12-04T00:00:00Z").await;
  assert_eq!(restored.contents, expected);
  assert_eq!(recorded_names().await, ["first", "second"]);
  let kept = read_backup(&restored.previous).await.unwrap();
  assert_eq!(kept.label, label("2026-12-04T00:00:00Z"));

  // Recording goes on where the restored history ends.
  record("after", second + Duration::days(2)).await;
  assert_eq!(recorded_names().await, ["after", "first", "second"]);

  // The kept history can be restored like any backup.
  let undone = restore(&restored.previous, "2026-12-05T00:00:00Z").await;
  assert_eq!(recorded_names().await, ["first", "later", "second"]);
  assert_ne!(undone.previous, restored.previous);

  // --- A backup from another PC and an older version. ---
  let steps = get_native_schema().upgrades;
  let last = steps.last().unwrap();
  let older = edited(
    &backup,
    "older.hvbackup",
    &format!(
      "DROP TABLE run_series; DROP TABLE run_series_conditions; \
       DROP TABLE run_series_runs; \
       DELETE FROM __hv_native_identities WHERE table_name = 'run_series'; \
       UPDATE __hv_native_metadata SET schema_version = {}, \
         source_schema_sha256 = 'another PC', source_rows = 5",
      last.from
    ),
  );
  assert!(last.sql.contains("CREATE TABLE run_series_runs"));
  let mut permissions = std::fs::metadata(&older).unwrap().permissions();
  permissions.set_readonly(true);
  std::fs::set_permissions(&older, permissions).unwrap();
  restore(&older, "2026-12-06T00:00:00Z").await;
  assert_eq!(recorded_names().await, ["first", "second"]);

  // --- What cannot be restored changes nothing. ---
  let files = || {
    let mut files: Vec<_> = std::fs::read_dir(data.path())
      .unwrap()
      .map(|entry| entry.unwrap().file_name())
      .collect();
    files.sort();
    files
  };
  let before = files();
  let newer = edited(
    &backup,
    "newer.hvbackup",
    "UPDATE __hv_native_metadata SET schema_version = 9999; \
     UPDATE __hv_backup SET app_version = '9.0.0'",
  );
  let incomplete = edited(
    &backup,
    "incomplete.hvbackup",
    "DROP TABLE GPU_DATA_ARCHIVE",
  );
  let unlabeled = edited(&backup, "unlabeled.hvbackup", "DROP TABLE __hv_backup");
  let text = elsewhere.path().join("text.hvbackup");
  std::fs::write(&text, "not a database").unwrap();
  let truncated = elsewhere.path().join("truncated.hvbackup");
  let bytes = std::fs::read(&backup).unwrap();
  std::fs::write(&truncated, &bytes[..bytes.len() / 2]).unwrap();
  // One changed byte in a recorded name, which only reading the row finds. The name is
  // also in parts of the file that opening it reads, and the layout decides where.
  let damaged = elsewhere.path().join("damaged.hvbackup");
  let mut opens = false;
  for (name, _) in bytes
    .windows(6)
    .enumerate()
    .filter(|(_, part)| part == b"second")
  {
    let mut changed = bytes.clone();
    changed[name] = b'S';
    std::fs::write(&damaged, changed).unwrap();
    opens = read_backup(&damaged).await.is_ok();
    if opens {
      break;
    }
  }
  assert!(opens, "every changed name keeps the backup from opening");
  let now = || label("2026-12-07T00:00:00Z");
  for refused in [
    read_backup(&newer).await.map(|_| ()),
    restore_backup(&newer, now()).await.map(|_| ()),
  ] {
    assert!(
      matches!(&refused, Err(BackupError::NewerVersion { app_version }) if app_version == "9.0.0"),
      "{refused:?}"
    );
  }
  for file in [&incomplete, &unlabeled, &text, &truncated, &damaged] {
    let refused = restore_backup(file, now()).await;
    assert!(
      matches!(refused, Err(BackupError::Unreadable(_))),
      "{}: {refused:?}",
      file.display()
    );
  }
  let missing = restore_backup(&elsewhere.path().join("missing"), now()).await;
  assert!(matches!(missing, Err(BackupError::File(_))), "{missing:?}");

  // The name for the replaced history is taken, so the exchange itself fails.
  let taken = data
    .path()
    .join("hv-data-before-restore-20261207T000000000Z.duckdb");
  std::fs::write(&taken, "taken").unwrap();
  assert!(restore_backup(&backup, now()).await.is_err());
  assert_eq!(std::fs::read(&taken).unwrap(), b"taken");
  std::fs::remove_file(&taken).unwrap();

  // --- A backup never replaces the live history. ---
  let refused = create_backup(now(), &paths.native_database).await;
  assert!(
    matches!(refused, Err(BackupError::DestinationInUse)),
    "{refused:?}"
  );

  // --- The live history is not a backup, and choosing it leaves it locked. ---
  let live = &paths.native_database;
  #[cfg(target_os = "linux")]
  assert!(is_locked(live));
  let read = read_backup(live).await;
  #[cfg(target_os = "linux")]
  assert!(is_locked(live));
  assert!(matches!(read, Err(BackupError::Unreadable(_))), "{read:?}");
  let restored = restore_backup(live, now()).await;
  #[cfg(target_os = "linux")]
  assert!(is_locked(live));
  assert!(
    matches!(restored, Err(BackupError::Unreadable(_))),
    "{restored:?}"
  );

  assert_eq!(files(), before);
  assert_eq!(recorded_names().await, ["first", "second"]);
  // The failed exchange above left its label in the live database.
  back_up("2026-12-08T00:00:00Z", &backup).await;
  assert_eq!(
    read_backup(&backup).await.unwrap().label,
    label("2026-12-08T00:00:00Z")
  );
  restore(&backup, "2026-12-09T00:00:00Z").await;

  // --- An export does not go on with the history of a backup. ---
  // So many days to read that it is still running when the history is replaced.
  let long_ago = at("1990-01-01T00:00:00Z");
  record("long ago", long_ago).await;
  let table = elsewhere.path().join("table.csv");
  let kind = ArchiveExportKind::Process;
  let (exported, _) = tokio::join!(
    export_csv(kind, long_ago, at("2027-01-01T00:00:00Z"), &table),
    restore(&backup, "2026-12-09T12:00:00Z"),
  );
  assert!(
    matches!(exported, Err(ArchiveExportError::Replaced)),
    "{exported:?}"
  );
  assert!(!table.exists());

  // --- A restore is done also when the history cannot be opened again. ---
  let marker = std::fs::read(&paths.marker).unwrap();
  std::fs::remove_file(&paths.marker).unwrap();
  let restored = restore(&backup, "2026-12-10T00:00:00Z").await;
  assert!(restored.previous.exists());
  assert!(create_backup(now(), &given_up).await.is_err());
  std::fs::write(&paths.marker, marker).unwrap();

  // --- The next start finds a healthy database with the usual schema. ---
  dispatch::shutdown().await.unwrap();
  assert_eq!(
    inspect_authority(&observe_authority(&paths, NATIVE_SCHEMA_VERSION)),
    AuthorityState::NativeSelected
  );
  assert_eq!(schema(&paths.native_database), fresh_schema);
}
