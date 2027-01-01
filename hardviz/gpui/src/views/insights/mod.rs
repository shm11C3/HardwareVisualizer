//! What the recorded history says. Each tab is a view of its own that reads only
//! while it is on screen.

mod activity;
mod apps;
mod chart_card;
mod cooling;
mod day_chart;
mod drives;
mod enlarged;
pub(super) mod export;
mod hardware_change;
mod help;
mod history;
mod range_form;
mod storage;
mod timeline;

use activity::ActivityView;
use chrono::{DateTime, Local, TimeZone, Utc};
use cooling::CoolingView;
use gpui::{
  AnyElement, App, Context, Div, Entity, Global, IntoElement, ParentElement, Point,
  Render, ScrollHandle, SharedString, Styled, Window, WindowId, div, prelude::*,
};
use gpui_base::ScrollBounce;
use gpui_component::{
  InteractiveElementExt, WindowExt, dialog::DialogId, scroll::ScrollableElement,
};
use hardviz_product_analytics::{Capability, Insight, ProductEvent};
use history::HistoryView;
use serde::{Deserialize, Serialize};
use storage::StorageView;

use crate::{
  backend::Backend,
  insights::history::Range,
  monitoring::live::{Inventory, Live},
  saved::{settings::TemperatureUnit, view_state::ViewState},
  text::i18n::{Language, Text, t},
  ui::{
    chart::Axis,
    icon::Icon,
    parts::{screen_title, segmented},
  },
};

/// Saved under the names 1.x uses.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Tab {
  #[default]
  #[serde(rename = "main")]
  History,
  Cooling,
  #[serde(rename = "workload")]
  Activity,
  Storage,
}

impl Tab {
  /// Counts that it was shown. History has what 1.x shows as Hardware, GPU, Process
  /// and Snapshot, and is counted as the first.
  pub fn record(self, cx: &App) {
    let insight = match self {
      Self::History => Insight::Hardware,
      Self::Cooling => Insight::Cooling,
      Self::Activity => Insight::Workload,
      Self::Storage => Insight::Storage,
    };
    let opened = Capability::InsightOpened(insight);
    Backend::get(cx).record(ProductEvent::Capability(opened));
  }

  const ALL: [Self; 4] = [Self::History, Self::Cooling, Self::Activity, Self::Storage];

  fn label(self) -> Text {
    match self {
      Self::History => Text::History,
      Self::Cooling => Text::Cooling,
      Self::Activity => Text::Activity,
      Self::Storage => Text::Storage,
    }
  }
}

pub struct Insights {
  tab: Tab,
  is_visible: bool,
  scroll: ScrollHandle,
  history: Entity<HistoryView>,
  cooling: Entity<CoolingView>,
  activity: Entity<ActivityView>,
  storage: Entity<StorageView>,
}

impl Insights {
  pub fn new(
    live: Entity<Live>,
    inventory: Entity<Inventory>,
    window: &mut Window,
    cx: &mut Context<Self>,
  ) -> Self {
    let scroll = ScrollHandle::new();
    let history = cx.new(|cx| HistoryView::new(live.clone(), inventory, window, cx));
    Self {
      tab: ViewState::get(cx).insights_tab,
      is_visible: false,
      scroll,
      history,
      cooling: cx.new(|cx| CoolingView::new(live, cx)),
      activity: cx.new(|_| ActivityView::new()),
      storage: cx.new(StorageView::new),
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
      // The tabs share it, and how far one was read says nothing about another.
      self.scroll.set_offset(Point::default());
      ViewState::update(cx, |state| state.insights_tab = tab);
      tab.record(cx);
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
      .cooling
      .update(cx, |view, cx| view.set_visible(shows(Tab::Cooling), cx));
    self
      .activity
      .update(cx, |view, cx| view.set_visible(shows(Tab::Activity), cx));
    self
      .storage
      .update(cx, |view, cx| view.set_visible(shows(Tab::Storage), cx));
  }
}

/// The blocks of a tab, one below the other.
/// The last dialog that was opened only to look at something or to start an export.
/// Every window counts its dialogs from the beginning.
struct Passing(WindowId, DialogId);

impl Global for Passing {}

/// Closes such a dialog, for a question that must not wait for it.
pub fn dismiss(window: &mut Window, cx: &mut App) {
  if let Some(&Passing(place, dialog)) = cx.try_global()
    && place == window.window_handle().window_id()
  {
    window.close_dialog_by_id(dialog, cx);
  }
}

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
    0..=14 => {
      return time
        .format(&format!("{} %H:%M", language.short_date_pattern()))
        .to_string();
    }
    _ => language.date_pattern(),
  };
  time.format(pattern).to_string()
}

/// The time a bucket covers. A bucket of one minute is a moment.
fn stretch(start: i64, range: Range, language: Language) -> String {
  let local = |milliseconds| {
    let time = Utc.timestamp_millis_opt(milliseconds).single()?;
    Some(time.with_timezone(&Local))
  };
  let ends = local(start).zip(local(start + range.bucket_ms));
  let Some((from, to)) = ends.filter(|_| range.bucket_ms > 60_000) else {
    return moment(start, range, language);
  };
  let dated = format!("{} %H:%M", language.short_date_pattern());
  let is_one_day = from.date_naive() == to.date_naive();
  let until = if is_one_day { "%H:%M" } else { &dated };
  format!("{} – {}", from.format(&dated), to.format(until))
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
      Tab::Cooling => self.cooling.clone().into_any_element(),
      Tab::Activity => self.activity.clone().into_any_element(),
      Tab::Storage => self.storage.clone().into_any_element(),
    };
    let content = div()
      .flex()
      .flex_col()
      .flex_none()
      .min_h_full()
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
          .child(
            div()
              .flex()
              .flex_wrap()
              .gap_2()
              .items_center()
              .child(segmented(
                "insights-tab",
                labels,
                selected,
                cx.listener(|this, index: &usize, _, cx| {
                  if let Some(tab) = Tab::ALL.get(*index) {
                    this.open(*tab, cx);
                  }
                }),
              ))
              .child(help::button(self.tab, cx)),
          ),
      )
      .child(tab);
    let area = div()
      .id("insights")
      .flex()
      .flex_col()
      .size_full()
      .track_scroll(&self.scroll)
      .overflow_y_scroll()
      .lock_scroll_axis()
      .child(content);
    div()
      .relative()
      .flex()
      .flex_col()
      .size_full()
      .overflow_hidden()
      .child(ScrollBounce::new("insights-bounce", &self.scroll, area))
      .vertical_scrollbar(&self.scroll)
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_time_has_as_much_of_its_date_as_the_period_needs() {
    let at = |day, hour| Local.with_ymd_and_hms(2026, 6, day, hour, 0, 0).unwrap();
    let named = |start: DateTime<Local>, time: DateTime<Local>, end: DateTime<Local>| {
      let range = Range {
        start: start.with_timezone(&Utc),
        end: end.with_timezone(&Utc),
        bucket_ms: 60_000,
      };
      moment(time.timestamp_millis(), range, Language::En)
    };
    let short = at(10, 0)
      .format(Language::En.short_date_pattern())
      .to_string();
    let long = at(10, 0).format(Language::En.date_pattern()).to_string();
    assert_eq!(named(at(10, 1), at(10, 9), at(10, 20)), "09:00");
    // Across midnight, and over some days.
    assert_eq!(
      named(at(9, 20), at(10, 9), at(10, 12)),
      format!("{short} 09:00")
    );
    assert_eq!(
      named(at(5, 0), at(10, 9), at(12, 0)),
      format!("{short} 09:00")
    );
    assert_eq!(named(at(1, 0), at(10, 9), at(20, 0)), long);
  }

  #[test]
  fn a_bucket_names_the_time_it_covers() {
    let at = |hour, minute| {
      let time = Local.with_ymd_and_hms(2026, 6, 10, hour, minute, 0);
      time.unwrap().with_timezone(&Utc)
    };
    let named = |start: DateTime<Utc>, minutes: i64| {
      let range = Range {
        start: at(0, 0),
        end: at(23, 0),
        bucket_ms: minutes * 60_000,
      };
      stretch(start.timestamp_millis(), range, Language::En)
    };
    assert_eq!(named(at(13, 0), 1), "13:00");
    let day = Language::En.short_date_pattern();
    let expected = at(13, 0).with_timezone(&Local).format(day).to_string();
    assert_eq!(named(at(13, 0), 180), format!("{expected} 13:00 – 16:00"));
    assert!(named(at(22, 0), 180).ends_with("01:00"));
    assert_ne!(named(at(22, 0), 180), format!("{expected} 22:00 – 01:00"));
  }
}
