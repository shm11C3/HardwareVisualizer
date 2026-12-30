use std::{collections::BTreeSet, time::Duration};

use gpui::{TestAppContext, WindowVisibility};

use super::*;

/// What was read since the last call.
fn reads(app: &mut Interface) -> BTreeSet<&'static str> {
  let backend = app.window.read(Backend::get);
  let reads = std::mem::take(&mut *backend.reads.lock().unwrap());
  let name = |read: &'static str| {
    let call = read.trim_start_matches("machine").split('(').next();
    call.unwrap().trim_start_matches(['.', ':'])
  };
  reads.into_iter().map(name).collect()
}

/// What is read again in a little more than a minute.
fn polled(app: &mut Interface) -> Vec<&'static str> {
  app.settle();
  reads(app);
  for _ in 0..13 {
    app.window.executor().advance_clock(Duration::from_secs(5));
    app.settle();
  }
  reads(app).into_iter().collect()
}

/// Reading what nobody sees costs power for nothing.
#[gpui::test]
fn only_what_is_on_screen_is_read_again(cx: &mut TestAppContext) {
  const LIVE: [&str; 3] = ["cooling_devices", "cpu_temperatures", "processes"];
  const NOTHING: [&str; 0] = [];

  let mut app = Interface::open(cx);
  // The charts would be drawn thousands of times.
  app.press("secondary-2");
  app.window.update(|_, cx| cx.set_reduce_motion(true));
  assert_eq!(polled(&mut app), ["storage_health"]);
  app.press("secondary-,");
  // 1.x may have converted the history in the meantime.
  let backend = app.window.read(Backend::get);
  assert!(
    backend
      .reads
      .lock()
      .unwrap()
      .contains(&"machine.old_copy()")
  );
  assert_eq!(polled(&mut app), NOTHING);
  app.press("secondary-3");
  assert_eq!(polled(&mut app), ["gpu_names", "history"]);
  app.activate("Tab", "Cooling");
  assert_eq!(polled(&mut app), NOTHING);

  app.press("secondary-1");
  assert_eq!(polled(&mut app), LIVE);
  // The small window has only the readings.
  app.resize(size(px(400.), px(300.)));
  assert_eq!(polled(&mut app), NOTHING);
  app.resize(size(px(1_400.), px(900.)));
  assert_eq!(polled(&mut app), LIVE);
  let show = |app: &mut Interface, visibility| {
    app.window.simulate_visibility_change(visibility);
  };
  show(&mut app, WindowVisibility::Hidden);
  assert_eq!(polled(&mut app), NOTHING);
  show(&mut app, WindowVisibility::Visible);
  assert_eq!(polled(&mut app), LIVE);
}
