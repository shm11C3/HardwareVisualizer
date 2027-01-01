//! The menu bar, which only macOS shows.

use gpui::{Action, App, OwnedMenuItem, TestAppContext};

use super::*;
use crate::views::shell::{ShowAbout, ShowInsights};
use crate::window::app_menu::{CloseWindow, Quit};

/// The names of the menus with those of their items.
fn menus(cx: &App) -> Vec<(String, Vec<String>)> {
  let name = |item: OwnedMenuItem| match item {
    OwnedMenuItem::Action { name, .. } => Some(name),
    OwnedMenuItem::SystemMenu(menu) => Some(menu.name.to_string()),
    OwnedMenuItem::Separator | OwnedMenuItem::Submenu(_) => None,
  };
  let menus = cx.get_menus().unwrap().into_iter();
  menus
    .map(|menu| {
      let items = menu.items.into_iter().filter_map(name).collect();
      (menu.name.to_string(), items)
    })
    .collect()
}

fn items(cx: &App, menu: &str) -> Vec<String> {
  let mut menus = menus(cx).into_iter();
  menus.find(|(name, _)| name == menu).unwrap().1
}

impl Interface {
  fn choose(&mut self, action: impl Action) {
    TestAppContext::update(&self.window, |cx| cx.dispatch_action(&action));
    self.settle();
  }
}

#[gpui::test]
fn the_menu_bar_follows_the_language_and_full_screen(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  app.window.update(|_, cx| {
    let names = menus(cx).into_iter().map(|(name, _)| name);
    let names = names.collect::<Vec<_>>();
    let expected = [
      "HardwareVisualizer",
      "File",
      "Edit",
      "View",
      "Window",
      "Help",
    ];
    assert_eq!(names, expected);
    assert_eq!(items(cx, "View").last().unwrap(), "Enter full screen");
  });
  app.press("f11");
  app.window.update(|_, cx| {
    assert_eq!(items(cx, "View").last().unwrap(), "Exit full screen");
    Settings::update(cx, |values| values.language = Some(Language::Ja));
  });
  app.settle();
  app.window.update(|_, cx| {
    assert_eq!(items(cx, "表示").last().unwrap(), "全画面表示を終了");
    assert_eq!(items(cx, "ファイル"), ["ウィンドウを閉じる"]);
  });
}

/// An item without anything that takes its action is gray for ever. Those of the menu
/// Edit need a field with the focus.
#[gpui::test]
fn every_item_does_something(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  let check = |cx: &mut App| {
    let mut count = 0;
    for item in cx
      .get_menus()
      .unwrap()
      .into_iter()
      .flat_map(|menu| menu.items)
    {
      if let OwnedMenuItem::Action {
        name,
        action,
        os_action: None,
        ..
      } = item
      {
        assert!(cx.is_action_available(action.as_ref()), "{name}");
        count += 1;
      }
    }
    assert_eq!(count, 14);
  };
  TestAppContext::update(&app.window, check);
  app.window.update(main_window::keep_running);
  app.settle();
  assert!(!app.is_open());
  TestAppContext::update(&app.window, check);
}

#[gpui::test]
fn the_menu_bar_shows_screens(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  app.choose(ShowInsights);
  assert!(app.get("Tab", "Insights").is("selected"));
  app.choose(ShowAbout);
  app.is_at_about();
  // The question is answered first.
  app.window.update(crate::notices::consent::ask);
  app.settle();
  app.choose(ShowInsights);
  app.activate("Button", "Share");
  app.is_at_about();

  // The app goes on without a window, and the menu bar is still there.
  app.choose(ShowInsights);
  // The platform of the tests does not notice that its active window is gone.
  app.window.deactivate_window();
  app.window.update(main_window::keep_running);
  app.settle();
  app.choose(ShowAbout);
  app.follow();
  app.is_at_about();

  // The mini monitor is a window of its own.
  app
    .window
    .update(|window, cx| main_window::set_mini(true, window, cx));
  app.settle();
  app.follow();
  app.choose(ShowAbout);
  app.follow();
  app.is_at_about();
}

#[gpui::test]
fn the_wheel_leaves_the_place_that_the_menu_bar_showed(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  app.choose(ShowAbout);
  let shown = app.window.debug_bounds("about").unwrap();
  app.turn_wheel("about", 2.);
  // What is read later draws the settings again.
  app.window.update(|window, _| window.refresh());
  app.settle();
  let left = app.window.debug_bounds("about").unwrap();
  assert!(left.top() > shown.top());
}

impl Interface {
  fn is_at_about(&mut self) {
    assert!(self.get("Tab", "Settings").is("selected"));
    let section = self.focused().unwrap();
    assert_eq!(
      (section.role.as_str(), section.name.as_str()),
      ("Group", "About")
    );
    let bounds = self.window.debug_bounds("about").unwrap();
    let window = self.window.update(|window, _| window.viewport_size());
    assert!(bounds.top() >= px(0.) && bounds.bottom() <= window.height);
  }
}

/// Also while a question is open, which gets neither.
#[gpui::test]
fn command_q_ends_the_app(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  app.window.update(crate::notices::consent::ask);
  app.settle();
  app.press("cmd-q");
  assert!(!app.is_open());
}

/// The tests have no tray icon, so closing the window ends the app.
#[gpui::test]
fn command_w_closes_the_window(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  app.press("cmd-w");
  assert!(!app.is_open());
}

/// The window can be gone while the menu bar is still there.
#[gpui::test]
fn the_app_can_end_without_a_window(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  app.window.update(main_window::keep_running);
  app.settle();
  app.choose(CloseWindow);
  app.choose(Quit);
  assert!(!app.is_open());
}
