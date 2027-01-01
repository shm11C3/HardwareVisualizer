//! Whether this PC cools as well as it did.

mod changes;
mod comparison;
mod configurations;
mod covariates;
mod suggestion;
mod timeline;

use chrono::NaiveDate;
use gpui::{
  AnyElement, App, ClickEvent, Context, Div, Entity, Hsla, IntoElement, ParentElement,
  Render, Role, ScrollHandle, SharedString, Styled, Task, WeakEntity, Window, div,
  prelude::*, px, relative,
};
use gpui_component::{Sizable, button::Button};
use hardviz_persistence::{
  cooling_rollup::CpuLoadBand,
  cooling_verdict::{Level, Reading},
  hardware_change::HardwareChange,
};

use changes::OpenChange;

use super::{
  column,
  hardware_change::{self, Subject, part_names, when},
};
use crate::{
  appearance::theme::{Palette, color, metric},
  backend::{Backend, Cooling},
  insights::{
    cooling_timeline::{CoolingPeriod, Timeline},
    hardware_changes::HardwareChanges,
  },
  monitoring::live::{Live, Loadable},
  notices::history_problem,
  saved::{settings::Settings, view_state::ViewState},
  text::{
    format,
    i18n::{Text, language, message, t},
  },
  ui::{
    label::heading_label,
    parts::{card, load_failure, note, segmented, skeleton},
  },
};

/// In the order the Core lists them.
const LOADS: [CpuLoadBand; 4] = [
  CpuLoadBand::Idle,
  CpuLoadBand::Low,
  CpuLoadBand::Mid,
  CpuLoadBand::High,
];

pub struct CoolingView {
  live: Entity<Live>,
  period: CoolingPeriod,
  cooling: Loadable<Cooling>,
  timeline: Loadable<Timeline>,
  /// What the loads are compared by, once the user chose it.
  above_room: Option<bool>,
  open_change: OpenChange,
  change_scroll: ScrollHandle,
  /// Compares the configurations by the difference to the room.
  configurations_above_room: bool,
  configurations_scroll: ScrollHandle,
  factors_scroll: ScrollHandle,
  hover: Option<usize>,
  reading: Option<Task<()>>,
}

impl CoolingView {
  pub fn new(live: Entity<Live>, cx: &mut Context<Self>) -> Self {
    Self {
      live,
      period: ViewState::get(cx).cooling_period,
      cooling: Loadable::Loading,
      timeline: Loadable::Loading,
      above_room: None,
      open_change: OpenChange::default(),
      change_scroll: ScrollHandle::new(),
      configurations_above_room: false,
      configurations_scroll: ScrollHandle::new(),
      factors_scroll: ScrollHandle::new(),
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

  /// Reads now, and again as often as something new can be there. Replacing the
  /// task drops the one before, so an older answer cannot overwrite a newer one.
  fn read(&mut self, cx: &mut Context<Self>) {
    if !Backend::get(cx).has_archive() {
      return;
    }
    let period = self.period;
    self.reading = Some(cx.spawn(async move |this, cx| {
      loop {
        let timeline = cx.update(|cx| Backend::get(cx).cooling_timeline(period));
        let timeline = timeline.settle().await;
        let cooling = cx.update(|cx| Backend::get(cx).cooling()).settle().await;
        let applied = this.update(cx, |this, cx| {
          this.timeline = loaded(timeline);
          this.cooling = loaded(cooling);
          cx.notify();
        });
        if applied.is_err() {
          break;
        }
        let pause = period.period().refresh();
        cx.background_executor().timer(pause).await;
      }
    }));
  }

  fn select(&mut self, period: CoolingPeriod, cx: &mut Context<Self>) {
    if self.period == period {
      return;
    }
    self.period = period;
    self.hover = None;
    ViewState::update(cx, |state| state.cooling_period = period);
    self.read(cx);
    cx.notify();
  }

  fn periods(&self, cx: &Context<Self>) -> impl IntoElement {
    let selected = CoolingPeriod::ALL
      .iter()
      .position(|period| *period == self.period)
      .unwrap_or(0);
    div().flex().child(segmented(
      "cooling-period",
      CoolingPeriod::ALL.map(|period| period.period().name(cx).into()),
      selected,
      cx.listener(|this, index: &usize, _, cx| {
        if let Some(period) = CoolingPeriod::ALL.get(*index) {
          this.select(*period, cx);
        }
      }),
    ))
  }

  fn parts(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
    if let Some(notice) = history_problem::notice(cx) {
      return vec![notice];
    }
    let failure = |id, cx: &mut Context<Self>| {
      let retry = cx.listener(|this, _, _, cx| this.read(cx));
      load_failure(id, Text::CoolingLoadFailed, retry, cx).into_any_element()
    };
    let cooling = match &self.cooling {
      Loadable::Ready(cooling) => cooling,
      Loadable::Loading => return vec![skeleton(110.), skeleton(320.)],
      Loadable::Failed => return vec![failure("retry-cooling", cx)],
    };
    let timeline = match &self.timeline {
      Loadable::Ready(timeline) => {
        let timeline = self.timeline(timeline, &cooling.changes, cx);
        timeline.into_any_element()
      }
      Loadable::Loading => skeleton(320.),
      Loadable::Failed => failure("retry-cooling-timeline", cx),
    };
    let mut parts = vec![observation(cooling, cx).into_any_element()];
    for detected in &cooling.detected {
      let suggestion = self.suggestion(detected, &cooling.changes, cx);
      parts.extend(suggestion.map(Div::into_any_element));
    }
    parts.extend([self.periods(cx).into_any_element(), timeline]);
    if !cooling.has_no_temperature {
      parts.push(self.comparison(cooling, cx).into_any_element());
      parts.extend(self.covariates(cooling, cx).map(Div::into_any_element));
    }
    parts.push(self.changes(cooling, cx).into_any_element());
    parts
  }
}

fn loaded<T>(result: Result<T, String>) -> Loadable<T> {
  result.map_or_else(
    |error| {
      tracing::warn!(%error, "cooling read failed");
      Loadable::Failed
    },
    Loadable::Ready,
  )
}

/// Opens the dialog for one change, or for a new one.
fn open_change(
  changes: &HardwareChanges,
  subject: Subject,
  cx: &Context<CoolingView>,
) -> impl Fn(&ClickEvent, &mut Window, &mut App) + use<> {
  let changes = changes.clone();
  let view = cx.weak_entity();
  move |_, window, cx| show_change(&changes, subject.clone(), &view, window, cx)
}

fn show_change(
  changes: &HardwareChanges,
  subject: Subject,
  view: &WeakEntity<CoolingView>,
  window: &mut Window,
  cx: &mut App,
) {
  let view = view.clone();
  let on_saved = move |cx: &mut App| {
    let _ = view.update(cx, |view, cx| view.read(cx));
  };
  hardware_change::open(changes.clone(), subject, on_saved, window, cx);
}

/// Names the parts at a mark on the chart, and opens the change.
fn mark_label(
  changes: &HardwareChanges,
  change: &HardwareChange,
  cx: &Context<CoolingView>,
) -> AnyElement {
  let names = part_names(change, cx);
  let mut all = format!("{}: {names}", when(change, cx));
  if let Some(note) = &change.note {
    all = format!("{all} ({note})");
  }
  Button::new(SharedString::from(format!("mark-{}", change.date)))
    .outline()
    .xsmall()
    .max_w_full()
    .accessibility_label(all.clone())
    .tooltip(all)
    .child(div().min_w_0().truncate().child(names))
    .on_click(open_change(changes, Subject::Edit(change.clone()), cx))
    .into_any_element()
}

/// The one-sentence answer to "is cooling getting worse", with its color.
fn answer(cooling: &Cooling, cx: &App) -> (Hsla, String) {
  let palette = Palette::get(cx);
  let unit = Settings::get(cx).values().temperature_unit;
  let verdict = &cooling.verdict;
  let signed = |difference: Option<f32>| {
    let difference = difference.map(|value| format::temperature_difference(value, unit));
    difference.unwrap_or_default()
  };
  let difference = signed(verdict.difference());
  let days = i64::from(verdict.days);
  let has_room = verdict.reading == Reading::IdleAboveRoom;
  match verdict.level {
    Level::Establishing { .. } if cooling.has_no_temperature => (
      palette.muted_foreground,
      t(cx, Text::CoolingNoTemperature).to_owned(),
    ),
    Level::Establishing {
      qualifying_days,
      required_days,
    } => (
      palette.muted_foreground,
      establishing(cooling, qualifying_days, required_days, cx),
    ),
    Level::NotComparable => (
      palette.muted_foreground,
      t(cx, Text::CoolingNotComparable).to_owned(),
    ),
    Level::Steady if has_room => (
      color(metric::GOOD),
      message::cooling_steady_above_room(cx, difference),
    ),
    Level::Steady => (
      color(metric::GOOD),
      message::cooling_within_range(cx, difference),
    ),
    Level::Seasonal => (
      color(metric::GOOD),
      message::cooling_seasonal(cx, difference, signed(verdict.difference_to_year_ago())),
    ),
    Level::Rise if has_room => (
      color(metric::WARNING),
      message::cooling_rise_above_room(cx, days, difference),
    ),
    Level::Rise => (
      color(metric::WARNING),
      message::cooling_mild_rise(cx, days, difference),
    ),
    Level::LargeRise => (
      color(metric::CRITICAL),
      message::cooling_large_rise(cx, days, difference),
    ),
  }
}

/// Nothing from before a change of the hardware is compared.
fn establishing(cooling: &Cooling, qualifying: u32, required: u32, cx: &App) -> String {
  match cooling.changes.list.last() {
    Some(change) => message::cooling_establishing_after_change(
      cx,
      day(change.date, cx),
      part_names(change, cx),
      qualifying,
      required,
    ),
    None => message::cooling_establishing(cx, qualifying, required),
  }
}

fn dates(start: NaiveDate, end: NaiveDate, cx: &App) -> String {
  if start == end {
    day(start, cx)
  } else {
    format!("{} – {}", day(start, cx), day(end, cx))
  }
}

fn day(date: NaiveDate, cx: &App) -> String {
  date.format(language(cx).date_pattern()).to_string()
}

/// The answer and what it is based on.
fn observation(cooling: &Cooling, cx: &App) -> impl IntoElement {
  let unit = Settings::get(cx).values().temperature_unit;
  let verdict = &cooling.verdict;
  let has_room = verdict.reading == Reading::IdleAboveRoom;
  let (hue, sentence) = answer(cooling, cx);
  let compared = verdict.difference().is_some();
  let windows = [
    (Text::Baseline, verdict.baseline),
    (Text::Recently, verdict.recent),
    (Text::YearAgo, verdict.year_ago),
  ];
  let windows = windows.into_iter().filter_map(|(name, window)| {
    let window = window.filter(|_| compared)?;
    let average = if has_room {
      format::temperature_difference(window.average, unit)
    } else {
      format::exact_temperature(window.average, unit)
    };
    let days = format!("{} – {}", day(window.start, cx), day(window.end, cx));
    Some(note(format!("{}: {average} ({days})", t(cx, name)), cx))
  });
  let is_rise = matches!(verdict.level, Level::Rise | Level::LargeRise);
  card(cx)
    .id("cooling-answer")
    .role(Role::Status)
    .aria_label(sentence.clone())
    .flex_none()
    .gap_2()
    .child(
      div()
        .flex()
        .items_center()
        .gap_3()
        .child(div().flex_none().size(px(10.)).rounded_full().bg(hue))
        .child(div().flex_1().min_w_0().text_size(px(15.)).child(sentence)),
    )
    .child(
      div()
        .flex()
        .flex_wrap()
        .gap_x_5()
        .children(compared.then(|| {
          let reading = if has_room {
            Text::IdleAboveRoom
          } else {
            Text::IdleTemperature
          };
          note(t(cx, reading), cx)
        }))
        .children(windows.collect::<Vec<_>>()),
    )
    .when(is_rise, |card| {
      let checks = [
        Text::CheckDust,
        Text::CheckAirflow,
        Text::CheckFanCurve,
        Text::CheckThermalPaste,
      ];
      card
        .child(
          div()
            .mt_1()
            .text_size(px(14.))
            .child(heading_label(t(cx, Text::CoolingChecks), 3)),
        )
        .children(checks.map(|check| note(format!("• {}", t(cx, check)), cx)))
        .child(note(t(cx, Text::CoolingDisclaimer), cx).max_w(relative(1.)))
    })
}

impl Render for CoolingView {
  fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
    // Windows does not report the pointer leaving the window as a move.
    if !window.is_window_hovered() {
      self.hover = None;
    }
    column(self.parts(cx))
  }
}

#[cfg(test)]
mod tests {
  use gpui::TestAppContext;

  use super::*;
  use crate::{backend::demo, text::i18n::Language};

  #[gpui::test]
  fn the_answer_says_what_a_rise_was_compared_with(cx: &mut TestAppContext) {
    let mut cooling = demo::cooling();
    cooling.verdict.baseline.as_mut().unwrap().average = 40.2;
    let mut window = cooling.verdict.recent.unwrap();
    window.average = 45.2;
    cooling.verdict.year_ago = Some(window);
    cx.update(|cx| {
      crate::prepare(Settings::in_memory(), cx);
      Settings::update(cx, |values| values.language = Some(Language::En));
      let mut answer = |level, reading, average, days| {
        cooling.verdict.level = level;
        cooling.verdict.reading = reading;
        cooling.verdict.days = days;
        if let Some(recent) = &mut cooling.verdict.recent {
          recent.average = average;
        }
        super::answer(&cooling, cx)
      };
      let (hue, sentence) = answer(Level::Rise, Reading::Idle, 52.2, 1);
      assert_eq!(hue, color(metric::WARNING));
      assert_eq!(
        sentence,
        "Idle temperature has been +12.0°C above baseline for 1 recorded day. A \
         warmer room can be the reason."
      );
      let (_, sentence) = answer(Level::Rise, Reading::IdleAboveRoom, 46.2, 4);
      assert!(sentence.starts_with("Compared with the room"), "{sentence}");
      assert!(!sentence.contains("warmer room"), "{sentence}");
      let (hue, sentence) = answer(Level::Seasonal, Reading::Idle, 46.2, 4);
      assert_eq!(hue, color(metric::GOOD));
      assert!(sentence.contains("a year ago (+1.0°C)"), "{sentence}");
      let (hue, _) = answer(Level::LargeRise, Reading::IdleAboveRoom, 52.2, 4);
      assert_eq!(hue, color(metric::CRITICAL));
    });
  }
}
