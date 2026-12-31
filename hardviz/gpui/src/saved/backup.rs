//! What a backup of the history holds beside the history (#3314).

use std::{
  path::{Path, PathBuf},
  sync::mpsc,
};

use gpui::{App, Global};
use hardviz_core::settings::{HardwareArchiveSettings, RetentionDays};
use hardviz_persistence::backup::{BackupLabel, SettingsDocument};

use crate::{
  backend::{Backend, RestoreEnd},
  monitoring::panels::Layout,
  notices::history_problem,
  saved::{document, settings::Settings, view_state::ViewState},
  window::main_window,
};

/// `settings` is the settings file, if it could be read.
pub fn label(settings: Option<&Path>, panels: &Layout) -> BackupLabel {
  let settings = settings.map_or(Ok(Default::default()), document::read);
  BackupLabel {
    app_version: env!("CARGO_PKG_VERSION").to_owned(),
    created_at: crate::clock::now(),
    settings: settings.unwrap_or_else(|error| {
      tracing::warn!(%error, "a backup without the settings");
      Default::default()
    }),
    panels: serde_json::to_value(panels).ok(),
  }
}

pub fn current_label(cx: &App) -> BackupLabel {
  label(Settings::get(cx).file(), &ViewState::get(cx).panels())
}

/// How many days of history the app keeps with these settings. `None` keeps all.
pub fn retention(settings: &SettingsDocument) -> Option<u32> {
  let archive = settings.get("hardwareArchive").cloned();
  let archive: HardwareArchiveSettings = archive
    .and_then(|archive| serde_json::from_value(archive).ok())
    .unwrap_or_default();
  archive
    .scheduled_data_deletion
    .then_some(match archive.retention_days {
      RetentionDays::Chosen(days) => days,
      RetentionDays::Default(_) => HardwareArchiveSettings::NATIVE_DEFAULT_RETENTION_DAYS,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RestoreFailure {
  /// Nothing has changed.
  History,
  /// Nothing has changed: the history could not be opened at the start, but can be
  /// by now.
  HistoryUsable,
  /// The dialog about the history says what to do.
  Split,
  /// The history is the one of the backup, with the settings from before.
  Settings,
}

/// Gets the label of the backup when the restore that is under way has replaced the
/// history, and closes when it has not.
#[derive(Default)]
struct Underway(Option<mpsc::Receiver<BackupLabel>>);

impl Global for Underway {}

/// Replaces the history and the settings, and starts the app again: what runs now
/// holds the old settings and the old key for the identity of drives. Returns only
/// after a failure or on the way to the restart.
pub async fn restore(
  backup: PathBuf,
  cx: &mut gpui::AsyncApp,
) -> Result<(), RestoreFailure> {
  let restoring = cx.update(|cx| {
    let label = current_label(cx);
    let (sender, restored) = mpsc::channel();
    cx.set_global(Underway(Some(restored)));
    Backend::get(cx).restore_backup(backup, label, sender)
  });
  let end = restoring.settle().await;
  cx.update(|cx| {
    cx.set_global(Underway(None));
    let end = end.map_err(|error| {
      tracing::error!(%error, "could not restore a backup");
      RestoreFailure::History
    })?;
    let label = match end {
      RestoreEnd::Restored(label) => label,
      RestoreEnd::HistoryUsable => return Err(RestoreFailure::HistoryUsable),
      RestoreEnd::Split { folder, reason } => {
        history_problem::tell_split(folder, reason, cx);
        return Err(RestoreFailure::Split);
      }
    };
    apply(label, cx).map_err(|error| {
      tracing::error!(%error, "could not save the settings of a backup");
      RestoreFailure::Settings
    })?;
    main_window::restart_app(cx);
    Ok(())
  })
}

/// Waits for a restore that is under way when the app quits, because [`restore`] does
/// not go on then: the history of the backup would meet the settings from before.
pub fn finish_at_quit(cx: &mut App) {
  let restored = cx.default_global::<Underway>().0.take();
  let Some(label) = restored.and_then(|restored| restored.recv().ok()) else {
    return;
  };
  if let Err(error) = apply(label, cx) {
    tracing::error!(%error, "could not save the settings of a backup");
  }
}

fn apply(label: BackupLabel, cx: &mut App) -> Result<(), String> {
  Settings::get(cx).write_restored(label.settings)?;
  if let Some(panels) = label.panels {
    ViewState::restore_panels(panels, cx);
  }
  Ok(())
}

#[cfg(test)]
mod tests {
  use gpui::TestAppContext;
  use serde_json::{Value, json};

  use super::*;

  fn document(value: Value) -> SettingsDocument {
    serde_json::from_value(value).unwrap()
  }

  #[gpui::test]
  fn a_restore_writes_the_settings_and_the_panels(cx: &mut TestAppContext) {
    let folder = tempfile::tempdir().unwrap();
    let file = |name: &str| folder.path().join(name);
    let saved = |name| document::read::<Value>(&file(name)).unwrap();
    let current = json!({ "theme": "light", "elevatedStartupMode": true });
    std::fs::write(file("settings.json"), current.to_string()).unwrap();
    std::fs::write(
      file("store.json"),
      json!({ "display": "insights" }).to_string(),
    )
    .unwrap();
    cx.update(|cx| {
      cx.set_global(Settings::load(file("settings.json")));
      ViewState::load(Some(file("store.json")), cx);
      let mut label = current_label(cx);
      let panels = json!({ "order": ["power", "usage"], "hidden": ["usage"] });
      label.panels = Some(panels.clone());

      // A backup that was made without them.
      label.settings = Default::default();
      apply(label.clone(), cx).unwrap();
      assert_eq!(saved("settings.json"), current);
      let expected = json!({ "display": "insights", "performancePanels": panels });
      assert_eq!(saved("store.json"), expected);

      label.settings = document(json!({ "theme": "dark", "elevatedStartupMode": false }));
      apply(label, cx).unwrap();
      let expected = json!({ "theme": "dark", "elevatedStartupMode": true });
      assert_eq!(saved("settings.json"), expected);
    });
  }

  #[gpui::test]
  fn a_quit_waits_for_a_restore_and_saves_its_settings(cx: &mut TestAppContext) {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("settings.json");
    std::fs::write(&file, r#"{ "theme": "light" }"#).unwrap();
    let theme = || document::read::<Value>(&file).unwrap()["theme"].clone();
    cx.update(|cx| {
      cx.set_global(Settings::load(file.clone()));
      ViewState::load(None, cx);
      finish_at_quit(cx);

      // One that fails.
      let (sender, restored) = mpsc::channel();
      cx.set_global(Underway(Some(restored)));
      drop(sender);
      finish_at_quit(cx);
      assert_eq!(theme(), "light");

      let (sender, restored) = mpsc::channel();
      cx.set_global(Underway(Some(restored)));
      let mut label = current_label(cx);
      label.settings = document(json!({ "theme": "dark" }));
      let restoring = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(50));
        sender.send(label).unwrap();
      });
      finish_at_quit(cx);
      restoring.join().unwrap();
      assert_eq!(theme(), "dark");
    });
  }

  #[test]
  fn the_retention_of_a_backup_is_the_one_after_the_restart() {
    let days = |archive| retention(&document(json!({ "hardwareArchive": archive })));
    assert_eq!(retention(&Default::default()), Some(365));
    assert_eq!(days(json!({})), Some(365));
    assert_eq!(days(json!({ "retentionDays": 90 })), Some(90));
    let off = json!({ "retentionDays": 90, "scheduledDataDeletion": false });
    assert_eq!(days(off), None);
  }

  #[test]
  fn the_whole_settings_file_and_the_panels_are_in_a_backup() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("settings.json");
    let settings = json!({ "theme": "nebula", "fromALaterVersion": 1 });
    std::fs::write(&file, settings.to_string()).unwrap();
    let panels: Layout =
      serde_json::from_value(json!({ "order": ["power"], "hidden": [] })).unwrap();

    let label = label(Some(&file), &panels);
    assert_eq!(Value::Object(label.settings), settings);
    let restored: Layout = serde_json::from_value(label.panels.unwrap()).unwrap();
    assert_eq!(restored, panels);
  }

  /// The history is worth keeping without them.
  #[test]
  fn settings_that_cannot_be_read_do_not_prevent_a_backup() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("settings.json");
    std::fs::write(&file, "{ not json").unwrap();
    for settings in [Some(file.as_path()), None] {
      assert!(label(settings, &Layout::default()).settings.is_empty());
    }
  }
}
