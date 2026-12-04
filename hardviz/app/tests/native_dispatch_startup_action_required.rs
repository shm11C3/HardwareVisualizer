#![cfg(feature = "duckdb-archive")]
//! Regression for #2893: when startup authority inspection enters
//! `ActionRequired`, `resolve_native_authority` must move the dispatch
//! boundary out of its initial `Active::Sqlite` default via
//! `dispatch::refuse_consumers` so no consumer can silently touch SQLite.

use chrono::{DateTime, Utc};
use hardviz_persistence::archive_data::ProcessStatData;
use hardviz_persistence::database::db;
use hardviz_persistence::database::dispatch::{self, DispatchError};
use hardviz_persistence::database::native_database::{
  AUTHORITY_MARKER_FILE_NAME, AuthorityPaths,
};
use hardware_monitor_lib::app::native_lifecycle::DatabaseLifecycleState;
use hardware_monitor_lib::infrastructure::database::native_schema;
use hardware_monitor_lib::resolve_native_authority;

fn at(text: &str) -> DateTime<Utc> {
  text.parse().unwrap()
}

#[test]
fn startup_action_required_refuses_dispatch_consumers() {
  let directory = tempfile::tempdir().unwrap();
  let paths = AuthorityPaths {
    source_database: directory.path().join("hv-database.db"),
    native_database: directory.path().join("hv-database.duckdb"),
    marker: directory.path().join(AUTHORITY_MARKER_FILE_NAME),
  };

  // Seed a corrupt authority marker with no native database so startup
  // authority inspection deterministically enters `ActionRequired`.
  std::fs::write(&paths.source_database, b"").unwrap();
  std::fs::write(&paths.marker, b"not-valid-marker-json").unwrap();
  assert!(db::init(paths.source_database.clone()));

  let state = resolve_native_authority(&paths, native_schema::NATIVE_SCHEMA_VERSION);
  assert!(
    matches!(state, DatabaseLifecycleState::ActionRequired(_)),
    "expected ActionRequired, got {state:?}"
  );

  let runtime = tokio::runtime::Builder::new_current_thread()
    .enable_all()
    .build()
    .unwrap();
  runtime.block_on(async {
    let write = dispatch::process_stats::insert(
      vec![ProcessStatData {
        pid: 7,
        process_name: "should-be-refused".to_owned(),
        cpu_usage: 1.0,
        memory_usage: 128,
        execution_sec: 1,
      }],
      at("2026-09-01T00:00:00Z"),
    )
    .await;
    assert!(
      matches!(write, Err(DispatchError::NativeUnavailable { .. })),
      "dispatch must refuse writes with DispatchError::NativeUnavailable when startup entered ActionRequired, got {write:?}"
    );
  });
}
