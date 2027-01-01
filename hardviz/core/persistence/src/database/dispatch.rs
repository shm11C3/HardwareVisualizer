//! The single boundary every database consumer is answered through.
//!
//! The process has exactly one live [`NativeDatabase`] owner, because a second
//! DuckDB instance on the same file is refused on Windows and unsafe elsewhere.
//! It sits behind an [`RwLock`](tokio::sync::RwLock) that every function here
//! reads at call time.
//!
//! - [`init`] tells the boundary where the database is. It opens nothing.
//! - [`adopt_startup_native_selected`] opens it, once the app has checked that
//!   the durable record names it.
//! - [`shutdown`] closes it after the database-backed workers have drained, so
//!   that the DuckDB lane threads are joined and not torn down with the
//!   process.
//!
//! Before it is opened, after it has been closed, and when it cannot be served,
//! every call is refused with a [`DispatchError`] of its own. Nothing is read
//! from or written to another place.

use chrono::{DateTime, NaiveDate, NaiveTime, Utc};

use super::archive_queries::{
  AmbientArchiveSeries, ArchiveBucketTimestamp, ArchiveSeriesError, ArchiveSeriesPoint,
  DataArchiveColumn, FanArchiveSeries, GpuArchiveColumn, ProcessStatRecord,
};
use crate::archive_data::{
  AmbientData, FanArchiveRow, GpuData, HardwareArchiveRow, ProcessStatData,
};
use crate::cooling_baseline::{DailyIdleSample, EstablishedBaseline};
use crate::cooling_covariate_rollup::{
  CovariateDailySummary, CovariateDaySummary, FanCovariateDailySummary,
};
use crate::cooling_delta_baseline::EstablishedDeltaBaseline;
use crate::cooling_fan_rollup::{FanArchiveMinuteSample, FanDailySummary};
use crate::cooling_hourly_rollup::HourlyCoolingSummary;
use crate::cooling_rollup::{ArchiveMinuteSample, DailyCoolingSummary};
use crate::cooling_thermal_delta_rollup::{
  ThermalDeltaDailySummary, ThermalDeltaMinuteSample,
};
use hardviz_core::models::hardware::{
  StorageDeviceRecord, StorageHealthDeviceHistory, StorageHealthRecord,
  StorageHealthRecordDraft,
};

/// The one error type every dispatch function returns, regardless of which
/// backend answered. Callers that only need `{e}` (every current call site)
/// need not match on it.
#[derive(Debug, thiserror::Error)]
pub enum DispatchError {
  #[error(transparent)]
  ArchiveSeries(#[from] ArchiveSeriesError),
  #[error(transparent)]
  Native(#[from] super::native_database::NativeDatabaseError),
  /// Nothing has opened the database yet.
  #[error("the history database is not open")]
  NotOpened,
  /// The database exists, but it cannot be served: opening it failed, or its
  /// durable record does not name it.
  #[error("the history database cannot be served ({reason})")]
  NativeUnavailable { reason: String },
  /// The app has drained its database-backed workers and shut down this
  /// boundary. A late consumer must not open the database again.
  #[error("the database dispatch boundary has shut down; refusing database access")]
  Shutdown,
}

mod boundary {
  use std::path::Path;
  use std::sync::{Arc, OnceLock};

  use tokio::sync::RwLock;

  use super::super::native_database::{
    AuthorityPaths, AuthorityState, NativeDatabase, NativeDatabaseError,
    NativeDatabaseOptions, inspect_authority, observe_authority,
  };
  use super::DispatchError;

  struct Config {
    paths: AuthorityPaths,
    expected_schema_version: u32,
  }

  /// What this boundary currently answers with.
  enum Active {
    /// Before [`adopt_startup_native_selected`].
    NotOpened,
    Native(NativeDatabase),
    /// Installed before the first await of a reopening. Recovery runs in a
    /// detached task while holding the write lock, so readers cannot see it.
    Reobserving,
    Unavailable(String),
    Shutdown,
  }

  const INTERRUPTED: &str =
    "reopening the database was interrupted; restart the app to open it again";

  static CONFIG: OnceLock<Config> = OnceLock::new();
  static ACTIVE: OnceLock<Arc<RwLock<Active>>> = OnceLock::new();

  fn active() -> Arc<RwLock<Active>> {
    Arc::clone(ACTIVE.get_or_init(|| Arc::new(RwLock::new(Active::NotOpened))))
  }

  fn config() -> &'static Config {
    CONFIG.get().expect(
      "hardviz_persistence::database::dispatch::init must be called \
       before any dispatch consumer runs",
    )
  }

  /// Where the database is. The app resolves the paths and calls this once at
  /// startup. Returns `false` if an earlier call has already set them.
  ///
  /// Opens nothing; [`adopt_startup_native_selected`] does.
  pub fn init(paths: AuthorityPaths, expected_schema_version: u32) -> bool {
    CONFIG
      .set(Config {
        paths,
        expected_schema_version,
      })
      .is_ok()
  }

  /// Open the database, which startup has just found to be the selected one.
  /// It is not inspected again here, because that would open DuckDB twice.
  pub async fn adopt_startup_native_selected() -> Result<(), DispatchError> {
    let active = active();
    tokio::spawn(async move {
      let mut guard = active.write().await;
      close_previous(&mut guard).await?;
      open_native(&mut guard, config()).await
    })
    .await
    .map_err(|error| DispatchError::NativeUnavailable {
      reason: format!("the native database startup task failed: {error}"),
    })?
  }

  /// Close the owner and open the database again, if its durable record still
  /// names it. The caller holds the write lock across both, so there is never a
  /// second owner.
  async fn reopen_locked(
    guard: &mut Active,
    config: &Config,
  ) -> Result<(), DispatchError> {
    close_previous(guard).await?;
    let paths = config.paths.clone();
    let expected_schema_version = config.expected_schema_version;
    let state = tokio::task::spawn_blocking(move || {
      inspect_authority(&observe_authority(&paths, expected_schema_version))
    })
    .await
    .map_err(|error| refuse(guard, format!("the inspection task failed: {error}")))?;
    if state != AuthorityState::NativeSelected {
      return Err(refuse(
        guard,
        format!("the selected database was expected, but found {state:?}"),
      ));
    }
    open_native(guard, config).await
  }

  /// Take the live owner out and close it. What is left refuses every consumer,
  /// also when this is cancelled while closing.
  async fn close_previous(guard: &mut Active) -> Result<(), DispatchError> {
    match &*guard {
      Active::Shutdown => return Err(DispatchError::Shutdown),
      Active::Reobserving => {
        return Err(DispatchError::NativeUnavailable {
          reason: INTERRUPTED.to_owned(),
        });
      }
      _ => {}
    }
    if let Active::Native(database) = std::mem::replace(guard, Active::Reobserving) {
      close_or_refuse(guard, database).await?;
    }
    Ok(())
  }

  async fn open_native(guard: &mut Active, config: &Config) -> Result<(), DispatchError> {
    match NativeDatabase::open(
      &config.paths.native_database,
      NativeDatabaseOptions::new(config.expected_schema_version),
    )
    .await
    {
      Ok(database) => {
        *guard = Active::Native(database);
        Ok(())
      }
      Err(error) => {
        refuse(guard, format!("opening it failed: {error}"));
        Err(DispatchError::Native(error))
      }
    }
  }

  fn refuse(guard: &mut Active, reason: String) -> DispatchError {
    *guard = Active::Unavailable(reason.clone());
    DispatchError::NativeUnavailable { reason }
  }

  /// Close the live owner, if any, and refuse every later consumer. The app calls
  /// this after its database-backed workers have drained.
  pub async fn shutdown() -> Result<(), NativeDatabaseError> {
    let active = active();
    let mut guard = active.write().await;
    if let Active::Native(database) = std::mem::replace(&mut *guard, Active::Shutdown) {
      close_or_refuse(&mut guard, database).await?;
    }
    Ok(())
  }

  /// The path of the native database this boundary owns.
  pub(super) fn native_path() -> &'static Path {
    &config().paths.native_database
  }

  /// Close the live native owner, let `exchange` replace its file, and open what
  /// is there afterwards, also when `exchange` failed. An error means that
  /// `exchange` did not replace it.
  ///
  /// Detached like [`adopt_startup_native_selected`], so dropping the caller cannot leave
  /// the boundary without an owner. Consumers wait for the lock meanwhile.
  pub(super) async fn exchange_native<T: Send + 'static>(
    exchange: impl FnOnce(&Path) -> Result<T, NativeDatabaseError> + Send + 'static,
  ) -> Result<T, DispatchError> {
    let active = active();
    tokio::spawn(async move {
      let mut guard = active.write().await;
      native_from_active(&guard)?;
      let reason = "the history is being replaced".to_owned();
      if let Active::Native(database) =
        std::mem::replace(&mut *guard, Active::Unavailable(reason))
      {
        close_or_refuse(&mut guard, database).await?;
      }
      let exchanged = tokio::task::spawn_blocking(|| exchange(native_path()))
        .await
        .unwrap_or_else(|error| {
          Err(NativeDatabaseError::Worker {
            message: error.to_string(),
          })
        });
      let reopened = reopen_locked(&mut guard, config()).await;
      let exchanged = exchanged?;
      super::archive_export::count_replacement();
      // The files are exchanged, and the caller has to learn that to finish the
      // rest of the restore. The next start opens the database again.
      if let Err(error) = reopened {
        hardviz_core::log_warn!(
          "the replaced database could not be opened again",
          "dispatch::exchange_native",
          Some(error.to_string())
        );
      }
      Ok(exchanged)
    })
    .await
    .map_err(|error| DispatchError::NativeUnavailable {
      reason: format!("the native database exchange task failed: {error}"),
    })?
  }

  /// Close a native owner that was just taken out of the boundary.
  ///
  /// The caller has already replaced the owner with a non-serving transition
  /// state. If close fails, the boundary is left [`Active::Unavailable`].
  async fn close_or_refuse(
    guard: &mut Active,
    database: NativeDatabase,
  ) -> Result<(), NativeDatabaseError> {
    if let Err(error) = database.close().await {
      mark_unavailable_after_close_failure(
        guard,
        format!("closing the previous native owner failed: {error}"),
      );
      return Err(error);
    }
    Ok(())
  }

  fn mark_unavailable_after_close_failure(guard: &mut Active, reason: String) {
    if !matches!(&*guard, Active::Shutdown) {
      *guard = Active::Unavailable(reason);
    }
  }

  /// The live database, or why there is none to answer from. A failed DuckDB
  /// checkpoint marks the current owner invalid; the next consumer closes and
  /// reopens it before it can issue another request.
  pub(super) async fn native() -> Result<NativeDatabase, DispatchError> {
    native_with(active(), None).await
  }

  async fn native_with(
    active: Arc<RwLock<Active>>,
    configured: Option<Arc<Config>>,
  ) -> Result<NativeDatabase, DispatchError> {
    {
      let guard = active.read().await;
      match &*guard {
        Active::Native(database) if database.is_invalidated() => {}
        state => return native_from_active(state),
      }
    }

    // Another request can observe the same invalidation. Recheck after taking
    // the write lock so only the first task closes and reopens the owner.
    // Detaching the handoff means cancelling this consumer only drops its join
    // handle; it cannot interrupt close/open.
    let recovery = tokio::spawn(async move {
      let mut guard = active.write().await;
      let should_reobserve =
        matches!(&*guard, Active::Native(database) if database.is_invalidated());
      if should_reobserve {
        let config = match configured.as_deref() {
          Some(config) => config,
          None => config(),
        };
        reopen_locked(&mut guard, config).await?;
      }
      native_from_active(&guard)
    });
    recovery
      .await
      .map_err(|error| DispatchError::NativeUnavailable {
        reason: format!("the native database recovery task failed: {error}"),
      })?
  }

  fn native_from_active(active: &Active) -> Result<NativeDatabase, DispatchError> {
    match active {
      Active::NotOpened => Err(DispatchError::NotOpened),
      // Cloning is an `Arc` bump, not a new connection.
      Active::Native(database) => Ok(database.clone()),
      Active::Unavailable(reason) => Err(DispatchError::NativeUnavailable {
        reason: reason.clone(),
      }),
      Active::Reobserving => Err(DispatchError::NativeUnavailable {
        reason: INTERRUPTED.to_owned(),
      }),
      Active::Shutdown => Err(DispatchError::Shutdown),
    }
  }

  #[cfg(test)]
  mod tests {
    use std::sync::{
      Arc,
      atomic::{AtomicUsize, Ordering},
    };
    use std::time::Duration;

    use tokio::sync::RwLock;

    use super::{
      Active, Config, DispatchError, NativeDatabase, NativeDatabaseError,
      NativeDatabaseOptions, mark_unavailable_after_close_failure, native_from_active,
      native_with,
    };
    use crate::database::native_database::NativeCancellation;
    use crate::database::native_database::{
      AuthorityPaths, NativeIdentity, NativeIdentityMode, NativeSchemaDefinition,
      create_empty_native_database,
    };

    fn schema() -> NativeSchemaDefinition {
      static IDENTITIES: &[NativeIdentity] = &[NativeIdentity {
        table: "probe",
        column: "id",
        mode: NativeIdentityMode::RowId,
      }];
      NativeSchemaDefinition {
        version: 7,
        sql: "CREATE TABLE probe (id BIGINT PRIMARY KEY)",
        tables: &["probe"],
        native_only_tables: &[],
        timestamp_columns: &[],
        identities: IDENTITIES,
        upgrades: &[],
      }
    }

    async fn selected_boundary(
      directory: &std::path::Path,
      expected_schema_version: u32,
    ) -> (Arc<RwLock<Active>>, Arc<Config>) {
      let paths =
        AuthorityPaths::in_directory(directory, "source.sqlite3", "native.duckdb");
      create_empty_native_database(paths.clone(), schema())
        .await
        .unwrap();
      let database =
        NativeDatabase::open(&paths.native_database, NativeDatabaseOptions::new(7))
          .await
          .unwrap();
      (
        Arc::new(RwLock::new(Active::Native(database))),
        Arc::new(Config {
          paths,
          expected_schema_version,
        }),
      )
    }

    async fn insert_probe(database: &NativeDatabase, id: i64) {
      database
        .request_write(NativeCancellation::new(), move |context| {
          context
            .connection()
            .execute("INSERT INTO probe VALUES (?)", duckdb::params![id])
            .map(|_| ())
            .map_err(|error| NativeDatabaseError::duckdb("insert test probe", error))
        })
        .await
        .unwrap();
    }

    async fn read_probe(database: &NativeDatabase) -> i64 {
      database
        .request_read(NativeCancellation::new(), |context| {
          context
            .connection()
            .query_row("SELECT id FROM probe", [], |row| row.get::<_, i64>(0))
            .map_err(|error| NativeDatabaseError::duckdb("read test probe", error))
        })
        .await
        .unwrap()
    }

    #[test]
    fn native_close_failure_preserves_shutdown() {
      let mut active = Active::Shutdown;

      mark_unavailable_after_close_failure(
        &mut active,
        "closing the previous native owner failed".to_owned(),
      );

      assert!(matches!(active, Active::Shutdown));
    }

    #[test]
    fn native_close_failure_refuses_consumers_before_shutdown() {
      let mut active = Active::NotOpened;

      mark_unavailable_after_close_failure(
        &mut active,
        "closing the previous native owner failed".to_owned(),
      );

      assert!(matches!(active, Active::Unavailable(_)));
    }

    #[tokio::test]
    async fn a_boundary_without_a_live_database_says_why() {
      let refusal = |active: Active| async move {
        native_with(Arc::new(RwLock::new(active)), None).await.err()
      };
      assert!(matches!(
        refusal(Active::NotOpened).await,
        Some(DispatchError::NotOpened)
      ));
      assert!(matches!(
        refusal(Active::Unavailable("unopenable".to_owned())).await,
        Some(DispatchError::NativeUnavailable { .. })
      ));
      assert!(matches!(
        refusal(Active::Shutdown).await,
        Some(DispatchError::Shutdown)
      ));
    }

    #[tokio::test]
    async fn explicit_checkpoint_failure_reopens_before_the_next_consumer() {
      let directory = tempfile::tempdir().unwrap();
      let (active, config) = selected_boundary(directory.path(), 7).await;
      let original = match &*active.read().await {
        Active::Native(database) => database.clone(),
        _ => unreachable!(),
      };
      insert_probe(&original, 42).await;
      original.inject_next_checkpoint_failure();

      assert!(
        original
          .checkpoint(NativeCancellation::new())
          .await
          .is_err()
      );
      assert!(original.is_invalidated());

      let reopened = native_with(Arc::clone(&active), Some(Arc::clone(&config)))
        .await
        .unwrap();
      assert_eq!(read_probe(&reopened).await, 42);
      assert!(matches!(
        original
          .request_read(NativeCancellation::new(), |_| Ok(()))
          .await,
        Err(NativeDatabaseError::Invalidated)
      ));
    }

    #[tokio::test]
    async fn automatic_checkpoint_failure_is_not_retried_and_reopens_on_the_next_request()
    {
      let directory = tempfile::tempdir().unwrap();
      let (active, config) = selected_boundary(directory.path(), 7).await;
      let original = match &*active.read().await {
        Active::Native(database) => database.clone(),
        _ => unreachable!(),
      };
      insert_probe(&original, 42).await;
      let attempts = Arc::new(AtomicUsize::new(0));
      let attempt_counter = Arc::clone(&attempts);
      let failure = original
        .request_write(NativeCancellation::new(), move |_| {
          attempt_counter.fetch_add(1, Ordering::Relaxed);
          Err::<(), _>(NativeDatabaseError::duckdb(
            "commit transaction",
            duckdb::Error::DuckDBFailure(
              duckdb::ffi::Error::new(duckdb::ffi::DuckDBError),
              Some(
                "IO Error: Checkpoint failed for database. The database has been invalidated."
                  .to_owned(),
              ),
            ),
          ))
        })
        .await;

      assert!(failure.is_err());
      assert_eq!(attempts.load(Ordering::Relaxed), 1);
      assert!(original.is_invalidated());

      let reopened = native_with(Arc::clone(&active), Some(Arc::clone(&config)))
        .await
        .unwrap();
      assert_eq!(attempts.load(Ordering::Relaxed), 1);
      assert_eq!(read_probe(&reopened).await, 42);
    }

    #[tokio::test]
    async fn unhealthy_lane_worker_error_reopens_before_the_next_request() {
      let directory = tempfile::tempdir().unwrap();
      let (active, config) = selected_boundary(directory.path(), 7).await;
      let original = match &*active.read().await {
        Active::Native(database) => database.clone(),
        _ => unreachable!(),
      };
      insert_probe(&original, 42).await;
      let attempts = Arc::new(AtomicUsize::new(0));
      let attempt_counter = Arc::clone(&attempts);
      original.inject_next_unhealthy_request();

      let failure = original
        .request_write(NativeCancellation::new(), move |_| {
          attempt_counter.fetch_add(1, Ordering::Relaxed);
          Err::<(), _>(NativeDatabaseError::Worker {
            message: "injected rollback failure".to_owned(),
          })
        })
        .await;

      assert!(matches!(
        failure,
        Err(NativeDatabaseError::Worker { ref message })
          if message == "injected rollback failure"
      ));
      assert_eq!(attempts.load(Ordering::Relaxed), 1);
      assert!(original.is_invalidated());

      let reopened = native_with(Arc::clone(&active), Some(Arc::clone(&config)))
        .await
        .unwrap();
      assert_eq!(attempts.load(Ordering::Relaxed), 1);
      assert_eq!(read_probe(&reopened).await, 42);
    }

    #[tokio::test]
    async fn failed_reopen_refuses_the_request() {
      let directory = tempfile::tempdir().unwrap();
      let (active, config) = selected_boundary(directory.path(), 8).await;
      let original = match &*active.read().await {
        Active::Native(database) => database.clone(),
        _ => unreachable!(),
      };
      original.inject_next_checkpoint_failure();
      assert!(
        original
          .checkpoint(NativeCancellation::new())
          .await
          .is_err()
      );

      assert!(matches!(
        native_with(Arc::clone(&active), Some(Arc::clone(&config))).await,
        Err(DispatchError::NativeUnavailable { .. })
      ));
      let guard = active.read().await;
      assert!(matches!(
        native_from_active(&guard),
        Err(DispatchError::NativeUnavailable { .. })
      ));
    }

    #[tokio::test]
    async fn cancelled_consumer_does_not_cancel_native_recovery() {
      let directory = tempfile::tempdir().unwrap();
      let (active, config) = selected_boundary(directory.path(), 7).await;
      let original = match &*active.read().await {
        Active::Native(database) => database.clone(),
        _ => unreachable!(),
      };
      insert_probe(&original, 42).await;
      // Keep one lane busy so detached recovery waits in close after installing
      // the non-serving transition state.
      let (read_started_tx, read_started_rx) = tokio::sync::oneshot::channel();
      let (release_read_tx, release_read_rx) = std::sync::mpsc::channel();
      let blocked_read = {
        let database = original.clone();
        tokio::spawn(async move {
          database
            .request_read(NativeCancellation::new(), move |_| {
              let _ = read_started_tx.send(());
              release_read_rx
                .recv()
                .map_err(|error| NativeDatabaseError::Worker {
                  message: error.to_string(),
                })?;
              Ok::<(), NativeDatabaseError>(())
            })
            .await
        })
      };
      tokio::time::timeout(Duration::from_secs(3), read_started_rx)
        .await
        .expect("the blocked read should start before testing cancellation")
        .unwrap();
      original.inject_next_checkpoint_failure();
      assert!(
        original
          .checkpoint(NativeCancellation::new())
          .await
          .is_err()
      );

      let recovery = {
        let active = Arc::clone(&active);
        let config = Arc::clone(&config);
        tokio::spawn(async move { native_with(active, Some(config)).await })
      };
      tokio::time::timeout(Duration::from_secs(3), async {
        loop {
          if active.try_write().is_err() {
            break;
          }
          tokio::task::yield_now().await;
        }
      })
      .await
      .expect("recovery should be waiting for the blocked lane to close");
      recovery.abort();
      assert!(matches!(recovery.await, Err(error) if error.is_cancelled()));

      // A later consumer waits for the detached handoff instead of being
      // refused while the old owner is closing.
      let mut next_consumer = {
        let active = Arc::clone(&active);
        let config = Arc::clone(&config);
        tokio::spawn(async move { native_with(active, Some(config)).await })
      };
      assert!(
        tokio::time::timeout(Duration::from_millis(50), &mut next_consumer)
          .await
          .is_err()
      );

      release_read_tx.send(()).unwrap();
      blocked_read.await.unwrap().unwrap();

      let reopened = tokio::time::timeout(Duration::from_secs(10), next_consumer)
        .await
        .expect("the later consumer should complete after detached recovery")
        .expect("the later consumer task should not panic")
        .unwrap_or_else(|error| {
          panic!("the selected native database should reopen: {error}")
        });
      assert_eq!(read_probe(&reopened).await, 42);
      reopened.close().await.unwrap();
      original.close().await.unwrap();
    }
  }
}

pub use boundary::{adopt_startup_native_selected, init, shutdown};

/// Checkpoint the database. The app calls this after a daily expiry pass; see
/// [`super::native_database::NativeDatabase::checkpoint`] for what it costs.
pub async fn checkpoint() -> Result<(), DispatchError> {
  boundary::native()
    .await?
    .checkpoint(super::native_database::NativeCancellation::new())
    .await
    .map_err(DispatchError::from)
}

/// What a native-only family answers (ADR 0030 decisions 4 and 6).
///
/// A family added after ADR 0030 exists only on the native database. The boundary
/// no longer answers from SQLite, so a family answers `Available` or an `Err`, and
/// [`NativeOnly::NeedsNativeDatabase`] is no longer produced.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum NativeOnly<T> {
  Available(T),
  NeedsNativeDatabase,
}

/// The native database a native-only family answers from. While none is open, or it
/// cannot be served, this is an `Err`.
async fn native_only_backend()
-> Result<NativeOnly<super::native_database::NativeDatabase>, DispatchError> {
  boundary::native().await.map(NativeOnly::Available)
}

/// The per-process GPU usage family (#2720), native-only (ADR 0030):
/// `super::native_database::process_gpu_stats` is its only engine. While
/// SQLite answers, writes are no-ops
/// and reads answer [`NativeOnly::NeedsNativeDatabase`]; SQLite is never
/// touched.
///
/// Its writer is the archive producer, which conversion pauses and drains
/// like the Process Stats writer, so no write permit is taken here.
pub mod process_gpu_stats {
  use super::*;
  use crate::archive_data::ProcessGpuStatData;
  use crate::database::archive_queries::ProcessGpuStats;

  /// Whether the native database answers this family right now. The archive
  /// asks once per write cycle, so it gathers GPU readings only when they
  /// can be stored.
  pub async fn available() -> Result<bool, DispatchError> {
    Ok(matches!(
      super::native_only_backend().await?,
      NativeOnly::Available(_)
    ))
  }

  /// One write cycle's GPU rows and how long collection read at least one
  /// process in it (#3169), written together.
  pub async fn insert(
    rows: Vec<ProcessGpuStatData>,
    collected_seconds: f64,
    timestamp: DateTime<Utc>,
  ) -> Result<(), DispatchError> {
    if rows.is_empty() && collected_seconds <= 0.0 {
      return Ok(());
    }
    match super::native_only_backend().await? {
      NativeOnly::NeedsNativeDatabase => Ok(()),
      NativeOnly::Available(database) => {
        super::super::native_database::process_gpu_stats::insert(
          &database,
          super::super::native_database::NativeCancellation::new(),
          rows,
          collected_seconds,
          timestamp,
        )
        .await
        .map_err(DispatchError::from)
      }
    }
  }

  pub async fn delete_old_data(retention_days: u32) -> Result<(), DispatchError> {
    match super::native_only_backend().await? {
      NativeOnly::NeedsNativeDatabase => Ok(()),
      NativeOnly::Available(database) => {
        super::super::native_database::process_gpu_stats::delete_old_data(
          &database,
          super::super::native_database::NativeCancellation::new(),
          retention_days,
        )
        .await
        .map(|_deleted| ())
        .map_err(DispatchError::from)
      }
    }
  }

  pub async fn select_process_gpu_stats(
    start: String,
    end: String,
  ) -> Result<NativeOnly<ProcessGpuStats>, DispatchError> {
    match super::native_only_backend().await? {
      NativeOnly::NeedsNativeDatabase => Ok(NativeOnly::NeedsNativeDatabase),
      NativeOnly::Available(database) => {
        super::super::native_database::process_gpu_stats::select_process_gpu_stats(
          &database,
          super::super::native_database::NativeCancellation::new(),
          start,
          end,
        )
        .await
        .map(NativeOnly::Available)
        .map_err(DispatchError::from)
      }
    }
  }
}

/// Executable paths by process name, native-only (ADR 0030):
/// `super::native_database::process_executables` is its only engine. While
/// SQLite answers, writes and cleanup
/// are no-ops and the read answers [`NativeOnly::NeedsNativeDatabase`].
///
/// Its writer is the archive producer, as for [`process_gpu_stats`], so no
/// write permit is taken here.
pub mod process_executables {
  use super::*;
  use crate::archive_data::ProcessExecutable;

  pub async fn record(executables: Vec<ProcessExecutable>) -> Result<(), DispatchError> {
    if executables.is_empty() {
      return Ok(());
    }
    match super::native_only_backend().await? {
      NativeOnly::NeedsNativeDatabase => Ok(()),
      NativeOnly::Available(database) => {
        super::super::native_database::process_executables::record(
          &database,
          super::super::native_database::NativeCancellation::new(),
          executables,
        )
        .await
        .map_err(DispatchError::from)
      }
    }
  }

  /// Delete the names no longer in the Process Stats family.
  pub async fn delete_unarchived() -> Result<(), DispatchError> {
    match super::native_only_backend().await? {
      NativeOnly::NeedsNativeDatabase => Ok(()),
      NativeOnly::Available(database) => {
        super::super::native_database::process_executables::delete_unarchived(
          &database,
          super::super::native_database::NativeCancellation::new(),
        )
        .await
        .map_err(DispatchError::from)
      }
    }
  }

  pub async fn select_all() -> Result<NativeOnly<Vec<ProcessExecutable>>, DispatchError> {
    match super::native_only_backend().await? {
      NativeOnly::NeedsNativeDatabase => Ok(NativeOnly::NeedsNativeDatabase),
      NativeOnly::Available(database) => {
        super::super::native_database::process_executables::select_all(
          &database,
          super::super::native_database::NativeCancellation::new(),
        )
        .await
        .map(NativeOnly::Available)
        .map_err(DispatchError::from)
      }
    }
  }
}

/// The reads behind an Archive Export (#3314), native-only because the export
/// arrives with v2.0.0, which has no SQLite archive (ADR 0025). While SQLite
/// answers, both reads answer
/// [`NativeOnly::NeedsNativeDatabase`].
pub(crate) mod archive_export {
  use std::sync::atomic::{AtomicU64, Ordering};

  use super::*;
  use crate::archive_export::{ArchiveExportKind, ArchiveExportRow, RecordedStamps};

  static REPLACED: AtomicU64 = AtomicU64::new(0);

  /// Counts the restores of this process. Reads between two equal answers come from
  /// one history.
  pub(crate) fn times_replaced() -> u64 {
    REPLACED.load(Ordering::SeqCst)
  }

  /// Only while no consumer can read, so that none reads the new history first.
  pub(super) fn count_replacement() {
    REPLACED.fetch_add(1, Ordering::SeqCst);
  }

  pub(crate) async fn recorded_stamps(
    kind: ArchiveExportKind,
    start: String,
    end: String,
  ) -> Result<NativeOnly<Option<RecordedStamps>>, DispatchError> {
    match super::native_only_backend().await? {
      NativeOnly::NeedsNativeDatabase => Ok(NativeOnly::NeedsNativeDatabase),
      NativeOnly::Available(database) => {
        super::super::native_database::archive_export::recorded_stamps(
          &database,
          super::super::native_database::NativeCancellation::new(),
          kind,
          start,
          end,
        )
        .await
        .map(NativeOnly::Available)
        .map_err(DispatchError::from)
      }
    }
  }

  pub(crate) async fn select_rows(
    kind: ArchiveExportKind,
    from: String,
    to: String,
  ) -> Result<NativeOnly<Vec<ArchiveExportRow>>, DispatchError> {
    match super::native_only_backend().await? {
      NativeOnly::NeedsNativeDatabase => Ok(NativeOnly::NeedsNativeDatabase),
      NativeOnly::Available(database) => {
        super::super::native_database::archive_export::select_rows(
          &database,
          super::super::native_database::NativeCancellation::new(),
          kind,
          from,
          to,
        )
        .await
        .map(NativeOnly::Available)
        .map_err(DispatchError::from)
      }
    }
  }
}

/// Backup and restore of the whole native database (#3314). There is none to back
/// up while SQLite answers.
pub(crate) mod backup {
  use std::path::PathBuf;

  use super::super::native_database::backup::{self, Origin, Snapshot, StagedRestore};
  use super::{DispatchError, NativeOnly, boundary, native_only_backend};
  use crate::backup::BackupLabel;

  pub(crate) async fn snapshot(
    label: BackupLabel,
  ) -> Result<NativeOnly<Snapshot>, DispatchError> {
    Ok(match native_only_backend().await? {
      NativeOnly::NeedsNativeDatabase => NativeOnly::NeedsNativeDatabase,
      NativeOnly::Available(database) => {
        NativeOnly::Available(backup::snapshot(&database, label).await?)
      }
    })
  }

  /// The path of the live database and what it records about its origin.
  pub(crate) async fn live_origin() -> Result<NativeOnly<(PathBuf, Origin)>, DispatchError>
  {
    Ok(match native_only_backend().await? {
      NativeOnly::NeedsNativeDatabase => NativeOnly::NeedsNativeDatabase,
      NativeOnly::Available(database) => NativeOnly::Available((
        boundary::native_path().to_owned(),
        backup::origin(&database).await?,
      )),
    })
  }

  /// Replace the live database and return where the replaced one is kept.
  pub(crate) async fn exchange(
    staged: StagedRestore,
    label: BackupLabel,
  ) -> Result<PathBuf, DispatchError> {
    boundary::exchange_native(move |live| backup::exchange(staged, live, &label)).await
  }
}

/// The use of apps and their processes over a period (#3312), derived on read
/// from the Process Stats and per-process GPU families and native-only for the
/// reason the GPU family is (ADR 0030). While SQLite answers,
/// both reads answer [`NativeOnly::NeedsNativeDatabase`].
pub(crate) mod process_usage {
  use super::*;
  use crate::process_usage::UsageTotals;

  pub(crate) async fn select_app_totals(
    from: String,
    to: String,
  ) -> Result<NativeOnly<Vec<(String, UsageTotals)>>, DispatchError> {
    match super::native_only_backend().await? {
      NativeOnly::NeedsNativeDatabase => Ok(NativeOnly::NeedsNativeDatabase),
      NativeOnly::Available(database) => {
        super::super::native_database::process_usage::select_app_totals(
          &database,
          super::super::native_database::NativeCancellation::new(),
          from,
          to,
        )
        .await
        .map(NativeOnly::Available)
        .map_err(DispatchError::from)
      }
    }
  }

  pub(crate) async fn select_process_totals(
    process_name: String,
    from: String,
    to: String,
  ) -> Result<NativeOnly<Vec<(i64, UsageTotals)>>, DispatchError> {
    match super::native_only_backend().await? {
      NativeOnly::NeedsNativeDatabase => Ok(NativeOnly::NeedsNativeDatabase),
      NativeOnly::Available(database) => {
        super::super::native_database::process_usage::select_process_totals(
          &database,
          super::super::native_database::NativeCancellation::new(),
          process_name,
          from,
          to,
        )
        .await
        .map(NativeOnly::Available)
        .map_err(DispatchError::from)
      }
    }
  }
}

/// Workload Periods (#3162), derived on read from the Process Stats and
/// per-process GPU families and native-only for the reason the GPU family is
/// (ADR 0030): `super::native_database::workload_period` is its only engine.
/// While SQLite answers, the read
/// answers [`NativeOnly::NeedsNativeDatabase`].
pub mod workload_period {
  use super::*;
  use crate::workload_period::WorkloadPeriods;

  pub async fn select_workload_periods(
    start: String,
    end: String,
    logical_processors: usize,
  ) -> Result<NativeOnly<WorkloadPeriods>, DispatchError> {
    match super::native_only_backend().await? {
      NativeOnly::NeedsNativeDatabase => Ok(NativeOnly::NeedsNativeDatabase),
      NativeOnly::Available(database) => {
        super::super::native_database::workload_period::select_workload_periods(
          &database,
          super::super::native_database::NativeCancellation::new(),
          start,
          end,
          logical_processors,
        )
        .await
        .map(NativeOnly::Available)
        .map_err(DispatchError::from)
      }
    }
  }
}

/// Volume capacity history (#2948), native-only (ADR 0030):
/// `super::native_database::volume_capacity` is its only engine. While SQLite
/// answers, writes and cleanup are
/// no-ops; SQLite is never touched.
pub mod volume_capacity {
  use super::*;
  use crate::archive_data::VolumeCapacitySampleRow;

  /// Whether the native database answers this family right now. The worker
  /// asks before each pass, so it reads no volume while there is nowhere to
  /// store the sample.
  pub async fn available() -> Result<bool, DispatchError> {
    Ok(matches!(
      super::native_only_backend().await?,
      NativeOnly::Available(_)
    ))
  }

  pub async fn record_samples(
    rows: Vec<VolumeCapacitySampleRow>,
    sampled_at: DateTime<Utc>,
    date: NaiveDate,
  ) -> Result<(), DispatchError> {
    if rows.is_empty() {
      return Ok(());
    }
    match super::native_only_backend().await? {
      NativeOnly::NeedsNativeDatabase => Ok(()),
      NativeOnly::Available(database) => {
        super::super::native_database::volume_capacity::record_samples(
          &database,
          super::super::native_database::NativeCancellation::new(),
          rows,
          sampled_at,
          date,
        )
        .await
        .map_err(DispatchError::from)
      }
    }
  }

  pub async fn delete_old_data(record_retention_days: u32) -> Result<(), DispatchError> {
    match super::native_only_backend().await? {
      NativeOnly::NeedsNativeDatabase => Ok(()),
      NativeOnly::Available(database) => {
        super::super::native_database::volume_capacity::delete_old_data(
          &database,
          super::super::native_database::NativeCancellation::new(),
          record_retention_days,
        )
        .await
        .map(|_deleted| ())
        .map_err(DispatchError::from)
      }
    }
  }

  /// Storage Insight's capacity history over `range`, or
  /// [`NativeOnly::NeedsNativeDatabase`] while SQLite answers.
  pub async fn history(
    range: crate::volume_capacity::VolumeCapacityHistoryRange,
    trend_since: NaiveDate,
  ) -> Result<NativeOnly<crate::volume_capacity::VolumeCapacityHistory>, DispatchError>
  {
    match super::native_only_backend().await? {
      NativeOnly::NeedsNativeDatabase => Ok(NativeOnly::NeedsNativeDatabase),
      NativeOnly::Available(database) => {
        use super::super::native_database::{NativeCancellation, volume_capacity};
        use crate::volume_capacity::{VolumeCapacityHistory, VolumeCapacityHistoryRange};
        let read = async {
          let trend_records = volume_capacity::records_since(
            &database,
            NativeCancellation::new(),
            trend_since,
          )
          .await?;
          Ok::<_, super::super::native_database::NativeDatabaseError>(match range {
            VolumeCapacityHistoryRange::SamplesSince(since) => {
              VolumeCapacityHistory::Samples {
                volumes: volume_capacity::samples_since(
                  &database,
                  NativeCancellation::new(),
                  since,
                )
                .await?,
                trend_records,
              }
            }
            VolumeCapacityHistoryRange::RecordsSince(since) => {
              VolumeCapacityHistory::Records {
                volumes: volume_capacity::records_since(
                  &database,
                  NativeCancellation::new(),
                  since,
                )
                .await?,
                trend_records,
              }
            }
          })
        };
        read
          .await
          .map(NativeOnly::Available)
          .map_err(DispatchError::from)
      }
    }
  }
}

/// The native-only per-band power and fan projections (#2543 slice 3). A new
/// day's rows are written by [`cooling_rollup::persist_day_rollup`] with the
/// rest of the day; this family reads them, writes the backfill of days the
/// other projections already hold, gives that backfill its cursor and
/// evidence, and expires the rows. While SQLite answers every read is
/// [`NativeOnly::NeedsNativeDatabase`] and every write does nothing.
pub mod cooling_band_power_fan_daily_summary {
  use super::*;
  use crate::cooling_band_power_fan_rollup::BandPowerFanDaySummary;

  /// The latest completed archive minute the fold can file a per-band row
  /// from, strictly before `before`: the backfill's evidence.
  pub async fn max_classifiable_archive_timestamp_before(
    before: &DateTime<Utc>,
  ) -> Result<NativeOnly<Option<DateTime<Utc>>>, DispatchError> {
    match super::native_only_backend().await? {
      NativeOnly::NeedsNativeDatabase => Ok(NativeOnly::NeedsNativeDatabase),
      NativeOnly::Available(database) => {
        super::super::native_database::cooling_band_power_fan_daily_summary::max_classifiable_archive_timestamp_before(
          &database,
          super::super::native_database::NativeCancellation::new(),
          before,
        )
        .await
        .map(NativeOnly::Available)
        .map_err(DispatchError::from)
      }
    }
  }

  /// Write one backfilled day's rows, and nothing else.
  pub async fn persist_day(
    summary: &BandPowerFanDaySummary,
  ) -> Result<NativeOnly<()>, DispatchError> {
    match super::native_only_backend().await? {
      NativeOnly::NeedsNativeDatabase => Ok(NativeOnly::NeedsNativeDatabase),
      NativeOnly::Available(database) => {
        super::super::native_database::cooling_band_power_fan_daily_summary::persist_day(
          &database,
          super::super::native_database::NativeCancellation::new(),
          summary.clone(),
        )
        .await
        .map(NativeOnly::Available)
        .map_err(DispatchError::from)
      }
    }
  }

  /// The latest day the projection holds a row for.
  pub async fn max_summarized_date()
  -> Result<NativeOnly<Option<NaiveDate>>, DispatchError> {
    match super::native_only_backend().await? {
      NativeOnly::NeedsNativeDatabase => Ok(NativeOnly::NeedsNativeDatabase),
      NativeOnly::Available(database) => {
        super::super::native_database::cooling_band_power_fan_daily_summary::max_summarized_date(
          &database,
          super::super::native_database::NativeCancellation::new(),
        )
        .await
        .map(NativeOnly::Available)
        .map_err(DispatchError::from)
      }
    }
  }

  /// Every row of both tables.
  pub async fn select_all() -> Result<NativeOnly<BandPowerFanDaySummary>, DispatchError> {
    match super::native_only_backend().await? {
      NativeOnly::NeedsNativeDatabase => Ok(NativeOnly::NeedsNativeDatabase),
      NativeOnly::Available(database) => {
        super::super::native_database::cooling_band_power_fan_daily_summary::select_all(
          &database,
          super::super::native_database::NativeCancellation::new(),
        )
        .await
        .map(NativeOnly::Available)
        .map_err(DispatchError::from)
      }
    }
  }

  /// Delete rows older than `retention_days`; nothing to do while SQLite
  /// answers.
  pub async fn delete_old_data(retention_days: u32) -> Result<(), DispatchError> {
    match super::native_only_backend().await? {
      NativeOnly::NeedsNativeDatabase => Ok(()),
      NativeOnly::Available(database) => {
        super::super::native_database::cooling_band_power_fan_daily_summary::delete_old_data(
          &database,
          super::super::native_database::NativeCancellation::new(),
          retention_days,
        )
        .await
        .map_err(DispatchError::from)
      }
    }
  }
}

/// The parts this PC last reported, native-only (ADR 0030):
/// `super::native_database::detected_hardware` is its only engine.
pub mod detected_hardware {
  use super::*;
  use crate::detected_hardware::{DetectedChange, ReportedPart};
  use chrono::NaiveDateTime;

  pub async fn observe(
    parts: Vec<ReportedPart>,
    now: NaiveDateTime,
  ) -> Result<NativeOnly<()>, DispatchError> {
    match super::native_only_backend().await? {
      NativeOnly::NeedsNativeDatabase => Ok(NativeOnly::NeedsNativeDatabase),
      NativeOnly::Available(database) => {
        super::super::native_database::detected_hardware::observe(
          &database,
          super::super::native_database::NativeCancellation::new(),
          parts,
          now,
        )
        .await
        .map(NativeOnly::Available)
        .map_err(DispatchError::from)
      }
    }
  }

  pub async fn list() -> Result<NativeOnly<Vec<DetectedChange>>, DispatchError> {
    match super::native_only_backend().await? {
      NativeOnly::NeedsNativeDatabase => Ok(NativeOnly::NeedsNativeDatabase),
      NativeOnly::Available(database) => {
        super::super::native_database::detected_hardware::list(
          &database,
          super::super::native_database::NativeCancellation::new(),
        )
        .await
        .map(NativeOnly::Available)
        .map_err(DispatchError::from)
      }
    }
  }

  pub async fn dismiss(moment: NaiveDateTime) -> Result<NativeOnly<()>, DispatchError> {
    match super::native_only_backend().await? {
      NativeOnly::NeedsNativeDatabase => Ok(NativeOnly::NeedsNativeDatabase),
      NativeOnly::Available(database) => {
        super::super::native_database::detected_hardware::dismiss(
          &database,
          super::super::native_database::NativeCancellation::new(),
          moment,
        )
        .await
        .map(NativeOnly::Available)
        .map_err(DispatchError::from)
      }
    }
  }
}

/// Hardware Change records (#2543), native-only (ADR 0030):
/// `super::native_database::hardware_change` is its only engine. While SQLite
/// answers, every call answers
/// [`NativeOnly::NeedsNativeDatabase`]; SQLite is never touched.
///
/// The rules live in [`crate::hardware_change`].
pub mod hardware_change {
  use super::*;
  use crate::hardware_change::{HardwareChange, HardwareChangeWrite};

  pub async fn list() -> Result<NativeOnly<Vec<HardwareChange>>, DispatchError> {
    match super::native_only_backend().await? {
      NativeOnly::NeedsNativeDatabase => Ok(NativeOnly::NeedsNativeDatabase),
      NativeOnly::Available(database) => {
        super::super::native_database::hardware_change::list(
          &database,
          super::super::native_database::NativeCancellation::new(),
        )
        .await
        .map(NativeOnly::Available)
        .map_err(DispatchError::from)
      }
    }
  }

  pub async fn record(
    change: HardwareChange,
  ) -> Result<NativeOnly<HardwareChangeWrite>, DispatchError> {
    match super::native_only_backend().await? {
      NativeOnly::NeedsNativeDatabase => Ok(NativeOnly::NeedsNativeDatabase),
      NativeOnly::Available(database) => {
        super::super::native_database::hardware_change::record(
          &database,
          super::super::native_database::NativeCancellation::new(),
          change,
        )
        .await
        .map(NativeOnly::Available)
        .map_err(DispatchError::from)
      }
    }
  }

  pub async fn update(
    original_date: NaiveDate,
    change: HardwareChange,
  ) -> Result<NativeOnly<HardwareChangeWrite>, DispatchError> {
    match super::native_only_backend().await? {
      NativeOnly::NeedsNativeDatabase => Ok(NativeOnly::NeedsNativeDatabase),
      NativeOnly::Available(database) => {
        super::super::native_database::hardware_change::update(
          &database,
          super::super::native_database::NativeCancellation::new(),
          original_date,
          change,
        )
        .await
        .map(NativeOnly::Available)
        .map_err(DispatchError::from)
      }
    }
  }

  pub async fn delete(
    date: NaiveDate,
  ) -> Result<NativeOnly<HardwareChangeWrite>, DispatchError> {
    match super::native_only_backend().await? {
      NativeOnly::NeedsNativeDatabase => Ok(NativeOnly::NeedsNativeDatabase),
      NativeOnly::Available(database) => {
        super::super::native_database::hardware_change::delete(
          &database,
          super::super::native_database::NativeCancellation::new(),
          date,
        )
        .await
        .map(NativeOnly::Available)
        .map_err(DispatchError::from)
      }
    }
  }
}

/// The Process Stats family.
pub mod process_stats {
  use super::*;

  pub async fn insert(
    processes: Vec<ProcessStatData>,
    timestamp: DateTime<Utc>,
  ) -> Result<(), DispatchError> {
    let database = super::boundary::native().await?;
    super::super::native_database::process_stats::insert(
      &database,
      super::super::native_database::NativeCancellation::new(),
      processes,
      timestamp,
    )
    .await
    .map_err(DispatchError::from)
  }

  pub async fn delete_old_data(retention_days: u32) -> Result<(), DispatchError> {
    let database = super::boundary::native().await?;
    super::super::native_database::process_stats::delete_old_data(
      &database,
      super::super::native_database::NativeCancellation::new(),
      retention_days,
    )
    .await
    .map(|_deleted| ())
    .map_err(DispatchError::from)
  }

  pub async fn select_process_stats(
    start: &str,
    end: &str,
    order_by_cpu_desc: bool,
  ) -> Result<Vec<ProcessStatRecord>, DispatchError> {
    let database = super::boundary::native().await?;
    super::super::native_database::process_stats::select_process_stats(
      &database,
      super::super::native_database::NativeCancellation::new(),
      start.to_owned(),
      end.to_owned(),
      order_by_cpu_desc,
    )
    .await
    .map_err(DispatchError::from)
  }
}

/// The `DATA_ARCHIVE` family.
pub mod data_archive {
  use super::*;

  pub async fn insert(
    row: HardwareArchiveRow,
    timestamp: DateTime<Utc>,
  ) -> Result<(), DispatchError> {
    let database = super::boundary::native().await?;
    super::super::native_database::data_archive::insert(
      &database,
      super::super::native_database::NativeCancellation::new(),
      row,
      timestamp,
    )
    .await
    .map_err(DispatchError::from)
  }

  /// `kept` outlives the Retention Period.
  pub async fn delete_old_data(
    retention_days: u32,
    kept: &[(DateTime<Utc>, DateTime<Utc>)],
  ) -> Result<(), DispatchError> {
    let database = super::boundary::native().await?;
    super::super::native_database::data_archive::delete_old_data(
      &database,
      super::super::native_database::NativeCancellation::new(),
      retention_days,
      kept,
    )
    .await
    .map(|_deleted| ())
    .map_err(DispatchError::from)
  }

  pub async fn select_data_archive_series(
    column: DataArchiveColumn,
    start: &DateTime<Utc>,
    end: &DateTime<Utc>,
    bucket_width_ms: i64,
    bucket_timestamp: ArchiveBucketTimestamp,
  ) -> Result<Vec<ArchiveSeriesPoint>, DispatchError> {
    let database = super::boundary::native().await?;
    let window = super::super::native_database::NativeSeriesWindow {
      start,
      end,
      bucket_width_ms,
      bucket_timestamp,
    };
    super::super::native_database::data_archive::select_data_archive_series(
      &database,
      super::super::native_database::NativeCancellation::new(),
      column,
      window,
    )
    .await
    .map_err(DispatchError::from)
  }
}

/// The `GPU_DATA_ARCHIVE` family.
pub mod gpu_archive {
  use super::*;

  pub async fn insert(
    data: GpuData,
    timestamp: DateTime<Utc>,
  ) -> Result<(), DispatchError> {
    let database = super::boundary::native().await?;
    super::super::native_database::gpu_archive::insert(
      &database,
      super::super::native_database::NativeCancellation::new(),
      data,
      timestamp,
    )
    .await
    .map_err(DispatchError::from)
  }

  pub async fn delete_old_data(retention_days: u32) -> Result<(), DispatchError> {
    let database = super::boundary::native().await?;
    super::super::native_database::gpu_archive::delete_old_data(
      &database,
      super::super::native_database::NativeCancellation::new(),
      retention_days,
    )
    .await
    .map(|_deleted| ())
    .map_err(DispatchError::from)
  }

  pub async fn rename_gpu_name(from: &str, to: &str) -> Result<u64, DispatchError> {
    let database = super::boundary::native().await?;
    super::super::native_database::gpu_archive::rename_gpu_name(
      &database,
      super::super::native_database::NativeCancellation::new(),
      from,
      to,
    )
    .await
    .map_err(DispatchError::from)
  }

  pub async fn select_gpu_archive_series(
    column: GpuArchiveColumn,
    gpu_name: &str,
    start: &DateTime<Utc>,
    end: &DateTime<Utc>,
    bucket_width_ms: i64,
    bucket_timestamp: ArchiveBucketTimestamp,
  ) -> Result<Vec<ArchiveSeriesPoint>, DispatchError> {
    let database = super::boundary::native().await?;
    let window = super::super::native_database::NativeSeriesWindow {
      start,
      end,
      bucket_width_ms,
      bucket_timestamp,
    };
    super::super::native_database::gpu_archive::select_gpu_archive_series(
      &database,
      super::super::native_database::NativeCancellation::new(),
      column,
      gpu_name,
      window,
    )
    .await
    .map_err(DispatchError::from)
  }

  pub async fn select_gpu_names() -> Result<Vec<String>, DispatchError> {
    let database = super::boundary::native().await?;
    super::super::native_database::gpu_archive::select_gpu_names(
      &database,
      super::super::native_database::NativeCancellation::new(),
    )
    .await
    .map_err(DispatchError::from)
  }
}

/// The `AMBIENT_ARCHIVE` family.
pub mod ambient_archive {
  use super::*;

  pub async fn insert(
    rows: Vec<AmbientData>,
    timestamp: DateTime<Utc>,
  ) -> Result<(), DispatchError> {
    let database = super::boundary::native().await?;
    super::super::native_database::ambient_archive::insert(
      &database,
      super::super::native_database::NativeCancellation::new(),
      rows,
      timestamp,
    )
    .await
    .map_err(DispatchError::from)
  }

  /// `kept` outlives the Retention Period.
  pub async fn delete_old_data(
    retention_days: u32,
    kept: &[(DateTime<Utc>, DateTime<Utc>)],
  ) -> Result<(), DispatchError> {
    let database = super::boundary::native().await?;
    super::super::native_database::ambient_archive::delete_old_data(
      &database,
      super::super::native_database::NativeCancellation::new(),
      retention_days,
      kept,
    )
    .await
    .map(|_deleted| ())
    .map_err(DispatchError::from)
  }

  pub async fn select_ambient_archive_series(
    start: &DateTime<Utc>,
    end: &DateTime<Utc>,
    bucket_width_ms: i64,
    bucket_timestamp: ArchiveBucketTimestamp,
  ) -> Result<AmbientArchiveSeries, DispatchError> {
    let database = super::boundary::native().await?;
    super::super::native_database::ambient_archive::select_ambient_archive_series(
      &database,
      super::super::native_database::NativeCancellation::new(),
      start,
      end,
      bucket_width_ms,
      bucket_timestamp,
    )
    .await
    .map_err(DispatchError::from)
  }
}

/// The `FAN_ARCHIVE` family.
pub mod fan_archive {
  use super::*;

  pub async fn insert(
    rows: Vec<FanArchiveRow>,
    timestamp: DateTime<Utc>,
  ) -> Result<(), DispatchError> {
    let database = super::boundary::native().await?;
    super::super::native_database::fan_archive::insert(
      &database,
      super::super::native_database::NativeCancellation::new(),
      rows,
      timestamp,
    )
    .await
    .map_err(DispatchError::from)
  }

  /// `kept` outlives the Retention Period.
  pub async fn delete_old_data(
    retention_days: u32,
    kept: &[(DateTime<Utc>, DateTime<Utc>)],
  ) -> Result<(), DispatchError> {
    let database = super::boundary::native().await?;
    super::super::native_database::fan_archive::delete_old_data(
      &database,
      super::super::native_database::NativeCancellation::new(),
      retention_days,
      kept,
    )
    .await
    .map(|_deleted| ())
    .map_err(DispatchError::from)
  }

  pub async fn select_fan_archive_series(
    start: &DateTime<Utc>,
    end: &DateTime<Utc>,
    bucket_width_ms: i64,
    bucket_timestamp: ArchiveBucketTimestamp,
  ) -> Result<Vec<FanArchiveSeries>, DispatchError> {
    let database = super::boundary::native().await?;
    super::super::native_database::fan_archive::select_fan_archive_series(
      &database,
      super::super::native_database::NativeCancellation::new(),
      start,
      end,
      bucket_width_ms,
      bucket_timestamp,
    )
    .await
    .map_err(DispatchError::from)
  }

  /// The daily rollup's own per-day range read (#2022).
  pub async fn select_fan_minutes_for_range(
    start: &DateTime<Utc>,
    end: &DateTime<Utc>,
  ) -> Result<Vec<FanArchiveMinuteSample>, DispatchError> {
    let database = super::boundary::native().await?;
    super::super::native_database::fan_archive::select_fan_minutes_for_range(
      &database,
      super::super::native_database::NativeCancellation::new(),
      start,
      end,
    )
    .await
    .map_err(DispatchError::from)
  }

  pub async fn has_any_reading() -> Result<bool, DispatchError> {
    let database = super::boundary::native().await?;
    super::super::native_database::fan_archive::has_any_reading(
      &database,
      super::super::native_database::NativeCancellation::new(),
    )
    .await
    .map_err(DispatchError::from)
  }

  pub async fn max_fan_archive_timestamp_before(
    before: &DateTime<Utc>,
  ) -> Result<Option<DateTime<Utc>>, DispatchError> {
    let database = super::boundary::native().await?;
    super::super::native_database::fan_archive::max_fan_archive_timestamp_before(
      &database,
      super::super::native_database::NativeCancellation::new(),
      before,
    )
    .await
    .map_err(DispatchError::from)
  }
}

/// The `cooling_daily_summary` family.
pub mod cooling_daily_summary {
  use super::*;

  pub async fn select_archive_minutes_for_range(
    start: &DateTime<Utc>,
    end: &DateTime<Utc>,
  ) -> Result<Vec<ArchiveMinuteSample>, DispatchError> {
    let database = super::boundary::native().await?;
    super::super::native_database::cooling_daily_summary::select_archive_minutes_for_range(
          &database,
          super::super::native_database::NativeCancellation::new(),
          start,
          end,
        )
        .await
        .map_err(DispatchError::from)
  }

  pub async fn max_summarized_date() -> Result<Option<NaiveDate>, DispatchError> {
    let database = super::boundary::native().await?;
    super::super::native_database::cooling_daily_summary::max_summarized_date(
      &database,
      super::super::native_database::NativeCancellation::new(),
    )
    .await
    .map_err(DispatchError::from)
  }

  pub async fn max_pairable_summarized_date() -> Result<Option<NaiveDate>, DispatchError>
  {
    let database = super::boundary::native().await?;
    super::super::native_database::cooling_daily_summary::max_pairable_summarized_date(
      &database,
      super::super::native_database::NativeCancellation::new(),
    )
    .await
    .map_err(DispatchError::from)
  }

  pub async fn max_powered_summarized_date() -> Result<Option<NaiveDate>, DispatchError> {
    let database = super::boundary::native().await?;
    super::super::native_database::cooling_daily_summary::max_powered_summarized_date(
      &database,
      super::super::native_database::NativeCancellation::new(),
    )
    .await
    .map_err(DispatchError::from)
  }

  pub async fn earliest_archived_timestamp()
  -> Result<Option<DateTime<Utc>>, DispatchError> {
    let database = super::boundary::native().await?;
    super::super::native_database::cooling_daily_summary::earliest_archived_timestamp(
      &database,
      super::super::native_database::NativeCancellation::new(),
    )
    .await
    .map_err(DispatchError::from)
  }

  pub async fn max_powered_archive_timestamp_before(
    before: &DateTime<Utc>,
  ) -> Result<Option<DateTime<Utc>>, DispatchError> {
    let database = super::boundary::native().await?;
    super::super::native_database::cooling_daily_summary::max_powered_archive_timestamp_before(
          &database,
          super::super::native_database::NativeCancellation::new(),
          before,
        )
        .await
        .map_err(DispatchError::from)
  }

  pub async fn select_daily_idle_samples() -> Result<Vec<DailyIdleSample>, DispatchError>
  {
    let database = super::boundary::native().await?;
    super::super::native_database::cooling_daily_summary::select_daily_idle_samples(
      &database,
      super::super::native_database::NativeCancellation::new(),
    )
    .await
    .map_err(DispatchError::from)
  }

  pub async fn select_all_daily_cooling_summaries()
  -> Result<Vec<DailyCoolingSummary>, DispatchError> {
    let database = super::boundary::native().await?;
    super::super::native_database::cooling_daily_summary::select_all_daily_cooling_summaries(
          &database,
          super::super::native_database::NativeCancellation::new(),
        )
        .await
        .map_err(DispatchError::from)
  }

  pub async fn delete_old_data(
    retention_days: u32,
    preserved_windows: &[(NaiveDate, NaiveDate)],
  ) -> Result<(), DispatchError> {
    let database = super::boundary::native().await?;
    super::super::native_database::cooling_daily_summary::delete_old_data(
      &database,
      super::super::native_database::NativeCancellation::new(),
      retention_days,
      preserved_windows,
    )
    .await
    .map_err(DispatchError::from)
  }
}

/// The `cooling_hourly_summary` family.
pub mod cooling_hourly_summary {
  use super::*;

  pub async fn select_hours_in_date_range(
    start_date: NaiveDate,
    end_date: NaiveDate,
  ) -> Result<Vec<HourlyCoolingSummary>, DispatchError> {
    let database = super::boundary::native().await?;
    super::super::native_database::cooling_hourly_summary::select_hours_in_date_range(
      &database,
      super::super::native_database::NativeCancellation::new(),
      start_date,
      end_date,
    )
    .await
    .map_err(DispatchError::from)
  }

  pub async fn max_summarized_date() -> Result<Option<NaiveDate>, DispatchError> {
    let database = super::boundary::native().await?;
    super::super::native_database::cooling_hourly_summary::max_summarized_date(
      &database,
      super::super::native_database::NativeCancellation::new(),
    )
    .await
    .map_err(DispatchError::from)
  }

  pub async fn delete_old_data(
    retention_days: u32,
    preserved_windows: &[(NaiveDate, NaiveDate)],
  ) -> Result<(), DispatchError> {
    let database = super::boundary::native().await?;
    super::super::native_database::cooling_hourly_summary::delete_old_data(
      &database,
      super::super::native_database::NativeCancellation::new(),
      retention_days,
      preserved_windows,
    )
    .await
    .map_err(DispatchError::from)
  }
}

/// The `cooling_fan_daily_summary` family.
pub mod cooling_fan_daily_summary {
  use super::*;

  pub async fn max_summarized_date() -> Result<Option<NaiveDate>, DispatchError> {
    let database = super::boundary::native().await?;
    super::super::native_database::cooling_fan_daily_summary::max_summarized_date(
      &database,
      super::super::native_database::NativeCancellation::new(),
    )
    .await
    .map_err(DispatchError::from)
  }

  pub async fn select_all_fan_daily_summaries()
  -> Result<Vec<FanDailySummary>, DispatchError> {
    let database = super::boundary::native().await?;
    super::super::native_database::cooling_fan_daily_summary::select_all_fan_daily_summaries(
          &database,
          super::super::native_database::NativeCancellation::new(),
        )
        .await
        .map_err(DispatchError::from)
  }

  pub async fn delete_old_data(retention_days: u32) -> Result<(), DispatchError> {
    let database = super::boundary::native().await?;
    super::super::native_database::cooling_fan_daily_summary::delete_old_data(
      &database,
      super::super::native_database::NativeCancellation::new(),
      retention_days,
    )
    .await
    .map_err(DispatchError::from)
  }
}

/// The `cooling_thermal_delta_daily_summary` family.
pub mod cooling_thermal_delta_daily_summary {
  use super::*;

  pub async fn select_thermal_delta_minutes_for_range(
    start: &DateTime<Utc>,
    end: &DateTime<Utc>,
  ) -> Result<Vec<ThermalDeltaMinuteSample>, DispatchError> {
    let database = super::boundary::native().await?;
    super::super::native_database::cooling_thermal_delta_daily_summary::select_thermal_delta_minutes_for_range(
          &database,
          super::super::native_database::NativeCancellation::new(),
          start,
          end,
        )
        .await
        .map_err(DispatchError::from)
  }

  pub async fn max_summarized_date() -> Result<Option<NaiveDate>, DispatchError> {
    let database = super::boundary::native().await?;
    super::super::native_database::cooling_thermal_delta_daily_summary::max_summarized_date(
          &database,
          super::super::native_database::NativeCancellation::new(),
        )
        .await
        .map_err(DispatchError::from)
  }

  pub async fn max_pairable_ambient_archive_timestamp_before(
    before: &DateTime<Utc>,
  ) -> Result<Option<DateTime<Utc>>, DispatchError> {
    let database = super::boundary::native().await?;
    super::super::native_database::cooling_thermal_delta_daily_summary::max_pairable_ambient_archive_timestamp_before(
          &database,
          super::super::native_database::NativeCancellation::new(),
          before,
        )
        .await
        .map_err(DispatchError::from)
  }

  pub async fn select_all_thermal_delta_daily_summaries()
  -> Result<Vec<ThermalDeltaDailySummary>, DispatchError> {
    let database = super::boundary::native().await?;
    super::super::native_database::cooling_thermal_delta_daily_summary::select_all_thermal_delta_daily_summaries(
          &database,
          super::super::native_database::NativeCancellation::new(),
        )
        .await
        .map_err(DispatchError::from)
  }

  pub async fn delete_old_data(
    retention_days: u32,
    preserved_windows: &[(NaiveDate, NaiveDate)],
  ) -> Result<(), DispatchError> {
    let database = super::boundary::native().await?;
    super::super::native_database::cooling_thermal_delta_daily_summary::delete_old_data(
      &database,
      super::super::native_database::NativeCancellation::new(),
      retention_days,
      preserved_windows,
    )
    .await
    .map_err(DispatchError::from)
  }
}

/// The `cooling_covariate_daily_summary` family.
pub mod cooling_covariate_daily_summary {
  use super::*;

  pub async fn max_summarized_date() -> Result<Option<NaiveDate>, DispatchError> {
    let database = super::boundary::native().await?;
    super::super::native_database::cooling_covariate_daily_summary::max_summarized_date(
      &database,
      super::super::native_database::NativeCancellation::new(),
    )
    .await
    .map_err(DispatchError::from)
  }

  pub async fn max_classifiable_pairable_ambient_archive_timestamp_before(
    before: &DateTime<Utc>,
  ) -> Result<Option<DateTime<Utc>>, DispatchError> {
    let database = super::boundary::native().await?;
    super::super::native_database::cooling_covariate_daily_summary::max_classifiable_pairable_ambient_archive_timestamp_before(
          &database,
          super::super::native_database::NativeCancellation::new(),
          before,
        )
        .await
        .map_err(DispatchError::from)
  }

  pub async fn select_all_covariate_daily_summaries()
  -> Result<Vec<CovariateDailySummary>, DispatchError> {
    let database = super::boundary::native().await?;
    super::super::native_database::cooling_covariate_daily_summary::select_all_covariate_daily_summaries(
          &database,
          super::super::native_database::NativeCancellation::new(),
        )
        .await
        .map_err(DispatchError::from)
  }

  pub async fn select_all_fan_covariate_daily_summaries()
  -> Result<Vec<FanCovariateDailySummary>, DispatchError> {
    let database = super::boundary::native().await?;
    super::super::native_database::cooling_covariate_daily_summary::select_all_fan_covariate_daily_summaries(
          &database,
          super::super::native_database::NativeCancellation::new(),
        )
        .await
        .map_err(DispatchError::from)
  }

  pub async fn delete_old_data(
    retention_days: u32,
    preserved_windows: &[(NaiveDate, NaiveDate)],
  ) -> Result<(), DispatchError> {
    let database = super::boundary::native().await?;
    super::super::native_database::cooling_covariate_daily_summary::delete_old_data(
      &database,
      super::super::native_database::NativeCancellation::new(),
      retention_days,
      preserved_windows,
    )
    .await
    .map_err(DispatchError::from)
  }
}

/// The single pinned row of `cooling_baseline`.
pub mod cooling_baseline {
  use super::*;

  pub async fn select_established_baseline()
  -> Result<Option<EstablishedBaseline>, DispatchError> {
    let database = super::boundary::native().await?;
    super::super::native_database::cooling_baseline::select_established_baseline(
      &database,
      super::super::native_database::NativeCancellation::new(),
    )
    .await
    .map_err(DispatchError::from)
  }

  pub async fn insert_established_baseline(
    baseline: &EstablishedBaseline,
  ) -> Result<(), DispatchError> {
    let database = super::boundary::native().await?;
    super::super::native_database::cooling_baseline::insert_established_baseline(
      &database,
      super::super::native_database::NativeCancellation::new(),
      baseline,
      Utc::now(),
    )
    .await
    .map_err(DispatchError::from)
  }
}

/// The single pinned row of `cooling_delta_baseline`.
pub mod cooling_delta_baseline {
  use super::*;

  pub async fn select_established_delta_baseline()
  -> Result<Option<EstablishedDeltaBaseline>, DispatchError> {
    let database = super::boundary::native().await?;
    super::super::native_database::cooling_delta_baseline::select_established_delta_baseline(
        &database,
        super::super::native_database::NativeCancellation::new(),
      )
      .await
      .map_err(DispatchError::from)
  }

  pub async fn insert_established_delta_baseline(
    baseline: &EstablishedDeltaBaseline,
  ) -> Result<(), DispatchError> {
    let database = super::boundary::native().await?;
    super::super::native_database::cooling_delta_baseline::insert_established_delta_baseline(
        &database,
        super::super::native_database::NativeCancellation::new(),
        baseline,
        Utc::now(),
      )
      .await
      .map_err(DispatchError::from)
  }
}

/// The pinned baselines of the periods after Hardware Changes (#2544):
/// [`super::native_database::cooling_period_baseline`], native-only like the
/// records that start the periods (ADR 0030). While SQLite is authoritative
/// there is no such period, so these answer
/// [`NativeOnly::NeedsNativeDatabase`].
pub mod cooling_period_baseline {
  use super::*;
  use crate::baseline_period::PinnedPeriodWindows;

  pub async fn select_established_baseline(
    change_date: NaiveDate,
  ) -> Result<NativeOnly<Option<EstablishedBaseline>>, DispatchError> {
    match super::native_only_backend().await? {
      NativeOnly::NeedsNativeDatabase => Ok(NativeOnly::NeedsNativeDatabase),
      NativeOnly::Available(database) => {
        super::super::native_database::cooling_period_baseline::select_established_baseline(
          &database,
          super::super::native_database::NativeCancellation::new(),
          change_date,
        )
        .await
        .map(NativeOnly::Available)
        .map_err(DispatchError::from)
      }
    }
  }

  pub async fn insert_established_baseline(
    change_date: NaiveDate,
    change_time: Option<NaiveTime>,
    baseline: &EstablishedBaseline,
  ) -> Result<NativeOnly<()>, DispatchError> {
    match super::native_only_backend().await? {
      NativeOnly::NeedsNativeDatabase => Ok(NativeOnly::NeedsNativeDatabase),
      NativeOnly::Available(database) => {
        super::super::native_database::cooling_period_baseline::insert_established_baseline(
          &database,
          super::super::native_database::NativeCancellation::new(),
          change_date,
          change_time,
          baseline,
          Utc::now(),
        )
        .await
        .map(NativeOnly::Available)
        .map_err(DispatchError::from)
      }
    }
  }

  pub async fn select_established_delta_baseline(
    change_date: NaiveDate,
  ) -> Result<NativeOnly<Option<EstablishedDeltaBaseline>>, DispatchError> {
    match super::native_only_backend().await? {
      NativeOnly::NeedsNativeDatabase => Ok(NativeOnly::NeedsNativeDatabase),
      NativeOnly::Available(database) => {
        super::super::native_database::cooling_period_baseline::select_established_delta_baseline(
          &database,
          super::super::native_database::NativeCancellation::new(),
          change_date,
        )
        .await
        .map(NativeOnly::Available)
        .map_err(DispatchError::from)
      }
    }
  }

  pub async fn insert_established_delta_baseline(
    change_date: NaiveDate,
    change_time: Option<NaiveTime>,
    baseline: &EstablishedDeltaBaseline,
  ) -> Result<NativeOnly<()>, DispatchError> {
    match super::native_only_backend().await? {
      NativeOnly::NeedsNativeDatabase => Ok(NativeOnly::NeedsNativeDatabase),
      NativeOnly::Available(database) => {
        super::super::native_database::cooling_period_baseline::insert_established_delta_baseline(
          &database,
          super::super::native_database::NativeCancellation::new(),
          change_date,
          change_time,
          baseline,
          Utc::now(),
        )
        .await
        .map(NativeOnly::Available)
        .map_err(DispatchError::from)
      }
    }
  }

  pub async fn select_pinned_windows()
  -> Result<NativeOnly<PinnedPeriodWindows>, DispatchError> {
    match super::native_only_backend().await? {
      NativeOnly::NeedsNativeDatabase => Ok(NativeOnly::NeedsNativeDatabase),
      NativeOnly::Available(database) => {
        super::super::native_database::cooling_period_baseline::select_pinned_windows(
          &database,
          super::super::native_database::NativeCancellation::new(),
        )
        .await
        .map(NativeOnly::Available)
        .map_err(DispatchError::from)
      }
    }
  }
}

/// The six cooling projections of one rolled-up day, written in one transaction:
/// [`super::native_database::cooling_rollup::persist_day_rollup`].
pub mod cooling_rollup {
  use super::*;

  pub async fn persist_day_rollup(
    summary: Option<&DailyCoolingSummary>,
    hours: &[HourlyCoolingSummary],
    fans: &[FanDailySummary],
    thermal_deltas: &[ThermalDeltaDailySummary],
    covariates: &CovariateDaySummary,
    band_power_fans: &crate::cooling_band_power_fan_rollup::BandPowerFanDaySummary,
  ) -> Result<(), DispatchError> {
    let database = super::boundary::native().await?;
    let rollup = super::super::native_database::DayRollup {
      summary: summary.cloned(),
      hours: hours.to_vec(),
      fans: fans.to_vec(),
      thermal_deltas: thermal_deltas.to_vec(),
      covariates: covariates.clone(),
      band_power_fans: band_power_fans.clone(),
    };
    super::super::native_database::cooling_rollup::persist_day_rollup(
      &database,
      super::super::native_database::NativeCancellation::new(),
      rollup,
    )
    .await
    .map_err(DispatchError::from)
  }
}

/// The Storage Health family.
pub mod storage_health {
  use super::*;

  pub async fn insert_daily_records(
    devices: Vec<StorageDeviceRecord>,
    records: Vec<StorageHealthRecordDraft>,
  ) -> Result<(), DispatchError> {
    let database = super::boundary::native().await?;
    super::super::native_database::storage_health::insert_daily_records(
      &database,
      super::super::native_database::NativeCancellation::new(),
      devices,
      records,
    )
    .await
    .map_err(DispatchError::from)
  }

  pub async fn refresh_daily_records(
    active_device_ids: &[String],
    devices: Vec<StorageDeviceRecord>,
    records: Vec<StorageHealthRecordDraft>,
  ) -> Result<(), DispatchError> {
    let database = super::boundary::native().await?;
    super::super::native_database::storage_health::refresh_daily_records(
      &database,
      super::super::native_database::NativeCancellation::new(),
      active_device_ids.to_vec(),
      devices,
      records,
    )
    .await
    .map_err(DispatchError::from)
  }

  pub async fn delete_old_data(retention_days: u32) -> Result<(), DispatchError> {
    let database = super::boundary::native().await?;
    super::super::native_database::storage_health::delete_old_data(
      &database,
      super::super::native_database::NativeCancellation::new(),
      retention_days,
    )
    .await
    .map(|_deleted| ())
    .map_err(DispatchError::from)
  }

  pub async fn latest_records() -> Result<Vec<StorageHealthRecord>, DispatchError> {
    let database = super::boundary::native().await?;
    super::super::native_database::storage_health::latest_records(
      &database,
      super::super::native_database::NativeCancellation::new(),
    )
    .await
    .map_err(DispatchError::from)
  }

  pub async fn records_since(
    since: chrono::NaiveDate,
  ) -> Result<Vec<StorageHealthDeviceHistory>, DispatchError> {
    let database = super::boundary::native().await?;
    super::super::native_database::storage_health::records_since(
      &database,
      super::super::native_database::NativeCancellation::new(),
      since,
    )
    .await
    .map_err(DispatchError::from)
  }
}
