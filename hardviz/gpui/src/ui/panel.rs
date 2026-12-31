//! What every panel of the live screen has in common.

use gpui::{
  App, Context, Div, ElementId, InteractiveElement, IntoElement, ParentElement, Render,
  SharedString, Stateful, Styled, Window, div, prelude::*, px,
};

use super::{
  icon::{Icon, icon},
  parts::heading,
};
use crate::{appearance::theme::Palette, monitoring::panels::Panel, text::i18n::t};

/// The heading of a panel, which the pointer moves the panel by. The Panels menu
/// does the same with the keyboard.
pub fn panel_heading(panel: Panel, cx: &App) -> Stateful<Div> {
  let title = t(cx, panel.title());
  let grip = icon(Icon::Grip, px(14.), Palette::get(cx).muted_foreground);
  div()
    .id(ElementId::from(("panel-heading", panel as usize)))
    .group("panel-heading")
    .flex()
    .items_center()
    .gap_1()
    .min_w_0()
    .cursor_grab()
    .child(heading(panel.symbol(), panel.hue(cx), title, cx))
    .child(
      div()
        .flex_none()
        .invisible()
        .group_hover("panel-heading", |grip| grip.visible())
        .child(grip),
    )
    .on_drag(panel, move |_, _, _, cx| cx.new(|_| Dragged(title.into())))
}

/// The name of what is under the pointer while it is dragged.
pub struct Dragged(pub SharedString);

impl Render for Dragged {
  fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
    let palette = Palette::get(cx);
    div()
      .flex()
      .items_center()
      .gap_2()
      .h(px(28.))
      .pl(px(6.))
      .pr_3()
      .rounded(px(8.))
      .bg(palette.accent)
      .text_color(palette.foreground)
      .text_size(px(14.))
      .shadow_md()
      .child(icon(Icon::Grip, px(16.), palette.muted_foreground))
      .child(self.0.clone())
  }
}
