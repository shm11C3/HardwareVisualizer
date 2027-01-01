//! Whether the window lets through what is behind it, how much, and how blurred.

use gpui::{Context, Entity, IntoElement, ParentElement, Render, Styled, Window, div};
use gpui_component::{
  slider::{SliderEvent, SliderState},
  switch::Switch,
};

use super::{percent, percent_slider, row};
use crate::{
  appearance::transparency::{self, Blur, LEAST_OPACITY, WindowOpacity},
  saved::settings::Settings,
  text::i18n::{Text, t},
  ui::parts::segmented,
};

pub struct TransparencySettings {
  opacity: Entity<SliderState>,
}

impl TransparencySettings {
  pub fn new(cx: &mut Context<Self>) -> Self {
    // The window can close while the slider is held.
    transparency::preview(None, cx);
    let saved = Settings::get(cx).values().window_opacity.0;
    let opacity = percent_slider::state(LEAST_OPACITY, saved, cx);
    cx.subscribe(&opacity, |_, _, event: &SliderEvent, cx| match event {
      SliderEvent::Change(value) => transparency::preview(Some(percent(*value)), cx),
      SliderEvent::Release(value) => {
        let opacity = WindowOpacity(percent(*value));
        Settings::update(cx, |values| values.window_opacity = opacity);
        transparency::preview(None, cx);
      }
    })
    .detach();
    Self { opacity }
  }
}

impl Render for TransparencySettings {
  fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
    let saved = Settings::get(cx).values().window_opacity.0;
    if !transparency::is_previewing(cx) {
      let saved = saved.clamp(LEAST_OPACITY, 100);
      percent_slider::follow(&self.opacity, saved, window, cx);
    }
    let values = Settings::get(cx).values();
    let is_on = values.transparent_ui;
    let blur = Blur::from(values.glass_blur);
    let switch = Switch::new("transparent-ui")
      .checked(is_on)
      .accessibility_label(t(cx, Text::TransparentUi))
      .on_click(|is_on, _, cx| {
        let is_on = *is_on;
        Settings::update(cx, |values| values.transparent_ui = is_on);
        // The slider that goes away can still be held.
        transparency::preview(None, cx);
      });
    let details = is_on.then(|| {
      let opacity = percent_slider::view(&self.opacity, Text::WindowOpacity, cx);
      let selected = Blur::ALL.iter().position(|choice| *choice == blur);
      let blur = segmented(
        "blur",
        Blur::ALL.iter().map(|blur| t(cx, blur.label()).into()),
        selected.unwrap_or_default(),
        |index, _, cx| {
          if let Some(blur) = Blur::ALL.get(*index) {
            Settings::update(cx, |values| values.glass_blur = (*blur).into());
          }
        },
      );
      let hint = cfg!(target_os = "linux").then_some(Text::BackdropBlurHint);
      div()
        .pl_6()
        .child(row(Text::WindowOpacity, None, opacity, cx))
        .child(row(Text::BackdropBlur, hint, blur, cx))
    });
    div()
      .child(row(
        Text::TransparentUi,
        Some(Text::TransparentUiHint),
        switch,
        cx,
      ))
      .children(details)
  }
}
