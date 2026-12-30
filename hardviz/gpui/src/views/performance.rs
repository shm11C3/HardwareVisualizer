//! The live screen. Its layout follows the size of the window: cards with
//! graphs and processes when there is room, and three plain rows when the window
//! is made small enough to keep beside other work.

use std::time::{Duration, Instant};

use gpui::{
  AnyElement, App, Context, Div, Entity, FontWeight, Hsla, IntoElement, ParentElement,
  Render, Role, SharedString, StyleRefinement, Styled, Task, Toggled, Window, div,
  prelude::*, px, relative,
};
use gpui_component::{scroll::ScrollableElement, tooltip::Tooltip};
use hardviz_core::models::{
  FanSpeedStatus, GpuClockLimitReason, GpuClockLimits, GpuMetric, MetricsSnapshot,
  MotherboardNotAnswered, ProviderAttemptOutcome, SensorSupport,
};

use super::process_table::{Kind, ProcessTable, Row};
use crate::{
  format,
  i18n::{Text, message, t},
  live::{Gpu, Inventory, Live, Loadable, ProcessesRead, Slide, WINDOW, memory_type},
  settings::Settings,
  theme::{Palette, color, metric},
  ui::{
    chart::{Axis, Chart, ChartEvent, Series, Span, Sparkline},
    gauge::Gauge,
    icon::Icon,
    layout::{columns, content_width, is_compact, is_narrow},
    parts::{
      CARD_PADDING, card, heading, note, numeric, pill, placeholder, screen_title,
      skeleton,
    },
  },
};

/// From this width the graph and the process list sit side by side.
const WIDE: f32 = 1_140.;
/// Between the graph and the process list.
const GAP: f32 = 12.;
const GAUGE: f32 = 116.;
/// Gaps between the three cards.
const CARD_GAPS: f32 = 24.;
/// Card width not available to its two gauges.
const GAUGE_MARGINS: f32 = 40.;
const CORE_WIDTH: f32 = 180.;
const SENSOR_WIDTH: f32 = 250.;
/// Between two steps of the moving charts. A chart moves by less than 20 pixels
/// per second, so more steps would not look smoother.
const STEP: Duration = Duration::from_millis(33);

pub struct Performance {
  live: Entity<Live>,
  inventory: Entity<Inventory>,
  table: Entity<ProcessTable>,
  hover: Option<usize>,
  /// Redraws the charts while someone can see them move.
  motion: Option<Task<()>>,
}

/// What a live chart shows of the kept samples.
fn span(live: &Live, cx: &App) -> Span {
  // Without motion the newest reading stays at the right edge.
  let ahead = if cx.reduce_motion() {
    0.
  } else {
    live.slide.ahead(Instant::now())
  };
  Span::moving(WINDOW, ahead)
}

impl Performance {
  pub fn new(
    live: Entity<Live>,
    inventory: Entity<Inventory>,
    window: &mut Window,
    cx: &mut Context<Self>,
  ) -> Self {
    let table = cx.new(|cx| ProcessTable::new(Kind::Live, window, cx));
    cx.observe(&live, |_, _, cx| cx.notify()).detach();
    cx.subscribe(&live, |this, live, _: &ProcessesRead, cx| {
      if let Loadable::Ready(processes) = &live.read(cx).processes {
        let rows = processes.iter().map(Row::from).collect();
        this.table.update(cx, |table, cx| table.set_rows(rows, cx));
      }
    })
    .detach();
    cx.observe(&inventory, |_, _, cx| cx.notify()).detach();
    Self {
      live,
      inventory,
      table,
      hover: None,
      motion: None,
    }
  }

  pub fn set_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
    let moves = visible && !cx.reduce_motion();
    if self.motion.is_some() == moves {
      return;
    }
    self.motion = moves.then(|| {
      cx.spawn(async move |this, cx| {
        while this.update(cx, |_, cx| cx.notify()).is_ok() {
          cx.background_executor().timer(STEP).await;
        }
      })
    });
  }

  fn cards(
    &self,
    snapshot: &MetricsSnapshot,
    width: f32,
    stacked: bool,
    cx: &App,
  ) -> Div {
    let live = self.live.read(cx);
    let gauge = if stacked {
      GAUGE
    } else {
      gauge_diameter(width)
    };
    div()
      .flex()
      .when(stacked, |cards| cards.flex_col())
      .flex_none()
      .gap_3()
      .child(self.cpu_card(snapshot, live, gauge, cx))
      .child(self.memory_card(snapshot, live, gauge, cx))
      .child(self.gpu_card(live, gauge, cx))
  }

  fn cpu_card(
    &self,
    snapshot: &MetricsSnapshot,
    live: &Live,
    gauge: f32,
    cx: &App,
  ) -> Div {
    let mut facts = Vec::new();
    if let Some(cpu) = self.inventory.read(cx).cpu.ready() {
      if cpu.info.clock > 0 {
        facts.push(format!("{} {}", cpu.info.clock, cpu.info.clock_unit));
      }
      facts.push(format!("{}C/{}T", cpu.info.core_count, cpu.threads));
    }
    if let Some(watts) = snapshot.power_draw.cpu_watts {
      facts.push(format!("{watts:.1} W"));
    }
    let estimated = snapshot.cpu_temperature.is_some()
      && !snapshot
        .sensor_temperatures
        .iter()
        .any(|sensor| sensor.name.starts_with("CPU ") && sensor.name.contains("PawnIO"));
    instrument(
      Instrument {
        id: "cpu",
        gauge,
        symbol: Icon::Cpu,
        name: "CPU",
        color: color(metric::CPU),
        usage: Some(snapshot.cpu_usage),
        temperature: snapshot.cpu_temperature,
        points: live.cpu.points(),
        span: span(live, cx),
        facts,
        limit: None,
        note: (cfg!(windows) && estimated).then_some(Text::EstimatedTemperature),
      },
      None,
      cx,
    )
  }

  fn memory_card(
    &self,
    snapshot: &MetricsSnapshot,
    live: &Live,
    gauge: f32,
    cx: &App,
  ) -> Div {
    let mut facts = Vec::new();
    if let Some(memory) = self.inventory.read(cx).memory.ready() {
      facts.extend(memory_type(memory));
      if memory.clock > 0 {
        facts.push(format!("{} {}", memory.clock, memory.clock_unit));
      }
    }
    let amount = live.memory_bytes.map(|bytes| {
      pill(
        format!(
          "{:.1} / {:.1} GB",
          format::gibibytes(bytes.used),
          format::gibibytes(bytes.total)
        ),
        cx,
      )
      .into_any_element()
    });
    instrument(
      Instrument {
        id: "memory",
        gauge,
        symbol: Icon::Memory,
        name: "RAM",
        color: color(metric::MEMORY),
        usage: Some(snapshot.memory_usage),
        temperature: None,
        points: live.memory.points(),
        span: span(live, cx),
        facts,
        limit: None,
        note: None,
      },
      amount,
      cx,
    )
  }

  fn gpu_card(&self, live: &Live, gauge: f32, cx: &App) -> Div {
    let Some(gpu) = live.gpu() else {
      return card(cx)
        .flex_1()
        .min_w_0()
        .child(heading(Icon::GraphicsCard, color(metric::GPU), "GPU", cx))
        .child(placeholder(t(cx, Text::NoGpu), cx));
    };
    instrument(
      Instrument {
        id: "gpu",
        gauge,
        symbol: Icon::GraphicsCard,
        name: "GPU",
        color: color(metric::GPU),
        usage: gpu.latest.gpu_usage,
        temperature: gpu.latest.gpu_temperature,
        points: gpu.usage.points(),
        span: span(live, cx),
        facts: self.gpu_facts(gpu, cx),
        limit: clock_limit(&gpu.latest, cx),
        note: (!gpu.is_live()).then_some(Text::GpuStale),
      },
      Some(self.gpu_choice(live, gpu, cx)),
      cx,
    )
  }

  fn gpu_facts(&self, gpu: &Gpu, cx: &App) -> Vec<String> {
    let mut facts = Vec::new();
    let clocks = &gpu.latest.gpu_clocks;
    if let Some(megahertz) = clocks.core_mhz {
      facts.push(message::gpu_core_clock(cx, megahertz));
    }
    if let Some(megahertz) = clocks.memory_mhz {
      facts.push(message::gpu_memory_clock(cx, megahertz));
    }
    if clocks.support == SensorSupport::Unsupported {
      facts.push(t(cx, Text::GpuClocksUnsupported).to_owned());
    }
    if let Some(kib) = gpu.latest.gpu_dedicated_memory_usage_kb {
      let used = kib / (1024. * 1024.);
      let total = self.inventory.read(cx).gpu_memory_gib(&gpu.latest.gpu_name);
      facts.push(match total {
        Some(total) => format!("VRAM {used:.1}/{total:.0} GB"),
        None => format!("VRAM {used:.1} GB"),
      });
    }
    if let Some(level) = gpu.latest.gpu_cooler_level {
      facts.push(message::fan_level(cx, level));
    }
    facts
  }

  /// The adapter's name, or one pill per adapter when there is a choice.
  fn gpu_choice(&self, live: &Live, current: &Gpu, cx: &App) -> AnyElement {
    let palette = Palette::get(cx);
    if live.gpus.len() == 1 {
      let name = format::short_gpu_name(&current.latest.gpu_name).to_owned();
      return note(name, cx).truncate().into_any_element();
    }
    div()
      .id("gpus")
      .role(Role::RadioGroup)
      .aria_label("GPU")
      .flex()
      .gap_1()
      .min_w_0()
      .children(live.gpus.iter().enumerate().map(|(index, gpu)| {
        let id = gpu.latest.gpu_id.clone();
        let active = id == current.latest.gpu_id;
        let number = live.gpu_number(index);
        let name = SharedString::from(match number {
          Some(number) => format!("{} #{number}", gpu.latest.gpu_name),
          None => gpu.latest.gpu_name.clone(),
        });
        let label = format::short_gpu_name(&gpu.latest.gpu_name).to_owned();
        let live = self.live.clone();
        div()
          .id(("gpu", index))
          .role(Role::RadioButton)
          .aria_label(name.clone())
          .aria_toggled(if active {
            Toggled::True
          } else {
            Toggled::False
          })
          .tab_index(0)
          .flex()
          .gap_1()
          .min_w_0()
          .max_w(px(120.))
          .px_2()
          .py(px(2.))
          .rounded(px(12.))
          .text_size(px(11.))
          .line_height(px(16.))
          .cursor_pointer()
          .map(|pill| {
            if active {
              pill
                .bg(palette.primary)
                .text_color(palette.primary_foreground)
            } else {
              pill
                .text_color(palette.muted_foreground)
                .hover(|style| style.bg(palette.muted))
            }
          })
          .focus_visible(|style| style.border_1().border_color(palette.foreground))
          .tooltip(move |window, cx| Tooltip::new(name.clone()).build(window, cx))
          .on_click(move |_, _, cx| {
            live.update(cx, |live, cx| live.select_gpu(id.clone(), cx));
          })
          .child(div().min_w_0().truncate().child(label))
          // Outside the name, so that a narrow card does not cut it off.
          .children(number.map(|number| div().flex_none().child(format!("#{number}"))))
      }))
      .into_any_element()
  }

  fn graph(&self, window: &Window, cx: &mut Context<Self>) -> Div {
    // Windows does not report the pointer leaving the window as a move.
    let hover = self.hover.filter(|_| window.is_window_hovered());
    let live = self.live.read(cx);
    let palette = Palette::get(cx);
    let gpu = live.gpu().map(|gpu| gpu.usage.points());
    let lines: Vec<(&str, u32, Vec<Option<f32>>)> = [
      Some(("CPU", metric::CPU, live.cpu.points())),
      Some(("RAM", metric::MEMORY, live.memory.points())),
      gpu.map(|points| ("GPU", metric::GPU, points)),
    ]
    .into_iter()
    .flatten()
    .collect();

    // The legend doubles as the readout, so the numbers never cover the lines.
    let legend =
      div()
        .flex()
        .gap_4()
        .children(lines.iter().map(|(name, hue, points)| {
          let value = hover.map_or(points.last(), |index| points.get(index));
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
                .bg(color(*hue)),
            )
            .child(*name)
            .child(
              numeric(format::percent(value.copied().flatten()))
                .w(px(36.))
                .text_right(),
            )
        }));
    let moment = match hover {
      Some(index) => {
        let newest = lines.first().map_or(0, |(_, _, points)| points.len() - 1);
        message::seconds_ago(cx, newest.saturating_sub(index))
      }
      None => t(cx, Text::LastMinute).to_owned(),
    };
    let series = lines
      .into_iter()
      .map(|(_, hue, points)| Series::line(color(hue), points).area())
      .collect();
    let edge = if cx.reduce_motion() { 0 } else { Slide::DELAY };
    let times = [60, 45, 30, 15, 0]
      .into_iter()
      .filter(|ago| (edge..edge + WINDOW).contains(ago))
      .map(|ago| {
        let fraction = 1. - (ago - edge) as f32 / (WINDOW - 1) as f32;
        (fraction, format!("{} s", -(ago as i32)).into())
      })
      .collect();
    let span = span(live, cx);

    card(cx)
      .child(
        div()
          .flex()
          .flex_wrap()
          .items_center()
          .justify_between()
          .gap_x_4()
          .child(heading(
            Icon::ChartLine,
            color(metric::CPU),
            t(cx, Text::UsageGraph),
            cx,
          ))
          .child(legend),
      )
      .child(
        div()
          .id("usage-graph")
          .role(Role::Image)
          .aria_label(t(cx, Text::UsageGraph))
          .flex_1()
          .min_h_0()
          .mt_3()
          .on_hover(cx.listener(|this, inside: &bool, _, cx| {
            if !inside {
              this.hover = None;
              cx.notify();
            }
          }))
          .child(
            Chart::new(series, Axis::percent())
              .span(span)
              .fixed_times(times)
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
              }),
          ),
      )
      .child(
        note(moment, cx)
          .text_color(palette.muted_foreground)
          .text_right(),
      )
  }

  fn processes(&self, live: &Live, cx: &App) -> Div {
    let body = match &live.processes {
      Loadable::Loading => skeleton(200.),
      Loadable::Failed => placeholder(t(cx, Text::ProcessesFailed), cx)
        .text_color(Palette::get(cx).danger)
        .into_any_element(),
      // Reused while the charts move, because nothing in it changed.
      Loadable::Ready(_) => self
        .table
        .clone()
        .cached(StyleRefinement::default().size_full())
        .into_any_element(),
    };
    card(cx)
      .child(
        div()
          .flex()
          .items_center()
          .justify_between()
          .gap_2()
          .child(heading(
            Icon::List,
            Palette::get(cx).process,
            t(cx, Text::LiveProcesses),
            cx,
          ))
          .child(self.table.read(cx).search_field()),
      )
      .child(div().flex_1().min_h_0().mt_2().child(body))
  }
}

/// The reasons worth a line. The driver also reports some that say nothing about a
/// problem: a GeForce RTX 5080 reports a reliability limit while nearly idle.
fn clock_limit(gpu: &GpuMetric, cx: &App) -> Option<String> {
  let GpuClockLimits::Reported(reasons) = &gpu.gpu_clock_limits else {
    return None;
  };
  let names: Vec<_> = reasons
    .iter()
    .filter_map(|reason| match reason {
      GpuClockLimitReason::PowerLimit => Some(Text::LimitedByPower),
      GpuClockLimitReason::Thermal => Some(Text::LimitedByTemperature),
      GpuClockLimitReason::HardwareSlowdown => Some(Text::LimitedByHardware),
      _ => None,
    })
    .map(|name| t(cx, name))
    .collect();
  Some(if names.is_empty() {
    String::new()
  } else {
    message::gpu_clock_limit(cx, names.join(", "))
  })
}

struct Instrument {
  id: &'static str,
  gauge: f32,
  symbol: Icon,
  name: &'static str,
  color: Hsla,
  usage: Option<f32>,
  temperature: Option<f32>,
  points: Vec<Option<f32>>,
  span: Span,
  facts: Vec<String>,
  /// Has a line of its own, empty while there is nothing to say: what holds the
  /// clocks down can change every second, and the screen below must not move.
  limit: Option<String>,
  note: Option<Text>,
}

fn gauge_diameter(content_width: f32) -> f32 {
  let card = (content_width - CARD_GAPS) / 3.;
  ((card - GAUGE_MARGINS) / 2.).min(GAUGE)
}

fn instrument(data: Instrument, aside: Option<AnyElement>, cx: &App) -> Div {
  let palette = Palette::get(cx);
  let unit = Settings::get(cx).values().temperature_unit;
  let usage = Gauge {
    id: "usage",
    diameter: data.gauge,
    fraction: data.usage.map(|value| value / 100.),
    text: format::percent(data.usage).into(),
    label: t(cx, Text::Usage).into(),
    icon: Icon::Lightning,
    color: palette.usage,
  };
  let temperature = data.temperature.map(|celsius| Gauge {
    id: "temperature",
    diameter: data.gauge,
    fraction: Some(celsius / 100.),
    text: format::temperature(Some(celsius), unit).into(),
    label: t(cx, Text::Temperature).into(),
    icon: Icon::Thermometer,
    color: palette.temperature,
  });
  card(cx).flex_1().min_w_0().child(
    div()
      .id(data.id)
      .flex()
      .flex_col()
      .gap_2()
      .child(
        div()
          .flex()
          .items_center()
          .justify_between()
          .gap_2()
          .h(px(24.))
          .child(heading(data.symbol, data.color, data.name, cx).flex_none())
          .children(aside),
      )
      .child(
        div()
          .flex()
          .justify_around()
          .child(usage)
          .children(temperature),
      )
      .child(div().h(px(36.)).child(Sparkline {
        color: data.color,
        points: data.points,
        span: data.span,
      }))
      .child(facts_line(cx).children(data.facts))
      .children(
        data
          .limit
          .map(|limit| facts_line(cx).child(div().w_full().child(limit))),
      )
      .children(data.note.map(|text| note(t(cx, text), cx))),
  )
}

fn facts_line(cx: &App) -> Div {
  div()
    .font_family("Consolas")
    .flex()
    .flex_wrap()
    .gap_x_3()
    .min_h(px(16.))
    .text_size(px(11.))
    .line_height(px(16.))
    .text_color(Palette::get(cx).muted_foreground)
}

fn cores(snapshot: &MetricsSnapshot, width: f32, cx: &App) -> Div {
  let palette = Palette::get(cx);
  let hue = color(metric::CPU);
  card(cx)
    .child(heading(Icon::Grid, hue, t(cx, Text::PerCoreUsage), cx))
    .child(
      div()
        .grid()
        .grid_cols(columns(width, CORE_WIDTH))
        .gap_x_6()
        .gap_y(px(6.))
        .mt_2()
        .children(
          snapshot
            .processors_usage
            .iter()
            .enumerate()
            .map(|(index, usage)| {
              div()
                .flex()
                .items_center()
                .gap_2()
                .text_size(px(12.))
                .child(
                  numeric(format!("P{index}"))
                    .w(px(28.))
                    .text_color(palette.muted_foreground),
                )
                .child(bar(*usage, 6., hue, cx))
                .child(numeric(format!("{usage:.0}%")).w(px(36.)).text_right())
            }),
        ),
    )
}

fn bar(value: f32, height: f32, hue: Hsla, cx: &App) -> Div {
  div()
    .flex_1()
    .h(px(height))
    .rounded_full()
    .overflow_hidden()
    .bg(Palette::get(cx).muted)
    .child(
      div()
        .h_full()
        .w(relative((value / 100.).clamp(0., 1.)))
        .rounded_full()
        .bg(hue),
    )
}

fn sensors(snapshot: &MetricsSnapshot, width: f32, cx: &App) -> Div {
  let palette = Palette::get(cx);
  let unit = Settings::get(cx).values().temperature_unit;
  let power = &snapshot.power_draw;
  let mut rows: Vec<(SharedString, SharedString)> = [
    (Text::CpuPower, power.cpu_watts),
    (Text::GpuPower, power.gpu_watts),
    (Text::AnePower, power.ane_watts),
    (Text::PackagePower, power.package_watts),
  ]
  .into_iter()
  .filter_map(|(label, watts)| {
    Some((t(cx, label).into(), format!("{:.1} W", watts?).into()))
  })
  .collect();
  rows.extend(snapshot.motherboard_temperatures.iter().map(|sensor| {
    (
      sensor.name.clone().into(),
      format::temperature(Some(sensor.temperature), unit).into(),
    )
  }));
  rows.extend(snapshot.motherboard_fan_speeds.iter().map(|fan| {
    let value = match (fan.status, fan.rpm) {
      (FanSpeedStatus::Active, Some(rpm)) => format!("{rpm} RPM"),
      (FanSpeedStatus::Inactive, _) => t(cx, Text::FanStopped).into(),
      (FanSpeedStatus::Invalid, _) => t(cx, Text::FanInvalid).into(),
      (FanSpeedStatus::Active, None) => format::MISSING.into(),
    };
    (fan.name.clone().into(), value.into())
  }));

  let panel = card(cx).child(heading(
    Icon::ThermometerLine,
    color(metric::MOTHERBOARD),
    t(cx, Text::Sensors),
    cx,
  ));
  let missing = missing_sensor_reason(snapshot);
  let is_empty = rows.is_empty();
  panel
    .child(
      div()
        .grid()
        .grid_cols(columns(width, SENSOR_WIDTH))
        .gap_x_6()
        .mt_1()
        .children(rows.into_iter().map(|(label, value)| {
          div()
            .flex()
            .justify_between()
            .gap_2()
            .py(px(6.))
            .border_b_1()
            .border_color(palette.muted_foreground.opacity(0.2))
            .text_size(px(13.))
            .child(
              div()
                .truncate()
                .text_color(palette.muted_foreground)
                .child(label),
            )
            .child(numeric(value).flex_none())
        })),
    )
    .children(
      missing
        .or(is_empty.then_some(Text::NoSensors))
        .map(|reason| note(t(cx, reason), cx).mt_2()),
    )
}

/// Why the motherboard has no readings, when the user can do something about it.
fn missing_sensor_reason(snapshot: &MetricsSnapshot) -> Option<Text> {
  match snapshot.optional_sensor_providers.motherboard_sensors? {
    ProviderAttemptOutcome::NotAnswered(MotherboardNotAnswered::ServiceUnavailable) => {
      Some(Text::SensorServiceMissing)
    }
    ProviderAttemptOutcome::NotAnswered(MotherboardNotAnswered::PawnIoUnavailable) => {
      Some(Text::PawnIoMissing)
    }
    _ => None,
  }
}

fn compact(live: &Live, snapshot: &MetricsSnapshot, cx: &App) -> Div {
  let palette = Palette::get(cx);
  let unit = Settings::get(cx).values().temperature_unit;
  let gpu = live.gpu();
  let rows = [
    Some((
      "CPU",
      metric::CPU,
      Some(snapshot.cpu_usage),
      snapshot.cpu_temperature,
      live.cpu.points(),
    )),
    Some((
      "RAM",
      metric::MEMORY,
      Some(snapshot.memory_usage),
      None,
      live.memory.points(),
    )),
    gpu.map(|gpu| {
      (
        "GPU",
        metric::GPU,
        gpu.latest.gpu_usage,
        gpu.latest.gpu_temperature,
        gpu.usage.points(),
      )
    }),
  ];
  let is_silent = gpu.is_some_and(|gpu| !gpu.is_live());
  div()
    .flex()
    .flex_col()
    .size_full()
    .px_4()
    .py_2()
    .children(rows.into_iter().flatten().enumerate().map(
      |(index, (name, hue, usage, temperature, points))| {
        div()
          .flex()
          .flex_1()
          .min_h_0()
          .items_center()
          .gap_3()
          .py_2()
          .when(index > 0, |row| {
            row
              .border_t_1()
              .border_color(palette.muted_foreground.opacity(0.2))
          })
          .child(
            div()
              .w(px(36.))
              .text_size(px(12.))
              .font_weight(FontWeight::SEMIBOLD)
              .text_color(palette.muted_foreground)
              .child(name),
          )
          .child(div().flex().min_w(px(48.)).w(px(96.)).child(bar(
            usage.unwrap_or_default(),
            8.,
            color(hue),
            cx,
          )))
          .child(
            numeric(format::percent(usage))
              .w(px(52.))
              .text_right()
              .text_size(px(18.))
              .font_weight(FontWeight::SEMIBOLD),
          )
          .child(
            numeric(
              temperature
                .map(|value| format::temperature(Some(value), unit))
                .unwrap_or_default(),
            )
            .w(px(44.))
            .text_right()
            .text_size(px(12.))
            .text_color(palette.muted_foreground),
          )
          .child(
            div()
              .flex_1()
              .min_w(px(40.))
              .h_full()
              .max_h(px(96.))
              .child(Sparkline {
                color: color(hue),
                points,
                span: span(live, cx),
              }),
          )
      },
    ))
    .children(is_silent.then(|| note(t(cx, Text::GpuStale), cx).flex_none()))
}

fn loading(cx: &App) -> Div {
  div()
    .flex()
    .flex_col()
    .gap_4()
    .p_8()
    .child(
      div()
        .id("loading")
        .role(Role::Status)
        .aria_label(t(cx, Text::Loading))
        .flex()
        .gap_3()
        .children((0..3).map(|_| skeleton(230.))),
    )
    .child(skeleton(320.))
}

impl Render for Performance {
  fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
    let live = self.live.clone();
    let live = live.read(cx);
    let Some(snapshot) = live.latest.clone() else {
      return loading(cx).into_any_element();
    };
    if is_compact(window) {
      return compact(live, &snapshot, cx).into_any_element();
    }
    let width = content_width(window, cx);
    let wide = width >= WIDE;
    let processes = if wide { (width - GAP) / 2. } else { width };
    self.table.update(cx, |table, _| {
      table.set_width(processes - 2. * CARD_PADDING);
    });

    let graph = self.graph(window, cx);
    let live = self.live.read(cx);
    let title = screen_title(Icon::Gauge, Text::Performance, cx);
    let main = if wide {
      div()
        .flex()
        .flex_none()
        .gap(px(GAP))
        .h(px(420.))
        .child(graph.flex_1().min_w_0())
        .child(self.processes(live, cx).flex_1().min_w_0())
    } else {
      div()
        .flex()
        .flex_col()
        .flex_none()
        .gap_3()
        .child(graph.h(px(320.)))
        .child(self.processes(live, cx).h(px(400.)))
    };
    div()
      .flex()
      .flex_col()
      .size_full()
      .gap_3()
      .px_8()
      .py_6()
      .child(title)
      .child(self.cards(&snapshot, width, is_narrow(window), cx))
      .child(main)
      .child(cores(&snapshot, width, cx).flex_none())
      .child(sensors(&snapshot, width, cx).flex_none())
      .overflow_y_scrollbar()
      .into_any_element()
  }
}
