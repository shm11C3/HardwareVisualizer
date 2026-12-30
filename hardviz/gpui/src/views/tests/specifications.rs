use std::time::Duration;

use gpui::TestAppContext;

use super::*;

#[gpui::test]
fn the_specs_are_copied_and_the_button_says_so_for_a_moment(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  app.press("secondary-2");
  app.activate("Button", "Copy specs");
  let copied = app
    .window
    .read_from_clipboard()
    .and_then(|item| item.text());
  let copied = copied.unwrap();
  for fact in [
    "AMD Ryzen 7 9700X",
    "NVIDIA GeForce RTX 5070",
    "32.0 GB",
    "2.5 Gb/s",
  ] {
    assert!(copied.contains(fact), "no {fact} in:\n{copied}");
  }
  app.get("Button", "Copied");
  app.window.executor().advance_clock(Duration::from_secs(3));
  app.settle();
  app.get("Button", "Copy specs");
}
