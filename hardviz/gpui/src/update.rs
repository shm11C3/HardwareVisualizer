//! Tells of a newer version: once in a dialog, and after that in the side menu and the
//! menu of the tray icon.

#[expect(dead_code, reason = "the dialog does not install yet")]
mod install;
mod package;
pub mod release;

use std::time::Duration;

use gpui::{App, Global, IntoElement, ParentElement, Styled, Window, div, px};
use gpui_component::{
  WindowExt,
  button::{Button, ButtonVariants},
  dialog::DialogFooter,
};

pub use self::install::remember_path;
#[cfg(windows)]
pub use self::install::start_installer;
use self::{package::Package, release::Release};
use crate::{
  backend::Backend,
  i18n::{Text, message, t},
  main_window,
  theme::Palette,
  ui::label::label,
  view_state::ViewState,
};

const INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);
/// After signing in the network can come later than the app.
const RETRY: Duration = Duration::from_secs(30 * 60);

#[derive(Default)]
pub struct Update {
  available: Option<Release>,
  /// A window that closes to the tray takes the dialog along, and the next window
  /// shows it again.
  is_open: bool,
  /// The user asked for the dialog while another one was open.
  is_requested: bool,
}

impl Global for Update {}

pub fn available(cx: &App) -> Option<&Release> {
  cx.try_global::<Update>()?.available.as_ref()
}

/// Looks for an update now and every few hours.
pub fn start(cx: &mut App) {
  cx.spawn(async move |cx| {
    let package = cx
      .background_executor()
      .spawn(async { Package::of_this_app() });
    let Some(package) = package.await else {
      tracing::info!("no package to update");
      return;
    };
    let mut is_first = true;
    loop {
      let check = cx.update(|cx| Backend::get(cx).newer_release(package.key()));
      let pause = match check.settle().await {
        Ok(found) => {
          cx.update(|cx| tell(found, is_first, cx));
          INTERVAL
        }
        Err(error) => {
          tracing::info!(%error, "could not look for an update");
          RETRY
        }
      };
      is_first = false;
      cx.background_executor().timer(pause).await;
    }
  })
  .detach();
}

/// A dialog does not interrupt somebody who has used the app for hours. It waits for
/// the next window.
fn tell(found: Option<Release>, may_interrupt: bool, cx: &mut App) {
  if available(cx) == found.as_ref() {
    return;
  }
  cx.default_global::<Update>().available = found;
  cx.refresh_windows();
  if may_interrupt {
    main_window::update(cx, offer);
  }
}

/// Shows the dialog for a version that it was not shown for, unless there is something
/// else to answer first.
pub fn offer(window: &mut Window, cx: &mut App) {
  let Some(tag) = available(cx).map(Release::tag) else {
    return;
  };
  let is_new = ViewState::get(cx).announced_update.as_ref() != Some(&tag);
  let update = cx.global::<Update>();
  let is_due = is_new || update.is_open || update.is_requested;
  if is_due && !ViewState::get(cx).is_mini() {
    show(window, cx);
  }
}

pub fn show(window: &mut Window, cx: &mut App) {
  let Some(release) = available(cx).cloned() else {
    return;
  };
  let is_other_open = window.has_active_dialog(cx);
  let update = cx.global_mut::<Update>();
  update.is_requested = is_other_open && !update.is_open;
  if is_other_open {
    return;
  }
  update.is_open = true;
  window.open_dialog(cx, move |dialog, _, cx| {
    let page = release.page();
    let tag = release.tag();
    dialog
      .title(t(cx, Text::UpdateTitle))
      .w(px(480.))
      .overlay_closable(false)
      .on_ok(|_, _, _| false)
      .on_cancel({
        let tag = tag.clone();
        move |_, _, cx| {
          answered(&tag, cx);
          true
        }
      })
      .child(versions(&release, cx))
      .footer(
        DialogFooter::new()
          .child(
            Button::new("update-later")
              .outline()
              .label(t(cx, Text::UpdateLater))
              .on_click({
                let tag = tag.clone();
                move |_, window, cx| {
                  window.close_dialog(cx);
                  answered(&tag, cx);
                }
              }),
          )
          .child(
            Button::new("open-release")
              .primary()
              .label(t(cx, Text::OpenDownloadPage))
              .icon(gpui_component::Icon::default().path("icons/external-link.svg"))
              .on_click(move |_, window, cx| {
                cx.open_url(&page);
                window.close_dialog(cx);
                answered(&tag, cx);
              }),
          ),
      )
  });
}

fn answered(tag: &str, cx: &mut App) {
  cx.global_mut::<Update>().is_open = false;
  ViewState::update(cx, |state| state.announced_update = Some(tag.to_owned()));
}

/// The window closes and has a question of its own.
pub fn dismiss(window: &mut Window, cx: &mut App) {
  if std::mem::take(&mut cx.default_global::<Update>().is_open) {
    window.close_dialog(cx);
  }
}

fn versions(release: &Release, cx: &App) -> impl IntoElement + use<> {
  div()
    .flex()
    .flex_col()
    .gap_1()
    .text_size(px(14.))
    .child(label(message::new_version(cx, release.tag())))
    .child(
      div()
        .text_color(Palette::get(cx).muted_foreground)
        .child(label(message::current_version(
          cx,
          release::current().tag(),
        ))),
    )
}

/// As if a check had come to this.
#[cfg(test)]
pub fn found(version: Option<&str>, is_first: bool, cx: &mut App) {
  tell(version.map(Release::new), is_first, cx);
}
