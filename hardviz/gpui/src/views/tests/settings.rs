use gpui::{TestAppContext, WindowVisibility, px};
use hardviz_core::models::{
  ConfigurationSequence, MotherboardNotAnswered, ProviderAttemptOutcome,
};
use serde_json::json;
use tempfile::tempdir;

use super::*;
use crate::{
  backend::{HistoryProblem, demo_sensors},
  monitoring::{live::Loadable, sensor_setup::SensorSetup},
  notices::history_problem,
  saved::settings::ThemeChoice,
  text::i18n::Text,
  tray,
};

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

#[gpui::test]
fn titles_hidden_in_1_x_stay_hidden_until_the_user_shows_them(
  cx: &mut TestAppContext,
  next: &mut TestAppContext,
) {
  let folder = tempdir().unwrap();
  let old = r#"{ "dashboardVisibleItems": ["cpu", "gpu"] }"#;
  std::fs::write(folder.path().join("store.json"), old).unwrap();
  let mut app = Interface::open_in(folder.path(), cx);
  app.press("secondary-,");
  assert!(!app.get("Switch", "Show screen titles").is("toggled"));
  app.activate("Switch", "Show screen titles");
  assert_eq!(saved(folder.path())["showScreenTitles"], true);

  let mut app = Interface::open_in(folder.path(), next);
  app.press("secondary-,");
  assert!(app.get("Switch", "Show screen titles").is("toggled"));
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
  let failed = "Could not save this setting. The previous value was restored.";
  app.get("Status", failed);

  std::fs::remove_dir(&file).unwrap();
  app.activate("Switch", "Record history");
  assert!(!app.get("Switch", "Record history").is("toggled"));
  assert_eq!(app.find("Status", failed), None);
}

#[gpui::test]
fn unreadable_settings_are_reported_on_every_screen_until_dismissed(
  cx: &mut TestAppContext,
) {
  let folder = tempdir().unwrap();
  std::fs::create_dir(folder.path().join("settings.json")).unwrap();
  let mut app = Interface::open_in(folder.path(), cx);
  let failed = "Could not read the settings file. Defaults are in use and nothing will be written to it.";
  for keys in ["secondary-1", "secondary-2", "secondary-3", "secondary-,"] {
    app.press(keys);
    app.get("Status", failed);
  }
  app.activate("Button", "Close");
  assert_eq!(app.find("Status", failed), None);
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
  // As after the first start: the language of the system, which is English in tests.
  app
    .window
    .update(|_, cx| Settings::update(cx, |values| values.language = None));
  app.press("secondary-,");
  app.activate("Button", "Language: English");
  assert_eq!(app.names("MenuItem"), ["English", "日本語", "Русский"]);
  assert!(app.get("MenuItem", "English").is("toggled"));
  assert_eq!(app.settings(|s| s.values().language), None);
  // The first press of the arrow key goes to the first item.
  app.press("down down enter");
  assert_eq!(app.settings(|s| s.values().language), Some(Language::Ja));
  app.get("Button", "言語: 日本語");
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
fn a_backup_is_saved_where_the_user_chooses(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  app.press("secondary-,");
  for is_chosen in [false, true] {
    app.activate("Button", "Back Up Now…");
    app.window.simulate_new_path_selection(|_| {
      is_chosen.then(|| Path::new("chosen.hvbackup").to_path_buf())
    });
    app.settle();
    let saved = app.find("Status", "Saved: chosen.hvbackup");
    assert_eq!(saved.is_some(), is_chosen);
    assert!(app.get("Button", "Back Up Now…").is_enabled());
  }
}

/// The history is replaced only after the user has read what is in the backup.
#[gpui::test]
fn a_backup_is_restored_after_a_question(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  let mut restart = app.window.expect_restart();
  let choose = |app: &mut Interface| {
    app.activate("Button", "Restore…");
    app
      .window
      .simulate_path_prompt_response(|_| Some(vec!["chosen.hvbackup".into()]));
    app.settle();
  };
  app.press("secondary-,");
  choose(&mut app);
  app.activate("Button", "Cancel");
  assert_eq!(app.find("Button", "Replace and Restart"), None);
  assert!(restart.try_recv().unwrap().is_none());

  choose(&mut app);
  app.activate("Button", "Replace and Restart");
  assert!(restart.try_recv().unwrap().is_some());
}

/// It could not be opened, and the way back is a backup.
#[gpui::test]
fn a_history_problem_leads_to_the_backups(cx: &mut TestAppContext) {
  let problem = HistoryProblem {
    error: "damaged".to_owned(),
    is_newer: false,
  };
  cx.update(|cx| history_problem::start(Some(problem), cx));
  let mut app = Interface::open(cx);
  let mut restart = app.window.expect_restart();
  app.activate("Button", "Restore a backup…");
  assert_eq!(app.find("Button", "Try again"), None);
  assert!(app.get("Tab", "Settings").is("selected"));
  let section = app.focused().unwrap();
  assert_eq!(
    (section.role.as_str(), section.name.as_str()),
    ("Group", "History")
  );
  let (section, window) = (
    app.window.debug_bounds("history-settings").unwrap(),
    app.window.update(|window, _| window.viewport_size()),
  );
  assert!(section.top() >= px(0.) && section.top() < window.height / 2.);

  app.activate("Button", "Restore…");
  app
    .window
    .simulate_path_prompt_response(|_| Some(vec!["chosen.hvbackup".into()]));
  app.settle();
  assert!(restart.try_recv().unwrap().is_none());
  app.activate("Button", "Replace and Restart");
  assert!(restart.try_recv().unwrap().is_some());
}

#[gpui::test]
fn an_earlier_history_is_restored_or_removed(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  let mut restart = app.window.expect_restart();
  let earlier = |app: &mut Interface, action: &str| -> Vec<String> {
    let mut names = app.names("Button");
    names.retain(|name| name.starts_with(&format!("{action}… ")));
    names
  };
  app.press("secondary-,");
  let removable = earlier(&mut app, "Remove");
  assert_eq!(removable.len(), 3);
  // One that cannot be opened is no backup.
  let restorable = earlier(&mut app, "Restore");
  assert!(restorable.len() == 2 && restorable[0].contains("before a restore"));

  for (answer, left) in [("Cancel", &removable[..]), ("Delete", &removable[1..])] {
    app.activate("Button", &removable[0]);
    app.activate("Button", answer);
    assert_eq!(earlier(&mut app, "Remove"), left);
  }

  app.activate("Button", &restorable[1]);
  assert!(restart.try_recv().unwrap().is_none());
  app.activate("Button", "Replace and Restart");
  assert!(restart.try_recv().unwrap().is_some());
}

#[gpui::test]
fn pawnio_is_installed_once_and_then_wants_a_restart(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  app.press("secondary-,");
  app.get("Button", "Check again");
  app.activate("Button", "Install PawnIO");
  assert_eq!(app.find("Button", "Install PawnIO"), None);
  assert_eq!(app.find("Button", "Restart the app"), None);
  app.wait(Duration::from_secs(3));
  app.get("Button", "Restart the app");
  assert_eq!(app.find("Button", "Install PawnIO"), None);
}

/// Only a report of the chip can lead to support for it.
#[gpui::test]
fn an_unknown_motherboard_chip_can_be_reported(cx: &mut TestAppContext) {
  const REPORT: &str = "Hardware Compatibility Report";
  const ADVICE: &str = "A motherboard chip was detected but not recognized, \
                        so its temperatures and fan speeds are not shown.";

  let mut app = Interface::open(cx);
  app.press("secondary-,");
  // Without PawnIO nothing asked the chip.
  app.window.update(|_, cx| {
    let setup = cx.global_mut::<SensorSetup>();
    setup.sensors = Loadable::Ready(demo_sensors(true));
  });
  let mut offers = |reason| {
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
    let is_explained = app.names("Label").iter().any(|text| text == ADVICE);
    let buttons = app.names("Button");
    let reports = buttons.iter().filter(|name| *name == REPORT).count();
    (is_explained, reports)
  };
  // The other one is always there, at the end of the page.
  assert_eq!(offers(MotherboardNotAnswered::NoChip), (false, 1));
  let unknown = MotherboardNotAnswered::UnrecognizedChip(ConfigurationSequence::Ite);
  assert_eq!(offers(unknown), (true, 2));
}

#[gpui::test]
fn a_missing_sensor_service_leads_to_its_settings(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  assert_eq!(app.find("Button", "Open sensor settings"), None);
  app.window.update(|_, cx| {
    main_window::live(cx).update(cx, |live, cx| {
      let missing = MotherboardNotAnswered::ServiceUnavailable;
      live.stay_at(
        |snapshot| {
          snapshot.optional_sensor_providers.motherboard_sensors =
            Some(ProviderAttemptOutcome::NotAnswered(missing));
        },
        cx,
      );
    });
  });

  app.activate("Button", "Open sensor settings");
  assert!(app.get("Tab", "Settings").is("selected"));
  let section = app.focused().unwrap();
  assert_eq!(
    (section.role.as_str(), section.name.as_str()),
    ("Group", "Sensors")
  );
  let (section, window) = (
    app.window.debug_bounds("sensor-settings").unwrap(),
    app.window.update(|window, _| window.viewport_size()),
  );
  assert!(section.top() >= px(0.) && section.top() < window.height / 2.);
}

#[gpui::test]
fn the_usage_source_of_the_gpus_can_be_shown(cx: &mut TestAppContext) {
  let folder = tempdir().unwrap();
  let mut app = Interface::open_in(folder.path(), cx);
  app.press("secondary-,");
  app.activate("Switch", "Show GPU usage source");
  assert!(app.get("Switch", "Show GPU usage source").is("toggled"));
  let state = std::fs::read(folder.path().join("store.json")).unwrap();
  let state: Value = serde_json::from_slice(&state).unwrap();
  assert_eq!(state["showGpuUsageSource"], true);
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
  assert!(app.get("RadioButton", "Image 1").is("toggled"));
  app.get("Slider", "Opacity");

  app.activate("RadioButton", "None");
  assert!(!chosen(&mut app));
  app.activate("RadioButton", "Image 1");
  assert_eq!(app.find("Button", "Choose an image"), None);
  app.activate("Button", "Delete image 1");
  assert!(!chosen(&mut app));
  assert_eq!(app.find("RadioButton", "Image 1"), None);
  assert_eq!(app.find("RadioButton", "None"), None);
  assert!(app.get("Button", "Choose an image").is_enabled());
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
fn a_transparent_window_offers_opacity_and_blur(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  app.press("secondary-,");
  assert_eq!(app.find("Slider", "Window opacity"), None);
  app.activate("Switch", "Transparent UI");
  assert!(app.settings(|s| s.values().transparent_ui));
  app.get("Slider", "Window opacity");
  app.activate("Tab", "Off");
  assert!(app.get("Tab", "Off").is("selected"));
  app.activate("Switch", "Transparent UI");
  assert_eq!(app.find("Slider", "Window opacity"), None);
}

/// The keyboard can turn it off while the mouse still holds the slider.
#[gpui::test]
fn an_opacity_that_was_not_saved_is_gone_with_its_slider(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  app.press("secondary-,");
  app.activate("Switch", "Transparent UI");
  let saved = app.get("Slider", "Window opacity");
  let held = |_: &mut gpui::Window, cx: &mut gpui::App| {
    crate::appearance::transparency::preview(Some(40), cx);
    crate::appearance::pictures::preview_opacity(Some(40), cx);
  };
  app.window.update(held);
  app.activate("Switch", "Transparent UI");
  assert!(
    !app
      .window
      .update(|_, cx| crate::appearance::transparency::is_previewing(cx))
  );
  app.activate("Switch", "Transparent UI");
  assert_eq!(app.get("Slider", "Window opacity"), saved);

  app
    .window
    .update(|_, cx| crate::appearance::pictures::choose(None, cx));
  assert!(
    !app
      .window
      .update(|_, cx| crate::appearance::pictures::is_previewing(cx))
  );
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
  assert_eq!(app.get("Slider", "Opacity").aria, changed.aria);
}

#[gpui::test]
fn the_version_can_be_copied_with_the_system(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  app.press("secondary-,");
  app.activate("Button", "Copy version");
  let copied = app
    .window
    .read_from_clipboard()
    .and_then(|item| item.text());
  let expected = format!(
    "HardwareVisualizer {} ({} {})",
    env!("CARGO_PKG_VERSION"),
    std::env::consts::OS,
    std::env::consts::ARCH
  );
  assert_eq!(copied, Some(expected));
}

#[gpui::test]
fn chosen_line_colors_can_be_reset(cx: &mut TestAppContext) {
  let folder = tempdir().unwrap();
  let file = json!({ "lineGraphColor": { "cpu": [1, 2, 3] } });
  std::fs::write(folder.path().join("settings.json"), file.to_string()).unwrap();
  let mut app = Interface::open_in(folder.path(), cx);
  app.press("secondary-,");
  assert!(app.get("Button", "Graph Colors: Reset").is_enabled());
  app.activate("Button", "Graph Colors: Reset");
  assert!(!app.get("Button", "Graph Colors: Reset").is_enabled());
  assert_ne!(
    saved(folder.path())["lineGraphColor"]["cpu"],
    json!([1, 2, 3])
  );
}

#[gpui::test]
fn the_fill_under_the_lines_can_be_turned_off(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  app.press("secondary-,");
  app.activate("Switch", "Fill Under Graph Lines");
  assert!(!app.get("Switch", "Fill Under Graph Lines").is("toggled"));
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

/// The hardware of the demo is made up, so its report must not reach GitHub.
#[gpui::test]
fn the_compatibility_report_opens_and_a_demo_cannot_post_it(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  app.press("secondary-,");
  app.activate("Button", "Hardware Compatibility Report");
  assert!(!app.get("Button", "Copy and open GitHub form").is_enabled());
  assert!(app.get("Button", "Save Markdown…").is_enabled());

  let folder = tempdir().unwrap();
  let save = |app: &mut Interface, file: &str| {
    app.activate("Button", "Save Markdown…");
    let file = folder.path().join(file);
    let choose = |_: &Path| Some(file);
    app.window.simulate_new_path_selection(choose);
    app.settle();
  };
  save(&mut app, "missing/report.md");
  app.get("Status", "Could not save the report.");
  save(&mut app, "report.md");
  app.get("Status", "The report was saved.");
  assert_eq!(app.find("Switch", "Record history"), None);
}
