//! The live graph as large as the window, to be read from a distance.

use gpui::{
  AnyElement, App, Context, Div, Entity, FontWeight, IntoElement, ParentElement, Render,
  Role, Styled, Toggled, Window, div, prelude::*, px, transparent_black,
};
use gpui_component::{
  Disableable, Selectable, Sizable,
  button::{Button, ButtonVariants},
};
use serde::{Deserialize, Serialize};

use super::{
  live_graph::{LiveGraph, Shown},
  performance::gpu_choice,
};
use crate::{
  appearance::theme::Palette,
  monitoring::live::Live,
  saved::{
    settings::{GraphMargin, Load, Settings},
    view_state::ViewState,
  },
  text::{
    format,
    i18n::{Text, t},
  },
  ui::{
    icon::Icon,
    layout::{SCREEN_PADDING, content_width, is_compact},
    parts::{note, numeric, segmented},
  },
};

/// Height of the numbers, the height of what is beside them, and the width from
/// which the three of them fit in one row.
#[derive(Clone, Copy)]
struct Scale {
  number: f32,
  fact: f32,
  from: f32,
}

const SCALES: [Scale; 3] = [
  Scale {
    number: 44.,
    fact: 16.,
    from: 700.,
  },
  Scale {
    number: 36.,
    fact: 14.,
    from: 600.,
  },
  Scale {
    number: 24.,
    fact: 12.,
    from: 0.,
  },
];

impl Scale {
  fn of(width: f32) -> Self {
    let fitting = SCALES.into_iter().find(|scale| width >= scale.from);
    fitting.unwrap_or(SCALES[2])
  }
}

/// How often the power graph gets the height of the other.
const USAGE_SHARE: f32 = 2.5;
/// Around the graphs in a window that has no room for the chosen margin.
const COMPACT_MARGIN: f32 = 8.;
/// What the margin leaves for the readings, the options and the graphs.
const LEAST_WIDTH: f32 = 440.;
const LEAST_HEIGHT: f32 = 360.;

/// The chosen margin, or as much of it as the room has.
fn fitting_margin(chosen: f32, width: f32, height: f32) -> f32 {
  let spare = (width - LEAST_WIDTH).min(height - LEAST_HEIGHT) / 2.;
  chosen.min(spare.max(COMPACT_MARGIN))
}

/// Whether the graph of the power draw is below the other. 1.x showed the current
/// watts otherwise, which are always beside the load here.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PowerMode {
  #[default]
  Current,
  Graph,
}

pub struct Monitor {
  live: Entity<Live>,
  usage: Entity<LiveGraph>,
  power: Entity<LiveGraph>,
}

impl Monitor {
  pub fn new(live: Entity<Live>, cx: &mut Context<Self>) -> Self {
    Self {
      usage: cx.new(|_| LiveGraph::in_monitor(live.clone(), Shown::Usage)),
      power: cx.new(|_| LiveGraph::in_monitor(live.clone(), Shown::Power)),
      live,
    }
  }

  /// The name of a line, its value now and what belongs to it.
  fn readout(&self, load: Load, scale: Scale, cx: &App) -> Option<AnyElement> {
    let live = self.live.read(cx);
    let latest = live.latest.as_ref()?;
    let values = Settings::get(cx).values();
    let palette = Palette::get(cx);
    let temperature = |celsius: Option<f32>| {
      Some(format::temperature(Some(celsius?), values.temperature_unit))
    };
    let watts = |watts: Option<f32>| Some(format::watts(Some(watts?)));
    let (usage, facts) = match load {
      Load::Cpu => (
        Some(latest.cpu_usage),
        [
          temperature(latest.cpu_temperature),
          watts(latest.power_draw.cpu_watts),
        ],
      ),
      Load::Memory => {
        let bytes = live.memory_bytes;
        let gigabytes = |bytes| format!("{:.1} GB", format::gibibytes(bytes));
        let used = bytes.map(|bytes| gigabytes(bytes.used));
        let total = bytes.map(|bytes| format!("/ {}", gigabytes(bytes.total)));
        (Some(latest.memory_usage), [used, total])
      }
      Load::Gpu => {
        let gpu = &live.gpu()?.latest;
        (
          gpu.gpu_usage,
          [
            temperature(gpu.gpu_temperature),
            watts(latest.power_draw.gpu_watts),
          ],
        )
      }
    };
    let is_shown = values.display_targets.contains(&load);
    let color = palette.load(load);
    let name = div()
      .flex()
      .items_center()
      .gap_1p5()
      .text_size(px(13.))
      .font_weight(FontWeight::SEMIBOLD)
      .text_color(palette.muted_foreground)
      .child(
        div()
          .flex_none()
          .w(px(14.))
          .h(px(4.))
          .rounded_full()
          .bg(if is_shown {
            color
          } else {
            palette.muted_foreground
          }),
      )
      .child(load.name());
    let number = numeric(format::percent(usage.map(f32::round)))
      // As wide as 100%, so that the readings beside it stay in place.
      .min_w(px(scale.number * 2.45))
      .text_size(px(scale.number))
      .line_height(px(scale.number * 1.1))
      .font_weight(FontWeight::BOLD);
    let facts = div()
      .flex()
      .flex_col()
      .justify_center()
      .text_size(px(scale.fact))
      .line_height(px(scale.fact * 1.25))
      .children(facts.into_iter().flatten().map(numeric));
    Some(
      div()
        .id(load.name())
        .role(Role::Button)
        .aria_label(load.name())
        .aria_toggled(if is_shown {
          Toggled::True
        } else {
          Toggled::False
        })
        .tab_index(0)
        .flex()
        .flex_col()
        .px_2()
        .py_1()
        .rounded(px(12.))
        .border_1()
        .border_color(transparent_black())
        .cursor_pointer()
        .hover(|style| style.bg(palette.muted))
        .focus_visible(|style| style.border_color(palette.foreground))
        .when(!is_shown, |readout| readout.opacity(0.5))
        .on_click(move |_, _, cx| {
          Settings::update(cx, |values| values.display_targets.toggle(load));
        })
        .child(name)
        .child(div().flex().gap_2().child(number).child(facts))
        .into_any_element(),
    )
  }

  fn controls(&self, shows_power: bool, cx: &App) -> Div {
    let live = self.live.read(cx);
    let values = Settings::get(cx).values();
    let graphs = segmented(
      "graphs",
      [Text::OneGraph, Text::SeparateGraphs].map(|text| t(cx, text).into()),
      usize::from(!values.line_graph_mix),
      |index, _, cx| {
        let is_mixed = *index == 0;
        Settings::update(cx, |values| values.line_graph_mix = is_mixed);
      },
    );
    let power = live.power.is_known().then(|| {
      Button::new("power")
        .outline()
        .icon(gpui_component::Icon::default().path(Icon::Lightning.path()))
        .label(t(cx, Text::PowerDraw))
        .selected(shows_power)
        .on_click(move |_, _, cx| {
          let mode = if shows_power {
            PowerMode::Current
          } else {
            PowerMode::Graph
          };
          ViewState::update(cx, |state| state.monitor_power = mode);
        })
    });
    div()
      .flex()
      .flex_wrap()
      .items_center()
      .gap_2()
      .children(
        live
          .gpus
          .get(1)
          .and_then(|_| Some(gpu_choice(&self.live, live.gpu()?, cx))),
      )
      .child(graphs)
      .children(power)
      .child(margin(values.graph_margin_px, cx))
  }
}

/// Changes the margin in steps.
fn margin(margin: GraphMargin, cx: &App) -> Div {
  let step = |id, icon: Icon, label, next: Option<GraphMargin>| {
    Button::new(id)
      .ghost()
      .small()
      .icon(gpui_component::Icon::default().path(icon.path()))
      .tooltip(t(cx, label))
      .accessibility_label(t(cx, label))
      .disabled(next.is_none())
      .on_click(move |_, _, cx| {
        if let Some(next) = next {
          Settings::update(cx, |values| values.graph_margin_px = next);
        }
      })
  };
  div()
    .flex()
    .items_center()
    .gap_1()
    .child(note(t(cx, Text::GraphMargin), cx))
    .child(step(
      "less-margin",
      Icon::Minus,
      Text::LessMargin,
      margin.smaller(),
    ))
    .child(
      numeric(format!("{} px", margin.pixels()))
        .min_w(px(46.))
        .text_center()
        .text_size(px(12.)),
    )
    .child(step(
      "more-margin",
      Icon::Plus,
      Text::MoreMargin,
      margin.larger(),
    ))
}

impl Render for Monitor {
  fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
    let is_small = is_compact(window);
    let live = self.live.read(cx);
    let shows_power =
      ViewState::get(cx).monitor_power == PowerMode::Graph && live.power.is_known();
    let is_silent = live.gpu().is_some_and(|gpu| !gpu.is_live());
    let chosen = Settings::get(cx).values().graph_margin_px.pixels() as f32;
    let room = content_width(window, cx) + 2. * SCREEN_PADDING;
    let margin = if is_small {
      chosen.min(COMPACT_MARGIN)
    } else {
      fitting_margin(chosen, room, window.viewport_size().height.as_f32())
    };
    let width = room - 2. * margin;
    let scale = Scale::of(if is_small { 0. } else { width });
    let readouts = Load::ALL
      .into_iter()
      .filter_map(|load| self.readout(load, scale, cx));
    let readouts = div()
      .id("readouts")
      .role(Role::Group)
      .aria_label(t(cx, Text::UsageGraph))
      .flex()
      .flex_wrap()
      .gap_x_4()
      .children(readouts);
    div()
      .flex()
      .flex_col()
      .size_full()
      .gap_2()
      .p(px(margin))
      .child(
        div()
          .flex()
          .flex_none()
          .flex_wrap()
          .items_center()
          .justify_between()
          .gap_x_4()
          .gap_y_2()
          .child(readouts)
          .when(!is_small, |bar| bar.child(self.controls(shows_power, cx))),
      )
      .children(is_silent.then(|| note(t(cx, Text::GpuStale), cx).flex_none()))
      .child(
        div()
          .flex_1()
          .flex_basis(px(0.))
          .min_h_0()
          .map(|mut usage| {
            usage.style().flex_grow = Some(USAGE_SHARE);
            usage
          })
          .child(self.usage.clone()),
      )
      .when(shows_power, |graphs| {
        graphs.child(div().flex_1().min_h_0().child(self.power.clone()))
      })
  }
}

#[cfg(test)]
mod tests {
  use super::{Scale, fitting_margin};

  #[test]
  fn the_numbers_shrink_so_that_they_stay_in_one_row() {
    let sizes = [1_200., 632., 400., -10.].map(|width| Scale::of(width).number);
    assert_eq!(sizes, [44., 36., 24., 24.]);
  }

  /// A margin can be chosen in a large window that is made smaller later.
  #[test]
  fn the_margin_leaves_room_for_the_graphs() {
    let margins = |chosen| {
      [(1_300., 900.), (1_300., 420.), (640., 900.), (400., 300.)]
        .map(|(width, height)| fitting_margin(chosen, width, height))
    };
    assert_eq!(margins(200.), [200., 30., 100., 8.]);
    assert_eq!(margins(0.), [0.; 4]);
  }
}
