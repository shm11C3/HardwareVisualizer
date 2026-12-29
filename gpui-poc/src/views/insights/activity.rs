//! When apps kept the CPU or GPU busy.

use gpui::{Context, IntoElement, Render, Window};

use super::column;

pub struct ActivityView {}

impl ActivityView {
  pub fn new(_: &mut Context<Self>) -> Self {
    Self {}
  }

  pub fn set_visible(&mut self, _visible: bool, _: &mut Context<Self>) {}
}

impl Render for ActivityView {
  fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
    column(Vec::new())
  }
}
