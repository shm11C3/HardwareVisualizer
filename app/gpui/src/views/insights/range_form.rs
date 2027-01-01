//! Two dates with times, for a period the usual ones do not cover.

use chrono::{
  DateTime, Datelike, Duration, Local, MappedLocalTime, NaiveDate, NaiveDateTime,
  NaiveTime, TimeZone, Utc,
};
use gpui::{
  App, Context, Div, Entity, EventEmitter, Focusable, IntoElement, ParentElement, Render,
  SharedString, Styled, Subscription, Window, div, prelude::*, px,
};
use gpui_component::{
  Disableable, IconName, Sizable,
  button::Button,
  calendar::{Calendar, CalendarEvent, CalendarState},
  input::{Input, InputEvent, InputState},
  popover::Popover,
};

use super::hardware_change::{from_calendar, to_calendar};
use crate::{
  insights::history::{Period, RangeError, Selection},
  text::i18n::{Language, Text, language, message, t},
  ui::parts::{failure_note, note, opener},
};

/// The user entered a period.
pub struct Applied(pub Selection);

/// Which end of the period a field is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum End {
  Start,
  End,
}

impl End {
  fn label(self) -> Text {
    match self {
      Self::Start => Text::RangeStart,
      Self::End => Text::RangeEnd,
    }
  }
}

struct Field {
  text: Entity<InputState>,
  calendar: Entity<CalendarState>,
  is_open: bool,
}

pub struct RangeForm {
  start: Field,
  end: Field,
  failure: Option<SharedString>,
  /// The period the fields are about.
  selection: Selection,
  /// The fields have something that was not shown yet.
  is_edited: bool,
  _changed: [Subscription; 4],
}

impl EventEmitter<Applied> for RangeForm {}

impl RangeForm {
  pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
    let selection = Selection::Latest(Period::default());
    let range = selection.resolve(crate::clock::now());
    let (start, start_changed) = Self::field(End::Start, range.start, window, cx);
    let (end, end_changed) = Self::field(End::End, range.end, window, cx);
    let [[a, b], [c, d]] = [start_changed, end_changed];
    Self {
      start,
      end,
      failure: None,
      selection,
      is_edited: false,
      _changed: [a, b, c, d],
    }
  }

  /// Shows the period on screen. What the user is entering stays while only time
  /// passes, and is replaced when another period is chosen.
  pub fn follow(
    form: &Entity<Self>,
    selection: Selection,
    window: &mut Window,
    cx: &mut App,
  ) {
    let this = form.read(cx);
    let fields = [&this.start, &this.end];
    // An open calendar would leave the month the user went to.
    let is_used = fields
      .iter()
      .any(|field| field.is_open || field.text.focus_handle(cx).is_focused(window));
    if this.selection == selection && (this.is_edited || is_used) {
      return;
    }
    let range = selection.resolve(crate::clock::now());
    let pattern = pattern(language(cx));
    let times = [range.start, range.end].map(|time| time.with_timezone(&Local));
    let texts = times.map(|time| time.format(&pattern).to_string());
    let is_shown = (fields.iter().zip(&texts))
      .all(|(field, text)| field.text.read(cx).value() == *text);
    if this.selection == selection && is_shown {
      return;
    }
    let form = form.clone();
    // The fields cannot change while the screen is being drawn.
    window.defer(cx, move |window, cx| {
      form.update(cx, |this, cx| {
        this.selection = selection;
        this.is_edited = false;
        this.failure = None;
        for ((field, time), text) in
          [&this.start, &this.end].into_iter().zip(times).zip(texts)
        {
          (field.text).update(cx, |field, cx| field.set_value(text, window, cx));
          if let Some(date) = to_calendar(time.date_naive()) {
            (field.calendar)
              .update(cx, |calendar, cx| calendar.set_date(date, window, cx));
          }
        }
        cx.notify();
      });
    });
  }

  fn field(
    end: End,
    time: DateTime<Utc>,
    window: &mut Window,
    cx: &mut Context<Self>,
  ) -> (Field, [Subscription; 2]) {
    let time = time.with_timezone(&Local).naive_local();
    let shown = time.format(&pattern(language(cx))).to_string();
    let text = cx.new(|cx| InputState::new(window, cx).default_value(shown));
    let calendar = cx.new(|cx| {
      let mut calendar = CalendarState::new(window, cx);
      if let Some(date) = to_calendar(time.date()) {
        calendar.set_date(date, window, cx);
      }
      calendar
    });
    let typed = cx.subscribe_in(
      &text,
      window,
      move |this, _, event: &InputEvent, window, cx| match event {
        InputEvent::Change => this.typed(end, window, cx),
        InputEvent::PressEnter { .. } => this.apply(cx),
        _ => {}
      },
    );
    let picked = cx.subscribe_in(
      &calendar,
      window,
      move |this, _, CalendarEvent::Selected(date), window, cx| {
        this.at(end).is_open = false;
        if let Some(date) = date.start().and_then(from_calendar) {
          this.pick(end, date, window, cx);
        }
        cx.notify();
      },
    );
    let field = Field {
      text,
      calendar,
      is_open: false,
    };
    (field, [typed, picked])
  }

  fn at(&mut self, end: End) -> &mut Field {
    match end {
      End::Start => &mut self.start,
      End::End => &mut self.end,
    }
  }

  /// The calendar opens on the date that was typed.
  fn typed(&mut self, end: End, window: &mut Window, cx: &mut Context<Self>) {
    self.failure = None;
    self.is_edited = true;
    let field = self.at(end);
    let time = parse(&field.text.read(cx).value(), language(cx));
    if let Some(date) = time.and_then(|time| to_calendar(time.date())) {
      let calendar = field.calendar.clone();
      calendar.update(cx, |calendar, cx| calendar.set_date(date, window, cx));
    }
    cx.notify();
  }

  /// The calendar changes the date and keeps the time.
  fn pick(
    &mut self,
    end: End,
    date: NaiveDate,
    window: &mut Window,
    cx: &mut Context<Self>,
  ) {
    let language = language(cx);
    let text = self.at(end).text.clone();
    let time = parse(&text.read(cx).value(), language).map(|time| time.time());
    let picked = date.and_time(time.unwrap_or(NaiveTime::MIN));
    text.update(cx, |text, cx| {
      text.set_value(picked.format(&pattern(language)).to_string(), window, cx);
      text.focus_handle(cx).focus(window, cx);
    });
    self.failure = None;
    self.is_edited = true;
  }

  fn apply(&mut self, cx: &mut Context<Self>) {
    if !self.is_edited {
      return;
    }
    let time = |field: &Field| {
      let time = parse(&field.text.read(cx).value(), language(cx))?;
      Some(moment(time, |time| time.and_local_timezone(Local))?.with_timezone(&Utc))
    };
    let period = time(&self.start).zip(time(&self.end));
    let result =
      period.map(|(start, end)| Selection::between(start, end, crate::clock::now()));
    self.failure = match result {
      Some(Ok(selection)) => {
        self.is_edited = false;
        cx.emit(Applied(selection));
        None
      }
      Some(Err(RangeError::TooShort)) => Some(t(cx, Text::RangeTooShort).into()),
      Some(Err(RangeError::StartsTooLate)) => {
        Some(t(cx, Text::RangeStartsTooLate).into())
      }
      Some(Err(RangeError::InFuture)) => Some(t(cx, Text::RangeInFuture).into()),
      None => {
        let pattern = pattern(language(cx));
        let example = crate::clock::local_now().format(&pattern);
        Some(message::range_not_a_date(cx, example).into())
      }
    };
    cx.notify();
  }

  fn part(&self, end: End, cx: &mut Context<Self>) -> Div {
    let (field, id) = match end {
      End::Start => (&self.start, "range-start"),
      End::End => (&self.end, "range-end"),
    };
    let view = cx.weak_entity();
    let calendar = field.calendar.clone();
    let picker = Popover::new(id)
      .open(field.is_open)
      .on_open_change(move |is_open, _, cx| {
        let _ = view.update(cx, |this, cx| {
          this.at(end).is_open = *is_open;
          cx.notify();
        });
      })
      .trigger(opener(
        Button::new((id, 1_usize))
          .outline()
          .small()
          .icon(IconName::Calendar)
          .accessibility_label(t(cx, Text::ChangeOpenCalendar)),
      ))
      .content(move |_, _, _| Calendar::new(&calendar).border_0().p_0());
    let label = t(cx, end.label());
    div()
      .flex()
      .items_center()
      .gap_2()
      .child(note(label, cx))
      .child(
        div()
          .w(px(170.))
          .child(Input::new(&field.text).small().aria_label(label)),
      )
      .child(picker)
  }
}

fn pattern(language: Language) -> String {
  format!("{} %H:%M", language.date_pattern())
}

/// The first of the two moments when the clock is set back, and the next one that
/// exists when it is set forward.
fn moment<Zone: TimeZone>(
  time: NaiveDateTime,
  resolve: impl Fn(NaiveDateTime) -> MappedLocalTime<DateTime<Zone>>,
) -> Option<DateTime<Zone>> {
  const LONGEST_GAP_MINUTES: i64 = 180;
  (0..=LONGEST_GAP_MINUTES)
    .find_map(|minutes| resolve(time + Duration::minutes(minutes)).earliest())
}

fn parse(text: &str, language: Language) -> Option<NaiveDateTime> {
  // The form that sorts is read in every language.
  [&pattern(language), "%Y-%m-%d %H:%M"]
    .into_iter()
    .find_map(|pattern| NaiveDateTime::parse_from_str(text.trim(), pattern).ok())
    // A year of two digits is read as one of the first century.
    .filter(|time| time.year() >= 1970)
}

impl Render for RangeForm {
  fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
    let zone = crate::clock::local_now().format("UTC%:z").to_string();
    let parts = [End::Start, End::End].map(|end| self.part(end, cx));
    div()
      .flex()
      .flex_wrap()
      .items_center()
      .gap_3()
      .children(parts)
      .child(
        Button::new("apply-range")
          .outline()
          .small()
          .disabled(!self.is_edited)
          .label(t(cx, Text::RangeApply))
          .on_click(cx.listener(|this, _, _, cx| this.apply(cx))),
      )
      .children(if let Some(failure) = &self.failure {
        Some(failure_note("range-failure", failure.clone(), cx).into_any_element())
      } else {
        // Only of use while entering a time, and a line more in a narrow window.
        (self.is_edited)
          .then(|| note(message::range_time_zone(cx, zone), cx).into_any_element())
      })
  }
}

#[cfg(test)]
mod tests {
  use chrono::Timelike;

  use super::*;

  #[test]
  fn a_shown_time_can_be_read_again() {
    let time = NaiveDate::from_ymd_opt(2026, 12, 5)
      .and_then(|date| date.and_hms_opt(7, 30, 0))
      .unwrap();
    for language in Language::ALL {
      let shown = time.format(&pattern(*language)).to_string();
      assert_eq!(parse(&format!(" {shown} "), *language), Some(time));
    }
    assert_eq!(parse("2026-12-05 07:30", Language::Ja), Some(time));
    assert_eq!(parse("tomorrow", Language::En), None);
    assert_eq!(parse("26-12-05 07:30", Language::En), None);
  }

  #[test]
  fn a_time_that_the_clock_skips_is_the_next_one() {
    let time = |hour, minute| {
      let date = NaiveDate::from_ymd_opt(2026, 3, 29).unwrap();
      date.and_hms_opt(hour, minute, 0).unwrap()
    };
    let zone = |time: NaiveDateTime| {
      if time.time().hour() == 2 {
        MappedLocalTime::None
      } else {
        time.and_local_timezone(Utc)
      }
    };
    assert_eq!(moment(time(1, 30), zone), Some(time(1, 30).and_utc()));
    assert_eq!(moment(time(2, 30), zone), Some(time(3, 0).and_utc()));
  }
}
