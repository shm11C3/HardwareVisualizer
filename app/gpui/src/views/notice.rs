//! What the window shows when the app cannot start, or has crashed.

use std::path::PathBuf;

use gpui::{
  ClipboardItem, Context, FontWeight, IntoElement, ParentElement, Render, Styled, Window,
  div, prelude::*, px,
};
use gpui_component::{
  button::{Button, ButtonVariants},
  scroll::ScrollableElement,
};

use crate::{
  appearance::theme::Palette,
  startup::crash,
  text::i18n::{Text, message, t},
  ui::label::{heading_label, label},
  update::Package,
  window::main_window,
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
        if let Err(error) = main_window::start_again(arguments, cx) {
          tracing::error!(%error, "could not start again");
          problem.starting = false;
          cx.notify();
        }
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
          .child(heading_label(t(cx, title), 1)),
      )
      .child(label(t(cx, Text::ProblemBody)))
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
              .child(label(self.details.clone()))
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

/// The last 1.x version, which converts (ADR 0025).
const CONVERTING_VERSION: &str = "1.15.0";

/// The file to install in place of this version. One of another kind could leave two
/// versions side by side.
fn installer(package: Package) -> String {
  let (separator, ending) = match package {
    #[cfg(windows)]
    Package::Msi => ('_', "_x64_en-US.msi"),
    #[cfg(target_os = "macos")]
    Package::App => ('_', "_aarch64.dmg"),
    #[cfg(target_os = "linux")]
    Package::AppImage => ('_', "_amd64.AppImage"),
    #[cfg(target_os = "linux")]
    Package::Deb => ('_', "_amd64.deb"),
    #[cfg(target_os = "linux")]
    Package::Rpm => ('-', "-1.x86_64.rpm"),
  };
  format!("HardwareVisualizer{separator}{CONVERTING_VERSION}{ending}")
}

/// Leads to the version that converts the SQLite history of 1.x. The release
/// page lists more than twenty files, so the notice names the right one.
pub struct Unconverted {
  /// `None` when no package, or one of pacman, installed this version.
  file: Option<String>,
}

impl Unconverted {
  pub fn new() -> Self {
    Self {
      file: Package::of_this_app().map(installer),
    }
  }
}

impl Render for Unconverted {
  fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
    const RELEASES: &str = "https://github.com/shm11C3/HardwareVisualizer/releases";
    let palette = Palette::get(cx);
    let all_files = format!("{RELEASES}/tag/v{CONVERTING_VERSION}");
    let file = self.file.clone();
    let any = message::convert_download_any(cx, CONVERTING_VERSION);
    let (install, button, url) = match &file {
      Some(file) => (
        // Not every Linux desktop installs a package that is opened.
        if cfg!(target_os = "linux") {
          any
        } else {
          t(cx, Text::ConvertDownload).to_owned()
        },
        t(cx, Text::Download),
        format!("{RELEASES}/download/v{CONVERTING_VERSION}/{file}"),
      ),
      None => (any, t(cx, Text::OpenDownloads), all_files.clone()),
    };
    let download = Button::new("download")
      .primary()
      .label(button)
      .on_click(move |_, _, cx| cx.open_url(&url));
    let direct = file.is_some();
    let step = |number: &'static str| {
      div().flex().gap_3().child(
        div()
          .w_4()
          .font_weight(FontWeight::SEMIBOLD)
          .child(label(number)),
      )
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
          .child(heading_label(t(cx, Text::UnconvertedTitle), 1)),
      )
      .child(label(message::unconverted_body(cx, CONVERTING_VERSION)))
      .child(
        step("1.").child(
          div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .gap_2()
            .child(label(install))
            .child(
              div()
                .flex()
                .flex_wrap()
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
                      .child(label(file)),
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
            .child(label(message::convert_in_app(cx, CONVERTING_VERSION))),
        ),
      )
      .child(step("3.").child(label(t(cx, Text::ConvertReturn))))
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

#[cfg(test)]
mod tests {
  use gpui::TestAppContext;

  use super::*;
  use crate::views::tests::Interface;

  const DETAILS: &str = "panicked at somewhere.rs:1:2";

  fn problem(crashed: bool, logs: Option<PathBuf>) -> Problem {
    Problem {
      crashed,
      details: DETAILS.to_owned(),
      logs,
      arguments: vec!["--data-dir".to_owned(), "some where".to_owned()],
      copied: false,
      starting: false,
    }
  }

  #[gpui::test]
  fn a_crash_is_told_apart_from_a_failed_start(
    cx: &mut TestAppContext,
    other: &mut TestAppContext,
  ) {
    const CRASHED: &str = "HardwareVisualizer stopped unexpectedly";
    const FAILED: &str = "HardwareVisualizer could not start";

    for (cx, crashed, title, not) in
      [(cx, true, CRASHED, FAILED), (other, false, FAILED, CRASHED)]
    {
      let mut app = Interface::open_notice(problem(crashed, None), cx);
      app.get("Heading", title);
      assert_eq!(app.find("Heading", not), None);
      app.get("Label", DETAILS);
    }
  }

  #[gpui::test]
  fn a_problem_can_be_reported_with_its_details(cx: &mut TestAppContext) {
    let logs = PathBuf::from("logs");
    let mut app = Interface::open_notice(problem(true, Some(logs.clone())), cx);

    app.activate("Button", "Copy details");
    let copied = app.window.read_from_clipboard().and_then(|it| it.text());
    assert_eq!(copied.as_deref(), Some(DETAILS));
    app.get("Button", "Copied");

    app.activate("Button", "Open log folder");
    assert_eq!(app.window.opened_path(), Some(logs));

    app.activate("Button", "Report this issue");
    let url = app.window.opened_url().unwrap();
    assert!(url.contains("/issues/new?template=bug_report.yml"), "{url}");
    assert!(url.ends_with(env!("CARGO_PKG_VERSION")), "{url}");
  }

  #[gpui::test]
  fn without_a_log_file_there_is_no_folder_to_open(cx: &mut TestAppContext) {
    let mut app = Interface::open_notice(problem(false, None), cx);
    assert_eq!(app.find("Button", "Open log folder"), None);
  }

  /// Without its arguments it would open the history of this user instead of the
  /// folder that was asked for. Not after a crash, where it first waits for the
  /// standard input of the test to end.
  #[gpui::test]
  fn it_starts_again_with_the_same_arguments(cx: &mut TestAppContext) {
    let mut app = Interface::open_notice(problem(false, None), cx);
    let mut restart = app.window.expect_restart();
    assert!(restart.try_recv().unwrap().is_none());
    app.activate("Button", "Start again");
    let (_, arguments) = restart.try_recv().unwrap().unwrap();
    assert_eq!(arguments, ["--data-dir", "some where"]);
  }

  #[gpui::test]
  fn an_installed_app_leads_to_the_file_of_its_kind(cx: &mut TestAppContext) {
    let file = Some("the-file.msi".to_owned());
    let mut app = Interface::open_notice(Unconverted { file }, cx);
    app.get("Heading", "Your data is still in the old format");
    app.get("Label", "the-file.msi");
    app.activate("Button", "Download");
    assert_eq!(
      app.window.opened_url().as_deref(),
      Some(
        "https://github.com/shm11C3/HardwareVisualizer/releases/download/v1.15.0/the-file.msi"
      )
    );
    app.activate(
      "Link",
      "The download does not start? Show all files of version 1.15.0",
    );
    assert_eq!(
      app.window.opened_url().as_deref(),
      Some("https://github.com/shm11C3/HardwareVisualizer/releases/tag/v1.15.0")
    );
  }

  #[gpui::test]
  fn an_app_of_no_known_package_leads_to_all_files(cx: &mut TestAppContext) {
    let mut app = Interface::open_notice(Unconverted { file: None }, cx);
    assert_eq!(app.find("Button", "Download"), None);
    app.activate("Button", "Show the files");
    assert_eq!(
      app.window.opened_url().as_deref(),
      Some("https://github.com/shm11C3/HardwareVisualizer/releases/tag/v1.15.0")
    );
  }

  /// As the files of the release v1.15.0 on GitHub are named.
  #[test]
  fn the_file_is_one_of_the_release() {
    #[cfg(windows)]
    let files = [(Package::Msi, "HardwareVisualizer_1.15.0_x64_en-US.msi")];
    #[cfg(target_os = "macos")]
    let files = [(Package::App, "HardwareVisualizer_1.15.0_aarch64.dmg")];
    #[cfg(target_os = "linux")]
    let files = [
      (
        Package::AppImage,
        "HardwareVisualizer_1.15.0_amd64.AppImage",
      ),
      (Package::Deb, "HardwareVisualizer_1.15.0_amd64.deb"),
      (Package::Rpm, "HardwareVisualizer-1.15.0-1.x86_64.rpm"),
    ];
    for (package, file) in files {
      assert_eq!(installer(package), file);
    }
  }
}
