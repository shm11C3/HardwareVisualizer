//! A slider with its value beside it.

use gpui::{
  App, AppContext, Entity, IntoElement, ParentElement, Styled, Window, div, px,
};
use gpui_component::slider::{Slider, SliderState, SliderValue};

use crate::{
  text::i18n::{Text, t},
  ui::parts::numeric,
};

pub fn state(least: u8, value: u8, cx: &mut App) -> Entity<SliderState> {
  cx.new(|_| {
    SliderState::new()
      .min(f32::from(least))
      .max(100.)
      .step(1.)
      .default_value(f32::from(value.clamp(least, 100)))
  })
}

/// Moves it back after a value that was not saved.
pub fn follow(state: &Entity<SliderState>, saved: u8, window: &mut Window, cx: &mut App) {
  if percent(state.read(cx).value()) != saved {
    state.update(cx, |state, cx| {
      state.set_value(f32::from(saved), window, cx);
    });
  }
}

pub fn percent(value: SliderValue) -> u8 {
  value.end().clamp(0., 100.).round() as u8
}

pub fn view(
  state: &Entity<SliderState>,
  label: Text,
  cx: &App,
) -> impl IntoElement + use<> {
  let value = percent(state.read(cx).value());
  div()
    .flex()
    .items_center()
    .gap_3()
    .child(
      div()
        .w(px(200.))
        .child(Slider::new(state).accessibility_label(t(cx, label))),
    )
    .child(
      numeric(format!("{value}%"))
        .w(px(44.))
        .text_size(px(14.))
        .text_right(),
    )
}
