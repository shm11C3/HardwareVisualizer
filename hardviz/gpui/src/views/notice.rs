//! What the window shows when the app cannot start.

use gpui::{Context, IntoElement, ParentElement, Render, Styled, Window, div, px};

use crate::theme::Palette;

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
