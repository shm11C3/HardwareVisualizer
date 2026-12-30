//! Opt-in Product Analytics (ADR 0028): the user's decision, and the facts about
//! this machine that a grant shares.

use std::{
  path::{Path, PathBuf},
  sync::{Arc, Mutex},
};

use async_trait::async_trait;
use chrono::Utc;
use hardviz_core::{
  collector::HistoryStore,
  event_bus::EventBus,
  models::{MetricsSnapshot, OptionalSensorProviderOutcomes},
  utils::sync::lock_unpoisoned,
};
use hardviz_product_analytics::{
  AnalyticsService, ConsentStore, Database, Feature, FlagSourceReader, FlagSources,
  LoggingTransport, Navigation, OS_FAMILY_HAS_OPTIONAL_PROVIDERS, PerformanceView, Ports,
  PreferenceFacts, ReportedPeriods, SystemClock, build_transport, cpu_vendor_class,
  gpu_vendor_class,
  settings::{
    ProductAnalyticsConsent, ProductAnalyticsDecision, ProductAnalyticsSettings,
    UTC_DAY_FORMAT, UTC_MONTH_FORMAT, generate_seed, normalize, transition,
  },
  spawn_flush_loop,
};
use serde::Deserialize;
use tokio::{
  runtime::Handle,
  sync::{RwLock, broadcast::Receiver},
  task::JoinHandle,
};

use super::machine;
use crate::{
  document::{self, or_default},
  settings::Values,
};

const SECTION: &str = "productAnalytics";

/// Whether this version is released. Before that it shares the settings of 1.x:
/// what it sends would count as an installation, and 1.x would skip the days that
/// this app marks as reported.
const IS_RELEASED: bool =
  !matches!(env!("CARGO_PKG_VERSION_MAJOR").as_bytes(), b"0" | b"1");

/// The section of `settings.json`. It is written by the service, and not with the
/// other settings, because a batch may only leave after its day is marked.
struct Store {
  /// `None` keeps it in memory, as the other settings.
  path: Option<PathBuf>,
  section: Mutex<ProductAnalyticsSettings>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Saved {
  #[serde(rename = "productAnalytics", deserialize_with = "or_default")]
  section: ProductAnalyticsSettings,
}

impl Store {
  fn load(path: Option<&Path>) -> Self {
    let saved = path.map(document::read::<Saved>).transpose();
    let mut section = saved
      .unwrap_or_else(|error| {
        tracing::error!(%error, "could not read the choice about product analytics");
        None
      })
      .unwrap_or_default()
      .section;
    normalize(&mut section);
    Self {
      path: path.map(Path::to_owned),
      section: Mutex::new(section),
    }
  }

  /// Keeps `next` only when it is on disk.
  fn write(
    &self,
    section: &mut ProductAnalyticsSettings,
    next: ProductAnalyticsSettings,
  ) -> Result<(), String> {
    if let Some(path) = &self.path {
      let value = serde_json::to_value(&next).map_err(|e| e.to_string())?;
      document::update(path, |document| {
        document.insert(SECTION.to_owned(), value);
        Ok(())
      })?;
    }
    *section = next;
    Ok(())
  }
}

impl ConsentStore for Store {
  fn load(&self) -> ProductAnalyticsSettings {
    lock_unpoisoned(&self.section).clone()
  }

  fn persist_decision(&self, decision: ProductAnalyticsDecision) -> Result<(), String> {
    let mut section = lock_unpoisoned(&self.section);
    let today = Utc::now().date_naive();
    match transition(&section, decision, today, generate_seed)? {
      Some(next) => self.write(&mut section, next),
      None => Ok(()),
    }
  }

  fn persist_reported_periods(&self, periods: ReportedPeriods) -> Result<(), String> {
    let mut section = lock_unpoisoned(&self.section);
    if section.consent != ProductAnalyticsConsent::Granted {
      return Err("product analytics is not granted".to_owned());
    }
    let mut next = section.clone();
    if let Some(day) = periods.day {
      next.reported_day = Some(day.format(UTC_DAY_FORMAT).to_string());
    }
    if let Some(month) = periods.month {
      let month = month.first_day().format(UTC_MONTH_FORMAT);
      next.reported_month = Some(month.to_string());
    }
    self.write(&mut section, next)
  }
}

/// What the State Flags are made of. A demo has no machine and shares nothing.
struct Facts {
  preferences: Mutex<PreferenceFacts>,
  history: Option<Arc<HistoryStore>>,
  providers: Arc<Mutex<Option<OptionalSensorProviderOutcomes>>>,
  database: Database,
}

#[async_trait]
impl FlagSourceReader for Facts {
  async fn read(&self) -> FlagSources {
    let preferences = lock_unpoisoned(&self.preferences).clone();
    let Some(history) = &self.history else {
      return FlagSources::default();
    };
    let cpu = machine::cpu(Arc::clone(history)).await.ok();
    let gpus = machine::gpus().await.ok();
    FlagSources {
      preferences: Some(preferences),
      cpu_vendor: cpu.map(|cpu| cpu_vendor_class(&cpu.info.vendor)),
      gpu_vendors: gpus.map(|gpus| {
        let vendors = gpus.iter().map(|gpu| gpu_vendor_class(&gpu.vendor_name));
        vendors.collect()
      }),
      providers: *lock_unpoisoned(&self.providers),
      database: Some(self.database),
    }
  }
}

fn preferences(values: &Values) -> PreferenceFacts {
  let core = &values.core;
  let features = [
    (Feature::HardwareArchive, core.hardware_archive.enabled),
    (Feature::StorageHealth, core.storage_health.enabled),
    (Feature::TrayWidget, values.tray_widget.enabled),
    (Feature::CloseToTray, values.close_to_tray),
    (Feature::ElevatedStartupMode, values.elevated_startup_mode),
    (
      Feature::AmbientSensor,
      core.environmental_sensors.switchbot_meter_enabled,
    ),
    (Feature::BurnInShift, values.burn_in_shift),
    (
      Feature::BackgroundImage,
      values.selected_background_img.is_some(),
    ),
  ];
  PreferenceFacts {
    features_on: features
      .into_iter()
      .filter_map(|(feature, is_on)| is_on.then_some(feature))
      .collect(),
    // This app has only this one.
    navigation: Navigation::Grouped,
    // `follow_view` replaces it.
    performance_view: PerformanceView::Panels,
  }
}

pub struct Analytics {
  store: Arc<Store>,
  facts: Arc<Facts>,
  pub service: Arc<AnalyticsService>,
  sending: Mutex<Option<JoinHandle<()>>>,
  /// Held for reading while a choice is being saved.
  saving: Arc<RwLock<()>>,
}

impl Analytics {
  /// Lasts as long as the process and leaves it for nowhere.
  pub fn demo() -> Self {
    Self::new(
      Store::load(None),
      Facts {
        preferences: Mutex::new(preferences(&Values::default())),
        history: None,
        providers: Arc::default(),
        database: Database::Unavailable,
      },
      Arc::new(LoggingTransport),
    )
  }

  /// `file` is `None` when the settings cannot be read.
  pub fn start(
    file: Option<&Path>,
    values: &Values,
    history: Arc<HistoryStore>,
    has_archive: bool,
    bus: &EventBus,
    runtime: &Handle,
  ) -> Self {
    let providers = Arc::default();
    let facts = Facts {
      preferences: Mutex::new(preferences(values)),
      history: Some(history),
      providers: Arc::clone(&providers),
      database: if has_archive {
        Database::Duckdb
      } else {
        Database::Unavailable
      },
    };
    let transport = if IS_RELEASED {
      build_transport(env!("CARGO_PKG_VERSION"))
        .inspect_err(|error| tracing::error!("{error}"))
    } else {
      Err("not released".to_owned())
    };
    let can_send = transport.is_ok();
    let analytics = Self::new(
      Store::load(file),
      facts,
      transport.unwrap_or_else(|_| Arc::new(LoggingTransport)),
    );
    if can_send {
      let snapshots: Option<Receiver<Arc<MetricsSnapshot>>> =
        OS_FAMILY_HAS_OPTIONAL_PROVIDERS.then(|| bus.subscribe());
      let service = Arc::clone(&analytics.service);
      *lock_unpoisoned(&analytics.sending) =
        Some(spawn_flush_loop(runtime, service, snapshots, providers));
    }
    analytics
  }

  fn new(
    store: Store,
    facts: Facts,
    transport: Arc<dyn hardviz_product_analytics::Transport>,
  ) -> Self {
    let store = Arc::new(store);
    let facts = Arc::new(facts);
    let service = AnalyticsService::new(Ports {
      store: Arc::clone(&store) as _,
      flag_sources: Arc::clone(&facts) as _,
      transport,
      clock: Arc::new(SystemClock),
      app_version: env!("CARGO_PKG_VERSION").to_owned(),
    });
    Self {
      store,
      facts,
      service: Arc::new(service),
      sending: Mutex::default(),
      saving: Arc::default(),
    }
  }

  /// What the user chose.
  pub fn choice(&self) -> ProductAnalyticsSettings {
    self.store.load()
  }

  /// Whether a choice would be there after the next start.
  pub fn can_keep_choice(&self) -> bool {
    self.store.path.is_some()
  }

  pub fn follow(&self, values: &Values) {
    let mut current = lock_unpoisoned(&self.facts.preferences);
    *current = PreferenceFacts {
      performance_view: current.performance_view,
      ..preferences(values)
    };
  }

  pub fn follow_view(&self, view: PerformanceView) {
    lock_unpoisoned(&self.facts.preferences).performance_view = view;
  }

  #[cfg(test)]
  pub fn performance_view(&self) -> PerformanceView {
    lock_unpoisoned(&self.facts.preferences).performance_view
  }

  pub fn decide(
    &self,
    decision: ProductAnalyticsDecision,
    runtime: &Handle,
  ) -> JoinHandle<Result<(), String>> {
    let service = Arc::clone(&self.service);
    // Taken before the task starts, so that `stop` cannot overtake it.
    let saving = Arc::clone(&self.saving).try_read_owned();
    runtime.spawn(async move {
      let _saving = saving;
      service.set_consent(decision).await
    })
  }

  /// Quitting without an answer to the question counts as a no. An answer that was
  /// just given is saved first.
  pub async fn stop(&self) {
    let sending = lock_unpoisoned(&self.sending).take();
    if let Some(sending) = sending {
      sending.abort();
    }
    drop(self.saving.write().await);
    if let Err(error) = self.service.decline_open_prompt().await {
      tracing::error!(%error, "could not save the choice about product analytics");
    }
  }
}

#[cfg(test)]
mod tests {
  use serde_json::{Value, json};
  use tempfile::TempDir;

  use super::*;

  fn saved(section: Value) -> (TempDir, PathBuf) {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("settings.json");
    let document = json!({ "theme": "sky", "productAnalytics": section });
    std::fs::write(&path, document.to_string()).unwrap();
    (folder, path)
  }

  fn document(path: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
  }

  #[test]
  fn the_choice_of_1_x_is_used_and_a_new_one_changes_nothing_else() {
    let (_folder, path) = saved(json!({ "consent": "declined", "consentVersion": 3 }));
    let store = Store::load(Some(&path));
    assert_eq!(store.load().consent, ProductAnalyticsConsent::Declined);

    store
      .persist_decision(ProductAnalyticsDecision::Granted)
      .unwrap();
    let document = document(&path);
    assert_eq!(document["theme"], "sky");
    assert_eq!(document[SECTION]["consent"], "granted");
    let granted = store.load();
    assert!(granted.seed.is_some());
    assert_eq!(Store::load(Some(&path)).load(), granted);
  }

  #[test]
  fn a_choice_that_cannot_be_saved_is_not_made() {
    let (_folder, path) = saved(json!({}));
    let store = Store::load(Some(&path));
    std::fs::write(&path, "{ not json").unwrap();
    let granted = store.persist_decision(ProductAnalyticsDecision::Granted);
    assert!(granted.is_err());
    assert_eq!(store.load(), ProductAnalyticsSettings::default());
  }

  #[test]
  fn quitting_right_after_an_answer_still_saves_it() {
    let (_folder, path) = saved(json!({}));
    let analytics = Analytics::new(
      Store::load(Some(&path)),
      Facts {
        preferences: Mutex::new(preferences(&Values::default())),
        history: None,
        providers: Arc::default(),
        database: Database::Unavailable,
      },
      Arc::new(LoggingTransport),
    );
    // Its only thread runs nothing before `block_on`.
    let runtime = tokio::runtime::Builder::new_current_thread()
      .build()
      .unwrap();
    let _unwatched =
      analytics.decide(ProductAnalyticsDecision::Declined, runtime.handle());
    runtime.block_on(analytics.stop());
    assert_eq!(document(&path)[SECTION]["consent"], "declined");
  }

  #[test]
  fn a_half_saved_grant_shares_nothing() {
    let (_folder, path) = saved(json!({ "consent": "granted", "consentVersion": 3 }));
    let choice = Store::load(Some(&path)).load();
    assert_eq!(choice.consent, ProductAnalyticsConsent::Undecided);
  }

  #[test]
  fn only_what_is_switched_on_is_a_feature_in_use() {
    let mut values = Values::default();
    values.core.hardware_archive.enabled = false;
    values.burn_in_shift = true;
    let features = preferences(&values).features_on;
    assert!(features.contains(&Feature::BurnInShift));
    assert!(!features.contains(&Feature::HardwareArchive));
    assert!(!features.contains(&Feature::BackgroundImage));

    values.selected_background_img = Some("an id".to_owned());
    let features = preferences(&values).features_on;
    assert!(features.contains(&Feature::BackgroundImage));
  }
}
