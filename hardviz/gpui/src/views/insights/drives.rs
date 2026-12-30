//! The Storage Health of every drive over time, with one drive open.

use std::rc::Rc;

use gpui::{
  AnyElement, App, Context, Div, FontWeight, Hsla, IntoElement, ParentElement, Render,
  Role, SharedString, Styled, Task, Window, div, prelude::*, px, relative,
};
use hardviz_core::models::hardware::{StorageHealthStatus, StorageWarningLevel};

use super::{column, storage::projection_legend};
use crate::{
  backend::Backend,
  format,
  i18n::{Text, language, message, t},
  live::Loadable,
  settings::Settings,
  storage_history::{
    CounterSummary, Drive, HealthPeriod, Signal, StorageHistory, Warning, Wear, Writes,
  },
  theme::{CARD_RADIUS, Palette, color, metric},
  ui::{
    chart::{Axis, Chart, ChartEvent, Series, Span, Sparkline, Strip},
    icon::{Icon, icon},
    layout::content_width,
    parts::{
      CARD_PADDING, expander, heading, load_failure, note, numeric, placeholder,
      segmented, skeleton,
    },
  },
  view_state::ViewState,
  views::{drive_warning::warning_text, specifications::health_look},
};

const CHART_HEIGHT: f32 = 140.;
/// From this width the charts of a drive are next to each other.
const TWO_COLUMNS: f32 = 760.;

pub struct DrivesView {
  history: Loadable<StorageHistory>,
  /// Closing the open drive does not choose another one.
  is_closed: bool,
  /// The same day in everything about the open drive.
  hover: Option<usize>,
  reading: Option<Task<()>>,
}

impl DrivesView {
  pub fn new(_: &mut Context<Self>) -> Self {
    Self {
      history: Loadable::Loading,
      is_closed: false,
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

  /// Replacing the task drops the one before, so the answer for a period the user
  /// has left never arrives.
  fn read(&mut self, cx: &mut Context<Self>) {
    if !Backend::get(cx).has_archive() {
      return;
    }
    let settings = Settings::get(cx).values();
    let retention = settings.core.storage_health.retention_days;
    let days = ViewState::get(cx).health_period.days(retention);
    let fetch = Backend::get(cx).storage_history(days);
    self.reading = Some(cx.spawn(async move |this, cx| {
      let result = fetch.settle().await;
      let _ = this.update(cx, |this, cx| {
        this.history = match result {
          Ok(history) => Loadable::Ready(history),
          Err(error) => {
            tracing::warn!(%error, "storage health history read failed");
            Loadable::Failed
          }
        };
        cx.notify();
      });
    }));
  }

  fn select(&mut self, period: HealthPeriod, cx: &mut Context<Self>) {
    if ViewState::get(cx).health_period == period {
      return;
    }
    ViewState::update(cx, |state| state.health_period = period);
    self.history = Loadable::Loading;
    self.hover = None;
    self.read(cx);
    cx.notify();
  }

  /// The chosen drive while it has records in the period, else the first one.
  fn open_drive(&self, history: &StorageHistory, cx: &App) -> Option<usize> {
    let chosen = ViewState::get(cx).selected_drive.as_deref();
    let is_chosen = |drive: &Drive| Some(drive.id.as_str()) == chosen;
    let index = history.drives.iter().position(is_chosen).unwrap_or(0);
    (!self.is_closed && index < history.drives.len()).then_some(index)
  }

  fn toggle(&mut self, id: &str, is_open: bool, cx: &mut Context<Self>) {
    self.is_closed = is_open;
    self.hover = None;
    if !is_open {
      let id = Some(id.to_owned());
      ViewState::update(cx, |state| state.selected_drive = id);
    }
    cx.notify();
  }

  fn hover(&mut self, day: Option<usize>, cx: &mut Context<Self>) {
    if self.hover != day {
      self.hover = day;
      cx.notify();
    }
  }

  fn on_hover(
    cx: &Context<Self>,
  ) -> impl Fn(ChartEvent, &mut Window, &mut App) + 'static {
    let this = cx.weak_entity();
    move |event, _, cx| {
      if let ChartEvent::Hover(day) = event {
        let _ = this.update(cx, |this, cx| this.hover(Some(day), cx));
      }
    }
  }

  fn header(&self, cx: &mut Context<Self>) -> Div {
    let period = ViewState::get(cx).health_period;
    let labels = HealthPeriod::ALL.map(|period| {
      let label = period.label().unwrap_or_else(|| t(cx, Text::AllRecords));
      SharedString::from(label)
    });
    let selected = HealthPeriod::ALL.iter().position(|other| *other == period);
    div()
      .flex()
      .flex_wrap()
      .flex_none()
      .items_center()
      .justify_between()
      .gap_3()
      .child(
        div()
          .min_w_0()
          .child(heading(
            Icon::HardDrives,
            Palette::get(cx).storage,
            t(cx, Text::StorageDrives),
            cx,
          ))
          .child(note(t(cx, Text::StorageDrivesHint), cx)),
      )
      .child(segmented(
        "health-period",
        labels,
        selected.unwrap_or_default(),
        cx.listener(|this, index: &usize, _, cx| {
          if let Some(period) = HealthPeriod::ALL.get(*index) {
            this.select(*period, cx);
          }
        }),
      ))
  }

  fn list(
    &self,
    history: &StorageHistory,
    width: f32,
    hover: Option<usize>,
    cx: &mut Context<Self>,
  ) -> AnyElement {
    let open = self.open_drive(history, cx);
    let palette = Palette::get(cx);
    let mut rows = Vec::new();
    for (index, drive) in history.drives.iter().enumerate() {
      let is_open = open == Some(index);
      rows.push(
        div()
          .when(index > 0, |row| {
            row
              .border_t_1()
              .border_color(palette.muted_foreground.opacity(0.2))
          })
          .child(self.row(drive, index, is_open, width, cx))
          .children(is_open.then(|| self.detail(drive, history, width, hover, cx))),
      );
    }
    div()
      .flex()
      .flex_col()
      .flex_none()
      .rounded(px(CARD_RADIUS))
      .bg(palette.card)
      .children(rows)
      .into_any_element()
  }

  fn row(
    &self,
    drive: &Drive,
    index: usize,
    is_open: bool,
    width: f32,
    cx: &mut Context<Self>,
  ) -> impl IntoElement {
    let palette = Palette::get(cx);
    let (symbol, hue, status) = health_look(drive.status.clone());
    let about = match drive.last_seen {
      Some(date) => {
        let date = date.format(language(cx).date_pattern()).to_string();
        Some(message::last_seen(cx, date))
      }
      None => drive.protocol.clone(),
    };
    let caret = if is_open {
      Icon::CaretUp
    } else {
      Icon::CaretDown
    };
    let wear = match &drive.wear {
      Some(wear) => {
        let (from, to) = wear.scale;
        let share = |value: f64| ((value - from) / (to - from) * 100.) as f32;
        div()
          .h(px(28.))
          .child(Sparkline {
            color: palette.storage,
            points: wear.recorded.iter().map(|value| value.map(share)).collect(),
            span: Span::moving(wear.recorded.len(), 0.),
          })
          .into_any_element()
      }
      None => note(t(cx, Text::StorageWearNone), cx).into_any_element(),
    };
    let counters = match drive.counter_summary() {
      CounterSummary::NotReported => note(t(cx, Text::CountersNone), cx),
      CounterSummary::Unchanged => note(t(cx, Text::CountersUnchanged), cx),
      CounterSummary::Rose(rises) => {
        let rises = rises
          .iter()
          .map(|(signal, rise)| format!("{} +{rise:.0}", t(cx, signal.label())));
        let rises = rises.collect::<Vec<_>>().join(", ");
        note(rises, cx).text_color(palette.danger)
      }
    };
    let worn = drive
      .wear
      .as_ref()
      .map(|wear| format!("{} {:.0}%", t(cx, Text::StorageWear), wear.newest));
    let id = drive.id.clone();
    let view = cx.weak_entity();
    let row = div()
      .id(("drive", index))
      .role(Role::Button)
      .aria_label(format!("{}, {}", drive.name, t(cx, status)))
      .tab_index(0)
      .flex()
      .items_center()
      .gap_4()
      .px(px(CARD_PADDING))
      .py_3()
      .rounded(px(CARD_RADIUS))
      .cursor_pointer()
      .hover(|style| style.bg(palette.foreground.opacity(0.05)))
      .focus_visible(|style| style.border_1().border_color(palette.foreground))
      .child(icon(symbol, px(18.), color(hue)))
      .child(
        div()
          .w(relative(0.25))
          .min_w_0()
          .flex_grow(1.)
          .child(
            div()
              .truncate()
              .text_size(px(14.))
              .font_weight(FontWeight::SEMIBOLD)
              .when(drive.last_seen.is_some(), |name| {
                name.text_color(palette.muted_foreground)
              })
              .child(drive.name.clone()),
          )
          .children(about.map(|text| note(text, cx).truncate())),
      )
      .when(width >= TWO_COLUMNS, |row| {
        row.child(div().w(relative(0.35)).min_w_0().child(wear))
      })
      .child(
        div()
          .w(relative(0.3))
          .min_w_0()
          .flex()
          .flex_col()
          .items_end()
          .text_right()
          .children(worn.map(|text| note(text, cx)))
          .child(counters),
      )
      .child(icon(caret, px(16.), palette.muted_foreground));
    expander(row, is_open, move |_, cx| {
      let _ = view.update(cx, |this, cx| this.toggle(&id, is_open, cx));
    })
  }

  fn detail(
    &self,
    drive: &Drive,
    history: &StorageHistory,
    width: f32,
    hover: Option<usize>,
    cx: &mut Context<Self>,
  ) -> impl IntoElement {
    let date = |day: usize| {
      let pattern = language(cx).date_pattern();
      history.date(day).format(pattern).to_string()
    };
    let charts: Vec<_> = [
      drive
        .wear
        .as_ref()
        .map(|wear| wear_chart(wear, history, hover, &date, cx)),
      drive
        .writes
        .as_ref()
        .map(|writes| writes_chart(writes, history, hover, &date, cx)),
    ]
    .into_iter()
    .flatten()
    .collect();
    let columns = if width >= TWO_COLUMNS { 2 } else { 1 };
    let not_reported = (!drive.not_reported.is_empty()).then(|| {
      let signals = drive.not_reported.iter();
      let signals = signals.map(|signal| t(cx, signal.label()));
      let signals = signals.collect::<Vec<_>>().join(", ");
      note(message::storage_not_reported(cx, signals), cx)
    });
    div()
      .id("drive-history")
      .flex()
      .flex_col()
      .gap_3()
      .px(px(CARD_PADDING))
      .pb(px(CARD_PADDING))
      .on_hover(cx.listener(|this, inside: &bool, _, cx| {
        if !inside {
          this.hover(None, cx);
        }
      }))
      .child(status_strip(drive, hover, &date, cx))
      .children(drive.warning.as_ref().map(|warning| reasons(warning, cx)))
      .when(!charts.is_empty(), |detail| {
        detail.child(div().grid().grid_cols(columns).gap_3().children(charts))
      })
      .children((!drive.values.is_empty()).then(|| values(drive, cx)))
      .children((!drive.counters.is_empty()).then(|| counters(drive, cx)))
      .children(not_reported)
  }

  fn parts(
    &self,
    width: f32,
    hover: Option<usize>,
    cx: &mut Context<Self>,
  ) -> Vec<AnyElement> {
    let body = match &self.history {
      Loadable::Ready(history) if history.drives.is_empty() => {
        placeholder(t(cx, Text::StorageHistoryNone), cx).into_any_element()
      }
      Loadable::Ready(history) => self.list(history, width, hover, cx),
      Loadable::Loading => skeleton(CHART_HEIGHT * 2.),
      Loadable::Failed => load_failure(
        "retry-drives",
        Text::LoadFailed,
        cx.listener(|this, _, _, cx| {
          this.history = Loadable::Loading;
          this.read(cx);
          cx.notify();
        }),
        cx,
      )
      .into_any_element(),
    };
    vec![self.header(cx).into_any_element(), body]
  }
}

type DateLabel<'a> = &'a dyn Fn(usize) -> String;

/// Title and value above a chart or a table of a drive.
fn section(title: Text, value: impl Into<SharedString>, cx: &App) -> Div {
  div()
    .flex()
    .items_baseline()
    .justify_between()
    .gap_2()
    .child(note(t(cx, title), cx).whitespace_nowrap())
    .child(
      numeric(value)
        .truncate()
        .text_size(px(12.))
        .line_height(px(18.)),
    )
}

fn level_look(level: &StorageWarningLevel) -> (Hsla, Text) {
  let status = match level {
    StorageWarningLevel::None => StorageHealthStatus::Good,
    StorageWarningLevel::Warning => StorageHealthStatus::Warning,
    StorageWarningLevel::Critical => StorageHealthStatus::Critical,
    StorageWarningLevel::Unknown => StorageHealthStatus::Unknown,
  };
  let (_, hue, label) = health_look(status);
  (color(hue), label)
}

fn status_strip(
  drive: &Drive,
  hover: Option<usize>,
  date: DateLabel,
  cx: &Context<DrivesView>,
) -> Div {
  let hover = hover.filter(|day| *day < drive.days.len());
  let readout = hover.map(|day| {
    let label = drive.days[day]
      .as_ref()
      .map_or(Text::NoRecord, |level| level_look(level).1);
    format!("{}   {}", date(day), t(cx, label))
  });
  let cells = drive.days.iter();
  let cells = cells.map(|level| level.as_ref().map(|level| level_look(level).0));
  div()
    .child(section(Text::DailyStatus, readout.unwrap_or_default(), cx))
    .child(
      div()
        .id("daily-status")
        .role(Role::Image)
        .aria_label(t(cx, Text::DailyStatus))
        .h(px(12.))
        .mt_1()
        .child(Strip {
          cells: cells.collect(),
          hover,
          on_event: Rc::new(DrivesView::on_hover(cx)),
        }),
    )
}

fn reasons(warning: &Warning, cx: &App) -> Div {
  let reasons = warning.reasons.iter().map(|text| warning_text(text, cx));
  let reasons = reasons.collect::<Vec<_>>().join(", ");
  let text = match warning.since {
    Some(date) => {
      let date = date.format(language(cx).date_pattern()).to_string();
      format!("{}: {reasons}", message::warning_since(cx, date))
    }
    None => reasons,
  };
  note(text, cx).text_color(Palette::get(cx).foreground)
}

fn chart_card(
  title: Text,
  readout: String,
  chart: Chart,
  legend: Option<Div>,
  cx: &App,
) -> Div {
  div()
    .min_w_0()
    .child(section(title, readout, cx))
    .child(
      div()
        .id(t(cx, title))
        .role(Role::Image)
        .aria_label(t(cx, title))
        .h(px(CHART_HEIGHT))
        .mt_1()
        .child(chart),
    )
    .children(legend)
}

/// Labels under the first and last day and three between them.
fn day_labels(
  count: usize,
  history: &StorageHistory,
  cx: &App,
) -> Vec<(usize, SharedString)> {
  let last = count.saturating_sub(1);
  let pattern = if count > 300 {
    language(cx).date_pattern()
  } else {
    language(cx).short_date_pattern()
  };
  [0, last / 4, last / 2, last * 3 / 4, last]
    .map(|day| {
      let label = history.date(day).format(pattern).to_string();
      (day, SharedString::from(label))
    })
    .to_vec()
}

fn wear_chart(
  wear: &Wear,
  history: &StorageHistory,
  hover: Option<usize>,
  date: DateLabel,
  cx: &Context<DrivesView>,
) -> Div {
  let palette = Palette::get(cx);
  let has_projection = !wear.projected.is_empty();
  let count = history.days.max(wear.projected.len());
  let hover = hover.filter(|day| *day < count);
  let at = |values: &[Option<f64>], day: usize| values.get(day).copied().flatten();
  let readout = match hover {
    Some(day) => {
      let value = match (at(&wear.recorded, day), at(&wear.projected, day)) {
        (Some(value), _) => format!("{value:.0}%"),
        (None, Some(value)) => format!("≈ {value:.1}%"),
        (None, None) => format::MISSING.into(),
      };
      format!("{}   {value}", date(day))
    }
    None => format!("{:.0}%", wear.newest),
  };
  let points = |values: &[Option<f64>]| {
    let days = (0..count).map(|day| at(values, day).map(|value| value as f32));
    days.collect::<Vec<_>>()
  };
  let mut series = vec![Series::line(palette.storage, points(&wear.recorded))];
  if has_projection {
    series.push(Series::projection(
      palette.muted_foreground,
      points(&wear.projected),
      wear.wears_out,
    ));
  }
  let (from, to) = wear.scale;
  let axis = Axis::between(from as f32, to as f32, |value| format!("{value:.0}%"));
  let chart = Chart::new(series, axis)
    .times(day_labels(count, history, cx))
    .hover(hover)
    .on_event(DrivesView::on_hover(cx));
  let limit = wear.wears_out.then_some(Text::StorageWornOut);
  let legend = has_projection.then(|| projection_legend(limit, cx));
  chart_card(Text::StorageWear, readout, chart, legend, cx)
}

fn writes_chart(
  writes: &Writes,
  history: &StorageHistory,
  hover: Option<usize>,
  date: DateLabel,
  cx: &Context<DrivesView>,
) -> Div {
  let count = writes.days.len();
  let hover = hover.filter(|day| *day < count);
  let readout = match hover {
    Some(day) => {
      let value = writes.days[day].map_or(format::MISSING.into(), format::drive_size);
      format!("{}   {value}", date(day))
    }
    None => writes.average.map_or(format::MISSING.into(), |average| {
      message::average_per_day(cx, format::drive_size(average))
    }),
  };
  let most = writes.days.iter().flatten().copied().fold(1e9, f64::max);
  let points = writes.days.iter();
  let points = points.map(|bytes| bytes.map(|bytes| bytes as f32));
  let bars = Series::bars(color(metric::CPU), points.collect());
  let axis = Axis::from_zero(most as f32, |bytes| format::drive_size(f64::from(bytes)));
  let chart = Chart::new(vec![bars], axis)
    .span(Span::slots(count))
    .times(day_labels(count, history, cx))
    .hover(hover)
    .on_event(DrivesView::on_hover(cx));
  chart_card(Text::DailyWrites, readout, chart, None, cx)
}

fn value_text(signal: Signal, value: f64) -> String {
  match signal {
    Signal::Written => format::drive_size(value),
    Signal::Wear | Signal::Spare => format!("{value:.0}%"),
    Signal::PowerOnHours => format!("{value:.0} h"),
    _ => format!("{value:.0}"),
  }
}

fn values(drive: &Drive, cx: &App) -> Div {
  let values = drive.values.iter().map(|(signal, value)| {
    div()
      .flex()
      .gap_2()
      .child(note(t(cx, signal.label()), cx))
      .child(
        numeric(value_text(*signal, *value))
          .text_size(px(12.))
          .line_height(px(18.)),
      )
  });
  div()
    .flex()
    .flex_wrap()
    .gap_x_6()
    .gap_y_1()
    .children(values)
}

fn counters(drive: &Drive, cx: &App) -> Div {
  let palette = Palette::get(cx);
  let rows = drive.counters.iter().map(|counter| {
    let rose_on = counter.rose_on.map(|date| {
      let date = date.format(language(cx).date_pattern()).to_string();
      note(message::counter_rose_on(cx, date), cx).text_color(palette.danger)
    });
    let newest = value_text(counter.signal, counter.newest);
    let value = if rose_on.is_some() {
      format!("{} → {newest}", value_text(counter.signal, counter.first))
    } else {
      newest
    };
    div()
      .flex()
      .items_baseline()
      .gap_3()
      .child(note(t(cx, counter.signal.label()), cx))
      .children(rose_on)
      .child(
        numeric(value)
          .ml_auto()
          .text_size(px(12.))
          .line_height(px(18.)),
      )
  });
  div()
    .flex()
    .flex_col()
    .gap_1()
    .p_3()
    .rounded(px(12.))
    .bg(palette.muted.opacity(0.5))
    .child(note(t(cx, Text::Counters), cx).font_weight(FontWeight::SEMIBOLD))
    .children(rows)
}

impl Render for DrivesView {
  fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
    let width = content_width(window, cx);
    // Windows does not report the pointer leaving the window as a move.
    let hover = self.hover.filter(|_| window.is_window_hovered());
    column(self.parts(width, hover, cx))
  }
}
