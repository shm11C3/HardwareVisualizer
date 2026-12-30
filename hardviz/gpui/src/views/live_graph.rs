//! A card with a graph of the last minute and the values beside it.

use gpui::{
  App, Context, Entity, Hsla, IntoElement, ParentElement, Render, Role, Styled, Window,
  div, prelude::*, px,
};

use crate::{
  format,
  i18n::{Text, message, t},
  live::{Live, Slide, WINDOW},
  settings::{Load, Settings},
  theme::{Palette, color, metric},
  ui::{
    chart::{Axis, Chart, ChartEvent, Series},
    icon::Icon,
    parts::{card, heading, note, numeric},
  },
};

use super::performance::span;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Shown {
  Usage,
  Power,
}

struct Line {
  name: &'static str,
  color: Hsla,
  points: Vec<Option<f32>>,
}

pub struct LiveGraph {
  live: Entity<Live>,
  shown: Shown,
  hover: Option<usize>,
}

impl LiveGraph {
  pub fn new(live: Entity<Live>, shown: Shown) -> Self {
    Self {
      live,
      shown,
      hover: None,
    }
  }

  fn lines(&self, cx: &App) -> Vec<Line> {
    let live = self.live.read(cx);
    let palette = Palette::get(cx);
    match self.shown {
      Shown::Usage => [
        Some((Load::Cpu, &live.cpu)),
        Some((Load::Memory, &live.memory)),
        live.gpu().map(|gpu| (Load::Gpu, &gpu.usage)),
      ]
      .into_iter()
      .flatten()
      .map(|(load, ring)| Line {
        name: load.name(),
        color: palette.load(load),
        points: ring.points(),
      })
      .collect(),
      Shown::Power => [
        (Text::CpuPower, palette.load(Load::Cpu), &live.power.cpu),
        (Text::GpuPower, palette.load(Load::Gpu), &live.power.gpu),
        (Text::AnePower, color(metric::ANE), &live.power.ane),
        (
          Text::PackagePower,
          color(metric::PACKAGE),
          &live.power.package,
        ),
      ]
      .into_iter()
      .filter_map(|(name, hue, ring)| {
        Some(Line {
          name: t(cx, name),
          color: hue,
          points: ring.as_ref()?.points(),
        })
      })
      .collect(),
    }
  }

  fn value(&self, value: Option<f32>) -> String {
    match self.shown {
      Shown::Usage => format::percent(value),
      Shown::Power => format::watts(value),
    }
  }

  fn axis(&self, lines: &[Line]) -> Axis {
    match self.shown {
      Shown::Usage => Axis::percent(),
      Shown::Power => {
        let highest = lines
          .iter()
          .flat_map(|line| line.points.iter().flatten())
          .fold(0., |highest: f32, watts| highest.max(*watts));
        Axis::from_zero(power_maximum(highest), |watts| format!("{watts:.0} W"))
      }
    }
  }
}

/// Moves in steps, so that the graph keeps its scale while the load is steady.
fn power_maximum(highest: f32) -> f32 {
  let step = if highest > 100. { 50. } else { 10. };
  ((highest / step).ceil() * step).max(10.)
}

impl Render for LiveGraph {
  fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
    // Windows does not report the pointer leaving the window as a move.
    let hover = self.hover.filter(|_| window.is_window_hovered());
    let lines = self.lines(cx);
    let axis = self.axis(&lines);
    let (icon, hue, title, id, value_width) = match self.shown {
      Shown::Usage => (
        Icon::ChartLine,
        Palette::get(cx).load(Load::Cpu),
        Text::UsageGraph,
        "usage-graph",
        36.,
      ),
      Shown::Power => (
        Icon::Lightning,
        color(metric::PACKAGE),
        Text::PowerDraw,
        "power-graph",
        52.,
      ),
    };

    // The legend doubles as the readout, so the numbers never cover the lines.
    let legend = div()
      .flex()
      .flex_wrap()
      .gap_x_4()
      .children(lines.iter().map(|line| {
        let value = hover.map_or(line.points.last(), |index| line.points.get(index));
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
              .bg(line.color),
          )
          .child(line.name)
          .child(
            numeric(self.value(value.copied().flatten()))
              .w(px(value_width))
              .text_right(),
          )
      }));
    let moment = match hover {
      Some(index) => {
        let newest = lines.first().map_or(0, |line| line.points.len() - 1);
        message::seconds_ago(cx, newest.saturating_sub(index))
      }
      None => t(cx, Text::LastMinute).to_owned(),
    };
    let is_filled = Settings::get(cx).values().line_graph_fill;
    let series = lines
      .into_iter()
      .map(|line| Series::line(line.color, line.points).filled(is_filled))
      .collect();
    let edge = if cx.reduce_motion() { 0 } else { Slide::DELAY };
    let times = [60, 45, 30, 15, 0]
      .into_iter()
      .filter(|ago| (edge..edge + WINDOW).contains(ago))
      .map(|ago| {
        let fraction = 1. - (ago - edge) as f32 / (WINDOW - 1) as f32;
        (fraction, format!("{} s", -(ago as i32)).into())
      })
      .collect();
    let span = span(self.live.read(cx), cx);
    let this = cx.weak_entity();
    let chart = Chart::new(series, axis)
      .span(span)
      .fixed_times(times)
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

    card(cx)
      .size_full()
      .child(
        div()
          .flex()
          .flex_wrap()
          .items_center()
          .justify_between()
          .gap_x_4()
          .child(heading(icon, hue, t(cx, title), cx))
          .child(legend),
      )
      .child(
        div()
          .id(id)
          .role(Role::Image)
          .aria_label(t(cx, title))
          .flex_1()
          .min_h_0()
          .mt_3()
          .on_hover(cx.listener(|this, inside: &bool, _, cx| {
            if !inside {
              this.hover = None;
              cx.notify();
            }
          }))
          .child(chart),
      )
      .child(
        note(moment, cx)
          .text_color(Palette::get(cx).muted_foreground)
          .text_right(),
      )
  }
}

#[cfg(test)]
mod tests {
  use std::sync::Arc;

  use gpui::TestAppContext;
  use hardviz_core::event_bus::EventBus;

  use super::*;
  use crate::{
    i18n::Language,
    live::tests::{gpu, snapshot},
    settings::Settings,
    views::tests::launch,
  };

  /// A part that never reported would be a line that is always empty.
  #[gpui::test]
  fn each_part_with_a_reading_has_a_line(cx: &mut TestAppContext) {
    let bus = EventBus::new();
    launch(Settings::in_memory(), None, false, cx);
    let live = cx.new(|cx| Live::new(bus.subscribe(), cx));
    let lines = |shown, cx: &mut TestAppContext| {
      cx.update(|cx| {
        let graph = LiveGraph::new(live.clone(), shown);
        let lines = graph.lines(cx).into_iter();
        lines
          .map(|line| {
            let latest = graph.value(line.points.last().copied().flatten());
            format!("{} {latest}", line.name)
          })
          .collect::<Vec<_>>()
      })
    };
    assert_eq!(lines(Shown::Usage, cx), ["CPU —", "RAM —"]);
    assert_eq!(lines(Shown::Power, cx), Vec::<String>::new());

    let mut snapshot = Arc::unwrap_or_clone(snapshot(vec![gpu("a", Some(30.))]));
    snapshot.power_draw.cpu_watts = Some(41.25);
    snapshot.power_draw.package_watts = Some(60.);
    bus.publish(snapshot);
    cx.run_until_parked();
    assert_eq!(lines(Shown::Usage, cx), ["CPU 10%", "RAM 20%", "GPU 30%"]);
    let [cpu, package] =
      [Text::CpuPower, Text::PackagePower].map(|text| text.in_language(Language::En));
    let expected = [format!("{cpu} 41.2 W"), format!("{package} 60.0 W")];
    assert_eq!(lines(Shown::Power, cx), expected);
  }

  #[test]
  fn the_power_scale_moves_in_steps() {
    assert_eq!(power_maximum(0.), 10.);
    assert_eq!(power_maximum(10.), 10.);
    assert_eq!(power_maximum(61.), 70.);
    assert_eq!(power_maximum(100.), 100.);
    assert_eq!(power_maximum(101.), 150.);
  }
}
