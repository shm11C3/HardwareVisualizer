//! How long records are kept, and from which day on.

use chrono::{Days, Local, NaiveDate};
use gpui::{
  App, Context, Empty, Entity, Focusable, IntoElement, ParentElement, Render,
  SharedString, Styled, Subscription, Window, div, prelude::*, px,
};
use gpui_component::{
  Sizable,
  input::{Input, InputEvent, InputState},
  radio::{Radio, RadioGroup},
};

use super::explained_row;
use crate::{
  backend::Backend,
  i18n::{Text, language, message, t},
  settings::{Settings, Values},
  ui::parts::note,
};

/// What 1.x accepts.
const LONGEST: u32 = 100_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kept {
  History,
  StorageHealth,
}

impl Kept {
  /// The periods to choose from, with `None` for ever.
  fn choices(self) -> &'static [Option<u32>] {
    match self {
      Self::History => &[Some(30), Some(90), Some(365), Some(1095), None],
      Self::StorageHealth => &[Some(183), Some(365), Some(1095), Some(1825)],
    }
  }

  fn label(self) -> Text {
    match self {
      Self::History => Text::Retention,
      Self::StorageHealth => Text::StorageHealthRetention,
    }
  }

  fn id(self) -> &'static str {
    match self {
      Self::History => "retention",
      Self::StorageHealth => "storage-health-retention",
    }
  }

  fn saved(self, values: &Values) -> Option<u32> {
    match self {
      Self::History => values.retention(),
      Self::StorageHealth => Some(values.core.storage_health.retention_days),
    }
  }

  fn save(self, days: Option<u32>, cx: &mut App) {
    Settings::update(cx, |values| match (self, days) {
      (Self::History, days) => values.set_retention(days),
      (Self::StorageHealth, Some(days)) => {
        values.core.storage_health.retention_days = days;
      }
      (Self::StorageHealth, None) => {}
    });
    Backend::get(cx).follow(&Settings::get(cx).values().core);
  }

  fn consequence(self, days: Option<u32>, cx: &App) -> String {
    let Some(days) = days else {
      return t(cx, Text::RetentionForever).to_owned();
    };
    let first = first_kept_day(Local::now().date_naive(), days);
    let first = first.format(language(cx).date_pattern());
    match self {
      Self::History => message::retention_deletes(cx, first),
      Self::StorageHealth => message::storage_health_retention_deletes(cx, first),
    }
  }
}

fn first_kept_day(today: NaiveDate, days: u32) -> NaiveDate {
  today
    .checked_sub_days(Days::new(days.into()))
    .unwrap_or(NaiveDate::MIN)
}

/// A number of days that can be saved, so that a half-typed one never is.
fn typed(text: &str) -> Option<u32> {
  let days = text.trim().parse().ok()?;
  (1..=LONGEST).contains(&days).then_some(days)
}

fn period(days: Option<u32>, cx: &App) -> SharedString {
  match days {
    None => t(cx, Text::Forever).to_owned(),
    Some(183) => message::months(cx, 6),
    Some(days) if days.is_multiple_of(365) => message::years(cx, days / 365),
    Some(days) => message::days(cx, days),
  }
  .into()
}

pub struct Retention {
  kept: Kept,
  /// "Custom" was chosen and nothing has been entered yet.
  is_typing: bool,
  field: Entity<InputState>,
  _entered: Subscription,
}

impl Retention {
  pub fn new(kept: Kept, window: &mut Window, cx: &mut Context<Self>) -> Self {
    let field = cx.new(|cx| {
      InputState::new(window, cx)
        .validate(|text, _| text.len() <= 6 && text.bytes().all(|b| b.is_ascii_digit()))
    });
    let entered =
      cx.subscribe_in(&field, window, |this, _, event: &InputEvent, window, cx| {
        if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
          this.enter(window, cx);
        }
      });
    let mut view = Self {
      kept,
      is_typing: false,
      field,
      _entered: entered,
    };
    view.show_saved(window, cx);
    view
  }

  fn saved(&self, cx: &App) -> Option<u32> {
    self.kept.saved(Settings::get(cx).values())
  }

  fn show_saved(&mut self, window: &mut Window, cx: &mut Context<Self>) {
    let days = self.saved(cx).map(|days| days.to_string());
    self.field.update(cx, |field, cx| {
      field.set_value(days.unwrap_or_default(), window, cx);
    });
  }

  fn choose(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
    match self.kept.choices().get(index) {
      Some(days) => {
        self.is_typing = false;
        self.kept.save(*days, cx);
      }
      None => {
        self.is_typing = true;
        self.show_saved(window, cx);
        self.field.focus_handle(cx).focus(window, cx);
        self
          .field
          .update(cx, |field, cx| field.select_all(window, cx));
      }
    }
    cx.notify();
  }

  /// Something that is not a period leaves the saved one as it is.
  fn enter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
    if let Some(days) = typed(&self.field.read(cx).value()) {
      self.kept.save(Some(days), cx);
    }
    self.is_typing = false;
    self.show_saved(window, cx);
    cx.notify();
  }
}

impl Render for Retention {
  fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
    let choices = self.kept.choices();
    let saved = self.saved(cx);
    let is_custom = self.is_typing || !choices.contains(&saved);
    let selected = choices
      .iter()
      .position(|days| !is_custom && *days == saved)
      .unwrap_or(choices.len());
    let labels =
      choices
        .iter()
        .map(|days| period(*days, cx))
        .chain([t(cx, Text::CustomPeriod).into()]);
    let control = RadioGroup::horizontal(self.kept.id())
      .selected_index(Some(selected))
      .children(labels.map(Radio::from))
      .on_change(
        cx.listener(|this, index: &usize, window, cx| this.choose(*index, window, cx)),
      );
    let field = is_custom.then(|| {
      div()
        .flex()
        .items_center()
        .gap_2()
        .w_full()
        .child(
          div().w(px(110.)).child(
            Input::new(&self.field)
              .small()
              .aria_label(t(cx, Text::CustomPeriodDays)),
          ),
        )
        .child(note(t(cx, Text::CustomPeriodDays), cx))
    });
    let hint = self.kept.consequence(saved, cx);
    explained_row(self.kept.label(), Some(hint.into()), Empty, cx)
      .child(div().w_full().child(control))
      .children(field)
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn only_a_period_that_can_be_kept_is_taken() {
    assert_eq!(typed("180"), Some(180));
    assert_eq!(typed("100000"), Some(LONGEST));
    for text in ["", "0", "100001", "1.5", "-3"] {
      assert_eq!(typed(text), None, "{text}");
    }
  }

  #[test]
  fn the_longest_period_has_a_first_day() {
    let today = NaiveDate::from_ymd_opt(2026, 12, 30).unwrap();
    let month = NaiveDate::from_ymd_opt(2026, 11, 30).unwrap();
    assert_eq!(first_kept_day(today, 30), month);
    assert!(first_kept_day(today, LONGEST) > NaiveDate::MIN);
  }
}
