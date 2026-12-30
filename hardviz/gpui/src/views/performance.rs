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
  GpuClockLimitReason, GpuClockLimits, GpuMetric, MetricsSnapshot, SensorSupport,
};

use super::live_graph::{LiveGraph, Shown};
use super::panel_menu::PanelMenu;
use super::per_core::PerCore;
use super::process_table::{Kind, ProcessTable, Row};
use super::sensors::Sensors;
use crate::{
  format,
  i18n::{Text, message, t},
  live::{Gpu, Inventory, Live, Loadable, ProcessesRead, Reads, WINDOW, memory_type},
  panels::Panel,
  settings::{Load, Settings},
  theme::{CARD_RADIUS, Palette, numeric_font},
  ui::{
    chart::{Span, Sparkline},
    gauge::Gauge,
    icon::Icon,
    layout::{content_width, is_compact, is_narrow},
    panel::panel_heading,
    parts::{
      CARD_PADDING, card, heading, note, numeric, pill, placeholder, screen_title,
      skeleton,
    },
  },
  view_state::ViewState,
};

/// From this width two panels sit side by side.
const WIDE: f32 = 1_140.;
/// Between the panels.
const GAP: f32 = 12.;
const GAUGE: f32 = 116.;
/// Gaps between the three cards.
const CARD_GAPS: f32 = 24.;
/// Card width not available to its two gauges.
const GAUGE_MARGINS: f32 = 40.;
/// Between two steps of the moving charts. A chart moves by less than 20 pixels
/// per second, so more steps would not look smoother.
const STEP: Duration = Duration::from_millis(33);

pub struct Performance {
  live: Entity<Live>,
  inventory: Entity<Inventory>,
  table: Entity<ProcessTable>,
  cores: Entity<PerCore>,
  usage: Entity<LiveGraph>,
  power: Entity<LiveGraph>,
  sensors: Entity<Sensors>,
  menu: Entity<PanelMenu>,
  /// Whether the panels are on screen.
  is_visible: bool,
  /// Redraws the charts while someone can see them move.
  motion: Option<Task<()>>,
}

/// What a live chart shows of the kept samples.
pub fn span(live: &Live, cx: &App) -> Span {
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
    let cores = cx.new(|_| PerCore::new(live.clone()));
    let usage = cx.new(|_| LiveGraph::new(live.clone(), Shown::Usage));
    let power = cx.new(|_| LiveGraph::new(live.clone(), Shown::Power));
    let sensors = cx.new(|_| Sensors::new(live.clone()));
    let menu = cx.new(|_| PanelMenu::new());
    ViewState::observe(cx, Self::sync);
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
      cores,
      usage,
      power,
      sensors,
      menu,
      is_visible: false,
      motion: None,
    }
  }

  /// `compact` shows only the readings of the three cards.
  pub fn set_visible(&mut self, visible: bool, compact: bool, cx: &mut Context<Self>) {
    self.is_visible = visible && !compact;
    self.sync(cx);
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

  /// What a hidden panel shows is not read.
  fn sync(&mut self, cx: &mut Context<Self>) {
    let panels = ViewState::get(cx).panels();
    let shows = |panel| self.is_visible && panels.is_visible(panel);
    let (sensors, processes) = (shows(Panel::Sensors), shows(Panel::Processes));
    self
      .sensors
      .update(cx, |view, cx| view.set_visible(sensors, cx));
    let reads = self.is_visible.then_some(if processes {
      Reads::Processes
    } else {
      // The RAM card says how many bytes are in use.
      Reads::Memory
    });
    self.live.update(cx, |live, cx| live.set_reads(reads, cx));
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
        color: Palette::get(cx).load(Load::Cpu),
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
        color: Palette::get(cx).load(Load::Memory),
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
        .child(heading(
          Icon::GraphicsCard,
          Palette::get(cx).load(Load::Gpu),
          "GPU",
          cx,
        ))
        .child(placeholder(t(cx, Text::NoGpu), cx));
    };
    instrument(
      Instrument {
        id: "gpu",
        gauge,
        symbol: Icon::GraphicsCard,
        name: "GPU",
        color: Palette::get(cx).load(Load::Gpu),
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

  /// One panel, `width` wide. In a row it is as high as its neighbor.
  fn panel(
    &self,
    panel: Panel,
    width: f32,
    is_wide: bool,
    cx: &mut Context<Self>,
  ) -> AnyElement {
    // A graph and a list fill the height they are given.
    let filling = |height: f32, content: AnyElement| {
      div()
        .min_h(px(height))
        .child(div().absolute().inset_0().child(content))
    };
    let content = match panel {
      Panel::Usage => filling(
        if is_wide { 420. } else { 320. },
        self.usage.clone().into_any_element(),
      ),
      Panel::Processes => {
        self.table.update(cx, |table, _| {
          table.set_width(width - 2. * CARD_PADDING);
        });
        let processes = self.processes(self.live.read(cx), cx).size_full();
        filling(
          if is_wide { 420. } else { 400. },
          processes.into_any_element(),
        )
      }
      Panel::Power => filling(240., self.power.clone().into_any_element()),
      Panel::Cores => {
        self.cores.update(cx, |cores, _| cores.set_width(width));
        div().child(self.cores.clone())
      }
      Panel::Sensors => {
        self
          .sensors
          .update(cx, |sensors, _| sensors.set_width(width));
        div().child(self.sensors.clone())
      }
    };
    let highlight = Palette::get(cx).primary;
    let landing = div()
      .id(("landing", panel as usize))
      .absolute()
      .inset_0()
      .rounded(px(CARD_RADIUS))
      .border_2()
      .border_color(gpui::transparent_black())
      .drag_over(move |style, dragged: &Panel, _, _| {
        if *dragged == panel {
          style
        } else {
          style.border_color(highlight)
        }
      })
      .on_drop(move |dragged: &Panel, _, cx| {
        ViewState::change_panels(cx, |panels| panels.move_to(*dragged, panel));
      });
    content
      .relative()
      .flex()
      .flex_col()
      .flex_1()
      .min_w_0()
      .child(landing)
      .into_any_element()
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
          .child(panel_heading(Panel::Processes, cx))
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
    .font_family(numeric_font())
    .flex()
    .flex_wrap()
    .gap_x_3()
    .min_h(px(16.))
    .text_size(px(11.))
    .line_height(px(16.))
    .text_color(Palette::get(cx).muted_foreground)
}

pub fn bar(value: f32, height: f32, hue: Hsla, cx: &App) -> Div {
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

fn compact(live: &Live, snapshot: &MetricsSnapshot, cx: &App) -> Div {
  let palette = Palette::get(cx);
  let unit = Settings::get(cx).values().temperature_unit;
  let gpu = live.gpu();
  let rows = [
    Some((
      "CPU",
      Load::Cpu,
      Some(snapshot.cpu_usage),
      snapshot.cpu_temperature,
      live.cpu.points(),
    )),
    Some((
      "RAM",
      Load::Memory,
      Some(snapshot.memory_usage),
      None,
      live.memory.points(),
    )),
    gpu.map(|gpu| {
      (
        "GPU",
        Load::Gpu,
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
      |(index, (name, load, usage, temperature, points))| {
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
            palette.load(load),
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
                color: palette.load(load),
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
    let is_wide = width >= WIDE;
    let mut available = Panel::ALL.to_vec();
    available.retain(|panel| *panel != Panel::Power || live.power.is_known());
    let panels = ViewState::get(cx).panels();
    let mut shown = panels.order();
    shown.retain(|panel| panels.is_visible(*panel) && available.contains(panel));
    self
      .menu
      .update(cx, |menu, cx| menu.set_available(available, cx));

    let mut rows = Vec::new();
    for row in shown.chunks(if is_wide { 2 } else { 1 }) {
      let gaps = GAP * (row.len() - 1) as f32;
      let width = (width - gaps) / row.len() as f32;
      let row = row
        .iter()
        .map(|panel| self.panel(*panel, width, is_wide, cx));
      rows.push(div().flex().flex_none().gap(px(GAP)).children(row));
    }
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
          .items_center()
          .justify_between()
          .gap_3()
          .child(screen_title(Icon::Gauge, Text::Performance, cx))
          .child(self.menu.clone()),
      )
      .child(self.cards(&snapshot, width, is_narrow(window), cx))
      .children(rows)
      .overflow_y_scrollbar()
      .into_any_element()
  }
}

#[cfg(test)]
mod tests {
  use std::sync::Arc;

  use gpui::TestAppContext;
  use hardviz_core::event_bus::EventBus;

  use super::*;
  use crate::{
    live::tests::{gpu, snapshot},
    settings::Settings,
    views::tests::{launch, settle},
  };

  /// Leaving one out is better than showing a zero.
  #[gpui::test]
  fn a_gpu_shows_only_what_it_reports(cx: &mut TestAppContext) {
    let runtime = launch(Settings::in_memory(), None, false, cx);
    let bus = EventBus::new();
    let live = cx.new(|cx| Live::new(bus.subscribe(), cx));
    let inventory = cx.new(Inventory::new);
    settle(&runtime, cx);
    let window = cx.windows()[0];
    let performance = cx.update_window(window, |_, window, cx| {
      cx.new(|cx| Performance::new(live.clone(), inventory, window, cx))
    });
    let performance = performance.unwrap();
    let facts = |metric: GpuMetric, cx: &mut TestAppContext| {
      bus.publish(Arc::unwrap_or_clone(snapshot(vec![metric])));
      cx.run_until_parked();
      performance.read_with(cx, |view, cx| {
        view.gpu_facts(view.live.read(cx).gpu().unwrap(), cx)
      })
    };
    let silent = gpu("a", None);
    assert_eq!(facts(silent.clone(), cx), Vec::<String>::new());

    let mut full = silent.clone();
    full.gpu_clocks.support = SensorSupport::Supported;
    full.gpu_clocks.core_mhz = Some(2_500);
    full.gpu_clocks.memory_mhz = Some(7_000);
    full.gpu_dedicated_memory_usage_kb = Some(1.5 * 1024. * 1024.);
    full.gpu_cooler_level = Some(40);
    let clocks = ["core 2500 MHz", "memory 7000 MHz"];
    let expected = [clocks[0], clocks[1], "VRAM 1.5 GB", "fan 40%"];
    assert_eq!(facts(full.clone(), cx), expected);
    // The name of a card whose size the inventory knows.
    full.gpu_name = "NVIDIA GeForce RTX 5070".into();
    let expected = [clocks[0], clocks[1], "VRAM 1.5/12 GB", "fan 40%"];
    assert_eq!(facts(full, cx), expected);

    let mut unsupported = silent;
    unsupported.gpu_clocks.support = SensorSupport::Unsupported;
    assert_eq!(facts(unsupported, cx), ["clocks not supported"]);
  }

  #[gpui::test]
  fn a_clock_limit_names_only_reasons_that_are_a_problem(cx: &mut TestAppContext) {
    use GpuClockLimitReason as Reason;

    let _runtime = launch(Settings::in_memory(), None, false, cx);
    let limit = |limits| {
      let mut gpu = gpu("a", None);
      gpu.gpu_clock_limits = limits;
      cx.read(|cx| clock_limit(&gpu, cx))
    };
    let reported =
      |reasons: &[Reason]| limit(GpuClockLimits::Reported(reasons.to_vec())).unwrap();
    assert_eq!(limit(GpuClockLimits::Unsupported), None);
    assert_eq!(reported(&[]), "");
    assert_eq!(reported(&[Reason::Idle, Reason::VoltageReliability]), "");
    assert_eq!(
      reported(&[Reason::PowerLimit, Reason::Idle, Reason::Thermal]),
      "clock limit: power limit, temperature limit"
    );
    assert_eq!(
      reported(&[Reason::HardwareSlowdown]),
      "clock limit: hardware slowdown"
    );
  }

  #[test]
  fn a_gauge_shrinks_with_its_card() {
    assert_eq!(gauge_diameter(5_000.), GAUGE);
    let narrow = 3. * (2. * 80. + GAUGE_MARGINS) + CARD_GAPS;
    assert_eq!(gauge_diameter(narrow), 80.);
  }
}
