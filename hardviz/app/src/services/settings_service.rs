use crate::enums;
use crate::infrastructure;
use crate::models;
use crate::services::external_component_guidance_service::normalize_external_component_guidance_key;
use crate::utils;
use crate::{log_error, log_info};
use hardviz_core::settings::CoreSettings;
use hardviz_core::utils::sync::lock_unpoisoned;
use std::io::Write;
use std::path::Path;

pub const SETTINGS_FILENAME: &str = "settings.json";
pub const GROUPED_NAVIGATION_ANNOUNCEMENT_VERSION: u32 = 1;
const MIN_WINDOW_OPACITY: u8 = 20;
const MAX_WINDOW_OPACITY: u8 = 100;
const MIN_GLASS_BLUR: u8 = 0;
const MAX_GLASS_BLUR: u8 = 30;
const MAX_GRAPH_MARGIN_PX: u32 = 200;
/// Analytics Consent version. From version 2 consent covers the public
/// contract's Data Categories, so it rises only when a category is added or
/// made finer, or the never-sent list or flag storage rules change. A bump
/// asks granted installations again (ADR 0028).
pub const CURRENT_PRODUCT_ANALYTICS_CONSENT_VERSION: u32 = 2;
const PRODUCT_ANALYTICS_SEED_BYTES: usize = 32;

/// Load the Core-owned settings from `settings_path` at startup, generating
/// the Storage Health identity key on the first startup that has none.
///
/// `default_retention_days` picks the Hardware Archive Retention Period
/// used when no value has ever been saved. Pass the SQLite-era default
/// ([`hardviz_core::settings::HardwareArchiveSettings::SQLITE_DEFAULT_RETENTION_DAYS`])
/// unless the caller already knows the database backend is native, in
/// which case pass
/// [`hardviz_core::settings::HardwareArchiveSettings::NATIVE_DEFAULT_RETENTION_DAYS`]
/// instead (#2136).
pub(crate) fn load_core_settings(
  settings_path: &Path,
  default_retention_days: u32,
) -> CoreSettings {
  let mut core_settings = CoreSettings::load_from_path_with_retention_default(
    settings_path,
    default_retention_days,
  )
  .unwrap_or_else(|e| {
    log_error!(
      "Failed to load core settings",
      "load_core_settings",
      Some(e.to_string())
    );
    let mut defaults = CoreSettings::default();
    defaults.hardware_archive.retention_days =
      hardviz_core::settings::RetentionDays::Default(default_retention_days);
    defaults
  });
  match core_settings.ensure_storage_health_identity_key() {
    Ok(true) => {
      // Save only the identity section here, not the whole
      // `CoreSettings` object: `merge_into_document` would also
      // materialize the other sections and fields this startup never
      // touched. A never-saved retention default is not written either way.
      if let Err(e) = update_settings_file(settings_path, |document| {
        core_settings.merge_identity_into_document(document)
      }) {
        log_error!(
          "Failed to save storage health identity key",
          "load_core_settings",
          Some(e.to_string())
        );
        core_settings.storage_health_identity.hash_key.clear();
      }
    }
    Ok(false) => {}
    Err(e) => {
      log_error!(
        "Invalid storage health identity key",
        "load_core_settings",
        Some(e.to_string())
      );
    }
  }
  core_settings
}

/// Serializes every read-merge-replace of `settings.json`.
///
/// App and Core keys share the one top-level object, and each write reads
/// the file, merges its own keys and replaces the file. Two such sequences
/// that overlap put back the first writer's previous keys, so the
/// in-memory value and the file disagree until a restart loads the stale
/// one (#2538). Every write therefore goes through [`update_settings_file`],
/// which holds this lock from the read to the replace. It is process-wide
/// rather than part of `AppState`, because the startup identity save runs
/// before `AppState` exists.
static SETTINGS_FILE_WRITE: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// The only writer of `settings.json`: read the existing document, let
/// `apply` merge one owner's keys into it, and atomically replace the file,
/// all under [`SETTINGS_FILE_WRITE`].
///
/// A corrupted or non-object file is refused and left untouched, because
/// the other owner's keys live in the same object and a reset would drop
/// them. Unknown keys survive because `apply` only inserts or removes the
/// keys it owns.
pub(crate) fn update_settings_file<F>(path: &Path, apply: F) -> Result<(), String>
where
  F: FnOnce(&mut serde_json::Map<String, serde_json::Value>) -> Result<(), String>,
{
  // A writer that panicked left the file either as it was or fully
  // replaced (the replace is a rename), so the lock guards no broken state.
  let _guard = lock_unpoisoned(&SETTINGS_FILE_WRITE);

  let mut document = read_existing_settings_document(path)?;
  apply(&mut document)?;
  replace_settings_file(path, document)
}

fn read_existing_settings_document(
  path: &Path,
) -> Result<serde_json::Map<String, serde_json::Value>, String> {
  match std::fs::read_to_string(path) {
    Ok(input) => match serde_json::from_str::<serde_json::Value>(&input) {
      Ok(serde_json::Value::Object(map)) => Ok(map),
      Ok(_) => Err("Existing settings file must be a JSON object".to_string()),
      Err(e) => Err(format!("Failed to parse existing settings file: {e}")),
    },
    Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(serde_json::Map::new()),
    Err(e) => Err(format!("Failed to read existing settings file: {e}")),
  }
}

/// Replace `path` with `document` through a temporary file in the same
/// directory, creating the directory on a first save.
fn replace_settings_file(
  path: &Path,
  document: serde_json::Map<String, serde_json::Value>,
) -> Result<(), String> {
  let config_dir = path
    .parent()
    .ok_or_else(|| "Failed to get parent directory for settings file".to_string())?;

  if !config_dir.as_os_str().is_empty() && !config_dir.exists() {
    log_info!(
      "Creating configuration directory",
      "replace_settings_file",
      None::<&str>
    );
    std::fs::create_dir_all(config_dir)
      .map_err(|e| format!("Failed to create configuration directory: {e}"))?;
  }

  let serialized = serde_json::to_string(&serde_json::Value::Object(document))
    .map_err(|e| format!("Failed to serialize settings: {e}"))?;

  let mut temp_file = tempfile::NamedTempFile::new_in(config_dir)
    .map_err(|e| format!("Failed to create temporary file for settings: {e}"))?;
  temp_file
    .write_all(serialized.as_bytes())
    .map_err(|e| format!("Failed to write to temporary settings file: {e}"))?;
  temp_file
    .persist(path)
    .map_err(|e| format!("Failed to persist temporary settings file: {e}"))?;
  Ok(())
}

pub trait SettingActions {
  fn write_file(&self) -> Result<(), String>;
  fn read_file(&mut self) -> Result<(), String>;
}

impl SettingActions for models::settings::Settings {
  fn write_file(&self) -> Result<(), String> {
    let config_file = infrastructure::app_data_dir::get_app_data_dir(SETTINGS_FILENAME);
    update_settings_file(&config_file, |document| {
      merge_app_settings_into_document(self, document)
    })
    .inspect_err(|e| {
      log_error!(
        "Failed to write settings file",
        "write_file",
        Some(e.clone())
      );
    })
  }

  fn read_file(&mut self) -> Result<(), String> {
    let config_file = infrastructure::app_data_dir::get_app_data_dir(SETTINGS_FILENAME);

    let input = std::fs::read_to_string(config_file).map_err(|e| {
      log_error!(
        "Failed to read settings file",
        "read_file",
        Some(e.to_string())
      );
      format!("Failed to read settings file: {e}")
    })?;

    read_settings_from_str(self, &input)
  }
}

fn read_settings_from_str(
  settings: &mut models::settings::Settings,
  input: &str,
) -> Result<(), String> {
  match serde_json::from_str::<models::settings::Settings>(input) {
    Ok(deserialized) => {
      *settings = deserialized;
      clamp_loaded_settings(settings);
      normalize_product_analytics(&mut settings.product_analytics);
      Ok(())
    }
    Err(e) => {
      log_error!(
        "Failed to deserialize settings, attempting field-level recovery",
        "read_file",
        Some(e.to_string())
      );
      // Fall back to field-by-field recovery
      settings.merge_from_json_str(input)
    }
  }
}

/// Write every App-owned key into `document`, leaving Core-owned and
/// unknown keys untouched.
fn merge_app_settings_into_document(
  settings: &models::settings::Settings,
  document: &mut serde_json::Map<String, serde_json::Value>,
) -> Result<(), String> {
  let app_value = serde_json::to_value(settings)
    .map_err(|e| format!("Failed to serialize settings: {e}"))?;
  let serde_json::Value::Object(app_map) = app_value else {
    return Err("Serialized settings must be a JSON object".to_string());
  };

  document.extend(app_map);
  Ok(())
}

impl models::settings::Settings {
  /// Parses JSON field-by-field, applying only the fields that
  /// deserialize successfully and leaving the rest at their defaults.
  pub(crate) fn merge_from_json_str(&mut self, input: &str) -> Result<(), String> {
    let value = serde_json::from_str::<serde_json::Value>(input).map_err(|e| {
      log_error!(
        "Settings file is not valid JSON",
        "merge_from_json_str",
        Some(e.to_string())
      );
      format!("Settings file is not valid JSON: {e}")
    })?;

    let map = match value {
      serde_json::Value::Object(map) => map,
      _ => {
        let msg = "Settings file must be a JSON object".to_string();
        log_error!(
          "Settings file must be a JSON object",
          "merge_from_json_str",
          None::<&str>
        );
        return Err(msg);
      }
    };

    macro_rules! try_field {
      ($field:ident, $key:expr) => {
        if let Some(v) = map.get($key) {
          match serde_json::from_value(v.clone()) {
            Ok(val) => self.$field = val,
            Err(e) => {
              log_error!(
                concat!("Failed to deserialize field: ", $key),
                "merge_from_json_str",
                Some(e.to_string())
              );
            }
          }
        }
      };
    }

    try_field!(version, "version");
    try_field!(language, "language");
    try_field!(theme, "theme");
    try_field!(navigation_layout, "navigationLayout");
    try_field!(ui_announcement_version, "uiAnnouncementVersion");
    try_field!(display_targets, "displayTargets");
    try_field!(power_display_targets, "powerDisplayTargets");
    try_field!(graph_size, "graphSize");
    try_field!(graph_fit_to_window, "graphFitToWindow");
    try_field!(graph_margin_px, "graphMarginPx");
    try_field!(line_graph_type, "lineGraphType");
    try_field!(line_graph_border, "lineGraphBorder");
    try_field!(line_graph_fill, "lineGraphFill");
    try_field!(line_graph_color, "lineGraphColor");
    try_field!(line_graph_mix, "lineGraphMix");
    try_field!(line_graph_show_legend, "lineGraphShowLegend");
    try_field!(line_graph_show_scale, "lineGraphShowScale");
    try_field!(line_graph_show_tooltip, "lineGraphShowTooltip");
    try_field!(background_img_opacity, "backgroundImgOpacity");
    try_field!(selected_background_img, "selectedBackgroundImg");
    try_field!(transparent_ui, "transparentUi");
    try_field!(window_opacity, "windowOpacity");
    try_field!(glass_blur, "glassBlur");
    clamp_loaded_settings(self);
    try_field!(temperature_unit, "temperatureUnit");
    try_field!(burn_in_shift, "burnInShift");
    try_field!(burn_in_shift_mode, "burnInShiftMode");
    try_field!(burn_in_shift_preset, "burnInShiftPreset");
    try_field!(burn_in_shift_idle_only, "burnInShiftIdleOnly");
    try_field!(burn_in_shift_options, "burnInShiftOptions");
    try_field!(text_selectable, "textSelectable");
    try_field!(close_to_tray, "closeToTray");
    try_field!(close_to_tray_choice_made, "closeToTrayChoiceMade");
    try_field!(
      nsis_migration_notice_dismissed,
      "nsisMigrationNoticeDismissed"
    );
    try_field!(external_component_guidance, "externalComponentGuidance");
    try_field!(elevated_startup_mode, "elevatedStartupMode");
    try_field!(tray_widget, "trayWidget");
    try_field!(product_analytics, "productAnalytics");
    normalize_product_analytics(&mut self.product_analytics);

    Ok(())
  }

  pub fn new() -> Self {
    let config_file = infrastructure::app_data_dir::get_app_data_dir(SETTINGS_FILENAME);

    let mut settings = Self::default();

    if !config_file.exists() {
      return settings;
    }

    if let Err(e) = settings.read_file() {
      log_error!("read_config_failed", "read_file", Some(e.to_string()));
      return settings;
    }

    // Update version and persist new fields added by app updates
    let current_version = infrastructure::app_identity::get_app_version();
    if settings.version != current_version {
      settings.version = current_version;
      if let Err(e) = settings.write_file() {
        log_error!(
          "Failed to update settings file after version change",
          "new",
          Some(e.to_string())
        );
      }
    }

    settings
  }

  pub fn set_language(&mut self, new_lang: String) -> Result<(), String> {
    self.language = new_lang;
    self.write_file()
  }

  pub fn set_theme(&mut self, new_theme: enums::settings::Theme) -> Result<(), String> {
    self.theme = new_theme;
    self.write_file()
  }

  pub fn set_navigation_layout(
    &mut self,
    new_layout: enums::settings::NavigationLayout,
  ) -> Result<(), String> {
    self.set_navigation_layout_with_writer(new_layout, |settings| settings.write_file())
  }

  fn set_navigation_layout_with_writer<F>(
    &mut self,
    new_layout: enums::settings::NavigationLayout,
    write_file: F,
  ) -> Result<(), String>
  where
    F: FnOnce(&Self) -> Result<(), String>,
  {
    let previous_layout = self.navigation_layout;
    let previous_announcement_version = self.ui_announcement_version;
    self.navigation_layout = new_layout;
    if new_layout == enums::settings::NavigationLayout::Classic {
      self.ui_announcement_version = self
        .ui_announcement_version
        .max(GROUPED_NAVIGATION_ANNOUNCEMENT_VERSION);
    }

    if let Err(error) = write_file(self) {
      self.navigation_layout = previous_layout;
      self.ui_announcement_version = previous_announcement_version;
      return Err(error);
    }

    Ok(())
  }

  pub fn acknowledge_navigation_restructure_announcement(
    &mut self,
  ) -> Result<(), String> {
    self.acknowledge_navigation_restructure_announcement_with_writer(|settings| {
      settings.write_file()
    })
  }

  fn acknowledge_navigation_restructure_announcement_with_writer<F>(
    &mut self,
    write_file: F,
  ) -> Result<(), String>
  where
    F: FnOnce(&Self) -> Result<(), String>,
  {
    let previous_value = self.ui_announcement_version;
    self.ui_announcement_version = self
      .ui_announcement_version
      .max(GROUPED_NAVIGATION_ANNOUNCEMENT_VERSION);

    if let Err(error) = write_file(self) {
      self.ui_announcement_version = previous_value;
      return Err(error);
    }

    Ok(())
  }

  pub fn set_display_targets(
    &mut self,
    new_targets: Vec<enums::hardware::HardwareType>,
  ) -> Result<(), String> {
    self.display_targets = new_targets;
    self.write_file()
  }

  pub fn set_power_display_targets(
    &mut self,
    new_targets: Vec<enums::hardware::PowerDisplayTarget>,
  ) -> Result<(), String> {
    self.set_power_display_targets_with_writer(new_targets, |settings| {
      settings.write_file()
    })
  }

  fn set_power_display_targets_with_writer<F>(
    &mut self,
    new_targets: Vec<enums::hardware::PowerDisplayTarget>,
    writer: F,
  ) -> Result<(), String>
  where
    F: FnOnce(&Self) -> Result<(), String>,
  {
    let previous_targets =
      std::mem::replace(&mut self.power_display_targets, new_targets);
    if let Err(error) = writer(self) {
      self.power_display_targets = previous_targets;
      return Err(error);
    }
    Ok(())
  }

  pub fn set_graph_size(
    &mut self,
    new_size: enums::settings::GraphSize,
  ) -> Result<(), String> {
    self.graph_size = new_size;
    self.write_file()
  }

  pub fn set_graph_fit_to_window(&mut self, new_value: bool) -> Result<(), String> {
    self.set_graph_fit_to_window_with_writer(new_value, |settings| settings.write_file())
  }

  fn set_graph_fit_to_window_with_writer<F>(
    &mut self,
    new_value: bool,
    write_file: F,
  ) -> Result<(), String>
  where
    F: FnOnce(&Self) -> Result<(), String>,
  {
    let previous_value = self.graph_fit_to_window;
    self.graph_fit_to_window = new_value;

    if let Err(error) = write_file(self) {
      self.graph_fit_to_window = previous_value;
      return Err(error);
    }

    Ok(())
  }

  pub fn set_graph_margin_px(&mut self, new_value: u32) -> Result<(), String> {
    self.set_graph_margin_px_with_writer(new_value, |settings| settings.write_file())
  }

  fn set_graph_margin_px_with_writer<F>(
    &mut self,
    new_value: u32,
    write_file: F,
  ) -> Result<(), String>
  where
    F: FnOnce(&Self) -> Result<(), String>,
  {
    let previous_value = self.graph_margin_px;
    self.graph_margin_px = new_value.min(MAX_GRAPH_MARGIN_PX);

    if let Err(error) = write_file(self) {
      self.graph_margin_px = previous_value;
      return Err(error);
    }

    Ok(())
  }

  pub fn set_line_graph_type(
    &mut self,
    new_type: enums::settings::LineGraphType,
  ) -> Result<(), String> {
    self.line_graph_type = new_type;
    self.write_file()
  }

  pub fn set_line_graph_border(&mut self, new_value: bool) -> Result<(), String> {
    self.line_graph_border = new_value;
    self.write_file()
  }

  pub fn set_line_graph_fill(&mut self, new_value: bool) -> Result<(), String> {
    self.line_graph_fill = new_value;
    self.write_file()
  }

  ///
  /// ## Set graph color
  ///
  /// - Graph color is input as a #ffffff format string
  /// - Graph color is converted to RGB format values and saved
  ///
  pub fn set_line_graph_color(
    &mut self,
    key: enums::hardware::HardwareType,
    new_color: String,
  ) -> Result<String, String> {
    self
      .set_line_graph_color_with_writer(key, new_color, |settings| settings.write_file())
  }

  fn set_line_graph_color_with_writer<F>(
    &mut self,
    key: enums::hardware::HardwareType,
    new_color: String,
    write_file: F,
  ) -> Result<String, String>
  where
    F: FnOnce(&Self) -> Result<(), String>,
  {
    let new_color = match utils::color::hex_to_rgb(&new_color) {
      Ok(rgb) => rgb,
      Err(e) => {
        log_error!("Invalid color format", "set_line_graph_color", Some(e));
        return Err("Invalid color format".to_string());
      }
    };

    let slot = self.line_graph_color_mut(&key);
    let previous_color = std::mem::replace(slot, new_color);

    if let Err(error) = write_file(self) {
      *self.line_graph_color_mut(&key) = previous_color;
      return Err(error);
    }

    Ok(new_color.map(|c| c.to_string()).join(","))
  }

  fn line_graph_color_mut(
    &mut self,
    key: &enums::hardware::HardwareType,
  ) -> &mut [u8; 3] {
    match key {
      enums::hardware::HardwareType::Cpu => &mut self.line_graph_color.cpu,
      enums::hardware::HardwareType::Memory => &mut self.line_graph_color.memory,
      enums::hardware::HardwareType::Gpu => &mut self.line_graph_color.gpu,
    }
  }

  pub fn set_line_graph_mix(&mut self, new_value: bool) -> Result<(), String> {
    self.line_graph_mix = new_value;
    self.write_file()
  }

  pub fn set_line_graph_show_legend(&mut self, new_value: bool) -> Result<(), String> {
    self.line_graph_show_legend = new_value;
    self.write_file()
  }

  pub fn set_line_graph_show_scale(&mut self, new_value: bool) -> Result<(), String> {
    self.line_graph_show_scale = new_value;
    self.write_file()
  }

  pub fn set_line_graph_show_tooltip(&mut self, new_value: bool) -> Result<(), String> {
    self.line_graph_show_tooltip = new_value;
    self.write_file()
  }

  pub fn set_background_img_opacity(&mut self, new_value: u8) -> Result<(), String> {
    self.background_img_opacity = new_value;
    self.write_file()
  }

  pub fn set_selected_background_img(
    &mut self,
    new_value: Option<String>,
  ) -> Result<(), String> {
    self.selected_background_img = new_value;
    self.write_file()
  }

  pub fn set_transparent_ui(&mut self, new_value: bool) -> Result<(), String> {
    self.transparent_ui = new_value;
    self.write_file()
  }

  pub fn set_window_opacity(&mut self, new_value: u8) -> Result<(), String> {
    self.window_opacity = new_value.clamp(MIN_WINDOW_OPACITY, MAX_WINDOW_OPACITY);
    self.write_file()
  }

  pub fn set_glass_blur(&mut self, new_value: u8) -> Result<(), String> {
    self.glass_blur = new_value.clamp(MIN_GLASS_BLUR, MAX_GLASS_BLUR);
    self.write_file()
  }

  pub fn set_temperature_unit(
    &mut self,
    new_unit: enums::settings::TemperatureUnit,
  ) -> Result<(), String> {
    self.temperature_unit = new_unit;
    self.write_file()
  }

  pub fn set_burn_in_shift(&mut self, new_value: bool) -> Result<(), String> {
    self.burn_in_shift = new_value;
    self.write_file()
  }

  pub fn set_burn_in_shift_mode(
    &mut self,
    new_value: enums::settings::BurnInShiftMode,
  ) -> Result<(), String> {
    self.burn_in_shift_mode = new_value;
    self.write_file()
  }

  pub fn set_burn_in_shift_preset(
    &mut self,
    new_value: enums::settings::BurnInShiftPreset,
  ) -> Result<(), String> {
    self.burn_in_shift_preset = new_value;
    self.write_file()
  }

  pub fn set_burn_in_shift_idle_only(&mut self, new_value: bool) -> Result<(), String> {
    self.burn_in_shift_idle_only = new_value;
    self.write_file()
  }

  pub fn set_burn_in_shift_options(
    &mut self,
    new_value: Option<models::settings::BurnInShiftOptions>,
  ) -> Result<(), String> {
    self.burn_in_shift_options = new_value;
    self.write_file()
  }

  pub fn set_text_selectable(&mut self, new_value: bool) -> Result<(), String> {
    self.text_selectable = new_value;
    self.write_file()
  }

  pub fn set_tray_widget_settings(
    &mut self,
    new_value: crate::tray::widget::TrayWidgetSettings,
  ) -> Result<(), String> {
    self.tray_widget = new_value.normalized();
    self.write_file()
  }

  pub fn set_close_to_tray_preference(&mut self, new_value: bool) -> Result<(), String> {
    self.close_to_tray = new_value;
    self.close_to_tray_choice_made = true;
    self.write_file()
  }

  pub fn dismiss_nsis_migration_notice(&mut self) -> Result<(), String> {
    self.dismiss_nsis_migration_notice_with_writer(|settings| settings.write_file())
  }

  fn dismiss_nsis_migration_notice_with_writer<F>(
    &mut self,
    write_file: F,
  ) -> Result<(), String>
  where
    F: FnOnce(&Self) -> Result<(), String>,
  {
    let previous_value = self.nsis_migration_notice_dismissed;
    self.nsis_migration_notice_dismissed = true;

    if let Err(e) = write_file(self) {
      self.nsis_migration_notice_dismissed = previous_value;
      return Err(e);
    }

    Ok(())
  }

  pub fn acknowledge_external_component_guidance_key(
    &mut self,
    key: String,
  ) -> Result<(), String> {
    let key = normalize_external_component_guidance_key(&key)?;
    if self
      .external_component_guidance
      .acknowledged_keys
      .contains(&key)
    {
      return self.write_file();
    }

    let mut next = self.clone();
    next.external_component_guidance.acknowledged_keys.push(key);
    next.write_file()?;
    *self = next;

    Ok(())
  }

  pub fn set_elevated_startup_mode(&mut self, new_value: bool) -> Result<(), String> {
    self
      .set_elevated_startup_mode_with_writer(new_value, |settings| settings.write_file())
  }

  fn set_elevated_startup_mode_with_writer<F>(
    &mut self,
    new_value: bool,
    write_file: F,
  ) -> Result<(), String>
  where
    F: FnOnce(&Self) -> Result<(), String>,
  {
    let previous_value = self.elevated_startup_mode;
    self.elevated_startup_mode = new_value;

    if let Err(e) = write_file(self) {
      self.elevated_startup_mode = previous_value;
      return Err(e);
    }

    Ok(())
  }

  pub fn set_product_analytics_consent(
    &mut self,
    decision: models::settings::ProductAnalyticsDecision,
  ) -> Result<(), String> {
    self.set_product_analytics_consent_with(
      decision,
      chrono::Utc::now().date_naive(),
      generate_product_analytics_seed,
      |settings| settings.write_file(),
    )
  }

  /// Applies a consent transition and persists it, leaving the in-memory
  /// section unchanged when the write fails.
  fn set_product_analytics_consent_with<G, F>(
    &mut self,
    decision: models::settings::ProductAnalyticsDecision,
    today: chrono::NaiveDate,
    generate_seed: G,
    write_file: F,
  ) -> Result<(), String>
  where
    G: FnOnce() -> Result<String, String>,
    F: FnOnce(&Self) -> Result<(), String>,
  {
    let Some(section) = product_analytics_transition(
      &self.product_analytics,
      decision,
      today,
      generate_seed,
    )?
    else {
      return Ok(());
    };

    let mut next = self.clone();
    next.product_analytics = section;
    write_file(&next)?;
    *self = next;

    Ok(())
  }

  /// Records the UTC day whose State Flags and the UTC month whose month
  /// token a sealed batch carries. `None` keeps the persisted value; a month
  /// is given as any day in it.
  pub fn set_product_analytics_reported_periods(
    &mut self,
    day: Option<chrono::NaiveDate>,
    month: Option<chrono::NaiveDate>,
  ) -> Result<(), String> {
    self.set_product_analytics_reported_periods_with(day, month, |settings| {
      settings.write_file()
    })
  }

  /// Like [`Self::set_product_analytics_consent_with`], the in-memory
  /// section changes only after the write succeeds. Reported periods exist
  /// only while consent is granted, so a write without a grant is refused.
  fn set_product_analytics_reported_periods_with<F>(
    &mut self,
    day: Option<chrono::NaiveDate>,
    month: Option<chrono::NaiveDate>,
    write_file: F,
  ) -> Result<(), String>
  where
    F: FnOnce(&Self) -> Result<(), String>,
  {
    if self.product_analytics.consent
      != models::settings::ProductAnalyticsConsent::Granted
    {
      return Err("Product analytics consent is not granted".to_string());
    }

    let mut next = self.clone();
    if let Some(day) = day {
      next.product_analytics.reported_day = Some(day.format(UTC_DAY_FORMAT).to_string());
    }
    if let Some(month) = month {
      next.product_analytics.reported_month =
        Some(month.format(UTC_MONTH_FORMAT).to_string());
    }
    write_file(&next)?;
    *self = next;

    Ok(())
  }
}

/// The section a decision leads to, or `None` when it changes nothing.
///
/// A grant from `undecided` or `declined` starts a new seed and Consent
/// Cohort, so the installation counts as new. A grant while already
/// granted at an older contract version is a renewal: the installation did
/// not change, only what it shares, so the seed, cohort, and reported
/// periods are kept. A decline clears everything but the version.
fn product_analytics_transition<G>(
  current: &models::settings::ProductAnalyticsSettings,
  decision: models::settings::ProductAnalyticsDecision,
  today: chrono::NaiveDate,
  generate_seed: G,
) -> Result<Option<models::settings::ProductAnalyticsSettings>, String>
where
  G: FnOnce() -> Result<String, String>,
{
  use models::settings::{
    ProductAnalyticsConsent as Consent, ProductAnalyticsDecision as Decision,
    ProductAnalyticsSettings,
  };

  let at_current_version =
    current.consent_version >= CURRENT_PRODUCT_ANALYTICS_CONSENT_VERSION;
  match (decision, current.consent) {
    (Decision::Granted, Consent::Granted) if at_current_version => Ok(None),
    (Decision::Declined, Consent::Declined) if at_current_version => Ok(None),
    (Decision::Granted, Consent::Granted) => Ok(Some(ProductAnalyticsSettings {
      consent_version: CURRENT_PRODUCT_ANALYTICS_CONSENT_VERSION,
      ..current.clone()
    })),
    (Decision::Granted, Consent::Undecided | Consent::Declined) => {
      Ok(Some(ProductAnalyticsSettings {
        consent: Consent::Granted,
        consent_version: CURRENT_PRODUCT_ANALYTICS_CONSENT_VERSION,
        seed: Some(generate_seed()?),
        cohort_month: Some(today.format(UTC_MONTH_FORMAT).to_string()),
        reported_day: None,
        reported_month: None,
      }))
    }
    (Decision::Declined, _) => Ok(Some(ProductAnalyticsSettings {
      consent: Consent::Declined,
      consent_version: CURRENT_PRODUCT_ANALYTICS_CONSENT_VERSION,
      ..ProductAnalyticsSettings::default()
    })),
  }
}

fn generate_product_analytics_seed() -> Result<String, String> {
  let mut seed = [0u8; PRODUCT_ANALYTICS_SEED_BYTES];
  getrandom::fill(&mut seed)
    .map_err(|e| format!("Failed to generate product analytics seed: {e}"))?;
  Ok(seed.iter().map(|byte| format!("{byte:02x}")).collect())
}

const UTC_DAY_FORMAT: &str = "%Y-%m-%d";
const UTC_MONTH_FORMAT: &str = "%Y-%m";

/// Recovers a persisted section that no transition could have written.
///
/// A granted section with any invalid value recovers to `undecided`, never
/// to a partially granted state: tokens need the seed, every batch needs
/// the cohort, and a lost reported day would re-send a day's flags.
fn normalize_product_analytics(section: &mut models::settings::ProductAnalyticsSettings) {
  use models::settings::{ProductAnalyticsConsent as Consent, ProductAnalyticsSettings};

  *section = match section.consent {
    Consent::Undecided => ProductAnalyticsSettings::default(),
    Consent::Declined => ProductAnalyticsSettings {
      consent: Consent::Declined,
      consent_version: section.consent_version,
      ..ProductAnalyticsSettings::default()
    },
    Consent::Granted if is_valid_granted_section(section) => return,
    Consent::Granted => ProductAnalyticsSettings::default(),
  };
}

fn is_valid_granted_section(
  section: &models::settings::ProductAnalyticsSettings,
) -> bool {
  section.consent_version > 0
    && section.seed.as_deref().is_some_and(is_valid_seed)
    && section.cohort_month.as_deref().is_some_and(is_utc_month)
    && section.reported_day.as_deref().is_none_or(is_utc_day)
    && section.reported_month.as_deref().is_none_or(is_utc_month)
}

fn is_valid_seed(seed: &str) -> bool {
  seed.len() == PRODUCT_ANALYTICS_SEED_BYTES * 2
    && seed
      .bytes()
      .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn is_utc_day(value: &str) -> bool {
  chrono::NaiveDate::parse_from_str(value, UTC_DAY_FORMAT)
    .is_ok_and(|day| day.format(UTC_DAY_FORMAT).to_string() == value)
}

fn is_utc_month(value: &str) -> bool {
  is_utc_day(&format!("{value}-01"))
}

fn clamp_loaded_settings(settings: &mut models::settings::Settings) {
  settings.window_opacity = settings
    .window_opacity
    .clamp(MIN_WINDOW_OPACITY, MAX_WINDOW_OPACITY);
  settings.glass_blur = settings.glass_blur.clamp(MIN_GLASS_BLUR, MAX_GLASS_BLUR);
  settings.graph_margin_px = settings.graph_margin_px.min(MAX_GRAPH_MARGIN_PX);
}

#[cfg(test)]
mod tests {
  use super::*;
  use tempfile::TempDir;

  #[test]
  fn read_settings_from_str_clamps_full_deserialization_values() {
    let mut settings = models::settings::Settings::default();

    read_settings_from_str(
      &mut settings,
      r#"{"windowOpacity":5,"glassBlur":200,"graphMarginPx":1000}"#,
    )
    .unwrap();

    assert_eq!(settings.window_opacity, MIN_WINDOW_OPACITY);
    assert_eq!(settings.glass_blur, MAX_GLASS_BLUR);
    assert_eq!(settings.graph_margin_px, MAX_GRAPH_MARGIN_PX);
  }

  #[test]
  fn merge_from_json_str_recovers_graph_fit_fields() {
    let mut settings = models::settings::Settings::default();

    settings
      .merge_from_json_str(r#"{"graphFitToWindow":true,"graphMarginPx":64}"#)
      .unwrap();

    assert!(settings.graph_fit_to_window);
    assert_eq!(settings.graph_margin_px, 64);
  }

  #[test]
  fn read_settings_recovers_unknown_navigation_layout_without_losing_valid_fields() {
    let mut settings = models::settings::Settings::default();

    read_settings_from_str(
      &mut settings,
      r#"{"language":"ja","navigationLayout":"future"}"#,
    )
    .unwrap();

    assert_eq!(settings.language, "ja");
    assert_eq!(
      settings.navigation_layout,
      enums::settings::NavigationLayout::Grouped
    );
  }

  #[test]
  fn set_navigation_layout_rolls_back_when_write_fails() {
    let mut settings = models::settings::Settings::default();

    let result = settings.set_navigation_layout_with_writer(
      enums::settings::NavigationLayout::Classic,
      |_| Err("write failed".to_string()),
    );

    assert_eq!(result, Err("write failed".to_string()));
    assert_eq!(
      settings.navigation_layout,
      enums::settings::NavigationLayout::Grouped
    );
    assert_eq!(settings.ui_announcement_version, 0);
  }

  #[test]
  fn opting_out_to_classic_dismisses_navigation_notice() {
    let mut settings = models::settings::Settings::default();

    settings
      .set_navigation_layout_with_writer(
        enums::settings::NavigationLayout::Classic,
        |_| Ok(()),
      )
      .unwrap();

    assert_eq!(
      settings.ui_announcement_version,
      GROUPED_NAVIGATION_ANNOUNCEMENT_VERSION
    );
  }

  #[test]
  fn opting_out_does_not_regress_a_newer_announcement_version() {
    let mut settings = models::settings::Settings {
      ui_announcement_version: GROUPED_NAVIGATION_ANNOUNCEMENT_VERSION + 1,
      ..models::settings::Settings::default()
    };

    settings
      .set_navigation_layout_with_writer(
        enums::settings::NavigationLayout::Classic,
        |_| Ok(()),
      )
      .unwrap();

    assert_eq!(
      settings.ui_announcement_version,
      GROUPED_NAVIGATION_ANNOUNCEMENT_VERSION + 1
    );
  }

  #[test]
  fn acknowledge_navigation_announcement_rolls_back_when_write_fails() {
    let mut settings = models::settings::Settings::default();

    let result =
      settings.acknowledge_navigation_restructure_announcement_with_writer(|_| {
        Err("write failed".to_string())
      });

    assert_eq!(result, Err("write failed".to_string()));
    assert_eq!(settings.ui_announcement_version, 0);
  }

  #[test]
  fn merge_from_json_str_clamps_graph_margin_px() {
    let mut settings = models::settings::Settings::default();

    settings
      .merge_from_json_str(r#"{"graphMarginPx":1000}"#)
      .unwrap();

    assert_eq!(settings.graph_margin_px, MAX_GRAPH_MARGIN_PX);
  }

  #[test]
  fn set_graph_fit_to_window_restores_value_when_writer_fails() {
    let mut settings = models::settings::Settings::default();

    let error = settings
      .set_graph_fit_to_window_with_writer(true, |_| Err("write failed".to_string()))
      .unwrap_err();

    assert_eq!(error, "write failed");
    assert!(!settings.graph_fit_to_window);
  }

  #[test]
  fn set_line_graph_color_restores_value_when_writer_fails() {
    let mut settings = models::settings::Settings::default();
    let previous_color = settings.line_graph_color.cpu;

    let error = settings
      .set_line_graph_color_with_writer(
        enums::hardware::HardwareType::Cpu,
        "#010203".to_string(),
        |_| Err("write failed".to_string()),
      )
      .unwrap_err();

    assert_eq!(error, "write failed");
    assert_eq!(settings.line_graph_color.cpu, previous_color);
  }

  #[test]
  fn set_graph_margin_px_restores_value_when_writer_fails() {
    let mut settings = models::settings::Settings::default();
    let previous_value = settings.graph_margin_px;

    let error = settings
      .set_graph_margin_px_with_writer(1000, |next_settings| {
        assert_eq!(next_settings.graph_margin_px, MAX_GRAPH_MARGIN_PX);
        Err("write failed".to_string())
      })
      .unwrap_err();

    assert_eq!(error, "write failed");
    assert_eq!(settings.graph_margin_px, previous_value);
  }

  #[test]
  fn merge_from_json_str_recovers_elevated_startup_mode() {
    let mut settings = models::settings::Settings::default();

    settings
      .merge_from_json_str(r#"{"elevatedStartupMode":true}"#)
      .unwrap();

    assert!(settings.elevated_startup_mode);
  }

  #[test]
  fn nsis_migration_notice_dismissal_loads_and_defaults_to_shown() {
    assert!(!models::settings::Settings::default().nsis_migration_notice_dismissed);

    let mut settings = models::settings::Settings::default();
    settings
      .merge_from_json_str(r#"{"nsisMigrationNoticeDismissed":true}"#)
      .unwrap();
    assert!(settings.nsis_migration_notice_dismissed);

    // An invalid value keeps the notice showable instead of failing the load.
    let mut settings = models::settings::Settings::default();
    read_settings_from_str(
      &mut settings,
      r#"{"language":"en","nsisMigrationNoticeDismissed":"yes"}"#,
    )
    .unwrap();
    assert_eq!(settings.language, "en");
    assert!(!settings.nsis_migration_notice_dismissed);
  }

  #[test]
  fn dismiss_nsis_migration_notice_persists_and_rolls_back_on_write_failure() {
    let mut settings = models::settings::Settings::default();
    let mut persisted_value = false;
    settings
      .dismiss_nsis_migration_notice_with_writer(|next_settings| {
        persisted_value = next_settings.nsis_migration_notice_dismissed;
        Ok(())
      })
      .unwrap();
    assert!(settings.nsis_migration_notice_dismissed);
    assert!(persisted_value);

    let mut settings = models::settings::Settings::default();
    let err = settings
      .dismiss_nsis_migration_notice_with_writer(|_| Err("write failed".to_string()))
      .unwrap_err();
    assert_eq!(err, "write failed");
    assert!(!settings.nsis_migration_notice_dismissed);
  }

  #[test]
  fn invalid_power_display_targets_recover_to_defaults() {
    let mut settings = models::settings::Settings {
      language: "ja".to_string(),
      ..Default::default()
    };

    read_settings_from_str(
      &mut settings,
      r#"{"language":"en","powerDisplayTargets":["cpu","invalid"]}"#,
    )
    .unwrap();

    assert_eq!(settings.language, "en");
    assert_eq!(
      settings.power_display_targets,
      models::settings::Settings::default().power_display_targets
    );
  }

  #[test]
  fn valid_empty_power_display_targets_preserve_explicit_intent() {
    let mut settings = models::settings::Settings::default();
    read_settings_from_str(&mut settings, r#"{"powerDisplayTargets":[]}"#).unwrap();
    assert!(settings.power_display_targets.is_empty());
  }

  #[test]
  fn set_power_display_targets_restores_value_when_writer_fails() {
    let mut settings = models::settings::Settings::default();
    let previous_targets = settings.power_display_targets.clone();

    let error = settings
      .set_power_display_targets_with_writer(
        vec![enums::hardware::PowerDisplayTarget::Ane],
        |_| Err("write failed".to_string()),
      )
      .unwrap_err();

    assert_eq!(error, "write failed");
    assert_eq!(settings.power_display_targets, previous_targets);
  }

  #[test]
  fn set_elevated_startup_mode_persists_when_writer_succeeds() {
    let mut settings = models::settings::Settings::default();
    let mut persisted_value = false;

    settings
      .set_elevated_startup_mode_with_writer(true, |next_settings| {
        persisted_value = next_settings.elevated_startup_mode;
        Ok(())
      })
      .unwrap();

    assert!(settings.elevated_startup_mode);
    assert!(persisted_value);
  }

  #[test]
  fn set_elevated_startup_mode_restores_value_when_writer_fails() {
    let mut settings = models::settings::Settings::default();

    let err = settings
      .set_elevated_startup_mode_with_writer(true, |_| Err("write failed".to_string()))
      .unwrap_err();

    assert_eq!(err, "write failed");
    assert!(!settings.elevated_startup_mode);
  }

  /// Persist `settings` through the single writer, as `write_file` does,
  /// and return what landed on disk.
  fn write_app_settings_to(
    settings: &models::settings::Settings,
    path: &Path,
  ) -> Result<serde_json::Value, String> {
    update_settings_file(path, |document| {
      merge_app_settings_into_document(settings, document)
    })?;
    Ok(serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap())
  }

  #[test]
  fn app_writes_keep_core_owned_keys() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("settings.json");
    std::fs::write(
      &path,
      r#"{
        "hardwareArchive": {"enabled": false, "retentionDays": 90, "scheduledDataDeletion": true},
        "storageHealth": {"enabled": true, "retentionDays": 3650},
        "storageHealthIdentity": {"hashKey": "v1:000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f"}
      }"#,
    )
    .unwrap();

    let settings = models::settings::Settings::default();
    let value = write_app_settings_to(&settings, &path).unwrap();

    assert_eq!(
      value
        .pointer("/hardwareArchive/retentionDays")
        .and_then(|v| v.as_u64()),
      Some(90)
    );
    assert_eq!(
      value
        .pointer("/storageHealth/retentionDays")
        .and_then(|v| v.as_u64()),
      Some(3650)
    );
    assert_eq!(
      value
        .pointer("/storageHealthIdentity/hashKey")
        .and_then(|v| v.as_str()),
      Some("v1:000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f")
    );
    assert!(value.get("language").is_some());
    assert_eq!(
      value
        .get("powerDisplayTargets")
        .and_then(|targets| targets.as_array())
        .map(Vec::len),
      Some(3)
    );
  }

  #[test]
  fn writes_refuse_to_overwrite_invalid_existing_json() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("settings.json");
    std::fs::write(&path, "{invalid").unwrap();

    let app_err =
      write_app_settings_to(&models::settings::Settings::default(), &path).unwrap_err();
    let core_err = update_settings_file(&path, |document| {
      CoreSettings::default().merge_into_document(document)
    })
    .unwrap_err();

    assert!(app_err.contains("Failed to parse existing settings file"));
    assert!(core_err.contains("Failed to parse existing settings file"));
    // Left untouched so a human can recover it instead of losing the other
    // owner's keys to a silent reset.
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "{invalid");
  }

  #[test]
  fn writes_refuse_a_non_object_existing_file() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("settings.json");
    std::fs::write(&path, "[]").unwrap();

    let app_err =
      write_app_settings_to(&models::settings::Settings::default(), &path).unwrap_err();
    let core_err = update_settings_file(&path, |document| {
      CoreSettings::default().merge_into_document(document)
    })
    .unwrap_err();

    assert_eq!(app_err, "Existing settings file must be a JSON object");
    assert_eq!(core_err, "Existing settings file must be a JSON object");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "[]");
  }

  #[test]
  fn the_first_write_creates_the_file_and_its_directory() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("nested").join("settings.json");

    update_settings_file(&path, |document| {
      CoreSettings::default().merge_into_document(document)
    })
    .unwrap();

    let written: serde_json::Value =
      serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert!(written.get("hardwareArchive").is_some());
  }

  /// #2538: an App write and a Core write that overlap must both survive.
  /// The App write is held between its read and its replace while the
  /// Core write starts. Without one lock across both sequences, whichever
  /// replaced the file second would put back the other's previous keys.
  #[test]
  fn overlapping_app_and_core_writes_keep_both_latest_keys() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("settings.json");
    std::fs::write(
      &path,
      r#"{"language": "en", "hardwareArchive": {"enabled": true, "retentionDays": 30}}"#,
    )
    .unwrap();

    let app = models::settings::Settings {
      language: "ja".to_string(),
      ..Default::default()
    };
    let mut core = CoreSettings::default();
    core.hardware_archive.enabled = false;

    let (app_has_read, core_may_start) = std::sync::mpsc::channel();
    std::thread::scope(|scope| {
      let app_writer = scope.spawn(|| {
        update_settings_file(&path, |document| {
          app_has_read.send(()).unwrap();
          // Give the Core writer time to read and replace the file if
          // nothing holds it back.
          std::thread::sleep(std::time::Duration::from_millis(200));
          merge_app_settings_into_document(&app, document)
        })
      });
      core_may_start.recv().unwrap();
      let core_writer =
        scope.spawn(|| update_settings_file(&path, |d| core.merge_into_document(d)));
      app_writer.join().unwrap().unwrap();
      core_writer.join().unwrap().unwrap();
    });

    let written: serde_json::Value =
      serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(written["language"], "ja");
    assert_eq!(written["hardwareArchive"]["enabled"], false);
  }

  mod product_analytics {
    use super::*;
    use models::settings::{
      ProductAnalyticsConsent as Consent, ProductAnalyticsDecision as Decision,
      ProductAnalyticsSettings,
    };

    const SEED_A: &str =
      "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
    const SEED_B: &str =
      "ffeeddccbbaa99887766554433221100ffeeddccbbaa99887766554433221100";

    fn day(value: &str) -> chrono::NaiveDate {
      chrono::NaiveDate::parse_from_str(value, UTC_DAY_FORMAT).unwrap()
    }

    fn granted(seed: &str) -> ProductAnalyticsSettings {
      ProductAnalyticsSettings {
        consent: Consent::Granted,
        consent_version: CURRENT_PRODUCT_ANALYTICS_CONSENT_VERSION,
        seed: Some(seed.to_string()),
        cohort_month: Some("2026-11".to_string()),
        reported_day: Some("2026-11-03".to_string()),
        reported_month: Some("2026-11".to_string()),
      }
    }

    fn settings_with(section: ProductAnalyticsSettings) -> models::settings::Settings {
      models::settings::Settings {
        product_analytics: section,
        ..models::settings::Settings::default()
      }
    }

    fn read(input: &str) -> models::settings::Settings {
      let mut settings = models::settings::Settings::default();
      read_settings_from_str(&mut settings, input).unwrap();
      settings
    }

    fn section_json(section: &ProductAnalyticsSettings) -> String {
      format!(
        r#"{{"productAnalytics":{}}}"#,
        serde_json::to_string(section).unwrap()
      )
    }

    #[test]
    fn legacy_settings_without_the_section_are_undecided() {
      let settings = read(r#"{"language":"ja"}"#);

      assert_eq!(
        settings.product_analytics,
        ProductAnalyticsSettings::default()
      );
      assert_eq!(settings.product_analytics.consent, Consent::Undecided);
    }

    #[test]
    fn unparseable_section_recovers_to_undecided_and_keeps_other_fields() {
      let settings =
        read(r#"{"language":"ja","productAnalytics":{"consent":"granted","seed":7}}"#);

      assert_eq!(settings.language, "ja");
      assert_eq!(
        settings.product_analytics,
        ProductAnalyticsSettings::default()
      );
    }

    #[test]
    fn valid_granted_section_loads_unchanged() {
      let section = granted(SEED_A);

      assert_eq!(read(&section_json(&section)).product_analytics, section);
    }

    #[test]
    fn granted_section_with_any_invalid_value_recovers_to_undecided() {
      let invalid_sections = [
        ProductAnalyticsSettings {
          seed: None,
          ..granted(SEED_A)
        },
        ProductAnalyticsSettings {
          seed: Some(SEED_A.to_uppercase()),
          ..granted(SEED_A)
        },
        ProductAnalyticsSettings {
          seed: Some(SEED_A[..62].to_string()),
          ..granted(SEED_A)
        },
        ProductAnalyticsSettings {
          cohort_month: None,
          ..granted(SEED_A)
        },
        ProductAnalyticsSettings {
          cohort_month: Some("2026-13".to_string()),
          ..granted(SEED_A)
        },
        ProductAnalyticsSettings {
          reported_day: Some("2026-11-3".to_string()),
          ..granted(SEED_A)
        },
        ProductAnalyticsSettings {
          reported_month: Some("2026/11".to_string()),
          ..granted(SEED_A)
        },
        ProductAnalyticsSettings {
          consent_version: 0,
          ..granted(SEED_A)
        },
      ];

      for section in invalid_sections {
        assert_eq!(
          read(&section_json(&section)).product_analytics,
          ProductAnalyticsSettings::default(),
          "{section:?}"
        );
      }
    }

    #[test]
    fn declined_and_undecided_sections_never_keep_a_seed() {
      let declined = ProductAnalyticsSettings {
        consent: Consent::Declined,
        ..granted(SEED_A)
      };
      let undecided = ProductAnalyticsSettings {
        consent: Consent::Undecided,
        ..granted(SEED_A)
      };

      assert_eq!(
        read(&section_json(&declined)).product_analytics,
        ProductAnalyticsSettings {
          consent: Consent::Declined,
          consent_version: CURRENT_PRODUCT_ANALYTICS_CONSENT_VERSION,
          ..ProductAnalyticsSettings::default()
        }
      );
      assert_eq!(
        read(&section_json(&undecided)).product_analytics,
        ProductAnalyticsSettings::default()
      );
    }

    #[test]
    fn field_level_recovery_also_normalizes_the_section() {
      let mut settings = models::settings::Settings::default();
      let section = ProductAnalyticsSettings {
        consent: Consent::Declined,
        ..granted(SEED_A)
      };
      let input = format!(
        r#"{{"theme":"nonexistent_theme","productAnalytics":{}}}"#,
        serde_json::to_string(&section).unwrap()
      );

      settings.merge_from_json_str(&input).unwrap();

      assert_eq!(settings.product_analytics.consent, Consent::Declined);
      assert_eq!(settings.product_analytics.seed, None);
    }

    #[test]
    fn grant_from_undecided_starts_a_seed_and_cohort() {
      let mut settings = models::settings::Settings::default();
      let mut persisted = None;

      settings
        .set_product_analytics_consent_with(
          Decision::Granted,
          day("2026-11-07"),
          || Ok(SEED_A.to_string()),
          |next| {
            persisted = Some(next.product_analytics.clone());
            Ok(())
          },
        )
        .unwrap();

      let expected = ProductAnalyticsSettings {
        reported_day: None,
        reported_month: None,
        ..granted(SEED_A)
      };
      assert_eq!(settings.product_analytics, expected);
      assert_eq!(persisted, Some(expected));
    }

    #[test]
    fn decline_clears_seed_cohort_and_reported_periods() {
      let mut settings = settings_with(granted(SEED_A));

      settings
        .set_product_analytics_consent_with(
          Decision::Declined,
          day("2026-11-07"),
          || unreachable!("a decline never generates a seed"),
          |_| Ok(()),
        )
        .unwrap();

      assert_eq!(
        settings.product_analytics,
        ProductAnalyticsSettings {
          consent: Consent::Declined,
          consent_version: CURRENT_PRODUCT_ANALYTICS_CONSENT_VERSION,
          ..ProductAnalyticsSettings::default()
        }
      );
    }

    #[test]
    fn regrant_after_decline_is_a_new_installation() {
      let mut settings = settings_with(granted(SEED_A));
      settings
        .set_product_analytics_consent_with(
          Decision::Declined,
          day("2026-11-07"),
          || unreachable!(),
          |_| Ok(()),
        )
        .unwrap();

      settings
        .set_product_analytics_consent_with(
          Decision::Granted,
          day("2026-12-01"),
          || Ok(SEED_B.to_string()),
          |_| Ok(()),
        )
        .unwrap();

      assert_eq!(settings.product_analytics.seed.as_deref(), Some(SEED_B));
      assert_eq!(
        settings.product_analytics.cohort_month.as_deref(),
        Some("2026-12")
      );
    }

    #[test]
    fn renewal_keeps_seed_cohort_and_reported_periods() {
      let older = ProductAnalyticsSettings {
        consent_version: CURRENT_PRODUCT_ANALYTICS_CONSENT_VERSION - 1,
        ..granted(SEED_A)
      };

      let renewed = product_analytics_transition(
        &older,
        Decision::Granted,
        day("2027-01-15"),
        || unreachable!("a renewal keeps the seed"),
      )
      .unwrap();

      assert_eq!(renewed, Some(granted(SEED_A)));
    }

    /// A version 1 grant did not agree to the Data Categories, so upgrading
    /// must neither renew it nor discard its seed and cohort.
    #[test]
    fn a_version_1_grant_loads_unchanged_and_waits_for_renewal() {
      let version_1 = ProductAnalyticsSettings {
        consent_version: 1,
        ..granted(SEED_A)
      };

      let loaded = read(&section_json(&version_1)).product_analytics;

      assert_eq!(loaded, version_1);
      assert!(loaded.consent_version < CURRENT_PRODUCT_ANALYTICS_CONSENT_VERSION);
    }

    #[test]
    fn repeating_the_current_decision_does_not_write() {
      for (section, decision) in [
        (granted(SEED_A), Decision::Granted),
        (
          ProductAnalyticsSettings {
            consent: Consent::Declined,
            consent_version: CURRENT_PRODUCT_ANALYTICS_CONSENT_VERSION,
            ..ProductAnalyticsSettings::default()
          },
          Decision::Declined,
        ),
      ] {
        let mut settings = settings_with(section.clone());

        settings
          .set_product_analytics_consent_with(
            decision,
            day("2026-11-07"),
            || unreachable!(),
            |_| panic!("an unchanged decision must not write"),
          )
          .unwrap();

        assert_eq!(settings.product_analytics, section);
      }
    }

    #[test]
    fn failed_write_leaves_the_section_unchanged() {
      for (section, decision) in [
        (ProductAnalyticsSettings::default(), Decision::Granted),
        (granted(SEED_A), Decision::Declined),
      ] {
        let mut settings = settings_with(section.clone());

        let result = settings.set_product_analytics_consent_with(
          decision,
          day("2026-11-07"),
          || Ok(SEED_B.to_string()),
          |_| Err("write failed".to_string()),
        );

        assert_eq!(result, Err("write failed".to_string()));
        assert_eq!(settings.product_analytics, section);
      }
    }

    #[test]
    fn failed_seed_generation_does_not_grant() {
      let mut settings = models::settings::Settings::default();

      let result = settings.set_product_analytics_consent_with(
        Decision::Granted,
        day("2026-11-07"),
        || Err("no entropy".to_string()),
        |_| panic!("nothing to write without a seed"),
      );

      assert_eq!(result, Err("no entropy".to_string()));
      assert_eq!(
        settings.product_analytics,
        ProductAnalyticsSettings::default()
      );
    }

    #[test]
    fn reported_periods_are_written_into_a_granted_section() {
      let mut section = granted(SEED_A);
      section.reported_day = None;
      section.reported_month = None;
      let mut settings = settings_with(section.clone());
      let mut written = None;

      settings
        .set_product_analytics_reported_periods_with(
          Some(day("2026-11-07")),
          Some(day("2026-11-01")),
          |next| {
            written = Some(next.product_analytics.clone());
            Ok(())
          },
        )
        .unwrap();

      let expected = ProductAnalyticsSettings {
        reported_day: Some("2026-11-07".to_string()),
        reported_month: Some("2026-11".to_string()),
        ..section
      };
      assert_eq!(written, Some(expected.clone()));
      assert_eq!(settings.product_analytics, expected);
    }

    #[test]
    fn an_absent_reported_period_keeps_the_persisted_one() {
      let mut settings = settings_with(granted(SEED_A));

      settings
        .set_product_analytics_reported_periods_with(
          None,
          Some(day("2026-12-01")),
          |_| Ok(()),
        )
        .unwrap();

      assert_eq!(
        settings.product_analytics.reported_day.as_deref(),
        Some("2026-11-03")
      );
      assert_eq!(
        settings.product_analytics.reported_month.as_deref(),
        Some("2026-12")
      );
    }

    #[test]
    fn a_failed_reported_period_write_leaves_the_section_unchanged() {
      let mut settings = settings_with(granted(SEED_A));

      let result = settings.set_product_analytics_reported_periods_with(
        Some(day("2026-11-07")),
        None,
        |_| Err("write failed".to_string()),
      );

      assert_eq!(result, Err("write failed".to_string()));
      assert_eq!(settings.product_analytics, granted(SEED_A));
    }

    #[test]
    fn reported_periods_are_refused_without_a_grant() {
      for section in [
        ProductAnalyticsSettings::default(),
        ProductAnalyticsSettings {
          consent: Consent::Declined,
          consent_version: CURRENT_PRODUCT_ANALYTICS_CONSENT_VERSION,
          ..ProductAnalyticsSettings::default()
        },
      ] {
        let mut settings = settings_with(section.clone());

        let result = settings.set_product_analytics_reported_periods_with(
          Some(day("2026-11-07")),
          Some(day("2026-11-01")),
          |_| panic!("a section without a grant has no reported periods"),
        );

        assert!(result.is_err());
        assert_eq!(settings.product_analytics, section);
      }
    }

    #[test]
    fn generated_seeds_are_valid_and_distinct() {
      let first = generate_product_analytics_seed().unwrap();
      let second = generate_product_analytics_seed().unwrap();

      assert!(is_valid_seed(&first));
      assert!(is_valid_seed(&second));
      assert_ne!(first, second);
    }

    #[test]
    fn writes_preserve_core_owned_keys_beside_the_section() {
      let dir = TempDir::new().unwrap();
      let path = dir.path().join("settings.json");
      std::fs::write(
        &path,
        r#"{"hardwareArchive":{"enabled":false,"retentionDays":90},"futureKey":true}"#,
      )
      .unwrap();

      let value = write_app_settings_to(&settings_with(granted(SEED_A)), &path).unwrap();

      assert_eq!(
        value.pointer("/hardwareArchive/retentionDays"),
        Some(&serde_json::json!(90))
      );
      assert_eq!(value.get("futureKey"), Some(&serde_json::json!(true)));
      assert_eq!(
        value.pointer("/productAnalytics/consent"),
        Some(&serde_json::json!("granted"))
      );
      assert_eq!(
        value.pointer("/productAnalytics/cohortMonth"),
        Some(&serde_json::json!("2026-11"))
      );
    }
  }
}
