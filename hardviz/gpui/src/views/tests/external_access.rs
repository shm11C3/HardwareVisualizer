use gpui::TestAppContext;

use super::*;
use crate::{
  backend::{AccessStatus, LastQuery},
  tray,
};

fn opened(cx: &mut TestAppContext) -> Interface {
  let mut app = Interface::open(cx);
  app.press("secondary-,");
  app
}

fn is_on(app: &mut Interface) -> bool {
  let (saved, running) = app.window.update(|_, cx| {
    let saved = Settings::get(cx).values().external_access.is_on();
    (saved, Backend::get(cx).external_access().is_on())
  });
  assert_eq!(saved, running);
  assert_eq!(app.get("Switch", "External Access").is("toggled"), saved);
  saved
}

#[gpui::test]
fn nothing_is_on_until_the_user_has_agreed_once(cx: &mut TestAppContext) {
  let mut app = opened(cx);
  assert!(!is_on(&mut app));
  for key in ["enter", "escape"] {
    app.activate("Switch", "External Access");
    assert!(app.find("Button", "Turn on").is_some());
    app.press(key);
    assert_eq!(app.find("Button", "Turn on"), None);
    assert!(!is_on(&mut app));
  }

  app.activate("Switch", "External Access");
  app.activate("Button", "Turn on");
  assert!(is_on(&mut app));
  app.activate("Switch", "External Access");
  assert!(!is_on(&mut app));
  // The text is the same as before.
  app.activate("Switch", "External Access");
  assert_eq!(app.find("Button", "Turn on"), None);
  assert!(is_on(&mut app));
}

#[gpui::test]
fn a_window_that_closes_to_the_tray_takes_the_question_with_it(cx: &mut TestAppContext) {
  let mut app = opened(cx);
  app.window.update(|_, cx| cx.set_global(tray::OnDesktop));
  app.activate("Switch", "External Access");
  app.window.update(main_window::keep_running);
  app.settle();
  TestAppContext::update(&app.window, main_window::show);
  app.settle();
  app.follow();
  assert_eq!(app.find("Button", "Turn on"), None);
  assert!(!is_on(&mut app));
}

#[gpui::test]
fn settings_tells_who_asked_last_and_what_failed(cx: &mut TestAppContext) {
  let mut app = opened(cx);
  app.get("Label", "No query since the app started");
  let stage = |app: &mut Interface, status| {
    app.window.update(|_, cx| {
      Backend::get(cx).external_access().stage(status);
    });
    app.settle();
  };
  let asked = |client: Option<&str>| AccessStatus {
    has_failed: false,
    last_query: Some(LastQuery {
      at: crate::clock::now(),
      client: client.map(Into::into),
    }),
  };
  stage(&mut app, asked(Some("Some client")));
  let has = |app: &mut Interface, text: &str| {
    let labels = app.names("Label");
    assert!(
      labels.iter().any(|label| label.ends_with(text)),
      "{labels:?}"
    );
  };
  has(&mut app, "from Some client");
  stage(&mut app, asked(None));
  has(&mut app, "from a program that gave no name");

  app.activate("Switch", "External Access");
  app.activate("Button", "Turn on");
  let failed = AccessStatus {
    has_failed: true,
    last_query: None,
  };
  stage(&mut app, failed);
  app.get(
    "Status",
    "External Access could not start. Turn it off and on again.",
  );
}
