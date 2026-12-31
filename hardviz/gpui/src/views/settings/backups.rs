//! Saving the history and the settings to a file, and going back to one.

use std::path::PathBuf;

use chrono::{DateTime, Days, Local, Utc};
use gpui::{
  App, AppContext, Context, Entity, Global, IntoElement, ParentElement,
  PathPromptOptions, Render, SharedString, Styled, WeakEntity, Window, div,
};
use gpui_component::{
  Disableable, WindowExt,
  button::{Button, ButtonVariants},
  dialog::DialogFooter,
};
use hardviz_persistence::backup::BackupContents;

use super::row;
use crate::{
  appearance::theme::Palette,
  backend::{Backend, UnusableBackup},
  notices::history_problem,
  saved::{
    backup::{self, RestoreFailure},
    settings::Settings,
  },
  text::{
    format,
    i18n::{Text, language, message, t},
  },
  ui::parts::{announced_note, failure_note, note},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Work {
  /// The system shows its dialog for a file.
  Asking,
  BackingUp,
  Reading,
  Restoring,
}

impl Work {
  fn label(self) -> Option<Text> {
    match self {
      Self::Asking => None,
      Self::BackingUp => Some(Text::BackingUp),
      Self::Reading => Some(Text::ReadingBackup),
      Self::Restoring => Some(Text::Restoring),
    }
  }
}

enum Outcome {
  Saved(PathBuf),
  Failed(SharedString),
}

struct Shared(Entity<BackupSettings>);

impl Global for Shared {}

#[derive(Default)]
pub struct BackupSettings {
  /// One at a time, because each needs the whole history.
  work: Option<Work>,
  outcome: Option<Outcome>,
}

impl BackupSettings {
  /// The same one for every window. Closing to the tray removes the window, and the
  /// next one has to show what still runs or how it ended.
  pub fn shared(cx: &mut App) -> Entity<Self> {
    if let Some(Shared(shared)) = cx.try_global() {
      return shared.clone();
    }
    let shared = cx.new(|_| Self::default());
    cx.set_global(Shared(shared.clone()));
    shared
  }

  pub fn can_restore(&self, cx: &App) -> bool {
    let backend = Backend::get(cx);
    // A settings file that cannot be read is never written, so its values would not
    // fit the restored history.
    let has_settings = backend.is_demo() || Settings::get(cx).file().is_some();
    self.work.is_none() && has_settings
  }

  fn begin(&mut self, work: Work, cx: &mut Context<Self>) {
    self.work = Some(work);
    self.outcome = None;
    cx.notify();
  }

  fn end(&mut self, outcome: Option<Outcome>, cx: &mut Context<Self>) {
    self.work = None;
    self.outcome = outcome;
    cx.notify();
  }

  fn fail(&mut self, text: Text, cx: &mut Context<Self>) {
    self.end(Some(Outcome::Failed(t(cx, text).into())), cx);
  }

  fn back_up(&mut self, cx: &mut Context<Self>) {
    self.begin(Work::Asking, cx);
    let folder = std::env::home_dir().unwrap_or_default();
    let name = format!(
      "HardwareVisualizer-{}.hvbackup",
      crate::clock::local_now().format("%Y-%m-%d")
    );
    let chosen = cx.prompt_for_new_path(&folder, Some(&name));
    cx.spawn(async move |view, cx| {
      let file = match chosen.await {
        Ok(Ok(Some(file))) => file,
        Ok(Err(error)) => {
          tracing::error!(%error, "could not ask for a file");
          let _ = view.update(cx, |view, cx| view.fail(Text::BackupFailed, cx));
          return;
        }
        // Cancelled.
        Ok(Ok(None)) | Err(_) => {
          let _ = view.update(cx, |view, cx| view.end(None, cx));
          return;
        }
      };
      let making = cx.update(|cx| {
        let _ = view.update(cx, |view, cx| view.begin(Work::BackingUp, cx));
        Backend::get(cx).back_up(backup::current_label(cx), file.clone())
      });
      let made = making.settle().await;
      let _ = view.update(cx, |view, cx| match made {
        Ok(()) => view.end(Some(Outcome::Saved(file)), cx),
        Err(error) => {
          tracing::error!(%error, "could not make a backup");
          view.fail(Text::BackupFailed, cx);
        }
      });
    })
    .detach();
  }

  fn choose(&mut self, window: &Window, cx: &mut Context<Self>) {
    self.begin(Work::Asking, cx);
    let chosen = cx.prompt_for_paths(PathPromptOptions {
      files: true,
      directories: false,
      multiple: false,
      prompt: Some(t(cx, Text::Restore).into()),
    });
    cx.spawn_in(window, async move |view, cx| {
      let file = match chosen.await {
        Ok(Ok(Some(files))) => files.into_iter().next(),
        Ok(Err(error)) => {
          tracing::error!(%error, "could not ask for a file");
          let _ = view.update(cx, |view, cx| view.fail(Text::RestoreFailed, cx));
          return;
        }
        // Cancelled.
        Ok(Ok(None)) | Err(_) => None,
      };
      let opened = file
        .map(|file| view.update_in(cx, |view, window, cx| view.open(file, window, cx)));
      // Cancelled, or the window is gone.
      if !matches!(opened, Some(Ok(()))) {
        let _ = view.update(cx, |view, cx| view.end(None, cx));
      }
    })
    .detach();
  }

  /// Shows what is in `file` before anything is replaced.
  pub fn open(&mut self, file: PathBuf, window: &Window, cx: &mut Context<Self>) {
    self.begin(Work::Reading, cx);
    let reading = Backend::get(cx).read_backup(file.clone());
    cx.spawn_in(window, async move |view, cx| {
      let read = reading.settle().await.unwrap_or_else(|error| {
        tracing::error!(%error, "could not read a backup");
        Err(UnusableBackup::Unreadable)
      });
      let shown = view.update_in(cx, |view, window, cx| match read {
        Ok(contents) => {
          view.end(None, cx);
          confirm(cx.weak_entity(), file, &contents, window, cx);
        }
        Err(UnusableBackup::Newer(version)) => {
          let text = message::backup_newer(cx, version);
          view.end(Some(Outcome::Failed(text.into())), cx);
        }
        Err(UnusableBackup::Unreadable) => view.fail(Text::BackupUnusable, cx),
      });
      // Without a window there is nobody to ask.
      if shown.is_err() {
        let _ = view.update(cx, |view, cx| view.end(None, cx));
      }
    })
    .detach();
  }

  fn restore(&mut self, file: PathBuf, cx: &mut Context<Self>) {
    self.begin(Work::Restoring, cx);
    cx.spawn(async move |view, cx| {
      let failure = match backup::restore(file, cx).await {
        Ok(()) => return,
        Err(RestoreFailure::History) => Text::RestoreFailed,
        Err(RestoreFailure::HistoryUsable) => Text::RestoreNotNeeded,
        Err(RestoreFailure::Split) => Text::HistorySplitTitle,
        Err(RestoreFailure::Settings) => Text::RestoredWithoutSettings,
      };
      let _ = view.update(cx, |view, cx| view.fail(failure, cx));
    })
    .detach();
  }
}

/// What a restore of this backup does, in the words of the dialog.
fn consequences(contents: &BackupContents, now: DateTime<Utc>, cx: &App) -> String {
  let date = |at: DateTime<Utc>| {
    let at = at.with_timezone(&Local);
    at.format(language(cx).date_pattern()).to_string()
  };
  let made = &contents.label;
  let size = format::file_size(contents.bytes);
  let mut parts = vec![message::restore_made_by(
    cx,
    date(made.created_at),
    &made.app_version,
    size,
  )];
  parts.push(match &contents.recorded {
    Some(period) => message::restore_recorded(cx, date(period.first), date(period.last)),
    None => t(cx, Text::RestoreEmpty).to_owned(),
  });
  let replaced = if history_problem::exists(cx) {
    Text::RestoreKeepsUnopened
  } else {
    Text::RestoreKeepsCurrent
  };
  let (settings, days) = if made.settings.is_empty() {
    let current = backup::current_label(cx).settings;
    (Text::RestoreNoSettings, backup::retention(&current))
  } else {
    (Text::RestoreSettings, backup::retention(&made.settings))
  };
  parts.extend([replaced, settings].map(|text| t(cx, text).to_owned()));
  // The first thing the app does after the restart.
  let deletes_before = days
    .and_then(|days| now.checked_sub_days(Days::new(days.into())))
    .filter(|kept| contents.recorded.is_some_and(|period| period.first < *kept));
  if let Some(kept) = deletes_before {
    parts.push(message::restore_deletes(cx, date(kept)));
  }
  parts.join("\n\n")
}

fn confirm(
  view: WeakEntity<BackupSettings>,
  file: PathBuf,
  contents: &BackupContents,
  window: &mut Window,
  cx: &mut App,
) {
  let consequences = consequences(contents, crate::clock::now(), cx);
  window.open_alert_dialog(cx, move |dialog, _, cx| {
    let (view, file) = (view.clone(), file.clone());
    dialog
      .title(t(cx, Text::RestoreConfirm))
      .description(consequences.clone())
      .footer(
        DialogFooter::new()
          .child(
            Button::new("keep-history")
              .outline()
              .label(t(cx, Text::Cancel))
              .on_click(|_, window, cx| window.close_dialog(cx)),
          )
          .child(
            Button::new("restore-now")
              .danger()
              .label(t(cx, Text::RestoreAndRestart))
              .on_click(move |_, window, cx| {
                window.close_dialog(cx);
                let file = file.clone();
                let _ = view.update(cx, |view, cx| view.restore(file, cx));
              }),
          ),
      )
  });
}

impl Render for BackupSettings {
  fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
    let backend = Backend::get(cx);
    let has_archive = backend.has_archive();
    let is_busy = self.work.is_some();
    let buttons = div()
      .flex()
      .flex_wrap()
      .gap_3()
      .child(
        Button::new("restore-backup")
          .outline()
          .label(t(cx, Text::Restore))
          .disabled(!self.can_restore(cx))
          .on_click(cx.listener(|view, _, window, cx| view.choose(window, cx))),
      )
      .child(
        Button::new("back-up-now")
          .outline()
          .label(t(cx, Text::BackUpNow))
          .disabled(is_busy || !has_archive)
          .on_click(cx.listener(|view, _, _, cx| view.back_up(cx))),
      );
    const OUTCOME: &str = "backup-outcome";
    let line = match (&self.work, &self.outcome) {
      (Some(work), _) => {
        let label = work.label();
        label.map(|label| announced_note(OUTCOME, t(cx, label), cx).into_any_element())
      }
      (None, Some(Outcome::Saved(file))) => {
        let text = message::backed_up(cx, file.display());
        Some(announced_note(OUTCOME, text, cx).into_any_element())
      }
      (None, Some(Outcome::Failed(text))) => {
        Some(failure_note(OUTCOME, text.clone(), cx).into_any_element())
      }
      (None, None) => (!has_archive).then(|| {
        note(t(cx, Text::ArchiveUnavailable), cx)
          .text_color(Palette::get(cx).danger)
          .into_any_element()
      }),
    };
    row(Text::Backup, Some(Text::BackupHint), buttons, cx)
      .children(line.map(|line| div().w_full().child(line)))
  }
}

#[cfg(test)]
mod tests {
  use chrono::TimeDelta;
  use gpui::TestAppContext;
  use hardviz_persistence::backup::{BackupLabel, RecordedPeriod};
  use serde_json::json;

  use super::*;
  use crate::{backend::HistoryProblem, saved::view_state::ViewState};

  #[gpui::test]
  fn a_restore_warns_of_the_records_that_the_retention_deletes(cx: &mut TestAppContext) {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("settings.json");
    let days = |days: u32| json!({ "hardwareArchive": { "retentionDays": days } });
    std::fs::write(&file, days(30).to_string()).unwrap();
    let now = crate::clock::now();
    let contents = |days_recorded, settings| BackupContents {
      label: BackupLabel {
        app_version: "2.0.0".into(),
        created_at: now,
        settings: serde_json::from_value(settings).unwrap(),
        panels: None,
      },
      bytes: 1,
      recorded: Some(RecordedPeriod {
        first: now - TimeDelta::days(days_recorded),
        last: now,
      }),
    };
    cx.update(|cx| {
      cx.set_global(Settings::load(file));
      ViewState::load(None, cx);
      let warns = |contents| {
        consequences(&contents, now, cx).contains("further than the retention period")
      };
      assert!(warns(contents(91, days(90))));
      assert!(!warns(contents(89, days(90))));
      // Without settings in the backup, the 30 days of the current ones go on.
      assert!(warns(contents(31, json!({}))));
      assert!(!warns(contents(29, json!({}))));
      let says_replaced =
        |contents| consequences(&contents, now, cx).contains("settings are replaced too");
      assert!(says_replaced(contents(1, days(90))));
      assert!(!says_replaced(contents(1, json!({}))));
      let empty = BackupContents {
        recorded: None,
        ..contents(91, days(90))
      };
      let text = consequences(&empty, now, cx);
      assert!(text.contains("no recorded history") && !text.contains("deleted"));

      // Its files cannot be a backup.
      let kept = "stays in the data folder as a backup";
      assert!(text.contains(kept));
      let problem = HistoryProblem {
        error: String::new(),
        is_newer: false,
      };
      history_problem::start(Some(problem), cx);
      let text = consequences(&empty, now, cx);
      assert!(text.contains("hv-database-unopened") && !text.contains(kept));
    });
  }
}
