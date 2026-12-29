//! What the recorded history says. Each tab is a view of its own that reads only
//! while it is on screen.

mod activity;
mod cooling;
mod history;
mod storage;

use activity::ActivityView;
use chrono::{DateTime, Local, TimeZone, Utc};
use cooling::CoolingView;
use gpui::{
  AnyElement, Context, Div, Entity, EventEmitter, IntoElement, ParentElement, Render,
  SharedString, Styled, Window, div, prelude::*,
};
use gpui_component::scroll::ScrollableElement;
use history::HistoryView;
use storage::StorageView;

use crate::{
  history::Range,
  i18n::{Language, Text, t},
  live::Live,
  settings::TemperatureUnit,
  ui::{
    chart::Axis,
    icon::Icon,
    parts::{screen_title, segmented},
  },
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tab {
  History,
  Activity,
  Storage,
  Cooling,
}

impl Tab {
  const ALL: [Self; 4] = [Self::History, Self::Activity, Self::Storage, Self::Cooling];

  fn label(self) -> Text {
    match self {
      Self::History => Text::History,
      Self::Activity => Text::Activity,
      Self::Storage => Text::Storage,
      Self::Cooling => Text::Cooling,
    }
  }
}

/// A tab asks to see the graphs of one time.
pub struct ShowHistory {
  pub start: DateTime<Utc>,
  pub end: DateTime<Utc>,
  pub gpu: Option<String>,
}

impl EventEmitter<ShowHistory> for ActivityView {}

pub struct Insights {
  tab: Tab,
  is_visible: bool,
  history: Entity<HistoryView>,
  activity: Entity<ActivityView>,
  storage: Entity<StorageView>,
  cooling: Entity<CoolingView>,
}

impl Insights {
  pub fn new(live: Entity<Live>, window: &mut Window, cx: &mut Context<Self>) -> Self {
    let activity = cx.new(ActivityView::new);
    cx.subscribe(&activity, |this, _, request: &ShowHistory, cx| {
      this.history.update(cx, |history, cx| {
        history.show(request.start, request.end, request.gpu.clone(), cx);
      });
      this.open(Tab::History, cx);
    })
    .detach();
    Self {
      tab: Tab::History,
      is_visible: false,
      history: cx.new(|cx| HistoryView::new(live, window, cx)),
      activity,
      storage: cx.new(StorageView::new),
      cooling: cx.new(CoolingView::new),
    }
  }

  pub fn set_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
    if self.is_visible != visible {
      self.is_visible = visible;
      self.sync_visibility(cx);
    }
  }

  fn open(&mut self, tab: Tab, cx: &mut Context<Self>) {
    if self.tab != tab {
      self.tab = tab;
      self.sync_visibility(cx);
      cx.notify();
    }
  }

  fn sync_visibility(&self, cx: &mut Context<Self>) {
    let shows = |tab| self.is_visible && self.tab == tab;
    self
      .history
      .update(cx, |view, cx| view.set_visible(shows(Tab::History), cx));
    self
      .activity
      .update(cx, |view, cx| view.set_visible(shows(Tab::Activity), cx));
    self
      .storage
      .update(cx, |view, cx| view.set_visible(shows(Tab::Storage), cx));
    self
      .cooling
      .update(cx, |view, cx| view.set_visible(shows(Tab::Cooling), cx));
  }
}

/// The blocks of a tab, one below the other.
fn column(parts: Vec<AnyElement>) -> Div {
  div().flex().flex_col().flex_none().gap_3().children(parts)
}

fn temperature_axis(unit: TemperatureUnit) -> Axis {
  let maximum = match unit {
    TemperatureUnit::Celsius => 100.,
    TemperatureUnit::Fahrenheit => 220.,
  };
  Axis::from_zero(maximum, |value| format!("{value:.0}°"))
}

/// A bucket's local time, with as much of the date as the range needs.
fn moment(milliseconds: i64, range: Range, language: Language) -> String {
  let Some(time) = Utc.timestamp_millis_opt(milliseconds).single() else {
    return String::new();
  };
  let time: DateTime<Local> = time.with_timezone(&Local);
  let days = (range.end - range.start).num_days();
  let pattern = match days {
    0 if range.start.with_timezone(&Local).date_naive() == time.date_naive() => "%H:%M",
    0..14 => {
      return time
        .format(&format!("{} %H:%M", language.short_date_pattern()))
        .to_string();
    }
    _ => language.date_pattern(),
  };
  time.format(pattern).to_string()
}

impl Render for Insights {
  fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
    let selected = Tab::ALL
      .iter()
      .position(|tab| *tab == self.tab)
      .unwrap_or(0);
    let labels = Tab::ALL.map(|tab| SharedString::from(t(cx, tab.label())));
    let tab = match self.tab {
      Tab::History => self.history.clone().into_any_element(),
      Tab::Activity => self.activity.clone().into_any_element(),
      Tab::Storage => self.storage.clone().into_any_element(),
      Tab::Cooling => self.cooling.clone().into_any_element(),
    };
    div()
      .flex()
      .flex_col()
      .size_full()
      .gap_3()
      .px_8()
      .py_6()
      .child(
        div()
          .flex()
          .flex_none()
          .flex_wrap()
          .gap_2()
          .items_center()
          .justify_between()
          .child(screen_title(Icon::ChartLine, Text::Insights, cx))
          .child(segmented(
            "insights-tab",
            labels,
            selected,
            cx.listener(|this, index: &usize, _, cx| {
              if let Some(tab) = Tab::ALL.get(*index) {
                this.open(*tab, cx);
              }
            }),
          )),
      )
      .child(tab)
      .overflow_y_scrollbar()
  }
}
