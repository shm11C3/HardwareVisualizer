use gpui::TestAppContext;
use tempfile::tempdir;

use super::*;
use crate::{
  notices::consent,
  update::{self, Step},
};

const ENTRY: &str = "Update to v9.1.0";

fn find(app: &mut Interface, version: Option<&str>, is_first: bool) {
  TestAppContext::update(&app.window, |cx| update::found(version, is_first, cx));
  app.settle();
}

fn is_told(app: &mut Interface) -> bool {
  app.find("Button", "Later").is_some()
}

/// Opens the window again after it was closed to the tray.
fn come_back(mut app: Interface) -> Interface {
  app.window.update(main_window::keep_running);
  app.settle();
  TestAppContext::update(&app.window, main_window::show);
  app.settle();
  app.reopened()
}

#[gpui::test]
fn a_version_is_announced_once_and_stays_in_the_menu(
  cx: &mut TestAppContext,
  next: &mut TestAppContext,
) {
  let folder = tempdir().unwrap();
  let mut app = Interface::open_in(folder.path(), cx);
  assert_eq!(app.find("Button", ENTRY), None);
  find(&mut app, Some("9.1.0"), true);
  app.get("Label", "New version: v9.1.0");
  app.activate("Button", "Later");
  assert!(!is_told(&mut app));
  app.activate("Button", ENTRY);
  assert!(is_told(&mut app));
  app.press("escape");
  assert!(!is_told(&mut app));

  let mut app = Interface::open_in(folder.path(), next);
  find(&mut app, Some("9.1.0"), true);
  assert!(!is_told(&mut app));
  app.get("Button", ENTRY);
  // Withdrawn, and then replaced.
  find(&mut app, None, false);
  assert_eq!(app.find("Button", ENTRY), None);
  find(&mut app, Some("9.1.1"), true);
  assert!(is_told(&mut app));
}

#[gpui::test]
fn a_later_check_does_not_interrupt(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  find(&mut app, Some("9.1.0"), false);
  app.get("Button", ENTRY);
  assert!(!is_told(&mut app));
  let mut app = come_back(app);
  assert!(is_told(&mut app));
  // Closing the window is no answer.
  let mut app = come_back(app);
  assert!(is_told(&mut app));
  app.press("escape");
  let mut app = come_back(app);
  assert!(!is_told(&mut app));
}

#[gpui::test]
fn an_open_dialog_offers_what_the_last_check_found(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  find(&mut app, Some("9.1.0"), true);
  find(&mut app, Some("9.1.1"), false);
  app.get("Label", "New version: v9.1.1");
  app.activate("Button", "Later");
  let mut app = come_back(app);
  assert!(!is_told(&mut app));
}

#[gpui::test]
fn it_waits_for_the_question_that_is_open(
  cx: &mut TestAppContext,
  other: &mut TestAppContext,
) {
  for (answer, cx) in [("Share", cx), ("escape", other)] {
    let mut app = Interface::open(cx);
    app.window.update(consent::ask);
    app.settle();
    find(&mut app, Some("9.1.0"), true);
    assert!(!is_told(&mut app));
    if answer == "escape" {
      app.press(answer);
    } else {
      app.activate("Button", answer);
    }
    assert!(is_told(&mut app), "{answer}");
  }
}

/// The version was announced before, so only the wish brings the dialog back.
#[gpui::test]
fn a_wish_during_another_question_comes_after_it(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  find(&mut app, Some("9.1.0"), true);
  app.activate("Button", "Later");
  app.window.update(consent::ask);
  app.settle();
  TestAppContext::update(&app.window, main_window::show_update);
  app.settle();
  assert!(!is_told(&mut app));
  app.activate("Button", "Share");
  assert!(is_told(&mut app));
  // Asking for what is open already is no further wish.
  app.window.update(update::show);
  app.press("escape");
  app.window.update(update::offer);
  app.settle();
  assert!(!is_told(&mut app));
}

#[gpui::test]
fn the_tray_leaves_the_mini_monitor_for_it(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  app
    .window
    .update(|window, cx| main_window::set_mini(true, window, cx));
  app.settle();
  let mut app = app.reopened();
  find(&mut app, Some("9.1.0"), true);
  assert!(!is_told(&mut app));
  TestAppContext::update(&app.window, main_window::show_update);
  app.settle();
  let mut app = app.reopened();
  assert!(is_told(&mut app));
  app.get("Button", ENTRY);
}

#[gpui::test]
fn the_release_notes_open_in_the_browser(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  find(&mut app, Some("9.1.0-10002"), true);
  app.activate("Button", "Release notes");
  let page = "https://github.com/shm11C3/HardwareVisualizer/releases/tag/v9.1.0-alpha.2";
  assert_eq!(app.window.opened_url().as_deref(), Some(page));
  assert!(is_told(&mut app));
}

fn reach(app: &mut Interface, step: Step) {
  TestAppContext::update(&app.window, |cx| update::reached(step, cx));
  app.settle();
}

/// The demo has nothing to download and to install, so this is about the rest.
#[cfg(not(windows))]
#[gpui::test]
fn the_app_starts_again_after_the_update(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  let mut restart = app.window.expect_restart();
  find(&mut app, Some("9.1.0"), true);
  app.get("Status", "The app starts again after the update.");
  assert!(restart.try_recv().unwrap().is_none());
  app.activate("Button", "Update now");
  assert!(restart.try_recv().unwrap().is_some());
}

#[gpui::test]
fn a_download_can_be_cancelled_but_not_an_installation(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  find(&mut app, Some("9.1.0"), true);
  reach(&mut app, Step::Downloading(Some(40)));
  app.get("Status", "Downloading the update…");
  app.get("ProgressIndicator", "Downloading the update…");
  assert_eq!(app.find("Button", "Update now"), None);
  // What a check finds in the meantime does not change what is under way.
  find(&mut app, Some("9.2.0"), true);
  app.get("Label", "New version: v9.1.0");
  app.activate("Button", "Cancel");
  assert_eq!(app.find("Status", "Downloading the update…"), None);
  app.activate("Button", ENTRY);
  assert!(is_told(&mut app));

  reach(&mut app, Step::Installing);
  app.press("escape");
  app.get("Status", "Installing the update…");
  assert!(!is_told(&mut app));
}

#[gpui::test]
fn a_failure_is_explained_and_can_be_tried_again(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  find(&mut app, Some("9.1.0"), true);
  reach(&mut app, Step::Failed("no network".into()));
  app.get("Status", "The update failed: no network");
  app.get("Button", "Try again");
  app.activate("Button", "Open download page");
  assert!(app.window.opened_url().is_some());
  // A newer one has not failed yet.
  find(&mut app, Some("9.2.0"), true);
  app.press("escape");
  app.activate("Button", "Update to v9.2.0");
  app.get("Button", "Update now");
}

/// The first close has a question of its own, which is the only one then.
#[gpui::test]
fn closing_the_window_takes_it_away(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  app
    .window
    .update(|_, cx| cx.set_global(crate::tray::OnDesktop));
  find(&mut app, Some("9.1.0"), true);
  assert!(!app.window.simulate_close());
  app.settle();
  assert!(!is_told(&mut app));
  app.get("Button", "Continue in background");
}
