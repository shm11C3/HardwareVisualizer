//! The history database of [`crate`].
//!
//! Callers name its location once at startup via [`dispatch::init`]: the
//! persistence crate never resolves the path itself. Every read and write goes
//! through this module.

/// 64 KiB reduces append-time memory in the measured sparse history workload;
/// dense synthetic files grew about 40% versus 256 KiB. DuckDB applies this
/// only when creating a file; existing archives keep their recorded block size.
pub(crate) const NATIVE_DATABASE_DEFAULT_BLOCK_SIZE_BYTES: &str = "65536";

/// DuckDB 2.0 added a second thread pool for asynchronous I/O. It defaults to
/// 4 x the CPU thread count (capped at 256) and is independent of `threads`.
/// This archive is a small local file written about once a minute, so that
/// pool would only be idle threads: a standalone probe process went from 5 to
/// 21 threads on a 4-thread runner and from 2 to 42 on a 10-core machine
/// (2026-11-20). Zero is a supported value and restores the pre-2.0 behavior
/// (no table-scan read-ahead, writes run on the calling thread).
pub(crate) const NATIVE_DATABASE_ASYNC_THREADS: &str = "0";

pub mod archive_queries;
pub mod dispatch;
pub mod native_database;
pub mod native_schema;
#[cfg(test)]
pub(crate) mod test_database;
