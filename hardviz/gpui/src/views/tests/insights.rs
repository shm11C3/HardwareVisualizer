use gpui::TestAppContext;

use super::*;

#[gpui::test]
fn stepping_back_in_time_leaves_the_latest_period(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  app.press("secondary-3");
  app.activate("Tab", "24h");
  assert!(app.get("Tab", "24h").is("selected"));
  assert!(!app.get("Button", "Newer").is_enabled());

  app.activate("Button", "Older");
  assert!(!app.get("Tab", "24h").is("selected"));
  app.activate("Button", "Back to latest");
  assert!(app.get("Tab", "24h").is("selected"));
  assert_eq!(app.find("Button", "Back to latest"), None);
}

#[gpui::test]
fn cooling_answers_whether_it_became_worse(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  app.press("secondary-3");
  app.activate("Tab", "Cooling");
  app.get("Status", "No sustained rise above the baseline (+1.5°C).");
  app.get("Image", "Daily CPU temperature");
}
