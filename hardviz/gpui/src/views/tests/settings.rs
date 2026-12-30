use gpui::{TestAppContext, WindowVisibility};
use serde_json::json;
use tempfile::tempdir;

use super::*;
use crate::{i18n::Text, settings::ThemeChoice, tray};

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
fn the_license_page_closes_with_its_button_or_with_the_screen(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  let is_open = |app: &mut Interface| app.find("Tab", "Application license").is_some();
  app.press("secondary-,");
  app.activate("Button", "License");
  app.activate("Tab", "Third-party licenses");
  app.activate("Button", "Back");
  assert!(!is_open(&mut app));

  app.activate("Button", "License");
  app
    .window
    .simulate_visibility_change(WindowVisibility::Hidden);
  app
    .window
    .simulate_visibility_change(WindowVisibility::Visible);
  app.settle();
  assert!(is_open(&mut app));
  app.press("secondary-1");
  app.press("secondary-,");
  assert!(!is_open(&mut app));
}

/// Moving a reading takes no mouse, and one of them always stays.
#[gpui::test]
fn the_tray_readings_are_ordered_and_hidden_with_the_keyboard(cx: &mut TestAppContext) {
  cx.update(|cx| cx.set_global(tray::OnDesktop));
  let mut app = Interface::open(cx);
  app.press("secondary-,");
  app.activate("Switch", "Tray widget");
  let names = app.names("CheckBox");
  let last = names.len() - 1;
  for (index, name) in names.iter().enumerate() {
    let up = app.get("Button", &format!("Move up: {name}"));
    let down = app.get("Button", &format!("Move down: {name}"));
    assert_eq!(up.is_enabled(), index > 0, "{name}");
    assert_eq!(down.is_enabled(), index < last, "{name}");
  }

  app.activate("Button", &format!("Move down: {}", names[0]));
  let mut moved = names.clone();
  moved.swap(0, 1);
  assert_eq!(app.names("CheckBox"), moved);
  app.activate("Button", &format!("Move up: {}", names[0]));
  assert_eq!(app.names("CheckBox"), names);

  for name in &names[..last] {
    assert!(app.get("CheckBox", &names[last]).is_enabled());
    app.activate("CheckBox", name);
  }
  assert!(!app.get("CheckBox", &names[last]).is_enabled());
  assert!(app.get("CheckBox", &names[0]).is_enabled());
}

/// A period that was not meant would delete the history before it.
#[gpui::test]
fn a_custom_period_is_saved_only_when_it_is_entered_whole(cx: &mut TestAppContext) {
  const FIELD: &str = "days (1 to 100000)";

  let mut app = Interface::open(cx);
  let kept = |app: &mut Interface| app.settings(|s| s.values().retention());
  app.press("secondary-,");
  for period in [
    "30 days", "90 days", "1 year", "3 years", "6 months", "5 years",
  ] {
    app.get("RadioButton", period);
  }
  app.activate("RadioButton", "90 days");
  assert_eq!(app.find("TextInput", FIELD), None);
  // The arrow keys choose each period on the way, and "Forever" is the last.
  app.activate("RadioButton", "Custom");
  assert_eq!(kept(&mut app), None);

  app.focus("TextInput", FIELD);
  app.press("secondary-a");
  app.type_text("45");
  assert_eq!(kept(&mut app), None);
  app.press("enter");
  assert_eq!(kept(&mut app), Some(45));
  for unusable in ["0", "100001"] {
    app.focus("TextInput", FIELD);
    app.press("secondary-a");
    app.type_text(unusable);
    app.press("enter");
    assert_eq!(kept(&mut app), Some(45), "{unusable}");
  }
  assert!(app.get("RadioButton", "Custom").is("selected"));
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
fn a_picture_is_chosen_and_deleted(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  let chosen =
    |app: &mut Interface| app.settings(|s| s.values().selected_background_img.is_some());
  app.press("secondary-,");
  assert_eq!(app.find("Slider", "Opacity"), None);
  app.activate("RadioButton", "Image 1");
  assert!(chosen(&mut app));
  assert!(app.get("RadioButton", "Image 1").is("selected"));
  app.get("Slider", "Opacity");

  app.activate("RadioButton", "None");
  assert!(!chosen(&mut app));
  app.activate("RadioButton", "Image 1");
  app.activate("Button", "Delete image 1");
  assert!(!chosen(&mut app));
  assert_eq!(app.find("RadioButton", "Image 1"), None);
}

/// A picture that 1.x added, and one that can no longer be read.
#[gpui::test]
fn the_pictures_of_1x_are_listed_and_a_broken_one_can_go(cx: &mut TestAppContext) {
  let folder = tempdir().unwrap();
  let pictures = folder.path().join("BgImages");
  std::fs::create_dir(&pictures).unwrap();
  let (older, broken) = (uuid::Uuid::from_u128(1), uuid::Uuid::from_u128(2));
  let file = |id| pictures.join(format!("bg-img-{id}.png"));
  image::RgbImage::new(4, 4).save(file(older)).unwrap();
  std::fs::write(file(broken), "not a picture").unwrap();
  let mut app = Interface::open_in(folder.path(), cx);
  app.press("secondary-,");
  // The latest one is first.
  app.activate("Button", "Delete image 1");
  assert!(!file(broken).exists() && file(older).exists());
  app.activate("RadioButton", "Image 1");
  let saved = saved(folder.path());
  assert_eq!(saved["selectedBackgroundImg"], older.to_string());
}

#[gpui::test]
fn an_opacity_that_cannot_be_saved_goes_back(cx: &mut TestAppContext) {
  let folder = tempdir().unwrap();
  let pictures = folder.path().join("BgImages");
  std::fs::create_dir(&pictures).unwrap();
  let id = uuid::Uuid::from_u128(1);
  let picture = pictures.join(format!("bg-img-{id}.png"));
  image::RgbImage::new(4, 4).save(picture).unwrap();
  let mut app = Interface::open_in(folder.path(), cx);
  app.press("secondary-,");
  app.activate("RadioButton", "Image 1");
  let before = app.get("Slider", "Opacity");
  app.focus("Slider", "Opacity");
  app.press("left");
  let changed = app.get("Slider", "Opacity");
  assert_ne!(changed, before);

  let file = folder.path().join("settings.json");
  std::fs::remove_file(&file).unwrap();
  std::fs::create_dir(&file).unwrap();
  app.press("left");
  assert!(app.settings(|settings| settings.problem.is_some()));
  assert_eq!(app.get("Slider", "Opacity"), changed);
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
