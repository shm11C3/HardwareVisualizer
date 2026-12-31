//! The single boundary every database consumer is answered through.
//!
//! # What decides the answer
//!
//! The boundary holds the *durable selection state* recorded by
//! [`super::native_database::selection`] - never a per-call flag, and never a
//! copy taken once at startup that could go stale the moment a later
//! selection is recorded. Concretely: a live [`NativeDatabase`] owner, or the
//! absence of one, sitting behind an [`RwLock`] that every dispatch function
//! reads at call time.
//!
//! The boundary does **not** poll [`observe_authority`] per call to decide.
//! Doing so would violate the ordering contract documented there - reading the
//! native metadata opens a second DuckDB instance beside this boundary's own
//! live owner, which Windows refuses and Linux and macOS let through unsafely.
//! Instead the boundary's answer
//! changes only when something tells it to: once at App startup ([`init`] +
//! [`reobserve_authority`]), and again whenever the App lifecycle owner records
//! a new selection (see "Seam for #2135" below). Between those calls the
//! `RwLock` is the single source of truth, so every consumer - including one
//! called in the instant after [`super::native_database::select_native_database`]
//! has committed but before this boundary has been told - keeps getting a
//! consistent answer instead of racing a filesystem check.
//! Process shutdown also closes the boundary after its database-backed workers
//! drain, so later consumers are refused without reopening either backend.
//!
//! # Feature-disabled behaviour
//!
//! With `duckdb-archive` disabled, every function in this module is a direct,
//! zero-overhead call into the existing SQLite function it replaces at the
//! call site: no lock, no native types, nothing new on the wire. The two
//! builds of this module intentionally do not share a body - see the
//! per-family submodules below.
//!
//! # Consumers routed here
//!
//! Process Stats, the four raw archive families (`DATA_ARCHIVE`,
//! `GPU_DATA_ARCHIVE`, Ambient, Fan), Storage Health, Cooling's six
//! projections (daily, hourly, fan, thermal delta, and both co-variate
//! shapes), both cooling baselines and the cooling rollup persistence are
//! all routed. The rollup write stays one native transaction on the
//! selected path, matching the single SQLite transaction
//! `persistence::cooling_rollup::persist_day_rollup_from_pool` uses - see
//! [`cooling_rollup::persist_day_rollup`].
//!
//! A family added after ADR 0030 is native-only and answers [`NativeOnly`]
//! instead: the native database's answer, or "needs the native database"
//! while SQLite answers and in builds without `duckdb-archive`. Per-process
//! GPU usage ([`process_gpu_stats`]) is the first.
//!
//! # Seam for #2135
//!
//! The App-side conversion lifecycle (#2135) owns resolving paths, driving
//! candidate/finalize/reconcile/select, and quiescing SQLite writers around
//! the final reconciliation and selection. This boundary exposes exactly two
//! entry points for that owner, both `#[cfg(feature = "duckdb-archive")]`:
//!
//! - [`init(paths, expected_schema_version)`](init) - called once at App
//!   startup, next to `db::init`, before any consumer runs. Tells the boundary
//!   where to look; does not open anything.
//! - [`reobserve_authority()`](reobserve_authority) - called after
//!   [`super::native_database::select_native_database`] returns (or at startup,
//!   after `init`, to establish the first answer). Closes whatever live owner
//!   this boundary currently holds (a no-op the first time), re-runs
//!   [`observe_authority`]/[`inspect_authority`], and - only if the durable
//!   state is [`AuthorityState::NativeSelected`] - opens exactly one new
//!   [`NativeDatabase`] and adopts it. The three states where SQLite is
//!   genuinely still authoritative
//!   ([`AuthorityState::SqliteAuthoritative`],
//!   [`AuthorityState::ConversionInProgress`],
//!   [`AuthorityState::FinalizedUnselected`]) leave the boundary on SQLite.
//!   Anything else - a failed open, or [`AuthorityState::Inconsistent`] -
//!   leaves every consumer refused with
//!   [`DispatchError::NativeUnavailable`] until a later call reports
//!   something else: once the durable record says native is or may be
//!   selected, answering from SQLite would silently diverge from the
//!   authoritative backend, so the boundary answers nothing rather than
//!   guess. See `boundary::reobserve_authority`'s own doc for the exact
//!   three-way split.
//! - [`shutdown()`](shutdown) - close the live native owner and move the
//!   boundary to a closed state without deciding a new backend. Idempotent;
//!   call it during process shutdown, after database-backed workers have
//!   drained and before the process exits, so the two DuckDB lane threads are
//!   joined deliberately instead of torn down with the process. Any later
//!   consumer is refused before it can reopen SQLite or native storage.
//!
//! `reobserve_authority` was chosen over a "hand me an already-open database"
//! entry point because it is the one that cannot race a second instance
//! opening the file: it always closes its own current owner (if any) before it
//! looks at disk again, and it is the only thing that ever opens a
//! [`NativeDatabase`] on this boundary's behalf. A lifecycle owner that has
//! just called `select_native_database` (which opens and closes its own
//! scoped connection to record the selection, and is not this boundary's
//! owner) simply calls `reobserve_authority()` next; nothing else is needed.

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
  Sqlite(#[from] sqlx::Error),
  #[error(transparent)]
  ArchiveSeries(#[from] ArchiveSeriesError),
  #[cfg(feature = "duckdb-archive")]
  #[error(transparent)]
  Native(#[from] super::native_database::NativeDatabaseError),
  /// The durable authority state says a native database is (or may be)
  /// selected, but this boundary cannot currently serve it - a failed
  /// `NativeDatabase::open`, or any `AuthorityState::Inconsistent` finding.
  /// Falling through to SQLite here would answer from a backend the durable
  /// record no longer treats as authoritative, silently diverging from
  /// whatever was written natively; refusing is the only response that
  /// cannot lose history. See `boundary::reobserve_authority`.
  #[cfg(feature = "duckdb-archive")]
  #[error(
    "the native database is not safely servable ({reason}); refusing to answer from SQLite \
     because the durable authority record no longer treats it as authoritative"
  )]
  NativeUnavailable { reason: String },
  /// The App has drained database-backed workers and shut down this boundary.
  /// A late consumer must not reopen SQLite or the native database.
  #[cfg(feature = "duckdb-archive")]
  #[error("the database dispatch boundary has shut down; refusing database access")]
  Shutdown,
}

#[cfg(feature = "duckdb-archive")]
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

  /// Which backend this boundary currently answers from. `Unavailable`
  /// refuses a consumer rather than silently reading stale SQLite rows - see
  /// the module doc's "What decides the answer" and
  /// [`DispatchError::NativeUnavailable`]. `Shutdown` refuses any consumer
  /// after the App has drained its database-backed workers.
  enum Active {
    Sqlite,
    Native(NativeDatabase),
    /// Non-serving state installed before the first reobserve await. Recovery
    /// runs in a detached task while holding the write lock, so readers cannot
    /// reach this state or serve stale SQLite during the handoff.
    Reobserving,
    Unavailable(String),
    Shutdown,
  }

  /// What a dispatch function actually dispatches to. Not `Unavailable`:
  /// that case is resolved into an `Err` by [`resolve_backend`] before any
  /// caller sees it.
  pub(super) enum Backend {
    Sqlite,
    Native(NativeDatabase),
  }

  /// A native-only family has no SQLite answer, so the SQLite backend means
  /// the family needs the native database.
  impl From<Backend> for super::NativeOnly<NativeDatabase> {
    fn from(backend: Backend) -> Self {
      match backend {
        Backend::Sqlite => Self::NeedsNativeDatabase,
        Backend::Native(database) => Self::Available(database),
      }
    }
  }

  static CONFIG: OnceLock<Config> = OnceLock::new();
  static ACTIVE: OnceLock<Arc<RwLock<Active>>> = OnceLock::new();

  /// The ordinary state before [`reobserve_authority`] has ever run - a
  /// fresh install, or a consumer called before App startup wiring reaches
  /// it (every current test does this deliberately, to prove the
  /// not-selected path needs no configuration).
  fn active() -> Arc<RwLock<Active>> {
    Arc::clone(ACTIVE.get_or_init(|| Arc::new(RwLock::new(Active::Sqlite))))
  }

  fn config() -> &'static Config {
    CONFIG.get().expect(
      "hardviz_persistence::database::dispatch::init must be called \
       before any dispatch consumer runs with duckdb-archive enabled",
    )
  }

  /// App-owned initialisation. App resolves paths (Core never resolves
  /// app-data paths itself) and hands them here once at startup, next to
  /// `db::init`. Returns `true` if this call set the process-wide
  /// configuration, `false` if an earlier call already had - mirroring
  /// `db::init`'s contract, for the same reason: a `OnceLock` cannot be
  /// replaced, so a caller that needs to know whether its paths took effect
  /// (test fixtures sharing a process) should check the return value.
  ///
  /// Does not open the native database; call [`reobserve_authority`]
  /// afterwards to establish the first answer.
  pub fn init(paths: AuthorityPaths, expected_schema_version: u32) -> bool {
    CONFIG
      .set(Config {
        paths,
        expected_schema_version,
      })
      .is_ok()
  }

  /// Close whatever native owner this boundary currently holds, then look at
  /// disk again and decide the next answer. See the module doc's "Seam for
  /// #2135" for when to call this. Once [`shutdown`] has run, reobservation
  /// returns [`DispatchError::Shutdown`] without changing the terminal state.
  ///
  /// Three outcomes, by durable state:
  /// - [`AuthorityState::SqliteAuthoritative`],
  ///   [`AuthorityState::ConversionInProgress`] or
  ///   [`AuthorityState::FinalizedUnselected`]: SQLite is genuinely still
  ///   authoritative, so the boundary answers from it.
  /// - [`AuthorityState::NativeSelected`]: the boundary opens exactly one new
  ///   [`NativeDatabase`] and answers from it. If the open itself fails -
  ///   the durable record says selected, but the file cannot be opened - the
  ///   boundary is left [`Active::Unavailable`] and this call returns `Err`:
  ///   the caller must not silently keep going on SQLite, because SQLite is
  ///   a stale recovery copy the instant a selection is durable.
  /// - [`AuthorityState::Inconsistent`]: same refusal. The state is still
  ///   returned as `Ok` (it already carries the `reason` and `recovery`
  ///   [`super::super::native_database::AuthorityRecovery`] a caller needs to
  ///   decide whether repair is safe - see
  ///   [`super::super::native_database::repair_authority_marker`]), but the
  ///   boundary answers nothing until a later `reobserve_authority` call
  ///   reports something else.
  pub async fn reobserve_authority() -> Result<AuthorityState, DispatchError> {
    reobserve(Expectation::Observed).await
  }

  /// [`reobserve_authority`] for a caller that has just durably selected the
  /// native database and is handing it to this boundary. Any observation
  /// other than [`AuthorityState::NativeSelected`] leaves the boundary
  /// [`Active::Unavailable`] instead of answering from SQLite, decided under
  /// the same write lock, so no consumer can reach the stale SQLite source
  /// between the observation and the caller's refusal. The observed state is
  /// still returned as `Ok` for the caller to report.
  pub async fn reobserve_expecting_selected() -> Result<AuthorityState, DispatchError> {
    reobserve(Expectation::Selected).await
  }

  /// Whether a SQLite-authoritative observation may answer from SQLite.
  #[derive(Clone, Copy)]
  enum Expectation {
    Observed,
    Selected,
  }

  async fn reobserve(expectation: Expectation) -> Result<AuthorityState, DispatchError> {
    let active = active();
    tokio::spawn(async move {
      let mut guard = active.write().await;
      reobserve_authority_locked(&mut guard, config(), expectation).await
    })
    .await
    .map_err(|error| DispatchError::NativeUnavailable {
      reason: format!("the native authority reobservation task failed: {error}"),
    })?
  }

  /// Adopt a `NativeSelected` authority decision that App startup has just
  /// verified via `inspect_startup_authority`, opening the live
  /// [`NativeDatabase`] directly without opening DuckDB a second time to
  /// re-run `observe_authority`.
  pub async fn adopt_startup_native_selected() -> Result<(), DispatchError> {
    let active = active();
    tokio::spawn(async move {
      let mut guard = active.write().await;
      if matches!(&*guard, Active::Shutdown) {
        return Err(DispatchError::Shutdown);
      }
      if matches!(&*guard, Active::Reobserving) {
        return Err(DispatchError::NativeUnavailable {
          reason: "a previous native authority reobservation was interrupted; restart the app to establish a new owner".to_owned(),
        });
      }
      let previous = std::mem::replace(&mut *guard, Active::Reobserving);
      if let Active::Native(database) = previous {
        close_or_refuse(&mut guard, database).await?;
      }
      let config = config();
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
          *guard = Active::Unavailable(format!(
            "the durable state says selected, but opening it failed: {error}"
          ));
          Err(DispatchError::Native(error))
        }
      }
    })
    .await
    .map_err(|error| DispatchError::NativeUnavailable {
      reason: format!("the native authority startup adoption task failed: {error}"),
    })?
  }

  /// Reobserve while the caller holds the active-state write lock. Keeping
  /// the lock across close and reopen preserves the one-owner handoff.
  async fn reobserve_authority_locked(
    guard: &mut Active,
    config: &Config,
    expectation: Expectation,
  ) -> Result<AuthorityState, DispatchError> {
    if matches!(&*guard, Active::Shutdown) {
      return Err(DispatchError::Shutdown);
    }
    if matches!(&*guard, Active::Reobserving) {
      return Err(DispatchError::NativeUnavailable {
        reason: "a previous native authority reobservation was interrupted; restart the app to establish a new owner".to_owned(),
      });
    }
    // Set a non-serving state before close/open can yield. If this future is
    // cancelled at either await, the write guard may be released, but SQLite
    // must not answer while native remains durably selected.
    let previous = std::mem::replace(guard, Active::Reobserving);
    if let Active::Native(database) = previous {
      close_or_refuse(guard, database).await?;
    }
    let paths = config.paths.clone();
    let expected_schema_version = config.expected_schema_version;
    let facts = tokio::task::spawn_blocking(move || {
      observe_authority(&paths, expected_schema_version)
    })
    .await
    .map_err(|error| {
      let reason = format!("the native authority observation task failed: {error}");
      *guard = Active::Unavailable(reason.clone());
      DispatchError::NativeUnavailable { reason }
    })?;
    let state = inspect_authority(&facts);
    let next = match state {
      AuthorityState::SqliteAuthoritative
      | AuthorityState::ConversionInProgress { .. }
      | AuthorityState::FinalizedUnselected => match expectation {
        Expectation::Observed => Active::Sqlite,
        Expectation::Selected => Active::Unavailable(format!(
          "expected the selected native database, but observed {state:?}"
        )),
      },
      AuthorityState::NativeSelected => {
        match NativeDatabase::open(
          &config.paths.native_database,
          NativeDatabaseOptions::new(config.expected_schema_version),
        )
        .await
        {
          Ok(database) => Active::Native(database),
          Err(error) => {
            // The durable record says selected, but the file cannot be
            // opened. Leaving the boundary unavailable - never falling back
            // to `Active::Sqlite` - is the point of this whole change: SQLite
            // is a stale recovery copy the instant a selection is durable.
            *guard = Active::Unavailable(format!(
              "the durable state says selected, but opening it failed: {error}"
            ));
            return Err(DispatchError::Native(error));
          }
        }
      }
      AuthorityState::Inconsistent { reason, recovery } => {
        Active::Unavailable(format!("{reason:?} ({recovery:?})"))
      }
    };
    *guard = next;
    Ok(state)
  }

  /// Close the live native owner, if any, without deciding a new backend, and
  /// refuse every later consumer. The App calls this after database-backed
  /// workers have drained; returning to SQLite here could let a late consumer
  /// recreate the database file while the process is shutting down.
  pub async fn shutdown() -> Result<(), NativeDatabaseError> {
    let active = active();
    let mut guard = active.write().await;
    if let Active::Native(database) = std::mem::replace(&mut *guard, Active::Shutdown) {
      close_or_refuse(&mut guard, database).await?;
    }
    Ok(())
  }

  /// Refuse every consumer until a later [`reobserve_authority`] decides
  /// again, closing a live native owner first.
  ///
  /// For a caller that knows more than the files can show right now: a
  /// selection may have committed even though a fresh read cannot prove it,
  /// so the refusal must not depend on what [`reobserve_authority`] would
  /// infer from the files at that moment. Refusal holds on every path,
  /// including a failed close ([`close_or_refuse`]). After [`shutdown`], or
  /// after an interrupted reobservation, this is a no-op: both already refuse
  /// every consumer, and unlike a refusal no later [`reobserve_authority`]
  /// may reopen them.
  pub async fn refuse_consumers(reason: String) -> Result<(), NativeDatabaseError> {
    let active = active();
    let mut guard = active.write().await;
    if matches!(&*guard, Active::Shutdown | Active::Reobserving) {
      return Ok(());
    }
    if let Active::Native(database) =
      std::mem::replace(&mut *guard, Active::Unavailable(reason))
    {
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
  /// Detached like [`reobserve_authority`], so dropping the caller cannot leave
  /// the boundary without an owner. Consumers wait for the lock meanwhile.
  pub(super) async fn exchange_native<T: Send + 'static>(
    exchange: impl FnOnce(&Path) -> Result<T, NativeDatabaseError> + Send + 'static,
  ) -> Result<T, DispatchError> {
    let active = active();
    tokio::spawn(async move {
      let mut guard = active.write().await;
      if let Backend::Sqlite = backend_from_active(&guard)? {
        return Err(DispatchError::NativeUnavailable {
          reason: "the native database is no longer selected".to_owned(),
        });
      }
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
      let reopened =
        reobserve_authority_locked(&mut guard, config(), Expectation::Selected).await;
      let exchanged = exchanged?;
      super::archive_export::count_replacement();
      // The files are exchanged, and the caller has to learn that to finish the
      // rest of the restore. The next start opens the database again.
      if !matches!(reopened, Ok(AuthorityState::NativeSelected)) {
        hardviz_core::log_warn!(
          "the replaced database could not be opened again",
          "dispatch::exchange_native",
          Some(format!("{reopened:?}"))
        );
      }
      Ok(exchanged)
    })
    .await
    .map_err(|error| DispatchError::NativeUnavailable {
      reason: format!("the native database exchange task failed: {error}"),
    })?
  }

  /// Guards every dispatch-routed write that is not one of the producers
  /// `native_conversion::pause_and_drain_producers` already stops: the
  /// cooling absolute/ΔT baseline pins a read command reaches lazily, and
  /// `commands::hardware::refresh_storage_devices`'s on-demand write
  /// (#2271).
  ///
  /// This is a second, narrower gate than [`Active`]: `Active` says which
  /// backend answers a call, but SQLite stays `Active::Sqlite` for the
  /// entire `Converting` window - the durable selection is not recorded
  /// until reconciliation commits it. A write that lands in SQLite after
  /// the conversion's candidate snapshot was taken but before that commit
  /// is never in the native database; a baseline pin gets written again
  /// later (letting `established_at` shift), and a Storage Health refresh
  /// is simply lost.
  ///
  /// A plain point-in-time flag is not enough: a caller that observed
  /// `true` and started its write can still be descheduled mid-`await`,
  /// after which a conversion could close the flag and proceed to take its
  /// candidate snapshot while that write is still in flight. This is an
  /// `RwLock<bool>` instead, so [`acquire_write_permit`]'s read guard and
  /// [`set_writable`]'s write guard actually exclude each other: closing
  /// the gate (`set_writable(false)`) does not return until every permit
  /// already handed out has been dropped, so the App's conversion lifecycle
  /// owner (`native_lifecycle::NativeLifecycleOwner`, the only writer, kept
  /// in lock-step with its own state through `set_state`/`set_state_if`
  /// using the same [`database_writable`][dw]-shaped verdict that already
  /// governs `refresh_storage_devices`'s point-in-time
  /// `ensure_database_writable` check) cannot proceed past marking
  /// `Converting` until every write this gate knows about has finished.
  ///
  /// Defaults to writable so a process that never starts a conversion (or a
  /// unit test that never touches this module) behaves exactly as before.
  ///
  /// [dw]: ../../../../app/src/app/native_lifecycle.rs
  static WRITE_GATE: OnceLock<Arc<RwLock<bool>>> = OnceLock::new();

  fn write_gate() -> Arc<RwLock<bool>> {
    Arc::clone(WRITE_GATE.get_or_init(|| Arc::new(RwLock::new(true))))
  }

  /// Held for the duration of one guarded write. Dropping it is the only
  /// way the permit is released; nothing on this type needs calling, so the
  /// field itself is never read - only its `Drop` impl (releasing the read
  /// guard) matters.
  #[allow(dead_code)]
  pub struct WritePermit(tokio::sync::OwnedRwLockReadGuard<bool>);

  /// Take out a permit for one guarded write, or `None` if the gate is
  /// currently closed. Held across the write itself (not just the check
  /// that precedes it) so [`set_writable(false)`][set_writable] cannot
  /// complete - and so the conversion driver cannot proceed past marking
  /// `Converting` - until this permit is dropped.
  pub async fn acquire_write_permit() -> Option<WritePermit> {
    let guard = write_gate().read_owned().await;
    if *guard {
      Some(WritePermit(guard))
    } else {
      None
    }
  }

  /// Set by the App's conversion lifecycle owner whenever its state
  /// changes. Closing the gate (`writable: false`) waits for every
  /// outstanding [`WritePermit`] to drop before returning, draining
  /// in-flight writes the same way `native_conversion::pause_and_drain_producers`
  /// drains its own producers.
  pub async fn set_writable(writable: bool) {
    *write_gate().write().await = writable;
  }

  /// Close a native owner that was just taken out of the boundary.
  ///
  /// The caller has already replaced the owner with a non-serving transition
  /// state. If close fails, the durable state may still say native is selected,
  /// so the boundary is left [`Active::Unavailable`] rather than answering
  /// from a stale SQLite copy.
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

  /// The backend to dispatch to, or the typed refusal if the durable state
  /// says native is selected (or ambiguous) and this boundary cannot safely
  /// serve either engine. A failed DuckDB checkpoint marks the current owner
  /// invalid; the next consumer reuses the same close-and-reobserve handoff
  /// before it can issue another request.
  pub(super) async fn resolve_backend() -> Result<Backend, DispatchError> {
    resolve_backend_with(active(), None).await
  }

  async fn resolve_backend_with(
    active: Arc<RwLock<Active>>,
    configured: Option<Arc<Config>>,
  ) -> Result<Backend, DispatchError> {
    {
      let guard = active.read().await;
      match &*guard {
        Active::Native(database) if database.is_invalidated() => {}
        state => return backend_from_active(state),
      }
    }

    // Another request can observe the same invalidation. Recheck after taking
    // the write lock so only the first task closes and reopens the owner.
    // Detaching the handoff means cancelling this consumer only drops its join
    // handle; it cannot interrupt close/open or expose stale SQLite.
    let recovery = tokio::spawn(async move {
      let mut guard = active.write().await;
      let should_reobserve =
        matches!(&*guard, Active::Native(database) if database.is_invalidated());
      if should_reobserve {
        let config = match configured.as_deref() {
          Some(config) => config,
          None => config(),
        };
        reobserve_authority_locked(&mut guard, config, Expectation::Observed).await?;
      }
      backend_from_active(&guard)
    });
    recovery
      .await
      .map_err(|error| DispatchError::NativeUnavailable {
        reason: format!("the native database recovery task failed: {error}"),
      })?
  }

  fn backend_from_active(active: &Active) -> Result<Backend, DispatchError> {
    match active {
      Active::Sqlite => Ok(Backend::Sqlite),
      // Cloning is an `Arc` bump, not a new connection.
      Active::Native(database) => Ok(Backend::Native(database.clone())),
      Active::Unavailable(reason) => Err(DispatchError::NativeUnavailable {
        reason: reason.clone(),
      }),
      Active::Reobserving => Err(DispatchError::NativeUnavailable {
        reason: "native authority reobservation did not finish; restart the app to establish a new owner".to_owned(),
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
      Active, Backend, Config, DispatchError, NativeDatabase, NativeDatabaseError,
      NativeDatabaseOptions, backend_from_active, mark_unavailable_after_close_failure,
      resolve_backend_with,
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
      let mut active = Active::Sqlite;

      mark_unavailable_after_close_failure(
        &mut active,
        "closing the previous native owner failed".to_owned(),
      );

      assert!(matches!(active, Active::Unavailable(_)));
    }

    /// ADR 0030: a native-only family answers from the selected native
    /// database, needs it while SQLite answers, and keeps every refusal an
    /// error rather than reading it as "not selected yet".
    #[tokio::test]
    async fn native_only_families_map_each_boundary_state() {
      use super::super::NativeOnly;

      let native_only = |active: Active| async move {
        resolve_backend_with(Arc::new(RwLock::new(active)), None)
          .await
          .map(NativeOnly::from)
      };
      assert!(matches!(
        native_only(Active::Sqlite).await,
        Ok(NativeOnly::NeedsNativeDatabase)
      ));
      assert!(matches!(
        native_only(Active::Unavailable("selected but unopenable".to_owned())).await,
        Err(DispatchError::NativeUnavailable { .. })
      ));
      assert!(matches!(
        native_only(Active::Shutdown).await,
        Err(DispatchError::Shutdown)
      ));

      let directory = tempfile::tempdir().unwrap();
      let (active, config) = selected_boundary(directory.path(), 7).await;
      let Ok(NativeOnly::Available(database)) =
        resolve_backend_with(Arc::clone(&active), Some(config))
          .await
          .map(NativeOnly::from)
      else {
        panic!("a selected native database answers a native-only family");
      };
      insert_probe(&database, 42).await;
      assert_eq!(read_probe(&database).await, 42);
      database.close().await.unwrap();
    }

    #[tokio::test]
    async fn sqlite_dispatch_does_not_require_native_configuration() {
      let active = Arc::new(RwLock::new(Active::Sqlite));

      assert!(matches!(
        resolve_backend_with(Arc::clone(&active), None).await,
        Ok(Backend::Sqlite)
      ));
    }

    /// #2271: the cooling baseline pins (`persistence::cooling_baseline`,
    /// `persistence::cooling_delta_baseline`) and
    /// `services::hardware_service::refresh_storage_devices`'s write both
    /// call [`super::acquire_write_permit`] before writing; the App's
    /// conversion lifecycle owner drives the gate through
    /// [`super::set_writable`]. Defaults to open so a process that never
    /// starts a conversion behaves exactly as before, and a round trip
    /// proves the gate actually holds whatever was last set rather than
    /// resetting itself.
    ///
    /// Left open on every exit path because this gate is process-wide for
    /// the whole test binary; `test_support::lock_write_gate` keeps this
    /// test from interleaving with `persistence::cooling_baseline`'s own
    /// use of the same gate.
    #[tokio::test]
    async fn write_permit_is_granted_by_default_and_refused_once_closed() {
      let _guard = crate::database::dispatch::test_support::lock_write_gate().await;

      assert!(
        super::acquire_write_permit().await.is_some(),
        "a process that never starts a conversion must not refuse this write"
      );

      super::set_writable(false).await;
      assert!(super::acquire_write_permit().await.is_none());

      super::set_writable(true).await;
      assert!(super::acquire_write_permit().await.is_some());
    }

    /// #2271: `set_writable(false)` must not return - and so the conversion
    /// driver must not proceed past marking `Converting` - until every
    /// [`super::WritePermit`] already handed out has been dropped. This is
    /// the property a plain point-in-time flag cannot give: closing the
    /// gate has to actually wait for an in-flight write, not just refuse
    /// the next one.
    #[tokio::test]
    async fn closing_the_gate_waits_for_an_outstanding_permit_to_drop() {
      let _guard = crate::database::dispatch::test_support::lock_write_gate().await;

      let permit = super::acquire_write_permit()
        .await
        .expect("the gate starts open");

      let closed = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
      let closed_writer = std::sync::Arc::clone(&closed);
      let closing = tokio::spawn(async move {
        super::set_writable(false).await;
        closed_writer.store(true, Ordering::SeqCst);
      });

      // Give the closing task every chance to race ahead if it were (wrongly)
      // able to close the gate without waiting for `permit`.
      tokio::task::yield_now().await;
      tokio::time::sleep(std::time::Duration::from_millis(20)).await;
      assert!(
        !closed.load(Ordering::SeqCst),
        "the gate must not close while a permit is still outstanding"
      );

      drop(permit);
      closing.await.unwrap();
      assert!(closed.load(Ordering::SeqCst));

      super::set_writable(true).await;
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

      let Backend::Native(reopened) =
        resolve_backend_with(Arc::clone(&active), Some(Arc::clone(&config)))
          .await
          .unwrap()
      else {
        panic!("the durable selection still names the native database");
      };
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

      let Backend::Native(reopened) =
        resolve_backend_with(Arc::clone(&active), Some(Arc::clone(&config)))
          .await
          .unwrap()
      else {
        panic!("the durable selection still names the native database");
      };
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

      let Backend::Native(reopened) =
        resolve_backend_with(Arc::clone(&active), Some(Arc::clone(&config)))
          .await
          .unwrap()
      else {
        panic!("the durable selection still names the native database");
      };
      assert_eq!(attempts.load(Ordering::Relaxed), 1);
      assert_eq!(read_probe(&reopened).await, 42);
    }

    #[tokio::test]
    async fn failed_reopen_refuses_the_native_request_instead_of_using_sqlite() {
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
        resolve_backend_with(Arc::clone(&active), Some(Arc::clone(&config))).await,
        Err(DispatchError::NativeUnavailable { .. })
      ));
      let guard = active.read().await;
      assert!(matches!(
        backend_from_active(&guard),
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
        tokio::spawn(async move { resolve_backend_with(active, Some(config)).await })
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
      // refused or starting to serve SQLite while the old owner is closing.
      let mut next_consumer = {
        let active = Arc::clone(&active);
        let config = Arc::clone(&config);
        tokio::spawn(async move { resolve_backend_with(active, Some(config)).await })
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
      let Backend::Native(reopened) = reopened else {
        panic!("the durable selection still names the native database");
      };
      assert_eq!(read_probe(&reopened).await, 42);
      reopened.close().await.unwrap();
      original.close().await.unwrap();
    }
  }
}

#[cfg(feature = "duckdb-archive")]
pub use boundary::{
  WritePermit, acquire_write_permit, adopt_startup_native_selected, init,
  refuse_consumers, reobserve_authority, reobserve_expecting_selected, set_writable,
  shutdown,
};

/// [`boundary::WritePermit`] with `duckdb-archive` disabled: there is no
/// conversion lifecycle and therefore no window to guard, so this carries
/// nothing.
#[cfg(not(feature = "duckdb-archive"))]
pub struct WritePermit;

/// [`boundary::acquire_write_permit`] with `duckdb-archive` disabled: always
/// granted, since there is no gate to consult.
#[cfg(not(feature = "duckdb-archive"))]
pub async fn acquire_write_permit() -> Option<WritePermit> {
  Some(WritePermit)
}

/// [`boundary::set_writable`] with `duckdb-archive` disabled: no lifecycle
/// owner exists to call this, but it stays callable so App code does not
/// need a second `#[cfg]` at the call site.
#[cfg(not(feature = "duckdb-archive"))]
pub async fn set_writable(_writable: bool) {}

/// Serializes every test in this crate's test binary that calls
/// [`set_writable`] against the process-wide gate it toggles (#2271's
/// tests, and this module's own). Without this, two such tests running on
/// different threads (the ordinary `cargo test` default) could interleave
/// their set/assert sequences against the same `static` and fail
/// spuriously. Not needed by anything that only calls
/// [`acquire_write_permit`]: the gate's default (open) is stable until
/// something calls `set_writable`, and nothing in this crate's production
/// code path does that outside the App's lifecycle owner.
#[cfg(all(test, feature = "duckdb-archive"))]
pub(crate) mod test_support {
  // `tokio::sync::Mutex`, not `std::sync::Mutex`: every caller holds this
  // guard across `.await` points for the whole span of its own test, which
  // `clippy::await_holding_lock` correctly refuses for a std lock.
  static WRITE_GATE_TEST_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

  pub(crate) async fn lock_write_gate() -> tokio::sync::MutexGuard<'static, ()> {
    WRITE_GATE_TEST_LOCK.lock().await
  }
}

/// Checkpoint the native database if it is the currently selected backend;
/// a no-op on SQLite (there is nothing to checkpoint, and no live owner to
/// reach one through).
///
/// This is the one operation every dispatch consumer function's own
/// `resolve_backend`/`Backend::Native(database)` pattern would otherwise
/// have to repeat just to reach the same live owner
/// [`NativeDatabase::checkpoint`][cp] measures the cost of - see its own
/// documentation for the measured schedule. #2135's App lifecycle owner
/// calls this once, after a daily expiry pass
/// (`persistence::archive::cleanup_old_data`), through the boundary rather
/// than a second `NativeDatabase` instance of its own.
///
/// [cp]: super::native_database::NativeDatabase::checkpoint
#[cfg(feature = "duckdb-archive")]
pub async fn checkpoint() -> Result<(), DispatchError> {
  match boundary::resolve_backend().await? {
    boundary::Backend::Native(database) => database
      .checkpoint(super::native_database::NativeCancellation::new())
      .await
      .map_err(DispatchError::from),
    boundary::Backend::Sqlite => Ok(()),
  }
}

#[cfg(not(feature = "duckdb-archive"))]
pub async fn checkpoint() -> Result<(), DispatchError> {
  Ok(())
}

/// What a native-only family answers (ADR 0030 decisions 4 and 6).
///
/// A family added after ADR 0030 exists only on the native database. While
/// SQLite is authoritative, and in every build without `duckdb-archive`, it
/// answers [`NativeOnly::NeedsNativeDatabase`]: a state of its own, distinct
/// from empty data (`Available` with nothing in it), from a read failure, and
/// from [`DispatchError`]'s `NativeUnavailable` refusal, which stays an `Err`.
/// The caller may point to the Settings conversion action, but never starts a
/// conversion.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum NativeOnly<T> {
  Available(T),
  NeedsNativeDatabase,
}

/// The backend a native-only family answers from: the selected native
/// database, or [`NativeOnly::NeedsNativeDatabase`] while SQLite is
/// authoritative. Refusals (`NativeUnavailable`, `Shutdown`) stay `Err`, so a
/// family never mistakes an unservable native database for one that is simply
/// not selected yet.
#[cfg(feature = "duckdb-archive")]
async fn native_only_backend()
-> Result<NativeOnly<super::native_database::NativeDatabase>, DispatchError> {
  boundary::resolve_backend().await.map(NativeOnly::from)
}

/// [`native_only_backend`] without `duckdb-archive`: there is no native
/// database to answer from, so the answer is always
/// [`NativeOnly::NeedsNativeDatabase`], decided without touching SQLite.
#[cfg(not(feature = "duckdb-archive"))]
async fn native_only_backend()
-> Result<NativeOnly<std::convert::Infallible>, DispatchError> {
  Ok(NativeOnly::NeedsNativeDatabase)
}

#[cfg(test)]
mod native_only_tests {
  use super::{NativeOnly, native_only_backend};

  /// Nothing in this crate's unit tests selects a native database through the
  /// process-wide boundary, so it answers from SQLite here - which a
  /// native-only family reports as needing the native database, in both
  /// builds.
  #[tokio::test]
  async fn a_native_only_family_needs_the_native_database_while_sqlite_answers() {
    assert!(matches!(
      native_only_backend().await,
      Ok(NativeOnly::NeedsNativeDatabase)
    ));
  }
}

/// The per-process GPU usage family (#2720), native-only (ADR 0030):
/// `super::native_database::process_gpu_stats` is its only engine. While
/// SQLite answers, and in builds without `duckdb-archive`, writes are no-ops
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
      #[cfg(feature = "duckdb-archive")]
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
      #[cfg(not(feature = "duckdb-archive"))]
      NativeOnly::Available(never) => {
        let _ = (rows, collected_seconds, timestamp);
        match never {}
      }
    }
  }

  pub async fn delete_old_data(retention_days: u32) -> Result<(), DispatchError> {
    match super::native_only_backend().await? {
      NativeOnly::NeedsNativeDatabase => Ok(()),
      #[cfg(feature = "duckdb-archive")]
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
      #[cfg(not(feature = "duckdb-archive"))]
      NativeOnly::Available(never) => {
        let _ = retention_days;
        match never {}
      }
    }
  }

  pub async fn select_process_gpu_stats(
    start: String,
    end: String,
  ) -> Result<NativeOnly<ProcessGpuStats>, DispatchError> {
    match super::native_only_backend().await? {
      NativeOnly::NeedsNativeDatabase => Ok(NativeOnly::NeedsNativeDatabase),
      #[cfg(feature = "duckdb-archive")]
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
      #[cfg(not(feature = "duckdb-archive"))]
      NativeOnly::Available(never) => {
        let _ = (start, end);
        match never {}
      }
    }
  }

  #[cfg(test)]
  mod tests {
    use super::*;

    /// Nothing in this crate's unit tests selects a native database through
    /// the process-wide boundary, so SQLite answers - in both builds - and
    /// the family stays out of it: writes succeed without storing anything
    /// and the read reports that it needs the native database.
    #[tokio::test]
    async fn while_sqlite_answers_the_family_needs_the_native_database() {
      let row = ProcessGpuStatData {
        pid: 1,
        process_name: "renderer".to_owned(),
        gpu_usage: 12.5,
        covered_seconds: 60.0,
      };
      let stamp = "2026-09-01T00:00:00Z".parse().unwrap();

      assert!(!available().await.unwrap());
      insert(vec![row], 60.0, stamp).await.unwrap();
      delete_old_data(30).await.unwrap();
      assert_eq!(
        select_process_gpu_stats(
          "2026-09-01T00:00:00+00:00".to_owned(),
          "2026-09-02T00:00:00+00:00".to_owned(),
        )
        .await
        .unwrap(),
        NativeOnly::NeedsNativeDatabase
      );
    }
  }
}

/// Executable paths by process name, native-only (ADR 0030):
/// `super::native_database::process_executables` is its only engine. While
/// SQLite answers, and in builds without `duckdb-archive`, writes and cleanup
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
      #[cfg(feature = "duckdb-archive")]
      NativeOnly::Available(database) => {
        super::super::native_database::process_executables::record(
          &database,
          super::super::native_database::NativeCancellation::new(),
          executables,
        )
        .await
        .map_err(DispatchError::from)
      }
      #[cfg(not(feature = "duckdb-archive"))]
      NativeOnly::Available(never) => match never {},
    }
  }

  /// Delete the names no longer in the Process Stats family.
  pub async fn delete_unarchived() -> Result<(), DispatchError> {
    match super::native_only_backend().await? {
      NativeOnly::NeedsNativeDatabase => Ok(()),
      #[cfg(feature = "duckdb-archive")]
      NativeOnly::Available(database) => {
        super::super::native_database::process_executables::delete_unarchived(
          &database,
          super::super::native_database::NativeCancellation::new(),
        )
        .await
        .map_err(DispatchError::from)
      }
      #[cfg(not(feature = "duckdb-archive"))]
      NativeOnly::Available(never) => match never {},
    }
  }

  pub async fn select_all() -> Result<NativeOnly<Vec<ProcessExecutable>>, DispatchError> {
    match super::native_only_backend().await? {
      NativeOnly::NeedsNativeDatabase => Ok(NativeOnly::NeedsNativeDatabase),
      #[cfg(feature = "duckdb-archive")]
      NativeOnly::Available(database) => {
        super::super::native_database::process_executables::select_all(
          &database,
          super::super::native_database::NativeCancellation::new(),
        )
        .await
        .map(NativeOnly::Available)
        .map_err(DispatchError::from)
      }
      #[cfg(not(feature = "duckdb-archive"))]
      NativeOnly::Available(never) => match never {},
    }
  }
}

/// The reads behind an Archive Export (#3314), native-only because the export
/// arrives with v2.0.0, which has no SQLite archive (ADR 0025). While SQLite
/// answers, and in builds without `duckdb-archive`, both reads answer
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
  #[cfg(feature = "duckdb-archive")]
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
      #[cfg(feature = "duckdb-archive")]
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
      #[cfg(not(feature = "duckdb-archive"))]
      NativeOnly::Available(never) => {
        let _ = (kind, start, end);
        match never {}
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
      #[cfg(feature = "duckdb-archive")]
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
      #[cfg(not(feature = "duckdb-archive"))]
      NativeOnly::Available(never) => {
        let _ = (kind, from, to);
        match never {}
      }
    }
  }
}

/// Backup and restore of the whole native database (#3314). There is none to back
/// up while SQLite answers.
#[cfg(feature = "duckdb-archive")]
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
/// reason the GPU family is (ADR 0030). While SQLite answers, and in builds without
/// `duckdb-archive`, both reads answer [`NativeOnly::NeedsNativeDatabase`].
pub(crate) mod process_usage {
  use super::*;
  use crate::process_usage::UsageTotals;

  pub(crate) async fn select_app_totals(
    from: String,
    to: String,
  ) -> Result<NativeOnly<Vec<(String, UsageTotals)>>, DispatchError> {
    match super::native_only_backend().await? {
      NativeOnly::NeedsNativeDatabase => Ok(NativeOnly::NeedsNativeDatabase),
      #[cfg(feature = "duckdb-archive")]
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
      #[cfg(not(feature = "duckdb-archive"))]
      NativeOnly::Available(never) => {
        let _ = (from, to);
        match never {}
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
      #[cfg(feature = "duckdb-archive")]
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
      #[cfg(not(feature = "duckdb-archive"))]
      NativeOnly::Available(never) => {
        let _ = (process_name, from, to);
        match never {}
      }
    }
  }
}

/// Workload Periods (#3162), derived on read from the Process Stats and
/// per-process GPU families and native-only for the reason the GPU family is
/// (ADR 0030): `super::native_database::workload_period` is its only engine.
/// While SQLite answers, and in builds without `duckdb-archive`, the read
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
      #[cfg(feature = "duckdb-archive")]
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
      #[cfg(not(feature = "duckdb-archive"))]
      NativeOnly::Available(never) => {
        let _ = (start, end, logical_processors);
        match never {}
      }
    }
  }

  #[cfg(test)]
  mod tests {
    use super::*;

    /// Nothing in this crate's unit tests selects a native database, so
    /// SQLite answers in both builds and the read needs the native database.
    #[tokio::test]
    async fn while_sqlite_answers_workload_periods_need_the_native_database() {
      assert_eq!(
        select_workload_periods(
          "2026-09-01T00:00:00+00:00".to_owned(),
          "2026-09-02T00:00:00+00:00".to_owned(),
          16,
        )
        .await
        .unwrap(),
        NativeOnly::NeedsNativeDatabase
      );
    }
  }
}

/// Volume capacity history (#2948), native-only (ADR 0030):
/// `super::native_database::volume_capacity` is its only engine. While SQLite
/// answers, and in builds without `duckdb-archive`, writes and cleanup are
/// no-ops; SQLite is never touched.
///
/// The caller holds a [`acquire_write_permit`] across a write, as the Storage
/// Health writes do, because Storage Device Refresh writes here on demand
/// outside the producers a conversion pauses.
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
      #[cfg(feature = "duckdb-archive")]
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
      #[cfg(not(feature = "duckdb-archive"))]
      NativeOnly::Available(never) => {
        let _ = (rows, sampled_at, date);
        match never {}
      }
    }
  }

  pub async fn delete_old_data(record_retention_days: u32) -> Result<(), DispatchError> {
    match super::native_only_backend().await? {
      NativeOnly::NeedsNativeDatabase => Ok(()),
      #[cfg(feature = "duckdb-archive")]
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
      #[cfg(not(feature = "duckdb-archive"))]
      NativeOnly::Available(never) => {
        let _ = record_retention_days;
        match never {}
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
      #[cfg(feature = "duckdb-archive")]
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
      #[cfg(not(feature = "duckdb-archive"))]
      NativeOnly::Available(never) => {
        let _ = (range, trend_since);
        match never {}
      }
    }
  }

  #[cfg(test)]
  mod tests {
    use super::*;

    /// Nothing in this crate's unit tests selects a native database through
    /// the process-wide boundary, so SQLite answers - in both builds - and
    /// the family stays out of it: the write and the cleanup succeed without
    /// touching anything.
    #[tokio::test]
    async fn while_sqlite_answers_the_family_writes_nothing() {
      assert!(!available().await.unwrap());
      let row = VolumeCapacitySampleRow {
        volume_id: "volume:hmac-sha256:v1:00".to_owned(),
        mount_point: "C:\\".to_owned(),
        total_bytes: 1_000,
        used_bytes: 400,
      };

      record_samples(
        vec![row],
        "2026-12-05T00:00:00Z".parse().unwrap(),
        "2026-12-05".parse().unwrap(),
      )
      .await
      .unwrap();
      delete_old_data(1_095).await.unwrap();
      assert_eq!(
        history(
          crate::volume_capacity::VolumeCapacityHistoryRange::RecordsSince(
            "2026-12-01".parse().unwrap(),
          ),
          "2026-12-01".parse().unwrap(),
        )
        .await
        .unwrap(),
        NativeOnly::NeedsNativeDatabase
      );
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
      #[cfg(feature = "duckdb-archive")]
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
      #[cfg(not(feature = "duckdb-archive"))]
      NativeOnly::Available(never) => {
        let _ = before;
        match never {}
      }
    }
  }

  /// Write one backfilled day's rows, and nothing else.
  pub async fn persist_day(
    summary: &BandPowerFanDaySummary,
  ) -> Result<NativeOnly<()>, DispatchError> {
    match super::native_only_backend().await? {
      NativeOnly::NeedsNativeDatabase => Ok(NativeOnly::NeedsNativeDatabase),
      #[cfg(feature = "duckdb-archive")]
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
      #[cfg(not(feature = "duckdb-archive"))]
      NativeOnly::Available(never) => {
        let _ = summary;
        match never {}
      }
    }
  }

  /// The latest day the projection holds a row for.
  pub async fn max_summarized_date()
  -> Result<NativeOnly<Option<NaiveDate>>, DispatchError> {
    match super::native_only_backend().await? {
      NativeOnly::NeedsNativeDatabase => Ok(NativeOnly::NeedsNativeDatabase),
      #[cfg(feature = "duckdb-archive")]
      NativeOnly::Available(database) => {
        super::super::native_database::cooling_band_power_fan_daily_summary::max_summarized_date(
          &database,
          super::super::native_database::NativeCancellation::new(),
        )
        .await
        .map(NativeOnly::Available)
        .map_err(DispatchError::from)
      }
      #[cfg(not(feature = "duckdb-archive"))]
      NativeOnly::Available(never) => match never {},
    }
  }

  /// Every row of both tables.
  pub async fn select_all() -> Result<NativeOnly<BandPowerFanDaySummary>, DispatchError> {
    match super::native_only_backend().await? {
      NativeOnly::NeedsNativeDatabase => Ok(NativeOnly::NeedsNativeDatabase),
      #[cfg(feature = "duckdb-archive")]
      NativeOnly::Available(database) => {
        super::super::native_database::cooling_band_power_fan_daily_summary::select_all(
          &database,
          super::super::native_database::NativeCancellation::new(),
        )
        .await
        .map(NativeOnly::Available)
        .map_err(DispatchError::from)
      }
      #[cfg(not(feature = "duckdb-archive"))]
      NativeOnly::Available(never) => match never {},
    }
  }

  /// Delete rows older than `retention_days`; nothing to do while SQLite
  /// answers.
  pub async fn delete_old_data(retention_days: u32) -> Result<(), DispatchError> {
    match super::native_only_backend().await? {
      NativeOnly::NeedsNativeDatabase => Ok(()),
      #[cfg(feature = "duckdb-archive")]
      NativeOnly::Available(database) => {
        super::super::native_database::cooling_band_power_fan_daily_summary::delete_old_data(
          &database,
          super::super::native_database::NativeCancellation::new(),
          retention_days,
        )
        .await
        .map_err(DispatchError::from)
      }
      #[cfg(not(feature = "duckdb-archive"))]
      NativeOnly::Available(never) => {
        let _ = retention_days;
        match never {}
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
      #[cfg(feature = "duckdb-archive")]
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
      #[cfg(not(feature = "duckdb-archive"))]
      NativeOnly::Available(never) => {
        let _ = (parts, now);
        match never {}
      }
    }
  }

  pub async fn list() -> Result<NativeOnly<Vec<DetectedChange>>, DispatchError> {
    match super::native_only_backend().await? {
      NativeOnly::NeedsNativeDatabase => Ok(NativeOnly::NeedsNativeDatabase),
      #[cfg(feature = "duckdb-archive")]
      NativeOnly::Available(database) => {
        super::super::native_database::detected_hardware::list(
          &database,
          super::super::native_database::NativeCancellation::new(),
        )
        .await
        .map(NativeOnly::Available)
        .map_err(DispatchError::from)
      }
      #[cfg(not(feature = "duckdb-archive"))]
      NativeOnly::Available(never) => match never {},
    }
  }

  pub async fn dismiss(moment: NaiveDateTime) -> Result<NativeOnly<()>, DispatchError> {
    match super::native_only_backend().await? {
      NativeOnly::NeedsNativeDatabase => Ok(NativeOnly::NeedsNativeDatabase),
      #[cfg(feature = "duckdb-archive")]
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
      #[cfg(not(feature = "duckdb-archive"))]
      NativeOnly::Available(never) => {
        let _ = moment;
        match never {}
      }
    }
  }
}

/// Hardware Change records (#2543), native-only (ADR 0030):
/// `super::native_database::hardware_change` is its only engine. While SQLite
/// answers, and in builds without `duckdb-archive`, every call answers
/// [`NativeOnly::NeedsNativeDatabase`]; SQLite is never touched.
///
/// The rules live in [`crate::hardware_change`], which also holds the
/// [`acquire_write_permit`] across each write.
pub mod hardware_change {
  use super::*;
  use crate::hardware_change::{HardwareChange, HardwareChangeWrite};

  pub async fn list() -> Result<NativeOnly<Vec<HardwareChange>>, DispatchError> {
    match super::native_only_backend().await? {
      NativeOnly::NeedsNativeDatabase => Ok(NativeOnly::NeedsNativeDatabase),
      #[cfg(feature = "duckdb-archive")]
      NativeOnly::Available(database) => {
        super::super::native_database::hardware_change::list(
          &database,
          super::super::native_database::NativeCancellation::new(),
        )
        .await
        .map(NativeOnly::Available)
        .map_err(DispatchError::from)
      }
      #[cfg(not(feature = "duckdb-archive"))]
      NativeOnly::Available(never) => match never {},
    }
  }

  pub async fn record(
    change: HardwareChange,
  ) -> Result<NativeOnly<HardwareChangeWrite>, DispatchError> {
    match super::native_only_backend().await? {
      NativeOnly::NeedsNativeDatabase => Ok(NativeOnly::NeedsNativeDatabase),
      #[cfg(feature = "duckdb-archive")]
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
      #[cfg(not(feature = "duckdb-archive"))]
      NativeOnly::Available(never) => {
        let _ = change;
        match never {}
      }
    }
  }

  pub async fn update(
    original_date: NaiveDate,
    change: HardwareChange,
  ) -> Result<NativeOnly<HardwareChangeWrite>, DispatchError> {
    match super::native_only_backend().await? {
      NativeOnly::NeedsNativeDatabase => Ok(NativeOnly::NeedsNativeDatabase),
      #[cfg(feature = "duckdb-archive")]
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
      #[cfg(not(feature = "duckdb-archive"))]
      NativeOnly::Available(never) => {
        let _ = (original_date, change);
        match never {}
      }
    }
  }

  pub async fn delete(
    date: NaiveDate,
  ) -> Result<NativeOnly<HardwareChangeWrite>, DispatchError> {
    match super::native_only_backend().await? {
      NativeOnly::NeedsNativeDatabase => Ok(NativeOnly::NeedsNativeDatabase),
      #[cfg(feature = "duckdb-archive")]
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
      #[cfg(not(feature = "duckdb-archive"))]
      NativeOnly::Available(never) => {
        let _ = date;
        match never {}
      }
    }
  }
}

/// The Process Stats family: [`super::process_stats`] (SQLite) and
/// [`super::native_database::process_stats`] (native).
pub mod process_stats {
  use super::*;

  #[cfg(not(feature = "duckdb-archive"))]
  pub async fn insert(
    processes: Vec<ProcessStatData>,
    timestamp: DateTime<Utc>,
  ) -> Result<(), DispatchError> {
    super::super::process_stats::insert(processes, timestamp)
      .await
      .map_err(DispatchError::from)
  }

  #[cfg(feature = "duckdb-archive")]
  pub async fn insert(
    processes: Vec<ProcessStatData>,
    timestamp: DateTime<Utc>,
  ) -> Result<(), DispatchError> {
    match super::boundary::resolve_backend().await? {
      super::boundary::Backend::Native(database) => {
        super::super::native_database::process_stats::insert(
          &database,
          super::super::native_database::NativeCancellation::new(),
          processes,
          timestamp,
        )
        .await
        .map_err(DispatchError::from)
      }
      super::boundary::Backend::Sqlite => {
        super::super::process_stats::insert(processes, timestamp)
          .await
          .map_err(DispatchError::from)
      }
    }
  }

  #[cfg(not(feature = "duckdb-archive"))]
  pub async fn delete_old_data(retention_days: u32) -> Result<(), DispatchError> {
    super::super::process_stats::delete_old_data(retention_days)
      .await
      .map_err(DispatchError::from)
  }

  #[cfg(feature = "duckdb-archive")]
  pub async fn delete_old_data(retention_days: u32) -> Result<(), DispatchError> {
    match super::boundary::resolve_backend().await? {
      super::boundary::Backend::Native(database) => {
        super::super::native_database::process_stats::delete_old_data(
          &database,
          super::super::native_database::NativeCancellation::new(),
          retention_days,
        )
        .await
        .map(|_deleted| ())
        .map_err(DispatchError::from)
      }
      super::boundary::Backend::Sqlite => {
        super::super::process_stats::delete_old_data(retention_days)
          .await
          .map_err(DispatchError::from)
      }
    }
  }

  #[cfg(not(feature = "duckdb-archive"))]
  pub async fn select_process_stats(
    start: &str,
    end: &str,
    order_by_cpu_desc: bool,
  ) -> Result<Vec<ProcessStatRecord>, DispatchError> {
    super::super::archive_queries::select_process_stats(start, end, order_by_cpu_desc)
      .await
      .map_err(DispatchError::from)
  }

  #[cfg(feature = "duckdb-archive")]
  pub async fn select_process_stats(
    start: &str,
    end: &str,
    order_by_cpu_desc: bool,
  ) -> Result<Vec<ProcessStatRecord>, DispatchError> {
    match super::boundary::resolve_backend().await? {
      super::boundary::Backend::Native(database) => {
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
      super::boundary::Backend::Sqlite => {
        super::super::archive_queries::select_process_stats(start, end, order_by_cpu_desc)
          .await
          .map_err(DispatchError::from)
      }
    }
  }
}

/// The `DATA_ARCHIVE` family: [`super::hardware_archive`] (SQLite writes),
/// [`super::archive_queries::select_data_archive_series`] (SQLite reads) and
/// [`super::native_database::data_archive`] (native).
pub mod data_archive {
  use super::*;

  #[cfg(not(feature = "duckdb-archive"))]
  pub async fn insert(
    row: HardwareArchiveRow,
    timestamp: DateTime<Utc>,
  ) -> Result<(), DispatchError> {
    super::super::hardware_archive::insert(row, timestamp)
      .await
      .map_err(DispatchError::from)
  }

  #[cfg(feature = "duckdb-archive")]
  pub async fn insert(
    row: HardwareArchiveRow,
    timestamp: DateTime<Utc>,
  ) -> Result<(), DispatchError> {
    match super::boundary::resolve_backend().await? {
      super::boundary::Backend::Native(database) => {
        super::super::native_database::data_archive::insert(
          &database,
          super::super::native_database::NativeCancellation::new(),
          row,
          timestamp,
        )
        .await
        .map_err(DispatchError::from)
      }
      super::boundary::Backend::Sqlite => {
        super::super::hardware_archive::insert(row, timestamp)
          .await
          .map_err(DispatchError::from)
      }
    }
  }

  /// `kept` outlives the Retention Period. While SQLite is authoritative there
  /// is no Hardware Change, so nothing is kept there.
  #[cfg(not(feature = "duckdb-archive"))]
  pub async fn delete_old_data(
    retention_days: u32,
    _kept: &[(DateTime<Utc>, DateTime<Utc>)],
  ) -> Result<(), DispatchError> {
    super::super::hardware_archive::delete_old_data(retention_days)
      .await
      .map_err(DispatchError::from)
  }

  /// `kept` outlives the Retention Period. While SQLite is authoritative there
  /// is no Hardware Change, so nothing is kept there.
  #[cfg(feature = "duckdb-archive")]
  pub async fn delete_old_data(
    retention_days: u32,
    kept: &[(DateTime<Utc>, DateTime<Utc>)],
  ) -> Result<(), DispatchError> {
    match super::boundary::resolve_backend().await? {
      super::boundary::Backend::Native(database) => {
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
      super::boundary::Backend::Sqlite => {
        super::super::hardware_archive::delete_old_data(retention_days)
          .await
          .map_err(DispatchError::from)
      }
    }
  }

  #[cfg(not(feature = "duckdb-archive"))]
  pub async fn select_data_archive_series(
    column: DataArchiveColumn,
    start: &DateTime<Utc>,
    end: &DateTime<Utc>,
    bucket_width_ms: i64,
    bucket_timestamp: ArchiveBucketTimestamp,
  ) -> Result<Vec<ArchiveSeriesPoint>, DispatchError> {
    super::super::archive_queries::select_data_archive_series(
      column,
      start,
      end,
      bucket_width_ms,
      bucket_timestamp,
    )
    .await
    .map_err(DispatchError::from)
  }

  #[cfg(feature = "duckdb-archive")]
  pub async fn select_data_archive_series(
    column: DataArchiveColumn,
    start: &DateTime<Utc>,
    end: &DateTime<Utc>,
    bucket_width_ms: i64,
    bucket_timestamp: ArchiveBucketTimestamp,
  ) -> Result<Vec<ArchiveSeriesPoint>, DispatchError> {
    match super::boundary::resolve_backend().await? {
      super::boundary::Backend::Native(database) => {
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
      super::boundary::Backend::Sqlite => {
        super::super::archive_queries::select_data_archive_series(
          column,
          start,
          end,
          bucket_width_ms,
          bucket_timestamp,
        )
        .await
        .map_err(DispatchError::from)
      }
    }
  }
}

/// The `GPU_DATA_ARCHIVE` family: [`super::gpu_archive`] (SQLite writes),
/// the GPU reads in [`super::archive_queries`], and
/// [`super::native_database::gpu_archive`] (native).
pub mod gpu_archive {
  use super::*;

  #[cfg(not(feature = "duckdb-archive"))]
  pub async fn insert(
    data: GpuData,
    timestamp: DateTime<Utc>,
  ) -> Result<(), DispatchError> {
    super::super::gpu_archive::insert(data, timestamp)
      .await
      .map_err(DispatchError::from)
  }

  #[cfg(feature = "duckdb-archive")]
  pub async fn insert(
    data: GpuData,
    timestamp: DateTime<Utc>,
  ) -> Result<(), DispatchError> {
    match super::boundary::resolve_backend().await? {
      super::boundary::Backend::Native(database) => {
        super::super::native_database::gpu_archive::insert(
          &database,
          super::super::native_database::NativeCancellation::new(),
          data,
          timestamp,
        )
        .await
        .map_err(DispatchError::from)
      }
      super::boundary::Backend::Sqlite => {
        super::super::gpu_archive::insert(data, timestamp)
          .await
          .map_err(DispatchError::from)
      }
    }
  }

  #[cfg(not(feature = "duckdb-archive"))]
  pub async fn delete_old_data(retention_days: u32) -> Result<(), DispatchError> {
    super::super::gpu_archive::delete_old_data(retention_days)
      .await
      .map_err(DispatchError::from)
  }

  #[cfg(feature = "duckdb-archive")]
  pub async fn delete_old_data(retention_days: u32) -> Result<(), DispatchError> {
    match super::boundary::resolve_backend().await? {
      super::boundary::Backend::Native(database) => {
        super::super::native_database::gpu_archive::delete_old_data(
          &database,
          super::super::native_database::NativeCancellation::new(),
          retention_days,
        )
        .await
        .map(|_deleted| ())
        .map_err(DispatchError::from)
      }
      super::boundary::Backend::Sqlite => {
        super::super::gpu_archive::delete_old_data(retention_days)
          .await
          .map_err(DispatchError::from)
      }
    }
  }

  #[cfg(not(feature = "duckdb-archive"))]
  pub async fn rename_gpu_name(from: &str, to: &str) -> Result<u64, DispatchError> {
    super::super::gpu_archive::rename_gpu_name(from, to)
      .await
      .map_err(DispatchError::from)
  }

  #[cfg(feature = "duckdb-archive")]
  pub async fn rename_gpu_name(from: &str, to: &str) -> Result<u64, DispatchError> {
    match super::boundary::resolve_backend().await? {
      super::boundary::Backend::Native(database) => {
        super::super::native_database::gpu_archive::rename_gpu_name(
          &database,
          super::super::native_database::NativeCancellation::new(),
          from,
          to,
        )
        .await
        .map_err(DispatchError::from)
      }
      super::boundary::Backend::Sqlite => {
        super::super::gpu_archive::rename_gpu_name(from, to)
          .await
          .map_err(DispatchError::from)
      }
    }
  }

  #[cfg(not(feature = "duckdb-archive"))]
  pub async fn select_gpu_archive_series(
    column: GpuArchiveColumn,
    gpu_name: &str,
    start: &DateTime<Utc>,
    end: &DateTime<Utc>,
    bucket_width_ms: i64,
    bucket_timestamp: ArchiveBucketTimestamp,
  ) -> Result<Vec<ArchiveSeriesPoint>, DispatchError> {
    super::super::archive_queries::select_gpu_archive_series(
      column,
      gpu_name,
      start,
      end,
      bucket_width_ms,
      bucket_timestamp,
    )
    .await
    .map_err(DispatchError::from)
  }

  #[cfg(feature = "duckdb-archive")]
  pub async fn select_gpu_archive_series(
    column: GpuArchiveColumn,
    gpu_name: &str,
    start: &DateTime<Utc>,
    end: &DateTime<Utc>,
    bucket_width_ms: i64,
    bucket_timestamp: ArchiveBucketTimestamp,
  ) -> Result<Vec<ArchiveSeriesPoint>, DispatchError> {
    match super::boundary::resolve_backend().await? {
      super::boundary::Backend::Native(database) => {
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
      super::boundary::Backend::Sqlite => {
        super::super::archive_queries::select_gpu_archive_series(
          column,
          gpu_name,
          start,
          end,
          bucket_width_ms,
          bucket_timestamp,
        )
        .await
        .map_err(DispatchError::from)
      }
    }
  }

  #[cfg(not(feature = "duckdb-archive"))]
  pub async fn select_gpu_names() -> Result<Vec<String>, DispatchError> {
    super::super::archive_queries::select_gpu_names()
      .await
      .map_err(DispatchError::from)
  }

  #[cfg(feature = "duckdb-archive")]
  pub async fn select_gpu_names() -> Result<Vec<String>, DispatchError> {
    match super::boundary::resolve_backend().await? {
      super::boundary::Backend::Native(database) => {
        super::super::native_database::gpu_archive::select_gpu_names(
          &database,
          super::super::native_database::NativeCancellation::new(),
        )
        .await
        .map_err(DispatchError::from)
      }
      super::boundary::Backend::Sqlite => {
        super::super::archive_queries::select_gpu_names()
          .await
          .map_err(DispatchError::from)
      }
    }
  }
}

/// The `AMBIENT_ARCHIVE` family: [`super::ambient_archive`] (SQLite writes),
/// the ambient read in [`super::archive_queries`], and
/// [`super::native_database::ambient_archive`] (native).
pub mod ambient_archive {
  use super::*;

  #[cfg(not(feature = "duckdb-archive"))]
  pub async fn insert(
    rows: Vec<AmbientData>,
    timestamp: DateTime<Utc>,
  ) -> Result<(), DispatchError> {
    super::super::ambient_archive::insert(rows, timestamp)
      .await
      .map_err(DispatchError::from)
  }

  #[cfg(feature = "duckdb-archive")]
  pub async fn insert(
    rows: Vec<AmbientData>,
    timestamp: DateTime<Utc>,
  ) -> Result<(), DispatchError> {
    match super::boundary::resolve_backend().await? {
      super::boundary::Backend::Native(database) => {
        super::super::native_database::ambient_archive::insert(
          &database,
          super::super::native_database::NativeCancellation::new(),
          rows,
          timestamp,
        )
        .await
        .map_err(DispatchError::from)
      }
      super::boundary::Backend::Sqlite => {
        super::super::ambient_archive::insert(rows, timestamp)
          .await
          .map_err(DispatchError::from)
      }
    }
  }

  /// `kept` outlives the Retention Period. While SQLite is authoritative there
  /// is no Hardware Change, so nothing is kept there.
  #[cfg(not(feature = "duckdb-archive"))]
  pub async fn delete_old_data(
    retention_days: u32,
    _kept: &[(DateTime<Utc>, DateTime<Utc>)],
  ) -> Result<(), DispatchError> {
    super::super::ambient_archive::delete_old_data(retention_days)
      .await
      .map_err(DispatchError::from)
  }

  /// `kept` outlives the Retention Period. While SQLite is authoritative there
  /// is no Hardware Change, so nothing is kept there.
  #[cfg(feature = "duckdb-archive")]
  pub async fn delete_old_data(
    retention_days: u32,
    kept: &[(DateTime<Utc>, DateTime<Utc>)],
  ) -> Result<(), DispatchError> {
    match super::boundary::resolve_backend().await? {
      super::boundary::Backend::Native(database) => {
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
      super::boundary::Backend::Sqlite => {
        super::super::ambient_archive::delete_old_data(retention_days)
          .await
          .map_err(DispatchError::from)
      }
    }
  }

  #[cfg(not(feature = "duckdb-archive"))]
  pub async fn select_ambient_archive_series(
    start: &DateTime<Utc>,
    end: &DateTime<Utc>,
    bucket_width_ms: i64,
    bucket_timestamp: ArchiveBucketTimestamp,
  ) -> Result<AmbientArchiveSeries, DispatchError> {
    super::super::archive_queries::select_ambient_archive_series(
      start,
      end,
      bucket_width_ms,
      bucket_timestamp,
    )
    .await
    .map_err(DispatchError::from)
  }

  #[cfg(feature = "duckdb-archive")]
  pub async fn select_ambient_archive_series(
    start: &DateTime<Utc>,
    end: &DateTime<Utc>,
    bucket_width_ms: i64,
    bucket_timestamp: ArchiveBucketTimestamp,
  ) -> Result<AmbientArchiveSeries, DispatchError> {
    match super::boundary::resolve_backend().await? {
      super::boundary::Backend::Native(database) => {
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
      super::boundary::Backend::Sqlite => {
        super::super::archive_queries::select_ambient_archive_series(
          start,
          end,
          bucket_width_ms,
          bucket_timestamp,
        )
        .await
        .map_err(DispatchError::from)
      }
    }
  }
}

/// The `FAN_ARCHIVE` family: [`super::fan_archive`] (SQLite writes and
/// retention), the fan read in [`super::archive_queries`], and
/// [`super::native_database::fan_archive`] (native).
pub mod fan_archive {
  use super::*;

  #[cfg(not(feature = "duckdb-archive"))]
  pub async fn insert(
    rows: Vec<FanArchiveRow>,
    timestamp: DateTime<Utc>,
  ) -> Result<(), DispatchError> {
    super::super::fan_archive::insert(rows, timestamp)
      .await
      .map_err(DispatchError::from)
  }

  #[cfg(feature = "duckdb-archive")]
  pub async fn insert(
    rows: Vec<FanArchiveRow>,
    timestamp: DateTime<Utc>,
  ) -> Result<(), DispatchError> {
    match super::boundary::resolve_backend().await? {
      super::boundary::Backend::Native(database) => {
        super::super::native_database::fan_archive::insert(
          &database,
          super::super::native_database::NativeCancellation::new(),
          rows,
          timestamp,
        )
        .await
        .map_err(DispatchError::from)
      }
      super::boundary::Backend::Sqlite => {
        super::super::fan_archive::insert(rows, timestamp)
          .await
          .map_err(DispatchError::from)
      }
    }
  }

  /// `kept` outlives the Retention Period. While SQLite is authoritative there
  /// is no Hardware Change, so nothing is kept there.
  #[cfg(not(feature = "duckdb-archive"))]
  pub async fn delete_old_data(
    retention_days: u32,
    _kept: &[(DateTime<Utc>, DateTime<Utc>)],
  ) -> Result<(), DispatchError> {
    super::super::fan_archive::delete_old_data(retention_days)
      .await
      .map_err(DispatchError::from)
  }

  /// `kept` outlives the Retention Period. While SQLite is authoritative there
  /// is no Hardware Change, so nothing is kept there.
  #[cfg(feature = "duckdb-archive")]
  pub async fn delete_old_data(
    retention_days: u32,
    kept: &[(DateTime<Utc>, DateTime<Utc>)],
  ) -> Result<(), DispatchError> {
    match super::boundary::resolve_backend().await? {
      super::boundary::Backend::Native(database) => {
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
      super::boundary::Backend::Sqlite => {
        super::super::fan_archive::delete_old_data(retention_days)
          .await
          .map_err(DispatchError::from)
      }
    }
  }

  #[cfg(not(feature = "duckdb-archive"))]
  pub async fn select_fan_archive_series(
    start: &DateTime<Utc>,
    end: &DateTime<Utc>,
    bucket_width_ms: i64,
    bucket_timestamp: ArchiveBucketTimestamp,
  ) -> Result<Vec<FanArchiveSeries>, DispatchError> {
    super::super::archive_queries::select_fan_archive_series(
      start,
      end,
      bucket_width_ms,
      bucket_timestamp,
    )
    .await
    .map_err(DispatchError::from)
  }

  #[cfg(feature = "duckdb-archive")]
  pub async fn select_fan_archive_series(
    start: &DateTime<Utc>,
    end: &DateTime<Utc>,
    bucket_width_ms: i64,
    bucket_timestamp: ArchiveBucketTimestamp,
  ) -> Result<Vec<FanArchiveSeries>, DispatchError> {
    match super::boundary::resolve_backend().await? {
      super::boundary::Backend::Native(database) => {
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
      super::boundary::Backend::Sqlite => {
        super::super::archive_queries::select_fan_archive_series(
          start,
          end,
          bucket_width_ms,
          bucket_timestamp,
        )
        .await
        .map_err(DispatchError::from)
      }
    }
  }

  /// The daily rollup's own per-day range read (#2022).
  #[cfg(not(feature = "duckdb-archive"))]
  pub async fn select_fan_minutes_for_range(
    start: &DateTime<Utc>,
    end: &DateTime<Utc>,
  ) -> Result<Vec<FanArchiveMinuteSample>, DispatchError> {
    super::super::fan_archive::select_fan_minutes_for_range(start, end)
      .await
      .map_err(DispatchError::from)
  }

  #[cfg(feature = "duckdb-archive")]
  pub async fn select_fan_minutes_for_range(
    start: &DateTime<Utc>,
    end: &DateTime<Utc>,
  ) -> Result<Vec<FanArchiveMinuteSample>, DispatchError> {
    match super::boundary::resolve_backend().await? {
      super::boundary::Backend::Native(database) => {
        super::super::native_database::fan_archive::select_fan_minutes_for_range(
          &database,
          super::super::native_database::NativeCancellation::new(),
          start,
          end,
        )
        .await
        .map_err(DispatchError::from)
      }
      super::boundary::Backend::Sqlite => {
        super::super::fan_archive::select_fan_minutes_for_range(start, end)
          .await
          .map_err(DispatchError::from)
      }
    }
  }

  #[cfg(not(feature = "duckdb-archive"))]
  pub async fn has_any_reading() -> Result<bool, DispatchError> {
    super::super::fan_archive::has_any_reading()
      .await
      .map_err(DispatchError::from)
  }

  #[cfg(feature = "duckdb-archive")]
  pub async fn has_any_reading() -> Result<bool, DispatchError> {
    match super::boundary::resolve_backend().await? {
      super::boundary::Backend::Native(database) => {
        super::super::native_database::fan_archive::has_any_reading(
          &database,
          super::super::native_database::NativeCancellation::new(),
        )
        .await
        .map_err(DispatchError::from)
      }
      super::boundary::Backend::Sqlite => super::super::fan_archive::has_any_reading()
        .await
        .map_err(DispatchError::from),
    }
  }

  #[cfg(not(feature = "duckdb-archive"))]
  pub async fn max_fan_archive_timestamp_before(
    before: &DateTime<Utc>,
  ) -> Result<Option<DateTime<Utc>>, DispatchError> {
    super::super::fan_archive::max_fan_archive_timestamp_before(before)
      .await
      .map_err(DispatchError::from)
  }

  #[cfg(feature = "duckdb-archive")]
  pub async fn max_fan_archive_timestamp_before(
    before: &DateTime<Utc>,
  ) -> Result<Option<DateTime<Utc>>, DispatchError> {
    match super::boundary::resolve_backend().await? {
      super::boundary::Backend::Native(database) => {
        super::super::native_database::fan_archive::max_fan_archive_timestamp_before(
          &database,
          super::super::native_database::NativeCancellation::new(),
          before,
        )
        .await
        .map_err(DispatchError::from)
      }
      super::boundary::Backend::Sqlite => {
        super::super::fan_archive::max_fan_archive_timestamp_before(before)
          .await
          .map_err(DispatchError::from)
      }
    }
  }
}

/// The `cooling_daily_summary` family: [`super::cooling_daily_summary`]
/// (SQLite) and [`super::native_database::cooling_daily_summary`] (native).
pub mod cooling_daily_summary {
  use super::*;

  #[cfg(not(feature = "duckdb-archive"))]
  pub async fn select_archive_minutes_for_range(
    start: &DateTime<Utc>,
    end: &DateTime<Utc>,
  ) -> Result<Vec<ArchiveMinuteSample>, DispatchError> {
    super::super::cooling_daily_summary::select_archive_minutes_for_range(start, end)
      .await
      .map_err(DispatchError::from)
  }

  #[cfg(feature = "duckdb-archive")]
  pub async fn select_archive_minutes_for_range(
    start: &DateTime<Utc>,
    end: &DateTime<Utc>,
  ) -> Result<Vec<ArchiveMinuteSample>, DispatchError> {
    match super::boundary::resolve_backend().await? {
      super::boundary::Backend::Native(database) => {
        super::super::native_database::cooling_daily_summary::select_archive_minutes_for_range(
          &database,
          super::super::native_database::NativeCancellation::new(),
          start,
          end,
        )
        .await
        .map_err(DispatchError::from)
      }
      super::boundary::Backend::Sqlite => super::super::cooling_daily_summary::select_archive_minutes_for_range(
        start, end,
      )
      .await
      .map_err(DispatchError::from),
    }
  }

  #[cfg(not(feature = "duckdb-archive"))]
  pub async fn max_summarized_date() -> Result<Option<NaiveDate>, DispatchError> {
    super::super::cooling_daily_summary::max_summarized_date()
      .await
      .map_err(DispatchError::from)
  }

  #[cfg(feature = "duckdb-archive")]
  pub async fn max_summarized_date() -> Result<Option<NaiveDate>, DispatchError> {
    match super::boundary::resolve_backend().await? {
      super::boundary::Backend::Native(database) => {
        super::super::native_database::cooling_daily_summary::max_summarized_date(
          &database,
          super::super::native_database::NativeCancellation::new(),
        )
        .await
        .map_err(DispatchError::from)
      }
      super::boundary::Backend::Sqlite => {
        super::super::cooling_daily_summary::max_summarized_date()
          .await
          .map_err(DispatchError::from)
      }
    }
  }

  #[cfg(not(feature = "duckdb-archive"))]
  pub async fn max_pairable_summarized_date() -> Result<Option<NaiveDate>, DispatchError>
  {
    super::super::cooling_daily_summary::max_pairable_summarized_date()
      .await
      .map_err(DispatchError::from)
  }

  #[cfg(feature = "duckdb-archive")]
  pub async fn max_pairable_summarized_date() -> Result<Option<NaiveDate>, DispatchError>
  {
    match super::boundary::resolve_backend().await? {
      super::boundary::Backend::Native(database) => {
        super::super::native_database::cooling_daily_summary::max_pairable_summarized_date(
          &database,
          super::super::native_database::NativeCancellation::new(),
        )
        .await
        .map_err(DispatchError::from)
      }
      super::boundary::Backend::Sqlite => super::super::cooling_daily_summary::max_pairable_summarized_date()
        .await
        .map_err(DispatchError::from),
    }
  }

  #[cfg(not(feature = "duckdb-archive"))]
  pub async fn max_powered_summarized_date() -> Result<Option<NaiveDate>, DispatchError> {
    super::super::cooling_daily_summary::max_powered_summarized_date()
      .await
      .map_err(DispatchError::from)
  }

  #[cfg(feature = "duckdb-archive")]
  pub async fn max_powered_summarized_date() -> Result<Option<NaiveDate>, DispatchError> {
    match super::boundary::resolve_backend().await? {
      super::boundary::Backend::Native(database) => {
        super::super::native_database::cooling_daily_summary::max_powered_summarized_date(
          &database,
          super::super::native_database::NativeCancellation::new(),
        )
        .await
        .map_err(DispatchError::from)
      }
      super::boundary::Backend::Sqlite => {
        super::super::cooling_daily_summary::max_powered_summarized_date()
          .await
          .map_err(DispatchError::from)
      }
    }
  }

  #[cfg(not(feature = "duckdb-archive"))]
  pub async fn earliest_archived_timestamp()
  -> Result<Option<DateTime<Utc>>, DispatchError> {
    super::super::cooling_daily_summary::earliest_archived_timestamp()
      .await
      .map_err(DispatchError::from)
  }

  #[cfg(feature = "duckdb-archive")]
  pub async fn earliest_archived_timestamp()
  -> Result<Option<DateTime<Utc>>, DispatchError> {
    match super::boundary::resolve_backend().await? {
      super::boundary::Backend::Native(database) => {
        super::super::native_database::cooling_daily_summary::earliest_archived_timestamp(
          &database,
          super::super::native_database::NativeCancellation::new(),
        )
        .await
        .map_err(DispatchError::from)
      }
      super::boundary::Backend::Sqlite => {
        super::super::cooling_daily_summary::earliest_archived_timestamp()
          .await
          .map_err(DispatchError::from)
      }
    }
  }

  #[cfg(not(feature = "duckdb-archive"))]
  pub async fn max_powered_archive_timestamp_before(
    before: &DateTime<Utc>,
  ) -> Result<Option<DateTime<Utc>>, DispatchError> {
    super::super::cooling_daily_summary::max_powered_archive_timestamp_before(before)
      .await
      .map_err(DispatchError::from)
  }

  #[cfg(feature = "duckdb-archive")]
  pub async fn max_powered_archive_timestamp_before(
    before: &DateTime<Utc>,
  ) -> Result<Option<DateTime<Utc>>, DispatchError> {
    match super::boundary::resolve_backend().await? {
      super::boundary::Backend::Native(database) => {
        super::super::native_database::cooling_daily_summary::max_powered_archive_timestamp_before(
          &database,
          super::super::native_database::NativeCancellation::new(),
          before,
        )
        .await
        .map_err(DispatchError::from)
      }
      super::boundary::Backend::Sqlite => super::super::cooling_daily_summary::max_powered_archive_timestamp_before(
        before,
      )
      .await
      .map_err(DispatchError::from),
    }
  }

  #[cfg(not(feature = "duckdb-archive"))]
  pub async fn select_daily_idle_samples() -> Result<Vec<DailyIdleSample>, DispatchError>
  {
    super::super::cooling_daily_summary::select_daily_idle_samples()
      .await
      .map_err(DispatchError::from)
  }

  #[cfg(feature = "duckdb-archive")]
  pub async fn select_daily_idle_samples() -> Result<Vec<DailyIdleSample>, DispatchError>
  {
    match super::boundary::resolve_backend().await? {
      super::boundary::Backend::Native(database) => {
        super::super::native_database::cooling_daily_summary::select_daily_idle_samples(
          &database,
          super::super::native_database::NativeCancellation::new(),
        )
        .await
        .map_err(DispatchError::from)
      }
      super::boundary::Backend::Sqlite => {
        super::super::cooling_daily_summary::select_daily_idle_samples()
          .await
          .map_err(DispatchError::from)
      }
    }
  }

  #[cfg(not(feature = "duckdb-archive"))]
  pub async fn select_all_daily_cooling_summaries()
  -> Result<Vec<DailyCoolingSummary>, DispatchError> {
    super::super::cooling_daily_summary::select_all_daily_cooling_summaries()
      .await
      .map_err(DispatchError::from)
  }

  #[cfg(feature = "duckdb-archive")]
  pub async fn select_all_daily_cooling_summaries()
  -> Result<Vec<DailyCoolingSummary>, DispatchError> {
    match super::boundary::resolve_backend().await? {
      super::boundary::Backend::Native(database) => {
        super::super::native_database::cooling_daily_summary::select_all_daily_cooling_summaries(
          &database,
          super::super::native_database::NativeCancellation::new(),
        )
        .await
        .map_err(DispatchError::from)
      }
      super::boundary::Backend::Sqlite => super::super::cooling_daily_summary::select_all_daily_cooling_summaries()
        .await
        .map_err(DispatchError::from),
    }
  }

  #[cfg(not(feature = "duckdb-archive"))]
  pub async fn delete_old_data(
    retention_days: u32,
    preserved_windows: &[(NaiveDate, NaiveDate)],
  ) -> Result<(), DispatchError> {
    super::super::cooling_daily_summary::delete_old_data(
      retention_days,
      preserved_windows,
    )
    .await
    .map_err(DispatchError::from)
  }

  #[cfg(feature = "duckdb-archive")]
  pub async fn delete_old_data(
    retention_days: u32,
    preserved_windows: &[(NaiveDate, NaiveDate)],
  ) -> Result<(), DispatchError> {
    match super::boundary::resolve_backend().await? {
      super::boundary::Backend::Native(database) => {
        super::super::native_database::cooling_daily_summary::delete_old_data(
          &database,
          super::super::native_database::NativeCancellation::new(),
          retention_days,
          preserved_windows,
        )
        .await
        .map_err(DispatchError::from)
      }
      super::boundary::Backend::Sqlite => {
        super::super::cooling_daily_summary::delete_old_data(
          retention_days,
          preserved_windows,
        )
        .await
        .map_err(DispatchError::from)
      }
    }
  }
}

/// The `cooling_hourly_summary` family: [`super::cooling_hourly_summary`]
/// (SQLite) and [`super::native_database::cooling_hourly_summary`] (native).
pub mod cooling_hourly_summary {
  use super::*;

  #[cfg(not(feature = "duckdb-archive"))]
  pub async fn select_hours_in_date_range(
    start_date: NaiveDate,
    end_date: NaiveDate,
  ) -> Result<Vec<HourlyCoolingSummary>, DispatchError> {
    super::super::cooling_hourly_summary::select_hours_in_date_range(start_date, end_date)
      .await
      .map_err(DispatchError::from)
  }

  #[cfg(feature = "duckdb-archive")]
  pub async fn select_hours_in_date_range(
    start_date: NaiveDate,
    end_date: NaiveDate,
  ) -> Result<Vec<HourlyCoolingSummary>, DispatchError> {
    match super::boundary::resolve_backend().await? {
      super::boundary::Backend::Native(database) => {
        super::super::native_database::cooling_hourly_summary::select_hours_in_date_range(
          &database,
          super::super::native_database::NativeCancellation::new(),
          start_date,
          end_date,
        )
        .await
        .map_err(DispatchError::from)
      }
      super::boundary::Backend::Sqlite => {
        super::super::cooling_hourly_summary::select_hours_in_date_range(
          start_date, end_date,
        )
        .await
        .map_err(DispatchError::from)
      }
    }
  }

  #[cfg(not(feature = "duckdb-archive"))]
  pub async fn max_summarized_date() -> Result<Option<NaiveDate>, DispatchError> {
    super::super::cooling_hourly_summary::max_summarized_date()
      .await
      .map_err(DispatchError::from)
  }

  #[cfg(feature = "duckdb-archive")]
  pub async fn max_summarized_date() -> Result<Option<NaiveDate>, DispatchError> {
    match super::boundary::resolve_backend().await? {
      super::boundary::Backend::Native(database) => {
        super::super::native_database::cooling_hourly_summary::max_summarized_date(
          &database,
          super::super::native_database::NativeCancellation::new(),
        )
        .await
        .map_err(DispatchError::from)
      }
      super::boundary::Backend::Sqlite => {
        super::super::cooling_hourly_summary::max_summarized_date()
          .await
          .map_err(DispatchError::from)
      }
    }
  }

  #[cfg(not(feature = "duckdb-archive"))]
  pub async fn delete_old_data(
    retention_days: u32,
    preserved_windows: &[(NaiveDate, NaiveDate)],
  ) -> Result<(), DispatchError> {
    super::super::cooling_hourly_summary::delete_old_data(
      retention_days,
      preserved_windows,
    )
    .await
    .map_err(DispatchError::from)
  }

  #[cfg(feature = "duckdb-archive")]
  pub async fn delete_old_data(
    retention_days: u32,
    preserved_windows: &[(NaiveDate, NaiveDate)],
  ) -> Result<(), DispatchError> {
    match super::boundary::resolve_backend().await? {
      super::boundary::Backend::Native(database) => {
        super::super::native_database::cooling_hourly_summary::delete_old_data(
          &database,
          super::super::native_database::NativeCancellation::new(),
          retention_days,
          preserved_windows,
        )
        .await
        .map_err(DispatchError::from)
      }
      super::boundary::Backend::Sqlite => {
        super::super::cooling_hourly_summary::delete_old_data(
          retention_days,
          preserved_windows,
        )
        .await
        .map_err(DispatchError::from)
      }
    }
  }
}

/// The `cooling_fan_daily_summary` family: [`super::cooling_fan_daily_summary`]
/// (SQLite) and [`super::native_database::cooling_fan_daily_summary`] (native).
pub mod cooling_fan_daily_summary {
  use super::*;

  #[cfg(not(feature = "duckdb-archive"))]
  pub async fn max_summarized_date() -> Result<Option<NaiveDate>, DispatchError> {
    super::super::cooling_fan_daily_summary::max_summarized_date()
      .await
      .map_err(DispatchError::from)
  }

  #[cfg(feature = "duckdb-archive")]
  pub async fn max_summarized_date() -> Result<Option<NaiveDate>, DispatchError> {
    match super::boundary::resolve_backend().await? {
      super::boundary::Backend::Native(database) => {
        super::super::native_database::cooling_fan_daily_summary::max_summarized_date(
          &database,
          super::super::native_database::NativeCancellation::new(),
        )
        .await
        .map_err(DispatchError::from)
      }
      super::boundary::Backend::Sqlite => {
        super::super::cooling_fan_daily_summary::max_summarized_date()
          .await
          .map_err(DispatchError::from)
      }
    }
  }

  #[cfg(not(feature = "duckdb-archive"))]
  pub async fn select_all_fan_daily_summaries()
  -> Result<Vec<FanDailySummary>, DispatchError> {
    super::super::cooling_fan_daily_summary::select_all_fan_daily_summaries()
      .await
      .map_err(DispatchError::from)
  }

  #[cfg(feature = "duckdb-archive")]
  pub async fn select_all_fan_daily_summaries()
  -> Result<Vec<FanDailySummary>, DispatchError> {
    match super::boundary::resolve_backend().await? {
      super::boundary::Backend::Native(database) => {
        super::super::native_database::cooling_fan_daily_summary::select_all_fan_daily_summaries(
          &database,
          super::super::native_database::NativeCancellation::new(),
        )
        .await
        .map_err(DispatchError::from)
      }
      super::boundary::Backend::Sqlite => super::super::cooling_fan_daily_summary::select_all_fan_daily_summaries()
        .await
        .map_err(DispatchError::from),
    }
  }

  #[cfg(not(feature = "duckdb-archive"))]
  pub async fn delete_old_data(retention_days: u32) -> Result<(), DispatchError> {
    super::super::cooling_fan_daily_summary::delete_old_data(retention_days)
      .await
      .map_err(DispatchError::from)
  }

  #[cfg(feature = "duckdb-archive")]
  pub async fn delete_old_data(retention_days: u32) -> Result<(), DispatchError> {
    match super::boundary::resolve_backend().await? {
      super::boundary::Backend::Native(database) => {
        super::super::native_database::cooling_fan_daily_summary::delete_old_data(
          &database,
          super::super::native_database::NativeCancellation::new(),
          retention_days,
        )
        .await
        .map_err(DispatchError::from)
      }
      super::boundary::Backend::Sqlite => {
        super::super::cooling_fan_daily_summary::delete_old_data(retention_days)
          .await
          .map_err(DispatchError::from)
      }
    }
  }
}

/// The `cooling_thermal_delta_daily_summary` family:
/// [`super::cooling_thermal_delta_daily_summary`] (SQLite) and
/// [`super::native_database::cooling_thermal_delta_daily_summary`] (native).
pub mod cooling_thermal_delta_daily_summary {
  use super::*;

  #[cfg(not(feature = "duckdb-archive"))]
  pub async fn select_thermal_delta_minutes_for_range(
    start: &DateTime<Utc>,
    end: &DateTime<Utc>,
  ) -> Result<Vec<ThermalDeltaMinuteSample>, DispatchError> {
    super::super::cooling_thermal_delta_daily_summary::select_thermal_delta_minutes_for_range(
      start, end,
    )
    .await
    .map_err(DispatchError::from)
  }

  #[cfg(feature = "duckdb-archive")]
  pub async fn select_thermal_delta_minutes_for_range(
    start: &DateTime<Utc>,
    end: &DateTime<Utc>,
  ) -> Result<Vec<ThermalDeltaMinuteSample>, DispatchError> {
    match super::boundary::resolve_backend().await? {
      super::boundary::Backend::Native(database) => {
        super::super::native_database::cooling_thermal_delta_daily_summary::select_thermal_delta_minutes_for_range(
          &database,
          super::super::native_database::NativeCancellation::new(),
          start,
          end,
        )
        .await
        .map_err(DispatchError::from)
      }
      super::boundary::Backend::Sqlite => super::super::cooling_thermal_delta_daily_summary::select_thermal_delta_minutes_for_range(
        start, end,
      )
      .await
      .map_err(DispatchError::from),
    }
  }

  #[cfg(not(feature = "duckdb-archive"))]
  pub async fn max_summarized_date() -> Result<Option<NaiveDate>, DispatchError> {
    super::super::cooling_thermal_delta_daily_summary::max_summarized_date()
      .await
      .map_err(DispatchError::from)
  }

  #[cfg(feature = "duckdb-archive")]
  pub async fn max_summarized_date() -> Result<Option<NaiveDate>, DispatchError> {
    match super::boundary::resolve_backend().await? {
      super::boundary::Backend::Native(database) => {
        super::super::native_database::cooling_thermal_delta_daily_summary::max_summarized_date(
          &database,
          super::super::native_database::NativeCancellation::new(),
        )
        .await
        .map_err(DispatchError::from)
      }
      super::boundary::Backend::Sqlite => super::super::cooling_thermal_delta_daily_summary::max_summarized_date()
        .await
        .map_err(DispatchError::from),
    }
  }

  #[cfg(not(feature = "duckdb-archive"))]
  pub async fn max_pairable_ambient_archive_timestamp_before(
    before: &DateTime<Utc>,
  ) -> Result<Option<DateTime<Utc>>, DispatchError> {
    super::super::cooling_thermal_delta_daily_summary::max_pairable_ambient_archive_timestamp_before(
      before,
    )
    .await
    .map_err(DispatchError::from)
  }

  #[cfg(feature = "duckdb-archive")]
  pub async fn max_pairable_ambient_archive_timestamp_before(
    before: &DateTime<Utc>,
  ) -> Result<Option<DateTime<Utc>>, DispatchError> {
    match super::boundary::resolve_backend().await? {
      super::boundary::Backend::Native(database) => {
        super::super::native_database::cooling_thermal_delta_daily_summary::max_pairable_ambient_archive_timestamp_before(
          &database,
          super::super::native_database::NativeCancellation::new(),
          before,
        )
        .await
        .map_err(DispatchError::from)
      }
      super::boundary::Backend::Sqlite => super::super::cooling_thermal_delta_daily_summary::max_pairable_ambient_archive_timestamp_before(
        before,
      )
      .await
      .map_err(DispatchError::from),
    }
  }

  #[cfg(not(feature = "duckdb-archive"))]
  pub async fn select_all_thermal_delta_daily_summaries()
  -> Result<Vec<ThermalDeltaDailySummary>, DispatchError> {
    super::super::cooling_thermal_delta_daily_summary::select_all_thermal_delta_daily_summaries()
      .await
      .map_err(DispatchError::from)
  }

  #[cfg(feature = "duckdb-archive")]
  pub async fn select_all_thermal_delta_daily_summaries()
  -> Result<Vec<ThermalDeltaDailySummary>, DispatchError> {
    match super::boundary::resolve_backend().await? {
      super::boundary::Backend::Native(database) => {
        super::super::native_database::cooling_thermal_delta_daily_summary::select_all_thermal_delta_daily_summaries(
          &database,
          super::super::native_database::NativeCancellation::new(),
        )
        .await
        .map_err(DispatchError::from)
      }
      super::boundary::Backend::Sqlite => super::super::cooling_thermal_delta_daily_summary::select_all_thermal_delta_daily_summaries()
        .await
        .map_err(DispatchError::from),
    }
  }

  #[cfg(not(feature = "duckdb-archive"))]
  pub async fn delete_old_data(
    retention_days: u32,
    preserved_windows: &[(NaiveDate, NaiveDate)],
  ) -> Result<(), DispatchError> {
    super::super::cooling_thermal_delta_daily_summary::delete_old_data(
      retention_days,
      preserved_windows,
    )
    .await
    .map_err(DispatchError::from)
  }

  #[cfg(feature = "duckdb-archive")]
  pub async fn delete_old_data(
    retention_days: u32,
    preserved_windows: &[(NaiveDate, NaiveDate)],
  ) -> Result<(), DispatchError> {
    match super::boundary::resolve_backend().await? {
      super::boundary::Backend::Native(database) => super::super::native_database::cooling_thermal_delta_daily_summary::delete_old_data(
        &database,
        super::super::native_database::NativeCancellation::new(),
        retention_days,
        preserved_windows,
      )
      .await
      .map_err(DispatchError::from),
      super::boundary::Backend::Sqlite => super::super::cooling_thermal_delta_daily_summary::delete_old_data(
        retention_days,
        preserved_windows,
      )
      .await
      .map_err(DispatchError::from),
    }
  }
}

/// The `cooling_covariate_daily_summary` family:
/// [`super::cooling_covariate_daily_summary`] (SQLite) and
/// [`super::native_database::cooling_covariate_daily_summary`] (native).
pub mod cooling_covariate_daily_summary {
  use super::*;

  #[cfg(not(feature = "duckdb-archive"))]
  pub async fn max_summarized_date() -> Result<Option<NaiveDate>, DispatchError> {
    super::super::cooling_covariate_daily_summary::max_summarized_date()
      .await
      .map_err(DispatchError::from)
  }

  #[cfg(feature = "duckdb-archive")]
  pub async fn max_summarized_date() -> Result<Option<NaiveDate>, DispatchError> {
    match super::boundary::resolve_backend().await? {
      super::boundary::Backend::Native(database) => {
        super::super::native_database::cooling_covariate_daily_summary::max_summarized_date(
          &database,
          super::super::native_database::NativeCancellation::new(),
        )
        .await
        .map_err(DispatchError::from)
      }
      super::boundary::Backend::Sqlite => super::super::cooling_covariate_daily_summary::max_summarized_date()
        .await
        .map_err(DispatchError::from),
    }
  }

  #[cfg(not(feature = "duckdb-archive"))]
  pub async fn max_classifiable_pairable_ambient_archive_timestamp_before(
    before: &DateTime<Utc>,
  ) -> Result<Option<DateTime<Utc>>, DispatchError> {
    super::super::cooling_covariate_daily_summary::max_classifiable_pairable_ambient_archive_timestamp_before(
      before,
    )
    .await
    .map_err(DispatchError::from)
  }

  #[cfg(feature = "duckdb-archive")]
  pub async fn max_classifiable_pairable_ambient_archive_timestamp_before(
    before: &DateTime<Utc>,
  ) -> Result<Option<DateTime<Utc>>, DispatchError> {
    match super::boundary::resolve_backend().await? {
      super::boundary::Backend::Native(database) => {
        super::super::native_database::cooling_covariate_daily_summary::max_classifiable_pairable_ambient_archive_timestamp_before(
          &database,
          super::super::native_database::NativeCancellation::new(),
          before,
        )
        .await
        .map_err(DispatchError::from)
      }
      super::boundary::Backend::Sqlite => super::super::cooling_covariate_daily_summary::max_classifiable_pairable_ambient_archive_timestamp_before(
        before,
      )
      .await
      .map_err(DispatchError::from),
    }
  }

  #[cfg(not(feature = "duckdb-archive"))]
  pub async fn select_all_covariate_daily_summaries()
  -> Result<Vec<CovariateDailySummary>, DispatchError> {
    super::super::cooling_covariate_daily_summary::select_all_covariate_daily_summaries()
      .await
      .map_err(DispatchError::from)
  }

  #[cfg(feature = "duckdb-archive")]
  pub async fn select_all_covariate_daily_summaries()
  -> Result<Vec<CovariateDailySummary>, DispatchError> {
    match super::boundary::resolve_backend().await? {
      super::boundary::Backend::Native(database) => {
        super::super::native_database::cooling_covariate_daily_summary::select_all_covariate_daily_summaries(
          &database,
          super::super::native_database::NativeCancellation::new(),
        )
        .await
        .map_err(DispatchError::from)
      }
      super::boundary::Backend::Sqlite => super::super::cooling_covariate_daily_summary::select_all_covariate_daily_summaries()
        .await
        .map_err(DispatchError::from),
    }
  }

  #[cfg(not(feature = "duckdb-archive"))]
  pub async fn select_all_fan_covariate_daily_summaries()
  -> Result<Vec<FanCovariateDailySummary>, DispatchError> {
    super::super::cooling_covariate_daily_summary::select_all_fan_covariate_daily_summaries()
      .await
      .map_err(DispatchError::from)
  }

  #[cfg(feature = "duckdb-archive")]
  pub async fn select_all_fan_covariate_daily_summaries()
  -> Result<Vec<FanCovariateDailySummary>, DispatchError> {
    match super::boundary::resolve_backend().await? {
      super::boundary::Backend::Native(database) => {
        super::super::native_database::cooling_covariate_daily_summary::select_all_fan_covariate_daily_summaries(
          &database,
          super::super::native_database::NativeCancellation::new(),
        )
        .await
        .map_err(DispatchError::from)
      }
      super::boundary::Backend::Sqlite => super::super::cooling_covariate_daily_summary::select_all_fan_covariate_daily_summaries()
        .await
        .map_err(DispatchError::from),
    }
  }

  #[cfg(not(feature = "duckdb-archive"))]
  pub async fn delete_old_data(
    retention_days: u32,
    preserved_windows: &[(NaiveDate, NaiveDate)],
  ) -> Result<(), DispatchError> {
    super::super::cooling_covariate_daily_summary::delete_old_data(
      retention_days,
      preserved_windows,
    )
    .await
    .map_err(DispatchError::from)
  }

  #[cfg(feature = "duckdb-archive")]
  pub async fn delete_old_data(
    retention_days: u32,
    preserved_windows: &[(NaiveDate, NaiveDate)],
  ) -> Result<(), DispatchError> {
    match super::boundary::resolve_backend().await? {
      super::boundary::Backend::Native(database) => {
        super::super::native_database::cooling_covariate_daily_summary::delete_old_data(
          &database,
          super::super::native_database::NativeCancellation::new(),
          retention_days,
          preserved_windows,
        )
        .await
        .map_err(DispatchError::from)
      }
      super::boundary::Backend::Sqlite => {
        super::super::cooling_covariate_daily_summary::delete_old_data(
          retention_days,
          preserved_windows,
        )
        .await
        .map_err(DispatchError::from)
      }
    }
  }
}

/// The `cooling_baseline` single pinned row: [`super::cooling_baseline`]
/// (SQLite) and [`super::native_database::cooling_baseline`] (native).
pub mod cooling_baseline {
  use super::*;

  #[cfg(not(feature = "duckdb-archive"))]
  pub async fn select_established_baseline()
  -> Result<Option<EstablishedBaseline>, DispatchError> {
    super::super::cooling_baseline::select_established_baseline()
      .await
      .map_err(DispatchError::from)
  }

  #[cfg(feature = "duckdb-archive")]
  pub async fn select_established_baseline()
  -> Result<Option<EstablishedBaseline>, DispatchError> {
    match super::boundary::resolve_backend().await? {
      super::boundary::Backend::Native(database) => {
        super::super::native_database::cooling_baseline::select_established_baseline(
          &database,
          super::super::native_database::NativeCancellation::new(),
        )
        .await
        .map_err(DispatchError::from)
      }
      super::boundary::Backend::Sqlite => {
        super::super::cooling_baseline::select_established_baseline()
          .await
          .map_err(DispatchError::from)
      }
    }
  }

  #[cfg(not(feature = "duckdb-archive"))]
  pub async fn insert_established_baseline(
    baseline: &EstablishedBaseline,
  ) -> Result<(), DispatchError> {
    super::super::cooling_baseline::insert_established_baseline(baseline)
      .await
      .map_err(DispatchError::from)
  }

  #[cfg(feature = "duckdb-archive")]
  pub async fn insert_established_baseline(
    baseline: &EstablishedBaseline,
  ) -> Result<(), DispatchError> {
    match super::boundary::resolve_backend().await? {
      super::boundary::Backend::Native(database) => {
        super::super::native_database::cooling_baseline::insert_established_baseline(
          &database,
          super::super::native_database::NativeCancellation::new(),
          baseline,
          Utc::now(),
        )
        .await
        .map_err(DispatchError::from)
      }
      super::boundary::Backend::Sqlite => {
        super::super::cooling_baseline::insert_established_baseline(baseline)
          .await
          .map_err(DispatchError::from)
      }
    }
  }
}

/// The `cooling_delta_baseline` single pinned row:
/// [`super::cooling_delta_baseline`] (SQLite) and
/// [`super::native_database::cooling_delta_baseline`] (native).
pub mod cooling_delta_baseline {
  use super::*;

  #[cfg(not(feature = "duckdb-archive"))]
  pub async fn select_established_delta_baseline()
  -> Result<Option<EstablishedDeltaBaseline>, DispatchError> {
    super::super::cooling_delta_baseline::select_established_delta_baseline()
      .await
      .map_err(DispatchError::from)
  }

  #[cfg(feature = "duckdb-archive")]
  pub async fn select_established_delta_baseline()
  -> Result<Option<EstablishedDeltaBaseline>, DispatchError> {
    match super::boundary::resolve_backend().await? {
      super::boundary::Backend::Native(database) => super::super::native_database::cooling_delta_baseline::select_established_delta_baseline(
        &database,
        super::super::native_database::NativeCancellation::new(),
      )
      .await
      .map_err(DispatchError::from),
      super::boundary::Backend::Sqlite => super::super::cooling_delta_baseline::select_established_delta_baseline()
        .await
        .map_err(DispatchError::from),
    }
  }

  /// SQLite has no top-level, pool-free `insert_established_delta_baseline`
  /// (unlike [`super::cooling_baseline::insert_established_baseline`]): every
  /// existing caller already holds a pool it threads through
  /// `insert_established_delta_baseline_from_pool`. The not-selected branch
  /// here resolves Core's process-wide pool itself instead, so this function
  /// has the same "just call it" shape as every other dispatch function.
  #[cfg(not(feature = "duckdb-archive"))]
  pub async fn insert_established_delta_baseline(
    baseline: &EstablishedDeltaBaseline,
  ) -> Result<(), DispatchError> {
    let pool = super::super::db::get_pool().await?;
    super::super::cooling_delta_baseline::insert_established_delta_baseline_from_pool(
      &pool,
      baseline,
      Utc::now(),
    )
    .await
    .map_err(DispatchError::from)
  }

  #[cfg(feature = "duckdb-archive")]
  pub async fn insert_established_delta_baseline(
    baseline: &EstablishedDeltaBaseline,
  ) -> Result<(), DispatchError> {
    match super::boundary::resolve_backend().await? {
      super::boundary::Backend::Native(database) => super::super::native_database::cooling_delta_baseline::insert_established_delta_baseline(
        &database,
        super::super::native_database::NativeCancellation::new(),
        baseline,
        Utc::now(),
      )
      .await
      .map_err(DispatchError::from),
      super::boundary::Backend::Sqlite => {
        let pool = super::super::db::get_pool().await?;
        super::super::cooling_delta_baseline::insert_established_delta_baseline_from_pool(
          &pool,
          baseline,
          Utc::now(),
        )
        .await
        .map_err(DispatchError::from)
      }
    }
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
      #[cfg(feature = "duckdb-archive")]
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
      #[cfg(not(feature = "duckdb-archive"))]
      NativeOnly::Available(never) => {
        let _ = change_date;
        match never {}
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
      #[cfg(feature = "duckdb-archive")]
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
      #[cfg(not(feature = "duckdb-archive"))]
      NativeOnly::Available(never) => {
        let _ = (change_date, change_time, baseline);
        match never {}
      }
    }
  }

  pub async fn select_established_delta_baseline(
    change_date: NaiveDate,
  ) -> Result<NativeOnly<Option<EstablishedDeltaBaseline>>, DispatchError> {
    match super::native_only_backend().await? {
      NativeOnly::NeedsNativeDatabase => Ok(NativeOnly::NeedsNativeDatabase),
      #[cfg(feature = "duckdb-archive")]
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
      #[cfg(not(feature = "duckdb-archive"))]
      NativeOnly::Available(never) => {
        let _ = change_date;
        match never {}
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
      #[cfg(feature = "duckdb-archive")]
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
      #[cfg(not(feature = "duckdb-archive"))]
      NativeOnly::Available(never) => {
        let _ = (change_date, change_time, baseline);
        match never {}
      }
    }
  }

  pub async fn select_pinned_windows()
  -> Result<NativeOnly<PinnedPeriodWindows>, DispatchError> {
    match super::native_only_backend().await? {
      NativeOnly::NeedsNativeDatabase => Ok(NativeOnly::NeedsNativeDatabase),
      #[cfg(feature = "duckdb-archive")]
      NativeOnly::Available(database) => {
        super::super::native_database::cooling_period_baseline::select_pinned_windows(
          &database,
          super::super::native_database::NativeCancellation::new(),
        )
        .await
        .map(NativeOnly::Available)
        .map_err(DispatchError::from)
      }
      #[cfg(not(feature = "duckdb-archive"))]
      NativeOnly::Available(never) => match never {},
    }
  }
}

/// One rolled-up day's six cooling projections, in front of
/// [`crate::cooling_rollup::persist_day_rollup_from_pool`]
/// (SQLite) and [`super::native_database::cooling_rollup::persist_day_rollup`]
/// (native).
///
/// Keeps the same transaction boundary on both paths: the native branch
/// builds one [`super::native_database::DayRollup`] and writes it through
/// one native transaction, exactly as the SQLite branch writes all six
/// tables inside one `sqlx::Transaction`. Neither path is ever asked to
/// write the six projections one at a time.
pub mod cooling_rollup {
  use super::*;

  #[cfg(not(feature = "duckdb-archive"))]
  pub async fn persist_day_rollup(
    summary: Option<&DailyCoolingSummary>,
    hours: &[HourlyCoolingSummary],
    fans: &[FanDailySummary],
    thermal_deltas: &[ThermalDeltaDailySummary],
    covariates: &CovariateDaySummary,
    band_power_fans: &crate::cooling_band_power_fan_rollup::BandPowerFanDaySummary,
  ) -> Result<(), DispatchError> {
    // Native-only rows have nowhere to go without the native database.
    let _ = band_power_fans;
    let pool = super::super::db::get_pool().await?;
    crate::cooling_rollup::persist_day_rollup_from_pool(
      &pool,
      summary,
      hours,
      fans,
      thermal_deltas,
      covariates,
    )
    .await
    .map_err(DispatchError::from)
  }

  #[cfg(feature = "duckdb-archive")]
  pub async fn persist_day_rollup(
    summary: Option<&DailyCoolingSummary>,
    hours: &[HourlyCoolingSummary],
    fans: &[FanDailySummary],
    thermal_deltas: &[ThermalDeltaDailySummary],
    covariates: &CovariateDaySummary,
    band_power_fans: &crate::cooling_band_power_fan_rollup::BandPowerFanDaySummary,
  ) -> Result<(), DispatchError> {
    match super::boundary::resolve_backend().await? {
      super::boundary::Backend::Native(database) => {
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
      super::boundary::Backend::Sqlite => {
        let pool = super::super::db::get_pool().await?;
        crate::cooling_rollup::persist_day_rollup_from_pool(
          &pool,
          summary,
          hours,
          fans,
          thermal_deltas,
          covariates,
        )
        .await
        .map_err(DispatchError::from)
      }
    }
  }
}

/// The Storage Health family: [`super::storage_health`] (SQLite) and
/// [`super::native_database::storage_health`] (native).
pub mod storage_health {
  use super::*;

  #[cfg(not(feature = "duckdb-archive"))]
  pub async fn insert_daily_records(
    devices: Vec<StorageDeviceRecord>,
    records: Vec<StorageHealthRecordDraft>,
  ) -> Result<(), DispatchError> {
    super::super::storage_health::insert_daily_records(devices, records)
      .await
      .map_err(DispatchError::from)
  }

  #[cfg(feature = "duckdb-archive")]
  pub async fn insert_daily_records(
    devices: Vec<StorageDeviceRecord>,
    records: Vec<StorageHealthRecordDraft>,
  ) -> Result<(), DispatchError> {
    match super::boundary::resolve_backend().await? {
      super::boundary::Backend::Native(database) => {
        super::super::native_database::storage_health::insert_daily_records(
          &database,
          super::super::native_database::NativeCancellation::new(),
          devices,
          records,
        )
        .await
        .map_err(DispatchError::from)
      }
      super::boundary::Backend::Sqlite => {
        super::super::storage_health::insert_daily_records(devices, records)
          .await
          .map_err(DispatchError::from)
      }
    }
  }

  #[cfg(not(feature = "duckdb-archive"))]
  pub async fn refresh_daily_records(
    active_device_ids: &[String],
    devices: Vec<StorageDeviceRecord>,
    records: Vec<StorageHealthRecordDraft>,
  ) -> Result<(), DispatchError> {
    super::super::storage_health::refresh_daily_records(
      active_device_ids,
      devices,
      records,
    )
    .await
    .map_err(DispatchError::from)
  }

  #[cfg(feature = "duckdb-archive")]
  pub async fn refresh_daily_records(
    active_device_ids: &[String],
    devices: Vec<StorageDeviceRecord>,
    records: Vec<StorageHealthRecordDraft>,
  ) -> Result<(), DispatchError> {
    match super::boundary::resolve_backend().await? {
      super::boundary::Backend::Native(database) => {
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
      super::boundary::Backend::Sqlite => {
        super::super::storage_health::refresh_daily_records(
          active_device_ids,
          devices,
          records,
        )
        .await
        .map_err(DispatchError::from)
      }
    }
  }

  #[cfg(not(feature = "duckdb-archive"))]
  pub async fn delete_old_data(retention_days: u32) -> Result<(), DispatchError> {
    super::super::storage_health::delete_old_data(retention_days)
      .await
      .map_err(DispatchError::from)
  }

  #[cfg(feature = "duckdb-archive")]
  pub async fn delete_old_data(retention_days: u32) -> Result<(), DispatchError> {
    match super::boundary::resolve_backend().await? {
      super::boundary::Backend::Native(database) => {
        super::super::native_database::storage_health::delete_old_data(
          &database,
          super::super::native_database::NativeCancellation::new(),
          retention_days,
        )
        .await
        .map(|_deleted| ())
        .map_err(DispatchError::from)
      }
      super::boundary::Backend::Sqlite => {
        super::super::storage_health::delete_old_data(retention_days)
          .await
          .map_err(DispatchError::from)
      }
    }
  }

  #[cfg(not(feature = "duckdb-archive"))]
  pub async fn latest_records() -> Result<Vec<StorageHealthRecord>, DispatchError> {
    super::super::storage_health::latest_records()
      .await
      .map_err(DispatchError::from)
  }

  #[cfg(feature = "duckdb-archive")]
  pub async fn latest_records() -> Result<Vec<StorageHealthRecord>, DispatchError> {
    match super::boundary::resolve_backend().await? {
      super::boundary::Backend::Native(database) => {
        super::super::native_database::storage_health::latest_records(
          &database,
          super::super::native_database::NativeCancellation::new(),
        )
        .await
        .map_err(DispatchError::from)
      }
      super::boundary::Backend::Sqlite => super::super::storage_health::latest_records()
        .await
        .map_err(DispatchError::from),
    }
  }

  #[cfg(not(feature = "duckdb-archive"))]
  pub async fn records_since(
    since: chrono::NaiveDate,
  ) -> Result<Vec<StorageHealthDeviceHistory>, DispatchError> {
    super::super::storage_health::records_since(since)
      .await
      .map_err(DispatchError::from)
  }

  #[cfg(feature = "duckdb-archive")]
  pub async fn records_since(
    since: chrono::NaiveDate,
  ) -> Result<Vec<StorageHealthDeviceHistory>, DispatchError> {
    match super::boundary::resolve_backend().await? {
      super::boundary::Backend::Native(database) => {
        super::super::native_database::storage_health::records_since(
          &database,
          super::super::native_database::NativeCancellation::new(),
          since,
        )
        .await
        .map_err(DispatchError::from)
      }
      super::boundary::Backend::Sqlite => {
        super::super::storage_health::records_since(since)
          .await
          .map_err(DispatchError::from)
      }
    }
  }
}
