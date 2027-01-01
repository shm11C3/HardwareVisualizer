//! A new native database in a temporary folder, answered through the dispatch
//! boundary as in the running app.
//!
//! The boundary belongs to the process, so a test binary calls this once.

#![allow(dead_code)]

use std::path::PathBuf;

use hardviz_persistence::database::dispatch;
use hardviz_persistence::database::native_database::{
  AuthorityPaths, create_empty_native_database,
};
use hardviz_persistence::database::native_schema::{
  NATIVE_SCHEMA_VERSION, get_native_schema,
};
use tempfile::TempDir;

pub struct SelectedDatabase {
  _directory: TempDir,
  pub path: PathBuf,
}

impl SelectedDatabase {
  pub async fn open() -> Self {
    let directory = tempfile::tempdir().unwrap();
    let paths = AuthorityPaths::in_directory(
      directory.path(),
      "hv-database.db",
      "hv-database.duckdb",
    );
    create_empty_native_database(paths.clone(), get_native_schema())
      .await
      .unwrap();
    let path = paths.native_database.clone();
    assert!(dispatch::init(paths, NATIVE_SCHEMA_VERSION));
    dispatch::adopt_startup_native_selected().await.unwrap();
    Self {
      _directory: directory,
      path,
    }
  }

  /// What is in the file, once the boundary has closed it.
  pub async fn read_closed(&self) -> duckdb::Connection {
    dispatch::shutdown().await.unwrap();
    let config = duckdb::Config::default()
      .access_mode(duckdb::AccessMode::ReadOnly)
      .unwrap();
    duckdb::Connection::open_with_flags(&self.path, config).unwrap()
  }
}
