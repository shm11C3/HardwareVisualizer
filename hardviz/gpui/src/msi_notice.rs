//! The advice to replace the installation of `setup.exe` with that of the MSI.
//!
//! `setup.exe` installs into a folder of the user, where other programs of the user can
//! change the app. So it is not started as administrator there, which PawnIO needs to
//! be installed.

use std::path::Path;

use gpui::{App, Global, IntoElement, ParentElement, Styled, Window, div, px};
use gpui_component::{
  WindowExt,
  button::{Button, ButtonVariants},
  dialog::DialogFooter,
};

use crate::{
  consent,
  i18n::{Text, t},
  settings::Settings,
  theme::Palette,
  ui::label::{heading_label, label},
  view_state::ViewState,
};

const DOWNLOAD: &str = "https://hardviz.com/#download";

#[derive(Default)]
struct Notice {
  /// Whether this start of the app has shown it, or decided not to.
  is_settled: bool,
  /// A window that closes to the tray takes it along, and the next window shows it
  /// again.
  is_open: bool,
}

impl Global for Notice {}

/// Only `setup.exe` leaves its uninstaller beside the app.
pub fn is_from_setup(app: &Path) -> bool {
  app.with_file_name("uninstall.exe").is_file()
}

fn is_wanted(app: &Path, settings: &Settings) -> bool {
  // "Never show again" has to be kept somewhere.
  settings.file().is_some()
    && !settings.values().nsis_migration_notice_dismissed
    && is_from_setup(app)
}

/// Shows it in the first window that has room for it. Returns whether it is open, so
/// that nothing else opens on top of it.
pub fn offer(window: &mut Window, cx: &mut App) -> bool {
  if ViewState::get(cx).is_mini() {
    return false;
  }
  let notice = cx.default_global::<Notice>();
  let was_open = notice.is_open;
  let was_settled = std::mem::replace(&mut notice.is_settled, true);
  let is_wanted = cfg!(windows)
    && !was_settled
    && std::env::current_exe().is_ok_and(|app| is_wanted(&app, Settings::get(cx)));
  if was_open || is_wanted {
    show(window, cx);
  }
  was_open || is_wanted
}

pub fn show(window: &mut Window, cx: &mut App) {
  cx.default_global::<Notice>().is_open = true;
  window.open_dialog(cx, |dialog, _, cx| {
    dialog
      .title(t(cx, Text::MsiTitle))
      .w(px(640.))
      .close_button(false)
      .overlay_closable(false)
      .on_ok(|_, _, _| false)
      .on_cancel(|_, window, cx| {
        go_on(window, cx);
        true
      })
      .child(explanation(cx))
      .footer(
        DialogFooter::new()
          .child(
            Button::new("never-show-msi-notice")
              .outline()
              .label(t(cx, Text::NeverShowAgain))
              .on_click(|_, window, cx| {
                Settings::update(cx, |values| {
                  values.nsis_migration_notice_dismissed = true;
                });
                window.close_dialog(cx);
                go_on(window, cx);
              }),
          )
          .child(
            Button::new("remind-next-time")
              .outline()
              .label(t(cx, Text::RemindNextTime))
              .on_click(|_, window, cx| {
                window.close_dialog(cx);
                go_on(window, cx);
              }),
          )
          // The steps stay on screen, because they go on after the download.
          .child(
            Button::new("open-msi-download")
              .primary()
              .label(t(cx, Text::OpenDownloadPage))
              .icon(gpui_component::Icon::default().path("icons/external-link.svg"))
              .on_click(|_, _, cx| cx.open_url(DOWNLOAD)),
          ),
      )
  });
}

/// The next question had to wait for this notice.
fn go_on(window: &mut Window, cx: &mut App) {
  cx.default_global::<Notice>().is_open = false;
  // After Escape the notice closes only when this has returned.
  window.defer(cx, consent::offer);
}

/// The window closes and has a question of its own.
pub fn dismiss(window: &mut Window, cx: &mut App) {
  if std::mem::take(&mut cx.default_global::<Notice>().is_open) {
    window.close_dialog(cx);
  }
}

fn explanation(cx: &App) -> impl IntoElement + use<> {
  let palette = Palette::get(cx);
  let steps = [
    Text::MsiStep1,
    Text::MsiStep2,
    Text::MsiStep3,
    Text::MsiStep4,
  ];
  let steps = steps.into_iter().zip(1..).map(|(step, number)| {
    div()
      .flex()
      .gap_2()
      .child(label(format!("{number}.")))
      .child(div().flex_1().min_w_0().child(label(t(cx, step))))
  });
  div()
    .flex()
    .flex_col()
    .gap_3()
    .text_size(px(14.))
    .text_color(palette.muted_foreground)
    .child(label(t(cx, Text::MsiReason)))
    .child(
      div()
        .flex()
        .flex_col()
        .gap_1()
        .child(
          div()
            .text_color(palette.foreground)
            .child(heading_label(t(cx, Text::MsiSteps), 2)),
        )
        .children(steps),
    )
    .child(label(t(cx, Text::MsiDataStays)))
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn only_an_installation_of_setup_is_advised_until_the_user_declines() {
    let folder = tempfile::tempdir().unwrap();
    let app = folder.path().join("HardwareVisualizer.exe");
    let file = folder.path().join("settings.json");
    let settings = || Settings::load(file.clone());
    assert!(!is_wanted(&app, &settings()));
    std::fs::write(folder.path().join("uninstall.exe"), "").unwrap();
    assert!(is_wanted(&app, &settings()));
    assert!(!is_wanted(&app, &Settings::in_memory()));
    // As 1.x saves it.
    std::fs::write(&file, r#"{ "nsisMigrationNoticeDismissed": true }"#).unwrap();
    assert!(!is_wanted(&app, &settings()));
  }
}
