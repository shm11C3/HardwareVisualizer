use gpui::TestAppContext;
use tempfile::tempdir;

use super::*;
use crate::{consent, update, views::shell::ShowUpdate};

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
  app.window.update(update::show);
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
  TestAppContext::update(&app.window, |cx| main_window::show_with(ShowUpdate, cx));
  app.settle();
  let mut app = app.reopened();
  assert!(is_told(&mut app));
  app.get("Button", ENTRY);
}

#[gpui::test]
fn the_page_of_the_release_opens_in_the_browser(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  find(&mut app, Some("9.1.0-10002"), true);
  app.activate("Button", "Open download page");
  let page = "https://github.com/shm11C3/HardwareVisualizer/releases/tag/v9.1.0-alpha.2";
  assert_eq!(app.window.opened_url().as_deref(), Some(page));
  assert!(!is_told(&mut app));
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
