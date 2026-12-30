//! The temperature over the period.

use chrono::NaiveDateTime;
use gpui::{
  AnyElement, App, Context, Div, Hsla, IntoElement, ParentElement, Role, SharedString,
  Styled, div, prelude::*, px,
};

use super::{CoolingView, mark_label, part_names};
use crate::{
  cooling_timeline::{Timeline, has_value},
  format,
  hardware_changes::HardwareChanges,
  i18n::{Text, language, t},
  settings::{Settings, TemperatureUnit},
  theme::{Palette, color, metric},
  ui::{
    chart::{Axis, Chart, ChartEvent, Series, mark_labels},
    icon::Icon,
    parts::{card, heading, note, numeric, placeholder},
  },
};

/// One chart, above the others on the same times.
struct Row {
  id: &'static str,
  title: Text,
  height: f32,
  axis: Axis,
  series: Vec<Series>,
  legend: Vec<Entry>,
}

/// A name in the legend, with the reading under the pointer.
struct Entry {
  name: SharedString,
  hue: Hsla,
  value: Option<String>,
}

impl CoolingView {
  pub(super) fn timeline(
    &self,
    timeline: &Timeline,
    changes: &HardwareChanges,
    cx: &mut Context<Self>,
  ) -> Div {
    let hover = self.hover.filter(|index| *index < timeline.times.len());
    let hovered = hover.map(|index| {
      let time = timeline.times[index];
      let mut text = moment(time, timeline, cx);
      if let Some(change) = changes.on(time.date()) {
        text = format!("{text} · {}", part_names(change, cx));
      }
      if !timeline.has_reading(index) {
        text = format!("{text} · {}", t(cx, Text::NotRecorded));
      }
      note(text, cx)
    });
    let head = div()
      .flex()
      .justify_between()
      .child(heading(
        Icon::ThermometerLine,
        color(metric::TEMPERATURE),
        t(cx, Text::CoolingTimeline),
        cx,
      ))
      .children(hovered);
    let card = card(cx).flex_none().gap_3().child(head);
    if timeline.is_empty() {
      let text = if timeline.is_daily() {
        Text::CoolingNoDays
      } else {
        Text::NoTemperatureInPeriod
      };
      return card.child(div().h(px(120.)).child(placeholder(t(cx, text), cx)));
    }

    let marks: Vec<_> = changes
      .list
      .iter()
      .filter_map(|change| Some((timeline.position(change.date)?, change)))
      .collect();
    let lines: Vec<_> = marks.iter().map(|(index, _)| *index).collect();
    let labels = marks
      .into_iter()
      .map(|(index, change)| (index, mark_label(changes, change, cx)))
      .collect();
    let rows = rows(timeline, changes, hover, cx);
    let last = rows.len() - 1;
    let charts: Vec<_> = rows
      .into_iter()
      .enumerate()
      .map(|(index, row)| {
        let times = (index == last).then(|| times(timeline, cx));
        self.chart(row, times, lines.clone(), hover, cx)
      })
      .collect();
    card
      .when(timeline.temperature.is_empty(), |card| {
        card.child(note(t(cx, Text::NoTemperatureInPeriod), cx))
      })
      // The card grows with the labels, so that the charts keep their height.
      .child(mark_labels(labels, timeline.times.len()))
      .child(
        div()
          .id("cooling-rows")
          .flex()
          .flex_col()
          .gap_3()
          .on_hover(cx.listener(|this, inside: &bool, _, cx| {
            if !inside {
              this.hover = None;
              cx.notify();
            }
          }))
          .children(charts),
      )
  }

  fn chart(
    &self,
    row: Row,
    times: Option<Vec<(usize, SharedString)>>,
    marks: Vec<usize>,
    hover: Option<usize>,
    cx: &Context<Self>,
  ) -> AnyElement {
    let title = t(cx, row.title);
    let view = cx.weak_entity();
    let chart = Chart::new(row.series, row.axis)
      .times(times.unwrap_or_default())
      .marks(marks)
      .hover(hover)
      .on_event(move |event, _, cx| {
        let ChartEvent::Hover(index) = event else {
          return;
        };
        let _ = view.update(cx, |this, cx| {
          if this.hover != Some(index) {
            this.hover = Some(index);
            cx.notify();
          }
        });
      });
    let legend = row.legend.into_iter().map(|entry| {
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
            .bg(entry.hue),
        )
        .child(entry.name)
        .children(entry.value.map(numeric))
    });
    div()
      .flex()
      .flex_col()
      .child(
        div()
          .flex()
          .flex_wrap()
          .justify_between()
          .gap_x_4()
          .child(note(title, cx))
          .child(div().flex().flex_wrap().gap_x_4().children(legend)),
      )
      .child(
        div()
          .id(row.id)
          .role(Role::Image)
          .aria_label(title)
          .h(px(row.height))
          .child(chart),
      )
      .into_any_element()
  }
}

/// Only what was recorded gets a row.
fn rows(
  timeline: &Timeline,
  changes: &HardwareChanges,
  hover: Option<usize>,
  cx: &App,
) -> Vec<Row> {
  let unit = Settings::get(cx).values().temperature_unit;
  let at = |values: &[Option<f32>], show: &dyn Fn(f32) -> String| {
    let index = hover?;
    values.get(index).copied().flatten().map(show)
  };
  let between = |values: &[Option<(f32, f32)>], show: &dyn Fn(f32) -> String| {
    let (minimum, maximum) = values.get(hover?).copied().flatten()?;
    Some(format!("{} – {}", show(minimum), show(maximum)))
  };
  let entry = |name: Text, hue: Hsla, value: Option<String>| Entry {
    name: t(cx, name).into(),
    hue,
    value,
  };
  let degrees = |value: f32| format::exact_temperature(value, unit);
  let mut rows = Vec::new();

  if !timeline.temperature.is_empty() {
    let hue = color(metric::TEMPERATURE);
    let idle_hue = color(metric::MOTHERBOARD);
    let band = &timeline.temperature;
    let range = band.range.iter().map(|range| {
      range.map(|(low, high)| (converted(low, unit), converted(high, unit)))
    });
    let range: Vec<_> = range.collect();
    let mut series =
      vec![Series::line(hue, convert(&band.average, unit)).band(range.clone())];
    let mut legend = vec![
      entry(Text::Average, hue, at(&band.average, &degrees)),
      entry(
        Text::MinimumToMaximum,
        hue.opacity(0.4),
        between(&band.range, &degrees),
      ),
    ];
    if has_value(&timeline.idle) {
      series.push(Series::line(idle_hue, convert(&timeline.idle, unit)));
      legend.push(entry(Text::Idle, idle_hue, at(&timeline.idle, &degrees)));
      // Idle temperature is all that the baseline can be compared with.
      let baseline = baselines(timeline, changes);
      if has_value(&baseline) {
        let hue = Palette::get(cx).muted_foreground;
        series.push(Series::line(hue, convert(&baseline, unit)).dashed());
        legend.push(entry(Text::Baseline, hue, at(&baseline, &degrees)));
      }
    }
    let values = series.iter().flat_map(|series| {
      let ends = series.band.iter().flatten().flat_map(|(a, b)| [*a, *b]);
      series.points.iter().flatten().copied().chain(ends)
    });
    rows.push(Row {
      id: "cooling-temperature",
      title: Text::CpuTemperature,
      height: 210.,
      axis: Axis::around(values, |value| format!("{value:.0}°")),
      series,
      legend,
    });
  }

  let percent = |value: f32| format::percent(Some(value));
  if timeline.is_daily() {
    let hue = Palette::get(cx).muted_foreground;
    rows.push(Row {
      id: "cooling-coverage",
      title: Text::RecordedDayShare,
      height: 70.,
      axis: Axis::percent(),
      series: vec![Series::line(hue, timeline.coverage.clone()).area()],
      legend: vec![entry(Text::Recorded, hue, at(&timeline.coverage, &percent))],
    });
  }
  rows
}

/// The baseline of each day. A change of the hardware starts another one, so its
/// own day has none.
fn baselines(timeline: &Timeline, changes: &HardwareChanges) -> Vec<Option<f32>> {
  let baseline = |time: &NaiveDateTime| {
    let date = time.date();
    if changes.on(date).is_some() {
      return None;
    }
    let mut periods = changes.periods.iter().rev();
    let current = periods.find(|current| current.period.admits(date))?;
    Some(current.baseline?.idle_temperature_avg)
  };
  timeline.times.iter().map(baseline).collect()
}

fn converted(celsius: f32, unit: TemperatureUnit) -> f32 {
  format::temperature_value(celsius, unit)
}

fn convert(values: &[Option<f32>], unit: TemperatureUnit) -> Vec<Option<f32>> {
  let values = values.iter();
  values
    .map(|value| value.map(|value| converted(value, unit)))
    .collect()
}

fn moment(time: NaiveDateTime, timeline: &Timeline, cx: &App) -> String {
  let date = time.format(language(cx).date_pattern());
  if timeline.is_daily() {
    date.to_string()
  } else {
    format!("{date} {}", time.format("%H:%M"))
  }
}

/// Labels under the last row.
fn times(timeline: &Timeline, cx: &App) -> Vec<(usize, SharedString)> {
  let last = timeline.times.len() - 1;
  // The clock shows 25 hours for a day in which it was set forward.
  let is_one_day = timeline.times[last] - timeline.times[0] < chrono::Duration::days(2);
  let pattern = if is_one_day {
    "%H:%M"
  } else {
    language(cx).short_date_pattern()
  };
  let mut times = [0, last / 3, last * 2 / 3, last]
    .map(|index| {
      (
        index,
        timeline.times[index].format(pattern).to_string().into(),
      )
    })
    .to_vec();
  times.dedup_by_key(|(index, _)| *index);
  times
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::{backend::demo, cooling_timeline::CoolingPeriod};

  #[test]
  fn a_baseline_starts_the_day_after_its_change() {
    let timeline = demo::cooling_timeline(CoolingPeriod::default());
    let changes = demo::cooling().changes;
    let last = changes.list.last().unwrap().date;
    let baselines = baselines(&timeline, &changes);
    let changed = timeline.position(last).unwrap();
    assert!(!has_value(&baselines[..=changed]));
    assert!(baselines[changed + 1..].iter().all(|b| *b == Some(40.2)));
  }
}
