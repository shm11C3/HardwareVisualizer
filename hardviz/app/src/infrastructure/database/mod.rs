//! Tauri-aware database glue.
//!
//! App owns the ordered schema migration definitions ([`migration`]).
//! They are executed at startup by Core's migrator
//! ([`hardviz_persistence::database::migrate`]) against Core's
//! pool, before any persistence worker writes. Read/write workloads
//! (archive writers, scheduled deletion, schema preflight) moved to
//! [`hardviz_persistence::database`] and
//! [`hardviz_persistence`] in #1407.

pub mod migration;
#[cfg(feature = "duckdb-archive")]
pub mod native_paths;
#[cfg(feature = "duckdb-archive")]
pub mod native_schema;
