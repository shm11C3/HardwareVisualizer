//! #2136: the explicit-user-intent commands that surface the native
//! database conversion lifecycle to the frontend and start/cancel it.
//!
//! Conversion never starts on its own - `lib::run` never calls
//! [`crate::app::native_conversion::run_conversion`], only these commands
//! do, and only in response to a frontend action. Progress and failures
//! read from [`crate::app::native_lifecycle::NativeLifecycleOwner`], the
//! App's single lifecycle state owner, rather than a second source of
//! truth.
//!
//! Registered unconditionally (both feature states compile and are part
//! of the stable command surface) so the frontend never has to special-case
//! a missing command; [`get_database_conversion_state`] reports
//! `NotSupported` when the `duckdb-archive` feature is off, and the
//! frontend hides the entry point on that value.

use tauri::command;

use crate::models::database_conversion::{
  DatabaseConversionSpace, DatabaseConversionState, SqliteRecoveryCopy,
};

#[command]
pub async fn get_database_conversion_state(
  app: tauri::AppHandle,
) -> DatabaseConversionState {
  imp::get_database_conversion_state(app).await
}

/// The free space a conversion started now would need, by the same estimate its
/// preflight enforces, so a user can see it before deciding to convert.
#[command]
pub async fn get_database_conversion_space(
  app: tauri::AppHandle,
) -> Result<DatabaseConversionSpace, String> {
  imp::get_database_conversion_space(app).await
}

/// The SQLite recovery copy still on disk, or `null` when there is none.
#[command]
pub async fn get_sqlite_recovery_copy() -> Result<Option<SqliteRecoveryCopy>, String> {
  imp::get_sqlite_recovery_copy().await
}

/// Permanently delete the SQLite recovery copy. Refuses unless the native database is selected and working.
#[command]
pub async fn remove_sqlite_recovery_copy(app: tauri::AppHandle) -> Result<(), String> {
  imp::remove_sqlite_recovery_copy(app).await
}

/// Start a conversion attempt if one is not already running. Returns
/// immediately; the frontend polls [`get_database_conversion_state`] for
/// progress, the same state vocabulary a startup recovery reads.
#[command]
pub async fn start_database_conversion(app: tauri::AppHandle) -> Result<(), String> {
  imp::start_database_conversion(app).await
}

/// After the user asks for a recovery check, validate SQLite and verify under
/// the DuckDB writer lock that the native file is finalized but unselected.
/// Move it to a retained backup and start conversion only when those checks
/// pass; otherwise leave the database files in place.
#[command]
pub async fn rebuild_native_database_from_sqlite(
  app: tauri::AppHandle,
) -> Result<(), String> {
  imp::rebuild_native_database_from_sqlite(app).await
}

/// Ask the currently running conversion to stop at the next step boundary.
/// A no-op (not an error) if nothing is running: cancellation racing
/// completion is expected, not exceptional.
#[command]
pub async fn cancel_database_conversion(app: tauri::AppHandle) -> Result<(), String> {
  imp::cancel_database_conversion(app).await
}

#[cfg(feature = "duckdb-archive")]
mod imp {
  use tauri::Manager;

  use crate::app::native_conversion::{
    AttemptClaim, ClaimedStart, ConversionCancellation, ConversionError,
    ConversionOutcome, ConversionRuntime, ConversionTarget, ProducerResumers,
    SelectionHandoff, await_conversion_task, build_producer_resumers, run_conversion,
    stale_conversion_work_bytes,
  };
  use crate::app::native_lifecycle::{
    ConversionProgress, DatabaseLifecycleState, LifecycleIssue, NativeLifecycleOwner,
  };
  use crate::app::native_maintenance;
  use crate::database::native_paths;
  use crate::models::database_conversion::{
    DatabaseConversionSpace, DatabaseConversionState, SqliteRecoveryCopy,
  };
  use crate::workers::WorkersState;
  use crate::{log_error, log_info};
  use hardviz_persistence::database::candidate_database::verify_source_schema;
  use hardviz_persistence::database::native_database::{
    ConversionSpacePlan, NativeDatabaseError, archive_unselected_native_for_rebuild,
    plan_conversion_space,
  };
  use hardviz_persistence::database::native_schema;

  pub(super) async fn get_database_conversion_state(
    app: tauri::AppHandle,
  ) -> DatabaseConversionState {
    crate::models::database_conversion::conversion_state_for(
      app.state::<NativeLifecycleOwner>().state(),
      app.state::<ConversionRuntime>().unverified_sqlite_source(),
    )
  }

  pub(super) async fn get_database_conversion_space(
    app: tauri::AppHandle,
  ) -> Result<DatabaseConversionSpace, String> {
    let state = app.state::<NativeLifecycleOwner>().state();
    tauri::async_runtime::spawn_blocking(move || {
      let workspace = native_paths::database_directory();
      let paths = native_paths::authority_paths();
      let plan = plan_conversion_space(
        &paths.source_database,
        &workspace,
        None,
        finalized_already_exists(&state, &paths.native_database),
      );
      conversion_space(plan, stale_conversion_work_bytes(&workspace))
    })
    .await
    .map_err(|error| error.to_string())?
  }

  /// Whether a conversion started from `state` resumes from the finalized
  /// native file instead of writing another one.
  ///
  /// An attempt that stopped before selection keeps no record of that file in
  /// `state`, so the disk answers. Only the file's presence is read: opening
  /// the database here could collide with a retry that is starting.
  fn finalized_already_exists(
    state: &DatabaseLifecycleState,
    native_database: &std::path::Path,
  ) -> bool {
    match state {
      DatabaseLifecycleState::ConversionRecoverable { resumable } => *resumable,
      DatabaseLifecycleState::ActionRequired(
        LifecycleIssue::ConversionFailed { .. }
        | LifecycleIssue::ConversionCancelled { .. },
      ) => native_database.is_file(),
      _ => false,
    }
  }

  /// Too little space is an answer here, not a failure. `reclaimable_bytes` is
  /// what a conversion deletes before it checks for space itself.
  fn conversion_space(
    plan: Result<ConversionSpacePlan, NativeDatabaseError>,
    reclaimable_bytes: u64,
  ) -> Result<DatabaseConversionSpace, String> {
    match plan {
      Ok(ConversionSpacePlan {
        required_bytes,
        available_bytes,
        ..
      })
      | Err(NativeDatabaseError::InsufficientWorkspace {
        required_bytes,
        available_bytes,
        ..
      }) => Ok(DatabaseConversionSpace {
        required_bytes,
        available_bytes: available_bytes.saturating_add(reclaimable_bytes),
      }),
      Err(error) => Err(error.to_string()),
    }
  }

  pub(super) async fn get_sqlite_recovery_copy()
  -> Result<Option<SqliteRecoveryCopy>, String> {
    let source = native_paths::authority_paths().source_database;
    let copy = tauri::async_runtime::spawn_blocking(move || {
      native_maintenance::inspect_retired_copy(&source)
    })
    .await
    .map_err(|error| error.to_string())?
    .map_err(|error| error.to_string())?;
    Ok(copy.map(|copy| {
      SqliteRecoveryCopy {
        size_bytes: copy.size_bytes,
        last_modified_ms: copy
          .last_modified
          .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
          .and_then(|elapsed| u64::try_from(elapsed.as_millis()).ok()),
      }
    }))
  }

  pub(super) async fn remove_sqlite_recovery_copy(
    app: tauri::AppHandle,
  ) -> Result<(), String> {
    let state = app.state::<NativeLifecycleOwner>().state();
    let source = native_paths::authority_paths().source_database;
    // The checkpoint goes through the live database, so it fails when the
    // history the copy backs up cannot actually be reached.
    remove_recovery_copy_when_native_works(
      &state,
      hardviz_persistence::database::dispatch::checkpoint(),
      source,
    )
    .await
    .inspect_err(|error| {
      log_error!(
        "the SQLite recovery copy was not removed",
        "commands::database_conversion::remove_sqlite_recovery_copy",
        Some(error.clone())
      );
    })?;
    log_info!(
      "removed the SQLite recovery copy at the user's request",
      "commands::database_conversion::remove_sqlite_recovery_copy",
      None::<&str>
    );
    Ok(())
  }

  async fn remove_recovery_copy_when_native_works<E: std::fmt::Display>(
    state: &DatabaseLifecycleState,
    native_check: impl Future<Output = Result<(), E>>,
    source: std::path::PathBuf,
  ) -> Result<(), String> {
    if !matches!(state, DatabaseLifecycleState::NativeAuthoritative) {
      return Err("the native database is not selected".to_owned());
    }
    native_check
      .await
      .map_err(|error| format!("the native database could not be used: {error}"))?;
    tauri::async_runtime::spawn_blocking(move || {
      native_maintenance::remove_retired_copy(&source)
    })
    .await
    .map_err(|error| error.to_string())?
    .map_err(|error| error.to_string())
  }

  pub(super) async fn start_database_conversion(
    app: tauri::AppHandle,
  ) -> Result<(), String> {
    let runtime_handle = tauri::async_runtime::handle().inner().clone();
    let conversion_runtime = app.state::<ConversionRuntime>();
    let owner_for_start_state = app.state::<NativeLifecycleOwner>();

    // Claims the in-progress flag, resolves the bus, and marks `owner` as
    // `Converting` - all atomically with the claim - so a caller that polls
    // `get_database_conversion` right after this command resolves never
    // reads a pre-start state; see
    // `ConversionRuntime::begin_attempt_marking_converting`'s own
    // documentation for the race this closes, why it is safe to mark
    // `owner` on a successful claim, and why a claim is refused (and
    // `owner` left untouched) whenever `owner`'s current state is not one a
    // start actually begins from. The claim also returns the state it
    // replaced, which the recovery restart decision after the attempt needs.
    let Some(ClaimedStart {
      cancellation,
      bus,
      previous_state,
    }) = conversion_runtime
      .begin_attempt_marking_converting(&owner_for_start_state)
      .await?
    else {
      // Nothing to do: either another attempt already claimed it (the
      // frontend already shows that attempt's progress), or `owner` was
      // already past the point a start begins from (e.g.
      // `NativeAuthoritative`, `ActionRequired`) - neither is an error.
      return Ok(());
    };

    let resumers = build_producer_resumers(&app, bus.clone(), runtime_handle.clone());
    let paths = native_paths::authority_paths();
    let expected_schema_version = native_schema::NATIVE_SCHEMA_VERSION;
    let target = ConversionTarget {
      paths: paths.clone(),
      workspace: native_paths::database_directory(),
      expected_schema_version,
    };

    // Run on the shared Tokio runtime rather than awaiting inline: the
    // command must return promptly so the frontend can start polling
    // progress, and `run_conversion` legitimately runs for as long as the
    // preflight/candidate/finalize/reconcile steps take. `app` (an
    // `AppHandle`, cheap to clone and `'static`) moves into the task so
    // `NativeLifecycleOwner`/`WorkersState`/`ConversionRuntime` are looked
    // up fresh here rather than trying to smuggle a borrowed `State` across
    // the spawn boundary.
    let app_for_task = app.clone();
    runtime_handle.clone().spawn(async move {
      // Looked up fresh here too, not carried across the spawn boundary -
      // see the comment above this task's construction.
      let conversion_runtime = app_for_task.state::<ConversionRuntime>();
      let claim = AttemptClaim(conversion_runtime.inner());
      let owner = app_for_task.state::<NativeLifecycleOwner>();
      let workers = app_for_task.state::<WorkersState>();

      let conversion = spawn_conversion(
        &app_for_task,
        &runtime_handle,
        target,
        resumers,
        cancellation,
      );
      let result = await_conversion_task(
        conversion,
        &owner,
        &workers,
        &paths,
        expected_schema_version,
        SelectionHandoff::ThroughDispatch,
        || build_producer_resumers(&app_for_task, bus, runtime_handle.clone()),
      )
      .await;

      match &result {
        Some(Ok(outcome)) => log_info!(
          "explicit database conversion attempt finished",
          "commands::database_conversion::start_database_conversion",
          Some(format!("{outcome:?}"))
        ),
        Some(Err(error)) => log_error!(
          "explicit database conversion attempt failed",
          "commands::database_conversion::start_database_conversion",
          Some(error.to_string())
        ),
        // `await_conversion_task` already logged why there is no result.
        None => {}
      }

      let restart_after_recovery = should_restart_after_recovery_retry(
        &previous_state,
        result.as_ref().and_then(|result| result.as_ref().ok()),
        &owner.state(),
      );

      drop(claim);

      if restart_after_recovery {
        log_info!(
          "restarting after native database recovery so startup services can initialize",
          "commands::database_conversion::start_database_conversion",
          None::<&str>
        );
        // The shared restart handoff (#3067): the replacement waits for this
        // process to exit (`--wait-for-parent`), so on Windows it is not
        // taken for a second instance by the dying parent, and every producer
        // and the dispatch owner close before this process exits. Even if
        // native close reports an error, process exit releases any remaining
        // handle and the next startup rechecks durable authority.
        if let Err(error) =
          crate::services::system_service::restart_app(&app_for_task).await
        {
          // `restart_app` fails before it stops anything, so this process
          // would keep running without the startup services the restart is
          // for. Fall back to Tauri's own restart, after the same shutdown,
          // as before the shared handoff.
          log_error!(
            "recovery restart could not start the replacement process; falling back to Tauri restart",
            "commands::database_conversion::start_database_conversion",
            Some(error)
          );
          if let Err(error) = workers.terminate_all().await {
            log_error!(
              "native database shutdown reported an error before recovery restart",
              "commands::database_conversion::start_database_conversion",
              Some(error)
            );
          }
          app_for_task.restart();
        }
      }
    });

    Ok(())
  }

  pub(super) async fn rebuild_native_database_from_sqlite(
    app: tauri::AppHandle,
  ) -> Result<(), String> {
    let runtime_handle = tauri::async_runtime::handle().inner().clone();
    let conversion_runtime = app.state::<ConversionRuntime>();
    let Some((cancellation, bus)) = conversion_runtime.begin_attempt_with_bus()? else {
      return Ok(());
    };

    let owner = app.state::<NativeLifecycleOwner>();
    // Check and enter `Preflight` in one transition, so a state written in
    // between cannot be overwritten, and so the owner's `Preflight` rule
    // keeps the write gate closed when this starts from a non-writable
    // state (#3069).
    let entered = owner.selected_database().is_none()
      && owner
        .set_state_if(
          |state| !matches!(state, DatabaseLifecycleState::NativeAuthoritative),
          DatabaseLifecycleState::Converting(ConversionProgress::Preflight),
        )
        .await;
    if !entered {
      conversion_runtime.end_attempt();
      return Err(
        "the selected native database cannot be rebuilt from SQLite".to_owned(),
      );
    }

    let paths = native_paths::authority_paths();
    let workspace = native_paths::database_directory();
    let schema_version = native_schema::NATIVE_SCHEMA_VERSION;
    let app_for_task = app.clone();
    runtime_handle.clone().spawn(async move {
      // The command RPC returns immediately. Keep preflight, the lock-held
      // archive, and conversion in this owned task so dropping the invoke
      // future cannot strand a moved file before `run_conversion` starts.
      let conversion_runtime = app_for_task.state::<ConversionRuntime>();
      let _claim = AttemptClaim(conversion_runtime.inner());
      let owner = app_for_task.state::<NativeLifecycleOwner>();
      let preflight = async {
        plan_conversion_space(&paths.source_database, &workspace, None, false)
          .map_err(|error| error.to_string())?;
        verify_source_schema(
          &paths.source_database,
          crate::database::migration::get_migrations(),
        )
        .await
        .map_err(|error| format!("SQLite source schema preflight failed: {error}"))
      }
      .await;
      if let Err(message) = preflight {
        owner
          .set_state(DatabaseLifecycleState::ActionRequired(
            LifecycleIssue::NativeRecoveryRefused {
              message: message.clone(),
            },
          ))
          .await;
        log_error!(
          "native rebuild recovery stopped before moving the native database",
          "commands::database_conversion::rebuild_native_database_from_sqlite",
          Some(message)
        );
        return;
      }
      if cancellation.is_cancelled() {
        let message = "native database recovery was cancelled before backup".to_owned();
        owner
          .set_state(DatabaseLifecycleState::ActionRequired(
            LifecycleIssue::NativeRecoveryRefused {
              message: message.clone(),
            },
          ))
          .await;
        log_info!(
          "native rebuild recovery was cancelled before moving the native database",
          "commands::database_conversion::rebuild_native_database_from_sqlite",
          Some(message)
        );
        return;
      }

      let backup_path = match archive_unselected_native_for_rebuild(&paths).await {
        Ok(path) => path,
        Err(error) => {
          let message = error.to_string();
          let issue = if matches!(
            &error,
            NativeDatabaseError::RecoveryBackupVerification { .. }
          ) {
            LifecycleIssue::NativeRecoveryFailed {
              message: message.clone(),
            }
          } else {
            LifecycleIssue::NativeRecoveryRefused {
              message: message.clone(),
            }
          };
          owner
            .set_state(DatabaseLifecycleState::ActionRequired(issue))
            .await;
          log_error!(
            "native rebuild recovery could not archive the native database",
            "commands::database_conversion::rebuild_native_database_from_sqlite",
            Some(message)
          );
          return;
        }
      };

      log_info!(
        "archived an unselected native database before explicit SQLite rebuild",
        "commands::database_conversion::rebuild_native_database_from_sqlite",
        Some(backup_path.display().to_string())
      );
      let resumers =
        build_producer_resumers(&app_for_task, bus.clone(), runtime_handle.clone());
      let target = ConversionTarget {
        paths: paths.clone(),
        workspace,
        expected_schema_version: schema_version,
      };
      let workers = app_for_task.state::<WorkersState>();
      let conversion = spawn_conversion(
        &app_for_task,
        &runtime_handle,
        target,
        resumers,
        cancellation,
      );
      let result = await_conversion_task(
        conversion,
        &owner,
        &workers,
        &paths,
        schema_version,
        SelectionHandoff::ThroughDispatch,
        || build_producer_resumers(&app_for_task, bus, runtime_handle.clone()),
      )
      .await;

      match &result {
        Some(Ok(outcome)) => log_info!(
          "explicit SQLite rebuild after native backup finished",
          "commands::database_conversion::rebuild_native_database_from_sqlite",
          Some(format!("{outcome:?}"))
        ),
        Some(Err(error)) => log_error!(
          "explicit SQLite rebuild after native backup failed",
          "commands::database_conversion::rebuild_native_database_from_sqlite",
          Some(error.to_string())
        ),
        // `await_conversion_task` already logged why there is no result.
        None => {}
      }
    });

    Ok(())
  }

  /// Run `run_conversion` in its own task, so the task that claimed the
  /// attempt observes a panic through the `JoinHandle` and can settle the
  /// state it left behind; see `await_conversion_task`.
  fn spawn_conversion(
    app: &tauri::AppHandle,
    runtime: &tokio::runtime::Handle,
    target: ConversionTarget,
    resumers: ProducerResumers,
    cancellation: ConversionCancellation,
  ) -> tokio::task::JoinHandle<Result<ConversionOutcome, ConversionError>> {
    let app = app.clone();
    runtime.spawn(async move {
      run_conversion(
        target,
        &app.state::<NativeLifecycleOwner>(),
        &app.state::<WorkersState>(),
        resumers,
        &cancellation,
        SelectionHandoff::ThroughDispatch,
      )
      .await
    })
  }

  pub(super) async fn cancel_database_conversion(
    app: tauri::AppHandle,
  ) -> Result<(), String> {
    app.state::<ConversionRuntime>().cancel_current();
    Ok(())
  }

  /// Whether a retry recovered from an issue that can block startup's
  /// database-dependent services (live Storage Health, retention cleanup,
  /// SQLite retirement), which run only when startup's state allows them.
  /// A process restart is the one way to run them after such a recovery.
  /// Both `NativeOpenFailed` and `Authority(NativeMetadataUnreadable)` can be
  /// startup's own state; they are the only `ActionRequired` issues a retry
  /// can recover to `NativeAuthoritative` from.
  fn should_restart_after_recovery_retry(
    previous_state: &DatabaseLifecycleState,
    outcome: Option<&ConversionOutcome>,
    current_state: &DatabaseLifecycleState,
  ) -> bool {
    use hardviz_persistence::database::native_database::AuthorityInconsistency;

    matches!(
      previous_state,
      DatabaseLifecycleState::ActionRequired(
        LifecycleIssue::NativeOpenFailed { .. }
          | LifecycleIssue::Authority(AuthorityInconsistency::NativeMetadataUnreadable)
      )
    ) && matches!(
      outcome,
      Some(ConversionOutcome::AlreadySelected | ConversionOutcome::Selected { .. })
    ) && matches!(current_state, DatabaseLifecycleState::NativeAuthoritative)
  }

  // These tests cover only the pure restart decision, never
  // `start_database_conversion` itself: it resolves its `ConversionTarget`
  // from `native_paths::authority_paths()` / `database_directory()`, which
  // read the *real* OS app-data directory with no test seam to redirect them
  // (see `native_paths.rs`). Actually invoking this command in a test would
  // spawn a task that runs the real conversion driver against whatever
  // profile happens to exist on the machine running the tests. The
  // claim-and-mark ordering this command depends on is covered instead by
  // `ConversionRuntime::begin_attempt_marking_converting`'s own tests in
  // `app::native_conversion`, which use only a `NativeLifecycleOwner` and a
  // `ConversionRuntime` - no paths, no disk access - matching how this
  // module's sibling driver tests already avoid touching real app data.
  #[cfg(test)]
  mod tests {
    use super::*;

    #[tokio::test]
    async fn the_recovery_copy_goes_only_when_the_native_database_works() {
      let directory = tempfile::tempdir().unwrap();
      let source = directory.path().join("hv-database.db");
      let retired = directory.path().join("hv-database.db.retired");
      std::fs::write(&retired, b"history").unwrap();
      let native = DatabaseLifecycleState::NativeAuthoritative;
      let works = || std::future::ready(Ok::<(), String>(()));

      for (state, check) in [
        (&DatabaseLifecycleState::SqliteAuthoritative, Ok(())),
        (&native, Err("cannot be opened".to_owned())),
      ] {
        assert!(
          remove_recovery_copy_when_native_works(
            state,
            std::future::ready(check),
            source.clone(),
          )
          .await
          .is_err()
        );
        assert!(retired.is_file());
      }

      remove_recovery_copy_when_native_works(&native, works(), source)
        .await
        .unwrap();
      assert!(!retired.exists());
    }

    #[test]
    fn a_volume_too_full_to_convert_still_reports_both_numbers() {
      assert_eq!(
        conversion_space(
          Err(NativeDatabaseError::InsufficientWorkspace {
            path: std::path::PathBuf::new(),
            required_bytes: 3_000,
            available_bytes: 1_000,
          }),
          500,
        ),
        Ok(DatabaseConversionSpace {
          required_bytes: 3_000,
          available_bytes: 1_500,
        })
      );
    }

    #[test]
    fn a_stopped_attempt_counts_the_finalized_file_it_left() {
      let directory = tempfile::tempdir().unwrap();
      let native = directory.path().join("native.duckdb");
      let stopped = [
        DatabaseLifecycleState::ActionRequired(LifecycleIssue::ConversionCancelled {
          step: ConversionProgress::Reconciling,
        }),
        DatabaseLifecycleState::ActionRequired(LifecycleIssue::ConversionFailed {
          step: ConversionProgress::Reconciling,
          message: "stopped".to_owned(),
        }),
      ];

      for state in &stopped {
        assert!(!finalized_already_exists(state, &native));
      }
      std::fs::write(&native, b"finalized").unwrap();
      for state in &stopped {
        assert!(finalized_already_exists(state, &native));
      }
      assert!(!finalized_already_exists(
        &DatabaseLifecycleState::SqliteAuthoritative,
        &native
      ));
    }

    #[test]
    fn restart_after_retry_only_when_a_startup_blocking_issue_recovers() {
      use hardviz_persistence::database::native_database::AuthorityInconsistency;

      let native_open_failed =
        DatabaseLifecycleState::ActionRequired(LifecycleIssue::NativeOpenFailed {
          message: "native database could not be opened".to_owned(),
        });
      let metadata_unreadable = DatabaseLifecycleState::ActionRequired(
        LifecycleIssue::Authority(AuthorityInconsistency::NativeMetadataUnreadable),
      );
      let native_authoritative = DatabaseLifecycleState::NativeAuthoritative;
      let recovered = ConversionOutcome::AlreadySelected;

      assert!(should_restart_after_recovery_retry(
        &native_open_failed,
        Some(&recovered),
        &native_authoritative,
      ));
      assert!(!should_restart_after_recovery_retry(
        &native_open_failed,
        None,
        &native_open_failed,
      ));
      assert!(!should_restart_after_recovery_retry(
        &DatabaseLifecycleState::SqliteAuthoritative,
        Some(&ConversionOutcome::Selected { total_rows: 1 }),
        &native_authoritative,
      ));

      // #2287: unreadable metadata at startup also skipped the
      // database-dependent startup services.
      assert!(should_restart_after_recovery_retry(
        &metadata_unreadable,
        Some(&recovered),
        &native_authoritative,
      ));
      assert!(should_restart_after_recovery_retry(
        &metadata_unreadable,
        Some(&ConversionOutcome::Selected { total_rows: 1 }),
        &native_authoritative,
      ));
      assert!(!should_restart_after_recovery_retry(
        &metadata_unreadable,
        Some(&ConversionOutcome::ActionRequired),
        &metadata_unreadable,
      ));
      assert!(!should_restart_after_recovery_retry(
        &DatabaseLifecycleState::ActionRequired(LifecycleIssue::Authority(
          AuthorityInconsistency::MarkerUnreadable,
        )),
        Some(&recovered),
        &native_authoritative,
      ));
    }
  }
}

#[cfg(not(feature = "duckdb-archive"))]
mod imp {
  use crate::models::database_conversion::{
    DatabaseConversionSpace, DatabaseConversionState, SqliteRecoveryCopy,
  };

  pub(super) async fn get_database_conversion_state(
    _app: tauri::AppHandle,
  ) -> DatabaseConversionState {
    DatabaseConversionState::NotSupported
  }

  pub(super) async fn get_database_conversion_space(
    _app: tauri::AppHandle,
  ) -> Result<DatabaseConversionSpace, String> {
    Err("this build does not include the native database conversion feature".to_string())
  }

  pub(super) async fn get_sqlite_recovery_copy()
  -> Result<Option<SqliteRecoveryCopy>, String> {
    Ok(None)
  }

  pub(super) async fn remove_sqlite_recovery_copy(
    _app: tauri::AppHandle,
  ) -> Result<(), String> {
    Err("this build does not include the native database conversion feature".to_string())
  }

  pub(super) async fn start_database_conversion(
    _app: tauri::AppHandle,
  ) -> Result<(), String> {
    Err("this build does not include the native database conversion feature".to_string())
  }

  pub(super) async fn rebuild_native_database_from_sqlite(
    _app: tauri::AppHandle,
  ) -> Result<(), String> {
    Err("this build does not include the native database conversion feature".to_string())
  }

  pub(super) async fn cancel_database_conversion(
    _app: tauri::AppHandle,
  ) -> Result<(), String> {
    Err("this build does not include the native database conversion feature".to_string())
  }
}
