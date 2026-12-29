//! SQLite-backed persistence used by [`crate`].
//!
//! Core owns the database: callers initialize its location once at startup
//! via [`db::init`] (Core never resolves the path itself because that
//! depends on Tauri's bundle identifier), and Core applies the schema
//! migrations through [`migrate::run`] before any worker writes. App owns
//! the ordered migration definitions and hands them to the runner. Every
//! read / write that Core executes goes through this module.

/// 64 KiB reduces append-time memory in the measured sparse history workload;
/// dense synthetic files grew about 40% versus 256 KiB. DuckDB applies this
/// only when creating a file; existing archives keep their recorded block size.
#[cfg(feature = "duckdb-archive")]
pub(crate) const NATIVE_DATABASE_DEFAULT_BLOCK_SIZE_BYTES: &str = "65536";

/// DuckDB 2.0 added a second thread pool for asynchronous I/O. It defaults to
/// 4 x the CPU thread count (capped at 256) and is independent of `threads`.
/// This archive is a small local file written about once a minute, so that
/// pool would only be idle threads: a standalone probe process went from 5 to
/// 21 threads on a 4-thread runner and from 2 to 42 on a 10-core machine
/// (2026-11-20). Zero is a supported value and restores the pre-2.0 behavior
/// (no table-scan read-ahead, writes run on the calling thread).
#[cfg(feature = "duckdb-archive")]
pub(crate) const NATIVE_DATABASE_ASYNC_THREADS: &str = "0";

pub mod ambient_archive;
pub mod archive_queries;
#[cfg(feature = "duckdb-archive")]
pub mod candidate_database;
pub mod cooling_baseline;
pub mod cooling_covariate_daily_summary;
pub mod cooling_daily_summary;
pub mod cooling_delta_baseline;
pub mod cooling_fan_daily_summary;
pub mod cooling_hourly_summary;
pub mod cooling_thermal_delta_daily_summary;
pub mod db;
pub mod dispatch;
pub mod fan_archive;
pub mod gpu_archive;
pub mod hardware_archive;
pub mod migrate;
#[cfg(feature = "duckdb-archive")]
pub mod native_database;
#[cfg(feature = "duckdb-archive")]
pub mod native_schema;
pub mod process_stats;
pub mod storage_health;
#[cfg(test)]
pub(crate) mod test_schema;
