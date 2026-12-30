//! Recorded history. One period drives every chart and the process table, and
//! dragging across any chart narrows it. That covers what the existing app
//! spreads over its Main, GPU, Process and Snapshot tabs.

use std::time::Duration;

use chrono::Utc;
use gpui::{
  AnyElement, App, Context, Div, Entity, Hsla, IntoElement, ParentElement, Render, Role,
  SharedString, Styled, Task, Window, div, prelude::*, px,
};
use gpui_component::{
  Disableable, Sizable,
  button::{Button, ButtonVariants as _},
};

use super::{column, moment, temperature_axis};
use crate::{
  backend::Backend,
  format,
  history::{Band, History, Period, Range, Selection},
  i18n::{Text, message, t},
  live::{Live, Loadable},
  settings::{Settings, TemperatureUnit},
  theme::{Palette, color, metric},
  ui::{
    chart::{Axis, Chart, ChartEvent, Series},
    icon::Icon,
    layout::content_width,
    parts::{
      CARD_PADDING, card, heading, load_failure, note, numeric, placeholder, segmented,
      skeleton,
    },
  },
  view_state::{self, ViewState},
  views::process_table::{Kind, ProcessTable, Row},
};

const CHART_HEIGHT: f32 = 210.;
/// From this width the charts are in two columns.
const TWO_COLUMNS: f32 = 860.;
/// Stepping quickly through periods reads only the one the user stops at.
const DEBOUNCE: Duration = Duration::from_millis(150);

#[derive(Debug, Clone, Copy)]
struct Drag {
  chart: &'static str,
  /// Bucket starts rather than chart positions: a refresh during the drag moves
  /// the buckets to other positions.
  from: i64,
  to: i64,
}

/// What the user chose to see.
#[derive(Debug, Clone)]
struct Choice {
  period: Period,
  selection: Selection,
  gpu: Option<String>,
}

pub struct HistoryView {
  live: Entity<Live>,
  period: Period,
  selection: Selection,
  history: Loadable<History>,
  /// A newer read is running while the previous one stays on screen.
  is_refreshing: bool,
  hover: Option<usize>,
  /// The chart a drag started on, and the buckets it covers.
  drag: Option<Drag>,
  gpus: Vec<String>,
  /// The GPU the user picked on this screen.
  gpu: Option<String>,
  /// The GPU the charts describe.
  shown_gpu: Option<String>,
  table: Entity<ProcessTable>,
  is_visible: bool,
  reading: Option<Task<()>>,
}

impl HistoryView {
  pub fn new(live: Entity<Live>, window: &mut Window, cx: &mut Context<Self>) -> Self {
    let table = cx.new(|cx| ProcessTable::new(Kind::History, window, cx));
    cx.on_release(|this, cx| {
      let choice = Choice {
        period: this.period,
        selection: this.selection,
        gpu: this.gpu.take(),
      };
      view_state::leave(choice, cx);
    })
    .detach();
    let choice = view_state::left(cx).unwrap_or_else(|| {
      let period = ViewState::get(cx).history_period;
      Choice {
        period,
        selection: Selection::Latest(period),
        gpu: None,
      }
    });
    Self {
      live,
      period: choice.period,
      selection: choice.selection,
      history: Loadable::Loading,
      is_refreshing: false,
      hover: None,
      drag: None,
      gpus: Vec::new(),
      gpu: choice.gpu,
      shown_gpu: None,
      table,
      is_visible: false,
      reading: None,
    }
  }

  /// History is read only while someone can see it.
  pub fn set_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
    if self.is_visible == visible {
      return;
    }
    self.is_visible = visible;
    if visible {
      self.read(Duration::ZERO, cx);
    } else {
      self.reading = None;
      self.is_refreshing = false;
    }
  }

  fn select(&mut self, selection: Selection, cx: &mut Context<Self>) {
    if self.selection == selection {
      return;
    }
    self.selection = selection;
    self.hover = None;
    self.read(DEBOUNCE, cx);
  }

  /// Read the current selection, and keep reading it while it is the latest.
  /// Replacing the task drops the one before, so an older answer can never
  /// overwrite a newer one.
  fn read(&mut self, delay: Duration, cx: &mut Context<Self>) {
    if !Backend::get(cx).has_archive() {
      return;
    }
    self.is_refreshing = true;
    let selection = self.selection;
    // Until the user picks one here, show the GPU the live screen shows.
    let preferred = self.gpu.clone().or_else(|| {
      let live = self.live.read(cx);
      Some(live.gpu()?.latest.gpu_name.clone())
    });
    self.reading = Some(cx.spawn(async move |this, cx| {
      cx.background_executor().timer(delay).await;
      loop {
        let names = cx.update(|cx| Backend::get(cx).gpu_names()).settle().await;
        let gpu = names.as_ref().ok().and_then(|names| {
          let preferred = names.iter().find(|name| Some(*name) == preferred.as_ref());
          preferred.or(names.first()).cloned()
        });
        let result = cx
          .update(|cx| {
            Backend::get(cx).history(selection.resolve(Utc::now()), gpu.clone())
          })
          .settle()
          .await;
        let applied = this.update(cx, |this, cx| {
          if let Ok(names) = names {
            this.gpus = names;
            this.shown_gpu = gpu;
          }
          this.apply(result, cx);
        });
        let Selection::Latest(period) = selection else {
          break;
        };
        if applied.is_err() {
          break;
        }
        cx.background_executor().timer(period.refresh()).await;
      }
    }));
    cx.notify();
  }

  fn apply(&mut self, result: Result<History, String>, cx: &mut Context<Self>) {
    self.is_refreshing = false;
    self.history = match result {
      Ok(history) => {
        let rows = history.processes.iter().map(Row::from).collect();
        self.table.update(cx, |table, cx| table.set_rows(rows, cx));
        Loadable::Ready(history)
      }
      Err(error) => {
        tracing::warn!(%error, "history read failed");
        Loadable::Failed
      }
    };
    cx.notify();
  }

  fn on_chart(
    &mut self,
    chart: &'static str,
    event: ChartEvent,
    range: Range,
    cx: &mut Context<Self>,
  ) {
    match event {
      ChartEvent::Hover(index) => {
        // The button was released outside the window.
        let stale_drag = self.drag.take().is_some();
        if self.hover == Some(index) && !stale_drag {
          return;
        }
        self.hover = Some(index);
      }
      ChartEvent::Press(index) => {
        self.drag = Some(Drag {
          chart,
          from: range.bucket_start(index),
          to: range.bucket_start(index),
        });
      }
      ChartEvent::Drag(index) => {
        // Every chart reports the pointer; only the one the drag started on
        // knows where it is on that chart.
        let Some(drag) = self.drag.as_mut().filter(|drag| drag.chart == chart) else {
          return;
        };
        drag.to = range.bucket_start(index);
        self.hover = Some(index);
      }
      ChartEvent::Release => {
        let Some(drag) = self.drag.take() else {
          return;
        };
        if let Some(selection) = range.zoom(drag.from, drag.to) {
          self.select(selection, cx);
        }
      }
    }
    cx.notify();
  }

  fn controls(&self, cx: &mut Context<Self>) -> Div {
    let is_latest = matches!(self.selection, Selection::Latest(_));
    let selected = Period::ALL
      .iter()
      .position(|period| is_latest && *period == self.period)
      // No tab is active while a period the user picked is on screen.
      .unwrap_or(usize::MAX);
    let range = self.selection.resolve(Utc::now());
    let language = Settings::get(cx).language();
    div()
      .flex()
      .flex_wrap()
      .flex_none()
      .items_center()
      .gap_3()
      .child(segmented(
        "period",
        Period::ALL.map(|period| period.label().into()),
        selected,
        cx.listener(|this, index: &usize, _, cx| {
          if let Some(period) = Period::ALL.get(*index) {
            this.period = *period;
            ViewState::update(cx, |state| state.history_period = *period);
            this.select(Selection::Latest(*period), cx);
          }
        }),
      ))
      .child(
        div()
          .flex()
          .gap_1()
          .child(
            Button::new("older")
              .outline()
              .small()
              .label(t(cx, Text::Older))
              .on_click(cx.listener(|this, _, _, cx| {
                this.select(this.selection.older(Utc::now()), cx);
              })),
          )
          .child(
            Button::new("newer")
              .outline()
              .small()
              .disabled(is_latest)
              .label(t(cx, Text::Newer))
              .on_click(cx.listener(|this, _, _, cx| {
                this.select(this.selection.newer(Utc::now(), this.period), cx);
              })),
          ),
      )
      .child(
        numeric(format!(
          "{} – {}",
          moment(range.start.timestamp_millis(), range, language),
          moment(range.end.timestamp_millis(), range, language)
        ))
        .text_size(px(12.))
        .text_color(Palette::get(cx).muted_foreground),
      )
      .when(!is_latest, |row| {
        row.child(
          Button::new("latest")
            .primary()
            .small()
            .label(t(cx, Text::BackToLatest))
            .on_click(cx.listener(|this, _, _, cx| {
              this.select(Selection::Latest(this.period), cx);
            })),
        )
      })
  }

  fn parts(
    &self,
    width: f32,
    hover: Option<usize>,
    cx: &mut Context<Self>,
  ) -> Vec<AnyElement> {
    if !Backend::get(cx).has_archive() {
      return vec![
        placeholder(t(cx, Text::ArchiveUnavailable), cx)
          .text_color(Palette::get(cx).danger)
          .into_any_element(),
      ];
    }
    let mut parts = vec![self.controls(cx).into_any_element()];
    if !Settings::get(cx).values().core.hardware_archive.enabled {
      parts.push(note(t(cx, Text::RecordingOff), cx).into_any_element());
    }
    let now = Utc::now();
    let oldest = now - self.selection.resolve(now).start;
    if let Some(retention) = Settings::get(cx).values().retention()
      && oldest > chrono::Duration::days(retention.into())
    {
      parts.push(note(message::history_deleted(cx, retention), cx).into_any_element());
    }
    let history = match &self.history {
      Loadable::Ready(history) => history,
      Loadable::Loading => {
        parts.push(skeleton(CHART_HEIGHT));
        parts.push(skeleton(CHART_HEIGHT));
        return parts;
      }
      Loadable::Failed => {
        parts.push(
          load_failure(
            "retry-history",
            Text::LoadFailed,
            cx.listener(|this, _, _, cx| this.read(Duration::ZERO, cx)),
            cx,
          )
          .into_any_element(),
        );
        return parts;
      }
    };

    parts.push(
      note(t(cx, Text::DragToZoom), cx)
        .flex_none()
        .into_any_element(),
    );
    if self.gpus.len() > 1 {
      parts.push(self.gpu_choice(cx));
    }
    let unit = Settings::get(cx).values().temperature_unit;
    let percent = |value: f32| format!("{value:.0}%");
    let mut charts = vec![
      Metric::new("cpu", Text::CpuUsage, Icon::Cpu, metric::CPU, &history.cpu)
        .show(Axis::percent(), percent),
      Metric::new(
        "memory",
        Text::MemoryUsage,
        Icon::Memory,
        metric::MEMORY,
        &history.memory,
      )
      .show(Axis::percent(), percent),
      Metric::new(
        "cpu-temperature",
        Text::CpuTemperature,
        Icon::ThermometerLine,
        metric::TEMPERATURE,
        &history.cpu_temperature,
      )
      .temperature(unit),
    ];
    if let Some(gpu) = &history.gpu {
      let hue = Icon::GraphicsCard;
      charts.push(
        Metric::new("gpu", Text::GpuUsage, hue, metric::GPU, &gpu.usage)
          .show(Axis::percent(), percent),
      );
      charts.push(
        Metric::new(
          "gpu-temperature",
          Text::GpuTemperature,
          Icon::ThermometerLine,
          metric::TEMPERATURE,
          &gpu.temperature,
        )
        .temperature(unit),
      );
      let memory = Metric::new(
        "gpu-memory",
        Text::GpuMemory,
        hue,
        metric::GPU_MEMORY,
        &gpu.memory,
      );
      let maximum = gpu.memory.maximum().unwrap_or(1.).ceil().max(1.);
      let gigabytes = |value: f32| format!("{value:.1} GB");
      charts.push(memory.show(
        Axis::from_zero(maximum, |value| format!("{value:.1}")),
        gigabytes,
      ));
    }

    let columns = if width >= TWO_COLUMNS { 2 } else { 1 };
    let opacity = if self.is_refreshing && self.drag.is_none() {
      0.75
    } else {
      1.
    };
    let mut grid = div()
      .id("charts")
      .flex()
      .flex_col()
      .flex_none()
      .gap_3()
      .opacity(opacity)
      .on_hover(cx.listener(|this, inside: &bool, _, cx| {
        if !inside && this.drag.is_none() {
          this.hover = None;
          cx.notify();
        }
      }));
    let mut charts = charts.into_iter().peekable();
    while charts.peek().is_some() {
      grid = grid.child(
        div().flex().gap_3().children(
          charts
            .by_ref()
            .take(columns)
            .map(|metric| self.metric(metric, history, hover, cx))
            .collect::<Vec<_>>(),
        ),
      );
    }
    parts.push(grid.into_any_element());
    parts.push(self.processes(history, cx).into_any_element());
    parts
  }

  fn metric(
    &self,
    metric: Metric,
    history: &History,
    hover: Option<usize>,
    cx: &mut Context<Self>,
  ) -> Div {
    let palette = Palette::get(cx);
    let title = t(cx, metric.title);
    let range = history.range;
    let language = Settings::get(cx).language();
    let is_empty = metric.band.is_empty();

    // With no pointer on a chart the readout describes the whole period.
    let readout = match hover.filter(|index| *index < history.buckets.len()) {
      Some(index) => {
        let time = moment(history.buckets[index], range, language);
        match (metric.band.average[index], metric.band.range[index]) {
          (Some(average), Some((minimum, maximum))) => format!(
            "{time}   {}  ({} – {})",
            (metric.format)(average),
            (metric.format)(minimum),
            (metric.format)(maximum)
          ),
          (Some(average), None) => format!("{time}   {}", (metric.format)(average)),
          (None, _) => format!("{time}   {}", format::MISSING),
        }
      }
      // Not the average: buckets hold different amounts of recorded time.
      None => metric.band.maximum().map_or_else(String::new, |maximum| {
        format!("{} {}", t(cx, Text::Maximum), (metric.format)(maximum))
      }),
    };

    let body = if is_empty {
      placeholder(t(cx, Text::NoDataForPeriod), cx).into_any_element()
    } else {
      let last = history.buckets.len().saturating_sub(1);
      let times = [0, last / 4, last / 2, last * 3 / 4, last]
        .map(|index| {
          let label = moment(history.buckets[index], range, language);
          (index, SharedString::from(label))
        })
        .to_vec();
      Chart::new(
        vec![Series::line(metric.color, metric.band.average).band(metric.band.range)],
        metric.axis,
      )
      .times(times)
      .hover(hover)
      .selection(
        self
          .drag
          .map(|drag| (range.position(drag.from), range.position(drag.to))),
      )
      .on_event({
        let (this, id) = (cx.weak_entity(), metric.id);
        move |event, _, cx| {
          let _ = this.update(cx, |this, cx| this.on_chart(id, event, range, cx));
        }
      })
      .into_any_element()
    };

    card(cx)
      .flex_1()
      .min_w_0()
      .h(px(CHART_HEIGHT))
      .child(
        div()
          .flex()
          .justify_between()
          .gap_2()
          .child(heading(metric.symbol, metric.color, title, cx))
          .child(
            numeric(readout)
              .truncate()
              .text_size(px(12.))
              .line_height(px(18.))
              .text_color(palette.foreground),
          ),
      )
      .child(
        div()
          .id(metric.id)
          .role(Role::Image)
          .aria_label(title)
          .flex()
          .flex_col()
          .flex_1()
          .min_h_0()
          .mt_2()
          .child(body),
      )
  }

  fn gpu_choice(&self, cx: &mut Context<Self>) -> AnyElement {
    let selected = self
      .shown_gpu
      .as_ref()
      .and_then(|name| self.gpus.iter().position(|gpu| gpu == name))
      .unwrap_or(0);
    let labels: Vec<SharedString> = self
      .gpus
      .iter()
      .map(|name| format::short_gpu_name(name).to_owned().into())
      .collect();
    div()
      .flex()
      .flex_none()
      .child(segmented(
        "history-gpu",
        labels,
        selected,
        cx.listener(|this, index: &usize, _, cx| {
          this.gpu = this.gpus.get(*index).cloned();
          this.read(Duration::ZERO, cx);
        }),
      ))
      .into_any_element()
  }

  fn processes(&self, history: &History, cx: &App) -> Div {
    let body = if history.processes.is_empty() {
      placeholder(t(cx, Text::NoProcessData), cx).into_any_element()
    } else {
      self.table.clone().into_any_element()
    };
    card(cx)
      .flex_none()
      .h(px(440.))
      .child(
        div()
          .flex()
          .justify_between()
          .items_center()
          .child(heading(
            Icon::List,
            Palette::get(cx).process,
            t(cx, Text::ProcessHistory),
            cx,
          ))
          .child(self.table.read(cx).search_field()),
      )
      .child(
        div()
          .flex()
          .flex_col()
          .flex_1()
          .min_h_0()
          .mt_2()
          .child(body),
      )
  }
}

/// One history chart, ready to draw.
struct Metric {
  id: &'static str,
  title: Text,
  symbol: Icon,
  color: Hsla,
  band: Band,
  axis: Axis,
  format: fn(f32) -> String,
}

impl Metric {
  fn new(id: &'static str, title: Text, symbol: Icon, hue: u32, band: &Band) -> Self {
    Self {
      id,
      title,
      symbol,
      color: color(hue),
      band: band.clone(),
      axis: Axis::percent(),
      format: |value| value.to_string(),
    }
  }

  fn show(self, axis: Axis, format: fn(f32) -> String) -> Self {
    Self {
      axis,
      format,
      ..self
    }
  }

  /// Convert the recorded Celsius values and use the matching scale.
  fn temperature(mut self, unit: TemperatureUnit) -> Self {
    let convert = |value: f32| format::temperature_value(value, unit);
    for value in self.band.average.iter_mut().flatten() {
      *value = convert(*value);
    }
    for (minimum, maximum) in self.band.range.iter_mut().flatten() {
      (*minimum, *maximum) = (convert(*minimum), convert(*maximum));
    }
    let label = match unit {
      TemperatureUnit::Celsius => |value: f32| format!("{value:.0}°C"),
      TemperatureUnit::Fahrenheit => |value: f32| format!("{value:.0}°F"),
    };
    self.show(temperature_axis(unit), label)
  }
}

impl Render for HistoryView {
  fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
    let width = content_width(window, cx);
    // Windows does not report the pointer leaving the window as a move.
    let is_pointed_at = window.is_window_hovered();
    let hover = self.hover.filter(|_| is_pointed_at || self.drag.is_some());
    self.table.update(cx, |table, _| {
      table.set_width(width - 2. * CARD_PADDING);
    });
    column(self.parts(width, hover, cx))
  }
}
