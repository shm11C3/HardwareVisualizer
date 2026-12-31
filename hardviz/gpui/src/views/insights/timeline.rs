//! When each app kept the machine busy on one day, one lane per app, under the
//! load of the machine in the same hours. The cards below hold the same times as
//! text.

use std::collections::HashMap;
use std::sync::Arc;

use chrono::Local;
use gpui::{
  AnyElement, App, Div, Hsla, IntoElement, ParentElement, RenderImage, SharedString,
  Styled, div, img, prelude::*, px, relative,
};
use gpui_component::tooltip::Tooltip;
use hardviz_core::platform::process_executable::IconPixels;
use image::{Frame, RgbaImage};

use super::activity::clock_span;
use crate::{
  appearance::theme::Palette,
  insights::{
    activity::{Day, Driver, Hours, Rule},
    history::{Band, History},
  },
  saved::settings::Load,
  text::i18n::{Text, language, t},
  ui::{
    chart::{Axis, Chart, Series},
    icon::{Icon, icon},
    label::label,
    parts::{card, note, numeric},
  },
};

const NAME_WIDTH: f32 = 160.;
const LANE_HEIGHT: f32 = 32.;
const LOAD_HEIGHT: f32 = 48.;
/// The last label may use what is free beside the lanes.
const CARD_PADDING: f32 = 14.;
const TICK_WIDTH: f32 = 48.;

/// The icons of the apps, by process name. An app without one is not in it.
#[derive(Default)]
pub struct AppIcons(HashMap<String, Arc<RenderImage>>);

impl AppIcons {
  pub fn new(icons: HashMap<String, IconPixels>) -> Self {
    let pictures = icons
      .into_iter()
      .filter_map(|(name, icon)| Some((name, picture(icon)?)));
    Self(pictures.collect())
  }

  /// GPUI keeps the pixels of a picture it has drawn until it is told to drop them.
  pub fn release(self, cx: &mut App) {
    for picture in self.0.into_values() {
      cx.drop_image(picture, None);
    }
  }

  /// It only decorates the name that is next to it.
  pub fn show(&self, name: &str, size: f32, cx: &App) -> AnyElement {
    match self.0.get(name) {
      Some(picture) => img(picture.clone())
        .flex_none()
        .size(px(size))
        .into_any_element(),
      None => icon(Icon::AppWindow, px(size), Palette::get(cx).muted_foreground)
        .flex_none()
        .into_any_element(),
    }
  }
}

fn picture(icon: IconPixels) -> Option<Arc<RenderImage>> {
  let mut pixels = icon.rgba;
  // GPUI wants blue first.
  for pixel in pixels.as_chunks_mut::<4>().0 {
    pixel.swap(0, 2);
  }
  let picture = RgbaImage::from_raw(icon.width, icon.height, pixels)?;
  Some(Arc::new(RenderImage::new(vec![Frame::new(picture)])))
}

pub fn driver_color(driver: Driver, cx: &App) -> Hsla {
  Palette::get(cx).load(match driver {
    Driver::Cpu => Load::Cpu,
    Driver::Gpu => Load::Gpu,
  })
}

/// `load` is missing while it is read, and stays so when it cannot be.
pub fn timeline(
  day: &Day,
  rule: Rule,
  load: Option<&History>,
  icons: &AppIcons,
  cx: &App,
) -> Div {
  let palette = Palette::get(cx);
  let hours = Hours::around(&day.periods);
  let line = palette.muted_foreground.opacity(0.25);
  let ticks = hours.ticks();
  let grid = ticks.iter().map(|tick| {
    div()
      .absolute()
      .top_0()
      .bottom_0()
      .left(relative(hours.share(*tick)))
      .w(px(1.))
      .bg(line)
  });
  let load = load.map(|load| {
    [
      (
        Text::CpuUsage,
        palette.load(Load::Cpu),
        load.cpu.as_ref().ok(),
      ),
      (
        Text::GpuUsage,
        palette.load(Load::Gpu),
        load.gpu.as_ref().and_then(|gpu| gpu.usage.as_ref().ok()),
      ),
    ]
  });
  let load = load
    .into_iter()
    .flatten()
    .filter_map(|(name, color, band)| Some(load_lane(t(cx, name), color, band?)));
  let apps = day.names().into_iter().map(|name| {
    let periods = day.periods.iter().filter(|p| p.process_name == name);
    let bars = periods.map(|period| {
      let left = hours.share(period.start);
      let time = clock_span(period.start, period.end, language(cx));
      let tooltip = SharedString::from(format!("{name}   {time}"));
      let start = period.start.timestamp_millis();
      div()
        // Another open day may have the same app at the same time.
        .id(SharedString::from(format!("{name}-{start}")))
        .absolute()
        .top_1()
        .bottom_1()
        .left(relative(left))
        .w(relative(hours.share(period.end) - left))
        .min_w(px(4.))
        .rounded(px(3.))
        .bg(driver_color(Driver::of(period, rule), cx))
        .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
    });
    let label = div()
      .flex()
      .items_center()
      .gap_2()
      .min_w_0()
      .child(icons.show(name, 16., cx))
      .child(div().truncate().child(label(name.to_owned())));
    lane(label, LANE_HEIGHT).child(track().children(bars.collect::<Vec<_>>()))
  });
  let labels = ticks.iter().map(|tick| {
    let place = hours.share(*tick);
    let label = tick.with_timezone(&Local).format("%H:%M").to_string();
    let label = numeric(label)
      .absolute()
      .left(relative(place))
      .w(px(TICK_WIDTH));
    if place > 0.95 {
      // It would reach over the edge of the card.
      label.ml(px(CARD_PADDING - TICK_WIDTH)).text_right()
    } else {
      label.ml(px(-TICK_WIDTH / 2.)).text_center()
    }
  });
  let legend = [
    (Driver::Cpu, Text::MainlyCpu),
    (Driver::Gpu, Text::MainlyGpu),
  ];
  let legend = legend.map(|(driver, name)| {
    div()
      .flex()
      .items_center()
      .gap_2()
      .child(
        div()
          .size(px(10.))
          .rounded(px(2.))
          .bg(driver_color(driver, cx)),
      )
      .child(note(t(cx, name), cx))
  });
  card(cx)
    .text_size(px(13.))
    .child(
      div()
        .relative()
        .child(
          div()
            .absolute()
            .top_0()
            .bottom_0()
            .left(px(NAME_WIDTH))
            .right_0()
            .children(grid),
        )
        .children(load.collect::<Vec<_>>())
        .children(apps.collect::<Vec<_>>()),
    )
    .child(
      div()
        .relative()
        .mt_1()
        .ml(px(NAME_WIDTH))
        .h(px(18.))
        .text_size(px(12.))
        .line_height(px(18.))
        .text_color(palette.muted_foreground)
        .children(labels.collect::<Vec<_>>()),
    )
    .child(div().flex().gap_4().mt_2().children(legend))
}

fn load_lane(name: &'static str, color: Hsla, band: &Band) -> Div {
  let line = Series::line(color, band.average.clone()).area();
  let chart = Chart::new(vec![line], Axis::percent()).plain();
  let name = div().truncate().child(label(name));
  lane(name, LOAD_HEIGHT)
    .mb_1()
    .child(track().flex().child(chart))
}

fn lane(label: Div, height: f32) -> Div {
  div()
    .flex()
    .items_center()
    .h(px(height))
    .child(label.w(px(NAME_WIDTH)).flex_none().pr_3())
}

fn track() -> Div {
  div().relative().flex_1().min_w_0().h_full()
}

#[cfg(test)]
mod tests {
  use gpui::TestAppContext;

  use super::*;
  use crate::{
    appearance::theme::color, saved::settings::Settings, views::tests::Interface,
  };

  #[gpui::test]
  fn a_chosen_line_color_marks_what_kept_that_part_busy(cx: &mut TestAppContext) {
    let mut app = Interface::open(cx);
    let gpu = app.window.update(|_, cx| driver_color(Driver::Gpu, cx));
    app.window.update(|_, cx| {
      Settings::update(cx, |values| {
        values.line_graph_color.set(Load::Cpu, [1, 2, 3]);
      });
    });
    app.settle();
    let colors = app
      .window
      .update(|_, cx| [Driver::Cpu, Driver::Gpu].map(|driver| driver_color(driver, cx)));
    assert_eq!(colors, [color(0x010203ff), gpu]);
  }

  #[test]
  fn an_icon_is_drawn_in_its_own_colors() {
    let icon = |rgba| IconPixels {
      width: 1,
      height: 1,
      rgba,
    };
    let picture = picture(icon(vec![10, 20, 30, 255])).unwrap();
    assert_eq!(picture.as_bytes(0), Some(&[30, 20, 10, 255][..]));
    let icons = AppIcons::new(HashMap::from([("broken.exe".into(), icon(vec![0]))]));
    assert!(icons.0.is_empty());
  }
}
