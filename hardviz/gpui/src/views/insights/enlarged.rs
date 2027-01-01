//! One chart of the history in a dialog nearly as large as the window.

use gpui::{
  App, Context, Entity, IntoElement, ParentElement, Render, Styled, Subscription, Window,
  div, prelude::*, px,
};
use gpui_component::WindowExt;

use super::{Passing, history::HistoryView};
use crate::text::i18n::{Text, t};

/// The dialog is not wider than this on a very large monitor.
const WIDEST: f32 = 1600.;
/// Kept free beside the dialog.
const BESIDE: f32 = 64.;
/// Kept free above and below the content, for the title and the page around it.
const AROUND: f32 = 136.;

pub fn open(
  history: Entity<HistoryView>,
  chart: &'static str,
  title: Text,
  window: &mut Window,
  cx: &mut App,
) {
  let closed = history.downgrade();
  let content = cx.new(|cx| EnlargedChart {
    chart,
    _changed: cx.observe(&history, |_, _, cx| cx.notify()),
    history,
  });
  let dialog = window.open_dialog(cx, move |dialog, window, cx| {
    let closed = closed.clone();
    dialog
      .title(t(cx, title))
      .w((window.viewport_size().width - px(BESIDE)).min(px(WIDEST)))
      .centered()
      .on_close(move |_, _, cx| {
        let _ = closed.update(cx, |history, cx| history.forget_pointer(cx));
      })
      .child(content.clone())
  });
  cx.set_global(Passing(window.window_handle().window_id(), dialog));
}

struct EnlargedChart {
  history: Entity<HistoryView>,
  chart: &'static str,
  _changed: Subscription,
}

impl Render for EnlargedChart {
  fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
    let height = window.viewport_size().height - px(AROUND);
    let parts = self.history.update(cx, |history, cx| {
      history.enlarged_parts(self.chart, window, cx)
    });
    div()
      .flex()
      .flex_col()
      .flex_none()
      .gap_3()
      .h(height.max(px(0.)))
      .children(parts)
  }
}
