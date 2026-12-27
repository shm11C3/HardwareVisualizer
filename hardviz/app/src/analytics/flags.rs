//! State Flag sampling: classifies settled facts into one complete flag set,
//! or none.
//!
//! A flag set is complete or absent. While any source is undetermined the
//! sample is `None`, so the day is missing from the Flag Census instead of
//! being counted as "off".

use hardviz_core::models::{
  ConfigurationSequence, CpuTemperatureNotAnswered, MotherboardNotAnswered,
  OptionalSensorProviderOutcomes, ProviderAttemptOutcome,
};

use super::vocabulary::{
  CpuReason, CpuVendor, Database, Feature, GpuVendor, Navigation, NotAnswered, OsFamily,
  PerformanceView, Provider, StateFlag, SuperIoReason,
};
use crate::enums::settings::NavigationLayout;

/// Application Preference facts read from the settings service.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PreferenceFacts {
  pub(crate) features_on: Vec<Feature>,
  pub(crate) navigation: Navigation,
  pub(crate) performance_view: PerformanceView,
}

impl PreferenceFacts {
  pub(crate) fn from_settings(
    settings: &crate::models::settings::Settings,
    core_settings: &hardviz_core::settings::CoreSettings,
    performance_view: PerformanceView,
  ) -> Self {
    let features_on = [
      (
        Feature::HardwareArchive,
        core_settings.hardware_archive.enabled,
      ),
      (Feature::StorageHealth, core_settings.storage_health.enabled),
      (Feature::TrayWidget, settings.tray_widget.enabled),
      (Feature::CloseToTray, settings.close_to_tray),
      (Feature::ElevatedStartupMode, settings.elevated_startup_mode),
      (
        Feature::AmbientSensor,
        core_settings.environmental_sensors.switchbot_meter_enabled,
      ),
      (Feature::BurnInShift, settings.burn_in_shift),
      (
        Feature::BackgroundImage,
        settings.selected_background_img.is_some(),
      ),
    ]
    .into_iter()
    .filter_map(|(feature, on)| on.then_some(feature))
    .collect();

    Self {
      features_on,
      navigation: match settings.navigation_layout {
        NavigationLayout::Grouped => Navigation::Grouped,
        NavigationLayout::Classic => Navigation::Classic,
      },
      performance_view,
    }
  }
}

impl PerformanceView {
  /// Classifies the stored Performance view the way the frontend's
  /// `normalizePerformanceView` resolves it: the retired `detailed` and
  /// `custom` presets are Panels, and anything absent or unknown falls back
  /// to the default, Panels.
  ///
  /// `normalizePerformanceView` in
  /// `hardviz/frontend/src/features/hardware/performance/types/performanceLayout.ts` owns
  /// this mapping; the two must change together.
  pub(crate) fn from_stored(value: Option<&serde_json::Value>) -> Self {
    match value.and_then(serde_json::Value::as_str) {
      Some("compact") => Self::Compact,
      Some("monitor") => Self::Monitor,
      _ => Self::Panels,
    }
  }
}

/// Every source a flag set needs. `None` means not determined yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FlagSources {
  /// `None` when a preference source, such as the UI store, could not be
  /// read. A read failure never stands in for a default value.
  pub(crate) preferences: Option<PreferenceFacts>,
  pub(crate) cpu_vendor: Option<CpuVendor>,
  /// The vendor of each enumerated GPU; empty when none was enumerated.
  pub(crate) gpu_vendors: Option<Vec<GpuVendor>>,
  /// Outcomes from the latest `MetricsSnapshot`; `None` before the first.
  pub(crate) providers: Option<OptionalSensorProviderOutcomes>,
  pub(crate) database: Option<Database>,
}

/// Samples the day's complete flag set, or `None` while a source is
/// undetermined.
///
/// Provider flags exist only on Windows, the one OS family where the
/// providers do; elsewhere their outcomes are neither waited for nor read.
pub(crate) fn sample(
  sources: &FlagSources,
  os_family: OsFamily,
) -> Option<Vec<StateFlag>> {
  let preferences = sources.preferences.as_ref()?;
  let cpu_vendor = sources.cpu_vendor?;
  let gpu_vendors = sources.gpu_vendors.as_ref()?;
  let database = sources.database?;
  let providers = match os_family {
    OsFamily::Windows => Some(provider_flags(sources.providers.as_ref()?)?),
    OsFamily::Macos | OsFamily::Linux => None,
  };

  let mut flags: Vec<StateFlag> = preferences
    .features_on
    .iter()
    .copied()
    .map(StateFlag::FeatureOn)
    .collect();
  flags.push(StateFlag::Navigation(preferences.navigation));
  flags.push(StateFlag::PerformanceView(preferences.performance_view));
  flags.push(StateFlag::CpuVendor(cpu_vendor));
  flags.extend(gpu_vendors.iter().copied().map(StateFlag::GpuVendor));
  flags.extend(providers.into_iter().flatten());
  flags.push(StateFlag::Database(database));
  flags.sort_unstable();
  flags.dedup();
  Some(flags)
}

/// The outcome of each provider's latest attempt as exactly one flag per
/// provider, or `None` while one is undetermined.
///
/// Core reports an outcome for both providers on Windows. An absent one is
/// undetermined, not a flag to leave out: the service rejects a Windows set
/// that lacks a provider's outcome.
fn provider_flags(outcomes: &OptionalSensorProviderOutcomes) -> Option<[StateFlag; 2]> {
  Some([
    outcome_flag(
      outcomes.cpu_package_temperature?,
      Provider::PawnIoCpu,
      |r| NotAnswered::PawnIoCpu(r.into()),
    )?,
    outcome_flag(outcomes.motherboard_sensors?, Provider::SuperIo, |r| {
      NotAnswered::SuperIo(r.into())
    })?,
  ])
}

/// The flag one settled attempt sets, or `None` while it is pending.
fn outcome_flag<R>(
  outcome: ProviderAttemptOutcome<R>,
  provider: Provider,
  not_answered: impl FnOnce(R) -> NotAnswered,
) -> Option<StateFlag> {
  match outcome {
    ProviderAttemptOutcome::Pending => None,
    ProviderAttemptOutcome::Answered => Some(StateFlag::ProviderAvailable(provider)),
    ProviderAttemptOutcome::NotAnswered(reason) => {
      Some(StateFlag::ProviderNotAnswered(not_answered(reason)))
    }
  }
}

impl From<CpuTemperatureNotAnswered> for CpuReason {
  fn from(reason: CpuTemperatureNotAnswered) -> Self {
    match reason {
      CpuTemperatureNotAnswered::ServiceUnavailable => Self::ServiceUnavailable,
      CpuTemperatureNotAnswered::PawnIoUnavailable => Self::PawnIoUnavailable,
      CpuTemperatureNotAnswered::UnsupportedCpu => Self::UnsupportedCpu,
      CpuTemperatureNotAnswered::AccessFailed => Self::AccessFailed,
    }
  }
}

impl From<MotherboardNotAnswered> for SuperIoReason {
  fn from(reason: MotherboardNotAnswered) -> Self {
    match reason {
      MotherboardNotAnswered::ServiceUnavailable => Self::ServiceUnavailable,
      MotherboardNotAnswered::PawnIoUnavailable => Self::PawnIoUnavailable,
      MotherboardNotAnswered::NoChip => Self::NoChip,
      MotherboardNotAnswered::UnrecognizedChip(ConfigurationSequence::NuvotonLineage) => {
        Self::UnrecognizedNuvotonLineage
      }
      MotherboardNotAnswered::UnrecognizedChip(ConfigurationSequence::Ite) => {
        Self::UnrecognizedIte
      }
      MotherboardNotAnswered::Refused => Self::Refused,
      MotherboardNotAnswered::AccessFailed => Self::AccessFailed,
    }
  }
}

/// The database that answers in `state`. An attempt to convert that failed or
/// was cancelled leaves SQLite in use, as [`database_available`] decides.
/// `state` does not record a SQLite file that failed its startup check, so
/// `sqlite_verified` says whether it passed.
///
/// [`database_available`]: crate::app::database_availability::database_available
#[cfg(feature = "duckdb-archive")]
pub(crate) fn database_in_use(
  state: &crate::app::native_lifecycle::DatabaseLifecycleState,
  sqlite_verified: bool,
) -> Database {
  use crate::app::database_availability::database_available;
  use crate::app::native_lifecycle::DatabaseLifecycleState;

  match state {
    DatabaseLifecycleState::NativeAuthoritative => Database::Duckdb,
    state if sqlite_verified && database_available(state).is_ok() => Database::Sqlite,
    _ => Database::Unavailable,
  }
}

/// Classifies a CPU vendor string from the App's CPU info. Every string the
/// mapping does not name is `Other`, so a raw vendor never reaches the wire.
pub(crate) fn cpu_vendor_class(vendor: &str) -> CpuVendor {
  match vendor.trim().to_ascii_lowercase().as_str() {
    "intel" | "genuineintel" => CpuVendor::Intel,
    "amd" | "authenticamd" => CpuVendor::Amd,
    "apple" => CpuVendor::Apple,
    _ => CpuVendor::Other,
  }
}

/// Classifies a GPU vendor name from the App's GPU info, like
/// [`cpu_vendor_class`].
pub(crate) fn gpu_vendor_class(vendor_name: &str) -> GpuVendor {
  match vendor_name.trim().to_ascii_lowercase().as_str() {
    "nvidia" => GpuVendor::Nvidia,
    "amd" => GpuVendor::Amd,
    "intel" => GpuVendor::Intel,
    "apple" => GpuVendor::Apple,
    _ => GpuVendor::Other,
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use ProviderAttemptOutcome::{Answered, Pending};

  const CPU_NOT_ANSWERED: ProviderAttemptOutcome<CpuTemperatureNotAnswered> =
    ProviderAttemptOutcome::NotAnswered(CpuTemperatureNotAnswered::UnsupportedCpu);
  const BOARD_NOT_ANSWERED: ProviderAttemptOutcome<MotherboardNotAnswered> =
    ProviderAttemptOutcome::NotAnswered(MotherboardNotAnswered::NoChip);

  fn preferences() -> PreferenceFacts {
    PreferenceFacts {
      features_on: vec![Feature::TrayWidget, Feature::HardwareArchive],
      navigation: Navigation::Grouped,
      performance_view: PerformanceView::Panels,
    }
  }

  fn settled(
    cpu: Option<ProviderAttemptOutcome<CpuTemperatureNotAnswered>>,
    motherboard: Option<ProviderAttemptOutcome<MotherboardNotAnswered>>,
  ) -> FlagSources {
    FlagSources {
      preferences: Some(preferences()),
      cpu_vendor: Some(CpuVendor::Amd),
      gpu_vendors: Some(vec![GpuVendor::Nvidia, GpuVendor::Amd]),
      providers: Some(OptionalSensorProviderOutcomes {
        cpu_package_temperature: cpu,
        motherboard_sensors: motherboard,
      }),
      database: Some(Database::Sqlite),
    }
  }

  fn names(flags: &[StateFlag]) -> Vec<&'static str> {
    flags.iter().map(|flag| flag.wire_name()).collect()
  }

  fn exclusive_group_counts(flags: &[StateFlag]) -> [usize; 4] {
    [
      flags
        .iter()
        .filter(|flag| matches!(flag, StateFlag::Navigation(_)))
        .count(),
      flags
        .iter()
        .filter(|flag| matches!(flag, StateFlag::PerformanceView(_)))
        .count(),
      flags
        .iter()
        .filter(|flag| matches!(flag, StateFlag::CpuVendor(_)))
        .count(),
      flags
        .iter()
        .filter(|flag| matches!(flag, StateFlag::Database(_)))
        .count(),
    ]
  }

  fn provider_names(flags: &[StateFlag]) -> Vec<&'static str> {
    names(flags)
      .into_iter()
      .filter(|name| name.starts_with("provider_"))
      .collect()
  }

  /// Each provider contributes its reason and never `provider_available.*`,
  /// whatever the other provider's reason is.
  #[test]
  fn a_not_answered_attempt_sets_only_its_reason_flag() {
    let cpu_reasons = [
      (
        CpuTemperatureNotAnswered::ServiceUnavailable,
        "provider_not_answered.pawnio_cpu.service_unavailable",
      ),
      (
        CpuTemperatureNotAnswered::PawnIoUnavailable,
        "provider_not_answered.pawnio_cpu.pawnio_unavailable",
      ),
      (
        CpuTemperatureNotAnswered::UnsupportedCpu,
        "provider_not_answered.pawnio_cpu.unsupported_cpu",
      ),
      (
        CpuTemperatureNotAnswered::AccessFailed,
        "provider_not_answered.pawnio_cpu.access_failed",
      ),
    ];
    let board_reasons = [
      (
        MotherboardNotAnswered::ServiceUnavailable,
        "provider_not_answered.superio.service_unavailable",
      ),
      (
        MotherboardNotAnswered::PawnIoUnavailable,
        "provider_not_answered.superio.pawnio_unavailable",
      ),
      (
        MotherboardNotAnswered::NoChip,
        "provider_not_answered.superio.no_chip",
      ),
      (
        MotherboardNotAnswered::UnrecognizedChip(ConfigurationSequence::NuvotonLineage),
        "provider_not_answered.superio.unrecognized_nuvoton_lineage",
      ),
      (
        MotherboardNotAnswered::UnrecognizedChip(ConfigurationSequence::Ite),
        "provider_not_answered.superio.unrecognized_ite",
      ),
      (
        MotherboardNotAnswered::Refused,
        "provider_not_answered.superio.refused",
      ),
      (
        MotherboardNotAnswered::AccessFailed,
        "provider_not_answered.superio.access_failed",
      ),
    ];

    for (cpu, cpu_name) in cpu_reasons {
      for (board, board_name) in board_reasons {
        let flags = sample(
          &settled(
            Some(ProviderAttemptOutcome::NotAnswered(cpu)),
            Some(ProviderAttemptOutcome::NotAnswered(board)),
          ),
          OsFamily::Windows,
        )
        .unwrap();
        assert_eq!(provider_names(&flags), [cpu_name, board_name]);
      }
    }
  }

  #[test]
  fn a_settled_windows_set_has_one_variant_per_exclusive_group() {
    let flags = sample(
      &settled(Some(Answered), Some(BOARD_NOT_ANSWERED)),
      OsFamily::Windows,
    )
    .unwrap();
    assert_eq!(
      names(&flags),
      [
        "feature_on.hardware_archive",
        "feature_on.tray_widget",
        "navigation.grouped",
        "view.performance.panels",
        "hardware.cpu_vendor.amd",
        "hardware.gpu_vendor.nvidia",
        "hardware.gpu_vendor.amd",
        "provider_available.pawnio_cpu",
        "provider_not_answered.superio.no_chip",
        "database.sqlite",
      ]
    );
    assert_eq!(exclusive_group_counts(&flags), [1, 1, 1, 1]);
  }

  #[test]
  fn an_undetermined_windows_provider_leaves_the_set_absent() {
    for outcomes in [
      (None, Some(Answered)),
      (Some(Answered), None),
      (Some(Pending), Some(Answered)),
      (Some(Answered), Some(Pending)),
      (Some(Pending), Some(Pending)),
    ] {
      assert_eq!(
        sample(&settled(outcomes.0, outcomes.1), OsFamily::Windows),
        None
      );
    }
    let mut no_snapshot = settled(Some(Answered), Some(Answered));
    no_snapshot.providers = None;
    assert_eq!(sample(&no_snapshot, OsFamily::Windows), None);
  }

  #[test]
  fn each_windows_provider_contributes_exactly_one_flag() {
    for (cpu, board, expected) in [
      (
        Answered,
        Answered,
        [
          "provider_available.pawnio_cpu",
          "provider_available.superio",
        ],
      ),
      (
        Answered,
        BOARD_NOT_ANSWERED,
        [
          "provider_available.pawnio_cpu",
          "provider_not_answered.superio.no_chip",
        ],
      ),
      (
        CPU_NOT_ANSWERED,
        Answered,
        [
          "provider_available.superio",
          "provider_not_answered.pawnio_cpu.unsupported_cpu",
        ],
      ),
    ] {
      let flags = sample(&settled(Some(cpu), Some(board)), OsFamily::Windows).unwrap();
      assert_eq!(provider_names(&flags), expected);
      assert_eq!(exclusive_group_counts(&flags), [1, 1, 1, 1]);
    }
  }

  #[test]
  fn macos_and_linux_never_sample_provider_flags() {
    for os_family in [OsFamily::Macos, OsFamily::Linux] {
      for providers in [
        None,
        Some(OptionalSensorProviderOutcomes::default()),
        settled(Some(Pending), Some(Pending)).providers,
        settled(Some(Answered), Some(Answered)).providers,
        settled(Some(CPU_NOT_ANSWERED), Some(BOARD_NOT_ANSWERED)).providers,
      ] {
        let sources = FlagSources {
          providers,
          ..settled(None, None)
        };
        let flags = sample(&sources, os_family).unwrap();
        assert!(provider_names(&flags).is_empty());
        assert_eq!(exclusive_group_counts(&flags), [1, 1, 1, 1]);
      }
    }
  }

  #[test]
  fn an_unreadable_preference_source_leaves_the_set_absent() {
    let mut unreadable = settled(Some(Answered), Some(Answered));
    unreadable.preferences = None;
    for os_family in [OsFamily::Windows, OsFamily::Macos, OsFamily::Linux] {
      assert_eq!(sample(&unreadable, os_family), None);
    }
  }

  #[test]
  fn missing_cpu_or_gpu_facts_leave_the_set_absent() {
    let mut no_cpu = settled(Some(Answered), Some(Answered));
    no_cpu.cpu_vendor = None;
    assert_eq!(sample(&no_cpu, OsFamily::Windows), None);

    let mut no_gpu = settled(Some(Answered), Some(Answered));
    no_gpu.gpu_vendors = None;
    assert_eq!(sample(&no_gpu, OsFamily::Windows), None);
  }

  #[test]
  fn an_undetermined_database_leaves_the_set_absent() {
    let mut undetermined = settled(Some(Answered), Some(Answered));
    undetermined.database = None;
    for os_family in [OsFamily::Windows, OsFamily::Macos, OsFamily::Linux] {
      assert_eq!(sample(&undetermined, os_family), None);
    }
  }

  #[cfg(feature = "duckdb-archive")]
  #[test]
  fn each_lifecycle_state_maps_to_the_database_that_answers() {
    use crate::app::native_lifecycle::{
      ConversionProgress, DatabaseLifecycleState, LifecycleIssue,
    };
    let step = ConversionProgress::Preflight;
    let message = "disk full".to_string();
    for (state, database) in [
      (
        DatabaseLifecycleState::SqliteAuthoritative,
        Database::Sqlite,
      ),
      (
        DatabaseLifecycleState::ConversionRecoverable { resumable: true },
        Database::Sqlite,
      ),
      (DatabaseLifecycleState::Converting(step), Database::Sqlite),
      (
        DatabaseLifecycleState::ActionRequired(LifecycleIssue::ConversionFailed {
          step,
          message: message.clone(),
        }),
        Database::Sqlite,
      ),
      (
        DatabaseLifecycleState::ActionRequired(LifecycleIssue::ConversionCancelled {
          step,
        }),
        Database::Sqlite,
      ),
      (
        DatabaseLifecycleState::NativeAuthoritative,
        Database::Duckdb,
      ),
      (
        DatabaseLifecycleState::ActionRequired(LifecycleIssue::NativeOpenFailed {
          message,
        }),
        Database::Unavailable,
      ),
    ] {
      assert_eq!(database_in_use(&state, true), database, "{state:?}");
      let unverified = match database {
        Database::Duckdb => Database::Duckdb,
        _ => Database::Unavailable,
      };
      assert_eq!(database_in_use(&state, false), unverified, "{state:?}");
    }
  }

  #[test]
  fn no_enumerated_gpu_reports_no_gpu_flag_and_duplicates_collapse() {
    let mut no_gpu = settled(Some(CPU_NOT_ANSWERED), Some(BOARD_NOT_ANSWERED));
    no_gpu.gpu_vendors = Some(Vec::new());
    let flags = sample(&no_gpu, OsFamily::Windows).unwrap();
    assert!(
      !flags
        .iter()
        .any(|flag| matches!(flag, StateFlag::GpuVendor(_)))
    );

    let mut two_nvidia = no_gpu.clone();
    two_nvidia.gpu_vendors = Some(vec![GpuVendor::Nvidia, GpuVendor::Nvidia]);
    let flags = sample(&two_nvidia, OsFamily::Windows).unwrap();
    assert_eq!(
      flags
        .iter()
        .filter(|flag| matches!(flag, StateFlag::GpuVendor(_)))
        .count(),
      1
    );
  }

  /// Vendor strings the Core providers produce, plus raw and unknown ones.
  #[test]
  fn every_cpu_vendor_fixture_maps_to_a_named_class_or_other() {
    for (vendor, class) in [
      ("Intel", CpuVendor::Intel),
      ("GenuineIntel", CpuVendor::Intel),
      ("AMD", CpuVendor::Amd),
      ("AuthenticAMD", CpuVendor::Amd),
      ("Apple", CpuVendor::Apple),
      ("HygonGenuine", CpuVendor::Other),
      ("CentaurHauls", CpuVendor::Other),
      ("Qualcomm Technologies Inc", CpuVendor::Other),
      ("", CpuVendor::Other),
    ] {
      assert_eq!(cpu_vendor_class(vendor), class, "{vendor:?}");
    }
  }

  #[test]
  fn every_gpu_vendor_fixture_maps_to_a_named_class_or_other() {
    for (vendor, class) in [
      ("NVIDIA", GpuVendor::Nvidia),
      ("AMD", GpuVendor::Amd),
      ("Intel", GpuVendor::Intel),
      ("Apple", GpuVendor::Apple),
      ("Unknown", GpuVendor::Other),
      ("Microsoft Basic Render Driver", GpuVendor::Other),
      ("Qualcomm", GpuVendor::Other),
      ("", GpuVendor::Other),
    ] {
      assert_eq!(gpu_vendor_class(vendor), class, "{vendor:?}");
    }
  }

  #[test]
  fn stored_performance_views_resolve_like_the_frontend() {
    use serde_json::json;
    for (stored, view) in [
      (Some(json!("panels")), PerformanceView::Panels),
      (Some(json!("compact")), PerformanceView::Compact),
      (Some(json!("monitor")), PerformanceView::Monitor),
      (Some(json!("detailed")), PerformanceView::Panels),
      (Some(json!("custom")), PerformanceView::Panels),
      (Some(json!("unknown")), PerformanceView::Panels),
      (Some(json!(3)), PerformanceView::Panels),
      (None, PerformanceView::Panels),
    ] {
      assert_eq!(
        PerformanceView::from_stored(stored.as_ref()),
        view,
        "{stored:?}"
      );
    }
  }

  #[test]
  fn preference_facts_read_app_and_core_settings() {
    let mut settings = crate::models::settings::Settings {
      close_to_tray: true,
      burn_in_shift: true,
      selected_background_img: Some("image.png".to_string()),
      navigation_layout: NavigationLayout::Classic,
      elevated_startup_mode: false,
      ..crate::models::settings::Settings::default()
    };
    settings.tray_widget.enabled = false;
    let mut core_settings = hardviz_core::settings::CoreSettings::default();
    core_settings.hardware_archive.enabled = false;
    core_settings.storage_health.enabled = true;
    core_settings.environmental_sensors.switchbot_meter_enabled = true;

    let facts =
      PreferenceFacts::from_settings(&settings, &core_settings, PerformanceView::Monitor);

    assert_eq!(
      facts,
      PreferenceFacts {
        features_on: vec![
          Feature::StorageHealth,
          Feature::CloseToTray,
          Feature::AmbientSensor,
          Feature::BurnInShift,
          Feature::BackgroundImage,
        ],
        navigation: Navigation::Classic,
        performance_view: PerformanceView::Monitor,
      }
    );
  }
}
