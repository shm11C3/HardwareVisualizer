use gpui::TestAppContext;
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
