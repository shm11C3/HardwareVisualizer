//! Recorded history. One period drives every chart and the process table, and
//! dragging across any chart narrows it. That covers what the existing app
//! spreads over its Main, GPU, Process and Snapshot tabs.

use std::{mem, time::Duration};

use chrono::Local;
use gpui::{
  AnyElement, App, ClickEvent, Context, Div, Entity, FocusHandle, IntoElement,
  MouseButton, MouseDownEvent, ParentElement, Pixels, Point, Render, ScrollHandle,
  SharedString, Styled, Subscription, Task, Window, div, prelude::*, px,
};
use gpui_component::{
  Disableable, IconName, Selectable, Sizable,
  button::{Button, ButtonVariants as _},
};

use super::{
  apps::AppsView,
  chart_card::{CHART_HEIGHT, Metric, Pointer},
  column,
  export::ExportForm,
  moment,
  range_form::{Applied, RangeForm},
};
use crate::{
  appearance::theme::{Palette, color, metric},
  backend::Backend,
  insights::history::{Band, History, Period, Range, Selection},
  monitoring::live::{Inventory, Live, Loadable},
  notices::history_problem,
  saved::{
    settings::{Load, Settings},
    view_state::{self, ViewState},
  },
  text::{
    format,
    i18n::{Text, language, message, t},
  },
  ui::{
    chart::{Axis, ChartEvent, Wheel},
    icon::Icon,
    layout::content_width,
    parts::{load_failure, note, numeric, placeholder, segmented, skeleton},
  },
};

/// From this width the charts are in two columns.
const TWO_COLUMNS: f32 = 860.;
/// How many periods the way back remembers.
const EARLIER: usize = 50;
/// The first of [`Period::ALL`] that is counted in days.
const DAYS_FROM: usize = 7;
/// Stepping quickly through periods reads only the one the user stops at.
const DEBOUNCE: Duration = Duration::from_millis(150);

/// A button that is held this long moves on until it is released.
const HOLD: Duration = Duration::from_millis(300);
/// The pause between two moves, as in 1.x.
const GLIDE: Duration = Duration::from_millis(100);
/// How much of the period one of them passes.
const GLIDE_SHARE: f64 = 0.05;
/// The title of the screen and the margins, which an enlarged chart leaves room for.
const AROUND_TAB: f32 = 94.;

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
  enlarged: Option<&'static str>,
}

pub struct HistoryView {
  live: Entity<Live>,
  inventory: Entity<Inventory>,
  period: Period,
  selection: Selection,
  /// The period the charts have shown last.
  shown: Option<Selection>,
  /// The periods before it, for the way back.
  earlier: Vec<Selection>,
  /// Open while the user enters a period.
  form: Option<(Entity<RangeForm>, Subscription)>,
  /// Goes on with a file while it is not shown.
  export: Entity<ExportForm>,
  history: Loadable<History>,
  /// A newer read is running while the previous one stays on screen.
  is_refreshing: bool,
  /// Where the pointer is, as a share of the width of a chart. It rests there while
  /// the wheel changes the period, and with it the buckets.
  hover: Option<f32>,
  /// The chart a drag started on, and the buckets it covers.
  drag: Option<Drag>,
  gpus: Vec<String>,
  are_gpus_unknown: bool,
  /// The GPU the user picked on this screen.
  gpu: Option<String>,
  /// The GPU the charts describe.
  shown_gpu: Option<String>,
  apps: Entity<AppsView>,
  /// The one chart that is shown large, in place of all of them.
  enlarged: Option<&'static str>,
  /// How far the screen around this is scrolled.
  scroll: ScrollHandle,
  /// Where it was among all charts.
  place: Point<Pixels>,
  /// Moves while a button for older or newer times is held down.
  hold: Option<Task<()>>,
  /// The last press of such a button moved already, so its release is not a click,
  /// even when the pointer left the button in between.
  has_glided: bool,
  focus: FocusHandle,
  is_visible: bool,
  reading: Option<Task<()>>,
}

impl HistoryView {
  pub fn new(
    live: Entity<Live>,
    inventory: Entity<Inventory>,
    scroll: ScrollHandle,
    window: &mut Window,
    cx: &mut Context<Self>,
  ) -> Self {
    let apps = cx.new(|cx| AppsView::new(window, cx));
    cx.on_release(|this, cx| {
      let choice = Choice {
        period: this.period,
        selection: this.selection,
        gpu: this.gpu.take(),
        enlarged: this.enlarged,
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
        enlarged: None,
      }
    });
    Self {
      live,
      inventory,
      period: choice.period,
      selection: choice.selection,
      shown: None,
      earlier: Vec::new(),
      form: None,
      export: ExportForm::shared(cx),
      history: Loadable::Loading,
      is_refreshing: false,
      hover: None,
      drag: None,
      gpus: Vec::new(),
      are_gpus_unknown: false,
      gpu: choice.gpu,
      shown_gpu: None,
      apps,
      enlarged: choice.enlarged,
      scroll,
      place: Point::default(),
      hold: None,
      has_glided: false,
      focus: cx.focus_handle(),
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
      self.hold = None;
      self.is_refreshing = false;
      self.apps.update(cx, |apps, _| apps.stop());
    }
  }

  fn select(&mut self, selection: Selection, cx: &mut Context<Self>) {
    if self.selection == selection {
      return;
    }
    self.selection = selection;
    self.read(DEBOUNCE, cx);
  }

  /// The chart on its own, or all of them again.
  fn enlarge(
    &mut self,
    chart: Option<&'static str>,
    window: &mut Window,
    cx: &mut Context<Self>,
  ) {
    if chart.is_some() {
      self.place = self.scroll.offset();
      self.scroll.set_offset(Point::default());
    } else {
      self.scroll.set_offset(self.place);
    }
    self.enlarged = chart;
    self.hover = None;
    self.drag = None;
    // The button that was pressed is gone.
    window.focus(&self.focus, cx);
    cx.notify();
  }

  /// The Escape key. The window hears it, because the focus can be anywhere when
  /// an enlarged chart comes back with a new window.
  pub fn leave_enlarged(&mut self, window: &mut Window, cx: &mut Context<Self>) {
    if self.enlarged.is_some() && self.is_visible {
      self.enlarge(None, window, cx);
    }
  }

  /// Starts to move while a button is held. The next move waits for the charts, so
  /// a long period moves more slowly instead of not being drawn at all.
  fn hold(&mut self, share: f64, cx: &mut Context<Self>) {
    self.has_glided = false;
    self.hold = Some(cx.spawn(async move |this, cx| {
      cx.background_executor().timer(HOLD).await;
      while this.update(cx, |this, cx| this.glide(share, cx)).is_ok() {
        cx.background_executor().timer(GLIDE).await;
      }
    }));
  }

  fn glide(&mut self, share: f64, cx: &mut Context<Self>) {
    if self.hold.is_none() || self.is_refreshing {
      return;
    }
    let selection = self
      .selection
      .glided(crate::clock::now(), share, self.period);
    if selection == self.selection {
      return;
    }
    // The way back leads to where the button was pressed, not to every step.
    if !mem::replace(&mut self.has_glided, true) {
      self.earlier.extend(self.shown);
    }
    self.shown = Some(selection);
    self.selection = selection;
    self.hover = None;
    self.read(Duration::ZERO, cx);
  }

  /// Whether a held button is moving the period.
  fn is_gliding(&self) -> bool {
    self.hold.is_some() && self.has_glided
  }

  fn release(&mut self, cx: &mut Context<Self>) {
    if self.hold.take().is_some() && self.has_glided {
      // The apps were left out on the way.
      self.read(Duration::ZERO, cx);
    }
  }

  /// The period before this one, or the one on screen while another is only
  /// about to be read.
  fn go_back(&mut self, cx: &mut Context<Self>) {
    let is_pending = self.shown != Some(self.selection);
    let Some(earlier) = self
      .shown
      .filter(|_| is_pending)
      .or_else(|| self.earlier.pop())
    else {
      return;
    };
    self.shown = Some(earlier);
    if let Selection::Latest(period) = earlier {
      self.period = period;
      ViewState::update(cx, |state| state.history_period = period);
    }
    self.select(earlier, cx);
  }

  fn toggle_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
    self.form = if self.form.is_some() {
      None
    } else {
      let range = self.selection.resolve(crate::clock::now());
      let form = cx.new(|cx| RangeForm::new(range, window, cx));
      let applied = cx.subscribe(&form, |this, _, Applied(selection), cx| {
        this.form = None;
        this.select(*selection, cx);
        cx.notify();
      });
      Some((form, applied))
    };
    cx.notify();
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
    let is_passing = self.is_gliding();
    // Until the user picks one here, show the GPU the live screen shows.
    let preferred = self.gpu.clone().or_else(|| {
      let live = self.live.read(cx);
      Some(live.gpu()?.latest.gpu_name.clone())
    });
    self.reading = Some(cx.spawn(async move |this, cx| {
      cx.background_executor().timer(delay).await;
      let mut is_new = true;
      loop {
        let range = selection.resolve(crate::clock::now());
        let started = this.update(cx, |this, cx| {
          if !is_passing {
            this
              .apps
              .update(cx, |apps, cx| apps.read(range, is_new, cx));
          }
        });
        if started.is_err() {
          break;
        }
        is_new = false;
        let names = cx.update(|cx| Backend::get(cx).gpu_names()).settle().await;
        let gpu = names.as_ref().ok().and_then(|names| {
          let preferred = names.iter().find(|name| Some(*name) == preferred.as_ref());
          preferred.or(names.first()).cloned()
        });
        let result = cx
          .update(|cx| Backend::get(cx).history(range, gpu.clone()))
          .settle()
          .await;
        let applied = this.update(cx, |this, cx| {
          this.are_gpus_unknown = names.is_err();
          match names {
            Ok(names) => {
              this.gpus = names;
              this.shown_gpu = gpu;
            }
            Err(error) => tracing::warn!(%error, "recorded GPU names read failed"),
          }
          this.remember(selection);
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

  /// Only a period that was on screen is worth going back to.
  fn remember(&mut self, selection: Selection) {
    if self.shown != Some(selection) {
      self.earlier.extend(self.shown.replace(selection));
      let surplus = self.earlier.len().saturating_sub(EARLIER);
      self.earlier.drain(..surplus);
    }
  }

  fn apply(&mut self, result: Result<History, String>, cx: &mut Context<Self>) {
    self.is_refreshing = false;
    self.history = match result {
      Ok(history) => {
        for error in history.errors() {
          tracing::warn!(%error, "part of the history could not be read");
        }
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
        let hover = Some(range.share_of(index));
        if self.hover == hover && !stale_drag {
          return;
        }
        self.hover = hover;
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
        self.hover = Some(range.share_of(index));
      }
      ChartEvent::Zoom { at, factor } => {
        // The chart still shows the period from before the wheel was turned.
        let anchor = range.time_at(at);
        let zoomed = self
          .selection
          .scaled(crate::clock::now(), anchor, factor.into());
        self.select(zoomed, cx);
      }
      ChartEvent::Pan(share) => {
        self.select(self.selection.moved(crate::clock::now(), share.into()), cx);
      }
      ChartEvent::Release => {
        let Some(drag) = self.drag.take() else {
          return;
        };
        if let Some(selection) = range.zoom(drag.from, drag.to) {
          // It may have been released off the charts, which nothing tells later.
          self.hover = None;
          self.select(selection, cx);
        }
      }
    }
    cx.notify();
  }

  /// Moves by half a period when it is pressed, and on and on while it is held.
  fn mover(
    &self,
    id: &'static str,
    name: Text,
    is_disabled: bool,
    share: f64,
    cx: &mut Context<Self>,
  ) -> impl IntoElement {
    let button = Button::new(id)
      .outline()
      .small()
      .disabled(is_disabled)
      .label(t(cx, name))
      .tooltip(t(cx, Text::HoldToMove))
      .on_click(cx.listener(move |this, event, _, cx| {
        if this.has_glided && matches!(event, ClickEvent::Mouse(_)) {
          return;
        }
        let now = crate::clock::now();
        let selection = if share < 0. {
          this.selection.older(now)
        } else {
          this.selection.newer(now, this.period)
        };
        this.select(selection, cx);
      }));
    div()
      .id(SharedString::from(format!("hold-{id}")))
      .debug_selector(|| id.to_owned())
      .capture_any_mouse_down(cx.listener(move |this, event: &MouseDownEvent, _, cx| {
        if event.button == MouseButton::Left && !is_disabled {
          this.hold(share, cx);
        }
      }))
      .capture_any_mouse_up(cx.listener(|this, _, _, cx| this.release(cx)))
      .on_hover(cx.listener(|this, inside: &bool, _, cx| {
        if !inside {
          this.release(cx);
        }
      }))
      .child(button)
  }

  /// Zooms around the middle of the period.
  fn zoom(
    &self,
    id: &'static str,
    label: &'static str,
    name: Text,
    factor: f64,
    cx: &mut Context<Self>,
  ) -> Button {
    Button::new(id)
      .outline()
      .small()
      .label(label)
      .accessibility_label(t(cx, name))
      .tooltip(t(cx, name))
      .on_click(cx.listener(move |this, _, _, cx| {
        let now = crate::clock::now();
        let range = this.selection.resolve(now);
        let middle = range.start + (range.end - range.start) / 2;
        let middle = middle.timestamp_millis();
        this.select(this.selection.scaled(now, middle, factor), cx);
      }))
  }

  fn controls(&self, cx: &mut Context<Self>) -> Div {
    let is_latest = matches!(self.selection, Selection::Latest(_));
    // In two parts, so that a narrow window shows them on two lines.
    let (hours, days) = Period::ALL.split_at(DAYS_FROM);
    let presets = [("period-hours", hours), ("period-days", days)];
    let presets = presets.map(|(id, periods)| {
      let selected = periods
        .iter()
        .position(|period| is_latest && *period == self.period)
        // No tab is active while a period the user picked is on screen.
        .unwrap_or(usize::MAX);
      segmented(
        id,
        periods.iter().map(|period| period.name(cx).into()),
        selected,
        cx.listener(|this, index: &usize, _, cx| {
          if let Some(period) = periods.get(*index) {
            this.period = *period;
            ViewState::update(cx, |state| state.history_period = *period);
            this.select(Selection::Latest(*period), cx);
          }
        }),
      )
    });
    let range = self.selection.resolve(crate::clock::now());
    let language = Settings::get(cx).language();
    div()
      .flex()
      .flex_wrap()
      .flex_none()
      .items_center()
      .gap_3()
      .children(presets)
      .child(
        div()
          .flex()
          .gap_1()
          .child(self.mover("older", Text::Older, false, -GLIDE_SHARE, cx))
          .child(self.mover("newer", Text::Newer, is_latest, GLIDE_SHARE, cx))
          .child(self.zoom("zoom-out", "−", Text::ZoomOut, 2., cx))
          .child(self.zoom("zoom-in", "+", Text::ZoomIn, 0.5, cx))
          .child(
            Button::new("back")
              .outline()
              .small()
              .disabled(self.earlier.is_empty())
              .label(t(cx, Text::PreviousPeriod))
              .on_click(cx.listener(|this, _, _, cx| this.go_back(cx))),
          )
          .child(
            Button::new("custom-range")
              .outline()
              .small()
              .selected(self.form.is_some())
              .label(t(cx, Text::ExactPeriod))
              .on_click(cx.listener(|this, _, window, cx| this.toggle_form(window, cx))),
          )
          .child(
            Button::new("export")
              .outline()
              .small()
              .selected(self.export.read(cx).is_open())
              .label(t(cx, Text::ExportCsv))
              .on_click(cx.listener(|this, _, _, cx| {
                this.export.update(cx, |form, _| form.toggle());
                cx.notify();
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
    height: f32,
    hover: Option<f32>,
    cx: &mut Context<Self>,
  ) -> Vec<AnyElement> {
    if let Some(notice) = history_problem::notice(cx) {
      return vec![notice];
    }
    let mut parts = vec![self.controls(cx).into_any_element()];
    if let Some((form, _)) = &self.form {
      parts.push(form.clone().into_any_element());
    }
    if self.export.read(cx).is_open() {
      let selection = self.selection;
      self
        .export
        .update(cx, |form, _| form.set_selection(selection));
      parts.push(self.export.clone().into_any_element());
    }
    if !Settings::get(cx).values().core.hardware_archive.enabled {
      parts.push(note(t(cx, Text::RecordingOff), cx).into_any_element());
    }
    let start = self.selection.resolve(crate::clock::now()).start;
    if let Some(since) = Settings::get(cx).history_kept_since()
      && start < since
    {
      let pattern = language(cx).date_pattern();
      let since = since.with_timezone(&Local).format(pattern);
      parts.push(note(message::history_kept_since(cx, since), cx).into_any_element());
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

    let hint = if self.enlarged.is_some() {
      t(cx, Text::EnlargedHint).into()
    } else {
      message::drag_to_zoom(cx, zoom_key(cx))
    };
    parts.push(note(hint, cx).flex_none().into_any_element());
    if self.gpus.len() > 1 {
      parts.push(self.gpu_choice(cx));
    }
    if self.are_gpus_unknown {
      parts.push(
        load_failure(
          "retry-gpus",
          Text::GpuNamesFailed,
          cx.listener(|this, _, _, cx| this.read(Duration::ZERO, cx)),
          cx,
        )
        .flex_none()
        .into_any_element(),
      );
    }
    let unit = Settings::get(cx).values().temperature_unit;
    let palette = Palette::get(cx);
    let percent = |value: f32| format!("{value:.0}%");
    let mut charts = vec![
      Metric::new(
        "cpu",
        Text::CpuUsage,
        Icon::Cpu,
        palette.load(Load::Cpu),
        &history.cpu,
      )
      .show(Axis::percent(), percent),
      Metric::new(
        "memory",
        Text::MemoryUsage,
        Icon::Memory,
        palette.load(Load::Memory),
        &history.memory,
      )
      .show(Axis::percent(), percent),
      Metric::new(
        "cpu-temperature",
        Text::CpuTemperature,
        Icon::ThermometerLine,
        color(metric::TEMPERATURE),
        &history.cpu_temperature,
      )
      .temperature(unit),
    ];
    let power = &history.power;
    for (id, title, symbol, hue, band) in [
      (
        "cpu-power",
        Text::CpuPowerHistory,
        Icon::Cpu,
        palette.load(Load::Cpu),
        &power.cpu,
      ),
      (
        "package-power",
        Text::PackagePowerHistory,
        Icon::Cpu,
        color(metric::PACKAGE),
        &power.package,
      ),
      (
        "ane-power",
        Text::AnePowerHistory,
        Icon::Cpu,
        color(metric::ANE),
        &power.ane,
      ),
      (
        "gpu-power",
        Text::GpuPowerHistory,
        Icon::GraphicsCard,
        palette.load(Load::Gpu),
        &power.gpu,
      ),
    ] {
      charts.extend(Metric::new(id, title, symbol, hue, band).if_reported(
        10.,
        |value| format!("{value:.0} W"),
        |value| format!("{value:.1} W"),
      ));
    }
    if let Some(gpu) = &history.gpu {
      let hue = Icon::GraphicsCard;
      charts.push(
        Metric::new(
          "gpu",
          Text::GpuUsage,
          hue,
          palette.load(Load::Gpu),
          &gpu.usage,
        )
        .show(Axis::percent(), percent),
      );
      charts.push(
        Metric::new(
          "gpu-temperature",
          Text::GpuTemperature,
          Icon::ThermometerLine,
          color(metric::TEMPERATURE),
          &gpu.temperature,
        )
        .temperature(unit),
      );
      let memory = Metric::new(
        "gpu-memory",
        Text::GpuMemory,
        hue,
        color(metric::GPU_MEMORY),
        &gpu.memory,
      );
      let used = gpu.memory.as_ref().ok().and_then(Band::maximum);
      let capacity = self
        .shown_gpu
        .as_ref()
        .and_then(|name| self.inventory.read(cx).gpu_memory_gib(name));
      let maximum = used.unwrap_or(1.).ceil().max(capacity.unwrap_or(1.));
      let gigabytes = |value: f32| format!("{value:.1} GB");
      charts.push(memory.show(
        Axis::from_zero(maximum, |value| format!("{value:.1}")),
        gigabytes,
      ));
      for (id, title, hue, band) in [
        (
          "gpu-clock",
          Text::GpuClockHistory,
          palette.load(Load::Gpu),
          &gpu.core_clock,
        ),
        (
          "gpu-memory-clock",
          Text::GpuMemoryClockHistory,
          color(metric::GPU_MEMORY),
          &gpu.memory_clock,
        ),
      ] {
        let clock = |value: f32| format!("{value:.0} MHz");
        charts.extend(
          Metric::new(id, title, Icon::GraphicsCard, hue, band).if_reported(
            500.,
            |value| format!("{value:.0}"),
            clock,
          ),
        );
      }
    }

    let columns = if width >= TWO_COLUMNS { 2 } else { 1 };
    // Every step of a glide reads, and dimming each of them would flicker.
    let is_moving = self.drag.is_some() || self.is_gliding();
    let opacity = if self.is_refreshing && !is_moving {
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
    let range = history.range;
    let pointer = Pointer {
      hover: hover.map(|share| range.position_at(share)),
      selection: self
        .drag
        .map(|drag| (range.position(drag.from), range.position(drag.to))),
      wheel: if self.enlarged.is_some() {
        Wheel::Always
      } else {
        Wheel::WithKeys
      },
    };
    let columns = if let Some(enlarged) = self.enlarged {
      charts.retain(|metric| metric.id == enlarged);
      if charts.is_empty() {
        // Not every reading was recorded in every period.
        parts.push(self.all_charts(cx).into_any_element());
        parts.push(placeholder(t(cx, Text::NoDataForPeriod), cx).into_any_element());
      }
      1
    } else {
      columns
    };
    let mut charts = charts.into_iter().peekable();
    while charts.peek().is_some() {
      grid = grid.child(
        div().flex().flex_grow(1.).gap_3().children(
          charts
            .by_ref()
            .take(columns)
            .map(|metric| {
              let (view, id) = (cx.weak_entity(), metric.id);
              let action = if self.enlarged.is_some() {
                self.all_charts(cx)
              } else {
                enlarge_button(id, metric.title, cx)
              };
              let card = metric.action(action).card(
                history,
                pointer,
                move |event, _, cx| {
                  let _ = view.update(cx, |this, cx| this.on_chart(id, event, range, cx));
                },
                cx.listener(|this, _, _, cx| this.read(Duration::ZERO, cx)),
                cx,
              );
              if self.enlarged.is_some() {
                card.h_auto().min_h(px(CHART_HEIGHT))
              } else {
                card
              }
            })
            .collect::<Vec<_>>(),
        ),
      );
    }
    if self.enlarged.is_some() {
      // The chart takes what the rows above it leave of the window.
      parts.push(grid.flex_grow(1.).into_any_element());
      let filled = column(parts).min_h(px(height - AROUND_TAB));
      parts = vec![filled.into_any_element()];
    } else {
      parts.push(grid.into_any_element());
    }
    parts.push(self.apps.clone().into_any_element());
    parts
  }

  fn all_charts(&self, cx: &mut Context<Self>) -> Button {
    Button::new("all-charts")
      .outline()
      .small()
      .icon(IconName::Minimize)
      .label(t(cx, Text::AllCharts))
      .on_click(cx.listener(|this, _, window, cx| this.enlarge(None, window, cx)))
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
}

fn enlarge_button(
  chart: &'static str,
  title: Text,
  cx: &mut Context<HistoryView>,
) -> Button {
  let name = message::enlarge_chart(cx, t(cx, title));
  Button::new(SharedString::from(format!("enlarge-{chart}")))
    .ghost()
    .xsmall()
    .icon(IconName::Maximize)
    .accessibility_label(name.clone())
    .tooltip(name)
    .debug_selector(move || format!("enlarge-{chart}"))
    .on_click(cx.listener(move |this, _, window, cx| {
      this.enlarge(Some(chart), window, cx);
    }))
}

/// The key that makes the wheel zoom.
fn zoom_key(cx: &App) -> &'static str {
  if cx.platform_info().is_mac() {
    "⌘"
  } else {
    "Ctrl"
  }
}

impl Render for HistoryView {
  fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
    let width = content_width(window, cx);
    // Windows does not report the pointer leaving the window as a move.
    let is_pointed_at = window.is_window_hovered();
    let hover = self.hover.filter(|_| is_pointed_at || self.drag.is_some());
    self.apps.update(cx, |apps, _| apps.set_width(width));
    let height = window.viewport_size().height.as_f32();
    column(self.parts(width, height, hover, cx)).track_focus(&self.focus)
  }
}
