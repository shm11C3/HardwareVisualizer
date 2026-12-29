#![cfg(feature = "duckdb-archive")]
// The umbrella intentionally loads the App wrapper once for its tests and the
// definitions-only support module for the other Core fixtures. Clippy sees
// those path-based test modules as duplicate file loads; this narrow
// integration target allow preserves the App test owner without weakening the
// release crate lint policy.
#![allow(clippy::duplicate_mod)]

// These families do not call the process-wide `db::init`. Keeping them in a
// single integration target removes one compile/link unit while the tests
// that rely on one database path per binary remain separate targets.
mod native_support;

// This App-owned wrapper retains its unit tests in one Core target. The
// other DuckDB targets import the definitions-only sibling through
// `native_support`, so the 29 migration tests are not compiled once per
// integration binary.
#[path = "../../../app/src/database/migration.rs"]
mod app_migrations;

#[path = "duckdb/native.rs"]
mod native;
#[path = "duckdb/reconcile.rs"]
mod reconcile;
#[path = "duckdb/upgrade.rs"]
mod upgrade;
