use std::time::Duration;

use gpui::{TestAppContext, px, size};
use hardviz_persistence::cooling_verdict::{Level, Reading};
use tempfile::tempdir;

use super::*;
use crate::{
  backend::{Cooling, demo},
  insights::hardware_changes::Edit,
  text::i18n::Text,
  views::insights::export::ExportForm,
};

const ESTABLISHING: Level = Level::Establishing {
  qualifying_days: 3,
  required_days: 7,
};

#[gpui::test]
fn stepping_back_in_time_leaves_the_latest_period_and_returns(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  app.press("secondary-3");
  app.activate("Tab", "24h");
  assert!(app.get("Tab", "24h").is("selected"));
  assert!(!app.get("Button", "Newer").is_enabled());

  app.activate("Button", "Older");
  assert!(!app.get("Tab", "24h").is("selected"));
  app.activate("Button", "Newer");
  assert!(app.get("Tab", "24h").is("selected"));

  app.activate("Button", "Older");
  app.activate("Button", "Older");
  app.activate("Button", "Back to latest");
  assert!(app.get("Tab", "24h").is("selected"));
  assert_eq!(app.find("Button", "Back to latest"), None);
}

#[gpui::test]
fn the_storage_tab_shows_each_volume(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  app.press("secondary-3");
  app.activate("Tab", "Storage");
  for volume in ["C:", "D:", "E:"] {
    app.get("Image", &format!("Volume capacity {volume}"));
  }

  app.activate("Tab", "7d");
  app.get("Image", "Volume capacity C:");
  app.get("Image", "Volume capacity D:");
  // It was unplugged before that week.
  assert_eq!(app.find("Image", "Volume capacity E:"), None);
}

#[gpui::test]
fn the_storage_period_is_kept_for_the_next_start(
  cx: &mut TestAppContext,
  next: &mut TestAppContext,
) {
  let folder = tempdir().unwrap();
  let mut app = Interface::open_in(folder.path(), cx);
  app.press("secondary-3");
  app.activate("Tab", "Storage");
  app.activate("Tab", "7d");

  let mut app = Interface::open_in(folder.path(), next);
  app.press("secondary-3");
  assert!(app.get("Tab", "Storage").is("selected"));
  assert!(app.get("Tab", "7d").is("selected"));
}

#[gpui::test]
fn the_storage_periods_are_named_in_the_chosen_language(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  app.window.update(|_, cx| {
    Settings::update(cx, |values| values.language = Some(Language::Ja));
  });
  app.press("secondary-3");
  app.activate("Tab", Text::Storage.in_language(Language::Ja));
  // Only the volumes have this one, the drives share the other names.
  app.get("Tab", "7日");
  app.get("Tab", "1年");
}

#[gpui::test]
fn one_drive_is_open_at_a_time(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  app.press("secondary-3");
  app.activate("Tab", "Storage");
  let (worn, good) = ("Example SSD 2TB, Warning", "Example SSD 1TB, Good");
  assert!(app.get("Button", worn).is("expanded"));
  // A screen reader asks to open and close by name.
  let actions = app.get("Button", worn).aria["on_action"].to_string();
  assert!(
    actions.contains("Expand") && actions.contains("Collapse"),
    "{actions}"
  );

  app.activate("Button", good);
  assert!(app.get("Button", good).is("expanded"));
  assert!(!app.get("Button", worn).is("expanded"));

  app.activate("Button", good);
  assert!(!app.get("Button", good).is("expanded"));
}

#[gpui::test]
fn an_app_opens_to_its_processes(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  app.press("secondary-3");
  app.activate("Row", "browser.exe");
  assert!(app.get("Row", "browser.exe").is("expanded"));
  let cells = app.names("Cell");
  assert!(
    cells.iter().any(|cell| cell.starts_with("CPU use: ")),
    "{cells:?}"
  );
  let is_process = |name: &String| name.contains("PID");
  assert!(
    app.names("Row").iter().any(is_process),
    "{:?}",
    app.names("Row")
  );

  app.activate("ColumnHeader", "Last seen");
  assert_eq!(
    app.get("ColumnHeader", "Last seen").description(),
    "Sorted, highest first"
  );
}

#[gpui::test]
fn one_chart_is_enlarged_in_a_dialog(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  app.press("secondary-3");
  assert!(app.names("Image").len() > 2);

  app.activate("Button", "Enlarge CPU Usage");
  app.get("Dialog", "CPU Usage");
  app.press("escape");
  app.pause(Duration::from_secs(1));
  assert!(app.find("Dialog", "CPU Usage").is_none());

  app.activate("Button", "Enlarge Memory Usage");
  app.get("Dialog", "Memory Usage");
  app.activate("Button", "Close");
  app.pause(Duration::from_secs(1));
  assert!(app.find("Dialog", "Memory Usage").is_none());
}

#[gpui::test]
fn a_late_answer_does_not_replace_a_newer_period(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  app.press("secondary-3");
  let pause = Duration::from_secs(1);
  app.activate("Tab", "6h");
  app.pause(pause);

  let (answer, gate) = tokio::sync::oneshot::channel();
  let backend = app.window.read(Backend::get);
  *backend.history_gate.lock().unwrap() = Some(gate);
  app.activate("Tab", "7d");
  app.pause(pause);
  assert!(backend.history_gate.lock().unwrap().is_none());
  app.activate("Tab", "24h");
  app.pause(pause);
  // Nobody may wait for it any more.
  let _ = answer.send(());
  app.settle();

  // Only what was on the charts is gone back to, and the week never was.
  app.activate("Button", "Back");
  assert!(app.get("Tab", "6h").is("selected"));
}

#[gpui::test]
fn an_enlarged_chart_fits_the_window(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  app.press("secondary-3");
  app.activate("Button", "Enlarge CPU Usage");
  for (width, height) in [(1000., 900.), (1900., 1000.), (700., 500.)] {
    app.resize(size(px(width), px(height)));
    app.pause(Duration::from_secs(1));
    app.tree();
    let chart = app.window.debug_bounds("cpu").unwrap();
    assert!(chart.bottom() < px(height), "{chart:?} {height}");
    assert!(chart.bottom() > px(height - 80.), "{chart:?} {height}");
    assert!(chart.size.height > px(height * 0.2), "{chart:?} {height}");
    assert!(chart.size.width > px(width * 0.75), "{chart:?} {width}");
  }
}

#[gpui::test]
fn the_wheel_alone_zooms_only_an_enlarged_chart(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  app.press("secondary-3");
  let pause = Duration::from_secs(1);
  app.activate("Tab", "24h");
  app.pause(pause);
  app.turn_wheel("cpu", 5.);
  app.pause(pause);
  assert!(app.get("Tab", "24h").is("selected"));

  app.activate("Button", "Enlarge CPU Usage");
  app.turn_wheel("cpu", 5.);
  app.pause(pause);
  assert!(!app.get("Tab", "24h").is("selected"));
  app.activate("Button", "Back");
  assert!(app.get("Tab", "24h").is("selected"));

  // So do a drag and a held button.
  app.pause(pause);
  app.drag("cpu", 0.25, 0.5);
  app.pause(pause);
  assert!(!app.get("Tab", "24h").is("selected"));
  app.activate("Button", "Back");
  app.pause(pause);
  app.hold("older", pause, false);
  assert!(!app.get("Tab", "24h").is("selected"));
}

#[gpui::test]
fn the_wheel_zooms_and_moves_every_chart_with_a_key(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  app.press("secondary-3");
  let pause = Duration::from_secs(1);
  app.activate("Tab", "24h");
  app.pause(pause);
  let zoom = app.window.update(|_, cx| Modifiers::secondary_key(cx));
  for keys in [Modifiers::shift(), zoom] {
    // Back in time or closer. The page is taller than the window, and scrolls down.
    app.turn_wheel_with(keys, "cpu", 5.);
    app.pause(pause);
    assert!(!app.get("Tab", "24h").is("selected"), "{keys:?}");
    // The way the page could scroll.
    let place = app.place("cpu");
    app.turn_wheel_with(keys, "cpu", -1.);
    assert_eq!(app.place("cpu"), place, "{keys:?}");
    app.activate("Tab", "24h");
    app.pause(pause);
    assert!(app.get("Tab", "24h").is("selected"));
  }
}

#[gpui::test]
fn a_held_button_moves_until_it_is_released(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  app.press("secondary-3");
  let pause = Duration::from_secs(1);
  app.activate("Tab", "24h");
  app.pause(pause);

  app.hold("older", Duration::from_secs(1), false);
  assert!(!app.get("Tab", "24h").is("selected"));
  app.hold("newer", Duration::from_secs(3), false);
  app.pause(pause);
  assert!(app.get("Tab", "24h").is("selected"));

  app.hold("older", Duration::from_secs(1), false);
  app.activate("Button", "Back");
  assert!(app.get("Tab", "24h").is("selected"));
}

#[gpui::test]
fn small_steps_show_at_once_and_are_one_way_back(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  app.press("secondary-3");
  let pause = Duration::from_secs(1);
  app.activate("Tab", "24h");
  app.pause(pause);
  let from = |app: &mut Interface| {
    let field = app.get("TextInput", "From");
    let text = field.aria["value"].as_str().unwrap_or_default().to_owned();
    chrono::NaiveDateTime::parse_from_str(&text, "%Y-%m-%d %H:%M").unwrap()
  };
  let zoom = app.window.update(|_, cx| Modifiers::secondary_key(cx));
  let start = from(&mut app);
  let minutes = |from: chrono::NaiveDateTime| (from - start).num_minutes();
  app.activate("Button", "Older");
  let moved = minutes(from(&mut app));
  assert!((-31..=-29).contains(&moved), "{moved}");
  app.activate("Button", "Older");
  let moved = minutes(from(&mut app));
  assert!((-61..=-59).contains(&moved), "{moved}");
  app.activate("Button", "Zoom in");
  let moved = minutes(from(&mut app));
  assert!((-26..=-22).contains(&moved), "{moved}");
  // One notch, without a pause after it.
  app.turn_wheel_with(Modifiers::shift(), "cpu", 3.);
  let moved = minutes(from(&mut app));
  assert!((-54..=-48).contains(&moved), "{moved}");
  app.turn_wheel_with(zoom, "cpu", 3.);
  let moved = minutes(from(&mut app));
  assert!((-25..=-10).contains(&moved), "{moved}");
  app.activate("Button", "Back");
  assert!(app.get("Tab", "24h").is("selected"));

  app.pause(pause);
  app.hold("zoom-in", pause, false);
  let closer = minutes(from(&mut app));
  assert!(closer > 72, "{closer}");
  app.activate("Button", "Back");
  assert!(app.get("Tab", "24h").is("selected"));
}

#[gpui::test]
fn a_short_press_does_not_keep_a_run_of_steps_going(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  app.press("secondary-3");
  app.activate("Tab", "24h");
  app.pause(Duration::from_secs(1));
  app.activate("Button", "Older");
  // The run would end while the button is down, and the press changes nothing.
  app.pause(Duration::from_millis(400));
  app.hold("older", Duration::from_millis(200), true);
  app.activate("Button", "Older");
  // Back to where the second run started, not the first.
  app.activate("Button", "Back");
  assert!(!app.get("Tab", "24h").is("selected"));
  app.activate("Button", "Back");
  assert!(app.get("Tab", "24h").is("selected"));
}

#[gpui::test]
fn a_touchpad_zooms_more_than_a_wheel(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  app.press("secondary-3");
  let pause = Duration::from_secs(1);
  let zoom = app.window.update(|_, cx| Modifiers::secondary_key(cx));
  let mut hours = |delta| {
    app.activate("Tab", "24h");
    app.pause(pause);
    app.scroll(zoom, "cpu", delta);
    app.pause(pause);
    let [from, to] = ["From", "To"].map(|name| {
      let field = app.get("TextInput", name);
      let text = field.aria["value"].as_str().unwrap_or_default().to_owned();
      chrono::NaiveDateTime::parse_from_str(&text, "%Y-%m-%d %H:%M").unwrap()
    });
    (to - from).num_minutes() as f32 / 60.
  };
  // As far as one notch.
  let wheel = hours(ScrollDelta::Lines(point(0., 3.)));
  let touchpad = hours(ScrollDelta::Pixels(point(px(0.), px(60.))));
  assert!((wheel - 22.8).abs() < 0.1, "{wheel}");
  assert!((touchpad - 18.96).abs() < 0.1, "{touchpad}");
}

#[gpui::test]
fn a_hold_that_slips_off_the_button_does_not_end_in_a_click(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  app.press("secondary-3");
  let pause = Duration::from_secs(1);
  app.activate("Tab", "24h");
  app.pause(pause);

  app.hold("older", Duration::from_secs(1), true);
  app.pause(pause);
  app.activate("Button", "Back");
  app.pause(pause);
  assert!(app.get("Tab", "24h").is("selected"));

  // The keyboard still works after it.
  app.activate("Button", "Older");
  app.pause(pause);
  assert!(!app.get("Tab", "24h").is("selected"));
}

#[gpui::test]
fn the_page_keeps_its_place_behind_an_enlarged_chart(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  app.press("secondary-3");
  app.turn_wheel("cpu", -25.);
  let scrolled = app.place("gpu");
  // With the pointer, because the keyboard scrolls to what it reaches.
  app.hold("enlarge-gpu", Duration::ZERO, false);
  app.get("Dialog", "GPU Usage");
  // Reached only inside the dialog, which keeps the focus.
  app.activate("Tab", "Graphics");
  app.turn_wheel("gpu", -5.);
  app.press("escape");
  app.pause(Duration::from_secs(1));
  assert_eq!(app.place("gpu"), scrolled);
}

#[gpui::test]
fn the_page_waits_when_the_app_list_reaches_an_end(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  app.press("secondary-3");
  // So that the page can scroll both ways around the list.
  app.resize(size(px(1000.), px(700.)));
  app.turn_wheel("cpu", -1000.);
  app.pause(Duration::from_secs(1));
  app.turn_wheel("apps", 5.);
  app.pause(Duration::from_secs(1));
  let (step, rest) = (Duration::from_millis(200), Duration::from_millis(400));
  for (lines, back) in [(-1000., 1000.), (1000., -1000.)] {
    let place = app.place("apps");
    app.turn_wheel("apps", lines);
    // It keeps turning for longer than the pause.
    for _ in 0..4 {
      app.pause(step);
      app.turn_wheel("apps", lines.signum());
      assert_eq!(app.place("apps"), place, "{lines}");
    }
    // The other way is the list again.
    app.turn_wheel("apps", back);
    app.turn_wheel("apps", lines);
    assert_eq!(app.place("apps"), place, "{lines}");
    // A touchpad glides to a stop.
    for _ in 0..30 {
      app.pause(Duration::from_millis(16));
      app.window.simulate_event(ScrollEvent {
        position: place,
        delta: ScrollDelta::Pixels(point(px(0.), px(lines.signum() * 4.))),
        ..ScrollEvent::default()
      });
    }
    assert_eq!(app.place("apps"), place, "{lines}");
    app.pause(rest);
    app.turn_wheel("apps", lines.signum());
    assert_ne!(app.place("apps"), place, "{lines}");
    app.pause(rest);
  }
}

#[gpui::test]
fn the_history_on_screen_is_saved_as_csv(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  app.press("secondary-3");
  app.activate("Tab", "24h");
  app.pause(Duration::from_secs(1));
  app.activate("Button", "Save as CSV");
  app.activate("Button", "Processes");
  assert!(!app.get("Button", "Fans").is_enabled());
  app
    .window
    .simulate_new_path_selection(|_| Some("chosen.csv".into()));
  app.settle();
  assert!(app.get("Button", "Fans").is_enabled());
  let nodes = app.nodes();
  assert!(nodes.iter().any(|node| node.name == "Saved: chosen.csv"));
  // Five processes a minute, of the period on screen.
  let rows = app
    .window
    .update(|_, cx| ExportForm::shared(cx).read(cx).saved_rows());
  assert_eq!(rows, Some(24 * 60 * 5));
}

#[gpui::test]
fn a_period_is_entered_and_left_again(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  app.press("secondary-3");
  let pause = Duration::from_secs(1);
  app.activate("Tab", "24h");
  app.pause(pause);
  app.activate("Button", "Zoom in");
  app.pause(pause);
  assert!(!app.get("Tab", "24h").is("selected"));

  app.focus("TextInput", "From");
  app.press("secondary-a");
  let earlier = crate::clock::local_now() - chrono::Days::new(16);
  app.type_text(&earlier.format("%Y-%m-%d 08:00").to_string());
  app.press("enter");
  app.pause(pause);
  assert!(app.get("Button", "Newer").is_enabled());

  app.activate("Button", "Back");
  app.pause(pause);
  app.activate("Button", "Back");
  assert!(app.get("Tab", "24h").is("selected"));
}

#[gpui::test]
fn the_dates_follow_the_charts_and_keep_what_is_typed(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  app.press("secondary-3");
  let pause = Duration::from_secs(1);
  app.activate("Tab", "24h");
  app.pause(pause);
  let from = |app: &mut Interface| {
    let field = app.get("TextInput", "From");
    field.aria["value"].as_str().unwrap_or_default().to_owned()
  };
  let day = from(&mut app);
  assert!(!app.get("Button", "Show").is_enabled());
  app.activate("Button", "Zoom in");
  app.pause(pause);
  assert_ne!(from(&mut app), day);
  app.activate("Tab", "24h");
  app.pause(pause);
  assert_eq!(from(&mut app), day);

  app.focus("TextInput", "From");
  app.press("secondary-a");
  app.type_text("2026");
  assert!(app.get("Button", "Show").is_enabled());
  app.press("tab");
  // The charts are read again meanwhile.
  app.pause(Duration::from_secs(120));
  assert_eq!(from(&mut app), "2026");
  app.activate("Tab", "7d");
  app.pause(pause);
  assert!(!["2026", day.as_str()].contains(&from(&mut app).as_str()));
}

#[gpui::test]
fn a_day_of_activity_stays_as_the_user_left_it(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  app.press("secondary-3");
  app.activate("Tab", "Activity");
  app.activate("Tab", "7d");
  let is_day = |name: &String| name.starts_with("20");
  let days = |app: &mut Interface| {
    let names = app.names("Button").into_iter();
    names.filter(is_day).collect::<Vec<_>>()
  };
  let week = days(&mut app);
  assert!(app.get("Button", &week[0]).is("expanded"));
  assert!(!app.get("Button", &week[1]).is("expanded"));

  app.activate("Button", &week[0]);
  app.activate("Button", &week[1]);
  app.activate("Tab", "30d");
  assert!(days(&mut app).len() > week.len());
  assert!(!app.get("Button", &week[0]).is("expanded"));
  assert!(app.get("Button", &week[1]).is("expanded"));
}

#[gpui::test]
fn the_graphs_of_an_activity_open_in_place(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  app.press("secondary-3");
  app.activate("Tab", "Activity");
  // Today has few activities or none early in the day, so a full day is opened.
  app.activate("Tab", "7d");
  let days = app.names("Button").into_iter();
  let days: Vec<_> = days.filter(|name| name.starts_with("20")).collect();
  app.activate("Button", &days[1]);
  let links = |app: &mut Interface| app.names("Link");
  let closed = links(&mut app);
  let index = closed
    .iter()
    .rposition(|name| name.starts_with("Show graphs"));
  let index = index.unwrap();
  let show = &closed[index];
  assert_eq!(app.find("Image", "CPU Usage"), None);

  app.activate("Link", show);
  app.get("Image", "CPU Usage");
  app.get("Image", "CPU Temperature");
  let hide = &links(&mut app)[index];
  app.activate("Link", hide);
  assert_eq!(app.find("Image", "CPU Usage"), None);
  assert_eq!(links(&mut app), closed);
}

#[gpui::test]
fn a_narrow_comparison_can_be_ordered_by_what_is_below_the_names(
  cx: &mut TestAppContext,
) {
  let mut app = Interface::open(cx);
  app.resize(size(px(640.), px(900.)));
  app.press("secondary-3");
  app.activate("Tab", "Activity");
  app.activate("Tab", "7d");
  app.activate("Tab", "Compare apps");
  let apps = |app: &mut Interface| {
    let names = app.names("Row").into_iter();
    names
      .filter(|name| name.ends_with(".exe"))
      .collect::<Vec<_>>()
  };
  let latest = apps(&mut app);
  assert!(latest.len() > 1);
  // An app without GPU use says so instead of reading out a dash.
  app.get("Cell", "App GPU usage Avg: Not recorded");
  assert!(
    app
      .get("Row", &latest[0])
      .description()
      .contains("activities")
  );
  app.get("Label", "Generic runtime: may combine several programs");
  // Whichever app was used last, this one ran together with another this week.
  let shared = "video-editor.exe";
  let rows = app.names("Row").len();
  app.activate("Row", shared);
  assert!(app.names("Row").len() > rows);
  let texts = app.names("Label");
  let has = |start: &str| texts.iter().any(|text| text.starts_with(start));
  assert!(has("Active at the same time: "), "{texts:?}");
  assert!(has("GPU usage was not recorded"), "{texts:?}");
  app.activate("Row", shared);
  assert_eq!(
    app.get("ColumnHeader", "Last active").description(),
    "Sorted, highest first"
  );
  app.activate("ColumnHeader", "App CPU usage Max");
  assert_ne!(apps(&mut app), latest);
  app.activate("ColumnHeader", "Last active");
  assert_eq!(apps(&mut app), latest);
  app.activate("ColumnHeader", "Time under load");
  assert_eq!(
    app.get("ColumnHeader", "Time under load").description(),
    "Sorted, highest first"
  );
  assert_ne!(apps(&mut app), latest);
}

#[gpui::test]
fn cooling_answers_whether_it_became_worse(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  app.press("secondary-3");
  app.activate("Tab", "Cooling");
  app.get(
    "Status",
    "Compared with the room, there is no sustained rise above the baseline (+1.1°C).",
  );
  app.get(
    "Image",
    "Time at each CPU load (minutes with a CPU temperature)",
  );
  app.activate("Tab", "24h");
  app.get("Image", "Room temperature");

  app.get("Row", "Idle (< 10%): +17.6°C, +18.7°C, +1.1°C");
  app.activate("Tab", "CPU Temperature");
  app.get("Row", "Idle (< 10%): 40.2 °C, 41.7 °C, +1.5°C");
  assert_eq!(
    app.find(
      "Image",
      "Time at each CPU load (minutes with a CPU temperature)"
    ),
    None
  );
}

/// A baseline that is still being established is not a problem of the cooling.
#[gpui::test]
fn cooling_says_why_there_is_no_answer_yet(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  let backend = app.window.read(Backend::get);
  let stage = |change: fn(&mut Cooling)| {
    let mut cooling = demo::cooling();
    change(&mut cooling);
    backend.staged.lock().unwrap().cooling = Some(cooling);
  };
  app.press("secondary-3");
  stage(|cooling| {
    cooling.changes.list.clear();
    cooling.verdict.level = ESTABLISHING;
  });
  app.activate("Tab", "Cooling");
  app.get(
    "Status",
    "Establishing baseline (3 / 7 days with enough idle time)",
  );

  // Every other period reads it again.
  stage(|cooling| cooling.verdict.level = ESTABLISHING);
  app.activate("Tab", "24h");
  let answers = app.names("Status");
  let after_change = |answer: &String| {
    answer.starts_with("Establishing the baseline after the hardware change on")
      && answer.contains("(CPU cooler, Thermal paste): 3 / 7 days")
  };
  assert!(answers.iter().any(after_change), "{answers:?}");

  stage(|cooling| cooling.verdict.level = Level::NotComparable);
  app.activate("Tab", "7d");
  app.get(
    "Status",
    "Not comparable — recent idle samples are insufficient.",
  );

  stage(|cooling| {
    cooling.verdict.level = Level::Rise;
    cooling.verdict.reading = Reading::Idle;
    cooling.verdict.days = 9;
  });
  app.activate("Tab", "24h");
  app.get(
    "Status",
    "Idle temperature has been +1.1°C above baseline for 9 recorded days. \
     A warmer room can be the reason.",
  );

  // The room was recorded all the same.
  stage(|cooling| {
    cooling.has_no_temperature = true;
    cooling.verdict.level = ESTABLISHING;
  });
  app.activate("Tab", "7d");
  app.get(
    "Status",
    "No CPU temperature was recorded, so cooling cannot be observed on this PC.",
  );
  app.get("Image", "Room temperature");
  assert_eq!(app.find("Tab", "CPU Temperature"), None);
}

/// Otherwise a year that is mostly empty looks like lost data.
#[gpui::test]
fn a_period_that_begins_before_the_kept_history_says_so(cx: &mut TestAppContext) {
  const NOTE: &str = "History is kept from";
  let folder = tempdir().unwrap();
  let file = r#"{ "hardwareArchive": { "enabled": true, "retentionDays": 30 } }"#;
  std::fs::write(folder.path().join("settings.json"), file).unwrap();
  let mut app = Interface::open_in(folder.path(), cx);
  app.press("secondary-3");
  let is_noted =
    |app: &mut Interface| app.names("Label").iter().any(|text| text.starts_with(NOTE));
  assert!(!is_noted(&mut app));
  app.activate("Tab", "1y");
  app.pause(Duration::from_secs(1));
  assert!(is_noted(&mut app));
}

#[gpui::test]
fn a_hardware_change_needs_a_part_and_a_date_that_can_be_recorded(
  cx: &mut TestAppContext,
) {
  let mut app = Interface::open(cx);
  app.press("secondary-3");
  app.activate("Tab", "Cooling");
  app.activate("Button", "Record hardware change");
  app.get("Dialog", "Record hardware change");
  assert!(!app.get("Button", "Save").is_enabled());
  app.activate("CheckBox", "Fans");
  assert!(app.get("Button", "Save").is_enabled());

  app.focus("TextInput", "Date");
  app.press("secondary-a");
  app.type_text("not a date");
  assert!(!app.get("Button", "Save").is_enabled());
  app.press("secondary-a");
  let yesterday = crate::clock::local_now().date_naive() - chrono::Days::new(1);
  app.type_text(&yesterday.to_string());
  assert!(app.get("Button", "Save").is_enabled());

  // The time may be left empty, but not be wrong.
  app.focus("TextInput", "Time (optional)");
  app.type_text("half past two");
  assert!(!app.get("Button", "Save").is_enabled());
  app.press("secondary-a");
  app.type_text("14:30");
  assert!(app.get("Button", "Save").is_enabled());

  // The note takes several lines, but not the Tab key.
  app.focus("MultilineTextInput", "Note (optional)");
  app.press("tab");
  app.press("shift-tab");
  let note = app.get("MultilineTextInput", "Note (optional)");
  assert_eq!(app.focused(), Some(note));
  app.activate("Button", "Save");
  assert_eq!(app.names("Dialog"), Vec::<String>::new());
  let backend = app.window.read(Backend::get);
  let edits = backend.edits.lock().unwrap();
  let [Edit::Record(saved)] = edits.as_slice() else {
    panic!("{edits:?}");
  };
  assert_eq!(saved.date, yesterday);
  assert_eq!(saved.time, chrono::NaiveTime::from_hms_opt(14, 30, 0));
}

#[gpui::test]
fn a_hardware_change_is_picked_in_the_charts(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  app.press("secondary-3");
  app.activate("Tab", "Cooling");
  let value = |app: &mut Interface, name| {
    let field = app.get("TextInput", name);
    field.aria["value"].as_str().unwrap_or_default().to_owned()
  };

  // A column of the longer periods is a day, so the time is still open.
  app.click_at("cooling-temperature", 0.9);
  app.get("Dialog", "Record hardware change");
  // The keyboard goes on in the dialog, not behind it.
  let date = app.get("TextInput", "Date");
  assert_eq!(app.focused(), Some(date));
  app.press("escape");
  app.wait(Duration::from_secs(1));
  assert_eq!(app.names("Dialog"), Vec::<String>::new());
  app.click_at("cooling-temperature", 0.9);
  let day = value(&mut app, "Date");
  let today = crate::clock::local_now().date_naive().to_string();
  assert_ne!(day, today);
  assert_eq!(value(&mut app, "Time (optional)"), "");
  app.click_at("change-day", 0.5);
  let time = value(&mut app, "Time (optional)");
  let hour: u32 = time.split(':').next().unwrap().parse().unwrap();
  assert!((9..=13).contains(&hour), "{time}");
  assert_eq!(value(&mut app, "Date"), day);
  app.press("escape");
  app.wait(Duration::from_secs(1));
  assert_eq!(app.names("Dialog"), Vec::<String>::new());

  // The shorter ones have times.
  app.activate("Tab", "24h");
  app.click_at("cooling-temperature", 0.5);
  app.get("Dialog", "Record hardware change");
  assert_ne!(value(&mut app, "Time (optional)"), "");
}

#[gpui::test]
fn a_detected_change_waits_for_the_user(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  app.press("secondary-3");
  app.activate("Tab", "Cooling");
  app.activate("Button", "Review and record");
  app.get("Dialog", "Record hardware change");
  assert!(app.get("CheckBox", "CPU").is("toggled"));
  assert!(!app.get("CheckBox", "Motherboard").is("toggled"));
  assert_eq!(
    app.get("TextInput", "Time (optional)").aria["value"],
    "18:20"
  );

  // Looking at it decides nothing.
  app.press("escape");
  app.wait(Duration::from_secs(1));
  app.activate("Button", "Not a change");
  assert_eq!(app.find("Button", "Not a change"), None);
  assert_eq!(app.find("Button", "Review and record"), None);
}

#[gpui::test]
fn deleting_a_hardware_change_asks_first(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  app.press("secondary-3");
  app.activate("Tab", "Cooling");
  let edit = app.names("Button").into_iter();
  let edit = edit
    .filter(|name| name.starts_with("Edit: "))
    .max()
    .unwrap();
  app.activate("Button", &edit);
  app.get("Dialog", "Edit hardware change");
  assert!(app.get("CheckBox", "CPU cooler").is("toggled"));

  app.activate("Button", "Delete this record");
  assert_eq!(app.find("Button", "Save"), None);
  app.activate("Button", "Cancel");
  app.get("Button", "Save");

  app.activate("Button", "Delete this record");
  app.activate("Button", "Delete");
  assert_eq!(app.names("Dialog"), Vec::<String>::new());
}

#[gpui::test]
fn every_configuration_shows_its_usual_temperature(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  app.press("secondary-3");
  app.activate("Tab", "Cooling");
  app.get("Table", "Typical temperature at each load");
  let starts = |app: &mut Interface| -> Vec<String> {
    let rows = app.names("Row").into_iter();
    let rows = rows.filter(|name| name.contains(" recorded day"));
    rows
      .map(|name| name.split(',').next().unwrap().to_owned())
      .collect()
  };
  let names = ["CPU cooler", "Fans", "Before the first change"];
  assert_eq!(starts(&mut app), names);
  let has = |app: &mut Interface, text: &str| {
    let rows = app.names("Row").into_iter();
    rows.filter(|name| name.contains(text)).count()
  };
  assert_eq!(has(&mut app, "Thermal paste, Now, since "), 1);
  assert_eq!(has(&mut app, "Idle 40.7 °C (412h 00m)"), 1);
  assert_eq!(has(&mut app, "High — (22m recorded)"), 2);

  // The loads above have tabs of the same names.
  app.focus("Button", "Record hardware change");
  app.press("tab right enter");
  assert_eq!(has(&mut app, "Idle 17.8 °C (412h 00m)"), 1);
  assert_eq!(has(&mut app, "No readings from this room sensor"), 1);
}

#[gpui::test]
fn a_hardware_change_shows_what_it_did(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  app.press("secondary-3");
  app.activate("Tab", "Cooling");
  let is_effect = |name: &String| name.starts_with("CPU package power (W): Idle");
  let changes = app.names("Button").into_iter();
  let changes: Vec<_> = changes
    .filter(|name| name.starts_with("Before and after: "))
    .collect();
  let find = |part: &str| changes.iter().find(|name| name.contains(part)).unwrap();
  let (cooler, fans) = (find("CPU cooler"), find("Fans"));
  assert!(app.get("Button", cooler).is("expanded"));
  assert_eq!(app.names("Row").iter().filter(|n| is_effect(n)).count(), 1);

  app.activate("Button", fans);
  assert!(app.get("Button", fans).is("expanded"));
  assert!(!app.get("Button", cooler).is("expanded"));
  app.activate("Button", fans);
  assert!(!app.names("Row").iter().any(is_effect));
}

#[gpui::test]
fn cooling_names_what_moved_with_it(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  app.press("secondary-3");
  app.activate("Tab", "Cooling");
  let row = "CPU Fan: 702 RPM, 731 RPM, +29 RPM, moved";
  assert!(app.names("Row").iter().any(|name| name == row));
  let lines = "Baseline: 0.62 °C/W, Recently: 0.66 °C/W";
  assert!(app.names("Image").iter().any(|name| name.ends_with(lines)));
}

#[gpui::test]
fn the_next_start_opens_the_same_tab_and_period(
  cx: &mut TestAppContext,
  next: &mut TestAppContext,
) {
  let folder = tempdir().unwrap();
  let mut app = Interface::open_in(folder.path(), cx);
  app.press("secondary-3");
  let pause = Duration::from_secs(1);
  app.activate("Tab", "7d");
  app.pause(pause);
  app.activate("Tab", "24h");
  app.pause(pause);
  app.activate("Button", "Back");
  app.activate("Tab", "Cooling");

  let mut app = Interface::open_in(folder.path(), next);
  assert!(app.get("Tab", "Cooling").is("selected"));
  app.activate("Tab", "History");
  assert!(app.get("Tab", "7d").is("selected"));
}

#[gpui::test]
fn every_tab_has_its_own_help(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  app.press("secondary-3");
  for tab in ["History", "Cooling", "Activity", "Storage"] {
    app.activate("Tab", tab);
    app.activate("Button", "Help");
    app.get("Dialog", &format!("Help: {tab}"));
    app.get("Heading", "How to use it");
    app.press("escape");
    app.wait(Duration::from_secs(1));
    assert_eq!(app.names("Dialog"), Vec::<String>::new());
  }
}
