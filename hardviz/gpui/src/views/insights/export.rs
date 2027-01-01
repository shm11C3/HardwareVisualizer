//! Saving the recorded minutes of the period on screen for a spreadsheet.

use std::path::PathBuf;

use chrono::{DateTime, Local, Utc};
use gpui::{
  App, Context, Entity, Global, IntoElement, ParentElement, Render, SharedString, Styled,
  Task, Window, div, prelude::*, px,
};
use gpui_component::{Disableable, Sizable, WindowExt, button::Button};
use hardviz_persistence::archive_export::ArchiveExportKind;
use tokio::task::AbortHandle;

use super::Passing;
use crate::{
  appearance::theme::Palette,
  backend::Backend,
  insights::history::{Period, Range, Selection},
  text::i18n::{Text, language, message, t},
  ui::parts::{announced_note, note, numeric},
};

/// How many rows Excel shows, without the one for the names of the columns.
const SPREADSHEET_ROWS: u64 = (1 << 20) - 1;

fn label(kind: ArchiveExportKind) -> Text {
  match kind {
    ArchiveExportKind::Hardware => Text::ExportHardware,
    ArchiveExportKind::Gpu => Text::ExportGpu,
    ArchiveExportKind::Fan => Text::ExportFan,
    ArchiveExportKind::Ambient => Text::ExportAmbient,
    ArchiveExportKind::Process => Text::ExportProcess,
  }
}

/// The same in every language, so that files sort and scripts find them.
fn file_name(kind: ArchiveExportKind, range: Range) -> String {
  let kind = match kind {
    ArchiveExportKind::Hardware => "hardware",
    ArchiveExportKind::Gpu => "gpu",
    ArchiveExportKind::Fan => "fans",
    ArchiveExportKind::Ambient => "room",
    ArchiveExportKind::Process => "processes",
  };
  let time = |at: DateTime<Utc>| at.with_timezone(&Local).format("%Y%m%d-%H%M");
  let (start, end) = (time(range.start), time(range.end));
  format!("HardwareVisualizer-{kind}-{start}-{end}.csv")
}

enum Outcome {
  Saved { file: PathBuf, rows: u64 },
  Failed,
}

struct Writing {
  handle: AbortHandle,
  is_cancelled: bool,
}

/// `selection` is the period on screen.
pub fn open(selection: Selection, window: &mut Window, cx: &mut App) {
  let form = ExportForm::shared(cx);
  form.update(cx, |form, _| form.selection = selection);
  let dialog = window.open_dialog(cx, move |dialog, _, cx| {
    dialog
      .title(t(cx, Text::ExportCsv))
      .w(px(560.))
      .child(form.clone())
  });
  cx.set_global(Passing(window.window_handle().window_id(), dialog));
}

struct Shared(Entity<ExportForm>);

impl Global for Shared {}

/// Goes on with a file while the dialog is closed.
pub struct ExportForm {
  selection: Selection,
  /// One at a time.
  saving: Option<Task<()>>,
  /// A file is being written, not only asked for.
  writing: Option<Writing>,
  outcome: Option<Outcome>,
  /// Of the outcome, so that the same words are read out again.
  number: usize,
}

impl ExportForm {
  /// The same one for every window. Closing to the tray removes the window, and the
  /// next one has to show what still runs or how it ended.
  pub fn shared(cx: &mut App) -> Entity<Self> {
    if let Some(Shared(shared)) = cx.try_global() {
      return shared.clone();
    }
    let shared = cx.new(|_| Self::new());
    cx.set_global(Shared(shared.clone()));
    shared
  }

  fn new() -> Self {
    Self {
      selection: Selection::Latest(Period::default()),
      saving: None,
      writing: None,
      outcome: None,
      number: 0,
    }
  }

  /// With the dates, which the charts leave out of a short period.
  fn period(&self, cx: &App) -> String {
    let range = self.selection.resolve(crate::clock::now());
    let pattern = format!("{} %H:%M", language(cx).date_pattern());
    let [start, end] =
      [range.start, range.end].map(|time| time.with_timezone(&Local).format(&pattern));
    format!("{start} – {end}")
  }

  fn save(&mut self, kind: ArchiveExportKind, cx: &mut Context<Self>) {
    let range = self.selection.resolve(crate::clock::now());
    let folder = std::env::home_dir().unwrap_or_default();
    let chosen = cx.prompt_for_new_path(&folder, Some(&file_name(kind, range)));
    self.outcome = None;
    self.saving = Some(cx.spawn(async move |this, cx| {
      let outcome = match chosen.await {
        Ok(Ok(Some(file))) => {
          let export = cx.update(|cx| {
            let export = Backend::get(cx).export_csv(kind, range, file.clone());
            let _ = this.update(cx, |this, cx| {
              this.writing = Some(Writing {
                handle: export.abort_handle(),
                is_cancelled: false,
              });
              cx.notify();
            });
            export
          });
          export
            .settle()
            .await
            .map(|rows| Outcome::Saved { file, rows })
        }
        Ok(Err(error)) => Err(error.to_string()),
        // Cancelled.
        Ok(Ok(None)) | Err(_) => {
          let _ = this.update(cx, |this, cx| this.end(None, cx));
          return;
        }
      };
      let _ = this.update(cx, |this, cx| {
        let is_cancelled = this.writing.as_ref().is_some_and(|it| it.is_cancelled);
        let outcome = match outcome {
          Ok(saved) => Some(saved),
          Err(_) if is_cancelled => None,
          Err(error) => {
            tracing::error!(%error, "could not save the history as CSV");
            Some(Outcome::Failed)
          }
        };
        this.end(outcome, cx);
      });
    }));
    cx.notify();
  }

  /// The file may be complete by now. Then the export ends as saved.
  fn cancel(&mut self) {
    if let Some(writing) = &mut self.writing {
      writing.is_cancelled = true;
      writing.handle.abort();
    }
  }

  fn end(&mut self, outcome: Option<Outcome>, cx: &mut Context<Self>) {
    self.saving = None;
    self.writing = None;
    self.outcome = outcome;
    self.number += 1;
    cx.notify();
  }
}

#[cfg(test)]
impl ExportForm {
  pub fn saved_rows(&self) -> Option<u64> {
    match self.outcome {
      Some(Outcome::Saved { rows, .. }) => Some(rows),
      _ => None,
    }
  }

  fn is_written(&self) -> bool {
    let writing = self.writing.as_ref();
    writing.is_some_and(|writing| writing.handle.is_finished())
  }
}

impl Render for ExportForm {
  fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
    let buttons = ArchiveExportKind::ALL.map(|kind| {
      Button::new(("export-kind", kind as usize))
        .outline()
        .small()
        .label(t(cx, label(kind)))
        .disabled(self.saving.is_some())
        .on_click(cx.listener(move |this, _, _, cx| this.save(kind, cx)))
    });
    let progress = self.writing.is_some().then(|| {
      div()
        .flex()
        .items_center()
        .gap_3()
        .child(announced_note("exporting", t(cx, Text::Exporting), cx))
        .child(
          Button::new("cancel-export")
            .outline()
            .small()
            .label(t(cx, Text::Cancel))
            .on_click(cx.listener(|this, _, _, _| this.cancel())),
        )
    });
    let outcome = self.outcome.as_ref().map(|outcome| {
      let text: SharedString = match outcome {
        Outcome::Failed => t(cx, Text::ExportFailed).into(),
        Outcome::Saved { file, rows: 0 } => {
          message::exported_empty(cx, file.display()).into()
        }
        Outcome::Saved { file, rows } if *rows > SPREADSHEET_ROWS => {
          message::exported_too_long(cx, file.display()).into()
        }
        Outcome::Saved { file, .. } => message::exported(cx, file.display()).into(),
      };
      announced_note(("export-outcome", self.number), text, cx)
        .when(matches!(outcome, Outcome::Failed), |note| {
          note.text_color(Palette::get(cx).danger)
        })
    });
    div()
      .flex()
      .flex_col()
      .flex_none()
      .gap_3()
      .child(numeric(self.period(cx)).text_size(px(12.)))
      .child(note(t(cx, Text::ExportHint), cx))
      .child(div().flex().flex_wrap().gap_2().children(buttons))
      .children(progress)
      .children(outcome)
  }
}

#[cfg(test)]
mod tests {
  use chrono::TimeZone;
  use gpui::TestAppContext;

  use super::*;
  use crate::{
    saved::settings::Settings,
    views::tests::{launch, settle},
  };

  #[gpui::test]
  fn what_came_of_it_is_known_and_a_cancelled_one_is_forgotten(cx: &mut TestAppContext) {
    let runtime = launch(Settings::in_memory(), None, false, cx);
    let form = cx.update(ExportForm::shared);
    let save = |kind, period, file: Option<&str>, cx: &mut TestAppContext| {
      form.update(cx, |form, cx| {
        form.selection = Selection::Latest(period);
        form.save(kind, cx);
      });
      cx.simulate_new_path_selection(|_| file.map(Into::into));
      settle(&runtime, cx);
      form.read_with(cx, |form, _| {
        assert!(form.saving.is_none() && form.writing.is_none());
        form.saved_rows()
      })
    };
    let (room, processes) = (ArchiveExportKind::Ambient, ArchiveExportKind::Process);
    let file = Some("chosen.csv");
    assert_eq!(save(room, Period::Year, file, cx), Some(0));
    let year = save(processes, Period::Year, file, cx).unwrap();
    assert!(year > SPREADSHEET_ROWS);
    assert_eq!(save(processes, Period::Year, None, cx), None);
  }

  #[gpui::test]
  fn a_file_that_was_complete_when_cancelled_is_named(cx: &mut TestAppContext) {
    let runtime = launch(Settings::in_memory(), None, false, cx);
    let form = cx.update(ExportForm::shared);
    let mut cancelled = |is_complete| {
      form.update(cx, |form, cx| form.save(ArchiveExportKind::Hardware, cx));
      cx.simulate_new_path_selection(|_| Some("chosen.csv".into()));
      cx.run_until_parked();
      if is_complete {
        runtime.block_on(async {
          while !form.read_with(cx, |form, _| form.is_written()) {
            tokio::task::yield_now().await;
          }
        });
      }
      form.update(cx, |form, _| form.cancel());
      settle(&runtime, cx);
      form.read_with(cx, |form, _| {
        assert!(form.saving.is_none() && form.writing.is_none());
        form.outcome.is_some()
      })
    };
    assert!(!cancelled(false));
    assert!(cancelled(true));
  }

  #[test]
  fn a_file_is_named_after_its_kind_and_period() {
    let at = |day, hour| {
      let time = Local.with_ymd_and_hms(2026, 12, day, hour, 5, 0).unwrap();
      time.with_timezone(&Utc)
    };
    let range = Range {
      start: at(1, 8),
      end: at(2, 20),
      bucket_ms: 60_000,
    };
    assert_eq!(
      file_name(ArchiveExportKind::Gpu, range),
      "HardwareVisualizer-gpu-20261201-0805-20261202-2005.csv"
    );
  }
}
