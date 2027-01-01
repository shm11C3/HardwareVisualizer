//! `settings.json`, in the format of HardwareVisualizer 1.x.

use std::path::{Path, PathBuf};

use chrono::{DateTime, Days, Utc};
use gpui::{App, Global};
use hardviz_core::settings::{CoreSettings, HardwareArchiveSettings, RetentionDays};
use hardviz_persistence::backup::{SettingsDocument, settings_after_restore};
use serde::{Deserialize, Serialize};

use crate::{
  appearance::{
    burn_in::Strength,
    transparency::{GlassBlur, WindowOpacity},
  },
  saved::{
    document::{self, or_default},
    view_state::ViewState,
  },
  text::i18n::{Language, Text},
  tray::widget::WidgetSettings,
};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ThemeChoice {
  #[default]
  System,
  Light,
  Dark,
  DarkPlus,
  Sky,
  Grove,
  Sunset,
  Nebula,
  Orbit,
  Cappuccino,
  Espresso,
}

impl ThemeChoice {
  pub const ALL: [Self; 11] = [
    Self::System,
    Self::Light,
    Self::Dark,
    Self::DarkPlus,
    Self::Sky,
    Self::Grove,
    Self::Sunset,
    Self::Nebula,
    Self::Orbit,
    Self::Cappuccino,
    Self::Espresso,
  ];

  pub fn label(self) -> Text {
    match self {
      Self::System => Text::FollowSystem,
      Self::Light => Text::Light,
      Self::Dark => Text::Dark,
      Self::DarkPlus => Text::DarkPlus,
      Self::Sky => Text::Sky,
      Self::Grove => Text::Grove,
      Self::Sunset => Text::Sunset,
      Self::Nebula => Text::Nebula,
      Self::Orbit => Text::Orbit,
      Self::Cappuccino => Text::Cappuccino,
      Self::Espresso => Text::Espresso,
    }
  }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TemperatureUnit {
  #[default]
  #[serde(rename = "C")]
  Celsius,
  #[serde(rename = "F")]
  Fahrenheit,
}

impl TemperatureUnit {
  pub const ALL: [Self; 2] = [Self::Celsius, Self::Fahrenheit];

  pub fn label(self) -> Text {
    match self {
      Self::Celsius => Text::Celsius,
      Self::Fahrenheit => Text::Fahrenheit,
    }
  }
}

/// In percent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImageOpacity(pub u8);

impl Default for ImageOpacity {
  fn default() -> Self {
    Self(50)
  }
}

/// The three loads that are drawn as lines in every part of the app.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Load {
  #[serde(alias = "CPU")]
  Cpu,
  Memory,
  #[serde(alias = "GPU")]
  Gpu,
}

impl Load {
  pub const ALL: [Self; 3] = [Self::Cpu, Self::Memory, Self::Gpu];

  pub fn name(self) -> &'static str {
    match self {
      Self::Cpu => "CPU",
      Self::Memory => "RAM",
      Self::Gpu => "GPU",
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PowerPart {
  Cpu,
  Gpu,
  /// The neural engine of Apple Silicon.
  Ane,
  Package,
}

/// The lines a graph draws. The legend shows and hides them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Lines<T>(Vec<T>);

impl<T: PartialEq> Lines<T> {
  pub fn contains(&self, line: &T) -> bool {
    self.0.contains(line)
  }

  pub fn toggle(&mut self, line: T) {
    if self.contains(&line) {
      self.0.retain(|shown| *shown != line);
    } else {
      self.0.push(line);
    }
  }
}

impl Default for Lines<Load> {
  fn default() -> Self {
    Self(Load::ALL.into())
  }
}

impl Default for Lines<PowerPart> {
  fn default() -> Self {
    Self(vec![PowerPart::Cpu, PowerPart::Gpu, PowerPart::Package])
  }
}

/// Pixels around the graphs of Monitor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct GraphMargin(u32);

impl Default for GraphMargin {
  fn default() -> Self {
    Self(32)
  }
}

impl GraphMargin {
  const STEP: u32 = 8;
  /// As in 1.x.
  const LARGEST: u32 = 200;

  pub fn pixels(self) -> u32 {
    self.0.min(Self::LARGEST)
  }

  /// `None` when there is no margin left.
  pub fn smaller(self) -> Option<Self> {
    let pixels = self.pixels();
    (pixels > 0).then(|| Self(pixels.saturating_sub(Self::STEP)))
  }

  pub fn larger(self) -> Option<Self> {
    let pixels = self.pixels();
    (pixels < Self::LARGEST).then(|| Self((pixels + Self::STEP).min(Self::LARGEST)))
  }
}

/// How a line gets from one reading to the next. The fourth style of 1.x drew a
/// short peak too low, so it reads as the default.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum LineStyle {
  #[default]
  #[serde(rename = "default")]
  Curved,
  #[serde(rename = "step")]
  Steps,
  #[serde(rename = "linear")]
  Straight,
}

impl LineStyle {
  pub const ALL: [Self; 3] = [Self::Curved, Self::Steps, Self::Straight];

  pub fn label(self) -> Text {
    match self {
      Self::Curved => Text::LineCurved,
      Self::Steps => Text::LineSteps,
      Self::Straight => Text::LineStraight,
    }
  }
}

/// The colors of the lines as red, green and blue.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GraphColors {
  cpu: [u8; 3],
  memory: [u8; 3],
  gpu: [u8; 3],
}

impl Default for GraphColors {
  /// 1.x saves these for everyone, so they mean that nothing was chosen.
  fn default() -> Self {
    Self {
      cpu: [75, 192, 192],
      memory: [255, 99, 132],
      gpu: [255, 206, 86],
    }
  }
}

impl GraphColors {
  fn get(&self, load: Load) -> [u8; 3] {
    match load {
      Load::Cpu => self.cpu,
      Load::Memory => self.memory,
      Load::Gpu => self.gpu,
    }
  }

  /// `None` leaves the color to the theme.
  pub fn chosen(&self, load: Load) -> Option<[u8; 3]> {
    let color = self.get(load);
    (color != Self::default().get(load)).then_some(color)
  }

  pub fn set(&mut self, load: Load, color: [u8; 3]) {
    match load {
      Load::Cpu => self.cpu = color,
      Load::Memory => self.memory = color,
      Load::Gpu => self.gpu = color,
    }
  }
}

/// Which readings the user does not want to set up, by the keys of Core.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Guidance {
  pub acknowledged_keys: Vec<String>,
}

/// Whether other programs of this user may read the data of the app, and which text
/// the user agreed to for that.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ExternalAccessSettings {
  pub enabled: bool,
  confirmed_version: u32,
}

impl ExternalAccessSettings {
  /// Raise it when the text names something new, so that the user is asked again.
  const CURRENT_VERSION: u32 = 1;

  pub fn confirmed() -> Self {
    Self {
      enabled: true,
      confirmed_version: Self::CURRENT_VERSION,
    }
  }

  pub fn is_confirmed(self) -> bool {
    self.confirmed_version >= Self::CURRENT_VERSION
  }

  pub fn is_on(self) -> bool {
    self.enabled && self.is_confirmed()
  }
}

/// A saved value this app does not know, such as a theme of a later version, reads
/// as the default and stays in the file until the user picks another one.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Values {
  /// `None` until the user chooses one: the app follows the OS language.
  #[serde(deserialize_with = "or_default")]
  pub language: Option<Language>,
  #[serde(deserialize_with = "or_default")]
  pub theme: ThemeChoice,
  #[serde(deserialize_with = "or_default")]
  pub temperature_unit: TemperatureUnit,
  #[serde(deserialize_with = "or_default")]
  pub close_to_tray: bool,
  /// Until then, closing the window asks.
  #[serde(deserialize_with = "or_default")]
  pub close_to_tray_choice_made: bool,
  /// Windows only.
  #[serde(deserialize_with = "or_default")]
  pub elevated_startup_mode: bool,
  #[serde(deserialize_with = "or_default")]
  pub external_component_guidance: Guidance,
  #[serde(deserialize_with = "or_default")]
  pub transparent_ui: bool,
  #[serde(deserialize_with = "or_default")]
  pub window_opacity: WindowOpacity,
  #[serde(deserialize_with = "or_default")]
  pub glass_blur: GlassBlur,
  /// The id of a picture in [`crate::appearance::pictures`].
  #[serde(deserialize_with = "or_default")]
  pub selected_background_img: Option<String>,
  #[serde(deserialize_with = "or_default")]
  pub background_img_opacity: ImageOpacity,
  /// `None` until the user changes it here. See [`shows_screen_titles`].
  #[serde(deserialize_with = "or_default")]
  pub show_screen_titles: Option<bool>,
  #[serde(deserialize_with = "or_default")]
  pub burn_in_shift: bool,
  #[serde(deserialize_with = "or_default")]
  pub burn_in_shift_preset: Strength,
  /// Moves only while nobody uses the window.
  #[serde(deserialize_with = "or_default")]
  pub burn_in_shift_idle_only: bool,
  #[serde(deserialize_with = "or_default")]
  pub line_graph_color: GraphColors,
  #[serde(deserialize_with = "or_default")]
  pub line_graph_fill: bool,
  #[serde(deserialize_with = "or_default")]
  pub line_graph_type: LineStyle,
  /// Every load in the same graph, or a graph for each.
  #[serde(deserialize_with = "or_default")]
  pub line_graph_mix: bool,
  #[serde(deserialize_with = "or_default")]
  pub graph_margin_px: GraphMargin,
  #[serde(deserialize_with = "or_default")]
  pub display_targets: Lines<Load>,
  #[serde(deserialize_with = "or_default")]
  pub power_display_targets: Lines<PowerPart>,
  #[serde(deserialize_with = "or_default")]
  pub tray_widget: WidgetSettings,
  #[serde(deserialize_with = "or_default")]
  pub external_access: ExternalAccessSettings,
  /// Core reads and writes its own sections.
  #[serde(skip)]
  pub core: CoreSettings,
}

impl Values {
  pub fn set_close_to_tray(&mut self, close_to_tray: bool) {
    self.close_to_tray = close_to_tray;
    self.close_to_tray_choice_made = true;
  }

  /// Turning it off forgets the meter, as in 1.x: it may be given away.
  pub fn set_room_sensor(&mut self, enabled: bool) {
    let sensors = &mut self.core.environmental_sensors;
    sensors.switchbot_meter_enabled = enabled;
    if !enabled {
      sensors.switchbot_meter_device = None;
    }
  }

  /// How many days of history are kept. `None` keeps everything.
  pub fn retention(&self) -> Option<u32> {
    let archive = &self.core.hardware_archive;
    archive
      .scheduled_data_deletion
      .then(|| archive.retention_days.days())
  }

  pub fn set_retention(&mut self, days: Option<u32>) {
    let archive = &mut self.core.hardware_archive;
    archive.scheduled_data_deletion = days.is_some();
    if let Some(days) = days {
      archive.retention_days = RetentionDays::Chosen(days);
    }
  }
}

impl Default for Values {
  fn default() -> Self {
    let mut core = CoreSettings::default();
    core.hardware_archive.retention_days =
      RetentionDays::Default(HardwareArchiveSettings::NATIVE_DEFAULT_RETENTION_DAYS);
    Self {
      language: None,
      theme: ThemeChoice::default(),
      temperature_unit: TemperatureUnit::default(),
      close_to_tray: false,
      close_to_tray_choice_made: false,
      elevated_startup_mode: false,
      external_component_guidance: Guidance::default(),
      transparent_ui: false,
      window_opacity: WindowOpacity::default(),
      glass_blur: GlassBlur::default(),
      selected_background_img: None,
      background_img_opacity: ImageOpacity::default(),
      show_screen_titles: None,
      burn_in_shift: false,
      burn_in_shift_preset: Strength::default(),
      burn_in_shift_idle_only: true,
      line_graph_color: GraphColors::default(),
      line_graph_fill: true,
      line_graph_type: LineStyle::default(),
      line_graph_mix: true,
      graph_margin_px: GraphMargin::default(),
      display_targets: Lines::default(),
      power_display_targets: Lines::default(),
      tray_widget: WidgetSettings::default(),
      external_access: ExternalAccessSettings::default(),
      core,
    }
  }
}

pub struct Settings {
  values: Values,
  /// Where changes are written. `None` keeps them in memory: demo mode, or a
  /// file that exists but could not be read and must not be overwritten.
  path: Option<PathBuf>,
  os_language: Language,
  /// From when on this start of the app has kept the history. `None` when it
  /// deleted nothing.
  history_kept_since: Option<DateTime<Utc>>,
  pub problem: Option<Text>,
}

impl Global for Settings {}

/// Until the user changes it here, as it was in 1.x, which keeps it with the view.
pub fn shows_screen_titles(cx: &App) -> bool {
  let chosen = Settings::get(cx).values().show_screen_titles;
  chosen.unwrap_or_else(|| !ViewState::get(cx).hid_titles_in_1_x())
}

impl Settings {
  pub fn in_memory() -> Self {
    Self {
      values: Values::default(),
      path: None,
      // Tests compare English texts, whatever this machine speaks.
      os_language: if cfg!(test) {
        Language::En
      } else {
        Language::from_os()
      },
      history_kept_since: None,
      problem: None,
    }
  }

  pub fn load(path: PathBuf) -> Self {
    let mut settings = Self::in_memory();
    match load(&path) {
      Ok(values) => {
        settings.values = values;
        settings.path = Some(path);
        settings.history_kept_since = settings
          .delete_after()
          .and_then(|days| crate::clock::now().checked_sub_days(Days::new(days.into())));
      }
      Err(error) => {
        tracing::error!(%error, "settings file is unreadable; leaving it untouched");
        settings.problem = Some(Text::SettingsLoadFailed);
      }
    }
    settings
  }

  /// The key that keeps a drive's identity stable between runs, creating it on
  /// first use. `None` when it cannot be stored: recording drives under a key
  /// that changes every run would list every drive again on each start.
  pub fn storage_identity_key(&mut self) -> Option<[u8; 32]> {
    let path = self.path.as_ref()?;
    let mut core = self.values.core.clone();
    let stored = match core.ensure_storage_health_identity_key() {
      Ok(true) => {
        document::update(path, |document| core.merge_identity_into_document(document))
      }
      Ok(false) => Ok(()),
      Err(error) => Err(error),
    };
    if let Err(error) = stored {
      tracing::error!(%error, "storage health identity is unavailable");
      return None;
    }
    self.values.core = core;
    let identity = &self.values.core.storage_health_identity;
    identity.hash_key_bytes().ok()
  }

  /// The age in days at which history is deleted. `None` deletes nothing, also
  /// when the file could not be read: the default would delete what the user
  /// asked to keep.
  pub fn delete_after(&self) -> Option<u32> {
    self.path.as_ref().and_then(|_| self.values.retention())
  }

  /// A change of the retention period deletes nothing before the next start, and it
  /// brings nothing back.
  pub fn history_kept_since(&self) -> Option<DateTime<Utc>> {
    self.history_kept_since
  }

  /// `None` when changes are not saved.
  pub fn file(&self) -> Option<&Path> {
    self.path.as_deref()
  }

  /// Writes the settings of a backup for the next start. This run goes on with its
  /// own. A backup that was made without settings changes nothing.
  pub fn write_restored(&self, backup: SettingsDocument) -> Result<(), String> {
    let Some(path) = self.path.as_deref().filter(|_| !backup.is_empty()) else {
      return Ok(());
    };
    document::update(path, |document| {
      *document = settings_after_restore(document, backup);
      Ok(())
    })
  }

  pub fn values(&self) -> &Values {
    &self.values
  }

  pub fn language(&self) -> Language {
    self.values.language.unwrap_or(self.os_language)
  }

  pub fn get(cx: &App) -> &Self {
    cx.global::<Self>()
  }

  /// The user has read what went wrong.
  pub fn dismiss_problem(cx: &mut App) {
    cx.global_mut::<Self>().problem = None;
    cx.refresh_windows();
  }

  /// Apply one change. A change that cannot be written is not kept, so the UI
  /// never shows a value the next start would lose.
  pub fn update(cx: &mut App, change: impl FnOnce(&mut Values)) {
    let settings = cx.global_mut::<Self>();
    let mut next = settings.values.clone();
    change(&mut next);
    if next == settings.values {
      return;
    }
    let written = settings
      .path
      .as_ref()
      .map_or(Ok(()), |path| save(path, &settings.values, &next));
    match written {
      Ok(()) => {
        settings.values = next;
        if settings.problem == Some(Text::SettingWriteFailed) {
          settings.problem = None;
        }
      }
      Err(error) => {
        tracing::error!(%error, "could not write settings");
        settings.problem = Some(Text::SettingWriteFailed);
      }
    }
    cx.refresh_windows();
  }
}

fn load(path: &Path) -> Result<Values, String> {
  let mut values: Values = document::read(path)?;
  values.core = CoreSettings::load_from_path_with_retention_default(
    path,
    HardwareArchiveSettings::NATIVE_DEFAULT_RETENTION_DAYS,
  )?;
  Ok(values)
}

fn save(path: &Path, saved: &Values, next: &Values) -> Result<(), String> {
  document::update(path, |document| {
    document::merge_changes(document, saved, next)?;
    document::merge_changes(document, &saved.core, &next.core)
  })
}

#[cfg(test)]
mod tests {
  use gpui::TestAppContext;
  use serde_json::Value;
  use tempfile::TempDir;

  use super::*;

  /// The file is not there yet. The folder goes away with the first value.
  fn settings_file() -> (TempDir, PathBuf) {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("settings.json");
    (folder, path)
  }

  #[test]
  fn a_missing_file_gives_defaults_and_stays_writable() {
    let (_folder, path) = settings_file();
    let settings = Settings::load(path.clone());
    assert_eq!(settings.values(), &Values::default());
    assert_eq!(settings.path, Some(path));
    assert_eq!(settings.problem, None);
  }

  #[test]
  fn an_unreadable_file_is_never_overwritten() {
    let (_folder, path) = settings_file();
    std::fs::write(&path, "{ not json").unwrap();
    let mut settings = Settings::load(path.clone());
    assert_eq!(settings.path, None);
    assert_eq!(settings.problem, Some(Text::SettingsLoadFailed));
    assert_eq!(settings.storage_identity_key(), None);
    assert_eq!(settings.delete_after(), None);
    assert_eq!(std::fs::read_to_string(path).unwrap(), "{ not json");
  }

  #[test]
  fn only_a_color_that_differs_from_the_one_of_1_x_was_chosen() {
    let (_folder, path) = saved_by_1_x();
    let mut colors = Settings::load(path).values.line_graph_color;
    assert_eq!(
      Load::ALL.map(|load| colors.chosen(load)),
      [None, None, Some([10, 20, 30])]
    );
    colors.set(Load::Cpu, [1, 2, 3]);
    assert_eq!(colors.chosen(Load::Cpu), Some([1, 2, 3]));
  }

  #[test]
  fn the_margin_moves_in_steps_between_none_and_the_largest_of_1_x() {
    let margin = GraphMargin(5);
    assert_eq!(margin.smaller(), Some(GraphMargin(0)));
    assert_eq!(GraphMargin(0).smaller(), None);
    assert_eq!(GraphMargin(195).larger(), Some(GraphMargin(200)));
    assert_eq!(GraphMargin(200).larger(), None);
    assert_eq!(GraphMargin(900).pixels(), 200);
    assert_eq!(GraphMargin(900).smaller(), Some(GraphMargin(192)));
  }

  #[test]
  fn the_lines_of_1_x_are_shown_and_can_be_changed() {
    let (_folder, path) = saved_by_1_x();
    let mut values = Settings::load(path).values;
    assert_eq!(values.line_graph_type, LineStyle::Curved);
    assert_eq!(values.display_targets, Lines(vec![Load::Cpu, Load::Gpu]));
    let power = &mut values.power_display_targets;
    assert_eq!(*power, Lines(vec![PowerPart::Cpu, PowerPart::Ane]));
    power.toggle(PowerPart::Cpu);
    power.toggle(PowerPart::Package);
    assert_eq!(*power, Lines(vec![PowerPart::Ane, PowerPart::Package]));
  }

  #[test]
  fn the_storage_identity_survives_a_restart() {
    let (_folder, path) = settings_file();
    let first = Settings::load(path.clone()).storage_identity_key();
    assert!(first.is_some());
    assert_eq!(Settings::load(path).storage_identity_key(), first);
  }

  /// What 1.14.0 saves, shortened.
  const SAVED_BY_1_X: &str = r#"{
    "version": "1.14.0",
    "language": "ja",
    "theme": "nebula",
    "temperatureUnit": "F",
    "closeToTray": true,
    "burnInShift": true,
    "burnInShiftMode": "drift",
    "burnInShiftPreset": "balanced",
    "burnInShiftOptions": { "intervalMs": 5000 },
    "trayWidget": {
      "enabled": true,
      "metricOrder": ["gpu", "cpu", "gpu-temp"],
      "visibleMetrics": ["cpu", "gpu"],
      "updateIntervalSecs": 2,
      "laterChoice": 1
    },
    "lineGraphColor": { "cpu": [75, 192, 192], "gpu": [10, 20, 30] },
    "lineGraphType": "basis",
    "displayTargets": ["cpu", "gpu"],
    "powerDisplayTargets": ["cpu", "ane"],
    "hardwareArchive": {
      "enabled": false,
      "scheduledDataDeletion": false,
      "retentionDays": 90,
      "laterPolicy": 1
    },
    "storageHealth": { "enabled": "no", "retentionDays": 400, "laterPolicy": 1 },
    "environmentalSensors": { "switchbotMeterEnabled": true, "laterVendor": 1 }
  }"#;

  fn saved_by_1_x() -> (TempDir, PathBuf) {
    let (folder, path) = settings_file();
    std::fs::write(&path, SAVED_BY_1_X).unwrap();
    (folder, path)
  }

  fn document(path: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
  }

  /// Saves `change` the way [`Settings::update`] does.
  fn change(path: &Path, change: impl FnOnce(&mut Values)) {
    let saved = load(path).unwrap();
    let mut next = saved.clone();
    change(&mut next);
    save(path, &saved, &next).unwrap();
  }

  #[test]
  fn the_settings_of_1_x_are_used() {
    let (_folder, path) = saved_by_1_x();
    let settings = Settings::load(path);
    let values = settings.values();
    assert_eq!(settings.language().code(), "ja");
    assert_eq!(values.theme, ThemeChoice::Nebula);
    assert_eq!(values.temperature_unit, TemperatureUnit::Fahrenheit);
    assert!(values.burn_in_shift && values.burn_in_shift_idle_only);
    assert_eq!(values.burn_in_shift_preset, Strength::Balanced);
    assert!(!values.core.hardware_archive.enabled);
    assert_eq!(settings.delete_after(), None);
  }

  #[test]
  fn a_change_leaves_everything_else_as_it_was() {
    let (_folder, path) = saved_by_1_x();
    let mut expected = document(&path);
    change(&path, |values| {
      values.temperature_unit = TemperatureUnit::Celsius;
    });
    expected["temperatureUnit"] = "C".into();
    assert_eq!(document(&path), expected);

    change(&path, |values| values.tray_widget.update_interval_secs = 5);
    expected["trayWidget"]["updateIntervalSecs"] = 5.into();
    assert_eq!(document(&path), expected);

    change(&path, |values| values.set_retention(Some(30)));
    let archive = &mut expected["hardwareArchive"];
    archive["retentionDays"] = 30.into();
    archive["scheduledDataDeletion"] = true.into();
    assert_eq!(document(&path), expected);
    assert_eq!(Settings::load(path).delete_after(), Some(30));
  }

  #[gpui::test]
  fn a_new_retention_period_counts_from_the_next_start(cx: &mut TestAppContext) {
    let (_folder, path) = settings_file();
    let kept_days = |settings: &Settings| {
      let since = settings.history_kept_since()?;
      Some((crate::clock::now() - since).num_days())
    };
    cx.update(|cx| {
      cx.set_global(Settings::load(path.clone()));
      Settings::update(cx, |values| values.set_retention(Some(30)));
      assert_eq!(kept_days(Settings::get(cx)), Some(365));

      cx.set_global(Settings::load(path.clone()));
      Settings::update(cx, |values| values.set_retention(None));
      assert_eq!(kept_days(Settings::get(cx)), Some(30));
    });
    assert_eq!(kept_days(&Settings::load(path)), None);
  }

  #[test]
  fn turning_the_room_sensor_off_forgets_the_meter() {
    let (_folder, path) = saved_by_1_x();
    let mut expected = document(&path);
    change(&path, |values| {
      let sensors = &mut values.core.environmental_sensors;
      sensors.switchbot_meter_device = Some("d051fa0f2cd0".into());
    });
    let sensors = &mut expected["environmentalSensors"];
    sensors["switchbotMeterDevice"] = "d051fa0f2cd0".into();
    assert_eq!(document(&path), expected);

    change(&path, |values| values.set_room_sensor(false));
    let sensors = &load(&path).unwrap().core.environmental_sensors;
    assert!(!sensors.switchbot_meter_enabled);
    assert_eq!(sensors.switchbot_meter_device, None);
  }

  #[test]
  fn following_the_system_language_removes_the_saved_one() {
    let (_folder, path) = saved_by_1_x();
    change(&path, |values| values.language = None);
    assert_eq!(document(&path).get("language"), None);
  }

  #[test]
  fn an_invalid_value_does_not_take_the_others_with_it() {
    let (_folder, path) = settings_file();
    std::fs::write(
      &path,
      r#"{"language":"tlh","theme":"unheard-of","temperatureUnit":"F"}"#,
    )
    .unwrap();
    let settings = Settings::load(path);
    assert_eq!(settings.problem, None);
    assert_eq!(settings.values().language, None);
    assert_eq!(settings.values().theme, ThemeChoice::System);
    assert_eq!(
      settings.values().temperature_unit,
      TemperatureUnit::Fahrenheit
    );
  }

  #[test]
  fn an_invalid_retention_does_not_turn_deletion_on() {
    let (_folder, path) = settings_file();
    std::fs::write(
      &path,
      r#"{"hardwareArchive":{"scheduledDataDeletion":false,"retentionDays":"long"}}"#,
    )
    .unwrap();
    assert_eq!(Settings::load(path).delete_after(), None);
  }

  #[test]
  fn a_first_start_saves_nothing_but_the_drive_identity() {
    let (_folder, path) = settings_file();
    let mut settings = Settings::load(path.clone());
    assert!(settings.storage_identity_key().is_some());
    assert_eq!(settings.delete_after(), Some(365));
    let saved = document(&path);
    let keys: Vec<_> = saved.as_object().unwrap().keys().collect();
    assert_eq!(keys, ["storageHealthIdentity"]);
  }
}
