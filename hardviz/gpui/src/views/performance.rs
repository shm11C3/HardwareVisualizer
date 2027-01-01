//! The live screen. Its layout follows the size of the window: cards with
//! graphs and processes when there is room, and three plain rows when the window
//! is made small enough to keep beside other work.

use std::time::{Duration, Instant};

use gpui::{
  AnyElement, App, Context, Div, Entity, FocusHandle, Hsla, IntoElement, ParentElement,
  Render, Role, ScrollHandle, SharedString, StyleRefinement, Styled, Task, Toggled,
  Window, div, prelude::*, px, relative,
};
use gpui_base::{ScrollBounce, cached_unless_a11y};
use gpui_component::{
  InteractiveElementExt, scroll::ScrollableElement, tooltip::Tooltip,
};
use hardviz_core::models::{
  GpuClockLimitReason, GpuClockLimits, GpuMetric, MetricsSnapshot, SensorSupport,
};
use serde::{Deserialize, Serialize};

use super::gpu_clocks::GpuClocks;
use super::live_graph::{LiveGraph, Shown};
use super::mini_monitor::{self, readings};
use super::monitor::Monitor;
use super::network;
use super::panel_editor::{HEADER, PanelEditor, Slot, panel_controls};
use super::per_core::PerCore;
use super::process_table::{ProcessTable, Row};
use super::sensors::Sensors;
use crate::{
  appearance::theme::{Palette, numeric_font},
  backend::Cpu,
  monitoring::{
    live::{
      Gpu, Inventory, Live, Loadable, ProcessesRead, Reads, Slide, WINDOW, memory_type,
    },
    panels::Panel,
  },
  saved::{
    settings::{Load, Settings},
    view_state::ViewState,
  },
  text::{
    format,
    i18n::{Text, message, t},
  },
  ui::{
    chart::{Span, Sparkline},
    gauge::Gauge,
    icon::{Icon, icon},
    label::label,
    layout::{content_width, is_compact, is_narrow},
    parts::{
      CARD_PADDING, card, expander, failure_placeholder, heading, note, pill,
      placeholder, screen_title, segmented, skeleton,
    },
  },
};

/// From this width two panels sit side by side.
const WIDE: f32 = 1_140.;
/// From this width the list of processes has all its controls beside its title, also in
/// the edit mode.
const ONE_ROW: f32 = 680.;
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

/// Saved under the names 1.x uses.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum View {
  /// Cards with panels below them.
  #[default]
  Panels,
  /// Only the graph.
  Monitor,
}

impl View {
  const ALL: [Self; 2] = [Self::Panels, Self::Monitor];

  fn label(self) -> Text {
    match self {
      Self::Panels => Text::Panels,
      Self::Monitor => Text::Monitor,
    }
  }
}

pub struct Performance {
  live: Entity<Live>,
  inventory: Entity<Inventory>,
  table: Entity<ProcessTable>,
  cores: Entity<PerCore>,
  usage: Entity<LiveGraph>,
  power: Entity<LiveGraph>,
  sensors: Entity<Sensors>,
  gpu_clocks: Entity<GpuClocks>,
  editor: Entity<PanelEditor>,
  scroll: ScrollHandle,
  monitor: Entity<Monitor>,
  is_visible: bool,
  /// Shows only the readings of the three cards.
  is_compact: bool,
  /// In the window of the mini monitor.
  is_mini: bool,
  /// Shows only the process list.
  is_enlarged: bool,
  /// Of the button that enlarges the list, which is in both layouts.
  enlarge: FocusHandle,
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

/// The labels below a live chart, which stay while its lines move.
pub fn seconds(cx: &App) -> Vec<(f32, SharedString)> {
  let edge = if cx.reduce_motion() { 0 } else { Slide::DELAY };
  [60, 45, 30, 15, 0]
    .into_iter()
    .filter(|ago| (edge..edge + WINDOW).contains(ago))
    .map(|ago| {
      let fraction = 1. - (ago - edge) as f32 / (WINDOW - 1) as f32;
      (fraction, format!("{} s", -(ago as i32)).into())
    })
    .collect()
}

impl Performance {
  pub fn new(
    live: Entity<Live>,
    inventory: Entity<Inventory>,
    is_mini: bool,
    window: &mut Window,
    cx: &mut Context<Self>,
  ) -> Self {
    let table = cx.new(|cx| ProcessTable::new(window, cx));
    let cores = cx.new(|_| PerCore::new(live.clone()));
    let usage = cx.new(|_| LiveGraph::new(live.clone(), Shown::Usage));
    let power = cx.new(|_| LiveGraph::new(live.clone(), Shown::Power));
    let sensors = cx.new(|cx| Sensors::new(live.clone(), cx));
    let gpu_clocks = cx.new(|_| GpuClocks::new(live.clone()));
    let scroll = ScrollHandle::new();
    let editor = PanelEditor::start(scroll.clone(), cx);
    cx.observe(&editor, |_, _, cx| cx.notify()).detach();
    let monitor = cx.new(|cx| Monitor::new(live.clone(), cx));
    ViewState::observe(cx, Self::sync);
    cx.observe(&live, |this, _, cx| {
      // The system can ask for less motion at any time.
      this.move_charts(cx);
      cx.notify();
    })
    .detach();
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
      gpu_clocks,
      editor,
      scroll,
      monitor,
      is_visible: false,
      is_compact: false,
      is_mini,
      is_enlarged: false,
      enlarge: cx.focus_handle().tab_stop(true),
      motion: None,
    }
  }

  pub fn set_visible(&mut self, visible: bool, compact: bool, cx: &mut Context<Self>) {
    self.is_visible = visible;
    self.is_compact = compact || self.is_mini;
    self.sync(cx);
  }

  /// Another screen takes its place. A window that is only out of sight comes back as it
  /// was.
  pub fn leave(&self, cx: &mut App) {
    self
      .editor
      .update(cx, |editor, cx| editor.set_editing(false, cx));
  }

  fn enlarge(&mut self, is_enlarged: bool, window: &mut Window, cx: &mut Context<Self>) {
    self.is_enlarged = is_enlarged;
    self.enlarge.focus(window, cx);
    self.sync(cx);
    cx.notify();
  }

  /// The Escape key. The window hears it, because a focused row can be scrolled
  /// away and takes the focus out of this screen.
  pub fn leave_enlarged(&mut self, window: &mut Window, cx: &mut Context<Self>) {
    if self.is_enlarged && self.is_visible && !self.is_compact {
      self.enlarge(false, window, cx);
    }
  }

  fn move_charts(&mut self, cx: &mut Context<Self>) {
    let is_panels = ViewState::get(cx).performance_view == View::Panels;
    let is_list_only = self.is_enlarged && is_panels && !self.is_compact;
    let moves = self.is_visible && !is_list_only && !cx.reduce_motion();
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
    let view = ViewState::get(cx).performance_view;
    // A small window shows only the readings, except in Monitor.
    let is_full = self.is_visible && !self.is_compact;
    let has_panels = is_full && view == View::Panels;
    let shows = |panel| {
      has_panels
        && panels.is_visible(panel)
        && (!self.is_enlarged || panel == Panel::Processes)
    };
    let (sensors, processes) = (shows(Panel::Sensors), shows(Panel::Processes));
    self
      .sensors
      .update(cx, |view, cx| view.set_visible(sensors, cx));
    let network = shows(Panel::Network);
    self.inventory.update(cx, |inventory, cx| {
      inventory.set_network_visible(network, cx);
    });
    let is_monitor = self.is_visible && view == View::Monitor && !self.is_mini;
    let reads = if processes {
      Some(Reads::Processes)
    } else {
      // The RAM card and Monitor say how many bytes are in use.
      (is_full || is_monitor).then_some(Reads::Memory)
    };
    self.live.update(cx, |live, cx| live.set_reads(reads, cx));
    self.move_charts(cx);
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
        facts: cpu_facts(snapshot, self.inventory.read(cx), cx),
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
      Some(gpu_choice(&self.live, gpu, cx)),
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

  /// One panel, `width` wide. In a row it is as high as its neighbor.
  fn panel(
    &self,
    panel: Panel,
    width: f32,
    is_wide: bool,
    window: &Window,
    cx: &mut Context<Self>,
  ) -> Slot {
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
        let live = self.live.read(cx);
        let processes = self.processes(live, width, window, cx).size_full();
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
      Panel::GpuClocks => {
        self
          .gpu_clocks
          .update(cx, |clocks, _| clocks.set_width(width));
        div().child(self.gpu_clocks.clone())
      }
      Panel::Network => div().child(network::panel(&self.inventory, width, cx)),
    };
    let content = content.relative().flex().flex_col().flex_1().min_w_0();
    Slot::new(panel, &self.editor, content, cx)
  }

  fn header(&self, view: View, cx: &App) -> Div {
    let views = segmented(
      "performance-view",
      View::ALL.map(|view| t(cx, view.label()).into()),
      View::ALL
        .iter()
        .position(|other| *other == view)
        .unwrap_or(0),
      |index, _, cx| {
        let view = View::ALL[*index];
        ViewState::update(cx, |state| state.performance_view = view);
      },
    );
    div()
      .flex()
      .flex_none()
      .flex_wrap()
      .items_center()
      .justify_between()
      .gap_3()
      .child(screen_title(Icon::Gauge, Text::Performance, cx))
      .child(
        div()
          .flex()
          .items_center()
          .gap_2()
          .when(view == View::Panels, |bar| {
            bar.child(PanelEditor::button(&self.editor, cx))
          })
          .child(mini_monitor::open_button(cx))
          .child(views),
      )
  }

  /// The process list alone, as high as the window.
  fn enlarged(&self, width: f32, window: &Window, cx: &mut Context<Self>) -> Div {
    self.table.update(cx, |table, _| {
      table.set_width(width - 2. * CARD_PADDING);
    });
    div().size_full().px_8().py_6().child(
      self
        .processes(self.live.read(cx), width, window, cx)
        .size_full(),
    )
  }

  fn enlarge_button(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
    let palette = Palette::get(cx);
    let is_enlarged = self.is_enlarged;
    let (symbol, label) = if is_enlarged {
      (Icon::Shrink, Text::ShrinkProcesses)
    } else {
      (Icon::Enlarge, Text::EnlargeProcesses)
    };
    let label = t(cx, label);
    let button = div()
      .id("enlarge-processes")
      .role(Role::Button)
      .aria_label(label)
      .track_focus(&self.enlarge)
      .tab_index(0)
      .flex()
      .flex_none()
      .items_center()
      .justify_center()
      .size(px(28.))
      .rounded(px(8.))
      .cursor_pointer()
      .hover(|style| style.bg(palette.muted))
      .focus_visible(|style| style.border_1().border_color(palette.foreground))
      .tooltip(move |window, cx| Tooltip::new(label).build(window, cx))
      .child(icon(symbol, px(16.), palette.muted_foreground));
    let this = cx.weak_entity();
    expander(button, is_enlarged, move |window, cx| {
      let _ = this.update(cx, |this, cx| this.enlarge(!is_enlarged, window, cx));
    })
  }

  fn processes(
    &self,
    live: &Live,
    width: f32,
    window: &Window,
    cx: &Context<Self>,
  ) -> Div {
    let body = match &live.processes {
      Loadable::Loading => skeleton(200.),
      Loadable::Failed => {
        failure_placeholder("processes-failure", Text::ProcessesFailed, cx)
          .into_any_element()
      }
      // Reused while the charts move, because nothing in it changed. GPUI does not
      // report what it reuses to assistive technology.
      Loadable::Ready(_) => cached_unless_a11y(
        self.table.clone().into(),
        StyleRefinement::default().size_full(),
        window,
      ),
    };
    // All that run, whatever the search and the grouping leave in the list.
    let count = live.processes.ready();
    let count = count.map(|all| message::process_count(cx, all.len() as i64));
    let grouping = segmented(
      "process-grouping",
      [Text::GroupProcesses, Text::GroupApps].map(|text| t(cx, text).into()),
      usize::from(ViewState::get(cx).processes_by_app),
      |index, _, cx| {
        let by_app = *index == 1;
        ViewState::update(cx, |state| state.processes_by_app = by_app);
      },
    );
    let controls = div()
      .flex()
      .flex_1()
      .items_center()
      .justify_end()
      .gap_2()
      // They are higher than a heading, which is level with the one beside it.
      .my(px(-4.))
      .child(grouping)
      .child(self.table.read(cx).search_field())
      .child(self.enlarge_button(cx));
    let title = div()
      .flex()
      .items_center()
      .gap_2()
      .h(px(HEADER))
      .child(heading(
        Panel::Processes.symbol(),
        Panel::Processes.hue(cx),
        t(cx, Panel::Processes.title()),
        cx,
      ))
      .children(count.map(|count| {
        div()
          .text_size(px(12.))
          .text_color(Palette::get(cx).muted_foreground)
          .child(label(count))
      }));
    let editing = (!self.is_enlarged).then(|| panel_controls(Panel::Processes, cx));
    let editing = editing.flatten().map(|controls| {
      let place = div().flex().flex_none().items_center().h(px(HEADER));
      place.child(controls)
    });
    let row = || div().flex().flex_none().gap_x_2().gap_y_3();
    let header = if editing.is_some() && width < ONE_ROW {
      let title = row().justify_between().child(title).children(editing);
      row().flex_col().child(title).child(controls)
    } else {
      // Long words of a language can still take the controls below the title.
      let wrapping = row().flex_wrap().items_center().justify_between();
      let wrapping = wrapping.flex_1().min_w_0().child(title).child(controls);
      row().child(wrapping).children(editing)
    };
    card(cx)
      .child(header.mb_1())
      .child(div().flex_1().min_h_0().mt_2().child(body))
  }
}

/// The adapter's name, or one pill per adapter when there is a choice.
pub fn gpu_choice(entity: &Entity<Live>, current: &Gpu, cx: &App) -> AnyElement {
  let live = entity.read(cx);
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
      let live = entity.clone();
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
      .child(facts_line(cx).children(data.facts.into_iter().map(label)))
      .children(
        data
          .limit
          .map(|limit| facts_line(cx).child(div().w_full().child(label(limit)))),
      )
      .children(data.note.map(|text| note(t(cx, text), cx))),
  )
}

fn cpu_facts(snapshot: &MetricsSnapshot, inventory: &Inventory, cx: &App) -> Vec<String> {
  let mut facts = Vec::new();
  let cpu = inventory.cpu.ready();
  if let Some(megahertz) = snapshot.cpu_fastest_core_clock_mhz {
    facts.push(message::cpu_fastest_core_clock(cx, megahertz));
  } else if let Some(megahertz) = cpu.and_then(Cpu::base_clock) {
    facts.push(message::cpu_base_clock(cx, megahertz));
  }
  if let Some(cpu) = cpu {
    facts.push(format!("{}C/{}T", cpu.info.core_count, cpu.threads));
  }
  if let Some(watts) = snapshot.power_draw.cpu_watts {
    facts.push(format!("{watts:.1} W"));
  }
  facts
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
    if self.is_mini {
      return readings(&self.live, &snapshot, true, window, cx).into_any_element();
    }
    let view = ViewState::get(cx).performance_view;
    if view == View::Monitor {
      let header = self.header(view, cx).px_8().pt_6();
      return div()
        .flex()
        .flex_col()
        .size_full()
        .when(!is_compact(window), |screen| screen.child(header))
        .child(div().flex_1().min_h_0().child(self.monitor.clone()))
        .into_any_element();
    }
    if is_compact(window) {
      return readings(&self.live, &snapshot, false, window, cx).into_any_element();
    }
    let width = content_width(window, cx);
    if self.is_enlarged {
      return self.enlarged(width, window, cx).into_any_element();
    }
    let is_wide = width >= WIDE;
    let mut available = Panel::ALL.to_vec();
    available.retain(|panel| match panel {
      Panel::Power => live.power.is_known(),
      Panel::GpuClocks => live.gpu().is_some(),
      _ => true,
    });
    let columns = if is_wide { 2 } else { 1 };
    let shown = self.editor.update(cx, |editor, cx| {
      editor.arrange(available, columns, window, cx)
    });

    let mut rows = Vec::new();
    for row in shown.chunks(columns) {
      let gaps = GAP * (row.len() - 1) as f32;
      let width = (width - gaps) / row.len() as f32;
      let row = row
        .iter()
        .map(|panel| self.panel(*panel, width, is_wide, window, cx));
      rows.push(div().flex().flex_none().gap(px(GAP)).children(row));
    }
    let content = div()
      .flex()
      .flex_col()
      .flex_none()
      .min_h_full()
      .gap_3()
      .px_8()
      .py_6()
      .child(self.header(view, cx))
      .child(self.cards(&snapshot, width, is_narrow(window), cx))
      .children(PanelEditor::strip(&self.editor, cx))
      .child(PanelEditor::grid(&self.editor, rows, GAP, cx));
    let page = div()
      .id("panels")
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
      .child(ScrollBounce::new("panels-bounce", &self.scroll, page))
      .vertical_scrollbar(&self.scroll)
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
    monitoring::live::tests::{gpu, snapshot},
    saved::settings::Settings,
    views::tests::{Interface, launch, settle},
    window::main_window::live,
  };

  /// The base clock must not look like a live one.
  #[gpui::test]
  fn a_cpu_without_a_live_clock_shows_its_base_clock(cx: &mut TestAppContext) {
    let mut app = Interface::open(cx);
    let inventory = app.window.update(|_, cx| cx.new(Inventory::new));
    app.settle();
    let latest = app.window.update(|_, cx| live(cx).read(cx).latest.clone());
    let mut snapshot = (*latest.unwrap()).clone();
    let mut facts = |clock| {
      snapshot.cpu_fastest_core_clock_mhz = clock;
      snapshot.power_draw.cpu_watts = None;
      app
        .window
        .update(|_, cx| cpu_facts(&snapshot, inventory.read(cx), cx))
    };
    assert_eq!(facts(Some(4_860)), ["fastest core 4860 MHz", "8C/16T"]);
    let without = facts(None);
    if cfg!(windows) {
      assert_eq!(without, ["base 3800 MHz", "8C/16T"]);
    } else {
      assert_eq!(without, ["8C/16T"]);
    }
  }

  #[gpui::test]
  fn the_charts_stop_moving_when_the_system_asks_for_it(cx: &mut TestAppContext) {
    let runtime = launch(Settings::in_memory(), None, false, cx);
    let bus = EventBus::new();
    let live = cx.new(|cx| Live::new(bus.subscribe(), cx));
    let inventory = cx.new(Inventory::new);
    settle(&runtime, cx);
    let window = cx.windows()[0];
    let performance = cx.update_window(window, |_, window, cx| {
      cx.new(|cx| Performance::new(live, inventory, false, window, cx))
    });
    let performance = performance.unwrap();
    performance.update(cx, |view, cx| view.set_visible(true, false, cx));
    for reduces in [false, true, false] {
      cx.update(|cx| cx.set_reduce_motion(reduces));
      bus.publish(Arc::unwrap_or_clone(snapshot(Vec::new())));
      cx.run_until_parked();
      let moves = performance.read_with(cx, |view, _| view.motion.is_some());
      assert_eq!(moves, !reduces);
    }
  }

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
      cx.new(|cx| Performance::new(live.clone(), inventory, false, window, cx))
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
