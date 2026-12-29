//! The App's ownership of the native database conversion lifecycle:
//! startup authority inspection and the small state vocabulary #2136 will
//! render.
//!
//! Core owns the *facts* a conversion produces (`observe_authority`) and the
//! *decision* they imply (`inspect_authority`), kept deliberately small - see
//! [`hardviz_persistence::database::native_database::AuthorityState`].
//! This module is the App's single reader of that decision: every other
//! subsystem, including the conversion driver added alongside it, goes
//! through [`inspect_startup_authority`] or [`NativeLifecycleOwner`] rather
//! than calling `observe_authority`/`inspect_authority` a second time from a
//! different place.
//!
//! # The state vocabulary
//!
//! [`DatabaseLifecycleState`] is a lossless translation of Core's
//! `AuthorityState`, widened with the two things a *running* conversion adds
//! that a point-in-time disk inspection cannot express: progress
//! ([`ConversionProgress`]) and a driver failure or cancellation
//! ([`LifecycleIssue`]). It stays small enough to enumerate on purpose - the
//! same reason Core's own authority vocabulary stays at two states - so
//! #2136 can render every value without guessing what an unlisted one might
//! mean.

use std::sync::Mutex;

use hardviz_core::utils::sync::lock_unpoisoned;
use hardviz_persistence::database::native_database::{
  AuthorityFacts, AuthorityInconsistency, AuthorityPaths, AuthorityRecovery,
  AuthorityState, MarkerFacts, NativeDatabase, NativeMetadataFacts,
  NativeSchemaDefinition, NativeSchemaUpgradeError, NativeSchemaUpgradeOutcome,
  NativeState, archive_unselected_native_for_rebuild_blocking, inspect_authority,
  observe_authority, repair_authority_marker,
  upgrade_selected_native_database_and_observe,
};

use crate::{log_error, log_info};

/// One step of a running conversion. Reported inside
/// [`DatabaseLifecycleState::Converting`] while the driver is active, and
/// named again by [`LifecycleIssue`] if that step is where it failed or was
/// cancelled.
///
/// No caller constructs one yet: the driver that reports progress through
/// this vocabulary is the next stacked change (#2135). Defining the
/// vocabulary here, ahead of the driver that produces values in it, is what
/// lets #2136 depend on a stable type rather than on the driver's internal
/// shape; the lint is suppressed for the same reason it is on
/// `database::native_schema`.
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ConversionProgress {
  Preflight,
  BuildingCandidate,
  Finalizing,
  PausingProducers,
  Reconciling,
  Selecting,
  ResumingProducers,
}

/// Why the lifecycle owner is not making progress on its own.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum LifecycleIssue {
  /// A disagreement `inspect_authority` refused to guess at, named with
  /// Core's own reason rather than re-described here. Every case but the
  /// repairable ones is reported this way; those
  /// (`AuthorityInconsistency::SelectedWithoutMarker` and
  /// `AuthorityInconsistency::MarkerBehindNativeSchema`) are closed
  /// automatically by [`inspect_startup_authority`] and never reach this
  /// variant unless the repair itself failed.
  Authority(AuthorityInconsistency),
  /// The marker is absent, but the native metadata inspection was unreadable
  /// or incompatible. A user may ask the recovery command to check eligibility;
  /// it moves nothing unless it proves `FinalizedUnselected` under DuckDB's
  /// writer lock and the SQLite source still passes preflight.
  NativeRebuildInspectionRequired { reason: AuthorityInconsistency },
  /// The explicitly requested recovery stopped before moving the native
  /// database. The diagnostic explains which eligibility check refused it.
  NativeRecoveryRefused { message: String },
  /// The recovery backup was moved but could not be synced or reopened for
  /// verification. The backup path remains in this diagnostic and conversion
  /// does not continue.
  NativeRecoveryFailed { message: String },
  /// App had observed or just committed native selection, but could not make
  /// that database available to consumers (the spill directory, read/write
  /// handle, owner thread, or boundary hand-off failed). This does not prove
  /// SQLite is authoritative. Once native selection is durable, ADR 0022
  /// rejects running on both, so dispatch must refuse rather than silently
  /// fall back to SQLite.
  NativeOpenFailed { message: String },
  /// Creating the native database for an otherwise empty profile failed.
  FreshCreationFailed { message: String },
  /// The startup upgrade of the selected native database to this build's
  /// schema version failed ([`prepare_native_startup`]). A failure before the
  /// commit rolls back as one transaction, so the database keeps its previous
  /// version and every row; a restart attempts the upgrade again.
  NativeSchemaUpgradeFailed { message: String },
  /// The running conversion failed at a named step. Produced by the
  /// conversion driver (#2135, stacked on this change).
  #[allow(dead_code)]
  ConversionFailed {
    step: ConversionProgress,
    message: String,
  },
  /// The conversion was cancelled at a named step. SQLite stayed
  /// authoritative; a later attempt starts fresh or resumes, depending on
  /// what the step left behind. Produced by the conversion driver.
  #[allow(dead_code)]
  ConversionCancelled { step: ConversionProgress },
}

/// The small, enumerable set of states the native database lifecycle owner
/// can be in. See the module documentation for why this exists and what it
/// is a translation of.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DatabaseLifecycleState {
  /// SQLite is authoritative and no conversion has produced anything yet.
  /// Startup may replace this with native authority when the profile is empty
  /// and the fresh-install path creates the database directly.
  SqliteAuthoritative,
  /// A previous conversion left recoverable state and SQLite is still
  /// authoritative. `resumable` says whether a complete finalized file
  /// exists to resume from reconciliation, or whether the copy restarts.
  ConversionRecoverable { resumable: bool },
  /// The conversion driver is running. Produced by the conversion driver.
  #[allow(dead_code)]
  Converting(ConversionProgress),
  /// The native database is authoritative and open.
  NativeAuthoritative,
  /// The lifecycle owner stopped rather than guess. Never produced by
  /// silently falling back to SQLite; see the module documentation.
  ActionRequired(LifecycleIssue),
}

/// Inspect on-disk authority state and apply the one allowed repair.
///
/// This is the App's single entry point onto Core's authority facts: nothing
/// else in the App calls `observe_authority` or `inspect_authority`
/// directly, so every startup decision comes from this function's returned
/// vocabulary rather than a second reading of the same files.
///
/// Never opens the native database, never touches the SQLite source, and
/// never creates anything - the one write this function can perform is
/// [`repair_authority_marker`], which only rewrites a marker file from a
/// native database's own already-committed metadata. Callers still own
/// deciding what to do with the returned state, including whether to open
/// the native database when it reports [`DatabaseLifecycleState::NativeAuthoritative`].
///
/// The repair adopts the native file without reconciling, which is sound
/// only while nothing writes to SQLite after a selection commits. Every
/// producer of the repairable state keeps that true: a crash between the
/// commit and the marker happens with the producers paused, fresh creation
/// has no SQLite source, and a selection that fails after its commit leaves
/// the producers paused too (`native_conversion::settle_failed_selection`,
/// #2238).
pub fn inspect_startup_authority(
  paths: &AuthorityPaths,
  expected_schema_version: u32,
) -> DatabaseLifecycleState {
  let facts = observe_authority(paths, expected_schema_version);
  inspect_startup_authority_from_facts(paths, expected_schema_version, facts)
}

fn inspect_startup_authority_from_facts(
  paths: &AuthorityPaths,
  expected_schema_version: u32,
  facts: AuthorityFacts,
) -> DatabaseLifecycleState {
  if let Some(reason) = native_rebuild_availability(&facts) {
    return DatabaseLifecycleState::ActionRequired(
      LifecycleIssue::NativeRebuildInspectionRequired { reason },
    );
  }
  let decision = inspect_authority(&facts);
  match decision {
    AuthorityState::Inconsistent {
      reason,
      recovery: AuthorityRecovery::RepairSelectionMarkerFromNativeMetadata,
    } => match repair_authority_marker(paths) {
      Ok(_marker) => {
        log_info!(
          "repaired the native selection marker from the database's own committed metadata",
          "app::native_lifecycle::inspect_startup_authority",
          None::<&str>
        );
        // Re-observe rather than assume the repair closed the gap: the
        // repair only ever rewrites the marker, and re-reading both files is
        // what proves it, not the repair call's own success.
        translate(inspect_authority(&observe_authority(
          paths,
          expected_schema_version,
        )))
      }
      Err(error) => {
        log_error!(
          "failed to repair the native selection marker; a committed selection is not \
           reflected on disk",
          "app::native_lifecycle::inspect_startup_authority",
          Some(error.to_string())
        );
        DatabaseLifecycleState::ActionRequired(LifecycleIssue::Authority(reason))
      }
    },
    other => translate(other),
  }
}

/// Offer an explicit eligibility check only while the marker is absent and the
/// native file is unreadable or finalized but incompatible with this build.
/// An unreadable file may still be selected; the recovery command must prove
/// `FinalizedUnselected` under the writer lock before it moves anything.
/// Selected databases, conversion work, unreadable markers, and missing sources
/// keep their existing recovery path. A WAL is checked only after DuckDB opens
/// the file under its writer lock and checkpoints it; a preexisting WAL can be
/// recoverable and does not by itself rule out an explicit inspection.
fn native_rebuild_availability(facts: &AuthorityFacts) -> Option<AuthorityInconsistency> {
  if !facts.source_database_present
    || !facts.native_database_present
    || facts.work_directory_present
    || !matches!(facts.marker, MarkerFacts::Absent)
  {
    return None;
  }
  match &facts.native_metadata {
    NativeMetadataFacts::Unreadable => {
      Some(AuthorityInconsistency::NativeMetadataUnreadable)
    }
    NativeMetadataFacts::Invalid => Some(AuthorityInconsistency::NativeMetadataInvalid),
    NativeMetadataFacts::Legacy {
      state: NativeState::FinalizedUnselected,
      schema_version,
    } => Some(if *schema_version != facts.expected_schema_version {
      AuthorityInconsistency::SchemaVersionMismatch
    } else {
      AuthorityInconsistency::StorageVersionMetadataMissing
    }),
    NativeMetadataFacts::Present {
      state: NativeState::FinalizedUnselected,
      schema_version,
      ..
    } if *schema_version != facts.expected_schema_version => {
      Some(AuthorityInconsistency::SchemaVersionMismatch)
    }
    NativeMetadataFacts::Present {
      state: NativeState::FinalizedUnselected,
      storage_version,
      engine_storage_version,
      ..
    } if storage_version != engine_storage_version => {
      Some(AuthorityInconsistency::StorageVersionMismatch)
    }
    _ => None,
  }
}

fn translate(state: AuthorityState) -> DatabaseLifecycleState {
  match state {
    AuthorityState::SqliteAuthoritative => DatabaseLifecycleState::SqliteAuthoritative,
    AuthorityState::FinalizedUnselected => {
      DatabaseLifecycleState::ConversionRecoverable { resumable: true }
    }
    AuthorityState::ConversionInProgress { resumable } => {
      DatabaseLifecycleState::ConversionRecoverable { resumable }
    }
    AuthorityState::NativeSelected => DatabaseLifecycleState::NativeAuthoritative,
    AuthorityState::Inconsistent { reason, .. } => {
      DatabaseLifecycleState::ActionRequired(LifecycleIssue::Authority(reason))
    }
  }
}

/// True when none of the three on-disk facts the authority decision reads
/// exist yet: no SQLite source, no native database, and no selection
/// marker.
///
/// [`inspect_startup_authority`] reports [`DatabaseLifecycleState::SqliteAuthoritative`]
/// for this same, empty case, because nothing on disk says otherwise *yet*.
/// That peek is correct about the disk, but a fresh install goes on to
/// create and select a native database directly, moments later, in the
/// same startup (#2203) - so a caller that needs to know which backend the
/// database will actually end up on, before that creation runs, must check
/// this instead of trusting the peek's answer alone. Today the one such
/// caller is the Hardware Archive Retention Period default (#2136): the
/// peek used to be trusted on its own, which defaulted a never-saved
/// retention value to the SQLite-era 30 days on every fresh install.
pub fn is_fresh_profile(paths: &AuthorityPaths) -> bool {
  !paths.source_database.is_file()
    && !paths.native_database.is_file()
    && !paths.marker.is_file()
}

/// The Hardware Archive Retention Period default that applies to a
/// never-saved value, given only the on-disk authority facts (#2136).
///
/// A fresh profile ([`is_fresh_profile`]) always resolves to the native
/// default, even though [`inspect_startup_authority`] itself would still
/// report [`DatabaseLifecycleState::SqliteAuthoritative`] for it - see that
/// function's documentation for why. An existing SQLite source with no
/// native artifacts yet keeps the SQLite-era default, since startup does
/// not touch it.
pub fn default_hardware_archive_retention_days(
  paths: &AuthorityPaths,
  expected_schema_version: u32,
) -> u32 {
  use hardviz_core::settings::HardwareArchiveSettings;

  if is_fresh_profile(paths) {
    return HardwareArchiveSettings::NATIVE_DEFAULT_RETENTION_DAYS;
  }
  match inspect_startup_authority(paths, expected_schema_version) {
    DatabaseLifecycleState::NativeAuthoritative => {
      HardwareArchiveSettings::NATIVE_DEFAULT_RETENTION_DAYS
    }
    _ => HardwareArchiveSettings::SQLITE_DEFAULT_RETENTION_DAYS,
  }
}

/// What startup settles about the native database before it loads
/// `settings.json`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NativeStartupPreparation {
  /// `Err` carries [`LifecycleIssue::NativeSchemaUpgradeFailed`]; see
  /// [`with_schema_upgrade_outcome`] for how it reaches the startup state.
  pub schema_upgrade: Result<(), LifecycleIssue>,
  pub default_retention_days: u32,
  /// Authority decision already inspected during startup preparation so `run()`
  /// does not open the native database again just to re-run
  /// [`inspect_startup_authority`].
  pub inspected_state: DatabaseLifecycleState,
}

/// Upgrade a selected native database to `schema.version`, then derive the
/// Hardware Archive Retention Period default from the result (ADR 0030
/// decision 7).
///
/// The order is the point of this function. The retention default reads the
/// authority state, and a selected database at an older schema version than
/// this build reads as a version mismatch, which resolves to the SQLite-era
/// default. Deriving it before the upgrade would apply that shorter default
/// to native data on the upgrade boot.
///
/// For the same reason, once Core planned an upgrade - the file is a selected
/// native database on this build's upgrade chain - the native default
/// applies whether or not the upgrade completed: a failed step rolls back to
/// the older version, which would again read as a mismatch, but the native
/// database is still the authority.
///
/// Runs before anything opens the native database, like
/// [`inspect_startup_authority`]. An absent database, or one already at this
/// version, is left alone. An unselected one from an older schema version is
/// moved to a backup, so the conversion starts over from SQLite; see
/// [`holds_superseded_conversion_output`].
pub fn prepare_native_startup(
  paths: &AuthorityPaths,
  schema: NativeSchemaDefinition,
) -> NativeStartupPreparation {
  use hardviz_core::settings::HardwareArchiveSettings;

  let expected_schema_version = schema.version;
  let (upgrade_outcome, observed_facts) =
    upgrade_selected_native_database_and_observe(paths, schema);
  let (schema_upgrade, native_authority_planned) = match upgrade_outcome {
    Ok(NativeSchemaUpgradeOutcome::NotNeeded) => (Ok(()), false),
    Ok(NativeSchemaUpgradeOutcome::Upgraded { from, to }) => {
      log_info!(
        "upgraded the selected native database schema",
        "app::native_lifecycle::prepare_native_startup",
        Some(format!("from version {from} to {to}"))
      );
      (Ok(()), true)
    }
    Err(error) => {
      log_error!(
        "failed to upgrade the selected native database schema",
        "app::native_lifecycle::prepare_native_startup",
        Some(error.to_string())
      );
      let planned = matches!(error, NativeSchemaUpgradeError::Failed { .. });
      (
        Err(LifecycleIssue::NativeSchemaUpgradeFailed {
          message: error.to_string(),
        }),
        planned,
      )
    }
  };
  let mut facts =
    observed_facts.unwrap_or_else(|| observe_authority(paths, expected_schema_version));
  if holds_superseded_conversion_output(&facts) {
    set_aside_superseded_conversion_output(paths);
    facts = observe_authority(paths, expected_schema_version);
  }
  let inspected_state =
    inspect_startup_authority_from_facts(paths, expected_schema_version, facts);
  let default_retention_days = if native_authority_planned
    || is_fresh_profile(paths)
    || matches!(inspected_state, DatabaseLifecycleState::NativeAuthoritative)
  {
    HardwareArchiveSettings::NATIVE_DEFAULT_RETENTION_DAYS
  } else {
    HardwareArchiveSettings::SQLITE_DEFAULT_RETENTION_DAYS
  };
  NativeStartupPreparation {
    schema_upgrade,
    default_retention_days,
    inspected_state,
  }
}

/// Whether an earlier build finished a conversion file, never selected it, and
/// this build has raised the schema version since.
///
/// The file cannot be resumed at the old version, and SQLite still holds every
/// row it was copied from. Left in place it stops startup before the SQLite
/// migrations run, and the explicit rebuild then refuses the unmigrated source,
/// so only Reset would remain. A file from a newer build is not covered: that is
/// a downgrade, and the newer build can still resume it.
fn holds_superseded_conversion_output(facts: &AuthorityFacts) -> bool {
  facts.source_database_present
    && matches!(facts.marker, MarkerFacts::Absent)
    && matches!(
      facts.native_metadata,
      NativeMetadataFacts::Present {
        state: NativeState::FinalizedUnselected,
        schema_version,
        ..
      } | NativeMetadataFacts::Legacy {
        state: NativeState::FinalizedUnselected,
        schema_version,
      } if schema_version < facts.expected_schema_version
    )
}

/// Move the superseded file to a backup folder beside it. The caller observes
/// the files again: if the move was refused, the file is still there and startup
/// reports it as before.
fn set_aside_superseded_conversion_output(paths: &AuthorityPaths) {
  // An interrupted reconciliation also leaves its work directory, which the
  // backup refuses to run beside. No build reads one again.
  if let Some(directory) = paths.native_database.parent() {
    crate::app::native_conversion::discard_stale_conversion_work(directory);
  }
  match archive_unselected_native_for_rebuild_blocking(paths) {
    Ok(backup) => log_info!(
      "moved an unselected native database from an older schema version to a backup",
      "app::native_lifecycle::set_aside_superseded_conversion_output",
      Some(backup.display().to_string())
    ),
    Err(error) => log_error!(
      "failed to back up an unselected native database from an older schema version",
      "app::native_lifecycle::set_aside_superseded_conversion_output",
      Some(error.to_string())
    ),
  }
}

/// The startup state once a failed schema upgrade is taken into account.
///
/// A failed upgrade leaves the database at its previous version, which the
/// authority decision reports as an action-required version mismatch; the
/// upgrade failure is the cause, so it names the issue instead. Any other
/// state stands: an upgrade that committed the database but not the marker
/// is repaired by [`inspect_startup_authority`] and resolves to
/// [`DatabaseLifecycleState::NativeAuthoritative`].
pub fn with_schema_upgrade_outcome(
  schema_upgrade: Result<(), LifecycleIssue>,
  state: DatabaseLifecycleState,
) -> DatabaseLifecycleState {
  match (schema_upgrade, state) {
    (Err(issue), DatabaseLifecycleState::ActionRequired(_)) => {
      DatabaseLifecycleState::ActionRequired(issue)
    }
    (_, state) => state,
  }
}

/// Whether `hv-database.db` is still the live source this state allows
/// touching - creating, migrating, or writing through an on-demand command
/// outside the paused/resumed background producers.
///
/// True only for [`DatabaseLifecycleState::SqliteAuthoritative`] and
/// [`DatabaseLifecycleState::ConversionRecoverable`]. Every other state
/// means either a conversion is actively quiescing producers to capture a
/// consistent snapshot ([`DatabaseLifecycleState::Converting`]), or native
/// authority is already selected and the source may already have been
/// renamed away by [`crate::app::native_maintenance::retire_sqlite_source`]
/// ([`DatabaseLifecycleState::NativeAuthoritative`]), or startup refused to
/// guess at a disagreement ([`DatabaseLifecycleState::ActionRequired`]).
/// Touching SQLite in any of those states risks exactly the bug this
/// function was added to close: recreating a retired source out from under
/// its own retirement, or silently dropping a write reconciliation already
/// stopped looking for.
pub fn sqlite_source_is_authoritative(state: &DatabaseLifecycleState) -> bool {
  matches!(
    state,
    DatabaseLifecycleState::SqliteAuthoritative
      | DatabaseLifecycleState::ConversionRecoverable { .. }
  )
}

/// Whether an on-demand write issued *through dispatch* (#2134) is safe to
/// answer right now, for a producer dispatch does not already pause/drain
/// around reconciliation (see `native_conversion::pause_and_drain_producers`
/// and its one known gap, `commands::hardware::refresh_storage_devices`).
///
/// Broader than [`sqlite_source_is_authoritative`]: once dispatch is
/// actually routing consumers, a write is fine in
/// [`DatabaseLifecycleState::NativeAuthoritative`] too - dispatch answers it
/// from the native database, not a possibly-retired SQLite file. During
/// [`DatabaseLifecycleState::Converting`], writes remain allowed while SQLite
/// is still live (`Preflight`, `BuildingCandidate`, `Finalizing`) because live
/// producers are still writing to SQLite and reconciliation will capture them;
/// writes are refused only for the quiesced window
/// (`PausingProducers`, `Reconciling`, `Selecting`, `ResumingProducers`) where
/// reconciliation captures the final snapshot and hands authority over.
///
/// `ActionRequired` is not a single case: `run_conversion`
/// (`app::native_conversion`) resumes the paused producers, and SQLite
/// stays authoritative, for `ConversionFailed` and `ConversionCancelled` -
/// the same two issues [`crate::app::database_availability::database_available`]
/// allows reads for, and for the same reason. Every other issue refuses,
/// matching dispatch's own refusal (`DispatchError::NativeUnavailable`) in
/// that underlying state.
pub fn database_writable(state: &DatabaseLifecycleState) -> bool {
  match state {
    DatabaseLifecycleState::Converting(
      ConversionProgress::PausingProducers
      | ConversionProgress::Reconciling
      | ConversionProgress::Selecting
      | ConversionProgress::ResumingProducers,
    ) => false,
    DatabaseLifecycleState::Converting(
      ConversionProgress::Preflight
      | ConversionProgress::BuildingCandidate
      | ConversionProgress::Finalizing,
    ) => true,
    DatabaseLifecycleState::ActionRequired(
      LifecycleIssue::ConversionFailed { .. }
      | LifecycleIssue::ConversionCancelled { .. },
    ) => true,
    DatabaseLifecycleState::ActionRequired(_) => false,
    _ => true,
  }
}

fn gate_writable_after_transition(
  was_writable: bool,
  next: &DatabaseLifecycleState,
) -> bool {
  let next_writable = database_writable(next);
  let is_preflight = matches!(
    next,
    DatabaseLifecycleState::Converting(ConversionProgress::Preflight)
  );
  // Do not reopen the dispatch write gate while optimistically entering
  // `Preflight` from a non-writable `ActionRequired` state (for example a
  // retry from `NativeOpenFailed`, or a rebuild from SQLite) before entry
  // inspection confirms which backend is authoritative. Applies to every
  // transition, conditional or not, so no caller can enter `Preflight` the
  // other way and reopen the gate (#3069).
  next_writable && (was_writable || !is_preflight)
}

/// The App's single owner of native database lifecycle state and the
/// selected database instance. Managed as Tauri state so both the startup
/// path and the (later) conversion driver read and write through one place.
pub struct NativeLifecycleOwner {
  state: Mutex<DatabaseLifecycleState>,
  selected: Mutex<Option<NativeDatabase>>,
  /// Held across a state write *and* the dispatch write-gate update that
  /// follows it, so two concurrent transitions apply their gate updates in
  /// the order they wrote their states. Without it, the later state could
  /// land first in `state` and last in the gate, leaving the two out of
  /// step (#3069). Async because the gate update can await a drain; the
  /// `state` lock itself stays a short synchronous one for readers.
  transitions: tokio::sync::Mutex<()>,
  /// The gate value this owner last passed to `dispatch::set_writable`,
  /// written under `transitions`. Tests assert on it instead of on the
  /// process-wide gate, which every other test's owner also drives.
  #[cfg(test)]
  applied_gate: Mutex<Option<bool>>,
}

impl NativeLifecycleOwner {
  /// The owner for the state startup decided. There is no way to create one
  /// without a state outside unit tests: a command that read a placeholder
  /// would report an engine nobody chose (#3316).
  ///
  /// Goes through [`Self::set_state`] so the dispatch write gate already
  /// matches when the caller gets the owner.
  pub async fn with_startup_state(state: DatabaseLifecycleState) -> Self {
    let owner = Self::holding(state.clone());
    owner.set_state(state).await;
    owner
  }

  #[cfg(test)]
  pub(crate) fn new() -> Self {
    Self::holding(DatabaseLifecycleState::SqliteAuthoritative)
  }

  fn holding(state: DatabaseLifecycleState) -> Self {
    Self {
      state: Mutex::new(state),
      selected: Mutex::new(None),
      transitions: tokio::sync::Mutex::new(()),
      #[cfg(test)]
      applied_gate: Mutex::new(None),
    }
  }

  /// The gate value this owner's last transition applied, if any.
  #[cfg(test)]
  fn applied_gate(&self) -> Option<bool> {
    *lock_unpoisoned(&self.applied_gate)
  }

  /// Not read anywhere yet outside this module's own tests: the #2136
  /// command that exposes it to the frontend, and the conversion driver that
  /// needs to know the current state before transitioning out of it, both
  /// land in stacked changes.
  #[allow(dead_code)]
  pub fn state(&self) -> DatabaseLifecycleState {
    lock_unpoisoned(&self.state).clone()
  }

  /// `async` since #2271: after the (synchronous, unchanged) state write,
  /// this also keeps Core's dispatch write gate
  /// (`dispatch::set_writable`) in lock-step - see the `set_state_if` doc
  /// below for why this is the one place that must not miss a transition,
  /// and `database_writable`'s own doc for why its verdict is the right one
  /// to reuse here. Closing the gate (moving *into* `Converting`) awaits
  /// every outstanding write permit being dropped, so a caller of this
  /// method (the conversion driver) does not proceed until any in-flight
  /// cooling baseline pin or Storage Health refresh has actually finished -
  /// not merely been refused a *new* permit.
  ///
  /// An unconditional [`Self::set_state_if`], so it takes the same
  /// transition lock and the same `Preflight` gate rule: entering
  /// `Preflight` from a non-writable state keeps the gate closed whichever
  /// method a caller uses (#3069).
  pub async fn set_state(&self, state: DatabaseLifecycleState) {
    self.set_state_if(|_| true, state).await;
  }

  /// Check `predicate` against the current state and, only if it holds,
  /// replace it with `next` - both under the same lock acquisition, so no
  /// concurrent [`Self::set_state`] (from a different in-flight attempt
  /// reaching a terminal state, for example) can land between the check and
  /// the write. Returns whether the transition happened.
  ///
  /// Exists for callers like
  /// `ConversionRuntime::begin_attempt_marking_converting` that must decide
  /// whether to start from the current state and, if so, mark it in one
  /// indivisible step - reading [`Self::state`] and calling
  /// [`Self::set_state`] separately would leave a window where a concurrent
  /// write could be silently overwritten.
  ///
  /// Also the other place (besides [`Self::set_state`]) that must keep
  /// Core's dispatch write gate in step (#2271): every transition this
  /// owner can reach goes through one of these two methods, so gating
  /// writes here too, before returning, means no caller anywhere in the
  /// conversion driver has to remember to do it itself.
  ///
  /// The gate update happens *after* the `next`-or-nothing decision has
  /// released the `state` lock, not inside it: awaiting the gate's own
  /// possible drain while holding that `std::sync::Mutex` guard would block
  /// every other synchronous reader of [`Self::state`] for as long as the
  /// drain takes, and `clippy::await_holding_lock` correctly refuses it.
  /// `writable` is still computed from `next` before the lock is taken, so
  /// the gate update this call performs (if any) always matches the exact
  /// transition it just made, not a value some other caller changed
  /// `next`'s inputs to in between.
  ///
  /// The `transitions` lock, unlike the `state` lock, is held across that
  /// await. It is what keeps concurrent transitions' gate updates in the
  /// order of their state writes; readers of [`Self::state`] never take it.
  pub async fn set_state_if(
    &self,
    predicate: impl FnOnce(&DatabaseLifecycleState) -> bool,
    next: DatabaseLifecycleState,
  ) -> bool {
    // Taken before the predicate is checked and released only after the gate
    // update, so no other transition can write its state or its gate value in
    // between (#3069).
    let _transition = self.transitions.lock().await;
    let gate_writable = {
      let mut guard = lock_unpoisoned(&self.state);
      if predicate(&guard) {
        let was_writable = database_writable(&guard);
        let gate_writable = gate_writable_after_transition(was_writable, &next);
        *guard = next;
        Some(gate_writable)
      } else {
        None
      }
    };
    if let Some(gate_writable) = gate_writable {
      hardviz_persistence::database::dispatch::set_writable(gate_writable).await;
      #[cfg(test)]
      {
        *lock_unpoisoned(&self.applied_gate) = Some(gate_writable);
      }
      true
    } else {
      false
    }
  }

  // #2134 seam: the selected native database, once startup
  // (`inspect_startup_authority` resolving to
  // `DatabaseLifecycleState::NativeAuthoritative`) or a completed conversion
  // has opened one. #2134's dispatch boundary is the intended caller; today
  // nothing routes reads or writes through the value this returns, and the
  // existing SQLite-backed producers keep running unchanged until that
  // boundary lands.
  #[allow(dead_code)]
  pub fn selected_database(&self) -> Option<NativeDatabase> {
    lock_unpoisoned(&self.selected).clone()
  }

  pub fn set_selected_database(&self, database: NativeDatabase) {
    lock_unpoisoned(&self.selected).replace(database);
  }

  /// Take (and clear) whatever this owner currently holds, so a caller can
  /// hand it over - closing it - before something else (#2134's dispatch
  /// boundary) opens its own instance on the same file. See
  /// `native_conversion::adopt_selected_database_via_dispatch`, the `//
  /// #2134 seam:`.
  pub fn take_selected_database(&self) -> Option<NativeDatabase> {
    lock_unpoisoned(&self.selected).take()
  }
}

#[cfg(test)]
mod tests {
  use hardviz_persistence::database::native_database::AUTHORITY_MARKER_FILE_NAME;

  use super::*;

  fn paths(directory: &std::path::Path) -> AuthorityPaths {
    AuthorityPaths {
      source_database: directory.join("hv-database.db"),
      native_database: directory.join("hv-database.duckdb"),
      marker: directory.join(AUTHORITY_MARKER_FILE_NAME),
    }
  }

  #[test]
  fn an_empty_profile_is_sqlite_authoritative_before_fresh_creation() {
    let directory = tempfile::tempdir().unwrap();
    assert_eq!(
      inspect_startup_authority(&paths(directory.path()), 1),
      DatabaseLifecycleState::SqliteAuthoritative
    );
  }

  /// #2136 regression: an empty profile directory must default the
  /// Hardware Archive Retention Period to the native value, because
  /// startup creates and selects a native database for it moments later
  /// (#2203) even though `inspect_startup_authority` alone still reports
  /// `SqliteAuthoritative` for the same, empty directory (see the test
  /// above).
  #[test]
  fn an_empty_profile_directory_is_fresh() {
    let directory = tempfile::tempdir().unwrap();
    let paths = paths(directory.path());

    assert!(is_fresh_profile(&paths));
    assert_eq!(
      default_hardware_archive_retention_days(&paths, 1),
      hardviz_core::settings::HardwareArchiveSettings::NATIVE_DEFAULT_RETENTION_DAYS
    );
  }

  /// A directory with only a pre-existing SQLite source (a plain SQLite
  /// installation from before native databases existed, or one just past
  /// its first migration) is not fresh, and keeps the SQLite-era default.
  #[test]
  fn a_directory_with_only_a_sqlite_source_is_not_fresh() {
    let directory = tempfile::tempdir().unwrap();
    let paths = paths(directory.path());
    std::fs::write(&paths.source_database, b"sqlite artifact").unwrap();

    assert!(!is_fresh_profile(&paths));
    assert_eq!(
      default_hardware_archive_retention_days(&paths, 1),
      hardviz_core::settings::HardwareArchiveSettings::SQLITE_DEFAULT_RETENTION_DAYS
    );
  }

  /// A profile that already selected a native database - the state a fresh
  /// install reaches moments after the empty-directory case above - is not
  /// "fresh" by this helper's own definition, but still resolves to the
  /// native default through `inspect_startup_authority` itself.
  #[tokio::test]
  async fn a_selected_native_profile_is_not_fresh_and_still_uses_the_native_default() {
    use hardviz_persistence::database::native_database::create_empty_native_database;

    let directory = tempfile::tempdir().unwrap();
    let paths = paths(directory.path());
    create_empty_native_database(
      paths.clone(),
      crate::database::native_schema::get_native_schema(),
    )
    .await
    .unwrap();

    assert!(!is_fresh_profile(&paths));
    assert_eq!(
      default_hardware_archive_retention_days(
        &paths,
        crate::database::native_schema::NATIVE_SCHEMA_VERSION
      ),
      hardviz_core::settings::HardwareArchiveSettings::NATIVE_DEFAULT_RETENTION_DAYS
    );
  }

  mod schema_upgrade {
    use hardviz_core::settings::{CoreSettings, HardwareArchiveSettings};
    use hardviz_persistence::database::native_database::{
      NativeIdentity, NativeIdentityMode, NativeSchemaUpgrade,
      create_empty_native_database,
    };

    use super::*;
    use crate::models::hardware_archive::HardwareArchiveSettings as WireSettings;

    static V1_IDENTITIES: &[NativeIdentity] = &[NativeIdentity {
      table: "archive",
      column: "id",
      mode: NativeIdentityMode::RowId,
    }];
    static V2_IDENTITIES: &[NativeIdentity] = &[
      NativeIdentity {
        table: "archive",
        column: "id",
        mode: NativeIdentityMode::RowId,
      },
      NativeIdentity {
        table: "native_only",
        column: "id",
        mode: NativeIdentityMode::NativeOnly,
      },
    ];
    static V1_TO_V2: &[NativeSchemaUpgrade] = &[NativeSchemaUpgrade {
      from: 1,
      to: 2,
      sql: "CREATE TABLE native_only (id BIGINT PRIMARY KEY)",
    }];
    static FAILING_V1_TO_V2: &[NativeSchemaUpgrade] = &[NativeSchemaUpgrade {
      from: 1,
      to: 2,
      sql: "CREATE TABLE native_only (id BIGINT PRIMARY KEY); \
            SELECT * FROM a_table_that_does_not_exist",
    }];

    fn v1() -> NativeSchemaDefinition {
      NativeSchemaDefinition {
        version: 1,
        sql: "CREATE TABLE archive (id BIGINT PRIMARY KEY)",
        tables: &["archive"],
        native_only_tables: &[],
        timestamp_columns: &[],
        identities: V1_IDENTITIES,
        upgrades: &[],
      }
    }

    fn v2_with(upgrades: &'static [NativeSchemaUpgrade]) -> NativeSchemaDefinition {
      NativeSchemaDefinition {
        version: 2,
        native_only_tables: &["native_only"],
        identities: V2_IDENTITIES,
        upgrades,
        ..v1()
      }
    }

    async fn selected_v1(directory: &std::path::Path) -> AuthorityPaths {
      let paths = paths(directory);
      create_empty_native_database(paths.clone(), v1())
        .await
        .unwrap();
      paths
    }

    /// The ordering hazard: read before the upgrade, the selected database
    /// is a version mismatch and the default falls back to the SQLite value.
    /// `prepare_native_startup` upgrades first, so the upgrade boot keeps the
    /// native default.
    #[tokio::test]
    async fn the_upgrade_boot_keeps_the_native_retention_default() {
      let directory = tempfile::tempdir().unwrap();
      let paths = selected_v1(directory.path()).await;
      assert_eq!(
        default_hardware_archive_retention_days(&paths, 2),
        HardwareArchiveSettings::SQLITE_DEFAULT_RETENTION_DAYS
      );

      let prepared = prepare_native_startup(&paths, v2_with(V1_TO_V2));

      assert_eq!(prepared.schema_upgrade, Ok(()));
      assert_eq!(
        prepared.default_retention_days,
        HardwareArchiveSettings::NATIVE_DEFAULT_RETENTION_DAYS
      );
      assert_eq!(
        inspect_startup_authority(&paths, 2),
        DatabaseLifecycleState::NativeAuthoritative
      );
    }

    #[tokio::test]
    async fn a_failed_upgrade_is_the_startup_issue() {
      let directory = tempfile::tempdir().unwrap();
      let paths = selected_v1(directory.path()).await;

      let prepared = prepare_native_startup(&paths, v2_with(FAILING_V1_TO_V2));

      assert!(matches!(
        prepared.schema_upgrade,
        Err(LifecycleIssue::NativeSchemaUpgradeFailed { .. })
      ));
      // The rolled-back database still reads as a version mismatch, but it is
      // the selected authority, so a never-saved Retention Period must not
      // resolve to the shorter SQLite default.
      assert_eq!(
        default_hardware_archive_retention_days(&paths, 2),
        HardwareArchiveSettings::SQLITE_DEFAULT_RETENTION_DAYS
      );
      assert_eq!(
        prepared.default_retention_days,
        HardwareArchiveSettings::NATIVE_DEFAULT_RETENTION_DAYS
      );
      let state = with_schema_upgrade_outcome(
        prepared.schema_upgrade,
        inspect_startup_authority(&paths, 2),
      );
      assert!(matches!(
        state,
        DatabaseLifecycleState::ActionRequired(
          LifecycleIssue::NativeSchemaUpgradeFailed { .. }
        )
      ));
      // Rolled back: this build's predecessor still runs it.
      assert_eq!(
        inspect_startup_authority(&paths, 1),
        DatabaseLifecycleState::NativeAuthoritative
      );
    }

    /// #2736: a downgrade boot cannot confirm the native authority, so it
    /// shows the SQLite default. Saving another preference in that session
    /// must not turn that default into a choice that later shortens how long
    /// native history is kept.
    #[tokio::test]
    async fn a_save_on_a_downgrade_boot_does_not_shorten_native_retention() {
      let directory = tempfile::tempdir().unwrap();
      let paths = paths(directory.path());
      let settings_path = directory.path().join("settings.json");
      let newer = v2_with(V1_TO_V2);
      create_empty_native_database(paths.clone(), newer)
        .await
        .unwrap();
      let boot = |schema| {
        CoreSettings::load_from_path_with_retention_default(
          &settings_path,
          prepare_native_startup(&paths, schema).default_retention_days,
        )
        .unwrap()
      };

      let mut downgraded = boot(v1());
      assert_eq!(
        WireSettings::from(downgraded.hardware_archive.clone()).retention_days,
        HardwareArchiveSettings::SQLITE_DEFAULT_RETENTION_DAYS
      );
      downgraded.storage_health.enabled = !downgraded.storage_health.enabled;
      crate::services::settings_service::update_settings_file(
        &settings_path,
        |document| downgraded.merge_into_document(document),
      )
      .unwrap();

      assert_eq!(
        WireSettings::from(boot(newer).hardware_archive).retention_days,
        HardwareArchiveSettings::NATIVE_DEFAULT_RETENTION_DAYS
      );
    }

    /// A selection whose marker never landed, on a database one version
    /// behind this build: the upgrade writes the marker for the version it
    /// reaches. Without it, the startup repair would restore the marker at
    /// the old version and startup would stop on a version mismatch, with
    /// Reset among the offered actions.
    #[tokio::test]
    async fn a_selected_database_without_its_marker_still_upgrades_at_startup() {
      let directory = tempfile::tempdir().unwrap();
      let paths = selected_v1(directory.path()).await;
      std::fs::remove_file(&paths.marker).unwrap();

      let prepared = prepare_native_startup(&paths, v2_with(V1_TO_V2));

      assert_eq!(prepared.schema_upgrade, Ok(()));
      assert_eq!(
        prepared.default_retention_days,
        HardwareArchiveSettings::NATIVE_DEFAULT_RETENTION_DAYS
      );
      assert_eq!(
        with_schema_upgrade_outcome(
          prepared.schema_upgrade,
          inspect_startup_authority(&paths, 2)
        ),
        DatabaseLifecycleState::NativeAuthoritative
      );
      let MarkerFacts::Present(marker) = observe_authority(&paths, 2).marker else {
        panic!("the upgrade must have written a readable marker");
      };
      assert_eq!(marker.schema_version, 2);
    }

    /// An interruption between the database commit and the marker write is
    /// repaired at startup rather than reported.
    #[tokio::test]
    async fn a_marker_left_behind_by_the_upgrade_is_repaired_at_startup() {
      let directory = tempfile::tempdir().unwrap();
      let paths = selected_v1(directory.path()).await;
      let marker_before = std::fs::read(&paths.marker).unwrap();
      assert_eq!(
        prepare_native_startup(&paths, v2_with(V1_TO_V2)).schema_upgrade,
        Ok(())
      );
      std::fs::write(&paths.marker, marker_before).unwrap();

      assert_eq!(
        inspect_startup_authority(&paths, 2),
        DatabaseLifecycleState::NativeAuthoritative
      );
      let MarkerFacts::Present(marker) = observe_authority(&paths, 2).marker else {
        panic!("the repair must have rewritten a readable marker");
      };
      assert_eq!(marker.schema_version, 2);
    }

    #[test]
    fn only_a_failed_upgrade_behind_an_action_required_state_replaces_it() {
      let failed = || {
        Err(LifecycleIssue::NativeSchemaUpgradeFailed {
          message: "the upgrade step failed".to_owned(),
        })
      };
      let mismatch = DatabaseLifecycleState::ActionRequired(LifecycleIssue::Authority(
        AuthorityInconsistency::SchemaVersionMismatch,
      ));

      assert_eq!(
        with_schema_upgrade_outcome(failed(), mismatch.clone()),
        DatabaseLifecycleState::ActionRequired(
          LifecycleIssue::NativeSchemaUpgradeFailed {
            message: "the upgrade step failed".to_owned(),
          }
        )
      );
      // The database committed and the marker was repaired.
      assert_eq!(
        with_schema_upgrade_outcome(
          failed(),
          DatabaseLifecycleState::NativeAuthoritative
        ),
        DatabaseLifecycleState::NativeAuthoritative
      );
      assert_eq!(
        with_schema_upgrade_outcome(Ok(()), mismatch.clone()),
        mismatch
      );
    }
  }

  #[test]
  fn sqlite_is_authoritative_only_while_still_the_live_source() {
    assert!(sqlite_source_is_authoritative(
      &DatabaseLifecycleState::SqliteAuthoritative
    ));
    assert!(sqlite_source_is_authoritative(
      &DatabaseLifecycleState::ConversionRecoverable { resumable: true }
    ));
    assert!(sqlite_source_is_authoritative(
      &DatabaseLifecycleState::ConversionRecoverable { resumable: false }
    ));

    assert!(!sqlite_source_is_authoritative(
      &DatabaseLifecycleState::NativeAuthoritative
    ));
    assert!(!sqlite_source_is_authoritative(
      &DatabaseLifecycleState::Converting(ConversionProgress::Reconciling)
    ));
    assert!(!sqlite_source_is_authoritative(
      &DatabaseLifecycleState::ActionRequired(LifecycleIssue::Authority(
        AuthorityInconsistency::SourceDatabaseMissing
      ))
    ));
  }

  #[test]
  fn database_is_writable_through_dispatch_except_quiesced_conversion_or_blocked() {
    for state in [
      DatabaseLifecycleState::SqliteAuthoritative,
      DatabaseLifecycleState::ConversionRecoverable { resumable: true },
      DatabaseLifecycleState::ConversionRecoverable { resumable: false },
      // Live producers are still writing to SQLite during these stages and
      // reconciliation will capture them.
      DatabaseLifecycleState::Converting(ConversionProgress::Preflight),
      DatabaseLifecycleState::Converting(ConversionProgress::BuildingCandidate),
      DatabaseLifecycleState::Converting(ConversionProgress::Finalizing),
      // Unlike `sqlite_source_is_authoritative`, writable: dispatch answers
      // it from the native database.
      DatabaseLifecycleState::NativeAuthoritative,
    ] {
      assert!(database_writable(&state), "{state:?}");
    }

    for state in [
      DatabaseLifecycleState::Converting(ConversionProgress::PausingProducers),
      DatabaseLifecycleState::Converting(ConversionProgress::Reconciling),
      DatabaseLifecycleState::Converting(ConversionProgress::Selecting),
      DatabaseLifecycleState::Converting(ConversionProgress::ResumingProducers),
      DatabaseLifecycleState::ActionRequired(LifecycleIssue::Authority(
        AuthorityInconsistency::SourceDatabaseMissing,
      )),
      DatabaseLifecycleState::ActionRequired(LifecycleIssue::NativeOpenFailed {
        message: "could not open handle".to_string(),
      }),
    ] {
      assert!(!database_writable(&state), "{state:?}");
    }
  }

  /// After a failed or cancelled conversion, `run_conversion`
  /// (`app::native_conversion`) resumes the paused producers because SQLite
  /// stayed authoritative throughout - see that function's own comment at
  /// its resume/stay-paused branch. A write through dispatch must be
  /// allowed in the same two cases, the same way reads are (see
  /// `app::database_availability::database_available`), or on-demand writes
  /// like `refresh_storage_devices` would be refused for the rest of the
  /// session over an attempt that already resolved onto a healthy SQLite.
  #[test]
  fn database_is_writable_after_a_failed_or_cancelled_conversion() {
    for state in [
      DatabaseLifecycleState::ActionRequired(LifecycleIssue::ConversionFailed {
        step: ConversionProgress::BuildingCandidate,
        message: "disk full".to_string(),
      }),
      // A preflight failure with the source present (e.g. insufficient disk
      // space) is the same retryable case, not the `Authority(..)` refusal
      // tested above for a positively missing source.
      DatabaseLifecycleState::ActionRequired(LifecycleIssue::ConversionFailed {
        step: ConversionProgress::Preflight,
        message: "insufficient workspace".to_string(),
      }),
      DatabaseLifecycleState::ActionRequired(LifecycleIssue::ConversionCancelled {
        step: ConversionProgress::BuildingCandidate,
      }),
    ] {
      assert!(database_writable(&state), "{state:?}");
    }
  }

  #[test]
  fn native_lifecycle_owner_starts_sqlite_authoritative_with_no_database() {
    let owner = NativeLifecycleOwner::new();
    assert_eq!(owner.state(), DatabaseLifecycleState::SqliteAuthoritative);
    assert!(owner.selected_database().is_none());
  }

  #[tokio::test]
  async fn native_lifecycle_owner_round_trips_state() {
    let owner = NativeLifecycleOwner::new();
    owner
      .set_state(DatabaseLifecycleState::NativeAuthoritative)
      .await;
    assert_eq!(owner.state(), DatabaseLifecycleState::NativeAuthoritative);
  }

  #[test]
  fn only_an_older_unselected_file_beside_its_source_is_superseded() {
    let facts = |state, schema_version| AuthorityFacts {
      source_database_present: true,
      native_database_present: true,
      native_database_file_name: "hv-database.duckdb".to_owned(),
      native_write_ahead_log_present: false,
      work_directory_present: false,
      marker: MarkerFacts::Absent,
      native_metadata: NativeMetadataFacts::Legacy {
        state,
        schema_version,
      },
      expected_schema_version: 2,
    };
    let unselected = NativeState::FinalizedUnselected;

    assert!(holds_superseded_conversion_output(&facts(unselected, 1)));
    // Resumable by this build, and by the newer build that wrote it.
    assert!(!holds_superseded_conversion_output(&facts(unselected, 2)));
    assert!(!holds_superseded_conversion_output(&facts(unselected, 3)));
    // The selected file is the user's history, and without a source there is
    // nothing to convert again.
    assert!(!holds_superseded_conversion_output(&facts(
      NativeState::Selected,
      1
    )));
    assert!(!holds_superseded_conversion_output(&AuthorityFacts {
      source_database_present: false,
      ..facts(unselected, 1)
    }));
    assert!(!holds_superseded_conversion_output(&AuthorityFacts {
      marker: MarkerFacts::Unreadable,
      ..facts(unselected, 1)
    }));
  }

  #[test]
  fn a_preexisting_wal_does_not_hide_the_explicit_recovery_inspection() {
    let facts = AuthorityFacts {
      source_database_present: true,
      native_database_present: true,
      native_database_file_name: "hv-database.duckdb".to_owned(),
      native_write_ahead_log_present: true,
      work_directory_present: false,
      marker: MarkerFacts::Absent,
      native_metadata: NativeMetadataFacts::Unreadable,
      expected_schema_version: 1,
    };

    assert_eq!(
      native_rebuild_availability(&facts),
      Some(AuthorityInconsistency::NativeMetadataUnreadable)
    );
  }

  /// A real, production-built "selected, marker missing" database: SQLite
  /// through App's own migrations, converted through the same candidate,
  /// finalize, reconcile and select calls the driver uses, with the marker
  /// deleted afterward to simulate the one interruption window
  /// `select_native_database`'s own documentation names. Nothing here
  /// hand-writes a native file.
  async fn selected_database_with_marker_removed(
    directory: &std::path::Path,
  ) -> AuthorityPaths {
    use hardviz_persistence::database::candidate_database::build_candidate_database;
    use hardviz_persistence::database::migrate;
    use hardviz_persistence::database::native_database::{
      finalize_candidate_database, reconcile_native_database, select_native_database,
    };
    use sqlx::ConnectOptions;
    use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};

    let paths = paths(directory);
    let candidate = directory.join("candidate.duckdb");

    let options = SqliteConnectOptions::new()
      .filename(&paths.source_database)
      .create_if_missing(true)
      .disable_statement_logging();
    let pool = SqlitePoolOptions::new()
      .max_connections(1)
      .connect_with(options)
      .await
      .unwrap();
    migrate::run_on_pool(&pool, crate::database::migration::get_migrations())
      .await
      .unwrap();
    pool.close().await;

    build_candidate_database(
      &paths.source_database,
      &candidate,
      crate::database::migration::get_migrations(),
    )
    .await
    .unwrap();
    finalize_candidate_database(
      &candidate,
      &paths.native_database,
      crate::database::native_schema::get_native_schema(),
    )
    .await
    .unwrap();
    let (_report, verified) = reconcile_native_database(
      &paths.source_database,
      &paths.native_database,
      crate::database::migration::get_migrations(),
      crate::database::native_schema::get_native_schema(),
    )
    .await
    .unwrap();
    select_native_database(paths.clone(), verified)
      .await
      .unwrap();

    // Simulate the one interruption window: the database committed
    // `selected`, but the marker write never landed.
    std::fs::remove_file(&paths.marker).unwrap();
    paths
  }

  #[tokio::test]
  async fn a_committed_selection_without_its_marker_is_repaired_rather_than_reported() {
    let directory = tempfile::tempdir().unwrap();
    let paths = selected_database_with_marker_removed(directory.path()).await;

    let state = inspect_startup_authority(
      &paths,
      crate::database::native_schema::NATIVE_SCHEMA_VERSION,
    );

    assert_eq!(state, DatabaseLifecycleState::NativeAuthoritative);
    assert!(
      paths.marker.is_file(),
      "the repair must have rewritten the marker"
    );
  }

  #[tokio::test]
  async fn set_state_if_writes_only_when_the_predicate_holds_for_the_current_state() {
    let owner = NativeLifecycleOwner::new();

    let refused = owner
      .set_state_if(
        |state| matches!(state, DatabaseLifecycleState::NativeAuthoritative),
        DatabaseLifecycleState::Converting(ConversionProgress::Preflight),
      )
      .await;
    assert!(!refused);
    assert_eq!(owner.state(), DatabaseLifecycleState::SqliteAuthoritative);

    let applied = owner
      .set_state_if(
        |state| matches!(state, DatabaseLifecycleState::SqliteAuthoritative),
        DatabaseLifecycleState::Converting(ConversionProgress::Preflight),
      )
      .await;
    assert!(applied);
    assert_eq!(
      owner.state(),
      DatabaseLifecycleState::Converting(ConversionProgress::Preflight)
    );
  }

  #[tokio::test]
  async fn set_state_if_evaluates_the_predicate_against_the_state_at_call_time_not_a_cached_read()
   {
    let owner = NativeLifecycleOwner::new();
    // A state change between an earlier `state()` read and this call must
    // still be what the predicate sees - this is the whole point of
    // `set_state_if` over a separate read-then-write.
    owner
      .set_state(DatabaseLifecycleState::NativeAuthoritative)
      .await;

    let applied = owner
      .set_state_if(
        |state| matches!(state, DatabaseLifecycleState::SqliteAuthoritative),
        DatabaseLifecycleState::Converting(ConversionProgress::Preflight),
      )
      .await;

    assert!(!applied);
    assert_eq!(owner.state(), DatabaseLifecycleState::NativeAuthoritative);
  }

  /// #3069: the rebuild entry used plain `set_state` to enter `Preflight`,
  /// which reopened the write gate from a non-writable state before the
  /// preflight had checked anything. Both methods now apply the same rule.
  ///
  /// Asserts on the gate value this owner applied, not on the process-wide
  /// gate, so other tests' owners driving that gate in parallel threads
  /// cannot change what this test observes.
  #[tokio::test]
  async fn set_state_into_preflight_from_a_non_writable_state_keeps_the_gate_closed() {
    let owner = NativeLifecycleOwner::new();
    owner
      .set_state(DatabaseLifecycleState::ActionRequired(
        LifecycleIssue::NativeOpenFailed {
          message: "could not open handle".to_string(),
        },
      ))
      .await;
    assert_eq!(owner.applied_gate(), Some(false));

    owner
      .set_state(DatabaseLifecycleState::Converting(
        ConversionProgress::Preflight,
      ))
      .await;
    assert_eq!(
      owner.applied_gate(),
      Some(false),
      "entering preflight must not reopen the gate before it has checked anything"
    );

    owner
      .set_state(DatabaseLifecycleState::Converting(
        ConversionProgress::BuildingCandidate,
      ))
      .await;
    assert_eq!(owner.applied_gate(), Some(true));
  }

  /// #3316: an owner must not exist in a state startup did not decide, nor with
  /// a write gate that disagrees with it.
  #[tokio::test]
  async fn an_owner_starts_in_the_decided_state_with_a_matching_gate() {
    for (state, writable) in [
      (
        DatabaseLifecycleState::ActionRequired(LifecycleIssue::NativeOpenFailed {
          message: "could not open handle".to_string(),
        }),
        false,
      ),
      (DatabaseLifecycleState::NativeAuthoritative, true),
      (DatabaseLifecycleState::SqliteAuthoritative, true),
    ] {
      let owner = NativeLifecycleOwner::with_startup_state(state.clone()).await;
      assert_eq!(owner.state(), state);
      assert_eq!(owner.applied_gate(), Some(writable), "{state:?}");
    }
  }

  /// #3069: concurrent transitions apply their gate updates in the order of
  /// their state writes, so the gate always ends matching the final state.
  /// Like the test above, it reads the gate value this owner applied rather
  /// than the process-wide gate.
  #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
  async fn concurrent_transitions_leave_the_gate_matching_the_final_state() {
    let owner = std::sync::Arc::new(NativeLifecycleOwner::new());
    for round in 0..200 {
      let closing = {
        let owner = std::sync::Arc::clone(&owner);
        tokio::spawn(async move {
          owner
            .set_state(DatabaseLifecycleState::Converting(
              ConversionProgress::PausingProducers,
            ))
            .await;
        })
      };
      let opening = {
        let owner = std::sync::Arc::clone(&owner);
        tokio::spawn(async move {
          owner
            .set_state(DatabaseLifecycleState::SqliteAuthoritative)
            .await;
        })
      };
      closing.await.unwrap();
      opening.await.unwrap();

      let writable = database_writable(&owner.state());
      assert_eq!(
        owner.applied_gate(),
        Some(writable),
        "round {round}: the gate must match the final state"
      );
    }
  }

  #[test]
  fn optimistic_preflight_from_non_writable_state_keeps_write_gate_closed() {
    let preflight = DatabaseLifecycleState::Converting(ConversionProgress::Preflight);
    assert!(gate_writable_after_transition(true, &preflight));
    assert!(!gate_writable_after_transition(false, &preflight));
    assert!(gate_writable_after_transition(
      false,
      &DatabaseLifecycleState::NativeAuthoritative
    ));
    assert!(!gate_writable_after_transition(
      true,
      &DatabaseLifecycleState::Converting(ConversionProgress::PausingProducers)
    ));
  }
}
