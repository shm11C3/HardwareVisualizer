use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

use sqlx::sqlite::{
  SqliteConnectOptions, SqliteJournalMode, SqlitePool, SqliteSynchronous,
};
use tokio::sync::Mutex;

/// Process-wide database location. Set once at App startup via [`init`]
/// (typically `<AppData>/<bundle-id>/hv-database.db`). Core has no way
/// to resolve the bundle identifier on its own — that lives in Tauri
/// configuration — so the path must be threaded in from App.
static DB_PATH: OnceLock<PathBuf> = OnceLock::new();

/// Cached process-wide SQLite pool, tagged with the Tokio runtime that created
/// it so a pool created on a short-lived startup or test runtime is never
/// reused after that runtime shuts down.
struct CachedPool {
  runtime_id: tokio::runtime::Id,
  pool: SqlitePool,
}

static POOLED: OnceLock<Mutex<Option<CachedPool>>> = OnceLock::new();

fn cached_pool() -> &'static Mutex<Option<CachedPool>> {
  POOLED.get_or_init(|| Mutex::new(None))
}

/// Configure the SQLite file used by every persistence writer. Should
/// be called once at startup, before any archive worker runs.
///
/// Returns `true` if this call set the process-wide database path,
/// `false` if it was already set by an earlier call. The path is held
/// in a [`OnceLock`], so a second call with a different path does
/// **not** replace the original — callers that need to know whether
/// their requested path actually took effect should check the return
/// value (e.g. test fixtures running in the same process).
pub fn init(path: PathBuf) -> bool {
  DB_PATH.set(path).is_ok()
}

/// Read the configured DB path. Panics if [`init`] hasn't been called —
/// hitting this in normal operation indicates an ordering bug in App
/// startup, not a recoverable runtime condition.
fn db_path() -> &'static Path {
  DB_PATH
    .get()
    .expect("hardviz_persistence::database::db::init must be called before get_pool")
    .as_path()
}

/// Return the process-wide cached `SqlitePool` for the current Tokio runtime,
/// opening and caching one on first use (or after [`close_pool`]).
pub async fn get_pool() -> Result<SqlitePool, sqlx::Error> {
  let current_runtime = tokio::runtime::Handle::current().id();
  let mut guard = cached_pool().lock().await;
  if let Some(cached) = guard.as_ref()
    && cached.runtime_id == current_runtime
    && !cached.pool.is_closed()
  {
    return Ok(cached.pool.clone());
  }

  let pool = open_pool(db_path()).await?;
  *guard = Some(CachedPool {
    runtime_id: current_runtime,
    pool: pool.clone(),
  });
  Ok(pool)
}

/// Explicitly close and evict the cached process-wide `SqlitePool`, if any.
///
/// Use only at quiescent lifecycle boundaries with no concurrent readers (such
/// as after startup migrations or during App shutdown). For transitions where
/// an already-admitted reader may still hold a cloned handle before acquiring
/// its connection, prefer [`evict_pool`] so in-flight reads cannot fail with
/// `PoolClosed`.
pub async fn close_pool() {
  let current_runtime = tokio::runtime::Handle::current().id();
  let previous = cached_pool().lock().await.take();
  if let Some(cached) = previous
    && cached.runtime_id == current_runtime
    && !cached.pool.is_closed()
  {
    cached.pool.close().await;
  }
}

/// Evict the cached process-wide `SqlitePool` without forcing `Pool::close` on
/// clones already held by in-flight readers.
///
/// Any reader that already obtained a handle from [`get_pool`] completes its
/// query normally; once the last clone drops, `sqlx`'s `PoolInner` drop closes
/// the idle SQLite connections and releases their file handles. A subsequent
/// [`get_pool`] call transparently opens a fresh pool.
pub async fn evict_pool() {
  let _ = cached_pool().lock().await.take();
}

async fn open_pool(path: &Path) -> Result<SqlitePool, sqlx::Error> {
  ensure_parent_dir(path).await?;
  let options = SqliteConnectOptions::new()
    .filename(path)
    .create_if_missing(true)
    .journal_mode(SqliteJournalMode::Wal)
    .busy_timeout(Duration::from_secs(5))
    .synchronous(SqliteSynchronous::Normal);
  SqlitePool::connect_with(options).await
}

async fn ensure_parent_dir(path: &Path) -> Result<(), sqlx::Error> {
  if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
    tokio::fs::create_dir_all(parent)
      .await
      .map_err(sqlx::Error::Io)?;
  }
  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;
  use tempfile::TempDir;

  #[tokio::test]
  async fn open_pool_creates_missing_database_file() {
    let dir = TempDir::new().unwrap();
    let db_path = dir.path().join("missing").join("hv-database.db");

    assert!(!db_path.exists());

    let pool = open_pool(&db_path).await.unwrap();
    sqlx::query("CREATE TABLE smoke (id INTEGER PRIMARY KEY)")
      .execute(&pool)
      .await
      .unwrap();
    pool.close().await;

    assert!(db_path.exists());
  }

  #[tokio::test]
  async fn open_pool_configures_sqlite_for_concurrent_access() {
    let dir = TempDir::new().unwrap();
    let db_path = dir.path().join("hv-database.db");

    let pool = open_pool(&db_path).await.unwrap();
    let journal_mode: String = sqlx::query_scalar("PRAGMA journal_mode")
      .fetch_one(&pool)
      .await
      .unwrap();
    let busy_timeout: i64 = sqlx::query_scalar("PRAGMA busy_timeout")
      .fetch_one(&pool)
      .await
      .unwrap();
    let synchronous: i64 = sqlx::query_scalar("PRAGMA synchronous")
      .fetch_one(&pool)
      .await
      .unwrap();
    pool.close().await;

    assert_eq!(journal_mode.to_ascii_lowercase(), "wal");
    assert_eq!(busy_timeout, 5_000);
    // SQLite represents NORMAL as the integer value 1.
    assert_eq!(synchronous, 1);
  }

  #[tokio::test]
  async fn evict_pool_allows_already_handed_out_pool_to_finish_query() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("evict.db");
    let pool = open_pool(&path).await.unwrap();
    let cloned = pool.clone();
    // Simulate evicting the cache's copy while a reader already holds a clone.
    drop(pool);

    assert!(!cloned.is_closed());
    let value: i64 = sqlx::query_scalar("SELECT 1")
      .fetch_one(&cloned)
      .await
      .unwrap();
    assert_eq!(value, 1);
    cloned.close().await;
  }

  #[tokio::test]
  async fn ensure_parent_dir_allows_filename_only_database_paths() {
    ensure_parent_dir(Path::new("hv-database.db"))
      .await
      .unwrap();
  }
}
