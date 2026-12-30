//! What a backup of the history holds beside the history (#3314).

use std::path::Path;

use chrono::Utc;
use hardviz_persistence::backup::BackupLabel;

use crate::{document, panels::Layout};

/// `settings` is the settings file, if it could be read.
pub fn label(settings: Option<&Path>, panels: &Layout) -> BackupLabel {
  let settings = settings.map_or(Ok(Default::default()), document::read);
  BackupLabel {
    app_version: env!("CARGO_PKG_VERSION").to_owned(),
    created_at: Utc::now(),
    settings: settings.unwrap_or_else(|error| {
      tracing::warn!(%error, "a backup without the settings");
      Default::default()
    }),
    panels: serde_json::to_value(panels).ok(),
  }
}

#[cfg(test)]
mod tests {
  use serde_json::json;

  use super::*;

  #[test]
  fn the_whole_settings_file_and_the_panels_are_in_a_backup() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("settings.json");
    let settings = json!({ "theme": "nebula", "fromALaterVersion": 1 });
    std::fs::write(&file, settings.to_string()).unwrap();
    let panels: Layout =
      serde_json::from_value(json!({ "order": ["power"], "hidden": [] })).unwrap();

    let label = label(Some(&file), &panels);
    assert_eq!(serde_json::Value::Object(label.settings), settings);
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
