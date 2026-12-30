use gpui::TestAppContext;
use tempfile::tempdir;

use super::*;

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
  assert!(app.get("ColumnHeader", "CPU Usage").is("selected"));
  app.activate("ColumnHeader", "Memory");
  assert!(app.get("ColumnHeader", "Memory").is("selected"));
  assert!(!app.get("ColumnHeader", "CPU Usage").is("selected"));

  assert!(app.names("Row").len() > 1);
  app.focus("TextInput", "Search by name or PID");
  app.type_text("1204");
  assert_eq!(app.names("Row").len(), 1);
  app.type_text("x");
  assert_eq!(app.names("Row").len(), 0);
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
  const MARKS: [(&str, &str, &str); 5] = [
    ("usage", "Image", "Usage graphs"),
    ("processes", "ColumnHeader", "Name"),
    ("power", "Image", "Power draw"),
    ("cores", "Group", "Per-core usage"),
    ("sensors", "Button", "Motherboard sensors"),
  ];
  let is_shown = |app: &mut Interface, role, name| app.find(role, name).is_some();
  MARKS
    .into_iter()
    .filter(|(_, role, name)| is_shown(app, role, name))
    .map(|(panel, ..)| panel)
    .collect()
}

const ALL: [&str; 5] = ["usage", "processes", "power", "cores", "sensors"];

#[gpui::test]
fn a_panel_is_hidden_in_the_menu_and_stays_hidden(
  cx: &mut TestAppContext,
  next: &mut TestAppContext,
) {
  let folder = tempdir().unwrap();
  let mut app = Interface::open_in(folder.path(), cx);
  assert_eq!(panels(&mut app), ALL);
  app.activate("Button", "Panels");
  app.activate("CheckBox", "Live processes");
  assert_eq!(panels(&mut app), ["usage", "power", "cores", "sensors"]);

  let mut app = Interface::open_in(folder.path(), next);
  assert_eq!(panels(&mut app), ["usage", "power", "cores", "sensors"]);
  app.activate("Button", "Panels");
  app.activate("Button", "Restore the default panels");
  assert_eq!(panels(&mut app), ALL);
}

#[gpui::test]
fn the_keyboard_moves_a_panel(cx: &mut TestAppContext) {
  let folder = tempdir().unwrap();
  let mut app = Interface::open_in(folder.path(), cx);
  app.activate("Button", "Panels");
  assert!(!app.get("Button", "Move up: Usage graphs").is_enabled());
  assert!(!app.get("Button", "Move down: Sensors").is_enabled());
  app.activate("Button", "Move up: Sensors");
  app.press("enter");
  let order = app
    .window
    .update(|_, cx| ViewState::get(cx).panels().order());
  use crate::panels::Panel::*;
  assert_eq!(order, [Usage, Processes, Sensors, Power, Cores]);
}

/// 1.x hid what an update added, and so many users never saw it.
#[gpui::test]
fn a_panel_the_user_has_not_seen_is_marked_until_the_menu_was_open(
  cx: &mut TestAppContext,
) {
  let folder = tempdir().unwrap();
  let saved = r#"{ "performancePanels": {
    "order": ["usage", "processes", "power", "cores"], "hidden": []
  } }"#;
  std::fs::write(folder.path().join("store.json"), saved).unwrap();
  let mut app = Interface::open_in(folder.path(), cx);
  assert_eq!(panels(&mut app), ["usage", "processes", "power", "cores"]);
  app.activate("Button", "Panels, new: Sensors");
  assert!(!app.get("CheckBox", "Sensors, new").is("toggled"));
  app.press("escape");
  app.activate("Button", "Panels");
  app.activate("CheckBox", "Sensors");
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
