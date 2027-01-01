//! The temperature of one day, to find the time of a hardware change in it.

use chrono::{NaiveDate, NaiveTime, Timelike};
use gpui::{
  Context, Div, EventEmitter, IntoElement, ParentElement, Render, Role, SharedString,
  Styled, Task, Window, div, prelude::*, px,
};

use crate::{
  appearance::theme::{Palette, color, metric},
  backend::Backend,
  insights::cooling_timeline::{Load, Timeline},
  monitoring::live::Loadable,
  saved::settings::{self, Settings},
  text::{
    format,
    i18n::{Text, t},
  },
  ui::{
    chart::{Axis, Chart, ChartEvent, Series},
    parts::{failure_note, note, skeleton},
  },
};

const HEIGHT: f32 = 120.;
const LABEL_HOURS: u32 = 6;

/// The user chose a time in the chart.
pub struct Picked(pub NaiveTime);

#[derive(Default)]
pub struct DayChart {
  /// `None` while no day can be shown.
  day: Option<(NaiveDate, Loadable<Timeline>)>,
  /// The time that is entered.
  time: Option<NaiveTime>,
  hover: Option<usize>,
  reading: Option<Task<()>>,
}

impl EventEmitter<Picked> for DayChart {}

impl DayChart {
  /// Replacing the task drops the one before, so the answer for another day
  /// cannot arrive later.
  pub fn show(&mut self, date: Option<NaiveDate>, cx: &mut Context<Self>) {
    if self.day.as_ref().map(|(shown, _)| *shown) == date {
      return;
    }
    self.day = date.map(|date| (date, Loadable::Loading));
    self.hover = None;
    self.reading = date.map(|date| {
      let read = Backend::get(cx).cooling_day(date);
      cx.spawn(async move |this, cx| {
        let timeline = read.settle().await.map_or_else(
          |error| {
            tracing::warn!(%error, "the day of a hardware change was not read");
            Loadable::Failed
          },
          Loadable::Ready,
        );
        let _ = this.update(cx, |this, cx| {
          this.day = Some((date, timeline));
          cx.notify();
        });
      })
    });
    cx.notify();
  }

  pub fn mark(&mut self, time: Option<NaiveTime>, cx: &mut Context<Self>) {
    if self.time != time {
      self.time = time;
      cx.notify();
    }
  }

  fn chart(&self, date: NaiveDate, timeline: &Timeline, cx: &Context<Self>) -> Div {
    let hover = self.hover.filter(|index| *index < timeline.times.len());
    let (series, axis) = lines(timeline, cx);
    let labels = timeline.times.iter().enumerate();
    let labels = labels
      .filter(|(_, time)| time.minute() == 0 && time.hour().is_multiple_of(LABEL_HOURS));
    let labels = labels
      .map(|(index, time)| (index, time.format("%H:%M").to_string().into()))
      .collect::<Vec<(usize, SharedString)>>();
    let mark = self
      .time
      .and_then(|time| timeline.position(date, Some(time)));
    let times: Vec<_> = timeline.times.iter().map(|time| time.time()).collect();
    let view = cx.weak_entity();
    let chart = Chart::new(vec![series], axis)
      .times(labels)
      .marks(mark.into_iter().collect())
      .hover(hover)
      .on_event(move |event, _, cx| {
        let _ = view.update(cx, |this, cx| match event {
          ChartEvent::Hover(index) if this.hover != Some(index) => {
            this.hover = Some(index);
            cx.notify();
          }
          ChartEvent::Press(index) => {
            if let Some(time) = times.get(index) {
              cx.emit(Picked(*time));
            }
          }
          _ => {}
        });
      });
    let title = t(cx, title(timeline));
    div()
      .flex()
      .flex_col()
      .child(
        div()
          .flex()
          .justify_between()
          .child(note(title, cx))
          .children(hover.map(|index| note(reading(timeline, index, cx), cx))),
      )
      .child(
        div()
          .id("change-day")
          .debug_selector(|| "change-day".into())
          .role(Role::Image)
          .aria_label(title)
          .h(px(HEIGHT))
          .on_hover(cx.listener(|this, is_inside: &bool, _, cx| {
            if !is_inside {
              this.hover = None;
              cx.notify();
            }
          }))
          .child(chart),
      )
  }
}

/// Says which of [`lines`] the chart shows.
fn title(timeline: &Timeline) -> Text {
  if timeline.temperature.is_empty() {
    Text::ChangeDayUsage
  } else {
    Text::ChangeDay
  }
}

/// The temperature, or the load on a PC that has none.
fn lines(timeline: &Timeline, cx: &Context<DayChart>) -> (Series, Axis) {
  let unit = Settings::get(cx).values().temperature_unit;
  if timeline.temperature.is_empty() {
    let hue = Palette::get(cx).load(settings::Load::Cpu);
    return (Series::line(hue, usage(timeline)).area(), Axis::percent());
  }
  let average = timeline.temperature.average.iter();
  let average: Vec<_> = average
    .map(|value| value.map(|value| format::temperature_value(value, unit)))
    .collect();
  let axis = Axis::around(average.iter().flatten().copied(), |value| {
    format!("{value:.0}°")
  });
  (Series::line(color(metric::TEMPERATURE), average), axis)
}

fn usage(timeline: &Timeline) -> Vec<Option<f32>> {
  match &timeline.load {
    Load::Usage(usage) => usage.clone(),
    Load::Shares(_) => Vec::new(),
  }
}

/// What the pointer is at.
fn reading(timeline: &Timeline, index: usize, cx: &Context<DayChart>) -> String {
  let unit = Settings::get(cx).values().temperature_unit;
  let time = timeline.times[index].format("%H:%M");
  let at = |values: &[Option<f32>]| values.get(index).copied().flatten();
  let value = if timeline.temperature.is_empty() {
    at(&usage(timeline)).map(|value| format::percent(Some(value)))
  } else {
    let average = at(&timeline.temperature.average);
    average.map(|value| format::exact_temperature(value, unit))
  };
  let value = value.unwrap_or_else(|| t(cx, Text::NotRecorded).to_owned());
  format!("{time} · {value}")
}

impl Render for DayChart {
  fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
    let content = self.day.as_ref().map(|(date, timeline)| match timeline {
      Loadable::Loading => skeleton(HEIGHT),
      Loadable::Failed => {
        failure_note("day-failure", t(cx, Text::CoolingLoadFailed), cx).into_any_element()
      }
      // The minutes of today are still being recorded.
      Loadable::Ready(timeline)
        if timeline.is_empty() && *date == crate::clock::local_now().date_naive() =>
      {
        div().into_any_element()
      }
      Loadable::Ready(timeline) if timeline.is_empty() => {
        note(t(cx, Text::ChangeDayEmpty), cx).into_any_element()
      }
      Loadable::Ready(timeline) => self.chart(*date, timeline, cx).into_any_element(),
    });
    div().children(content)
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::{backend::demo, insights::history::Band};

  #[test]
  fn the_title_names_what_the_chart_shows() {
    let yesterday = crate::clock::local_now().date_naive().pred_opt().unwrap();
    let mut timeline = demo::cooling_day(yesterday);
    assert!(matches!(title(&timeline), Text::ChangeDay));
    timeline.temperature = Band::default();
    assert!(matches!(title(&timeline), Text::ChangeDayUsage));
  }
}
