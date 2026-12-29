//! Recorded history. One period drives every chart and the process table, and
//! dragging across any chart narrows it. That covers what the existing app
//! spreads over its Main, GPU, Process and Snapshot tabs.

use std::time::Duration;

use chrono::{DateTime, Local, TimeZone, Utc};
use gpui::{
  AnyElement, App, Context, Div, Entity, Hsla, IntoElement, ParentElement, Render, Role,
  SharedString, Styled, Task, Window, div, prelude::*, px, relative,
};
use gpui_component::{
  Disableable, Sizable,
  button::{Button, ButtonVariants as _},
  scroll::ScrollableElement,
};
use hardviz_persistence::{
  cooling_baseline::BaselineState, cooling_baseline_delta::CoolingDeltaObservation,
};

use super::process_table::{Kind, ProcessTable, Row};
use crate::{
  backend::{Backend, Cooling},
  format,
  history::{Band, History, Period, Range, Selection},
  i18n::{Language, Text, pick, t},
  live::{Live, Loadable},
  settings::{Settings, TemperatureUnit},
  theme::{Palette, color, metric},
  ui::{
    chart::{Axis, Chart, ChartEvent, Series},
    icon::Icon,
    layout::content_width,
    parts::{
      card, heading, load_failure, note, numeric, placeholder, screen_title, segmented,
      skeleton,
    },
  },
};

const CHART_HEIGHT: f32 = 210.;
/// From this width the charts are in two columns.
const TWO_COLUMNS: f32 = 860.;
/// Stepping quickly through periods reads only the one the user stops at.
const DEBOUNCE: Duration = Duration::from_millis(150);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tab {
  History,
  Cooling,
}

impl Tab {
  const ALL: [Self; 2] = [Self::History, Self::Cooling];

  fn label(self) -> Text {
    match self {
      Self::History => Text::History,
      Self::Cooling => Text::Cooling,
    }
  }
}

#[derive(Debug, Clone, Copy)]
struct Drag {
  chart: &'static str,
  from: usize,
  to: usize,
}

pub struct Insights {
  live: Entity<Live>,
  tab: Tab,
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
  cooling: Loadable<Cooling>,
  cooling_hover: Option<usize>,
  table: Entity<ProcessTable>,
  is_visible: bool,
  reading: Option<Task<()>>,
  reading_cooling: Option<Task<()>>,
}

impl Insights {
  pub fn new(live: Entity<Live>, window: &mut Window, cx: &mut Context<Self>) -> Self {
    let table = cx.new(|cx| ProcessTable::new(Kind::History, window, cx));
    let period = Period::Hour;
    Self {
      live,
      tab: Tab::History,
      period,
      selection: Selection::Latest(period),
      history: Loadable::Loading,
      is_refreshing: false,
      hover: None,
      drag: None,
      gpus: Vec::new(),
      gpu: None,
      shown_gpu: None,
      cooling: Loadable::Loading,
      cooling_hover: None,
      table,
      is_visible: false,
      reading: None,
      reading_cooling: None,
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
      self.read_cooling(cx);
    } else {
      self.reading = None;
      self.reading_cooling = None;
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

  fn read_cooling(&mut self, cx: &mut Context<Self>) {
    if !Backend::get(cx).has_archive() {
      return;
    }
    let fetch = Backend::get(cx).cooling();
    self.reading_cooling = Some(cx.spawn(async move |this, cx| {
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
          from: index,
          to: index,
        });
      }
      ChartEvent::Drag(index) => {
        // Every chart reports the pointer; only the one the drag started on
        // knows where it is on that chart.
        let Some(drag) = self.drag.as_mut().filter(|drag| drag.chart == chart) else {
          return;
        };
        drag.to = index;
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

  fn history(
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
    if !Settings::get(cx).values().record_history {
      parts.push(note(t(cx, Text::RecordingOff), cx).into_any_element());
    }
    let retention = Settings::get(cx).values().retention_days;
    if self.selection == Selection::Latest(self.period)
      && self.period.days() > i64::from(retention)
    {
      parts.push(
        note(
          pick(
            cx,
            format!("History older than {retention} days is deleted, so the earlier part of this range is empty."),
            format!("{retention} 日より古い履歴は削除されるため、この期間の前半は空になります。"),
          ),
          cx,
        )
        .into_any_element(),
      );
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
      .selection(self.drag.map(|drag| (drag.from, drag.to)))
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

  fn cooling(&self, hover: Option<usize>, cx: &mut Context<Self>) -> Vec<AnyElement> {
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
            cx.listener(|this, _, _, cx| this.read_cooling(cx)),
            cx,
          )
          .into_any_element(),
        ];
      }
    };
    vec![
      observation(cooling, cx).into_any_element(),
      self.cooling_days(cooling, hover, cx).into_any_element(),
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
      .children(hovered.map(|day| note(day.date.format("%Y-%m-%d").to_string(), cx)))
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
      let last = days.len() - 1;
      let mut times: Vec<(usize, SharedString)> = [0, last / 3, last * 2 / 3, last]
        .map(|index| (index, days[index].date.format("%m/%d").to_string().into()))
        .to_vec();
      times.dedup_by_key(|(index, _)| *index);
      Chart::new(
        vec![
          Series::line(line_color, average).band(range),
          Series::line(idle_color, idle),
        ],
        temperature_axis(unit),
      )
      .times(times)
      .hover(hover)
      .on_event({
        let this = cx.weak_entity();
        move |event, _, cx| {
          let ChartEvent::Hover(index) = event else {
            return;
          };
          let _ = this.update(cx, |this, cx| {
            if this.cooling_hover != Some(index) {
              this.cooling_hover = Some(index);
              cx.notify();
            }
          });
        }
      })
      .into_any_element()
    };
    card(cx)
      .flex_none()
      .h(px(340.))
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
      .child(
        div()
          .id("cooling-days")
          .role(Role::Image)
          .aria_label(t(cx, Text::CoolingTimeline))
          .flex()
          .flex_col()
          .flex_1()
          .min_h_0()
          .mt_2()
          .on_hover(cx.listener(|this, inside: &bool, _, cx| {
            if !inside {
              this.cooling_hover = None;
              cx.notify();
            }
          }))
          .child(body),
      )
  }
}

/// Days were recorded, but this machine reports no CPU temperature.
fn has_no_temperature(cooling: &Cooling) -> bool {
  !cooling.days.is_empty() && cooling.days.iter().all(|day| day.average.is_none())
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
  let pattern = match (days, language) {
    (0, _) if range.start.with_timezone(&Local).date_naive() == time.date_naive() => {
      "%H:%M"
    }
    (0..14, _) => "%m/%d %H:%M",
    (_, Language::Ja) => "%Y/%m/%d",
    (_, Language::En) => "%Y-%m-%d",
  };
  time.format(pattern).to_string()
}

/// The one-sentence answer to "is cooling getting worse".
fn observation(cooling: &Cooling, cx: &App) -> Div {
  let palette = Palette::get(cx);
  let unit = Settings::get(cx).values().temperature_unit;
  let delta = &cooling.delta;
  let difference = delta
    .delta
    .map(|value| format::temperature_difference(value, unit))
    .unwrap_or_default();
  let days = delta.sustained_days;
  let (hue, sentence) = match delta.observation {
    CoolingDeltaObservation::Establishing if has_no_temperature(cooling) => (
      palette.muted_foreground,
      t(cx, Text::CoolingNoTemperature).to_owned(),
    ),
    CoolingDeltaObservation::Establishing => {
      let (qualifying, required) = match delta.baseline_state {
        BaselineState::Establishing {
          qualifying_days,
          required_days,
        } => (qualifying_days, required_days),
        BaselineState::Established { .. } => (0, 0),
      };
      (
        palette.muted_foreground,
        pick(
          cx,
          format!("Establishing baseline ({qualifying} / {required} days)"),
          format!("ベースライン確立中 ({qualifying} / {required} 日)"),
        ),
      )
    }
    CoolingDeltaObservation::NotComparable => (
      palette.muted_foreground,
      t(cx, Text::CoolingNotComparable).to_owned(),
    ),
    CoolingDeltaObservation::WithinRange => (
      color(metric::GOOD),
      pick(
        cx,
        format!("No sustained rise above the baseline ({difference})."),
        format!("ベースラインからの持続的な上昇はありません ({difference})"),
      ),
    ),
    CoolingDeltaObservation::SustainedMildRise => (
      color(metric::WARNING),
      pick(
        cx,
        format!("Idle temperature has been {difference} above baseline for {days} days."),
        format!(
          "アイドル時温度がベースラインより {difference} 高い状態が {days} 日間続いています"
        ),
      ),
    ),
    CoolingDeltaObservation::SustainedLargeRise => (
      color(metric::CRITICAL),
      pick(
        cx,
        format!(
          "Idle temperature has been substantially higher than baseline ({difference}) for {days} days."
        ),
        format!(
          "アイドル時温度がベースラインより {difference} 大幅に高い状態が {days} 日間続いています"
        ),
      ),
    ),
  };
  let window = match delta.baseline_state {
    BaselineState::Established {
      window_start_date,
      window_end_date,
      idle_temperature_avg,
      ..
    } => Some(format!(
      "{}: {} ({} – {})",
      t(cx, Text::Baseline),
      format::temperature(Some(idle_temperature_avg), unit),
      window_start_date,
      window_end_date
    )),
    BaselineState::Establishing { .. } => None,
  };
  // Both explain a comparison, so they are only shown with one.
  let compared = !matches!(
    delta.observation,
    CoolingDeltaObservation::Establishing | CoolingDeltaObservation::NotComparable
  );
  card(cx)
    .flex_none()
    .gap_2()
    .child(
      div()
        .flex()
        .items_center()
        .gap_3()
        .child(div().flex_none().size(px(10.)).rounded_full().bg(hue))
        .child(div().text_size(px(15.)).child(sentence)),
    )
    .children(window.filter(|_| compared).map(|window| note(window, cx)))
    .when(compared, |card| {
      card.child(note(t(cx, Text::CoolingDisclaimer), cx).max_w(relative(1.)))
    })
}

impl Render for Insights {
  fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
    let width = content_width(window, cx);
    // Windows does not report the pointer leaving the window as a move.
    let is_pointed_at = window.is_window_hovered();
    let hover = self.hover.filter(|_| is_pointed_at || self.drag.is_some());
    let cooling_hover = self.cooling_hover.filter(|_| is_pointed_at);
    let selected = Tab::ALL
      .iter()
      .position(|tab| *tab == self.tab)
      .unwrap_or(0);
    let labels = Tab::ALL.map(|tab| SharedString::from(t(cx, tab.label())));
    let parts = match self.tab {
      Tab::History => self.history(width, hover, cx),
      Tab::Cooling => self.cooling(cooling_hover, cx),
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
          .items_center()
          .justify_between()
          .child(screen_title(Icon::ChartLine, Text::Insights, cx))
          .child(segmented(
            "insights-tab",
            labels,
            selected,
            cx.listener(|this, index: &usize, _, cx| {
              if let Some(tab) = Tab::ALL.get(*index) {
                this.tab = *tab;
                cx.notify();
              }
            }),
          )),
      )
      .children(parts)
      .overflow_y_scrollbar()
  }
}
