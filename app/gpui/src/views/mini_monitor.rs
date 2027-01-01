//! The three readings alone, for a window kept beside other work. A window made
//! small shows them as well, and the mini monitor is a window of its own size and
//! place that shows nothing else at any size.

use gpui::{
  App, Div, Entity, FontWeight, IntoElement, ParentElement, Styled, Window, div,
  prelude::*, px,
};
use gpui_component::{
  Sizable,
  button::{Button, ButtonVariants},
};
use hardviz_core::models::MetricsSnapshot;

use super::performance::{bar, gpu_choice, span};
use crate::{
  appearance::theme::Palette,
  monitoring::live::Live,
  saved::settings::{Load, Settings},
  text::{
    format,
    i18n::{Text, t},
  },
  ui::{
    chart::Sparkline,
    icon::Icon,
    label::label,
    parts::{note, numeric},
  },
  window::main_window,
};

/// From this width the text is large enough to read from a distance.
const LARGE: f32 = 640.;

/// Widths and text sizes of a row.
struct Sizes {
  name: (f32, f32),
  usage: (f32, f32),
  temperature: (f32, f32),
}

const SMALL_SIZES: Sizes = Sizes {
  name: (36., 12.),
  usage: (52., 18.),
  temperature: (44., 12.),
};
const LARGE_SIZES: Sizes = Sizes {
  name: (64., 18.),
  usage: (96., 32.),
  temperature: (72., 18.),
};

pub fn open_button(cx: &App) -> impl IntoElement + use<> {
  let label = t(cx, Text::MiniMonitor);
  Button::new("mini-monitor")
    .outline()
    .icon(gpui_component::Icon::default().path(Icon::MiniMonitor.path()))
    .tooltip(label)
    .accessibility_label(label)
    .on_click(|_, window, cx| main_window::set_mini(true, window, cx))
}

fn leave_button(is_large: bool, cx: &App) -> impl IntoElement + use<> {
  let label = t(cx, Text::LeaveMiniMonitor);
  Button::new("leave-mini-monitor")
    .ghost()
    .when(!is_large, |button| button.small())
    .icon(gpui_component::Icon::default().path("icons/arrow-left.svg"))
    .tooltip(format!("{label} (Esc)"))
    .accessibility_label(label)
    .on_click(|_, window, cx| main_window::set_mini(false, window, cx))
}

pub fn readings(
  entity: &Entity<Live>,
  snapshot: &MetricsSnapshot,
  is_mini: bool,
  window: &Window,
  cx: &App,
) -> Div {
  let live = entity.read(cx);
  let palette = Palette::get(cx);
  let unit = Settings::get(cx).values().temperature_unit;
  let is_large = window.viewport_size().width >= px(LARGE);
  let sizes = if is_large { LARGE_SIZES } else { SMALL_SIZES };
  let gpu = live.gpu();
  let row = |load: Load| {
    let (name, usage, temperature, points) = match load {
      Load::Cpu => (
        "CPU",
        Some(snapshot.cpu_usage),
        snapshot.cpu_temperature,
        live.cpu.points(),
      ),
      Load::Memory => (
        "RAM",
        Some(snapshot.memory_usage),
        None,
        live.memory.points(),
      ),
      Load::Gpu => {
        let gpu = gpu?;
        let latest = &gpu.latest;
        let points = gpu.usage.points();
        ("GPU", latest.gpu_usage, latest.gpu_temperature, points)
      }
    };
    let temperature = temperature
      .map(|value| format::temperature(Some(value), unit))
      .unwrap_or_default();
    let row = div()
      .flex()
      .flex_1()
      .min_h_0()
      .items_center()
      .gap_3()
      .py_2()
      .when(load != Load::Cpu, |row| {
        row
          .border_t_1()
          .border_color(palette.muted_foreground.opacity(0.2))
      })
      .child(
        div()
          .w(px(sizes.name.0))
          .text_size(px(sizes.name.1))
          .font_weight(FontWeight::SEMIBOLD)
          .text_color(palette.muted_foreground)
          .child(label(name)),
      )
      .child(div().flex().min_w(px(48.)).w(px(96.)).child(bar(
        usage.unwrap_or_default(),
        8.,
        palette.load(load),
        cx,
      )))
      .child(
        numeric(format::percent(usage))
          .w(px(sizes.usage.0))
          .text_right()
          .text_size(px(sizes.usage.1))
          .font_weight(FontWeight::SEMIBOLD),
      )
      .child(
        numeric(temperature)
          .w(px(sizes.temperature.0))
          .text_right()
          .text_size(px(sizes.temperature.1))
          .text_color(palette.muted_foreground),
      )
      .child(div().flex_1().min_w(px(40.)).h_full().child(Sparkline {
        color: palette.load(load),
        points,
        span: span(live, cx),
      }));
    Some(row)
  };
  let is_silent = gpu.is_some_and(|gpu| !gpu.is_live());
  let footer = div()
    .flex()
    .flex_none()
    .items_center()
    .gap_3()
    .children(gpu.map(|gpu| gpu_choice(entity, gpu, cx)))
    .children(is_silent.then(|| note(t(cx, Text::GpuStale), cx).truncate()));
  div()
    .flex()
    .flex_col()
    .size_full()
    .px_4()
    .py_2()
    // The arrow itself lines up with the names below it.
    .children(is_mini.then(|| {
      div()
        .flex()
        .flex_none()
        .ml(px(-8.))
        .child(leave_button(is_large, cx))
    }))
    .children(Load::ALL.into_iter().filter_map(row))
    .child(footer)
}
