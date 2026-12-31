//! Wire-format mirror of [`crate::app::native_lifecycle::DatabaseLifecycleState`]
//! for the #2136 explicit conversion flow.
//!
//! The frontend renders exactly this small, enumerable vocabulary rather
//! than a second interpretation of the lifecycle owner's state - see
//! `app::native_lifecycle`'s own module documentation for why that
//! vocabulary stays small on purpose. `NotSupported` is the one variant
//! with no App-side counterpart: it is what a build without the
//! `duckdb-archive` feature reports, so the frontend can hide the
//! conversion entry point instead of guessing from a command error.

use serde::{Deserialize, Serialize};
use specta::Type;

/// Wire mirror of `app::native_lifecycle::ConversionProgress`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum ConversionStep {
  Preflight,
  BuildingCandidate,
  Finalizing,
  PausingProducers,
  Reconciling,
  Selecting,
  ResumingProducers,
}

/// The SQLite database kept after a conversion, as history from before it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SqliteRecoveryCopy {
  pub size_bytes: u64,
  /// Unix milliseconds of the last write to it, or `null` when unknown.
  pub last_modified_ms: Option<u64>,
}

#[cfg(feature = "duckdb-archive")]
impl From<crate::app::native_lifecycle::ConversionProgress> for ConversionStep {
  fn from(value: crate::app::native_lifecycle::ConversionProgress) -> Self {
    use crate::app::native_lifecycle::ConversionProgress as P;
    match value {
      P::Preflight => Self::Preflight,
      P::BuildingCandidate => Self::BuildingCandidate,
      P::Finalizing => Self::Finalizing,
      P::PausingProducers => Self::PausingProducers,
      P::Reconciling => Self::Reconciling,
      P::Selecting => Self::Selecting,
      P::ResumingProducers => Self::ResumingProducers,
    }
  }
}

/// Wire mirror of `app::native_lifecycle::DatabaseLifecycleState`, widened
/// with [`Self::NotSupported`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum DatabaseConversionState {
  /// This build does not include the native database conversion feature
  /// (`duckdb-archive` is off). The frontend hides the conversion entry
  /// point rather than showing a control nothing behind it can act on.
  NotSupported,
  /// SQLite is authoritative and no conversion has produced anything yet.
  SqliteAuthoritative,
  /// A previous conversion left recoverable state; SQLite is still
  /// authoritative. `resumable` says whether a complete finalized file
  /// exists to resume from reconciliation, or whether the copy restarts.
  ConversionRecoverable { resumable: bool },
  /// The conversion is running.
  Converting { step: ConversionStep },
  /// The native database is authoritative and open.
  NativeAuthoritative,
  /// The lifecycle owner stopped rather than guess. `reason` is a stable
  /// key the frontend maps through i18n into a user-actionable message;
  /// `diagnostic` is the underlying `Debug` detail, meant for a
  /// collapsible "technical details" section rather than the primary
  /// message (#2136: actionable without leaking implementation detail in
  /// normal flows, diagnostics stay reachable for the cases that need
  /// them).
  ActionRequired { reason: String, diagnostic: String },
}

/// The free disk space a conversion needs and what the database volume has.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DatabaseConversionSpace {
  pub required_bytes: u64,
  pub available_bytes: u64,
}

#[cfg(feature = "duckdb-archive")]
impl From<crate::app::native_lifecycle::DatabaseLifecycleState>
  for DatabaseConversionState
{
  fn from(value: crate::app::native_lifecycle::DatabaseLifecycleState) -> Self {
    use crate::app::native_lifecycle::DatabaseLifecycleState as S;
    match value {
      S::SqliteAuthoritative => Self::SqliteAuthoritative,
      S::ConversionRecoverable { resumable } => Self::ConversionRecoverable { resumable },
      S::Converting(step) => Self::Converting { step: step.into() },
      S::NativeAuthoritative => Self::NativeAuthoritative,
      S::ActionRequired(issue) => {
        let (reason, diagnostic) = describe_issue(&issue);
        Self::ActionRequired { reason, diagnostic }
      }
    }
  }
}

/// What the frontend should see for `state` when startup's SQLite
/// compatibility preflight may have failed this session (#2269).
///
/// `unverified_sqlite_source` is
/// `app::native_conversion::ConversionRuntime::unverified_sqlite_source`.
/// While SQLite is still the source a conversion would copy from, a failed
/// preflight is reported as `ActionRequired` with its own reason key, so
/// neither the startup prompt nor Settings offers a Convert action the
/// backend refuses. The lifecycle state itself stays as it is: SQLite is
/// still authoritative for reads.
#[cfg(feature = "duckdb-archive")]
pub fn conversion_state_for(
  state: crate::app::native_lifecycle::DatabaseLifecycleState,
  unverified_sqlite_source: Option<String>,
) -> DatabaseConversionState {
  match unverified_sqlite_source {
    Some(diagnostic)
      if crate::app::native_lifecycle::sqlite_source_is_authoritative(&state) =>
    {
      DatabaseConversionState::ActionRequired {
        reason: "sqliteSourceUnverified".to_string(),
        diagnostic,
      }
    }
    _ => state.into(),
  }
}

/// A stable i18n key per [`crate::app::native_lifecycle::LifecycleIssue`]
/// case, paired with the `Debug` detail for diagnostics. None of these
/// leak a file path or an internal type into the normal-flow message; the
/// frontend looks the key up in translation, it never displays `reason`
/// directly.
#[cfg(feature = "duckdb-archive")]
fn describe_issue(
  issue: &crate::app::native_lifecycle::LifecycleIssue,
) -> (String, String) {
  use crate::app::native_lifecycle::LifecycleIssue as I;
  use hardviz_persistence::database::native_database::AuthorityInconsistency;
  let reason = match issue {
    I::Authority(AuthorityInconsistency::NativeMetadataUnreadable) => {
      "nativeMetadataUnreadable"
    }
    I::NativeRebuildInspectionRequired {
      reason: AuthorityInconsistency::NativeMetadataUnreadable,
    } => "nativeMetadataUnreadableInspectionRequired",
    I::NativeRebuildInspectionRequired { .. } => "nativeRebuildInspectionRequired",
    I::NativeRecoveryRefused { .. } => "nativeRecoveryRefused",
    I::NativeRecoveryFailed { .. } => "nativeRecoveryFailed",
    I::Authority(_) => "authorityDisagreement",
    I::NativeOpenFailed { .. } => "nativeOpenFailed",
    I::FreshCreationFailed { .. } => "freshCreationFailed",
    I::NativeSchemaUpgradeFailed { .. } => "nativeSchemaUpgradeFailed",
    I::ConversionFailed { .. } => "conversionFailed",
    I::ConversionCancelled { .. } => "conversionCancelled",
  };
  (reason.to_string(), format!("{issue:?}"))
}

#[cfg(all(test, feature = "duckdb-archive"))]
mod tests {
  use super::*;
  use crate::app::native_lifecycle::{
    ConversionProgress, DatabaseLifecycleState, LifecycleIssue,
  };
  use hardviz_persistence::database::native_database::AuthorityInconsistency;

  #[test]
  fn sqlite_authoritative_maps_directly() {
    assert_eq!(
      DatabaseConversionState::from(DatabaseLifecycleState::SqliteAuthoritative),
      DatabaseConversionState::SqliteAuthoritative
    );
  }

  /// #2269: a session whose SQLite compatibility check failed must not
  /// report a startable state, from either state a start begins from.
  #[test]
  fn an_unverified_sqlite_source_is_reported_as_action_required() {
    for state in [
      DatabaseLifecycleState::SqliteAuthoritative,
      DatabaseLifecycleState::ConversionRecoverable { resumable: false },
    ] {
      assert_eq!(
        conversion_state_for(state, Some("IncompatibleVersion".to_owned())),
        DatabaseConversionState::ActionRequired {
          reason: "sqliteSourceUnverified".to_owned(),
          diagnostic: "IncompatibleVersion".to_owned(),
        }
      );
    }
  }

  #[test]
  fn a_verified_sqlite_source_reports_the_lifecycle_state_unchanged() {
    assert_eq!(
      conversion_state_for(DatabaseLifecycleState::SqliteAuthoritative, None),
      DatabaseConversionState::SqliteAuthoritative
    );
    assert_eq!(
      conversion_state_for(
        DatabaseLifecycleState::NativeAuthoritative,
        Some("IncompatibleVersion".to_owned())
      ),
      DatabaseConversionState::NativeAuthoritative
    );
  }

  #[test]
  fn converting_carries_the_step() {
    assert_eq!(
      DatabaseConversionState::from(DatabaseLifecycleState::Converting(
        ConversionProgress::Reconciling
      )),
      DatabaseConversionState::Converting {
        step: ConversionStep::Reconciling
      }
    );
  }

  #[test]
  fn action_required_never_embeds_the_debug_detail_in_the_reason_key() {
    let state = DatabaseConversionState::from(DatabaseLifecycleState::ActionRequired(
      LifecycleIssue::Authority(AuthorityInconsistency::SourceDatabaseMissing),
    ));

    let DatabaseConversionState::ActionRequired { reason, diagnostic } = state else {
      panic!("expected ActionRequired");
    };
    assert_eq!(reason, "authorityDisagreement");
    assert!(diagnostic.contains("SourceDatabaseMissing"));
  }

  #[test]
  fn unreadable_native_metadata_has_a_retryable_reason_key() {
    let state = DatabaseConversionState::from(DatabaseLifecycleState::ActionRequired(
      LifecycleIssue::Authority(AuthorityInconsistency::NativeMetadataUnreadable),
    ));

    let DatabaseConversionState::ActionRequired { reason, diagnostic } = state else {
      panic!("expected ActionRequired");
    };
    assert_eq!(reason, "nativeMetadataUnreadable");
    assert!(diagnostic.contains("NativeMetadataUnreadable"));
  }

  #[test]
  fn recovery_offer_uses_a_conditional_inspection_reason() {
    let state = DatabaseConversionState::from(DatabaseLifecycleState::ActionRequired(
      LifecycleIssue::NativeRebuildInspectionRequired {
        reason: AuthorityInconsistency::NativeMetadataUnreadable,
      },
    ));

    let DatabaseConversionState::ActionRequired { reason, diagnostic } = state else {
      panic!("expected ActionRequired");
    };
    assert_eq!(reason, "nativeMetadataUnreadableInspectionRequired");
    assert!(diagnostic.contains("NativeMetadataUnreadable"));
  }
}
