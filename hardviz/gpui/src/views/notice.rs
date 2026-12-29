//! What the window shows when the app cannot start, or has crashed.

use std::{path::PathBuf, process::Command};

use gpui::{
  ClipboardItem, Context, FontWeight, IntoElement, ParentElement, Render, Styled, Window,
  div, prelude::*, px,
};
use gpui_component::{
  button::{Button, ButtonVariants},
  scroll::ScrollableElement,
};

use crate::{
  crash,
  i18n::{Text, message, t},
  theme::Palette,
};

pub struct Problem {
  /// Otherwise it could not start.
  pub crashed: bool,
  /// The error itself, for the report. Not translated, except where the user can
  /// act on it.
  pub details: String,
  /// `None` when no log file was written.
  pub logs: Option<PathBuf>,
  /// For starting again.
  pub arguments: Vec<String>,
  pub copied: bool,
  pub starting: bool,
}

impl Problem {
  fn start_again(&mut self, cx: &mut Context<Self>) {
    self.starting = true;
    cx.notify();
    let arguments = self.arguments.clone();
    let crashed = self.crashed;
    cx.spawn(async move |problem, cx| {
      if crashed {
        cx.background_executor()
          .spawn(async { crash::wait_for_the_end() })
          .await;
      }
      let _ = problem.update(cx, |problem, cx| {
        // GPUI restarts with `open` on macOS, which loses the arguments of an
        // executable outside of a bundle, and with them the folder to use.
        if cfg!(target_os = "macos") && !arguments.is_empty() {
          let started = std::env::current_exe()
            .and_then(|app| Command::new(app).args(&arguments).spawn());
          match started {
            Ok(_) => cx.quit(),
            Err(error) => {
              tracing::error!(%error, "could not start again");
              problem.starting = false;
              cx.notify();
            }
          }
          return;
        }
        cx.set_restart_arguments(arguments.into_iter().map(Into::into).collect());
        cx.restart();
      });
    })
    .detach();
  }
}

impl Render for Problem {
  fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
    const REPORT: &str = concat!(
      "https://github.com/shm11C3/HardwareVisualizer/issues/new",
      "?template=bug_report.yml&app-version=v",
      env!("CARGO_PKG_VERSION")
    );
    let palette = Palette::get(cx);
    let copy = if self.copied {
      Text::Copied
    } else {
      Text::CopyDetails
    };
    let title = if self.crashed {
      Text::CrashedTitle
    } else {
      Text::StartFailedTitle
    };
    div()
      .flex()
      .flex_col()
      .size_full()
      .gap_4()
      .p_8()
      .bg(palette.background)
      .text_color(palette.foreground)
      .text_size(px(14.))
      .child(
        div()
          .text_size(px(18.))
          .font_weight(FontWeight::SEMIBOLD)
          .child(t(cx, title)),
      )
      .child(t(cx, Text::ProblemBody))
      .child(
        div()
          .flex_1()
          .min_h_0()
          .rounded_md()
          .bg(palette.muted)
          .child(
            div()
              .size_full()
              .p_3()
              .child(self.details.clone())
              .overflow_y_scrollbar(),
          ),
      )
      .child(
        div()
          .flex()
          .flex_wrap()
          .gap_3()
          .child(
            Button::new("start-again")
              .primary()
              .label(t(cx, Text::StartAgain))
              .loading(self.starting)
              .on_click(cx.listener(|problem, _, _, cx| problem.start_again(cx))),
          )
          .child(
            Button::new("report")
              .outline()
              .label(t(cx, Text::Report))
              .on_click(|_, _, cx| cx.open_url(REPORT)),
          )
          .child(
            Button::new("copy")
              .outline()
              .label(t(cx, copy))
              .on_click(cx.listener(|problem, _, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(problem.details.clone()));
                problem.copied = true;
                cx.notify();
              })),
          )
          .children(self.logs.clone().map(|logs| {
            Button::new("logs")
              .outline()
              .label(t(cx, Text::OpenLogs))
              .on_click(move |_, _, cx| cx.open_with_system(&logs))
          })),
      )
  }
}

/// The last 1.x version, the only kind that can still convert (ADR 0025).
/// Until that one is out, the newest that converts.
const CONVERTING_VERSION: &str = "1.14.0";

/// The one file to install. `None` on Linux, where it has to be the package type
/// that is installed, which this version does not know yet.
fn installer() -> Option<String> {
  let ending = if cfg!(windows) {
    "x64_en-US.msi"
  } else if cfg!(target_os = "macos") {
    "aarch64.dmg"
  } else {
    return None;
  };
  Some(format!("HardwareVisualizer_{CONVERTING_VERSION}_{ending}"))
}

/// Leads to the version that converts the SQLite history of 1.x. The release
/// page lists more than twenty files, so the notice names the right one.
pub struct Unconverted;

impl Render for Unconverted {
  fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
    const RELEASES: &str = "https://github.com/shm11C3/HardwareVisualizer/releases";
    let palette = Palette::get(cx);
    let all_files = format!("{RELEASES}/tag/v{CONVERTING_VERSION}");
    let file = installer();
    let (install, button, url) = match &file {
      Some(file) => (
        t(cx, Text::ConvertDownload).to_owned(),
        t(cx, Text::Download),
        format!("{RELEASES}/download/v{CONVERTING_VERSION}/{file}"),
      ),
      None => (
        message::convert_download_any(cx, CONVERTING_VERSION),
        t(cx, Text::OpenDownloads),
        all_files.clone(),
      ),
    };
    let download = Button::new("download")
      .primary()
      .label(button)
      .on_click(move |_, _, cx| cx.open_url(&url));
    let direct = file.is_some();
    let step = |number: &'static str| {
      div()
        .flex()
        .gap_3()
        .child(div().w_4().font_weight(FontWeight::SEMIBOLD).child(number))
    };
    div()
      .flex()
      .flex_col()
      .size_full()
      .justify_center()
      .gap_4()
      .p_8()
      .bg(palette.background)
      .text_color(palette.foreground)
      .text_size(px(14.))
      .child(
        div()
          .text_size(px(18.))
          .font_weight(FontWeight::SEMIBOLD)
          .child(t(cx, Text::UnconvertedTitle)),
      )
      .child(message::unconverted_body(cx, CONVERTING_VERSION))
      .child(
        step("1.").child(
          div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .gap_2()
            .child(install)
            .child(
              div()
                .flex()
                .items_center()
                .gap_3()
                .when_some(file, |row, file| {
                  row.child(
                    div()
                      .px_3()
                      .py_1()
                      .rounded_md()
                      .bg(palette.muted)
                      .font_weight(FontWeight::SEMIBOLD)
                      .child(file),
                  )
                })
                .child(download),
            ),
        ),
      )
      .child(
        step("2.").child(
          div()
            .flex_1()
            .min_w_0()
            .child(message::convert_in_app(cx, CONVERTING_VERSION)),
        ),
      )
      .child(step("3.").child(t(cx, Text::ConvertReturn)))
      .when(direct, |notice| {
        notice.child(
          div().flex().child(
            Button::new("all-files")
              .link()
              .label(message::all_files(cx, CONVERTING_VERSION))
              .on_click(move |_, _, cx| cx.open_url(&all_files)),
          ),
        )
      })
  }
}
