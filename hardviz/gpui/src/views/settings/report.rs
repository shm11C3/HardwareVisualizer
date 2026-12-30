//! The hardware compatibility report, to be read in full before it is shared.

use gpui::{
  App, ClipboardItem, Context, DismissEvent, Entity, EventEmitter, IntoElement,
  ParentElement, Render, SharedString, Styled, Task, Window, div, px,
};
use gpui_component::{
  ActiveTheme, Disableable,
  button::{Button, ButtonVariants},
  scroll::ScrollableElement,
};

use super::page_title;
use crate::{
  backend::Backend,
  i18n::{Text, t},
  live::{Inventory, Live},
  report,
  theme::Palette,
  ui::{
    label::label,
    parts::{announced_note, card, note},
  },
};

const FILE_NAME: &str = "hardware-compatibility-report.md";
const FORM: &str = "https://github.com/shm11C3/HardwareVisualizer/issues/new?template=hardware_compatibility_report.yml";
const GUIDE: &str = "https://github.com/shm11C3/HardwareVisualizer/blob/main/docs/user/hardware-compatibility.md";

pub struct ReportPage {
  /// Does not change while it is read.
  report: SharedString,
  /// Whether the last try to save it worked.
  saved: Option<bool>,
  saving: Option<Task<()>>,
}

impl EventEmitter<DismissEvent> for ReportPage {}

impl ReportPage {
  pub fn new(live: &Entity<Live>, inventory: &Entity<Inventory>, cx: &App) -> Self {
    let report = report::render(
      inventory.read(cx),
      live.read(cx).latest.as_deref(),
      Backend::get(cx).report_evidence(),
    );
    Self {
      report: report.into(),
      saved: None,
      saving: None,
    }
  }

  fn save(&mut self, cx: &mut Context<Self>) {
    let folder = std::env::home_dir().unwrap_or_default();
    let chosen = cx.prompt_for_new_path(&folder, Some(FILE_NAME));
    let report = self.report.clone();
    self.saved = None;
    self.saving = Some(cx.spawn(async move |page, cx| {
      let written = match chosen.await {
        Ok(Ok(Some(file))) => {
          cx.background_executor()
            .spawn(async move {
              std::fs::write(&file, report.as_bytes())
                .map_err(|error| format!("{}: {error}", file.display()))
            })
            .await
        }
        Ok(Err(error)) => Err(error.to_string()),
        // Cancelled.
        Ok(Ok(None)) | Err(_) => return,
      };
      if let Err(error) = &written {
        tracing::error!(%error, "could not save the compatibility report");
      }
      let _ = page.update(cx, |page, cx| {
        page.saved = Some(written.is_ok());
        cx.notify();
      });
    }));
    cx.notify();
  }
}

impl Render for ReportPage {
  fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
    let external = || gpui_component::Icon::default().path("icons/external-link.svg");
    let buttons = div()
      .flex()
      .flex_wrap()
      .gap_3()
      .child(
        Button::new("post-report")
          .primary()
          .label(t(cx, Text::CopyAndOpenForm))
          .icon(external())
          // Nobody has the hardware of the demo.
          .disabled(Backend::get(cx).is_demo())
          .on_click(cx.listener(|page, _, _, cx| {
            let text = page.report.to_string();
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            cx.open_url(FORM);
          })),
      )
      .child(
        Button::new("save-report")
          .secondary()
          .label(t(cx, Text::SaveMarkdown))
          .on_click(cx.listener(|page, _, _, cx| page.save(cx))),
      )
      .child(
        Button::new("compatibility-guide")
          .secondary()
          .label(t(cx, Text::CompatibilityGuide))
          .icon(external())
          .on_click(|_, _, cx| cx.open_url(GUIDE)),
      );
    let saved = self.saved.map(|is_saved| {
      if is_saved {
        announced_note("report-saved", t(cx, Text::ReportSaved), cx)
      } else {
        announced_note("report-saved", t(cx, Text::ReportNotSaved), cx)
          .text_color(Palette::get(cx).danger)
      }
    });
    // An empty line has no height of its own.
    let lines = self
      .report
      .lines()
      .map(|line| div().min_h(px(20.)).child(label(line.to_owned())));
    div()
      .flex()
      .flex_col()
      .size_full()
      .gap_4()
      .px_8()
      .py_6()
      .child(page_title(
        Text::CompatibilityReport,
        cx.listener(|_, _, _, cx| cx.emit(DismissEvent)),
        cx,
      ))
      .child(note(t(cx, Text::CompatibilityReportHint), cx))
      .child(buttons)
      .children(saved)
      .child(
        card(cx)
          .flex_1()
          .min_h_0()
          .font_family(cx.theme().mono_font_family.clone())
          .text_size(px(13.))
          .child(
            div()
              .flex_1()
              .min_h_0()
              .overflow_y_scrollbar()
              .children(lines),
          ),
      )
  }
}
