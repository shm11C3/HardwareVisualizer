//! The settings, hardware and database ports that Product Analytics reads.

use std::sync::{Arc, Mutex};

use hardviz_core::collector::HistoryStore;
use hardviz_core::models::OptionalSensorProviderOutcomes;
use hardviz_core::platform::factory::PlatformFactory;
use hardviz_core::utils::sync::lock_unpoisoned;
use hardviz_product_analytics::{
  ConsentStore, CpuVendor, Database, FlagSourceReader, FlagSources, GpuVendor,
  PerformanceView, PreferenceFacts, ReportedPeriods, cpu_vendor_class, gpu_vendor_class,
};
use tauri::{AppHandle, Manager};
use tauri_plugin_store::StoreExt;

use super::preferences;
use crate::commands::settings::AppState;
use crate::models::settings::{ProductAnalyticsDecision, ProductAnalyticsSettings};
use crate::services::{hardware_service, ui_service};

/// The key the frontend stores its Performance view under in the UI store
/// (`usePerformanceLayout`).
const PERFORMANCE_VIEW_KEY: &str = "performanceLayoutPreset";

/// Reads and writes the `productAnalytics` section through the App
/// settings service.
pub(crate) struct AppConsentStore {
  pub(crate) app: AppHandle,
}

impl ConsentStore for AppConsentStore {
  fn load(&self) -> ProductAnalyticsSettings {
    let state = self.app.state::<AppState>();
    let settings = lock_unpoisoned(&state.settings);
    settings.product_analytics.clone()
  }

  fn persist_decision(&self, decision: ProductAnalyticsDecision) -> Result<(), String> {
    let state = self.app.state::<AppState>();
    let mut settings = lock_unpoisoned(&state.settings);
    settings.set_product_analytics_consent(decision)
  }

  fn persist_reported_periods(&self, periods: ReportedPeriods) -> Result<(), String> {
    let state = self.app.state::<AppState>();
    let mut settings = lock_unpoisoned(&state.settings);
    settings.set_product_analytics_reported_periods(
      periods.day,
      periods.month.map(|month| month.first_day()),
    )
  }
}

/// Reads the facts State Flags are classified from.
pub(crate) struct AppFlagSources {
  pub(crate) app: AppHandle,
  /// Provider outcomes from the latest `MetricsSnapshot`, kept by the flush
  /// loop; `None` before the first snapshot.
  pub(crate) latest_providers: Arc<Mutex<Option<OptionalSensorProviderOutcomes>>>,
}

impl AppFlagSources {
  /// `None` while the UI store cannot be read, which leaves the day's flag
  /// set unsettled like a pending provider.
  fn preferences(&self) -> Option<PreferenceFacts> {
    let performance_view = self.performance_view()?;
    let state = self.app.state::<AppState>();
    let settings = lock_unpoisoned(&state.settings).clone();
    let core_settings = lock_unpoisoned(&state.core_settings).clone();
    Some(preferences::preference_facts(
      &settings,
      &core_settings,
      performance_view,
    ))
  }

  /// The Performance view is UI-local state in the frontend's Tauri Store,
  /// not an Application Preference in `settings.json`. `StoreExt::store`
  /// returns the instance the frontend already loaded, or loads it with the
  /// same defaults the frontend uses. An absent key is the default view the
  /// app really shows; a store that cannot be opened is no answer at all.
  fn performance_view(&self) -> Option<PerformanceView> {
    match self.app.store(ui_service::STORE_FILENAME) {
      Ok(store) => Some(PerformanceView::from_stored(
        store.get(PERFORMANCE_VIEW_KEY).as_ref(),
      )),
      Err(error) => {
        crate::log_warn!(
          "Failed to read the UI store for product analytics",
          "analytics::AppFlagSources::performance_view",
          Some(error.to_string())
        );
        None
      }
    }
  }

  /// `None` before startup has decided which database is in use.
  #[cfg(feature = "duckdb-archive")]
  fn database(&self) -> Option<Database> {
    let owner = self
      .app
      .try_state::<crate::app::native_lifecycle::NativeLifecycleOwner>()?;
    let conversion = self
      .app
      .try_state::<crate::app::native_conversion::ConversionRuntime>()?;
    Some(preferences::database_in_use(
      &owner.state(),
      conversion.unverified_sqlite_source().is_none(),
    ))
  }

  /// A build without the native database keeps its history in SQLite.
  #[cfg(not(feature = "duckdb-archive"))]
  fn database(&self) -> Option<Database> {
    Some(Database::Sqlite)
  }

  async fn cpu_vendor(&self) -> Option<CpuVendor> {
    let store = self.app.state::<Arc<HistoryStore>>();
    let cpu = hardware_service::fetch_cpu_info(store.inner()).await.ok()?;
    Some(cpu_vendor_class(&cpu.vendor))
  }

  async fn gpu_vendors(&self) -> Option<Vec<GpuVendor>> {
    let platform = PlatformFactory::shared().ok()?;
    let gpus = platform.get_gpu_info().await.ok()?;
    Some(
      gpus
        .iter()
        .map(|gpu| gpu_vendor_class(&gpu.vendor_name))
        .collect(),
    )
  }
}

#[async_trait::async_trait]
impl FlagSourceReader for AppFlagSources {
  async fn read(&self) -> FlagSources {
    FlagSources {
      preferences: self.preferences(),
      cpu_vendor: self.cpu_vendor().await,
      gpu_vendors: self.gpu_vendors().await,
      providers: *lock_unpoisoned(&self.latest_providers),
      database: self.database(),
    }
  }
}
