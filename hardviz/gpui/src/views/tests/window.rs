use gpui::TestAppContext;
use hardviz_product_analytics::PerformanceView;
use tempfile::tempdir;

use super::*;

/// The tests have no tray icon, so there is no other way back to the app.
#[gpui::test]
fn closing_ends_the_app_and_the_next_window_has_the_same_size(
  cx: &mut TestAppContext,
  next: &mut TestAppContext,
) {
  let folder = tempdir().unwrap();
  let mut app = Interface::open_in(folder.path(), cx);
  app.resize(size(px(1_000.), px(700.)));
  assert!(!app.window.simulate_close());
  app.settle();
  assert!(!app.is_open());

  let mut app = Interface::open_in(folder.path(), next);
  let bounds = app.window.update(|window, _| window.bounds());
  assert_eq!(bounds.size, size(px(1_000.), px(700.)));
}

/// Such as when the user signs out or shuts the system down.
#[gpui::test]
fn the_end_of_the_app_saves_the_place_of_an_open_window(cx: &mut TestAppContext) {
  let folder = tempdir().unwrap();
  let mut app = Interface::open_in(folder.path(), cx);
  app.resize(size(px(1_000.), px(700.)));
  TestAppContext::update(&app.window, |cx| cx.shutdown());
  let saved = std::fs::read(folder.path().join("store.json")).unwrap();
  let saved: Value = serde_json::from_slice(&saved).unwrap();
  assert_eq!(saved["windowPlacement"]["width"], 1_000.);
}

/// 1.x keeps it in real pixels. The display of a test has a scale of 1 on every
/// system but Windows and macOS, where it is no real one.
#[cfg(target_os = "linux")]
#[gpui::test]
fn the_first_window_is_as_large_as_in_1_x(
  cx: &mut TestAppContext,
  next: &mut TestAppContext,
) {
  let folder = tempdir().unwrap();
  let old = r#"{ "main": { "width": 1100, "height": 750, "x": 60, "y": 40,
    "prev_x": 0, "prev_y": 0, "maximized": false, "visible": true,
    "decorated": true, "fullscreen": false } }"#;
  std::fs::write(folder.path().join(".window-state.json"), old).unwrap();
  let mut app = Interface::open_in(folder.path(), cx);
  let bounds = app.window.update(|window, _| window.bounds());
  assert_eq!(bounds.size, size(px(1_100.), px(750.)));
  assert_eq!(bounds.origin, gpui::point(px(60.), px(40.)));

  // Only once.
  app.resize(size(px(1_000.), px(700.)));
  assert!(!app.window.simulate_close());
  app.settle();
  let mut app = Interface::open_in(folder.path(), next);
  assert_eq!(app.size(), size(px(1_000.), px(700.)));
}

#[gpui::test]
fn full_screen_hides_the_closed_menu_and_is_there_after_a_restart(
  cx: &mut TestAppContext,
  next: &mut TestAppContext,
) {
  let folder = tempdir().unwrap();
  let mut app = Interface::open_in(folder.path(), cx);
  app.resize(size(px(1_300.), px(800.)));
  app.activate("Button", "Enter full screen");
  assert!(app.is_full_screen());
  assert_eq!(app.find("Tab", "Insights"), None);
  app.press("secondary-3");
  app.activate("Button", "Expand menu");
  assert!(app.get("Tab", "Insights").is("selected"));
  app.get("Button", "Exit full screen");
  app.activate("Button", "Collapse menu");
  assert!(!app.window.simulate_close());
  app.settle();

  let mut app = Interface::open_in(folder.path(), next);
  assert!(app.is_full_screen());
  app.resize(size(px(1_300.), px(800.)));
  app.activate("Button", "Exit full screen");
  assert!(!app.is_full_screen());
  app.get("Tab", "Insights");
  app.press("f11");
  assert!(app.is_full_screen());
  app.hold("leave-full-screen", Duration::ZERO, false);
  assert!(!app.is_full_screen());
}

#[gpui::test]
fn f11_works_while_a_question_is_open(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  app.window.update(crate::notices::consent::ask);
  app.settle();
  app.get("Button", "Share");
  app.press("f11");
  assert!(app.is_full_screen());
}

/// Nothing else would lead to the other screens.
#[gpui::test]
fn a_narrow_full_screen_keeps_the_menu(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  app.resize(size(px(900.), px(800.)));
  app.press("f11");
  assert!(app.is_full_screen());
  app.get("Tab", "Insights");
  app.activate("Button", "Exit full screen");
  assert!(!app.is_full_screen());
  // The button keeps the focus although it has another name now.
  assert_eq!(app.focused().unwrap().name, "Enter full screen");
}

/// The mini monitor is small when it opens, and the usual window comes back in full
/// screen.
#[gpui::test]
fn the_mini_monitor_does_not_open_in_full_screen(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  app.resize(size(px(1_300.), px(800.)));
  app.press("f11");
  app.activate("Button", "Mini monitor");
  app.follow();
  assert!(!app.is_full_screen());
  app.press("escape");
  app.follow();
  assert!(app.is_full_screen());
}

impl Interface {
  fn is_full_screen(&mut self) -> bool {
    self.window.update(|window, _| window.is_fullscreen())
  }

  /// Goes on in the window that took the place of the first one.
  pub fn follow(&mut self) {
    let windows = self.window.windows();
    assert_eq!(windows.len(), 1);
    self.window = VisualTestContext::from_window(windows[0], &self.window);
    self.window.simulate_accessibility_activation();
    self.settle();
  }

  fn size(&mut self) -> Size<Pixels> {
    self.window.update(|window, _| window.bounds().size)
  }
}

#[gpui::test]
fn the_mini_monitor_has_a_size_of_its_own(
  cx: &mut TestAppContext,
  next: &mut TestAppContext,
) {
  let folder = tempdir().unwrap();
  let mut app = Interface::open_in(folder.path(), cx);
  app.resize(size(px(1_000.), px(700.)));
  app.activate("Button", "Mini monitor");
  app.follow();
  assert_eq!(app.size(), size(px(420.), px(220.)));
  assert!(app.find("Navigation", "HardwareVisualizer").is_none());

  // It stays the mini monitor at any size, also after a restart.
  app.resize(size(px(900.), px(600.)));
  assert!(app.find("Navigation", "HardwareVisualizer").is_none());
  assert!(!app.window.simulate_close());
  app.settle();

  let mut app = Interface::open_in(folder.path(), next);
  assert_eq!(app.size(), size(px(900.), px(600.)));
  app.activate("Button", "Back to the full window");
  app.follow();
  assert_eq!(app.size(), size(px(1_000.), px(700.)));
  app.get("Navigation", "HardwareVisualizer");
}

/// It has no number of bytes in use, whichever view it was opened from.
#[gpui::test]
fn the_mini_monitor_does_not_read_the_memory(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  app.activate("Tab", "Monitor");
  app.activate("Button", "Mini monitor");
  app.follow();
  let live = app.window.update(|_, cx| main_window::live(cx));
  app
    .window
    .update(|_, cx| live.update(cx, |live, _| live.memory_bytes = None));
  app.pause(Duration::from_secs(4));
  let bytes = app.window.update(|_, cx| live.read(cx).memory_bytes);
  assert!(bytes.is_none());
}

#[gpui::test]
fn analytics_follow_the_view_of_performance(
  cx: &mut TestAppContext,
  next: &mut TestAppContext,
) {
  let folder = tempdir().unwrap();
  let mut app = Interface::open_in(folder.path(), cx);
  let view = |app: &mut Interface| {
    let view = |cx: &mut gpui::App| Backend::get(cx).analytics().performance_view();
    app.window.update(|_, cx| view(cx))
  };
  assert_eq!(view(&mut app), PerformanceView::Panels);
  app.activate("Tab", "Monitor");
  assert_eq!(view(&mut app), PerformanceView::Monitor);
  app.activate("Button", "Mini monitor");
  app.follow();
  assert_eq!(view(&mut app), PerformanceView::Compact);
  app.press("escape");
  app.follow();
  assert_eq!(view(&mut app), PerformanceView::Monitor);

  // Saved, and not lost when a setting changes.
  let mut app = Interface::open_in(folder.path(), next);
  assert_eq!(view(&mut app), PerformanceView::Monitor);
  app
    .window
    .update(|_, cx| Settings::update(cx, |values| values.burn_in_shift = true));
  app.settle();
  assert_eq!(view(&mut app), PerformanceView::Monitor);
}

#[gpui::test]
fn escape_and_the_shortcuts_leave_the_mini_monitor(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  app.activate("Button", "Mini monitor");
  app.follow();
  app.press("secondary-1");
  assert!(app.find("Navigation", "HardwareVisualizer").is_none());
  app.press("escape");
  app.follow();
  assert!(app.get("Tab", "Performance").is("selected"));

  app.activate("Button", "Mini monitor");
  app.follow();
  app.press("secondary-2");
  app.follow();
  assert!(app.get("Tab", "System Specifications").is("selected"));
}

#[gpui::test]
fn a_mini_monitor_saved_with_another_screen_stays_closed(
  cx: &mut TestAppContext,
  next: &mut TestAppContext,
) {
  let folder = tempdir().unwrap();
  let saved = r#"{ "display": "insights", "performanceCompactExpanded": true }"#;
  std::fs::write(folder.path().join("store.json"), saved).unwrap();
  let mut app = Interface::open_in(folder.path(), cx);
  app.resize(size(px(1_000.), px(700.)));
  app.press("secondary-1");
  assert!(!app.window.simulate_close());
  app.settle();

  let mut app = Interface::open_in(folder.path(), next);
  assert_eq!(app.size(), size(px(1_000.), px(700.)));
  app.get("Navigation", "HardwareVisualizer");
}
