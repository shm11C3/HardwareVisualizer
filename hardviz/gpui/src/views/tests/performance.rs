use gpui::{ScrollDelta, ScrollEvent, TestAppContext, WindowVisibility, point};
use tempfile::tempdir;

use super::*;
use crate::{monitoring::panels::Panel, text::i18n::t};

const GPUS: [&str; 2] = ["NVIDIA GeForce RTX 5070", "AMD Radeon Graphics"];

#[gpui::test]
fn the_chosen_gpu_is_shown_and_remembered(
  cx: &mut TestAppContext,
  next: &mut TestAppContext,
) {
  let folder = tempdir().unwrap();
  let mut app = Interface::open_in(folder.path(), cx);
  assert!(app.get("RadioButton", GPUS[0]).is("toggled"));
  app.activate("RadioButton", GPUS[1]);
  assert!(!app.get("RadioButton", GPUS[0]).is("toggled"));
  assert!(app.get("RadioButton", GPUS[1]).is("toggled"));

  let mut app = Interface::open_in(folder.path(), next);
  assert!(app.get("RadioButton", GPUS[1]).is("toggled"));
}

#[gpui::test]
fn the_graphs_of_the_processors_are_there_after_a_restart(
  cx: &mut TestAppContext,
  next: &mut TestAppContext,
) {
  let folder = tempdir().unwrap();
  let mut app = Interface::open_in(folder.path(), cx);
  assert!(app.get("Tab", "Bars").is("selected"));
  app.activate("Tab", "Graphs");
  assert!(app.get("Tab", "Graphs").is("selected"));

  let mut app = Interface::open_in(folder.path(), next);
  assert!(app.get("Tab", "Graphs").is("selected"));
}

#[gpui::test]
fn temperatures_have_the_chosen_unit(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  let temperatures = |app: &mut Interface, unit: &str| {
    let names = app.names("Meter").into_iter();
    names
      .filter(|name| name.starts_with("Temp ") && name.ends_with(unit))
      .count()
  };
  assert_eq!(temperatures(&mut app, "°C"), 2);
  app.press("secondary-,");
  app.activate("Tab", "Fahrenheit (°F)");
  app.press("secondary-1");
  assert_eq!(temperatures(&mut app, "°C"), 0);
  assert_eq!(temperatures(&mut app, "°F"), 2);
}

#[gpui::test]
fn a_column_sorts_and_a_search_leaves_only_what_matches(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  assert_eq!(
    app.get("ColumnHeader", "CPU Usage").description(),
    "Sorted, highest first"
  );
  app.activate("ColumnHeader", "Memory");
  assert_eq!(
    app.get("ColumnHeader", "Memory").description(),
    "Sorted, highest first"
  );
  assert_eq!(app.get("ColumnHeader", "CPU Usage").description(), "");

  assert!(app.names("Row").len() > 1);
  app.focus("TextInput", "Search by name or PID");
  app.type_text("1204");
  assert_eq!(app.names("Row").len(), 1);
  // A reading is in its cell, not in the name of the row, which a screen reader
  // would say again with every reading.
  assert_eq!(app.names("Row"), ["game-client.exe"]);
  let cells = app.names("Cell");
  let columns = ["PID: 1204", "CPU Usage: ", "GPU Usage: ", "Memory: 6.3 GB"];
  assert_eq!(cells.len(), columns.len());
  for (cell, column) in cells.iter().zip(columns) {
    assert!(cell.starts_with(column), "{cells:?}");
  }
  app.type_text("x");
  assert_eq!(app.names("Row").len(), 0);
  app.get("Label", "No matching process.");
}

#[gpui::test]
fn the_number_of_processes_does_not_follow_the_list(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  let count = format!("{} processes", crate::backend::demo::processes().list.len());
  app.get("Label", &count);
  app.activate("Tab", "Apps");
  app.focus("TextInput", "Search by name or PID");
  app.type_text("browser");
  assert_eq!(app.names("Row").len(), 1);
  app.get("Label", &count);
}

/// A small window beside other work has room for the readings only.
#[gpui::test]
fn a_small_window_has_no_cards_and_no_processes(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  app.resize(size(px(400.), px(300.)));
  assert_eq!(app.names("Meter").len(), 0);
  assert_eq!(app.names("ColumnHeader").len(), 0);
  app.resize(size(px(1_400.), px(900.)));
  assert_eq!(app.names("Meter").len(), 5);
  assert_eq!(app.names("ColumnHeader").len(), 5);
}

/// The panels on the page, not in the order they are shown.
fn panels(app: &mut Interface) -> Vec<&'static str> {
  // What stands for each panel in the accessibility tree.
  const MARKS: [(&str, &str, &str); 7] = [
    ("usage", "Image", "Usage graphs"),
    ("processes", "ColumnHeader", "Name"),
    ("power", "Image", "Power draw"),
    ("clocks", "Group", "GPU clocks"),
    ("cores", "Group", "Per-core usage"),
    ("network", "List", "Network"),
    ("sensors", "Button", "Motherboard sensors"),
  ];
  let is_shown = |app: &mut Interface, role, name| app.find(role, name).is_some();
  MARKS
    .into_iter()
    .filter(|(_, role, name)| is_shown(app, role, name))
    .map(|(panel, ..)| panel)
    .collect()
}

const ALL: [&str; 7] = [
  "usage",
  "processes",
  "power",
  "clocks",
  "cores",
  "network",
  "sensors",
];

/// The order in which the panels are saved.
fn order(app: &mut Interface) -> Vec<Panel> {
  app
    .window
    .update(|_, cx| ViewState::get(cx).panels().order())
}

#[gpui::test]
fn a_panel_is_hidden_in_the_edit_mode_and_shown_from_the_strip(
  cx: &mut TestAppContext,
  next: &mut TestAppContext,
) {
  let folder = tempdir().unwrap();
  let mut app = Interface::open_in(folder.path(), cx);
  assert_eq!(panels(&mut app), ALL);
  assert!(app.find("Button", "Hide Live processes").is_none());
  app.activate("Button", "Edit panels");
  assert!(app.get("Button", "Done").is("toggled"));
  assert!(app.find("Label", "Hidden panels:").is_none());
  app.activate("Button", "Hide Live processes");
  let left: Vec<_> = ALL.into_iter().filter(|p| *p != "processes").collect();
  assert_eq!(panels(&mut app), left);
  app.get("Label", "Hidden panels:");

  // It opens without the edit mode.
  let mut app = Interface::open_in(folder.path(), next);
  assert_eq!(panels(&mut app), left);
  assert!(app.find("Button", "Show Live processes").is_none());
  app.activate("Button", "Edit panels");
  app.activate("Button", "Show Live processes");
  assert_eq!(panels(&mut app), ALL);
  assert!(app.find("Label", "Hidden panels:").is_none());
  app.activate("Button", "Done");
  assert!(app.find("Button", "Reorder Sensors").is_none());
}

#[gpui::test]
fn every_panel_can_be_hidden_and_moved(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  app.activate("Button", "Edit panels");
  for panel in Panel::ALL {
    let name = app.window.update(|_, cx| t(cx, panel.title()));
    app.get("Button", &format!("Hide {name}"));
    app.get("Button", &format!("Reorder {name}"));
  }
  // Monitor has the same graphs, but no panels.
  app.activate("Tab", "Monitor");
  assert!(app.find("Button", "Hide Usage graphs").is_none());
  assert!(app.find("Button", "Done").is_none());
}

#[gpui::test]
fn another_screen_ends_the_edit_mode(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  app.activate("Button", "Edit panels");
  // A window that was minimized comes back as it was.
  for visibility in [WindowVisibility::Hidden, WindowVisibility::Visible] {
    app.window.simulate_visibility_change(visibility);
    app.settle();
  }
  app.get("Button", "Hide Sensors");
  // The controls of the process list make room for those of the edit mode.
  assert!(app.find("Tab", "Apps").is_none());
  app.press("secondary-2");
  app.press("secondary-1");
  app.get("Button", "Edit panels");
  app.get("Tab", "Apps");
  assert!(app.find("Button", "Hide Sensors").is_none());
}

#[gpui::test]
fn the_keyboard_moves_a_panel(cx: &mut TestAppContext) {
  use Panel::*;
  let mut app = Interface::open(cx);
  app.resize(size(px(900.), px(900.)));
  app.activate("Button", "Edit panels");
  app.focus("Button", "Reorder Sensors");
  // The arrow keys do nothing before it is picked up.
  app.press("up");
  app.press("space up up");
  app.get("Status", "Sensors: position 5 of 7");
  assert_eq!(order(&mut app), Panel::ALL);
  app.press("escape");
  app.get("Status", "Sensors: back in its place");
  assert_eq!(order(&mut app), Panel::ALL);

  app.press("space up up down space");
  app.get("Status", "Sensors: put down at position 6 of 7");
  assert_eq!(order(&mut app)[4..], [Cores, Sensors, Network]);
  // The page follows it to the top and back.
  for (keys, place) in [("space up up up up up", 1), ("down down down down down", 6)] {
    app.press(keys);
    app.pause(Duration::from_millis(250));
    app.get("Status", &format!("Sensors: position {place} of 7"));
    let grip = app.place("reorder-Sensors");
    assert!((px(0.)..px(900.)).contains(&grip.y), "{place}: {grip:?}");
  }
  app.press("space");
  // Leaving it puts it down as well.
  app.press("enter up tab up");
  assert_eq!(order(&mut app)[4..], [Sensors, Cores, Network]);
  let focused = app.focused().unwrap();
  assert_ne!(focused.name, "Reorder Sensors");
}

#[gpui::test]
fn the_pointer_drags_a_panel_to_a_place(cx: &mut TestAppContext) {
  use Panel::*;
  let mut app = Interface::open(cx);
  app.resize(size(px(1_400.), px(2_400.)));
  app.activate("Button", "Edit panels");
  let drag = |app: &mut Interface, from, to, button| {
    let (from, to) = (app.place(from), app.place(to));
    let none = Modifiers::none();
    app.window.simulate_mouse_move(from, None, none);
    app
      .window
      .simulate_mouse_down(from, MouseButton::Left, none);
    app.settle();
    app.window.simulate_mouse_move(to, button, none);
    app.settle();
    to
  };
  let left = Some(MouseButton::Left);

  // In the edit mode the cards and the grips of two panels side by side are level.
  let [usage, processes] =
    ["reorder-Usage", "reorder-Processes"].map(|grip| app.place(grip));
  assert!(
    (usage.y - processes.y).abs() < px(1.),
    "{usage:?} {processes:?}"
  );

  // Two columns: the first panel goes to the second row, and the other column stays.
  let at = drag(&mut app, "reorder-Usage", "reorder-Power", left);
  // The others make room before the button is released.
  let held = app.place("reorder-Usage");
  assert!((held - at).magnitude() < 2., "{held:?} is not at {at:?}");
  assert_eq!(order(&mut app), Panel::ALL);
  app
    .window
    .simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
  app.settle();
  assert_eq!(order(&mut app)[..3], [Power, Processes, Usage]);

  // Escape takes it back.
  drag(&mut app, "reorder-Usage", "reorder-Processes", left);
  app.press("escape");
  assert_eq!(order(&mut app)[..3], [Power, Processes, Usage]);
  // So that the next one begins where the panels stay.
  app.pause(Duration::from_millis(250));

  // The button came up where the window did not hear of it.
  let at = drag(&mut app, "reorder-Usage", "reorder-Processes", left);
  app.window.simulate_mouse_move(at, None, Modifiers::none());
  app.settle();
  assert_eq!(order(&mut app)[..3], [Power, Usage, Processes]);
  app.pause(Duration::from_millis(250));
  let rest = app.place("reorder-Usage");
  let away = Point::default();
  app
    .window
    .simulate_mouse_move(away, left, Modifiers::none());
  app.settle();
  assert_eq!(app.place("reorder-Usage"), rest);
}

#[gpui::test]
fn the_pointer_takes_over_from_the_keyboard(cx: &mut TestAppContext) {
  use Panel::*;
  let mut app = Interface::open(cx);
  app.resize(size(px(1_400.), px(2_400.)));
  app.activate("Button", "Edit panels");
  app.focus("Button", "Reorder Usage graphs");
  app.press("space right");
  app.pause(Duration::from_millis(250));
  let (from, none) = (app.place("reorder-Power"), Modifiers::none());
  app
    .window
    .simulate_mouse_down(from, MouseButton::Left, none);
  app.settle();
  // That puts the first one down.
  assert_eq!(order(&mut app)[..3], [Processes, Usage, Power]);
  let to = app.place("reorder-Processes");
  app.window.simulate_mouse_move(to, MouseButton::Left, none);
  app.settle();
  app.window.simulate_mouse_up(to, MouseButton::Left, none);
  app.settle();
  assert_eq!(order(&mut app)[..3], [Power, Usage, Processes]);
}

/// The page also scrolls back while the same panel is held.
#[gpui::test]
fn the_page_scrolls_both_ways_in_one_drag(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  app.resize(size(px(900.), px(900.)));
  app.activate("Button", "Edit panels");
  let (from, none) = (app.place("reorder-Usage"), Modifiers::none());
  app
    .window
    .simulate_mouse_down(from, MouseButton::Left, none);
  app.settle();
  let mut hold_at = |y: f32| {
    let at = point(from.x, px(y));
    app.window.simulate_mouse_move(at, MouseButton::Left, none);
    for _ in 0..30 {
      app.pause(Duration::from_millis(50));
    }
    app.place("reorder-Processes").y
  };
  let (down, up) = (hold_at(890.), hold_at(10.));
  assert!(down < px(0.), "{down:?}");
  assert!(up > px(0.), "{up:?}");
}

/// 1.x hid what an update added, and so many users never saw it.
#[gpui::test]
fn a_panel_the_user_has_not_seen_is_counted_until_the_edit_mode_was_on(
  cx: &mut TestAppContext,
) {
  let folder = tempdir().unwrap();
  let saved = r#"{ "performancePanels": {
    "order": ["usage", "processes", "power", "cores", "gpuClocks", "network"],
    "hidden": []
  } }"#;
  std::fs::write(folder.path().join("store.json"), saved).unwrap();
  let mut app = Interface::open_in(folder.path(), cx);
  let seen: Vec<_> = ALL.into_iter().filter(|p| *p != "sensors").collect();
  assert_eq!(panels(&mut app), seen);
  app.activate("Button", "Edit panels (1 hidden panel not yet reviewed)");
  app.activate("Button", "Done");
  app.activate("Button", "Edit panels");
  app.activate("Button", "Show Sensors");
  assert_eq!(panels(&mut app), ALL);
}

#[gpui::test]
fn the_clocks_are_those_of_the_chosen_gpu(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  let graphs = |app: &mut Interface| {
    ["Core clock", "Memory clock"].map(|name| app.find("Image", name).is_some())
  };
  assert_eq!(graphs(&mut app), [true, true]);
  // It has no clocks, and says so in place of the graphs.
  app.activate("RadioButton", GPUS[1]);
  assert_eq!(graphs(&mut app), [false, false]);
}

#[gpui::test]
fn a_network_adapter_is_listed_with_its_address_and_speed(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  let name = "2.5GbE Controller, 192.0.2.10, Link speed: 2.5 Gb/s";
  assert!(app.find("ListItem", name).is_some());
}

#[gpui::test]
fn processes_are_added_up_by_app_and_the_choice_is_remembered(
  cx: &mut TestAppContext,
  next: &mut TestAppContext,
) {
  const BROWSER: &str = "browser.exe, 3 processes";
  let folder = tempdir().unwrap();
  let mut app = Interface::open_in(folder.path(), cx);
  assert!(app.find("Row", BROWSER).is_none());
  app.activate("Tab", "Apps");
  app.focus("TextInput", "Search by name or PID");
  app.type_text("browser");
  assert_eq!(app.names("Row"), [BROWSER]);
  assert!(!app.get("Row", BROWSER).is("expanded"));
  app.activate("Row", BROWSER);
  assert!(app.get("Row", BROWSER).is("expanded"));
  assert_eq!(app.names("Row").len(), 4);
  assert!(
    app.names("Row")[1..]
      .iter()
      .all(|name| name.starts_with("PID "))
  );
  // One of its processes has no GPU reading.
  app.get("Cell", "GPU Usage: Unavailable or still measuring");

  let mut app = Interface::open_in(folder.path(), next);
  assert!(app.get("Tab", "Apps").is("selected"));
  assert!(app.find("Row", BROWSER).is_some());
}

#[gpui::test]
fn the_order_of_the_processes_is_remembered(
  cx: &mut TestAppContext,
  next: &mut TestAppContext,
) {
  let folder = tempdir().unwrap();
  let mut app = Interface::open_in(folder.path(), cx);
  app.activate("ColumnHeader", "Memory");
  let mut app = Interface::open_in(folder.path(), next);
  assert_eq!(
    app.get("ColumnHeader", "Memory").description(),
    "Sorted, highest first"
  );
}

#[gpui::test]
fn the_process_list_fills_the_window_until_escape(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  app.activate("Button", "Enlarge the process list");
  assert_eq!(panels(&mut app), ["processes"]);
  assert_eq!(app.names("Meter").len(), 0);
  app.press("escape");
  assert_eq!(panels(&mut app), ALL);

  // The same with the button, which keeps the focus.
  app.press("enter");
  assert_eq!(panels(&mut app), ["processes"]);
  app.activate("Button", "Back to all panels");
  assert_eq!(panels(&mut app), ALL);
}

/// A core that vanishes from the list would look like one that the CPU lacks.
#[gpui::test]
fn a_core_without_a_reading_keeps_its_place(cx: &mut TestAppContext) {
  use crate::backend::CpuTemperatures;
  use hardviz_core::models::CpuCoreTemperature;

  let core = |processor_group, temperature_celsius| CpuCoreTemperature {
    processor_group,
    logical_processor: 0,
    temperature_celsius,
  };
  let mut app = Interface::open(cx);
  let backend = app.window.read(Backend::get);
  let mut missing = |second| {
    backend.staged.lock().unwrap().cpu_temperatures = Some(CpuTemperatures {
      cores: vec![core(0, Some(51.)), core(1, second)],
      ccds: Vec::new(),
    });
    app.pause(Duration::from_secs(5));
    let texts = app.names("Label");
    for name in ["Core at group 0, P0", "Core at group 1, P0"] {
      assert!(texts.iter().any(|text| text == name), "{name}: {texts:?}");
    }
    assert!(!texts.iter().any(|text| text.starts_with("CCD")));
    texts.iter().filter(|text| *text == "—").count()
  };
  let complete = missing(Some(62.));
  assert_eq!(missing(None), complete + 1);
}

#[gpui::test]
fn monitor_shows_only_the_graphs_and_is_remembered(
  cx: &mut TestAppContext,
  next: &mut TestAppContext,
) {
  let folder = tempdir().unwrap();
  let mut app = Interface::open_in(folder.path(), cx);
  app.activate("Tab", "Monitor");
  assert_eq!(panels(&mut app), ["usage"]);
  assert_eq!(app.names("Meter").len(), 0);
  app.activate("Button", "Power draw");
  assert_eq!(panels(&mut app), ["usage", "power"]);

  let mut app = Interface::open_in(folder.path(), next);
  assert_eq!(panels(&mut app), ["usage", "power"]);
  app.activate("Tab", "Panels");
  assert_eq!(panels(&mut app), ALL);
}

#[gpui::test]
fn the_options_of_monitor_are_on_the_graph(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  app.activate("Tab", "Monitor");
  let values = |app: &mut Interface| {
    let values = |cx: &mut gpui::App| {
      let values = Settings::get(cx).values();
      (values.line_graph_mix, values.graph_margin_px.pixels())
    };
    app.window.update(|_, cx| values(cx))
  };
  assert_eq!(values(&mut app), (true, 32));
  app.activate("Tab", "Separate");
  app.activate("Button", "More margin");
  assert_eq!(values(&mut app), (false, 40));

  assert!(app.get("Button", "RAM").is("toggled"));
  app.activate("Button", "RAM");
  assert!(!app.get("Button", "RAM").is("toggled"));
}

/// Someone who chose Monitor for a small window gets its graph, not the rows.
#[gpui::test]
fn monitor_stays_in_a_small_window(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  app.activate("Tab", "Monitor");
  app.resize(size(px(400.), px(300.)));
  assert_eq!(panels(&mut app), ["usage"]);
  assert!(app.find("Tab", "Separate").is_none());

  // Its number of bytes in use goes on as well.
  let live = app.window.update(|_, cx| main_window::live(cx));
  app
    .window
    .update(|_, cx| live.update(cx, |live, _| live.memory_bytes = None));
  app.pause(Duration::from_secs(4));
  let bytes = app.window.update(|_, cx| live.read(cx).memory_bytes);
  assert!(bytes.is_some());
}

#[gpui::test]
fn escape_works_after_the_focused_row_was_scrolled_away(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  app.resize(size(px(1_000.), px(520.)));
  app.activate("Tab", "Apps");
  app.activate("Button", "Enlarge the process list");
  let rows = |app: &mut Interface| app.names("Row");
  // Only a row that opens takes the focus.
  let mut opening = rows(&mut app).into_iter();
  let first = opening.find(|name| name.ends_with(" processes")).unwrap();
  app.activate("Row", &first);
  app.window.simulate_event(ScrollEvent {
    position: point(px(500.), px(400.)),
    delta: ScrollDelta::Pixels(point(px(0.), px(-2_000.))),
    ..Default::default()
  });
  app.settle();
  assert!(!rows(&mut app).contains(&first));
  app.press("escape");
  assert_eq!(panels(&mut app), ALL);
}

#[gpui::test]
fn a_click_on_its_name_hides_a_line_and_it_stays_hidden(
  cx: &mut TestAppContext,
  next: &mut TestAppContext,
) {
  let folder = tempdir().unwrap();
  let mut app = Interface::open_in(folder.path(), cx);
  for name in ["CPU", "RAM", "GPU"] {
    assert!(app.get("Button", name).is("toggled"), "{name}");
  }
  app.activate("Button", "RAM");
  assert!(!app.get("Button", "RAM").is("toggled"));

  let mut app = Interface::open_in(folder.path(), next);
  assert!(!app.get("Button", "RAM").is("toggled"));
  assert!(app.get("Button", "CPU").is("toggled"));
  app.activate("Button", "RAM");
  assert!(app.get("Button", "RAM").is("toggled"));
}

#[gpui::test]
fn the_app_that_blocks_the_motherboard_sensors_is_named(cx: &mut TestAppContext) {
  use hardviz_core::models::{MotherboardNotAnswered, ProviderAttemptOutcome};

  let mut app = Interface::open(cx);
  let mut names_it = |reason: MotherboardNotAnswered| {
    app.window.update(|_, cx| {
      main_window::live(cx).update(cx, |live, cx| {
        live.stay_at(
          |snapshot| {
            snapshot.optional_sensor_providers.motherboard_sensors =
              Some(ProviderAttemptOutcome::NotAnswered(reason));
          },
          cx,
        );
      });
    });
    app.settle();
    app
      .window
      .debug_bounds("motherboard-sensors-blocked")
      .is_some()
  };

  assert!(!names_it(MotherboardNotAnswered::NoChip));
  assert!(names_it(MotherboardNotAnswered::AccessFailed));
  assert!(!names_it(MotherboardNotAnswered::NoChip));
}
