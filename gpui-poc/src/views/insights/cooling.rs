//! Whether this PC cools as well as it did.

use gpui::{
  AnyElement, App, Context, Div, Hsla, IntoElement, ParentElement, Render, Role,
  SharedString, Styled, Task, Window, div, prelude::*, px, relative,
};
use hardviz_persistence::{
  cooling_baseline::BaselineState, cooling_baseline_delta::CoolingDeltaObservation,
};

use super::{column, temperature_axis};
use crate::{
  backend::{Backend, Cooling},
  format,
  i18n::{Text, language, message, t},
  live::Loadable,
  settings::Settings,
  theme::{Palette, color, metric},
  ui::{
    chart::{Chart, ChartEvent, Series},
    icon::Icon,
    parts::{card, heading, load_failure, note, numeric, placeholder, skeleton},
  },
};

pub struct CoolingView {
  cooling: Loadable<Cooling>,
  hover: Option<usize>,
  reading: Option<Task<()>>,
}

impl CoolingView {
  pub fn new(_: &mut Context<Self>) -> Self {
    Self {
      cooling: Loadable::Loading,
      hover: None,
      reading: None,
    }
  }

  pub fn set_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
    if visible {
      self.read(cx);
    } else {
      self.reading = None;
    }
  }

  fn read(&mut self, cx: &mut Context<Self>) {
    if !Backend::get(cx).has_archive() {
      return;
    }
    let fetch = Backend::get(cx).cooling();
    self.reading = Some(cx.spawn(async move |this, cx| {
      let result = fetch.settle().await;
      let _ = this.update(cx, |this, cx| {
        this.cooling = match result {
          Ok(cooling) => Loadable::Ready(cooling),
          Err(error) => {
            tracing::warn!(%error, "cooling read failed");
            Loadable::Failed
          }
        };
        cx.notify();
      });
    }));
  }

  fn parts(&self, hover: Option<usize>, cx: &mut Context<Self>) -> Vec<AnyElement> {
    if !Backend::get(cx).has_archive() {
      return vec![
        placeholder(t(cx, Text::ArchiveUnavailable), cx)
          .text_color(Palette::get(cx).danger)
          .into_any_element(),
      ];
    }
    let cooling = match &self.cooling {
      Loadable::Ready(cooling) => cooling,
      Loadable::Loading => return vec![skeleton(110.), skeleton(320.)],
      Loadable::Failed => {
        return vec![
          load_failure(
            "retry-cooling",
            Text::CoolingLoadFailed,
            cx.listener(|this, _, _, cx| this.read(cx)),
            cx,
          )
          .into_any_element(),
        ];
      }
    };
    vec![
      observation(cooling, cx).into_any_element(),
      self.cooling_days(cooling, hover, cx).into_any_element(),
    ]
  }

  fn cooling_days(
    &self,
    cooling: &Cooling,
    hover: Option<usize>,
    cx: &mut Context<Self>,
  ) -> Div {
    let palette = Palette::get(cx);
    let unit = Settings::get(cx).values().temperature_unit;
    let days = &cooling.days;
    let idle_color = palette.usage;
    let line_color = color(metric::TEMPERATURE);
    let hovered = hover.and_then(|index| days.get(index));

    let entry = |name: Text, hue: Hsla, value: Option<f32>| {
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
        .child(t(cx, name))
        .when(hovered.is_some(), |entry| {
          entry.child(numeric(format::temperature(value, unit)))
        })
    };
    let legend = div()
      .flex()
      .items_center()
      .gap_4()
      .children(hovered.map(|day| {
        let date = day.date.format(language(cx).date_pattern());
        note(date.to_string(), cx)
      }))
      .child(entry(
        Text::Average,
        line_color,
        hovered.and_then(|day| day.average),
      ))
      .child(entry(
        Text::Idle,
        idle_color,
        hovered.and_then(|day| day.idle),
      ));

    let body = if days.is_empty() {
      placeholder(t(cx, Text::CoolingNoDays), cx).into_any_element()
    } else if has_no_temperature(cooling) {
      placeholder(t(cx, Text::CoolingNoTemperature), cx).into_any_element()
    } else {
      let convert = |value: Option<f32>| {
        value.map(|celsius| format::temperature_value(celsius, unit))
      };
      let average = days.iter().map(|day| convert(day.average)).collect();
      let idle = days.iter().map(|day| convert(day.idle)).collect();
      let range = days
        .iter()
        .map(|day| {
          let (minimum, maximum) = day.range?;
          convert(Some(minimum)).zip(convert(Some(maximum)))
        })
        .collect();
      let last = days.len() - 1;
      let mut times: Vec<(usize, SharedString)> = [0, last / 3, last * 2 / 3, last]
        .map(|index| {
          (
            index,
            days[index]
              .date
              .format(language(cx).short_date_pattern())
              .to_string()
              .into(),
          )
        })
        .to_vec();
      times.dedup_by_key(|(index, _)| *index);
      Chart::new(
        vec![
          Series::line(line_color, average).band(range),
          Series::line(idle_color, idle),
        ],
        temperature_axis(unit),
      )
      .times(times)
      .hover(hover)
      .on_event({
        let this = cx.weak_entity();
        move |event, _, cx| {
          let ChartEvent::Hover(index) = event else {
            return;
          };
          let _ = this.update(cx, |this, cx| {
            if this.hover != Some(index) {
              this.hover = Some(index);
              cx.notify();
            }
          });
        }
      })
      .into_any_element()
    };
    card(cx)
      .flex_none()
      .h(px(340.))
      .child(
        div()
          .flex()
          .justify_between()
          .child(heading(
            Icon::ThermometerLine,
            line_color,
            t(cx, Text::CoolingTimeline),
            cx,
          ))
          .child(legend),
      )
      .child(
        div()
          .id("cooling-days")
          .role(Role::Image)
          .aria_label(t(cx, Text::CoolingTimeline))
          .flex()
          .flex_col()
          .flex_1()
          .min_h_0()
          .mt_2()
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

/// Days were recorded, but this machine reports no CPU temperature.
fn has_no_temperature(cooling: &Cooling) -> bool {
  !cooling.days.is_empty() && cooling.days.iter().all(|day| day.average.is_none())
}

/// The one-sentence answer to "is cooling getting worse".
fn observation(cooling: &Cooling, cx: &App) -> Div {
  let palette = Palette::get(cx);
  let unit = Settings::get(cx).values().temperature_unit;
  let delta = &cooling.delta;
  let difference = delta
    .delta
    .map(|value| format::temperature_difference(value, unit))
    .unwrap_or_default();
  let days = delta.sustained_days;
  let date_pattern = language(cx).date_pattern();
  let (hue, sentence) = match delta.observation {
    CoolingDeltaObservation::Establishing if has_no_temperature(cooling) => (
      palette.muted_foreground,
      t(cx, Text::CoolingNoTemperature).to_owned(),
    ),
    CoolingDeltaObservation::Establishing => {
      let (qualifying, required) = match delta.baseline_state {
        BaselineState::Establishing {
          qualifying_days,
          required_days,
        } => (qualifying_days, required_days),
        BaselineState::Established { .. } => (0, 0),
      };
      (
        palette.muted_foreground,
        message::cooling_establishing(cx, qualifying, required),
      )
    }
    CoolingDeltaObservation::NotComparable => (
      palette.muted_foreground,
      t(cx, Text::CoolingNotComparable).to_owned(),
    ),
    CoolingDeltaObservation::WithinRange => (
      color(metric::GOOD),
      message::cooling_within_range(cx, difference),
    ),
    CoolingDeltaObservation::SustainedMildRise => (
      color(metric::WARNING),
      message::cooling_mild_rise(cx, days, difference),
    ),
    CoolingDeltaObservation::SustainedLargeRise => (
      color(metric::CRITICAL),
      message::cooling_large_rise(cx, days, difference),
    ),
  };
  let window = match delta.baseline_state {
    BaselineState::Established {
      window_start_date,
      window_end_date,
      idle_temperature_avg,
      ..
    } => Some(format!(
      "{}: {} ({} – {})",
      t(cx, Text::Baseline),
      format::temperature(Some(idle_temperature_avg), unit),
      window_start_date.format(date_pattern),
      window_end_date.format(date_pattern)
    )),
    BaselineState::Establishing { .. } => None,
  };
  // Both explain a comparison, so they are only shown with one.
  let compared = !matches!(
    delta.observation,
    CoolingDeltaObservation::Establishing | CoolingDeltaObservation::NotComparable
  );
  card(cx)
    .flex_none()
    .gap_2()
    .child(
      div()
        .flex()
        .items_center()
        .gap_3()
        .child(div().flex_none().size(px(10.)).rounded_full().bg(hue))
        .child(div().text_size(px(15.)).child(sentence)),
    )
    .children(window.filter(|_| compared).map(|window| note(window, cx)))
    .when(compared, |card| {
      card.child(note(t(cx, Text::CoolingDisclaimer), cx).max_w(relative(1.)))
    })
}

impl Render for CoolingView {
  fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
    // Windows does not report the pointer leaving the window as a move.
    let hover = self.hover.filter(|_| window.is_window_hovered());
    column(self.parts(hover, cx))
  }
}
