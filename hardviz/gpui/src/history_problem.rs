//! What the user can do when the history could not be opened. The app works without
//! it, but nothing is recorded.

use std::path::{Path, PathBuf};

use gpui::{
  AnyElement, App, ClipboardItem, Global, IntoElement, ParentElement, Styled, Window,
  div, prelude::*, px,
};
use gpui_component::{
  Disableable, WindowExt,
  button::{Button, ButtonVariants},
  dialog::{Dialog, DialogFooter},
  live_region::LiveRegion,
  scroll::ScrollableElement,
};

use crate::{
  backend::{Backend, HistoryProblem, SetAside},
  consent,
  i18n::{Text, t},
  main_window, msi_notice,
  theme::Palette,
  ui::{label::label, parts::placeholder},
  view_state::ViewState,
  views::shell::ShowHistorySettings,
};

const DOWNLOAD: &str = "https://hardviz.com/#download";

#[derive(Default)]
struct State {
  problem: Option<HistoryProblem>,
  /// Whether this start of the app has shown it.
  is_settled: bool,
  /// A window that closes takes it along, and the next window shows it again.
  is_open: bool,
  step: Step,
  is_copied: bool,
}

impl Global for State {}

#[derive(Debug, Clone, Default, PartialEq)]
enum Step {
  #[default]
  Choose,
  Confirm,
  Moving,
  /// The files are where they were.
  Failed(String),
  Split(Split),
}

#[derive(Debug, Clone, PartialEq)]
struct Split {
  folder: PathBuf,
  reason: String,
}

/// Before the first window.
pub fn start(problem: Option<HistoryProblem>, cx: &mut App) {
  cx.default_global::<State>().problem = problem;
}

/// Whether there is no history, so that nothing is being recorded.
pub fn exists(cx: &App) -> bool {
  problem(cx).is_some()
}

fn problem(cx: &App) -> Option<&HistoryProblem> {
  cx.try_global::<State>()?.problem.as_ref()
}

/// Shows it in the first window. Returns whether it is open, so that nothing else
/// opens on top of it. The mini monitor has no room for it, so the app does not
/// start with that.
pub fn offer(window: &mut Window, cx: &mut App) -> bool {
  if !exists(cx) || ViewState::get(cx).is_mini() {
    return false;
  }
  let state = cx.default_global::<State>();
  let is_wanted = !std::mem::replace(&mut state.is_settled, true) || state.is_open;
  if is_wanted {
    show(window, cx);
  }
  is_wanted
}

fn show(window: &mut Window, cx: &mut App) {
  let state = cx.default_global::<State>();
  state.is_open = true;
  state.is_copied = false;
  window.open_dialog(cx, |dialog, _, cx| {
    let dialog = dialog
      .w(px(640.))
      .close_button(false)
      .overlay_closable(false)
      .on_ok(|_, _, _| false)
      .on_cancel(|_, window, cx| match cx.global::<State>().step {
        Step::Moving => false,
        Step::Confirm => {
          go_to(Step::Choose, cx);
          false
        }
        Step::Choose | Step::Failed(_) | Step::Split(_) => {
          go_on(window, cx);
          true
        }
      });
    let Some(problem) = problem(cx) else {
      return dialog;
    };
    match &cx.global::<State>().step {
      Step::Choose => choices(dialog, problem, None, cx),
      Step::Failed(error) => choices(dialog, problem, Some(error), cx),
      Step::Confirm => confirmation(dialog, false, cx),
      Step::Moving => confirmation(dialog, true, cx),
      Step::Split(split) => way_back(dialog, split, cx),
    }
  });
}

fn go_to(step: Step, cx: &mut App) {
  let state = cx.default_global::<State>();
  state.step = step;
  state.is_copied = false;
  cx.refresh_windows();
}

/// The next notice had to wait for this one.
fn go_on(window: &mut Window, cx: &mut App) {
  cx.default_global::<State>().is_open = false;
  // After Escape the dialog closes only when this has returned.
  window.defer(cx, |window, cx| {
    if !msi_notice::offer(window, cx) {
      consent::offer(window, cx);
    }
  });
}

/// The window closes and has a question of its own.
pub fn dismiss(window: &mut Window, cx: &mut App) {
  let state = cx.default_global::<State>();
  if std::mem::take(&mut state.is_open) {
    if state.step == Step::Confirm {
      state.step = Step::Choose;
    }
    window.close_dialog(cx);
  }
}

fn choices(
  dialog: Dialog,
  problem: &HistoryProblem,
  failure: Option<&String>,
  cx: &App,
) -> Dialog {
  let reason = if problem.is_newer {
    Text::HistoryIsNewer
  } else {
    Text::HistoryMayBeInUse
  };
  let first = if problem.is_newer {
    Button::new("open-download-page")
      .label(t(cx, Text::OpenDownloadPage))
      .icon(gpui_component::Icon::default().path("icons/external-link.svg"))
      .on_click(|_, _, cx| cx.open_url(DOWNLOAD))
  } else {
    Button::new("retry-history")
      .label(t(cx, Text::Retry))
      .on_click(|_, window, cx| main_window::restart(window, cx))
  };
  dialog
    .title(t(cx, Text::HistoryProblemTitle))
    .child(
      body(cx)
        .child(label(t(cx, Text::HistoryProblemEffect)))
        .child(label(t(cx, reason)))
        .when(failure.is_some(), |body| {
          body.child(
            LiveRegion::new("set-aside-failure", t(cx, Text::SetAsideFailed))
              .text_color(Palette::get(cx).danger),
          )
        })
        .child(details(failure.unwrap_or(&problem.error), cx)),
    )
    .footer(footer([
      first.primary(),
      Button::new("go-on-without-history")
        .outline()
        .label(t(cx, Text::GoOnWithoutHistory))
        .on_click(|_, window, cx| {
          window.close_dialog(cx);
          go_on(window, cx);
        }),
      Button::new("go-to-backups")
        .outline()
        .label(t(cx, Text::RestoreInstead))
        .on_click(|_, window, cx| {
          window.close_dialog(cx);
          cx.default_global::<State>().is_open = false;
          // The other notices wait for the next window, as they would cover Settings.
          cx.defer(|cx| main_window::show_with(ShowHistorySettings, cx));
        }),
      Button::new("start-empty")
        .outline()
        .label(t(cx, Text::StartEmpty))
        .on_click(|_, _, cx| go_to(Step::Confirm, cx)),
    ]))
}

fn confirmation(dialog: Dialog, is_moving: bool, cx: &App) -> Dialog {
  dialog
    .title(t(cx, Text::StartEmptyTitle))
    .child(
      body(cx)
        .child(label(t(cx, Text::StartEmptyEffect)))
        .child(label(t(cx, Text::StartEmptyKeeps))),
    )
    .footer(
      DialogFooter::new().children([
        Button::new("keep-history")
          .outline()
          .label(t(cx, Text::Cancel))
          .disabled(is_moving)
          .on_click(|_, _, cx| go_to(Step::Choose, cx)),
        Button::new("start-empty-now")
          .primary()
          .label(t(cx, Text::StartEmptyNow))
          .loading(is_moving)
          .on_click(set_aside),
      ]),
    )
}

fn way_back(dialog: Dialog, split: &Split, cx: &App) -> Dialog {
  let folder = split.folder.clone();
  dialog
    .title(t(cx, Text::HistorySplitTitle))
    .child(
      body(cx)
        .child(label(t(cx, Text::HistorySplitSteps)))
        .child(details(&described(split), cx)),
    )
    .footer(footer([
      Button::new("open-split-folder")
        .primary()
        .label(t(cx, Text::OpenSplitFolder))
        .on_click(move |_, _, cx| cx.open_with_system(&folder)),
      Button::new("quit-after-split")
        .outline()
        .label(t(cx, Text::QuitApp))
        .on_click(|_, _, cx| cx.defer(main_window::quit)),
    ]))
}

fn described(Split { folder, reason }: &Split) -> String {
  let data = folder.parent().unwrap_or(Path::new(""));
  format!("{}\n→ {}\n\n{reason}", folder.display(), data.display())
}

/// The first button is at the end of the row, and the keyboard reaches it before the
/// others.
fn footer<const N: usize>(buttons: [Button; N]) -> DialogFooter {
  DialogFooter::new()
    .flex_row_reverse()
    .justify_end()
    .flex_wrap()
    .children(buttons)
}

fn body(cx: &App) -> gpui::Div {
  div()
    .flex()
    .flex_col()
    .gap_3()
    .text_size(px(14.))
    .text_color(Palette::get(cx).muted_foreground)
}

/// For a report.
fn details(text: &str, cx: &App) -> impl IntoElement + use<> {
  let copy = if cx.global::<State>().is_copied {
    Text::Copied
  } else {
    Text::CopyDetails
  };
  let copied = text.to_owned();
  div()
    .flex()
    .flex_col()
    .items_start()
    .gap_2()
    .child(
      div()
        .w_full()
        .max_h(px(160.))
        .p_3()
        .rounded_md()
        .bg(Palette::get(cx).muted)
        .child(label(text.to_owned()))
        .overflow_y_scrollbar(),
    )
    .child(
      Button::new("copy-history-problem")
        .outline()
        .label(t(cx, copy))
        .on_click(move |_, _, cx| {
          cx.write_to_clipboard(ClipboardItem::new_string(copied.clone()));
          cx.default_global::<State>().is_copied = true;
          cx.refresh_windows();
        }),
    )
}

fn set_aside(_: &gpui::ClickEvent, _: &mut Window, cx: &mut App) {
  if cx.global::<State>().step == Step::Moving {
    return;
  }
  go_to(Step::Moving, cx);
  let moving = Backend::get(cx).set_history_aside();
  cx.spawn(async move |cx| {
    let moved = moving.settle().await;
    cx.update(|cx| finish(moved, cx));
  })
  .detach();
}

/// Where the dialog goes on, or `None` to start the app again.
fn after(moved: Result<SetAside, String>) -> Option<Step> {
  match moved {
    Ok(SetAside::Moved | SetAside::NotNeeded) => None,
    Ok(SetAside::Split { folder, reason }) => Some(split(folder, reason)),
    Err(error) => {
      tracing::error!(%error, "the history was not set aside");
      Some(Step::Failed(error))
    }
  }
}

fn split(folder: PathBuf, reason: String) -> Step {
  tracing::error!(folder = %folder.display(), %reason, "a part of the history is left");
  Step::Split(Split { folder, reason })
}

/// A restore in Settings has moved only a part of the history.
pub fn tell_split(folder: PathBuf, reason: String, cx: &mut App) {
  tell(split(folder, reason), cx);
}

fn finish(moved: Result<SetAside, String>, cx: &mut App) {
  let Some(step) = after(moved) else {
    // Trying again is still right if the app cannot start itself.
    go_to(Step::Choose, cx);
    main_window::restart_app(cx);
    return;
  };
  tell(step, cx);
}

/// Shows it wherever the user is.
fn tell(step: Step, cx: &mut App) {
  go_to(step, cx);
  let was_open = std::mem::replace(&mut cx.default_global::<State>().is_open, true);
  let is_seen = main_window::update(cx, |window, cx| {
    if !was_open {
      show(window, cx);
    }
  });
  if !is_seen {
    // It closed to the tray meanwhile. The next window shows what is open.
    main_window::show(cx);
  }
}

/// In place of a screen that shows the history. `None` when there is one.
pub fn notice(cx: &App) -> Option<AnyElement> {
  exists(cx).then(|| {
    placeholder(t(cx, Text::ArchiveUnavailable), cx)
      .text_color(Palette::get(cx).danger)
      .child(
        Button::new("show-history-problem")
          .outline()
          .label(t(cx, Text::ShowHistoryProblem))
          .on_click(|_, window, cx| show(window, cx)),
      )
      .into_any_element()
  })
}

#[cfg(test)]
mod tests {
  use gpui::TestAppContext;

  use super::*;
  use crate::{
    settings::Settings,
    tray,
    views::tests::{Interface, launch},
  };

  const GO_ON: &str = "Continue without history";
  const START_EMPTY: &str = "Start with an empty history…";
  const START_EMPTY_NOW: &str = "Start with an empty history";

  fn damage(is_newer: bool, cx: &mut TestAppContext) {
    let error = "the marker is damaged".to_owned();
    let problem = HistoryProblem { error, is_newer };
    cx.update(|cx| start(Some(problem), cx));
  }

  fn open(is_newer: bool, cx: &mut TestAppContext) -> Interface {
    damage(is_newer, cx);
    Interface::open(cx)
  }

  #[gpui::test]
  fn nothing_is_said_about_a_history_that_opens(cx: &mut TestAppContext) {
    let mut app = Interface::open(cx);
    assert_eq!(app.find("Button", GO_ON), None);
    app.press("secondary-3");
    assert_eq!(app.find("Button", "What can I do?"), None);
  }

  #[gpui::test]
  fn the_problem_comes_before_the_other_notices_and_can_be_seen_again(
    cx: &mut TestAppContext,
  ) {
    let mut app = open(false, cx);
    app.window.update(|window, cx| {
      cx.default_global::<State>().is_open = false;
      window.close_all_dialogs(cx);
      consent::ask(window, cx);
      main_window::keep_running(window, cx);
      cx.default_global::<State>().is_open = true;
    });
    app.settle();
    TestAppContext::update(&app.window, main_window::show);
    app.settle();
    let mut app = app.reopened();
    app.get("Label", "the marker is damaged");
    assert_eq!(app.find("Button", "Share"), None);
    app.press("escape");
    assert_eq!(app.find("Button", GO_ON), None);
    app.activate("Button", "Don't share");

    app.press("secondary-3");
    app.activate("Button", "What can I do?");
    app.activate("Button", GO_ON);
    assert_eq!(app.find("Button", GO_ON), None);
  }

  /// In the tray nobody would learn that nothing is recorded.
  #[gpui::test]
  fn a_start_by_the_system_shows_the_problem(cx: &mut TestAppContext) {
    damage(false, cx);
    let _runtime = launch(Settings::in_memory(), None, true, cx);
    assert_eq!(cx.windows().len(), 1);
  }

  #[gpui::test]
  fn trying_again_comes_first_unless_a_newer_app_is_needed(
    cx: &mut TestAppContext,
    newer: &mut TestAppContext,
  ) {
    let mut app = open(false, cx);
    app.get("Button", "Try again");
    assert_eq!(app.find("Button", "Open download page"), None);

    let mut app = open(true, newer);
    app.get("Button", "Open download page");
    assert_eq!(app.find("Button", "Try again"), None);
  }

  #[gpui::test]
  fn an_empty_history_needs_a_second_yes(cx: &mut TestAppContext) {
    let mut app = open(false, cx);
    for refusal in ["Cancel", "escape"] {
      app.activate("Button", START_EMPTY);
      app.get("Button", START_EMPTY_NOW);
      assert_eq!(app.find("Button", GO_ON), None);
      if refusal == "escape" {
        app.press(refusal);
      } else {
        app.activate("Button", refusal);
      }
      app.get("Button", GO_ON);
    }
  }

  #[gpui::test]
  fn the_app_starts_again_to_try_again_and_with_an_empty_history(
    cx: &mut TestAppContext,
    other: &mut TestAppContext,
  ) {
    let mut app = open(false, cx);
    let mut restart = app.window.expect_restart();
    app.activate("Button", "Try again");
    assert!(restart.try_recv().unwrap().is_some());

    let mut app = open(false, other);
    let mut restart = app.window.expect_restart();
    app.activate("Button", START_EMPTY);
    assert!(restart.try_recv().unwrap().is_none());
    app.activate("Button", START_EMPTY_NOW);
    assert!(restart.try_recv().unwrap().is_some());
  }

  #[gpui::test]
  fn a_half_move_of_a_restore_is_told_over_settings(cx: &mut TestAppContext) {
    let mut app = open(false, cx);
    app.activate("Button", "Restore a backup…");
    TestAppContext::update(&app.window, |cx| {
      tell_split("aside".into(), "locked".to_owned(), cx);
    });
    app.settle();
    app.get("Button", "Open the folder");
    assert_eq!(app.find("Button", "Try again"), None);
  }

  #[gpui::test]
  fn a_failed_move_leads_back_and_a_half_one_names_the_folder(cx: &mut TestAppContext) {
    let mut app = open(false, cx);
    TestAppContext::update(&app.window, |cx| {
      finish(Err("no space".to_owned()), cx);
    });
    app.settle();
    app.get("Label", "no space");
    app.get("Button", "Try again");

    let folder = Path::new("data").join("hv-database-unopened-1");
    let split = SetAside::Split {
      folder: folder.clone(),
      reason: "locked".to_owned(),
    };
    TestAppContext::update(&app.window, |cx| finish(Ok(split), cx));
    app.settle();
    let details = format!("{}\n→ data\n\nlocked", folder.display());
    app.get("Label", &details);
    // A start would take what is left for no history at all.
    assert_eq!(app.find("Button", "Try again"), None);
    app.activate("Button", "Copy details");
    app.get("Button", "Copied");
    let copied = app.window.read_from_clipboard().and_then(|it| it.text());
    assert_eq!(copied, Some(details));
  }

  /// Such as while a slow disk still moves the files.
  #[gpui::test]
  fn a_failure_without_a_window_opens_one(cx: &mut TestAppContext) {
    let mut app = open(false, cx);
    app.window.update(main_window::keep_running);
    app.settle();
    assert!(!app.is_open());
    TestAppContext::update(&app.window, |cx| {
      finish(Err("no space".to_owned()), cx);
    });
    app.settle();
    app.reopened().get("Label", "no space");
  }

  /// The question was dismissed with the window, and another window is open by now.
  #[gpui::test]
  fn a_failure_shows_in_the_window_that_is_open(cx: &mut TestAppContext) {
    let mut app = open(false, cx);
    app.window.update(|window, cx| {
      dismiss(window, cx);
      main_window::keep_running(window, cx);
    });
    app.settle();
    TestAppContext::update(&app.window, main_window::show);
    app.settle();
    let mut app = app.reopened();
    assert_eq!(app.find("Button", GO_ON), None);
    TestAppContext::update(&app.window, |cx| finish(Err("no space".to_owned()), cx));
    app.settle();
    app.get("Label", "no space");
  }

  #[gpui::test]
  fn closing_the_window_takes_the_question_away(cx: &mut TestAppContext) {
    let mut app = open(false, cx);
    app.window.update(|_, cx| cx.set_global(tray::OnDesktop));
    app.activate("Button", START_EMPTY);
    assert!(!app.window.simulate_close());
    app.settle();
    assert_eq!(app.find("Button", START_EMPTY_NOW), None);
    app.get("Button", "Continue in background");
  }
}
