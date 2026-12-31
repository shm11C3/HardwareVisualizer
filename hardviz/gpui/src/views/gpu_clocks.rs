//! The clocks of the chosen GPU over the last minute.

use gpui::{
  App, Context, Div, Entity, Hsla, IntoElement, ParentElement, Render, Role,
  SharedString, Styled, Window, div, prelude::*, px,
};
use hardviz_core::models::SensorSupport;

use super::performance::{seconds, span};
use crate::{
  appearance::theme::{Palette, color, metric},
  monitoring::{
    live::{KEPT, Live, Ring},
    panels::Panel,
  },
  saved::settings::{Load, Settings},
  text::{
    format,
    i18n::{Text, message, t},
  },
  ui::{
    chart::{Axis, Chart, ChartEvent, Series},
    label::label,
    layout::columns,
    panel::panel_heading,
    parts::{card, note, numeric},
  },
};

/// Narrowest graph.
const GRAPH_WIDTH: f32 = 250.;
const GRAPH_HEIGHT: f32 = 130.;
/// The top of an axis is the next multiple of this, so that it does not move with
/// every sample and a steady clock is not drawn on the edge.
const AXIS_STEP: f32 = 500.;

pub struct GpuClocks {
  live: Entity<Live>,
  width: f32,
  /// The second under the pointer, which both graphs then show.
  hover: Option<usize>,
}

impl GpuClocks {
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

  /// Each clock has a graph of its own. The memory clock can be several times the
  /// core clock, and one scale for both would flatten the lower one.
  fn graph(
    &self,
    (name, hue, ring): (Text, Hsla, &Ring),
    hover: Option<usize>,
    cx: &Context<Self>,
  ) -> Div {
    let points = ring.points();
    let value = hover.map_or(ring.latest(), |index| points[index]);
    let highest = points.iter().flatten().copied().fold(0., f32::max);
    let axis = Axis::from_zero(axis_top(highest), |megahertz| format!("{megahertz:.0}"));
    let this = cx.weak_entity();
    let is_filled = Settings::get(cx).values().line_graph_fill;
    let line = Series::line(hue, points).filled(is_filled);
    let chart = Chart::new(vec![line], axis)
      .span(span(self.live.read(cx), cx))
      .fixed_times(seconds(cx))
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
      .gap_2()
      .min_w_0()
      .child(
        div()
          .flex()
          .items_center()
          .gap_1p5()
          .text_size(px(12.))
          .child(
            div()
              .flex_none()
              .w(px(10.))
              .h(px(3.))
              .rounded_full()
              .bg(hue),
          )
          .child(label(t(cx, name)))
          .child(numeric(format::megahertz(value))),
      )
      .child(
        div()
          .id(("clock", name as usize))
          .role(Role::Image)
          .aria_label(t(cx, name))
          .flex_1()
          .min_h(px(GRAPH_HEIGHT))
          .child(chart),
      )
  }
}

fn axis_top(highest: f32) -> f32 {
  ((highest / AXIS_STEP).floor() + 1.) * AXIS_STEP
}

/// The adapter by name, with its number when there are more of the same.
fn adapter_name(live: &Live, cx: &App) -> Option<Div> {
  let gpu = live.gpu()?;
  let id = &gpu.latest.gpu_id;
  let index = live.gpus.iter().position(|gpu| gpu.latest.gpu_id == *id)?;
  let name = format::short_gpu_name(&gpu.latest.gpu_name);
  let name = match live.gpu_number(index) {
    Some(number) => format!("{name} #{number}"),
    None => name.to_owned(),
  };
  Some(note(name, cx).truncate())
}

impl Render for GpuClocks {
  fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
    // Windows does not report the pointer leaving the window as a move.
    let hover = self.hover.filter(|_| window.is_window_hovered());
    let live = self.live.read(cx);
    // The app may still say nothing about support after the first sample, so a
    // clock is shown because it was read, not because it should be there.
    let graphs: Vec<_> = live
      .gpu()
      .into_iter()
      .flat_map(|gpu| {
        [
          (
            Text::CoreClockGraph,
            Palette::get(cx).load(Load::Gpu),
            &gpu.core_clock,
          ),
          (
            Text::MemoryClockGraph,
            color(metric::GPU_MEMORY),
            &gpu.memory_clock,
          ),
        ]
      })
      .filter(|(.., ring)| ring.has_reading())
      .map(|clock| self.graph(clock, hover, cx))
      .collect();
    let body = if graphs.is_empty() {
      let support = live.gpu().map(|gpu| gpu.latest.gpu_clocks.support);
      let reason = if support == Some(SensorSupport::Unsupported) {
        Text::ClocksUnsupported
      } else {
        Text::ClocksNotReported
      };
      note(t(cx, reason), cx).mt_2()
    } else {
      let moment = hover.map_or_else(
        || SharedString::from(t(cx, Text::LastMinute)),
        |index| message::seconds_ago(cx, KEPT - 1 - index).into(),
      );
      let columns = columns(self.width, GRAPH_WIDTH).min(graphs.len() as u16);
      div()
        .flex()
        .flex_col()
        .flex_1()
        .mt_3()
        .child(
          div()
            .grid()
            .grid_cols(columns)
            .flex_1()
            .gap_x_6()
            .gap_y_3()
            .children(graphs),
        )
        .child(note(moment, cx).text_right())
    };
    card(cx)
      .flex_grow_1()
      .child(
        div()
          .flex()
          .items_center()
          .justify_between()
          .gap_4()
          .child(panel_heading(Panel::GpuClocks, cx).flex_none())
          .children(
            adapter_name(live, cx)
              .map(|name| name.min_w_0().text_color(Palette::get(cx).muted_foreground)),
          ),
      )
      .child(
        div()
          .id("gpu-clocks")
          .role(Role::Group)
          .aria_label(t(cx, Text::GpuClocks))
          .flex()
          .flex_col()
          .flex_1()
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

#[cfg(test)]
mod tests {
  use super::axis_top;

  #[test]
  fn the_scale_moves_in_steps_and_leaves_room_above_the_line() {
    let tops = [0., 499., 500., 14_000.].map(axis_top);
    assert_eq!(tops, [500., 500., 1_000., 14_500.]);
  }
}
