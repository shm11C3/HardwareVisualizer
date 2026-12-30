use gpui::TestAppContext;
use serde_json::json;
use tempfile::tempdir;

use super::*;
use crate::{i18n::Text, settings::ThemeChoice};

fn saved(folder: &Path) -> Value {
  serde_json::from_slice(&std::fs::read(folder.join("settings.json")).unwrap()).unwrap()
}

#[gpui::test]
fn a_change_is_shown_saved_and_there_after_a_restart(
  cx: &mut TestAppContext,
  next: &mut TestAppContext,
) {
  let folder = tempdir().unwrap();
  let mut app = Interface::open_in(folder.path(), cx);
  app.press("secondary-,");
  app.activate("Switch", "Record history");
  app.activate("Tab", "Fahrenheit (°F)");
  assert!(!app.get("Switch", "Record history").is("toggled"));
  assert!(app.get("Tab", "Fahrenheit (°F)").is("selected"));
  let file = saved(folder.path());
  assert_eq!(file["temperatureUnit"], "F");
  assert_eq!(file["hardwareArchive"]["enabled"], false);

  let mut app = Interface::open_in(folder.path(), next);
  app.press("secondary-,");
  assert!(!app.get("Switch", "Record history").is("toggled"));
  assert!(app.get("Tab", "Fahrenheit (°F)").is("selected"));
}

/// Otherwise the user would believe in a setting that the next start loses.
#[gpui::test]
fn a_change_that_cannot_be_saved_is_not_shown(cx: &mut TestAppContext) {
  let folder = tempdir().unwrap();
  let mut app = Interface::open_in(folder.path(), cx);
  app.press("secondary-,");
  let file = folder.path().join("settings.json");
  std::fs::remove_file(&file).unwrap();
  std::fs::create_dir(&file).unwrap();
  app.activate("Switch", "Record history");
  assert!(app.get("Switch", "Record history").is("toggled"));
  assert!(app.settings(|settings| settings.problem.is_some()));

  std::fs::remove_dir(&file).unwrap();
  app.activate("Switch", "Record history");
  assert!(!app.get("Switch", "Record history").is("toggled"));
  assert!(app.settings(|settings| settings.problem.is_none()));
}

#[gpui::test]
fn another_language_is_used_at_once(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  app.press("secondary-,");
  app.activate("Tab", "日本語");
  assert_eq!(app.find("Tab", "Settings"), None);
  let name = Text::Settings.in_language(Language::Ja);
  assert!(app.get("Tab", name).is("selected"));
}

#[gpui::test]
fn a_theme_is_chosen_from_the_menu(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  app.press("secondary-,");
  app.activate("Button", "Color Mode: System Default");
  assert_eq!(app.names("MenuItem").len(), ThemeChoice::ALL.len());
  assert!(app.get("MenuItem", "System Default").is("toggled"));
  // The first press of the arrow key goes to the first item.
  app.press("down down down enter");
  assert_eq!(app.names("MenuItem"), Vec::<String>::new());
  app.get("Button", "Color Mode: Dark");
  assert_eq!(app.settings(|s| s.values().theme), ThemeChoice::Dark);
}

/// Without an icon the window could not be opened again.
#[gpui::test]
fn without_a_tray_its_settings_are_off_and_disabled(cx: &mut TestAppContext) {
  let folder = tempdir().unwrap();
  let file = json!({ "closeToTray": true, "trayWidget": { "enabled": true } });
  std::fs::write(folder.path().join("settings.json"), file.to_string()).unwrap();
  let mut app = Interface::open_in(folder.path(), cx);
  app.press("secondary-,");
  for name in ["Close to tray instead of quitting", "Tray widget"] {
    let switch = app.get("Switch", name);
    assert!(!switch.is("toggled") && !switch.is_enabled(), "{name}");
  }
  assert_eq!(app.names("CheckBox"), Vec::<String>::new());
}

#[gpui::test]
fn history_is_kept_for_a_chosen_period_or_for_ever(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  let kept = |app: &mut Interface| app.settings(|s| s.values().retention());
  app.press("secondary-,");
  app.activate("RadioButton", "90 days");
  assert_eq!(kept(&mut app), Some(90));
  app.activate("RadioButton", "Forever");
  assert_eq!(kept(&mut app), None);
  assert!(app.get("RadioButton", "Forever").is("selected"));
}

#[gpui::test]
fn chosen_line_colors_can_be_reset(cx: &mut TestAppContext) {
  let folder = tempdir().unwrap();
  let file = json!({ "lineGraphColor": { "cpu": [1, 2, 3] } });
  std::fs::write(folder.path().join("settings.json"), file.to_string()).unwrap();
  let mut app = Interface::open_in(folder.path(), cx);
  app.press("secondary-,");
  assert!(app.get("Button", "Line Color: Reset").is_enabled());
  app.activate("Button", "Line Color: Reset");
  assert!(!app.get("Button", "Line Color: Reset").is_enabled());
  assert_ne!(
    saved(folder.path())["lineGraphColor"]["cpu"],
    json!([1, 2, 3])
  );
}

#[gpui::test]
fn the_fill_under_the_lines_can_be_turned_off(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  app.press("secondary-,");
  app.activate("Switch", "Fill Under the Lines");
  assert!(!app.get("Switch", "Fill Under the Lines").is("toggled"));
  assert!(!app.settings(|s| s.values().line_graph_fill));
}

#[gpui::test]
fn the_style_and_the_split_of_the_graphs_are_saved(cx: &mut TestAppContext) {
  let folder = tempdir().unwrap();
  let mut app = Interface::open_in(folder.path(), cx);
  app.press("secondary-,");
  app.activate("Tab", "Steps");
  app.activate("Switch", "One Graph for All Lines");
  assert!(app.get("Tab", "Steps").is("selected"));
  assert!(!app.get("Switch", "One Graph for All Lines").is("toggled"));
  let file = saved(folder.path());
  assert_eq!(file["lineGraphType"], "step");
  assert_eq!(file["lineGraphMix"], false);
}
