//! A card with one chart of the history, for every tab that shows some.

use gpui::{
  AnyElement, App, ClickEvent, Div, Hsla, IntoElement, ParentElement, Role, SharedString,
  Styled, Window, div, prelude::*, px,
};

use super::{moment, stretch, temperature_axis};
use crate::{
  appearance::theme::Palette,
  insights::history::{Band, History, Read},
  saved::settings::{Settings, TemperatureUnit},
  text::{
    format,
    i18n::{Text, message, t},
  },
  ui::{
    chart::{Axis, Chart, ChartEvent, Series, Wheel},
    icon::Icon,
    parts::{card, heading, load_failure, numeric, placeholder},
  },
};

pub const CHART_HEIGHT: f32 = 228.;

/// What the pointer does on the charts that are shown together.
#[derive(Debug, Clone, Copy, Default)]
pub struct Pointer {
  pub hover: Option<usize>,
  /// What is being dragged over.
  pub selection: Option<(usize, usize)>,
  pub wheel: Wheel,
}

/// One history chart, ready to draw.
pub struct Metric {
  pub id: &'static str,
  pub title: Text,
  symbol: Icon,
  color: Hsla,
  band: Read<Band>,
  axis: Axis,
  format: fn(f32) -> String,
  /// At the end of the heading.
  action: Option<AnyElement>,
  is_titled: bool,
}

impl Metric {
  pub fn new(
    id: &'static str,
    title: Text,
    symbol: Icon,
    color: Hsla,
    band: &Read<Band>,
  ) -> Self {
    Self {
      id,
      title,
      symbol,
      color,
      band: band.clone(),
      axis: Axis::percent(),
      format: |value| value.to_string(),
      action: None,
      is_titled: true,
    }
  }

  pub fn show(self, axis: Axis, format: fn(f32) -> String) -> Self {
    Self {
      axis,
      format,
      ..self
    }
  }

  pub fn action(self, action: impl IntoElement) -> Self {
    Self {
      action: Some(action.into_any_element()),
      ..self
    }
  }

  /// For a place that has the title already.
  pub fn untitled(self) -> Self {
    Self {
      is_titled: false,
      ..self
    }
  }

  /// For readings many PCs do not have: no chart when nothing was recorded. The
  /// scale ends at a multiple of `step` above the highest value.
  pub fn if_reported(
    self,
    step: f32,
    tick: fn(f32) -> String,
    format: fn(f32) -> String,
  ) -> Option<Self> {
    let maximum = match &self.band {
      Ok(band) => band.maximum()?,
      Err(_) => 0.,
    };
    let top = (maximum / step).ceil().max(1.) * step;
    Some(self.show(Axis::from_zero(top, tick), format))
  }

  /// Convert the recorded Celsius values and use the matching scale.
  pub fn temperature(mut self, unit: TemperatureUnit) -> Self {
    let convert = |value: f32| format::temperature_value(value, unit);
    if let Ok(band) = &mut self.band {
      for value in band.average.iter_mut().flatten() {
        *value = convert(*value);
      }
      for (minimum, maximum) in band.range.iter_mut().flatten() {
        (*minimum, *maximum) = (convert(*minimum), convert(*maximum));
      }
    }
    let label = match unit {
      TemperatureUnit::Celsius => |value: f32| format!("{value:.0}°C"),
      TemperatureUnit::Fahrenheit => |value: f32| format!("{value:.0}°F"),
    };
    self.show(temperature_axis(unit), label)
  }

  /// `on_retry` runs when the user wants a failed chart to be read again.
  pub fn card(
    self,
    history: &History,
    pointer: Pointer,
    on_event: impl Fn(ChartEvent, &mut Window, &mut App) + 'static,
    on_retry: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
  ) -> Div {
    let metric = self;
    let palette = Palette::get(cx);
    let title = t(cx, metric.title);
    let range = history.range;
    let language = Settings::get(cx).language();
    let summary = metric
      .band
      .as_ref()
      .ok()
      .and_then(|band| band.summary(range, history.read_at));
    let summary = summary.map(|summary| {
      let value = |name, value| format!("{} {}", t(cx, name), (metric.format)(value));
      format!(
        "{}   {}   {}   {}",
        value(Text::Average, summary.average),
        value(Text::Minimum, summary.minimum),
        value(Text::Maximum, summary.maximum),
        message::recorded_share(cx, format::share(summary.recorded))
      )
    });

    let hovered = pointer.hover.filter(|index| *index < history.buckets.len());
    let readout = hovered
      .zip(metric.band.as_ref().ok())
      .map(|(index, band)| {
        let time = stretch(history.buckets[index], range, language);
        match (band.average[index], band.range[index]) {
          (Some(average), Some((minimum, maximum))) => format!(
            "{time}   {}  ({} – {})",
            (metric.format)(average),
            (metric.format)(minimum),
            (metric.format)(maximum)
          ),
          (Some(average), None) => format!("{time}   {}", (metric.format)(average)),
          (None, _) => format!("{time}   {}", format::MISSING),
        }
      })
      .unwrap_or_default();

    let body = match metric.band {
      Err(_) => load_failure(
        SharedString::from(format!("retry-{}", metric.id)),
        Text::LoadFailed,
        on_retry,
        cx,
      )
      .into_any_element(),
      Ok(band) if band.is_empty() => {
        placeholder(t(cx, Text::NoDataForPeriod), cx).into_any_element()
      }
      Ok(band) => {
        let last = history.buckets.len().saturating_sub(1);
        let times = [0, last / 4, last / 2, last * 3 / 4, last]
          .map(|index| {
            let label = moment(history.buckets[index], range, language);
            (index, SharedString::from(label))
          })
          .to_vec();
        let line = Series::line(metric.color, band.average).band(band.range);
        let chart = Chart::new(vec![line], metric.axis)
          .times(times)
          .hover(pointer.hover)
          .selection(pointer.selection)
          .wheel(pointer.wheel)
          .on_event(on_event);
        chart.into_any_element()
      }
    };

    card(cx)
      .flex_1()
      .min_w_0()
      .h(px(CHART_HEIGHT))
      .child(
        div()
          .flex()
          .justify_between()
          .gap_2()
          .children(
            (metric.is_titled).then(|| heading(metric.symbol, metric.color, title, cx)),
          )
          .child(
            numeric(readout)
              .flex_1()
              .text_right()
              .truncate()
              .text_size(px(12.))
              .line_height(px(18.))
              .text_color(palette.foreground),
          )
          .children(metric.action),
      )
      .children(summary.map(|summary| {
        numeric(summary)
          .truncate()
          .mt_1()
          .text_size(px(12.))
          .line_height(px(16.))
          .text_color(palette.muted_foreground)
      }))
      .child(
        div()
          .id(metric.id)
          .debug_selector(|| metric.id.to_owned())
          .role(Role::Image)
          .aria_label(title)
          .flex()
          .flex_col()
          .flex_1()
          .min_h_0()
          .mt_2()
          .child(body),
      )
  }
}
