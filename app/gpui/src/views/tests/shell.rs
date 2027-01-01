use gpui::TestAppContext;
use tempfile::tempdir;

use super::*;

const SCREENS: [(&str, &str); 4] = [
  ("secondary-1", "Performance"),
  ("secondary-2", "System Specifications"),
  ("secondary-3", "Insights"),
  ("secondary-,", "Settings"),
];

fn assert_only_open(app: &mut Interface, screen: &str) {
  for (_, name) in SCREENS {
    assert_eq!(
      app.get("Tab", name).is("selected"),
      name == screen,
      "{name}"
    );
  }
}

#[gpui::test]
fn the_menu_and_the_shortcuts_open_every_screen(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  assert_only_open(&mut app, "Performance");
  for (keys, name) in SCREENS.into_iter().rev() {
    app.press(keys);
    assert_only_open(&mut app, name);
  }
  for (_, name) in SCREENS.into_iter().rev() {
    app.activate("Tab", name);
    assert_only_open(&mut app, name);
  }
}

/// The control with the focus goes away together with its screen.
#[gpui::test]
fn the_shortcuts_work_after_a_focused_control_is_gone(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  app.press("secondary-,");
  app.focus("Switch", "Record history");
  app.press("secondary-2");
  app.press("secondary-3");
  assert_only_open(&mut app, "Insights");
}

#[gpui::test]
fn the_next_start_opens_the_same_screen_and_menu(
  cx: &mut TestAppContext,
  next: &mut TestAppContext,
) {
  let folder = tempdir().unwrap();
  let mut app = Interface::open_in(folder.path(), cx);
  app.activate("Tab", "Insights");
  app.activate("Button", "Expand menu");
  assert!(app.get("Button", "Collapse menu").is("expanded"));

  let mut app = Interface::open_in(folder.path(), next);
  assert_only_open(&mut app, "Insights");
  assert!(app.get("Button", "Collapse menu").is("expanded"));
}

#[gpui::test]
fn a_narrow_window_has_no_room_for_an_open_menu(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  app.activate("Button", "Expand menu");
  app.resize(size(px(900.), px(800.)));
  assert_eq!(app.find("Button", "Collapse menu"), None);
  assert_eq!(app.find("Button", "Expand menu"), None);
  // It is open again when there is room, because the user left it open.
  app.resize(size(px(1_300.), px(800.)));
  assert!(app.get("Button", "Collapse menu").is("expanded"));
}
