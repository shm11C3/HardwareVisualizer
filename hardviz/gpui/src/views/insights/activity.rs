//! Which apps kept the CPU or GPU busy, day by day.

use std::collections::BTreeMap;

use chrono::{DateTime, Datelike, Local, NaiveDate, Utc};
use gpui::{
  AnyElement, App, Context, Div, FontWeight, IntoElement, ParentElement, Render, Role,
  SharedString, Stateful, Styled, Task, Window, div, prelude::*, px, relative,
};
use hardviz_persistence::workload_period::{MetricSummary, WorkloadPeriod};

use super::column;
use crate::{
  activity::{self, Day, Driver, Reach, Rule},
  backend::Backend,
  format,
  i18n::{Language, Text, language, message, t},
  live::Loadable,
  settings::{Settings, TemperatureUnit},
  theme::{Palette, color, metric},
  ui::{
    icon::{Icon, icon},
    layout::content_width,
    parts::{
      CARD_PADDING, card, expander, load_failure, note, numeric, placeholder, segmented,
      skeleton,
    },
  },
  view_state::ViewState,
};

const TWO_COLUMNS: f32 = 860.;

struct Activity {
  rule: Rule,
  days: Vec<Day>,
  busiest_gpu: Option<String>,
}

pub struct ActivityView {
  activity: Loadable<Activity>,
  reading: Option<Task<()>>,
  is_visible: bool,
  /// Whether a day is open, for the days the user opened or closed. Without that
  /// only the latest one is.
  toggled: BTreeMap<NaiveDate, bool>,
}

impl ActivityView {
  pub fn new() -> Self {
    Self {
      activity: Loadable::Loading,
      reading: None,
      is_visible: false,
      toggled: BTreeMap::new(),
    }
  }

  pub fn set_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
    if self.is_visible == visible {
      return;
    }
    self.is_visible = visible;
    if visible {
      self.read(cx);
    } else {
      self.reading = None;
    }
  }

  fn read(&mut self, cx: &mut Context<Self>) {
    let backend = Backend::get(cx);
    if !backend.has_archive() {
      return;
    }
    let end = Utc::now();
    let start = end - ViewState::get(cx).activity_reach.length();
    let fetch = backend.workload_periods(start, end);
    self.reading = Some(cx.spawn(async move |this, cx| {
      let result = fetch.settle().await;
      let _ = this.update(cx, |this, cx| {
        this.reading = None;
        this.activity = match result {
          Ok(found) => Loadable::Ready(Activity {
            rule: Rule::new(found.logical_processors),
            busiest_gpu: activity::busiest_gpu(&found.periods),
            days: activity::by_day(found.periods),
          }),
          Err(error) => {
            tracing::warn!(%error, "activity read failed");
            Loadable::Failed
          }
        };
        cx.notify();
      });
    }));
    cx.notify();
  }

  fn reach_choice(&self, cx: &mut Context<Self>) -> Div {
    let reach = ViewState::get(cx).activity_reach;
    let selected = Reach::ALL.iter().position(|other| *other == reach);
    let labels = Reach::ALL.map(|reach| format!("{}d", reach.length().num_days()).into());
    div().flex().flex_none().child(segmented(
      "activity-reach",
      labels,
      selected.unwrap_or(0),
      cx.listener(|this, index: &usize, _, cx| {
        if let Some(reach) = Reach::ALL.get(*index) {
          ViewState::update(cx, |state| state.activity_reach = *reach);
          this.read(cx);
        }
      }),
    ))
  }

  fn parts(&self, width: f32, cx: &mut Context<Self>) -> Vec<AnyElement> {
    if !Backend::get(cx).has_archive() {
      return vec![
        placeholder(t(cx, Text::ArchiveUnavailable), cx)
          .text_color(Palette::get(cx).danger)
          .into_any_element(),
      ];
    }
    let mut parts = vec![self.reach_choice(cx).into_any_element()];
    if !Settings::get(cx).values().core.hardware_archive.enabled {
      parts.push(note(t(cx, Text::RecordingOff), cx).into_any_element());
    }
    let activity = match &self.activity {
      Loadable::Ready(activity) => activity,
      Loadable::Loading => {
        parts.push(skeleton(256.));
        return parts;
      }
      Loadable::Failed => {
        parts.push(
          load_failure(
            "retry-activity",
            Text::LoadFailed,
            cx.listener(|this, _, _, cx| {
              this.activity = Loadable::Loading;
              this.read(cx);
            }),
            cx,
          )
          .into_any_element(),
        );
        return parts;
      }
    };
    let rule = activity.rule;
    parts.push(
      note(
        message::activity_rule(
          cx,
          format!("{:.1}", rule.cpu),
          rule.gpu,
          rule.minutes,
          rule.heavy_cpu.round(),
          rule.heavy_gpu.round(),
          rule.gap,
        ),
        cx,
      )
      .flex_none()
      .into_any_element(),
    );
    if activity.days.is_empty() {
      parts.push(placeholder(t(cx, Text::ActivityNone), cx).into_any_element());
      return parts;
    }
    let gpu = activity.busiest_gpu.as_deref();
    let columns = if width >= TWO_COLUMNS { 2 } else { 1 };
    let is_refreshing = self.reading.is_some();
    let days = activity.days.iter().enumerate().map(|(index, day)| {
      let is_open = self.toggled.get(&day.date).copied().unwrap_or(index == 0);
      div()
        .flex()
        .flex_col()
        .flex_none()
        .gap_3()
        .when(is_refreshing, |day| day.opacity(0.75))
        .child(self.day_title(day, is_open, cx))
        .when(is_open, |part| {
          part.child(cards(day, rule, gpu, columns, cx))
        })
        .into_any_element()
    });
    parts.extend(days.collect::<Vec<_>>());
    parts
  }

  /// Opens and closes the day. The apps are named, so a closed one still tells
  /// what it holds.
  fn day_title(&self, day: &Day, is_open: bool, cx: &mut Context<Self>) -> Stateful<Div> {
    let palette = Palette::get(cx);
    let title = day_name(day.date, cx);
    let date = day.date;
    let view = cx.weak_entity();
    let button = div()
      .id(SharedString::from(date.to_string()))
      .role(Role::Button)
      .aria_label(title.clone())
      .tab_index(0)
      .flex()
      .items_center()
      .gap_3()
      .px_2()
      .py_2()
      .rounded(px(8.))
      .border_b_1()
      .border_color(palette.muted_foreground.opacity(0.25))
      .cursor_pointer()
      .hover(|style| style.bg(palette.muted.opacity(0.5)))
      .focus_visible(|style| style.bg(palette.muted))
      .child(icon(
        if is_open {
          Icon::CaretUp
        } else {
          Icon::CaretDown
        },
        px(12.),
        palette.muted_foreground,
      ))
      .child(
        div()
          .flex_none()
          .text_size(px(15.))
          .font_weight(FontWeight::SEMIBOLD)
          .child(title),
      )
      .child(note(message::activity_count(cx, day.periods.len() as i64), cx).flex_none())
      .child(note(day.names().join(", "), cx).min_w_0().truncate());
    expander(button, is_open, move |_, cx| {
      let _ = view.update(cx, |this, cx| {
        this.toggled.insert(date, !is_open);
        cx.notify();
      });
    })
  }
}

fn day_name(date: NaiveDate, cx: &App) -> String {
  // One text, from Monday to Sunday.
  let weekday = date.weekday().num_days_from_monday() as usize;
  let weekday = t(cx, Text::Weekdays).split(' ').nth(weekday);
  let date = date.format(language(cx).date_pattern());
  format!("{date} ({})", weekday.unwrap_or_default())
}

/// The time below a title that names the day it started on.
fn clock_span(start: DateTime<Utc>, end: DateTime<Utc>, language: Language) -> String {
  let (start, end) = (start.with_timezone(&Local), end.with_timezone(&Local));
  let dated = format!("{} %H:%M", language.short_date_pattern());
  let is_one_day = start.date_naive() == end.date_naive();
  let until = if is_one_day { "%H:%M" } else { &dated };
  format!("{} – {}", start.format("%H:%M"), end.format(until))
}

fn cards(day: &Day, rule: Rule, gpu: Option<&str>, columns: usize, cx: &App) -> Div {
  let rows = day.periods.chunks(columns).map(|periods| {
    let cards = periods
      .iter()
      .map(|period| activity_card(period, rule, gpu, cx).flex_1().min_w_0());
    let mut row = div().flex().gap_3().children(cards.collect::<Vec<_>>());
    if periods.len() < columns {
      // The last card is as wide as the ones above it.
      row = row.child(div().flex_1().px(px(CARD_PADDING)));
    }
    row
  });
  div()
    .flex()
    .flex_col()
    .gap_3()
    .children(rows.collect::<Vec<_>>())
}

fn activity_card(
  period: &WorkloadPeriod,
  rule: Rule,
  gpu: Option<&str>,
  cx: &App,
) -> Div {
  let palette = Palette::get(cx);
  let driver = Driver::of(period, rule);
  let (symbol, hue, mainly) = match driver {
    Driver::Cpu => (Icon::Cpu, metric::CPU, Text::MainlyCpu),
    Driver::Gpu => (Icon::GraphicsCard, metric::GPU, Text::MainlyGpu),
  };
  let duration = format::duration(i64::from(period.high_load_minutes) * 60);
  let title = div()
    .flex()
    .justify_between()
    .gap_3()
    .child(
      div()
        .min_w_0()
        .child(
          div()
            .truncate()
            .font_weight(FontWeight::SEMIBOLD)
            .child(period.process_name.clone()),
        )
        .child(note(clock_span(period.start, period.end, language(cx)), cx)),
    )
    .child(
      div()
        .flex()
        .flex_col()
        .flex_none()
        .items_end()
        .child(numeric(message::time_under_load(cx, duration)))
        .child(
          div()
            .flex()
            .items_center()
            .gap_1()
            .child(icon(symbol, px(14.), color(hue)))
            .child(note(t(cx, mainly), cx)),
        ),
    );
  // A busy thread is a few percent of a CPU with many, which alone does not show
  // why the app is listed.
  let threads = activity::average_threads(period, rule)
    .filter(|_| driver == Driver::Cpu)
    .map(|threads| note(message::average_threads(cx, format!("{threads:.1}")), cx));
  let unit = Settings::get(cx).values().temperature_unit;
  let machine = peaks(period, gpu, unit)
    .into_iter()
    .map(|(name, value)| {
      div()
        .flex()
        .gap_1()
        .child(note(
          format!("{} {}", t(cx, name), t(cx, Text::Maximum)),
          cx,
        ))
        .child(numeric(value).text_size(px(12.)).line_height(px(18.)))
    })
    .collect::<Vec<_>>();
  let mut notes = Vec::new();
  if !period.gpu_usage_recorded {
    notes.push(t(cx, Text::ActivityGpuNotRecorded).to_owned());
  }
  if !period.overlapping_process_names.is_empty() {
    let names = period.overlapping_process_names.join(", ");
    notes.push(message::activity_overlaps(cx, names));
  }
  if period.generic_runtime {
    notes.push(t(cx, Text::GenericRuntime).to_owned());
  }
  card(cx)
    .gap_3()
    .text_size(px(14.))
    .text_color(palette.foreground)
    .child(title)
    .child(usage(
      Text::AppCpuUsage,
      metric::CPU,
      period.process_cpu_usage,
      cx,
    ))
    .children(threads)
    .child(usage(
      Text::AppGpuUsage,
      metric::GPU,
      period.process_gpu_usage,
      cx,
    ))
    .when(!machine.is_empty(), |card| {
      card.child(div().flex().flex_wrap().gap_x_4().children(machine))
    })
    .children(notes.into_iter().map(|text| note(text, cx)))
}

/// The highest readings of the machine during the activity. What it did not
/// record is left out.
fn peaks(
  period: &WorkloadPeriod,
  gpu: Option<&str>,
  unit: TemperatureUnit,
) -> Vec<(Text, String)> {
  let gpu = activity::gpu(period, gpu).and_then(|gpu| gpu.temperature.max);
  let system = &period.system;
  let temperature = |value: f64| format::exact_temperature(value as f32, unit);
  let power = |value: f64| format!("{value:.1} W");
  let peaks = [
    (
      Text::CpuTemperature,
      system.cpu_temperature.max.map(temperature),
    ),
    (Text::GpuTemperature, gpu.map(temperature)),
    (Text::CpuPowerHistory, system.cpu_power.max.map(power)),
    (Text::GpuPowerHistory, system.gpu_power.max.map(power)),
  ];
  let recorded = peaks
    .into_iter()
    .filter_map(|(name, value)| Some((name, value?)));
  recorded.collect()
}

/// The average as a bar, with the peak behind it.
fn usage(name: Text, hue: u32, usage: MetricSummary, cx: &App) -> Div {
  let palette = Palette::get(cx);
  let percent = |value: Option<f64>| {
    value.map_or_else(|| format::MISSING.into(), |value| format!("{value:.1}%"))
  };
  // GPU use is the sum over every GPU and engine, so it can pass 100%.
  let share = |value: Option<f64>| (value.unwrap_or(0.) as f32 / 100.).clamp(0., 1.);
  let bar = |value, opacity| {
    div()
      .absolute()
      .left_0()
      .h_full()
      .w(relative(share(value)))
      .rounded_full()
      .bg(color(hue).opacity(opacity))
  };
  div()
    .child(
      div()
        .flex()
        .justify_between()
        .gap_3()
        .text_size(px(13.))
        .child(t(cx, name))
        .child(numeric(format!(
          "{} {}   {} {}",
          t(cx, Text::Average),
          percent(usage.avg),
          t(cx, Text::Maximum),
          percent(usage.max)
        ))),
    )
    .child(
      div()
        .relative()
        .mt_1()
        .h(px(8.))
        .rounded_full()
        .overflow_hidden()
        .bg(palette.muted)
        .child(bar(usage.max, 0.35))
        .child(bar(usage.avg, 1.)),
    )
}

impl Render for ActivityView {
  fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
    let width = content_width(window, cx);
    column(self.parts(width, cx))
  }
}

#[cfg(test)]
mod tests {
  use chrono::TimeZone;

  use super::*;

  #[test]
  fn an_activity_past_midnight_names_the_day_it_ended() {
    let at = |day, hour| {
      let time = Local.with_ymd_and_hms(2026, 6, day, hour, 5, 0);
      time.unwrap().with_timezone(&Utc)
    };
    let span = |start, end| clock_span(start, end, Language::En);
    assert_eq!(span(at(1, 13), at(1, 15)), "13:05 – 15:05");
    assert_eq!(span(at(1, 23), at(2, 1)), "23:05 – 06/02 01:05");
  }
}
