//! Whether this PC cools as well as it did.

use chrono::NaiveDate;
use gpui::{
  AnyElement, App, ClickEvent, Context, Div, Hsla, IntoElement, ParentElement, Render,
  Role, SharedString, Styled, Task, Window, div, prelude::*, px, relative,
};
use gpui_component::{Sizable, button::Button};
use hardviz_persistence::{
  cooling_verdict::{Level, Reading},
  hardware_change::HardwareChange,
};

use super::{
  column,
  hardware_change::{self, part_names},
  temperature_axis,
};
use crate::{
  backend::{Backend, Cooling},
  format,
  hardware_changes::HardwareChanges,
  i18n::{Text, language, message, t},
  live::Loadable,
  settings::Settings,
  theme::{Palette, color, metric},
  ui::{
    chart::{Chart, ChartEvent, Series, mark_labels},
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
      changes(&cooling.changes, cx).into_any_element(),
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
        let mut text = day.date.format(language(cx).date_pattern()).to_string();
        if let Some(change) = cooling.changes.on(day.date) {
          text = format!("{text} · {}", part_names(change, cx));
        }
        note(text, cx)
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

    let mut labels = Vec::new();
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
      let marks: Vec<_> = days
        .iter()
        .enumerate()
        .filter_map(|(index, day)| Some((index, cooling.changes.on(day.date)?)))
        .collect();
      let lines = marks.iter().map(|(index, _)| *index).collect();
      labels = marks
        .into_iter()
        .map(|(index, change)| (index, mark_label(&cooling.changes, change, cx)))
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
      let chart = Chart::new(
        vec![
          Series::line(line_color, average).band(range),
          Series::line(idle_color, idle),
        ],
        temperature_axis(unit),
      )
      .times(times)
      .marks(lines)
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
      });
      div()
        .id("cooling-chart")
        .role(Role::Image)
        .aria_label(t(cx, Text::CoolingTimeline))
        .size_full()
        .child(chart)
        .into_any_element()
    };
    card(cx)
      .flex_none()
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
      // The card grows with the labels, so that the chart keeps its height.
      .child(mark_labels(labels, days.len()).mt_2())
      .child(
        div()
          .id("cooling-days")
          .flex()
          .flex_col()
          .flex_none()
          .h(px(280.))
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

/// Opens the dialog for one change, or for a new one.
fn open_change(
  changes: &HardwareChanges,
  change: Option<HardwareChange>,
  cx: &Context<CoolingView>,
) -> impl Fn(&ClickEvent, &mut Window, &mut App) + use<> {
  let changes = changes.clone();
  let view = cx.weak_entity();
  move |_, window, cx| {
    let view = view.clone();
    let on_saved = move |cx: &mut App| {
      let _ = view.update(cx, |view, cx| view.read(cx));
    };
    hardware_change::open(changes.clone(), change.clone(), on_saved, window, cx);
  }
}

/// Names the parts at a mark on the chart, and opens the change.
fn mark_label(
  changes: &HardwareChanges,
  change: &HardwareChange,
  cx: &Context<CoolingView>,
) -> AnyElement {
  let date = change.date.format(language(cx).date_pattern()).to_string();
  let names = part_names(change, cx);
  let mut all = format!("{date}: {names}");
  if let Some(note) = &change.note {
    all = format!("{all} ({note})");
  }
  Button::new(SharedString::from(format!("mark-{date}")))
    .outline()
    .xsmall()
    .max_w_full()
    .accessibility_label(all.clone())
    .tooltip(all)
    .child(div().min_w_0().truncate().child(names))
    .on_click(open_change(changes, Some(change.clone()), cx))
    .into_any_element()
}

/// Every change, also those from before the chart, and where one is recorded.
fn changes(changes: &HardwareChanges, cx: &Context<CoolingView>) -> Div {
  let palette = Palette::get(cx);
  let date_pattern = language(cx).date_pattern();
  let rows: Vec<_> = changes
    .list
    .iter()
    .rev()
    .map(|change| {
      let date = change.date.format(date_pattern).to_string();
      let edit = Button::new(SharedString::from(format!("edit-change-{date}")))
        .outline()
        .small()
        .label(t(cx, Text::Edit))
        .accessibility_label(format!("{}: {date}", t(cx, Text::Edit)))
        .on_click(open_change(changes, Some(change.clone()), cx));
      div()
        .flex()
        .items_center()
        .gap_4()
        .py_2()
        .border_t_1()
        .border_color(palette.muted)
        .text_size(px(14.))
        .child(numeric(date).flex_none())
        .child(
          div()
            .flex_1()
            .min_w_0()
            .child(part_names(change, cx))
            .children(change.note.clone().map(|text| note(text, cx))),
        )
        .child(edit)
    })
    .collect();
  card(cx)
    .flex_none()
    .gap_2()
    .child(
      div()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap_2()
        .child(heading(
          Icon::Wrench,
          palette.primary,
          t(cx, Text::HardwareChanges),
          cx,
        ))
        .child(
          Button::new("record-change")
            .outline()
            .small()
            .label(t(cx, Text::ChangeRecord))
            .on_click(open_change(changes, None, cx)),
        ),
    )
    .when(rows.is_empty(), |card| {
      card.child(note(t(cx, Text::HardwareChangesNone), cx))
    })
    .children(rows)
}

/// Days were recorded, but this machine reports no CPU temperature.
fn has_no_temperature(cooling: &Cooling) -> bool {
  !cooling.days.is_empty() && cooling.days.iter().all(|day| day.average.is_none())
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
    Level::Establishing { .. } if has_no_temperature(cooling) => (
      palette.muted_foreground,
      t(cx, Text::CoolingNoTemperature).to_owned(),
    ),
    Level::Establishing {
      qualifying_days,
      required_days,
    } => (
      palette.muted_foreground,
      // Nothing from before a change of the hardware is compared.
      match cooling.changes.list.last() {
        Some(change) => message::cooling_establishing_after_change(
          cx,
          day(change.date, cx),
          part_names(change, cx),
          qualifying_days,
          required_days,
        ),
        None => message::cooling_establishing(cx, qualifying_days, required_days),
      },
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
            .child(t(cx, Text::CoolingChecks)),
        )
        .children(checks.map(|check| note(format!("• {}", t(cx, check)), cx)))
        .child(note(t(cx, Text::CoolingDisclaimer), cx).max_w(relative(1.)))
    })
}

impl Render for CoolingView {
  fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
    // Windows does not report the pointer leaving the window as a move.
    let hover = self.hover.filter(|_| window.is_window_hovered());
    column(self.parts(hover, cx))
  }
}

#[cfg(test)]
mod tests {
  use gpui::TestAppContext;

  use super::*;
  use crate::{backend::demo, i18n::Language};

  #[gpui::test]
  fn the_answer_says_what_a_rise_was_compared_with(cx: &mut TestAppContext) {
    let mut cooling = demo::cooling();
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
