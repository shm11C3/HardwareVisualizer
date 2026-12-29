//! What the window shows when the app cannot start.

use gpui::{
  Context, FontWeight, IntoElement, ParentElement, Render, Styled, Window, div, px,
};
use gpui_component::button::{Button, ButtonVariants};

use crate::{
  i18n::{Text, message, t},
  theme::Palette,
};

pub struct Notice(pub String);

impl Render for Notice {
  fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
    let palette = Palette::get(cx);
    div()
      .flex()
      .size_full()
      .items_center()
      .justify_center()
      .p_8()
      .bg(palette.background)
      .text_color(palette.foreground)
      .text_size(px(15.))
      .child(self.0.clone())
  }
}

/// The last 1.x version, the only kind that can still convert (ADR 0025).
/// Until that one is out, the newest that converts.
const CONVERTING_VERSION: &str = "1.14.0";

/// Leads to the version that converts the SQLite history of 1.x.
pub struct Unconverted;

impl Render for Unconverted {
  fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
    let palette = Palette::get(cx);
    div()
      .flex()
      .flex_col()
      .size_full()
      .items_start()
      .justify_center()
      .gap_4()
      .p_8()
      .bg(palette.background)
      .text_color(palette.foreground)
      .text_size(px(14.))
      .child(
        div()
          .text_size(px(18.))
          .font_weight(FontWeight::SEMIBOLD)
          .child(t(cx, Text::UnconvertedTitle)),
      )
      .child(message::unconverted_body(cx, CONVERTING_VERSION))
      .child(
        Button::new("download")
          .primary()
          .label(message::download_version(cx, CONVERTING_VERSION))
          .on_click(|_, _, cx| {
            cx.open_url(&format!(
              "https://github.com/shm11C3/HardwareVisualizer/releases/tag/v{CONVERTING_VERSION}"
            ));
          }),
      )
  }
}
