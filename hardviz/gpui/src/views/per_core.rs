//! The load of every logical processor, now or over the last minute.

use gpui::{
  Context, Div, Entity, IntoElement, ParentElement, Render, Role, SharedString, Styled,
  Window, div, prelude::*, px,
};

use super::performance::{bar, span};
use crate::{
  appearance::theme::Palette,
  monitoring::{
    live::{KEPT, Live},
    panels::Panel,
  },
  saved::{
    settings::{Load, Settings},
    view_state::ViewState,
  },
  text::{
    format,
    i18n::{Text, message, t},
  },
  ui::{
    chart::{Axis, Chart, ChartEvent, Series},
    layout::columns,
    panel::panel_heading,
    parts::{card, note, numeric, segmented},
  },
};

const CORE_WIDTH: f32 = 180.;
const GRAPH_HEIGHT: f32 = 44.;

pub struct PerCore {
  live: Entity<Live>,
  width: f32,
  /// The second under the pointer, which every graph then shows.
  hover: Option<usize>,
}

impl PerCore {
  pub fn new(live: Entity<Live>) -> Self {
    Self {
      live,
      width: 0.,
      hover: None,
    }
  }

  pub fn set_width(&mut self, width: f32) {
    self.width = width;
  }

  fn bars(&self, cx: &Context<Self>) -> Div {
    let hue = Palette::get(cx).load(Load::Cpu);
    let muted = Palette::get(cx).muted_foreground;
    let live = self.live.read(cx);
    self
      .grid(6.)
      .children(live.cores.iter().enumerate().map(|(index, core)| {
        let usage = core.latest();
        div()
          .flex()
          .items_center()
          .gap_2()
          .text_size(px(12.))
          .child(numeric(format!("P{index}")).w(px(28.)).text_color(muted))
          .child(bar(usage.unwrap_or_default(), 6., hue, cx))
          .child(numeric(percent(usage)).w(px(36.)).text_right())
      }))
  }

  fn graphs(&self, hover: Option<usize>, cx: &Context<Self>) -> Div {
    let hue = Palette::get(cx).load(Load::Cpu);
    let muted = Palette::get(cx).muted_foreground;
    let live = self.live.read(cx);
    let span = span(live, cx);
    let is_filled = Settings::get(cx).values().line_graph_fill;
    self
      .grid(12.)
      .children(live.cores.iter().enumerate().map(|(index, core)| {
        let points = core.points();
        let value = hover.map_or(core.latest(), |index| points[index]);
        let this = cx.weak_entity();
        let graph = Chart::new(
          vec![Series::line(hue, points).filled(is_filled)],
          Axis::percent(),
        )
        .plain()
        .span(span)
        .hover(hover)
        .on_event(move |event, _, cx| {
          let ChartEvent::Hover(index) = event else {
            return;
          };
          let _ = this.update(cx, |this, cx| {
            if this.hover != Some(index) {
              this.hover = Some(index);
              cx.notify();
            }
          });
        });
        div()
          .flex()
          .flex_col()
          .gap_1()
          .text_size(px(12.))
          .child(
            div()
              .flex()
              .justify_between()
              .child(numeric(format!("P{index}")).text_color(muted))
              .child(numeric(percent(value))),
          )
          .child(div().h(px(GRAPH_HEIGHT)).child(graph))
      }))
  }

  fn grid(&self, row_gap: f32) -> Div {
    div()
      .grid()
      .grid_cols(columns(self.width, CORE_WIDTH))
      .gap_x_6()
      .gap_y(px(row_gap))
      .mt_2()
  }
}

/// Whole numbers, because many of them change every second.
fn percent(usage: Option<f32>) -> String {
  format::percent(usage.map(f32::round))
}

impl Render for PerCore {
  fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
    let shows_graphs = ViewState::get(cx).core_graphs;
    // Windows does not report the pointer leaving the window as a move.
    let hover = self.hover.filter(|_| window.is_window_hovered());
    let body = if self.live.read(cx).cores.is_empty() {
      note(t(cx, Text::PerCoreUnavailable), cx).mt_2()
    } else if shows_graphs {
      let moment = hover.map_or_else(
        || SharedString::from(t(cx, Text::LastMinute)),
        |index| message::seconds_ago(cx, KEPT - 1 - index).into(),
      );
      self
        .graphs(hover, cx)
        .child(note(moment, cx).col_span_full().text_right())
    } else {
      self.bars(cx)
    };
    let choice = segmented(
      "per-core-view",
      [t(cx, Text::Bars).into(), t(cx, Text::Graphs).into()],
      usize::from(shows_graphs),
      |index, _, cx| {
        let graphs = *index == 1;
        ViewState::update(cx, |state| state.core_graphs = graphs);
      },
    );
    card(cx)
      .flex_grow_1()
      .child(
        div()
          .flex()
          .items_center()
          .justify_between()
          .gap_2()
          .child(panel_heading(Panel::Cores, cx))
          .child(choice),
      )
      .child(
        div()
          .id("per-core")
          .role(Role::Group)
          .aria_label(t(cx, Text::PerCoreUsage))
          .on_hover(cx.listener(|this, inside: &bool, _, cx| {
            if !inside {
              this.hover = None;
              cx.notify();
            }
          }))
          .child(body),
      )
  }
}
