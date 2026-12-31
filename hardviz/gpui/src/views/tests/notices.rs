use std::sync::Arc;

use gpui::{Context, TestAppContext};
use hardviz_core::models::ExternalComponentGuidanceCandidate;
use tempfile::tempdir;

use super::*;

const SENSORS: &str = "Some sensor readings are unavailable";

fn miss_sensors(live: &mut Live, cx: &mut Context<Live>) {
  let Some(snapshot) = &mut live.latest else {
    return;
  };
  let snapshot = Arc::make_mut(snapshot);
  let candidates = &mut snapshot.external_component_guidance_candidates;
  if candidates.is_empty() {
    let reason = || "PawnIO is not installed".to_owned();
    candidates.extend([
      ExternalComponentGuidanceCandidate::pawnio_cpu_package_temperature(reason()),
      ExternalComponentGuidanceCandidate::pawnio_motherboard_sensors(reason()),
    ]);
    cx.notify();
  }
}

/// The demo goes on to publish snapshots, and has all the sensors.
fn without_sensors(app: &mut Interface) {
  let live = app.window.update(|_, cx| main_window::live(cx));
  app.window.update(|_, cx| {
    live.update(cx, miss_sensors);
    cx.observe(&live, |live, cx| live.update(cx, miss_sensors))
      .detach();
  });
  app.settle();
}

/// The user may have set the sensors up in the meantime.
#[gpui::test]
fn the_notice_goes_when_the_sensors_answer(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  let live = app.window.update(|_, cx| main_window::live(cx));
  let mut is_shown = |change: fn(&mut Live, &mut Context<Live>)| {
    app.window.update(|_, cx| live.update(cx, change));
    app.settle();
    app.find("Status", SENSORS).is_some()
  };
  assert!(!is_shown(|live, cx| live.stay_at(|_| {}, cx)));
  assert!(is_shown(miss_sensors));
  assert!(!is_shown(|live, cx| live.stay_at(
    |snapshot| snapshot.external_component_guidance_candidates.clear(),
    cx,
  )));
}

#[gpui::test]
fn missing_sensors_are_named_where_they_would_be(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  assert_eq!(app.find("Status", SENSORS), None);
  without_sensors(&mut app);
  let missing = app.get("Status", SENSORS).description().to_owned();
  assert!(missing.contains("CPU package temperature / motherboard temperatures"));
  app.activate("Button", "Motherboard sensors");
  let missing = app.get("Status", SENSORS).description().to_owned();
  assert!(!missing.contains("motherboard"), "{missing}");
  app.activate("Tab", "Monitor");
  assert_eq!(app.find("Status", SENSORS), None);
  app.press("secondary-2");
  assert_eq!(app.find("Status", SENSORS), None);
}

#[gpui::test]
fn missing_sensors_can_be_reported(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  without_sensors(&mut app);
  let missing = app.get("Status", SENSORS).description().to_owned();
  assert!(missing.contains("share which sensors work"), "{missing}");
  app.activate("Button", "Hardware Compatibility Report");
  app.get("Button", "Save Markdown…");
  app.activate("Button", "Back");
  assert!(app.get("Tab", "System Specifications").is("selected"));
}

#[gpui::test]
fn the_notice_about_sensors_can_be_hidden_for_now_and_for_good(
  cx: &mut TestAppContext,
  next: &mut TestAppContext,
  last: &mut TestAppContext,
) {
  let folder = tempdir().unwrap();
  let mut app = Interface::open_in(folder.path(), cx);
  without_sensors(&mut app);
  app.activate("Button", "Close");
  assert_eq!(app.find("Status", SENSORS), None);

  let mut app = Interface::open_in(folder.path(), next);
  without_sensors(&mut app);
  app.activate("Button", "Motherboard sensors");
  app.activate("Button", "Never show again");
  app.activate("Button", "Motherboard sensors");
  assert_eq!(app.find("Status", SENSORS), None);

  let mut app = Interface::open_in(folder.path(), last);
  without_sensors(&mut app);
  let missing = app.get("Status", SENSORS).description().to_owned();
  assert!(!missing.contains("CPU"), "{missing}");
}
