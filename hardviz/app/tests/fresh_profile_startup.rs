#![cfg(feature = "duckdb-archive")]
//! A fresh install's first startup, through the same settings and database
//! sequence `run()` uses before Tauri starts (#2244).
//!
//! A developer profile always holds a database and a `settings.json`, so the
//! empty-profile path of this sequence only ever runs on a user's first
//! launch. #2246 fixed a default chosen from a read-only peek that ran before
//! the fresh native database existed; the helper it relied on was tested,
//! but the composition in `run()` was not.

use hardviz_core::settings::{HardwareArchiveSettings, RetentionDays};
use hardviz_persistence::database::dispatch;
use hardviz_persistence::database::native_database::AuthorityPaths;
use hardware_monitor_lib::app::native_lifecycle::DatabaseLifecycleState;
use hardware_monitor_lib::infrastructure::database::native_paths::{
  NATIVE_DATABASE_FILE_NAME, SQLITE_DATABASE_FILE_NAME,
};
use hardware_monitor_lib::prepare_startup_profile;

// Its own binary because the sequence initializes Core's process-wide
// dispatch boundary.
#[test]
fn an_empty_profile_starts_native_without_saving_a_retention_period() {
  let directory = tempfile::tempdir().unwrap();
  let settings_path = directory.path().join("settings.json");
  let paths = AuthorityPaths::in_directory(
    directory.path(),
    SQLITE_DATABASE_FILE_NAME,
    NATIVE_DATABASE_FILE_NAME,
  );

  let profile = prepare_startup_profile(&settings_path, &paths);

  assert_eq!(
    profile.native_lifecycle_state,
    DatabaseLifecycleState::NativeAuthoritative
  );
  assert!(paths.native_database.is_file());
  assert!(paths.marker.is_file());
  assert!(!paths.source_database.exists());

  // The native default, still marked never-saved so it keeps following the
  // backend instead of becoming a user choice.
  assert_eq!(
    profile.core_settings.hardware_archive.retention_days,
    RetentionDays::Default(HardwareArchiveSettings::NATIVE_DEFAULT_RETENTION_DAYS)
  );

  // Startup writes only the Storage Health identity key it bootstraps; any
  // other section on disk would be a value the user never chose.
  let saved: serde_json::Map<String, serde_json::Value> =
    serde_json::from_str(&std::fs::read_to_string(&settings_path).unwrap()).unwrap();
  assert_eq!(
    saved.keys().map(String::as_str).collect::<Vec<_>>(),
    ["storageHealthIdentity"]
  );

  tokio::runtime::Builder::new_current_thread()
    .enable_all()
    .build()
    .unwrap()
    .block_on(dispatch::shutdown())
    .unwrap();
}
