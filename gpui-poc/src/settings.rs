//! Settings of the PoC itself. They live beside the PoC's own history and are
//! unrelated to the shipped app's `settings.json`.

use std::path::{Path, PathBuf};

use gpui::{App, Global};
use hardviz_core::settings::StorageHealthIdentitySettings;
use serde::{Deserialize, Serialize};

use crate::i18n::{Language, Text, saved_language};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ThemeChoice {
  #[default]
  System,
  Light,
  Dark,
  DarkPlus,
}

impl ThemeChoice {
  pub const ALL: [Self; 4] = [Self::System, Self::Light, Self::Dark, Self::DarkPlus];

  pub fn label(self) -> Text {
    match self {
      Self::System => Text::FollowSystem,
      Self::Light => Text::Light,
      Self::Dark => Text::Dark,
      Self::DarkPlus => Text::DarkPlus,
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

/// Retention choices in days.
pub const RETENTION_CHOICES: [u32; 4] = [30, 90, 365, 1095];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Values {
  /// `None` follows the OS language.
  #[serde(deserialize_with = "saved_language")]
  pub language: Option<Language>,
  pub theme: ThemeChoice,
  pub temperature_unit: TemperatureUnit,
  pub menu_expanded: bool,
  pub record_history: bool,
  pub retention_days: u32,
  /// Core's id of the GPU the live screen shows.
  pub selected_gpu: Option<String>,
  pub window: Option<Placement>,
  pub storage_health_identity: StorageHealthIdentitySettings,
}

/// Where the window was when it was closed, in logical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Placement {
  pub x: f32,
  pub y: f32,
  pub width: f32,
  pub height: f32,
  pub maximized: bool,
}

impl Default for Values {
  fn default() -> Self {
    Self {
      language: None,
      theme: ThemeChoice::default(),
      temperature_unit: TemperatureUnit::default(),
      menu_expanded: false,
      record_history: true,
      retention_days: 365,
      selected_gpu: None,
      window: None,
      storage_health_identity: StorageHealthIdentitySettings::default(),
    }
  }
}

pub struct Settings {
  values: Values,
  /// Where changes are written. `None` keeps them in memory: demo mode, or a
  /// file that exists but could not be read and must not be overwritten.
  path: Option<PathBuf>,
  os_language: Language,
  pub problem: Option<Text>,
}

impl Global for Settings {}

impl Settings {
  pub fn in_memory() -> Self {
    Self {
      values: Values::default(),
      path: None,
      os_language: Language::from_os(),
      problem: None,
    }
  }

  pub fn load(path: PathBuf) -> Self {
    let mut settings = Self::in_memory();
    match read(&path) {
      Ok(values) => {
        settings.values = values.unwrap_or_default();
        settings.path = Some(path);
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
    let mut values = self.values.clone();
    let created = values.storage_health_identity.ensure_hash_key();
    let stored = match created {
      Ok(true) => write(path, &values),
      Ok(false) => Ok(()),
      Err(error) => Err(error),
    };
    if let Err(error) = stored {
      tracing::error!(%error, "storage health identity is unavailable");
      return None;
    }
    self.values = values;
    self.values.storage_health_identity.hash_key_bytes().ok()
  }

  /// How long to keep history, or `None` when the file could not be read. The
  /// default must not stand in for the user's choice there: it would delete what
  /// they asked to keep.
  pub fn retention_days(&self) -> Option<u32> {
    self.path.as_ref().map(|_| self.values.retention_days)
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
      .map_or(Ok(()), |path| write(path, &next));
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

fn read(path: &Path) -> Result<Option<Values>, String> {
  match std::fs::read(path) {
    Ok(bytes) => serde_json::from_slice(&bytes)
      .map(Some)
      .map_err(|e| e.to_string()),
    Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
    Err(error) => Err(error.to_string()),
  }
}

/// Write beside the target and rename, so an interrupted write cannot leave a
/// truncated file.
fn write(path: &Path, values: &Values) -> Result<(), String> {
  let json = serde_json::to_vec_pretty(values).map_err(|e| e.to_string())?;
  let temporary = path.with_extension("json.tmp");
  std::fs::write(&temporary, json).map_err(|e| e.to_string())?;
  std::fs::rename(&temporary, path).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
  use super::*;

  fn directory(name: &str) -> PathBuf {
    let directory = std::env::temp_dir()
      .join(format!("hardviz-gpui-poc-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();
    directory
  }

  #[test]
  fn a_missing_file_gives_defaults_and_stays_writable() {
    let path = directory("missing").join("settings.json");
    let settings = Settings::load(path.clone());
    assert_eq!(settings.values(), &Values::default());
    assert_eq!(settings.path, Some(path));
    assert_eq!(settings.problem, None);
  }

  #[test]
  fn an_unreadable_file_is_never_overwritten() {
    let path = directory("broken").join("settings.json");
    std::fs::write(&path, "{ not json").unwrap();
    let mut settings = Settings::load(path.clone());
    assert_eq!(settings.path, None);
    assert_eq!(settings.problem, Some(Text::SettingsLoadFailed));
    assert_eq!(settings.storage_identity_key(), None);
    assert_eq!(settings.retention_days(), None);
    assert_eq!(std::fs::read_to_string(path).unwrap(), "{ not json");
  }

  #[test]
  fn the_storage_identity_survives_a_restart() {
    let path = directory("identity").join("settings.json");
    let _ = std::fs::remove_file(&path);
    let first = Settings::load(path.clone()).storage_identity_key();
    assert!(first.is_some());
    assert_eq!(Settings::load(path).storage_identity_key(), first);
  }

  #[test]
  fn an_older_file_without_newer_keys_keeps_its_values() {
    let path = directory("partial").join("settings.json");
    std::fs::write(
      &path,
      r#"{"temperatureUnit":"F","theme":"darkPlus","retentionDays":1095}"#,
    )
    .unwrap();
    let settings = Settings::load(path);
    assert_eq!(
      settings.values().temperature_unit,
      TemperatureUnit::Fahrenheit
    );
    assert_eq!(settings.values().theme, ThemeChoice::DarkPlus);
    assert!(settings.values().record_history);
    assert_eq!(settings.retention_days(), Some(1_095));
  }
}
