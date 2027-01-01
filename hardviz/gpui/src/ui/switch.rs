//! The switch, which looks as in 1.x: see `switch.background` in the theme.

use gpui::{App, ElementId, prelude::*, transparent_black};
use gpui_component::{ActiveTheme, Disableable, Sizable, switch::Switch};

use crate::{
  appearance::theme::Palette,
  text::i18n::{Text, t},
};

pub fn switch(id: impl Into<ElementId>, name: Text, is_on: bool, cx: &App) -> Switch {
  // The track of a light theme is near the color of the page.
  let edge = if is_on || cx.theme().is_dark() {
    transparent_black()
  } else {
    Palette::get(cx).muted_foreground.opacity(0.6)
  };
  Switch::new(id)
    .large()
    .rounded_full()
    .border_1()
    .border_color(edge)
    .accessibility_label(t(cx, name))
    .checked(is_on)
}

/// A switch that cannot be used is fainter as a whole. By itself it fades only its
/// track, which is hard to tell from one that is off.
pub fn locked(switch: Switch, is_locked: bool) -> Switch {
  switch
    .disabled(is_locked)
    .when(is_locked, |switch| switch.opacity(0.5))
}
