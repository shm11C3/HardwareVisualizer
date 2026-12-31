use std::{thread::sleep, time::Duration};

use gpui::TestAppContext;
use hardviz_product_analytics::settings::ProductAnalyticsConsent::{
  self, Declined, Granted, Undecided,
};

use super::*;
use crate::{notices::consent, window::main_window};

fn choice(app: &mut Interface) -> ProductAnalyticsConsent {
  app
    .window
    .update(|_, cx| Backend::get(cx).analytics().choice().consent)
}

/// Another thread saves the answer.
fn assert_becomes(app: &mut Interface, expected: ProductAnalyticsConsent) {
  for _ in 0..200 {
    if choice(app) == expected {
      return app.settle();
    }
    sleep(Duration::from_millis(10));
    app.settle();
  }
  panic!("the choice is {:?}, not {expected:?}", choice(app));
}

/// A demo keeps no choice, so it does not ask on its own.
fn asked(cx: &mut TestAppContext) -> Interface {
  let mut app = Interface::open(cx);
  assert_eq!(app.find("Button", "Share"), None);
  app.window.update(consent::ask);
  app.settle();
  app
}

#[gpui::test]
fn each_answer_is_kept_and_ends_the_question(cx: &mut TestAppContext) {
  for (answer, kept) in [("Share", Granted), ("Don't share", Declined)] {
    let mut app = asked(cx);
    assert_eq!(choice(&mut app), Undecided);
    app.activate("Button", answer);
    assert_becomes(&mut app, kept);
    assert_eq!(app.find("Button", "Share"), None);
  }
}

/// Nobody agrees by pressing a key to get rid of a question.
#[gpui::test]
fn only_the_button_agrees(cx: &mut TestAppContext) {
  let mut app = asked(cx);
  app.press("enter");
  assert!(app.find("Button", "Share").is_some());
  app.press("escape");
  assert_becomes(&mut app, Declined);
}

#[gpui::test]
fn quitting_without_an_answer_is_a_no(cx: &mut TestAppContext) {
  let mut app = asked(cx);
  let backend = app.window.update(|_, cx| Backend::get(cx));
  app.runtime.block_on(backend.analytics().stop());
  assert_eq!(choice(&mut app), Declined);
}

/// The window takes the dialog with it, but nobody has answered.
#[gpui::test]
fn the_question_comes_back_with_the_window(cx: &mut TestAppContext) {
  let mut app = asked(cx);
  app.window.update(main_window::keep_running);
  app.settle();
  assert!(!app.is_open());
  TestAppContext::update(&app.window, main_window::show);
  app.settle();
  let window = app.window.windows()[0];
  app.window = VisualTestContext::from_window(window, &app.window);
  app.window.simulate_accessibility_activation();
  app.settle();
  app.activate("Button", "Share");
  assert_becomes(&mut app, Granted);
}

/// The mini monitor has no room for it.
#[gpui::test]
fn the_question_waits_for_the_full_window(cx: &mut TestAppContext) {
  let mut app = asked(cx);
  app.window.update(|window, cx| {
    ViewState::update(cx, |state| state.set_mini(true));
    main_window::keep_running(window, cx);
  });
  app.settle();
  TestAppContext::update(&app.window, main_window::show);
  app.settle();
  app.follow();
  assert_eq!(app.find("Button", "Share"), None);
  app.activate("Button", "Back to the full window");
  app.follow();
  app.activate("Button", "Share");
  assert_becomes(&mut app, Granted);
}

#[gpui::test]
fn the_switch_in_settings_changes_the_choice(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  app.press("secondary-,");
  app.activate("Switch", "Product analytics");
  assert_becomes(&mut app, Granted);
  assert!(app.get("Switch", "Product analytics").is("toggled"));
  app.activate("Switch", "Product analytics");
  assert_becomes(&mut app, Declined);
  assert!(!app.get("Switch", "Product analytics").is("toggled"));
}
