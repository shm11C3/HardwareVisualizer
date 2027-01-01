//! The temperature over the period, above what moves it.

use chrono::NaiveDateTime;
use gpui::{
  AnyElement, App, Context, Div, Hsla, IntoElement, ParentElement, Role, SharedString,
  Styled, Window, div, prelude::*, px,
};
use hardviz_core::models::SensorSupport;

use super::{CoolingView, Subject, mark_label, part_names, show_change};
use crate::{
  appearance::theme::{Palette, color, metric},
  insights::{
    cooling_timeline::{Load, Timeline, has_value},
    hardware_changes::HardwareChanges,
  },
  saved::settings::{self, Settings, TemperatureUnit},
  text::{
    format,
    i18n::{Text, language, t},
  },
  ui::{
    chart::{Axis, Chart, ChartEvent, Series, mark_labels},
    icon::Icon,
    label::label,
    parts::{card, heading, note, numeric, placeholder},
  },
};

/// One for each fan of a well-equipped computer. A tenth fan starts over.
const FAN_COLORS: [u32; 9] = [
  metric::NETWORK,
  metric::MOTHERBOARD,
  metric::ANE,
  metric::PACKAGE,
  metric::MEMORY,
  0x5b5fe0ff, // Indigo
  0xa3b818ff, // Lime
  0x7c8aa0ff, // Gray
  0x9a5b3cff, // Brown
];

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
    let marks: Vec<_> = changes
      .list
      .iter()
      .filter_map(|change| Some((timeline.position(change.date, change.time)?, change)))
      .collect();
    let hovered = hover.map(|index| {
      let time = timeline.times[index];
      let mut text = moment(time, timeline, cx);
      let change = marks.iter().find(|(mark, change)| {
        // Without its time, a change belongs to the whole day.
        *mark == index || change.time.is_none() && change.date == time.date()
      });
      if let Some((_, change)) = change {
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
        Text::NothingRecorded
      };
      return card.child(div().h(px(120.)).child(placeholder(t(cx, text), cx)));
    }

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
        let on_press = pick(timeline, changes, cx);
        self.chart(row, times, lines.clone(), hover, on_press, cx)
      })
      .collect();
    let missing = missing(timeline, self.support(cx));
    card
      .child(note(t(cx, Text::CoolingTimelineHint), cx))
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
      .children(missing.map(|text| note(t(cx, text), cx)))
  }

  fn chart(
    &self,
    row: Row,
    times: Option<Vec<(usize, SharedString)>>,
    marks: Vec<usize>,
    hover: Option<usize>,
    on_press: impl Fn(usize, &mut Window, &mut App) + 'static,
    cx: &Context<Self>,
  ) -> AnyElement {
    let title = t(cx, row.title);
    let view = cx.weak_entity();
    let chart = Chart::new(row.series, row.axis)
      .times(times.unwrap_or_default())
      .marks(marks)
      .hover(hover)
      .on_event(move |event, window, cx| match event {
        ChartEvent::Hover(index) => {
          let _ = view.update(cx, |this, cx| {
            if this.hover != Some(index) {
              this.hover = Some(index);
              cx.notify();
            }
          });
        }
        ChartEvent::Press(index) => {
          // The press would go on to focus the window behind the dialog it opens.
          window.prevent_default();
          on_press(index, window, cx);
        }
        _ => {}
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
        .child(label(entry.name))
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
          .debug_selector(|| row.id.into())
          .role(Role::Image)
          .aria_label(title)
          .h(px(row.height))
          .child(chart),
      )
      .into_any_element()
  }

  /// Whether this PC can read the power of the CPU and the fans.
  fn support(&self, cx: &App) -> [SensorSupport; 2] {
    let latest = self.live.read(cx).latest.as_ref();
    latest.map_or([SensorSupport::Unknown; 2], |snapshot| {
      [snapshot.cpu_power_support, snapshot.motherboard_fan_support]
    })
  }
}

/// Records a change at the column that was clicked. A column of a day has no time.
fn pick(
  timeline: &Timeline,
  changes: &HardwareChanges,
  cx: &Context<CoolingView>,
) -> impl Fn(usize, &mut Window, &mut App) + use<> {
  let (times, changes) = (timeline.times.clone(), changes.clone());
  let (is_daily, view) = (timeline.is_daily(), cx.weak_entity());
  move |index, window, cx| {
    if let Some(time) = times.get(index) {
      let subject = Subject::On(time.date(), (!is_daily).then(|| time.time()));
      show_change(&changes, subject, &view, window, cx);
    }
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
  match &timeline.load {
    Load::Usage(usage) if has_value(usage) => {
      let hue = Palette::get(cx).load(settings::Load::Cpu);
      rows.push(Row {
        id: "cooling-load",
        title: Text::CpuLoad,
        height: 100.,
        axis: Axis::percent(),
        series: vec![Series::line(hue, usage.clone()).area()],
        legend: vec![entry(Text::Average, hue, at(usage, &percent))],
      });
    }
    Load::Shares(shares) if shares.iter().any(Option::is_some) => {
      let bands = [
        (Text::Idle, metric::MOTHERBOARD),
        (Text::LoadLow, metric::CPU),
        (Text::LoadMiddle, metric::PACKAGE),
        (Text::LoadHigh, metric::CRITICAL),
      ];
      let (series, legend) = bands
        .into_iter()
        .enumerate()
        .map(|(index, (name, hue))| {
          let hue = color(hue);
          let share: Vec<_> = shares.iter().map(|day| Some((*day)?[index])).collect();
          let edges = shares.iter().map(|day| {
            let below: f32 = (*day)?[..index].iter().sum();
            Some((below, below + (*day)?[index]))
          });
          let edges: Vec<_> = edges.collect();
          let top = edges.iter().map(|edges| Some((*edges)?.1)).collect();
          (
            Series::line(hue, top).band(edges),
            entry(name, hue, at(&share, &percent)),
          )
        })
        .unzip();
      rows.push(Row {
        id: "cooling-load",
        title: Text::CpuLoadShares,
        height: 100.,
        axis: Axis::percent(),
        series,
        legend,
      });
    }
    Load::Usage(_) | Load::Shares(_) => {}
  }

  if !timeline.power.is_empty() {
    let hue = color(metric::PACKAGE);
    let power = &timeline.power;
    let watts = |value: f32| format::watts(Some(value));
    let maximum = round_up(power.maximum().unwrap_or_default(), 20.);
    rows.push(Row {
      id: "cooling-power",
      title: Text::CpuPackagePower,
      height: 100.,
      axis: Axis::from_zero(maximum, |value| format!("{value:.0} W")),
      series: vec![Series::line(hue, power.average.clone()).band(power.range.clone())],
      legend: vec![
        entry(Text::Average, hue, at(&power.average, &watts)),
        entry(
          Text::MinimumToMaximum,
          hue.opacity(0.4),
          between(&power.range, &watts),
        ),
      ],
    });
  }

  if timeline.fans.iter().any(|fan| has_value(&fan.rpm)) {
    let hues = FAN_COLORS.into_iter().cycle().map(color);
    let fans = || timeline.fans.iter().zip(hues.clone());
    let speeds = timeline.fans.iter().flat_map(|fan| &fan.rpm).flatten();
    let maximum = speeds.copied().reduce(f32::max).unwrap_or_default();
    rows.push(Row {
      id: "cooling-fans",
      title: Text::FanSpeeds,
      height: 100.,
      axis: Axis::from_zero(round_up(maximum, 1_000.), |value| format!("{value:.0}")),
      series: fans()
        .map(|(fan, hue)| Series::line(hue, fan.rpm.clone()))
        .collect(),
      legend: fans()
        .map(|(fan, hue)| Entry {
          name: fan.name.clone().into(),
          hue,
          value: at(&fan.rpm, &|rpm| format!("{rpm:.0} RPM")),
        })
        .collect(),
    });
  }

  if has_value(&timeline.room) {
    let hue = color(metric::GPU_MEMORY);
    let room = convert(&timeline.room, unit);
    let above = at(&timeline.above_room, &|value| {
      format::temperature_difference(value, unit)
    });
    rows.push(Row {
      id: "cooling-room",
      title: Text::RoomTemperature,
      height: 100.,
      axis: Axis::around(room.iter().flatten().copied(), |value| {
        format!("{value:.0}°")
      }),
      series: vec![Series::line(hue, room)],
      legend: vec![
        entry(Text::RoomTemperature, hue, at(&timeline.room, &degrees)),
        entry(Text::CpuAboveRoom, color(metric::TEMPERATURE), above),
      ],
    });
  }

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

/// Why the power or the fans have no row.
fn missing(timeline: &Timeline, [power, fans]: [SensorSupport; 2]) -> Option<Text> {
  let state = |is_missing: bool, support| {
    is_missing.then_some(support).filter(|support| {
      // Without an answer from the hardware nothing is claimed.
      *support != SensorSupport::Unknown
    })
  };
  let has_fans = timeline.fans.iter().any(|fan| has_value(&fan.rpm));
  let power = state(timeline.power.is_empty(), power);
  let fans = state(!has_fans, fans);
  match (power, fans) {
    (Some(SensorSupport::Unsupported), Some(SensorSupport::Unsupported)) => {
      Some(Text::PowerAndFansUnsupported)
    }
    (Some(SensorSupport::Supported), Some(SensorSupport::Supported)) => {
      Some(Text::PowerAndFansNotRecorded)
    }
    (Some(SensorSupport::Unsupported), Some(_)) => {
      Some(Text::PowerUnsupportedFansNotRecorded)
    }
    (Some(_), Some(SensorSupport::Unsupported)) => {
      Some(Text::FansUnsupportedPowerNotRecorded)
    }
    (Some(SensorSupport::Unsupported), None) => Some(Text::PowerUnsupported),
    (Some(_), None) => Some(Text::PowerNotRecorded),
    (None, Some(SensorSupport::Unsupported)) => Some(Text::FansUnsupported),
    (None, Some(_)) => Some(Text::FansNotRecorded),
    (Some(_), Some(_)) | (None, None) => None,
  }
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

/// The next multiple of `step`, and at least one.
fn round_up(value: f32, step: f32) -> f32 {
  (value / step).ceil().max(1.) * step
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
  use crate::{backend::demo, insights::cooling_timeline::CoolingPeriod};

  #[test]
  fn a_baseline_starts_the_day_after_its_change() {
    let timeline = demo::cooling_timeline(CoolingPeriod::default());
    let changes = demo::cooling().changes;
    let last = changes.list.last().unwrap().date;
    let baselines = baselines(&timeline, &changes);
    let changed = timeline.position(last, None).unwrap();
    assert!(!has_value(&baselines[..=changed]));
    assert!(baselines[changed + 1..].iter().all(|b| *b == Some(40.2)));
  }

  #[test]
  fn no_two_of_nine_fans_share_a_color() {
    let mut colors = FAN_COLORS.to_vec();
    colors.sort_unstable();
    colors.dedup();
    assert_eq!(colors.len(), 9);
  }

  #[test]
  fn a_missing_sensor_is_explained_only_as_far_as_the_hardware_answers() {
    use SensorSupport::{Supported, Unknown, Unsupported};

    let mut timeline = demo::cooling_timeline(CoolingPeriod::default());
    assert!(missing(&timeline, [Unsupported, Unsupported]).is_none());
    timeline.power = Default::default();
    let text = missing(&timeline, [Supported, Unsupported]);
    assert!(matches!(text, Some(Text::PowerNotRecorded)));
    timeline.fans.clear();
    assert!(missing(&timeline, [Unknown, Unknown]).is_none());
    let text = missing(&timeline, [Unknown, Unsupported]);
    assert!(matches!(text, Some(Text::FansUnsupported)));
    let text = missing(&timeline, [Unsupported, Unsupported]);
    assert!(matches!(text, Some(Text::PowerAndFansUnsupported)));
  }

  #[test]
  fn an_axis_ends_above_the_values() {
    assert_eq!(round_up(0., 20.), 20.);
    assert_eq!(round_up(61., 20.), 80.);
  }
}
