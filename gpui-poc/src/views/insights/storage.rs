//! How drives wear and volumes fill up.

use gpui::{Context, IntoElement, Render, Window};

use super::column;

pub struct StorageView {}

impl StorageView {
  pub fn new(_: &mut Context<Self>) -> Self {
    Self {}
  }

  pub fn set_visible(&mut self, _visible: bool, _: &mut Context<Self>) {}
}

impl Render for StorageView {
  fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
    column(Vec::new())
  }
}
