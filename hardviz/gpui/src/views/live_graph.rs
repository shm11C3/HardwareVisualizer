//! A card with a graph of the last minute and the values beside it.

use gpui::{
  App, Context, Entity, Hsla, IntoElement, ParentElement, Render, Role, Styled, Toggled,
  Window, div, prelude::*, px, transparent_black,
};

use super::panel_editor::{HEADER, panel_controls};
use crate::{
  appearance::theme::{Palette, color, metric},
  monitoring::{live::Live, panels::Panel},
  saved::settings::{Load, PowerPart, Settings, Values},
  text::{
    format,
    i18n::{Text, message, t},
  },
  ui::{
    chart::{Axis, Chart, ChartEvent, Series},
    parts::{card, heading, note, numeric},
  },
};

use super::performance::{seconds, span};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Shown {
  Usage,
  Power,
}

#[derive(Clone, Copy)]
enum Kind {
  Load(Load),
  Power(PowerPart),
}

struct Line {
  kind: Kind,
  name: &'static str,
  color: Hsla,
  points: Vec<Option<f32>>,
}

impl Kind {
  fn is_shown(self, values: &Values) -> bool {
    match self {
      Self::Load(load) => values.display_targets.contains(&load),
      Self::Power(part) => values.power_display_targets.contains(&part),
    }
  }

  fn toggle(self, values: &mut Values) {
    match self {
      Self::Load(load) => values.display_targets.toggle(load),
      Self::Power(part) => values.power_display_targets.toggle(part),
    }
  }
}

pub struct LiveGraph {
  live: Entity<Live>,
  shown: Shown,
  /// Monitor has the values and names of the usage above the graph.
  is_in_monitor: bool,
  hover: Option<usize>,
}

impl LiveGraph {
  pub fn new(live: Entity<Live>, shown: Shown) -> Self {
    Self {
      live,
      shown,
      is_in_monitor: false,
      hover: None,
    }
  }

  pub fn in_monitor(live: Entity<Live>, shown: Shown) -> Self {
    Self {
      is_in_monitor: true,
      ..Self::new(live, shown)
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
        kind: Kind::Load(load),
        name: load.name(),
        color: palette.load(load),
        points: ring.points(),
      })
      .collect(),
      Shown::Power => [
        (PowerPart::Cpu, &live.power.cpu),
        (PowerPart::Gpu, &live.power.gpu),
        (PowerPart::Ane, &live.power.ane),
        (PowerPart::Package, &live.power.package),
      ]
      .into_iter()
      .filter_map(|(part, ring)| {
        let (name, color) = match part {
          PowerPart::Cpu => (Text::CpuPower, palette.load(Load::Cpu)),
          PowerPart::Gpu => (Text::GpuPower, palette.load(Load::Gpu)),
          PowerPart::Ane => (Text::AnePower, color(metric::ANE)),
          PowerPart::Package => (Text::PackagePower, color(metric::PACKAGE)),
        };
        Some(Line {
          kind: Kind::Power(part),
          name: t(cx, name),
          color,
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
    // Without a line there is no reading at the pointer.
    let values = Settings::get(cx).values();
    let hover = hover.filter(|_| lines.iter().any(|line| line.kind.is_shown(values)));
    let (panel, id, value_width) = match self.shown {
      Shown::Usage => (Panel::Usage, "usage-graph", 36.),
      Shown::Power => (Panel::Power, "power-graph", 52.),
    };

    let palette = Palette::get(cx);
    let has_legend = !self.is_in_monitor || self.shown != Shown::Usage;
    // The legend doubles as the readout, so the numbers never cover the lines.
    let legend =
      div()
        .flex()
        .flex_wrap()
        .gap_x_1()
        .children(lines.iter().enumerate().map(|(index, line)| {
          let value = hover.map_or(line.points.last(), |index| line.points.get(index));
          let kind = line.kind;
          let is_shown = kind.is_shown(values);
          div()
            .id(("line", index))
            .role(Role::Button)
            .aria_label(line.name)
            .aria_toggled(if is_shown {
              Toggled::True
            } else {
              Toggled::False
            })
            .tab_index(0)
            .flex()
            .items_center()
            .gap_1p5()
            .px_1p5()
            .py_0p5()
            .rounded(px(8.))
            .border_1()
            .border_color(transparent_black())
            .text_size(px(12.))
            .cursor_pointer()
            .hover(|style| style.bg(palette.muted))
            .focus_visible(|style| style.border_color(palette.foreground))
            .when(!is_shown, |line| line.opacity(0.5))
            .on_click(move |_, _, cx| {
              Settings::update(cx, |values| kind.toggle(values));
            })
            .child(div().flex_none().w(px(10.)).h(px(3.)).rounded_full().bg(
              if is_shown {
                line.color
              } else {
                palette.muted_foreground
              },
            ))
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
        let ago = message::seconds_ago(cx, newest.saturating_sub(index));
        if has_legend {
          ago
        } else {
          let values = lines.iter().filter(|line| line.kind.is_shown(values));
          let values = values.map(|line| {
            let value = line.points.get(index).copied().flatten();
            format!("{} {}", line.name, self.value(value))
          });
          std::iter::once(ago)
            .chain(values)
            .collect::<Vec<_>>()
            .join(" · ")
        }
      }
      None => t(cx, Text::LastMinute).to_owned(),
    };
    let is_filled = values.line_graph_fill;
    let is_split = self.shown == Shown::Usage && !values.line_graph_mix;
    let shown: Vec<_> = lines
      .into_iter()
      .filter(|line| line.kind.is_shown(values))
      .collect();
    let axis = self.axis(&shown);
    let mut series: Vec<_> = shown
      .into_iter()
      .map(|line| vec![Series::line(line.color, line.points).filled(is_filled)])
      .collect();
    if !is_split || series.is_empty() {
      series = vec![series.into_iter().flatten().collect()];
    }
    let times = seconds(cx);
    let span = span(self.live.read(cx), cx);
    let this = cx.weak_entity();
    let charts = series.into_iter().map(|series| {
      let this = this.clone();
      let chart = Chart::new(series, axis.clone())
        .span(span)
        .fixed_times(times.clone())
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
      div().flex_1().min_h_0().child(chart)
    });

    let title = heading(panel.symbol(), panel.hue(cx), t(cx, panel.title()), cx);
    let controls = (!self.is_in_monitor)
      .then(|| panel_controls(panel, cx))
      .flatten();
    card(cx)
      .size_full()
      .when(has_legend, |card| {
        card.child(
          div()
            .flex()
            .gap_2()
            .mb_3()
            .child(
              div()
                .flex()
                .flex_1()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap_x_4()
                .child(title.h(px(HEADER)))
                .child(legend),
            )
            .children(controls),
        )
      })
      .child(
        div()
          .id(id)
          .role(Role::Image)
          .aria_label(t(cx, panel.title()))
          .flex()
          .flex_col()
          .gap_2()
          .flex_1()
          .min_h_0()
          .on_hover(cx.listener(|this, inside: &bool, _, cx| {
            if !inside {
              this.hover = None;
              cx.notify();
            }
          }))
          .children(charts),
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
    monitoring::live::tests::{gpu, snapshot},
    saved::settings::Settings,
    text::i18n::Language,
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
