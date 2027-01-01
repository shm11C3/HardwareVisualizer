//! The dialog that records, edits or deletes one hardware change.

use std::{collections::BTreeSet, rc::Rc};

use chrono::{Datelike, NaiveDate, NaiveTime};
use gpui::{
  App, Context, Div, Entity, Focusable, FontWeight, IntoElement, ParentElement, Render,
  Styled, Subscription, Window, div, prelude::*, px,
};
use gpui_component::{
  Disableable, IconName, Sizable, WindowExt,
  button::{Button, ButtonVariants},
  calendar::{Calendar, CalendarEvent, CalendarState, Matcher},
  checkbox::Checkbox,
  dialog::DialogId,
  input::{
    IndentInline, Input, InputEvent, InputState, OutdentInline, Textarea, TextareaState,
  },
  popover::Popover,
};
use hardviz_persistence::hardware_change::{
  HardwareChange, HardwareChangePart, HardwareChangeParts, HardwareChangeRejection,
  current_recordable_dates,
};
use jiff::civil;

use super::day_chart::{DayChart, Picked};
use crate::{
  appearance::theme::Palette,
  backend::Backend,
  insights::hardware_changes::{AfterDelete, Edit, HardwareChanges, OnDate},
  text::i18n::{Text, language, message, t},
  ui::{
    label::label,
    parts::{failure_note, note, opener},
  },
};

const TIME_PATTERN: &str = "%H:%M";

pub fn part_name(part: HardwareChangePart) -> Text {
  match part {
    HardwareChangePart::Cpu => Text::PartCpu,
    HardwareChangePart::Motherboard => Text::PartMotherboard,
    HardwareChangePart::Cooler => Text::PartCooler,
    HardwareChangePart::ThermalPaste => Text::PartThermalPaste,
    HardwareChangePart::Fan => Text::PartFan,
    HardwareChangePart::Case => Text::PartCase,
    HardwareChangePart::Other => Text::PartOther,
  }
}

pub fn part_names(change: &HardwareChange, cx: &App) -> String {
  let names: Vec<_> = change
    .parts
    .iter()
    .map(|part| t(cx, part_name(part)))
    .collect();
  names.join(", ")
}

/// The date, with the time if it is known.
pub fn when(change: &HardwareChange, cx: &App) -> String {
  let date = change.date.format(language(cx).date_pattern());
  match change.time {
    Some(time) => format!("{date} {}", time.format(TIME_PATTERN)),
    None => date.to_string(),
  }
}

/// What the dialog opens with.
#[derive(Debug, Clone)]
pub enum Subject {
  New,
  /// A new change at a time that was picked, or only on a day.
  On(NaiveDate, Option<NaiveTime>),
  /// A new change that is filled in as far as the app knows it.
  Suggested(HardwareChange),
  Edit(HardwareChange),
}

/// `on_saved` runs after something was written.
pub fn open(
  changes: HardwareChanges,
  subject: Subject,
  on_saved: impl Fn(&mut App) + 'static,
  window: &mut Window,
  cx: &mut App,
) {
  let form =
    cx.new(|cx| ChangeForm::new(changes, subject, Rc::new(on_saved), window, cx));
  let shown = form.clone();
  let dialog = window.open_dialog(cx, move |dialog, _, cx| {
    let title = if shown.read(cx).original.is_some() {
      Text::ChangeEditTitle
    } else {
      Text::ChangeRecord
    };
    dialog.title(t(cx, title)).w(px(480.)).child(shown.clone())
  });
  form.update(cx, |form, cx| {
    form.dialog = Some(dialog);
    form.date_field.focus_handle(cx).focus(window, cx);
    // So that typing a date replaces the one that is filled in.
    let field = form.date_field.clone();
    field.update(cx, |field, cx| field.select_all(window, cx));
  });
}

struct ChangeForm {
  changes: HardwareChanges,
  original: Option<HardwareChange>,
  /// The time that was picked before the dialog opened, and its day.
  picked: Option<(NaiveDate, NaiveTime)>,
  suggested_note: Option<String>,
  on_saved: Rc<dyn Fn(&mut App)>,
  dialog: Option<DialogId>,

  date_field: Entity<InputState>,
  time_field: Entity<InputState>,
  /// The time that was filled in for the user, like `filled_note`.
  filled_time: String,
  calendar: Entity<CalendarState>,
  is_calendar_open: bool,
  day_chart: Entity<DayChart>,
  parts: BTreeSet<HardwareChangePart>,
  note_field: Entity<TextareaState>,
  /// The note that was filled in for the user. Anything else is their own.
  filled_note: String,

  is_writing: bool,
  is_confirming: bool,
  failure: Option<Text>,
  _changed: [Subscription; 4],
}

impl ChangeForm {
  fn new(
    changes: HardwareChanges,
    subject: Subject,
    on_saved: Rc<dyn Fn(&mut App)>,
    window: &mut Window,
    cx: &mut Context<Self>,
  ) -> Self {
    let date_field = cx.new(|cx| InputState::new(window, cx));
    let time_field = cx.new(|cx| InputState::new(window, cx).placeholder("14:30"));
    let calendar = cx.new(|cx| {
      let dates = current_recordable_dates();
      // Changes that are too old to be recorded today can still be opened.
      let first = changes.list.first().map(|change| change.date);
      let first = first.map_or(*dates.start(), |date| date.min(*dates.start()));
      let years = (first.year(), dates.end().year() + 1);
      CalendarState::new(window, cx)
        .year_range(years)
        .disabled_matcher(Matcher::interval(
          to_calendar(first),
          to_calendar(*dates.end()),
        ))
    });
    let note_field = cx.new(|cx| {
      TextareaState::new(window, cx)
        .rows(2)
        .placeholder(t(cx, Text::ChangeNoteExample))
    });
    let typed = cx.subscribe_in(
      &date_field,
      window,
      |this, _, event: &InputEvent, window, cx| match event {
        InputEvent::Change => this.date_changed(window, cx),
        InputEvent::PressEnter { .. } => this.save(window, cx),
        _ => {}
      },
    );
    let time_typed = cx.subscribe_in(
      &time_field,
      window,
      |this, _, event: &InputEvent, window, cx| match event {
        InputEvent::Change => this.time_changed(cx),
        InputEvent::PressEnter { .. } => this.save(window, cx),
        _ => {}
      },
    );
    let picked = cx.subscribe_in(
      &calendar,
      window,
      |this, _, CalendarEvent::Selected(date), window, cx| {
        this.is_calendar_open = false;
        if let Some(date) = date.start().and_then(from_calendar) {
          this.show_date(date, window, cx);
          this.date_changed(window, cx);
        }
        this.date_field.focus_handle(cx).focus(window, cx);
      },
    );
    let day_chart = cx.new(|_| DayChart::default());
    let time_picked =
      cx.subscribe_in(&day_chart, window, |this, _, Picked(time), window, cx| {
        this.show_time(Some(*time), window, cx);
        this.time_changed(cx);
      });
    let mut form = Self {
      changes,
      original: None,
      picked: None,
      suggested_note: None,
      on_saved,
      dialog: None,
      date_field,
      time_field,
      filled_time: String::new(),
      calendar,
      is_calendar_open: false,
      day_chart,
      parts: BTreeSet::new(),
      note_field,
      filled_note: String::new(),
      is_writing: false,
      is_confirming: false,
      failure: None,
      _changed: [typed, time_typed, time_picked, picked],
    };
    match subject {
      Subject::New => form.load(None, window, cx),
      Subject::On(date, time) => {
        form.picked = time.map(|time| (date, time));
        form.load(None, window, cx);
        form.show_date(date, window, cx);
        form.date_changed(window, cx);
      }
      Subject::Suggested(change) => {
        form.picked = change.time.map(|time| (change.date, time));
        form.suggested_note = change.note;
        form.load(None, window, cx);
        form.parts = change.parts.iter().collect();
        form.show_date(change.date, window, cx);
        form.date_changed(window, cx);
      }
      Subject::Edit(change) => form.load(Some(change), window, cx),
    }
    form
  }

  fn load(
    &mut self,
    original: Option<HardwareChange>,
    window: &mut Window,
    cx: &mut Context<Self>,
  ) {
    let date = original
      .as_ref()
      .map_or(crate::clock::local_now().date_naive(), |change| change.date);
    self.parts = original
      .iter()
      .flat_map(|change| change.parts.iter())
      .collect();
    let note = original.as_ref().and_then(|change| change.note.clone());
    let time = original.as_ref().and_then(|change| change.time);
    self.original = original;
    self.fill_note(note.unwrap_or_default(), window, cx);
    self.fill_time(time, window, cx);
    self.show_date(date, window, cx);
    self.date_changed(window, cx);
  }

  fn fill_note(&mut self, note: String, window: &mut Window, cx: &mut Context<Self>) {
    self.filled_note.clone_from(&note);
    self
      .note_field
      .update(cx, |field, cx| field.set_value(note, window, cx));
  }

  fn fill_time(
    &mut self,
    time: Option<NaiveTime>,
    window: &mut Window,
    cx: &mut Context<Self>,
  ) {
    self.show_time(time, window, cx);
    self.filled_time = self.time_field.read(cx).value().to_string();
  }

  fn show_time(
    &mut self,
    time: Option<NaiveTime>,
    window: &mut Window,
    cx: &mut Context<Self>,
  ) {
    let text = time.map(|time| time.format(TIME_PATTERN).to_string());
    self.time_field.update(cx, |field, cx| {
      field.set_value(text.unwrap_or_default(), window, cx);
    });
  }

  fn time_changed(&mut self, cx: &mut Context<Self>) {
    self.failure = None;
    let time = self.time(cx).ok().flatten();
    self.day_chart.update(cx, |chart, cx| chart.mark(time, cx));
    cx.notify();
  }

  fn show_date(&mut self, date: NaiveDate, window: &mut Window, cx: &mut Context<Self>) {
    let text = date.format(language(cx).date_pattern()).to_string();
    self
      .date_field
      .update(cx, |field, cx| field.set_value(text, window, cx));
  }

  /// `None` while what is typed is not a date.
  fn date(&self, cx: &App) -> Option<NaiveDate> {
    let text = self.date_field.read(cx).value();
    NaiveDate::parse_from_str(text.trim(), language(cx).date_pattern()).ok()
  }

  /// The time, `None` where it is left empty, or why it cannot be saved.
  fn time(&self, cx: &App) -> Result<Option<NaiveTime>, Text> {
    let text = self.time_field.read(cx).value();
    let text = text.trim();
    if text.is_empty() {
      return Ok(None);
    }
    let time = NaiveTime::parse_from_str(text, TIME_PATTERN)
      .map_err(|_| Text::ChangeTimeInvalid)?;
    let moment = self.date(cx).map(|date| date.and_time(time));
    if moment.is_some_and(|moment| moment > crate::clock::local_now().naive_local()) {
      return Err(Text::ChangeTimeInFuture);
    }
    Ok(Some(time))
  }

  fn on_date(&self, cx: &App) -> OnDate<'_> {
    let original = self.original.as_ref().map(|change| change.date);
    self.date(cx).map_or(OnDate::OutOfRange(None), |date| {
      self.changes.check(date, original)
    })
  }

  fn date_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
    self.failure = None;
    if let Some(date) = self.date(cx).and_then(to_calendar) {
      self
        .calendar
        .update(cx, |calendar, cx| calendar.set_date(date, window, cx));
    }
    // Saving replaces the note and the time of a change that this one is added
    // to, so they are shown and kept unless the user writes others.
    if self.original.is_none() {
      let picked = self.picked.filter(|(day, _)| self.date(cx) == Some(*day));
      let picked = picked.map(|(_, time)| time);
      let (note, time) = match self.on_date(cx) {
        OnDate::Adds(change) => (change.note.clone(), change.time.or(picked)),
        _ => (self.suggested_note.clone(), picked),
      };
      if self.note_field.read(cx).value() == self.filled_note {
        self.fill_note(note.unwrap_or_default(), window, cx);
      }
      if self.time_field.read(cx).value() == self.filled_time {
        self.fill_time(time, window, cx);
      }
    }
    let day = match self.on_date(cx) {
      OnDate::OutOfRange(_) => None,
      _ => self.date(cx),
    };
    self.day_chart.update(cx, |chart, cx| chart.show(day, cx));
    self.time_changed(cx);
  }

  /// The note that saving would replace without the user having seen it.
  fn replaced_note(&self, cx: &App) -> Option<&str> {
    match self.on_date(cx) {
      OnDate::Adds(change) => change
        .note
        .as_deref()
        .filter(|note| *note != self.filled_note),
      _ => None,
    }
  }

  /// What would be saved, if it can be.
  fn entered(&self, cx: &App) -> Option<HardwareChange> {
    let already = match self.on_date(cx) {
      OnDate::Free => None,
      OnDate::Adds(change) => Some(&change.parts),
      OnDate::Taken(_) | OnDate::OutOfRange(_) => return None,
    };
    let parts = already.into_iter().flat_map(HardwareChangeParts::iter);
    let parts = HardwareChangeParts::new(self.parts.iter().copied().chain(parts))?;
    let note = self.note_field.read(cx).value().to_string();
    let change = HardwareChange::new(self.date(cx)?, parts, Some(note));
    Some(change.at(self.time(cx).ok()?))
  }

  fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
    let Some(change) = self.entered(cx) else {
      return;
    };
    let edit = match &self.original {
      Some(original) => Edit::Replace(original.date, change),
      None => Edit::Record(change),
    };
    self.write(edit, Text::ChangeSaveFailed, window, cx);
  }

  fn write(
    &mut self,
    edit: Edit,
    failure: Text,
    window: &mut Window,
    cx: &mut Context<Self>,
  ) {
    if self.is_writing {
      return;
    }
    self.is_writing = true;
    self.failure = None;
    cx.notify();
    let write = Backend::get(cx).edit_hardware_changes(edit);
    let on_saved = self.on_saved.clone();
    cx.spawn_in(window, async move |this, cx| {
      let result = write.settle().await;
      // Also when the dialog was closed in the meantime.
      if let Ok(Ok(())) = result {
        let _ = cx.update(|_, cx| on_saved(cx));
      }
      let _ = this.update_in(cx, |this, window, cx| {
        this.is_writing = false;
        this.is_confirming = false;
        this.failure = match result {
          Ok(Ok(())) => {
            if let Some(dialog) = this.dialog {
              window.close_dialog_by_id(dialog, cx);
            }
            None
          }
          Ok(Err(HardwareChangeRejection::NotFound)) => Some(Text::ChangeNotFound),
          Ok(Err(rejection)) => {
            tracing::warn!(%rejection, "the hardware change was refused");
            Some(failure)
          }
          Err(error) => {
            tracing::error!(%error, "the hardware change was not written");
            Some(failure)
          }
        };
        cx.notify();
      });
    })
    .detach();
  }

  fn date_message(&self, cx: &App) -> Option<Div> {
    let pattern = language(cx).date_pattern();
    let palette = Palette::get(cx);
    let (text, is_error) = match self.on_date(cx) {
      OnDate::Free => return None,
      OnDate::Adds(change) => {
        let names = part_names(change, cx);
        let text = message::change_adds_to_existing(cx, when(change, cx), names);
        (text, false)
      }
      OnDate::Taken(change) => {
        let names = part_names(change, cx);
        let text = message::change_date_taken(cx, when(change, cx), names);
        (text, true)
      }
      OnDate::OutOfRange(_) => {
        let dates = current_recordable_dates();
        let (first, last) = (dates.start().format(pattern), dates.end().format(pattern));
        (message::change_date_out_of_range(cx, first, last), true)
      }
    };
    Some(note(text, cx).when(is_error, |note| note.text_color(palette.danger)))
  }

  fn date_part(&self, cx: &mut Context<Self>) -> Div {
    let existing = match self.on_date(cx) {
      OnDate::Adds(change) | OnDate::OutOfRange(Some(change))
        if self.original.is_none() =>
      {
        Some(change.clone())
      }
      _ => None,
    };
    let view = cx.weak_entity();
    let calendar = self.calendar.clone();
    let picker = Popover::new("change-calendar")
      .open(self.is_calendar_open)
      .on_open_change(move |is_open, _, cx| {
        let _ = view.update(cx, |this, cx| {
          this.is_calendar_open = *is_open;
          cx.notify();
        });
      })
      .trigger(opener(
        Button::new("open-calendar")
          .outline()
          .icon(IconName::Calendar)
          .accessibility_label(t(cx, Text::ChangeOpenCalendar)),
      ))
      .content(move |_, _, _| Calendar::new(&calendar).border_0().p_0());
    let date = part(Text::ChangeDate, cx).child(
      div()
        .flex()
        .gap_2()
        .child(
          div()
            .w(px(160.))
            .child(Input::new(&self.date_field).aria_label(t(cx, Text::ChangeDate))),
        )
        .child(picker),
    );
    let time = part(Text::ChangeTime, cx).child(
      div()
        .w(px(100.))
        .child(Input::new(&self.time_field).aria_label(t(cx, Text::ChangeTime))),
    );
    let time_note = match self.time(cx) {
      Ok(_) => note(t(cx, Text::ChangeTimeHint), cx),
      Err(problem) => note(t(cx, problem), cx).text_color(Palette::get(cx).danger),
    };
    div()
      .flex()
      .flex_col()
      .gap_2()
      .child(div().flex().flex_wrap().gap_4().child(date).child(time))
      .children(self.date_message(cx))
      .children(existing.map(|change| {
        div().flex().child(
          Button::new("edit-existing-change")
            .link()
            .small()
            .label(t(cx, Text::ChangeEditExisting))
            .on_click(cx.listener(move |this, _, window, cx| {
              this.load(Some(change.clone()), window, cx);
            })),
        )
      }))
      .child(time_note)
      .child(self.day_chart.clone())
  }

  fn parts_part(&self, cx: &mut Context<Self>) -> Div {
    let already: BTreeSet<_> = match self.on_date(cx) {
      OnDate::Adds(change) => change.parts.iter().collect(),
      _ => BTreeSet::new(),
    };
    let boxes = HardwareChangePart::ALL.into_iter().map(|part| {
      let is_kept = already.contains(&part);
      div().w(px(200.)).child(
        Checkbox::new(part.key())
          .label(t(cx, part_name(part)))
          .checked(is_kept || self.parts.contains(&part))
          .disabled(is_kept)
          .on_change(cx.listener(move |this, checked: &bool, _, cx| {
            if *checked {
              this.parts.insert(part);
            } else {
              this.parts.remove(&part);
            }
            this.failure = None;
            cx.notify();
          })),
      )
    });
    part(Text::ChangeParts, cx)
      .child(div().flex().flex_wrap().gap_2().children(boxes))
      .child(note(t(cx, Text::ChangePartsHint), cx))
  }

  fn buttons(&self, cx: &mut Context<Self>) -> Div {
    let delete = self.original.is_some().then(|| {
      Button::new("delete-change")
        .danger()
        .label(t(cx, Text::ChangeDelete))
        .disabled(self.is_writing)
        .on_click(cx.listener(|this, _, _, cx| {
          this.is_confirming = true;
          cx.notify();
        }))
    });
    let can_save = !self.is_writing && self.entered(cx).is_some();
    div()
      .flex()
      .flex_wrap()
      .gap_2()
      .children(delete)
      .child(div().flex_1())
      .child(
        Button::new("cancel-change")
          .outline()
          .label(t(cx, Text::Cancel))
          .on_click(|_, window, cx| window.close_dialog(cx)),
      )
      .child(
        Button::new("save-change")
          .primary()
          .label(t(cx, Text::Save))
          .disabled(!can_save)
          .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
      )
  }

  fn confirmation(&self, date: NaiveDate, cx: &mut Context<Self>) -> Div {
    let pattern = language(cx).date_pattern();
    let consequence = match self.changes.after_delete(date) {
      AfterDelete::EarlierBaseline(Some((first, last))) => {
        message::change_delete_baseline(cx, first.format(pattern), last.format(pattern))
      }
      AfterDelete::EarlierBaseline(None) => {
        t(cx, Text::ChangeDeleteNoBaseline).to_owned()
      }
      AfterDelete::SameBaseline => t(cx, Text::ChangeDeleteEarlier).to_owned(),
    };
    div()
      .flex()
      .flex_col()
      .gap_3()
      .p_3()
      .rounded(px(8.))
      .border_1()
      .border_color(Palette::get(cx).danger.opacity(0.4))
      .child(
        div()
          .text_size(px(14.))
          .child(label(message::change_delete_confirm(
            cx,
            date.format(pattern),
          ))),
      )
      .child(note(consequence, cx))
      .child(
        div()
          .flex()
          .justify_end()
          .gap_2()
          .child(
            Button::new("keep-change")
              .outline()
              .label(t(cx, Text::Cancel))
              .disabled(self.is_writing)
              .on_click(cx.listener(|this, _, _, cx| {
                this.is_confirming = false;
                cx.notify();
              })),
          )
          .child(
            Button::new("delete-change-now")
              .danger()
              .label(t(cx, Text::Delete))
              .disabled(self.is_writing)
              .on_click(cx.listener(move |this, _, window, cx| {
                this.write(Edit::Delete(date), Text::ChangeDeleteFailed, window, cx);
              })),
          ),
      )
  }
}

impl Render for ChangeForm {
  fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
    let deleted = self.original.as_ref().filter(|_| self.is_confirming);
    let end = match deleted.map(|change| change.date) {
      Some(date) => self.confirmation(date, cx),
      None => self.buttons(cx),
    };
    div()
      .flex()
      .flex_col()
      .gap_4()
      .child(note(t(cx, Text::ChangeConsequence), cx))
      .child(self.date_part(cx))
      .child(self.parts_part(cx))
      .child(
        part(Text::ChangeNote, cx)
          .child(
            // The field would put a tab into the note, and the keyboard could not
            // get to the buttons below it.
            div()
              .capture_action(|_: &IndentInline, window, cx| {
                window.focus_next(cx);
                cx.stop_propagation();
              })
              .capture_action(|_: &OutdentInline, window, cx| {
                window.focus_prev(cx);
                cx.stop_propagation();
              })
              .child(Textarea::new(&self.note_field).aria_label(t(cx, Text::ChangeNote))),
          )
          .children(
            self
              .replaced_note(cx)
              .map(|text| note(message::change_note_replaced(cx, text), cx)),
          ),
      )
      .children(
        self
          .failure
          .map(|failure| failure_note("change-failure", t(cx, failure), cx)),
      )
      .child(end)
  }
}

fn part(name: Text, cx: &App) -> Div {
  div().flex().flex_col().gap_2().child(
    div()
      .text_size(px(14.))
      .font_weight(FontWeight::MEDIUM)
      .child(label(t(cx, name))),
  )
}

pub(super) fn to_calendar(date: NaiveDate) -> Option<civil::Date> {
  civil::Date::new(
    date.year().try_into().ok()?,
    date.month().try_into().ok()?,
    date.day().try_into().ok()?,
  )
  .ok()
}

pub(super) fn from_calendar(date: civil::Date) -> Option<NaiveDate> {
  NaiveDate::from_ymd_opt(
    date.year().into(),
    date.month().try_into().ok()?,
    date.day().try_into().ok()?,
  )
}

#[cfg(test)]
mod tests {
  use chrono::Days;
  use gpui::TestAppContext;

  use super::*;
  use crate::{saved::settings::Settings, views::tests::launch};

  #[test]
  fn a_date_survives_the_calendar() {
    let date = NaiveDate::from_ymd_opt(2024, 2, 29).unwrap();
    assert_eq!(to_calendar(date).and_then(from_calendar), Some(date));
  }

  /// The dialog on a machine with a cooler changed two days ago and nothing else,
  /// to record a change or to edit one from yesterday.
  fn form(
    is_new: bool,
    cx: &mut TestAppContext,
  ) -> (gpui::AnyWindowHandle, Entity<ChangeForm>) {
    launch(Settings::in_memory(), None, false, cx);
    let change = |days, part, note: &str| {
      let parts = HardwareChangeParts::new([part]).unwrap();
      HardwareChange::new(day(days), parts, Some(note.into()))
    };
    let cooler = change(2, HardwareChangePart::Cooler, "NH-D15");
    let fans = change(1, HardwareChangePart::Fan, "Two more");
    let mut changes = HardwareChanges {
      list: vec![cooler],
      periods: Vec::new(),
    };
    let subject = if is_new {
      Subject::New
    } else {
      changes.list.push(fans.clone());
      Subject::Edit(fans)
    };
    let window = cx.windows()[0];
    let form = cx.update_window(window, |_, window, cx| {
      cx.new(|cx| ChangeForm::new(changes, subject, Rc::new(|_| {}), window, cx))
    });
    (window, form.unwrap())
  }

  fn day(days_ago: u64) -> NaiveDate {
    crate::clock::local_now().date_naive() - Days::new(days_ago)
  }

  /// Saving replaces the note of the change it adds to, so losing one takes the
  /// user's own words.
  #[gpui::test]
  fn a_note_is_never_replaced_unseen(cx: &mut TestAppContext) {
    let (window, form) = form(true, cx);
    let choose = |days, cx: &mut TestAppContext| {
      let chosen = cx.update_window(window, |_, window, cx| {
        form.update(cx, |form, cx| {
          form.show_date(day(days), window, cx);
          form.date_changed(window, cx);
        });
      });
      chosen.unwrap();
    };
    let note = |cx: &mut TestAppContext| {
      form.read_with(cx, |form, cx| form.note_field.read(cx).value().to_string())
    };
    let replaced = |cx: &mut TestAppContext| {
      form.read_with(cx, |form, cx| form.replaced_note(cx).map(str::to_owned))
    };
    assert_eq!(note(cx), "");
    choose(2, cx);
    assert_eq!((note(cx), replaced(cx)), ("NH-D15".into(), None));
    // The new change is added to the parts that are there.
    let parts = form.update(cx, |form, cx| {
      form.parts.insert(HardwareChangePart::Case);
      form.entered(cx).unwrap().parts.iter().collect::<Vec<_>>()
    });
    assert_eq!(parts.len(), 2);
    choose(1, cx);
    assert_eq!((note(cx), replaced(cx)), (String::new(), None));

    let typed = cx.update_window(window, |_, window, cx| {
      form.update(cx, |form, cx| {
        let field = form.note_field.clone();
        field.update(cx, |field, cx| field.set_value("Mine", window, cx));
      });
    });
    typed.unwrap();
    choose(2, cx);
    assert_eq!(
      (note(cx), replaced(cx)),
      ("Mine".into(), Some("NH-D15".into()))
    );
  }

  #[gpui::test]
  fn an_edited_change_keeps_its_note_and_moves_onto_no_other(cx: &mut TestAppContext) {
    let (window, form) = form(false, cx);
    let mut entered = |days| {
      let entered = cx.update_window(window, |_, window, cx| {
        form.update(cx, |form, cx| {
          form.show_date(day(days), window, cx);
          form.date_changed(window, cx);
          form.entered(cx)
        })
      });
      entered.unwrap().and_then(|change| change.note)
    };
    assert_eq!(entered(1), Some("Two more".into()));
    assert_eq!(entered(3), Some("Two more".into()));
    assert_eq!(entered(2), None);
  }

  #[gpui::test]
  fn a_date_that_is_not_free_says_so(cx: &mut TestAppContext) {
    let (window, form) = form(true, cx);
    let mut says_something = |date| {
      let message = cx.update_window(window, |_, window, cx| {
        form.update(cx, |form, cx| {
          form.show_date(date, window, cx);
          form.date_message(cx).is_some()
        })
      });
      message.unwrap()
    };
    assert!(!says_something(day(1)));
    assert!(says_something(day(2)));
    assert!(says_something(NaiveDate::from_ymd_opt(1990, 1, 1).unwrap()));
    let both = [HardwareChangePart::Cpu, HardwareChangePart::Case];
    let both = HardwareChange::new(day(1), HardwareChangeParts::new(both).unwrap(), None);
    assert_eq!(cx.read(|cx| part_names(&both, cx)), "CPU, Case");
  }
}
