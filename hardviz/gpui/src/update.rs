//! Tells of a newer version: once in a dialog, and after that in the side menu and the
//! menu of the tray icon. Installs it when the user says so.

mod download;
mod install;
mod package;
pub mod release;

use std::time::Duration;

use gpui::{
  App, Global, IntoElement, ParentElement, SharedString, Styled, Task, Window, div, px,
};
use gpui_component::{
  WindowExt,
  button::{Button, ButtonVariants},
  dialog::DialogFooter,
  progress::Progress,
};
use tokio::sync::mpsc::unbounded_channel;

#[cfg(windows)]
pub use self::install::start_installer;
use self::release::Release;
pub use self::{
  install::{install, remember_path},
  package::Package,
};
use crate::{
  backend::Backend,
  i18n::{Text, message, t},
  main_window,
  theme::Palette,
  ui::{label::label, parts::announced_note},
  view_state::ViewState,
};

const INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);
/// After signing in the network can come later than the app.
const RETRY: Duration = Duration::from_secs(30 * 60);

#[derive(Default)]
pub struct Update {
  available: Option<Release>,
  /// Of this installation.
  package: Option<Package>,
  step: Step,
  /// Dropping it ends the download.
  work: Option<Task<()>>,
  /// A window that closes to the tray takes the dialog along, and the next window
  /// shows it again.
  is_open: bool,
  /// The user asked for the dialog while another one was open.
  is_requested: bool,
}

impl Global for Update {}

#[derive(Clone, Default)]
pub enum Step {
  #[default]
  Offered,
  /// The percentage, once it is known.
  Downloading(Option<u8>),
  Installing,
  Failed(SharedString),
}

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
    cx.update(|cx| cx.default_global::<Update>().package = Some(package));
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
  let update = cx.default_global::<Update>();
  // The next check tells it again, if this update does not arrive.
  let is_busy = update.work.is_some();
  if is_busy || update.available == found {
    return;
  }
  update.available = found;
  update.step = Step::Offered;
  cx.refresh_windows();
  if may_interrupt {
    main_window::update(cx, offer);
  }
  if std::env::var_os("HV_TRY").is_some()
    && let Some(release) = available(cx).cloned()
  {
    begin(release, cx);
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
  let Some(shown) = available(cx).cloned() else {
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
    let update = cx.global::<Update>();
    let step = update.step.clone();
    // A check may have found a newer one, or none, while the dialog is open.
    let release = update.available.clone().unwrap_or_else(|| shown.clone());
    let is_installing = matches!(step, Step::Installing);
    let tag = release.tag();
    dialog
      .title(t(cx, Text::UpdateTitle))
      .w(px(480.))
      .overlay_closable(false)
      .close_button(!is_installing)
      .on_ok(|_, _, _| false)
      .on_cancel(move |_, _, cx| {
        let may_close = !is_installing;
        if may_close {
          answered(&tag, cx);
        }
        may_close
      })
      .child(versions(&release, cx))
      .child(progress(&step, cx))
      .footer(footer(&release, &step, cx))
  });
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
        .child(label(message::current_version(cx, release::current_tag()))),
    )
}

fn progress(step: &Step, cx: &App) -> impl IntoElement + use<> {
  let (text, percent) = match step {
    Step::Offered => (SharedString::from(t(cx, Text::UpdateRestarts)), None),
    Step::Downloading(percent) => (
      SharedString::from(t(cx, Text::DownloadingUpdate)),
      Some(*percent),
    ),
    Step::Installing => (
      SharedString::from(t(cx, Text::InstallingUpdate)),
      Some(None),
    ),
    Step::Failed(error) => (message::update_failed(cx, error.clone()).into(), None),
  };
  let bar = percent.map(|percent| {
    let bar = Progress::new("update-progress").accessibility_label(text.clone());
    match percent {
      Some(percent) => bar.value(percent.into()),
      None => bar.loading(true),
    }
  });
  div()
    .flex()
    .flex_col()
    .gap_2()
    .pt_2()
    .child(announced_note("update-step", text, cx))
    .children(bar)
}

fn footer(release: &Release, step: &Step, cx: &App) -> DialogFooter {
  let tag = release.tag();
  let page = release.page();
  let close = |text, cx: &App| {
    let tag = tag.clone();
    Button::new("update-later")
      .outline()
      .label(t(cx, text))
      .on_click(move |_, window, cx| {
        window.close_dialog(cx);
        answered(&tag, cx);
      })
  };
  let open_page = |text, cx: &App| {
    Button::new("open-release")
      .outline()
      .label(t(cx, text))
      .icon(gpui_component::Icon::default().path("icons/external-link.svg"))
      .on_click(move |_, _, cx| cx.open_url(&page))
  };
  let start = |text, cx: &App| {
    let release = release.clone();
    Button::new("update-now")
      .primary()
      .label(t(cx, text))
      .on_click(move |_, _, cx| begin(release.clone(), cx))
  };
  let footer = DialogFooter::new();
  match step {
    Step::Offered => footer
      .child(open_page(Text::ReleaseNotes, cx))
      .child(close(Text::UpdateLater, cx))
      .child(start(Text::UpdateNow, cx)),
    Step::Downloading(_) => footer.child(close(Text::Cancel, cx)),
    Step::Installing => footer,
    Step::Failed(_) => footer
      .child(open_page(Text::OpenDownloadPage, cx))
      .child(close(Text::UpdateLater, cx))
      .child(start(Text::Retry, cx)),
  }
}

/// Downloads it, installs it and starts the app again.
fn begin(release: Release, cx: &mut App) {
  let Update { package, work, .. } = cx.global::<Update>();
  let Some(package) = package.filter(|_| work.is_none()) else {
    return;
  };
  let (sender, mut percentages) = unbounded_channel();
  let download = Backend::get(cx).download_update(release, sender);
  reach(Step::Downloading(None), cx);
  let work = cx.spawn(async move |cx| {
    while let Some(percent) = percentages.recv().await {
      cx.update(|cx| reach(Step::Downloading(Some(percent)), cx));
    }
    let installed = match download.settle().await {
      Ok(content) => {
        let install = cx.update(|cx| {
          reach(Step::Installing, cx);
          Backend::get(cx).install_update(package, content)
        });
        install.settle().await
      }
      Err(error) => Err(error),
    };
    cx.update(|cx| match installed {
      Ok(()) => install::finish(cx),
      Err(error) => {
        tracing::error!(%error, "could not update");
        cx.global_mut::<Update>().work = None;
        reach(Step::Failed(error.into()), cx);
      }
    });
  });
  cx.global_mut::<Update>().work = Some(work);
}

fn reach(step: Step, cx: &mut App) {
  cx.global_mut::<Update>().step = step;
  cx.refresh_windows();
}

/// Ends a download, but never an installation: that one has no such button.
fn answered(tag: &str, cx: &mut App) {
  let update = cx.global_mut::<Update>();
  update.is_open = false;
  update.work = None;
  update.step = Step::Offered;
  ViewState::update(cx, |state| state.announced_update = Some(tag.to_owned()));
}

/// The window closes and has a question of its own.
pub fn dismiss(window: &mut Window, cx: &mut App) {
  if std::mem::take(&mut cx.default_global::<Update>().is_open) {
    window.close_dialog(cx);
  }
}

/// As if a check had come to this.
#[cfg(test)]
pub fn found(version: Option<&str>, is_first: bool, cx: &mut App) {
  cx.default_global::<Update>().package = Some(Package::ANY);
  tell(version.map(Release::new), is_first, cx);
}

/// As if the work had come to this.
#[cfg(test)]
pub fn reached(step: Step, cx: &mut App) {
  let is_working = matches!(step, Step::Downloading(_) | Step::Installing);
  cx.global_mut::<Update>().work = is_working.then(|| Task::ready(()));
  reach(step, cx);
}
