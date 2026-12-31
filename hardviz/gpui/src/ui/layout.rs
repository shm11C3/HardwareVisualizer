//! How much room a screen has. Every width decision goes through here, so the
//! menu is accounted for once.

use gpui::{App, Pixels, Window, px};

use crate::{
  appearance::burn_in,
  saved::{settings::Settings, view_state::ViewState},
};

const MENU_CLOSED: f32 = 64.;
const MENU_OPEN: f32 = 232.;
/// Below this window width the menu shows only its icons.
const MENU_MAY_OPEN: f32 = 960.;
/// Left and right of a screen.
pub const SCREEN_PADDING: f32 = 32.;

/// Below either of these the live screen shows only the readings.
const COMPACT_WIDTH: f32 = 480.;
const COMPACT_HEIGHT: f32 = 420.;
/// A window this narrow has room for the cards only one above the other, which
/// is worth it only when it is tall: half a screen, not a strip in a corner.
const NARROW: f32 = 760.;
const NARROW_HEIGHT: f32 = 500.;

pub fn is_compact(window: &Window) -> bool {
  let size = window.viewport_size();
  fits_only_readings(size.width.as_f32(), size.height.as_f32())
}

fn fits_only_readings(width: f32, height: f32) -> bool {
  width < COMPACT_WIDTH
    || height < COMPACT_HEIGHT
    || (width < NARROW && height < NARROW_HEIGHT)
}

/// Whether three cards fit side by side.
pub fn is_narrow(window: &Window) -> bool {
  window.viewport_size().width < px(NARROW)
}

pub fn menu_may_open(window: &Window) -> bool {
  window.viewport_size().width >= px(MENU_MAY_OPEN)
}

pub fn is_menu_open(window: &Window, cx: &App) -> bool {
  menu_may_open(window) && ViewState::get(cx).menu_open
}

/// In full screen the menu is there only while it is open. A screen too narrow for
/// the open menu keeps the icons, because nothing else leads to the other screens.
pub fn is_menu_hidden(window: &Window, cx: &App) -> bool {
  window.is_fullscreen() && menu_may_open(window) && !is_menu_open(window, cx)
}

pub fn menu_width(window: &Window, cx: &App) -> Pixels {
  px(if is_menu_hidden(window, cx) {
    0.
  } else if is_menu_open(window, cx) {
    MENU_OPEN
  } else {
    MENU_CLOSED
  })
}

/// Width between the paddings of a screen.
pub fn content_width(window: &Window, cx: &App) -> f32 {
  let window_size = window.viewport_size();
  let margin = burn_in::margin(Settings::get(cx).values(), window_size);
  window_size.width.as_f32()
    - 2. * margin
    - menu_width(window, cx).as_f32()
    - 2. * SCREEN_PADDING
}

/// How many equal columns of at least `minimum` fit.
pub fn columns(content_width: f32, minimum: f32) -> u16 {
  (content_width / minimum).max(1.) as u16
}

#[cfg(test)]
mod tests {
  use gpui::{TestAppContext, size};

  use super::*;

  #[gpui::test]
  fn a_window_changes_its_layout_at_its_limits(cx: &mut TestAppContext) {
    let window = cx.add_empty_window();
    let mut at = |width| {
      window.simulate_resize(size(px(width), px(900.)));
      window.update(|window, _| (is_narrow(window), menu_may_open(window)))
    };
    assert_eq!(at(NARROW - 1.), (true, false));
    assert_eq!(at(NARROW), (false, false));
    assert_eq!(at(MENU_MAY_OPEN - 1.), (false, false));
    assert_eq!(at(MENU_MAY_OPEN), (false, true));
  }

  #[test]
  fn only_a_small_window_drops_to_the_readings() {
    // Half of a 1920x1080 screen at 150%, and of a 1366x768 one.
    assert!(!fits_only_readings(640., 690.));
    assert!(!fits_only_readings(683., 720.));
    assert!(!fits_only_readings(1_320., 900.));
    // A strip and a corner.
    assert!(fits_only_readings(700., 300.));
    assert!(fits_only_readings(1_320., 300.));
    assert!(fits_only_readings(400., 900.));
    // The sizes themselves are still large enough.
    assert!(!fits_only_readings(COMPACT_WIDTH, NARROW_HEIGHT));
    assert!(!fits_only_readings(NARROW, COMPACT_HEIGHT));
  }

  #[test]
  fn there_is_always_at_least_one_column() {
    assert_eq!(columns(1_000., 400.), 2);
    assert_eq!(columns(400., 400.), 1);
    assert_eq!(columns(10., 400.), 1);
  }
}
