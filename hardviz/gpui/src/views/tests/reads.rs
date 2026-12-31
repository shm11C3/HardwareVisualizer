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

/// What is read again while this many times five seconds pass.
fn polled(app: &mut Interface, steps: usize) -> Vec<&'static str> {
  app.settle();
  reads(app);
  for _ in 0..steps {
    app.window.executor().advance_clock(Duration::from_secs(5));
    app.settle();
  }
  reads(app).into_iter().collect()
}

/// Reading what nobody sees costs power for nothing.
#[gpui::test]
fn only_what_is_on_screen_is_read_again(cx: &mut TestAppContext) {
  const LIVE: [&str; 4] = [
    "cooling_devices",
    "cpu_temperatures",
    "network",
    "processes",
  ];
  /// And a little more: the drives are read once a minute.
  const MINUTE: usize = 13;
  const NOTHING: [&str; 0] = [];

  let mut app = Interface::open(cx);
  // The charts would be drawn thousands of times.
  app.press("secondary-2");
  app.window.update(|_, cx| cx.set_reduce_motion(true));
  assert_eq!(polled(&mut app, MINUTE), ["storage_health"]);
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
  assert_eq!(polled(&mut app, MINUTE), NOTHING);
  app.press("secondary-3");
  assert_eq!(polled(&mut app, MINUTE), ["apps", "gpu_names", "history"]);
  app.activate("Tab", "Cooling");
  assert_eq!(polled(&mut app, MINUTE), NOTHING);

  app.press("secondary-1");
  assert_eq!(polled(&mut app, MINUTE), LIVE);
  // The small window has only the readings.
  app.resize(size(px(400.), px(300.)));
  assert_eq!(polled(&mut app, MINUTE), NOTHING);
  app.resize(size(px(1_400.), px(900.)));
  assert_eq!(polled(&mut app, MINUTE), LIVE);
  let show = |app: &mut Interface, visibility| {
    app.window.simulate_visibility_change(visibility);
  };
  show(&mut app, WindowVisibility::Hidden);
  assert_eq!(polled(&mut app, MINUTE), NOTHING);
  show(&mut app, WindowVisibility::Visible);
  assert_eq!(polled(&mut app, MINUTE), LIVE);
}

#[gpui::test]
fn a_folded_group_is_not_read_and_stays_folded(
  cx: &mut TestAppContext,
  next: &mut TestAppContext,
) {
  let folder = tempfile::tempdir().unwrap();
  let open = |cx: &mut TestAppContext| {
    let mut app = Interface::open_in(folder.path(), cx);
    // The charts would be drawn thousands of times.
    app.window.update(|_, cx| cx.set_reduce_motion(true));
    app
  };
  let groups = [
    ("CPU temperatures", "cpu_temperatures"),
    ("Cooling and power devices", "cooling_devices"),
  ];
  let mut app = open(cx);
  for (group, read) in groups {
    assert!(app.get("Button", group).is("expanded"));
    app.activate("Button", group);
    assert!(!app.get("Button", group).is("expanded"));
    assert!(!polled(&mut app, 1).contains(&read), "{group}");
    app.activate("Button", group);
    assert!(polled(&mut app, 1).contains(&read), "{group}");
  }

  app.activate("Button", groups[0].0);
  let mut app = open(next);
  assert!(!app.get("Button", groups[0].0).is("expanded"));
  assert!(app.get("Button", groups[1].0).is("expanded"));
  assert!(!polled(&mut app, 1).contains(&groups[0].1));
}
