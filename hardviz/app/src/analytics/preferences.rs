//! The facts only this app knows: its preferences and its database.

#[cfg(feature = "duckdb-archive")]
use hardviz_product_analytics::Database;
use hardviz_product_analytics::{Feature, Navigation, PerformanceView, PreferenceFacts};

use crate::enums::settings::NavigationLayout;

pub(super) fn preference_facts(
  settings: &crate::models::settings::Settings,
  core_settings: &hardviz_core::settings::CoreSettings,
  performance_view: PerformanceView,
) -> PreferenceFacts {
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

  PreferenceFacts {
    features_on,
    navigation: match settings.navigation_layout {
      NavigationLayout::Grouped => Navigation::Grouped,
      NavigationLayout::Classic => Navigation::Classic,
    },
    performance_view,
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

#[cfg(test)]
mod tests {
  use super::*;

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

    let facts = preference_facts(&settings, &core_settings, PerformanceView::Monitor);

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
