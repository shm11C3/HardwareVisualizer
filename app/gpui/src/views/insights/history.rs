//! Recorded history. One period drives every chart and the process table, and
//! dragging across any chart narrows it. That covers what the existing app
//! spreads over its Main, GPU, Process and Snapshot tabs.

use std::{mem, time::Duration};

use chrono::Local;
use gpui::{
  AnyElement, App, ClickEvent, Context, Div, Entity, IntoElement, MouseButton,
  MouseDownEvent, ParentElement, Render, SharedString, Stateful, Styled, Subscription,
  Task, Window, div, prelude::*, px,
};
use gpui_component::{
  Disableable, IconName, Sizable,
  button::{Button, ButtonVariants as _},
  popover::Popover,
};

use super::{
  apps::AppsView,
  chart_card::{CHART_HEIGHT, Metric, Pointer},
  column, enlarged, export, moment,
  range_form::{Applied, RangeForm},
};
use crate::{
  appearance::theme::{Palette, color, metric},
  backend::Backend,
  insights::{
    history::{Band, History, Period, Range, Selection},
    steps,
  },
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
    chart::{Axis, ChartEvent, Turned, Wheel},
    icon::Icon,
    layout::content_width,
    parts::{load_failure, note, numeric, opener, placeholder, segmented, skeleton},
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

/// Small steps with shorter pauses than this are one way to go back, and the apps are
/// read only after them.
const REST: Duration = Duration::from_millis(500);
/// Of the one chart in a dialog. The chart behind it reports the pointer as well.
const IN_DIALOG: &str = "in-dialog";

#[derive(Debug, Clone, Copy)]
struct Drag {
  chart: &'static str,
  /// Bucket starts rather than chart positions: a refresh during the drag moves
  /// the buckets to other positions.
  from: i64,
  to: i64,
}

/// What a button does to the period, again and again while it is held.
#[derive(Debug, Clone, Copy)]
enum Step {
  Older,
  Newer,
  /// To this many times the length, around the middle.
  Zoom(f64),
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
  inventory: Entity<Inventory>,
  period: Period,
  selection: Selection,
  /// The period the charts have shown last.
  shown: Option<Selection>,
  /// The periods before it, for the way back.
  earlier: Vec<Selection>,
  /// The dates and times of the period, which the user can also enter.
  form: Entity<RangeForm>,
  _applied: Subscription,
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
  /// Small steps follow each other, and the charts are read after each of them.
  is_passing: bool,
  /// Ends them.
  rest: Option<Task<()>>,
  /// Takes one step after the other while a button is held down.
  hold: Option<Task<()>>,
  /// The last press of such a button moved already, so its release is not a click,
  /// even when the pointer left the button in between.
  has_glided: bool,
  is_visible: bool,
  reading: Option<Task<()>>,
}

impl HistoryView {
  pub fn new(
    live: Entity<Live>,
    inventory: Entity<Inventory>,
    window: &mut Window,
    cx: &mut Context<Self>,
  ) -> Self {
    let apps = cx.new(|cx| AppsView::new(window, cx));
    cx.on_release(|this, cx| {
      let choice = Choice {
        period: this.period,
        selection: this.selection,
        gpu: this.gpu.take(),
      };
      view_state::leave(choice, cx);
    })
    .detach();
    let form = cx.new(|cx| RangeForm::new(window, cx));
    let applied = cx.subscribe(&form, |this, _, Applied(selection), cx| {
      this.select(*selection, cx);
    });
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
      inventory,
      period: choice.period,
      selection: choice.selection,
      shown: None,
      earlier: Vec::new(),
      form,
      _applied: applied,
      history: Loadable::Loading,
      is_refreshing: false,
      hover: None,
      drag: None,
      gpus: Vec::new(),
      are_gpus_unknown: false,
      gpu: choice.gpu,
      shown_gpu: None,
      apps,
      is_passing: false,
      rest: None,
      hold: None,
      has_glided: false,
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
      self.rest = None;
      self.is_passing = false;
      self.is_refreshing = false;
      self.apps.update(cx, |apps, _| apps.stop());
    }
  }

  fn select(&mut self, selection: Selection, cx: &mut Context<Self>) {
    if self.selection == selection {
      return;
    }
    self.selection = selection;
    self.is_passing = false;
    self.rest = None;
    self.read(DEBOUNCE, cx);
  }

  /// Goes on by a small step, which shows at once. The way back leads to where the
  /// first of them started.
  fn pass_to(&mut self, selection: Selection, cx: &mut Context<Self>) {
    if self.selection == selection {
      return;
    }
    let was_passing = mem::replace(&mut self.is_passing, true);
    if !was_passing {
      self.leave_shown();
    }
    self.shown = Some(selection);
    self.selection = selection;
    // A read on the way goes on to the newest step by itself. Starting over at each
    // step would show none of them while the wheel turns quickly.
    if !(was_passing && self.is_refreshing) {
      self.read(Duration::ZERO, cx);
    }
    self.rest = Some(cx.spawn(async move |this, cx| {
      cx.background_executor().timer(REST).await;
      let _ = this.update(cx, |this, cx| {
        // While a button is held, its release ends the run.
        this.rest = None;
        if this.hold.is_none() {
          this.end_passing(cx);
        }
      });
    }));
    cx.notify();
  }

  /// Reads what was left out on the way.
  fn end_passing(&mut self, cx: &mut Context<Self>) {
    if !mem::take(&mut self.is_passing) {
      return;
    }
    match self.selection {
      Selection::Latest(_) => self.read(Duration::ZERO, cx),
      Selection::Fixed { .. } => {
        let range = self.selection.resolve(crate::clock::now());
        self.apps.update(cx, |apps, cx| apps.read(range, true, cx));
      }
    }
  }

  /// After the dialog with one chart closed.
  pub fn forget_pointer(&mut self, cx: &mut Context<Self>) {
    self.hover = None;
    self.drag = None;
    self.release(cx);
    cx.notify();
  }

  /// Starts to go on while a button is held. The next step waits for the charts, so
  /// a long period moves more slowly instead of not being drawn at all.
  fn hold(&mut self, step: Step, cx: &mut Context<Self>) {
    self.has_glided = false;
    self.hold = Some(cx.spawn(async move |this, cx| {
      cx.background_executor().timer(steps::HOLD).await;
      while this.update(cx, |this, cx| this.glide(step, cx)).is_ok() {
        cx.background_executor().timer(steps::PAUSE).await;
      }
    }));
  }

  fn glide(&mut self, step: Step, cx: &mut Context<Self>) {
    if self.hold.is_none() || self.is_refreshing {
      return;
    }
    self.has_glided = true;
    self.hover = None;
    self.pass_to(self.after(step), cx);
  }

  /// Milliseconds on screen.
  fn length(&self) -> i64 {
    let range = self.selection.resolve(crate::clock::now());
    (range.end - range.start).num_milliseconds()
  }

  /// A zoom that is not too small for a short period.
  fn at_least(&self, factor: f64) -> f64 {
    1. + steps::share_of(factor - 1., self.length())
  }

  fn after(&self, step: Step) -> Selection {
    let now = crate::clock::now();
    match step {
      Step::Older => self.selection.stepped(now, false, self.period),
      Step::Newer => self.selection.stepped(now, true, self.period),
      Step::Zoom(factor) => {
        let range = self.selection.resolve(now);
        let middle = range.start + (range.end - range.start) / 2;
        let middle = middle.timestamp_millis();
        self.selection.scaled(now, middle, self.at_least(factor))
      }
    }
  }

  fn release(&mut self, cx: &mut Context<Self>) {
    if self.hold.take().is_some() && (self.has_glided || self.rest.is_none()) {
      self.end_passing(cx);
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

  /// Read the current selection, and keep reading it while it is the latest.
  /// Replacing the task drops the one before, so an older answer can never
  /// overwrite a newer one.
  fn read(&mut self, delay: Duration, cx: &mut Context<Self>) {
    if !Backend::get(cx).has_archive() {
      return;
    }
    self.is_refreshing = true;
    let mut selection = self.selection;
    let is_passing = self.is_passing;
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
          if !is_passing {
            this.remember(selection);
          }
          this.apply(result, cx);
          let is_behind = is_passing && this.selection != selection;
          this.is_refreshing = is_behind;
          is_behind.then_some(this.selection)
        });
        if let Ok(Some(newest)) = applied {
          selection = newest;
          continue;
        }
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
      self.leave_shown();
      self.shown = Some(selection);
    }
  }

  fn leave_shown(&mut self) {
    self.earlier.extend(self.shown);
    let surplus = self.earlier.len().saturating_sub(EARLIER);
    self.earlier.drain(..surplus);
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
      ChartEvent::Zoom { at, turned } => {
        let factor = match turned {
          Turned::Notches(notches) => {
            self.at_least(steps::factor(steps::NOTCH_ZOOM, notches.into()))
          }
          Turned::Fingers { way, .. } => {
            steps::factor(steps::TOUCHPAD_ZOOM, f64::from(way / px(60.)))
          }
        };
        // The chart still shows the period from before the wheel was turned.
        let anchor = range.time_at(at);
        let zoomed = self.selection.scaled(crate::clock::now(), anchor, factor);
        self.pass_to(zoomed, cx);
      }
      ChartEvent::Pan(turned) => {
        let share = match turned {
          Turned::Notches(notches) => {
            steps::share_of(f64::from(notches) * steps::NOTCH_MOVE, self.length())
          }
          Turned::Fingers { way, width } => f64::from(way / width) * steps::TOUCHPAD_MOVE,
        };
        let moved = self.selection.moved(crate::clock::now(), share);
        self.pass_to(moved, cx);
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

  /// Takes a small step when it is pressed, and one after the other while it is held.
  fn stepper(
    &self,
    id: &'static str,
    label: SharedString,
    (name, hint): (Text, Text),
    step: Step,
    cx: &mut Context<Self>,
  ) -> impl IntoElement + use<> {
    let is_latest = matches!(self.selection, Selection::Latest(_));
    let is_disabled = is_latest && matches!(step, Step::Newer);
    let button = Button::new(id)
      .outline()
      .small()
      .disabled(is_disabled)
      .label(label)
      .accessibility_label(t(cx, name))
      .tooltip(t(cx, hint))
      .on_click(cx.listener(move |this, event, _, cx| {
        if this.has_glided && matches!(event, ClickEvent::Mouse(_)) {
          return;
        }
        this.pass_to(this.after(step), cx);
      }));
    div()
      .id(SharedString::from(format!("hold-{id}")))
      .debug_selector(|| id.to_owned())
      .capture_any_mouse_down(cx.listener(move |this, event: &MouseDownEvent, _, cx| {
        if event.button == MouseButton::Left && !is_disabled {
          this.hold(step, cx);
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

  /// What goes over the charts. A dialog shows the period without fields, because
  /// the page behind it has them.
  fn controls(&self, in_dialog: bool, cx: &mut Context<Self>) -> Div {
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
    let [move_hint, zoom_hint] = [Text::HoldToMove, Text::HoldToZoom];
    let [older, newer] = [Text::Older, Text::Newer].map(|name| t(cx, name).into());
    let steppers = [
      ("older", older, (Text::Older, move_hint), Step::Older),
      ("newer", newer, (Text::Newer, move_hint), Step::Newer),
      (
        "zoom-out",
        "−".into(),
        (Text::ZoomOut, zoom_hint),
        Step::Zoom(steps::factor(steps::ZOOM, -1.)),
      ),
      (
        "zoom-in",
        "+".into(),
        (Text::ZoomIn, zoom_hint),
        Step::Zoom(steps::factor(steps::ZOOM, 1.)),
      ),
    ]
    .map(|(id, label, texts, step)| self.stepper(id, label, texts, step, cx));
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
          .children(steppers)
          .child(
            Button::new("back")
              .outline()
              .small()
              .disabled(self.earlier.is_empty())
              .label(t(cx, Text::PreviousPeriod))
              .on_click(cx.listener(|this, _, _, cx| this.go_back(cx))),
          )
          .when(!in_dialog, |row| {
            row
              .child(
                Button::new("export")
                  .outline()
                  .small()
                  .label(t(cx, Text::ExportCsv))
                  .on_click(cx.listener(|this, _, window, cx| {
                    export::open(this.selection, window, cx);
                  })),
              )
              .child(how_to(cx))
          }),
      )
      .child(if in_dialog {
        let range = self.selection.resolve(crate::clock::now());
        period(range, cx).into_any_element()
      } else {
        self.form.clone().into_any_element()
      })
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
    hover: Option<f32>,
    cx: &mut Context<Self>,
  ) -> Vec<AnyElement> {
    if let Some(notice) = history_problem::notice(cx) {
      return vec![notice];
    }
    let mut parts = vec![self.controls(false, cx).into_any_element()];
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
    let history = match self.ready(cx) {
      Ok(history) => history,
      Err(instead) => {
        parts.push(instead);
        return parts;
      }
    };

    parts.extend(self.gpu_parts(cx));
    let columns = if width >= TWO_COLUMNS { 2 } else { 1 };
    let pointer = self.pointer(history.range, hover, Wheel::WithKeys);
    let mut grid = self.grid("charts", cx);
    let mut charts = self.metrics(history, cx).into_iter().peekable();
    while charts.peek().is_some() {
      grid = grid.child(
        div().flex().gap_3().children(
          charts
            .by_ref()
            .take(columns)
            .map(|metric| {
              let (id, title) = (metric.id, metric.title);
              let metric = metric.action(enlarge_button(id, title, cx));
              self.card(metric, id, history, pointer, cx)
            })
            .collect::<Vec<_>>(),
        ),
      );
    }
    parts.push(grid.into_any_element());
    parts.push(self.apps.clone().into_any_element());
    parts
  }

  /// One chart with what changes its period, for a dialog.
  pub fn enlarged_parts(
    &self,
    chart: &'static str,
    window: &Window,
    cx: &mut Context<Self>,
  ) -> Vec<AnyElement> {
    let mut parts = vec![self.controls(true, cx).into_any_element()];
    let history = match self.ready(cx) {
      Ok(history) => history,
      Err(instead) => {
        parts.push(instead);
        return parts;
      }
    };
    let hint = note(t(cx, Text::EnlargedHint), cx).flex_none();
    parts.push(hint.into_any_element());
    if chart.starts_with("gpu") {
      parts.extend(self.gpu_parts(cx));
    }
    let metrics = self.metrics(history, cx);
    let Some(metric) = metrics.into_iter().find(|metric| metric.id == chart) else {
      // Not every reading was recorded in every period.
      parts.push(placeholder(t(cx, Text::NoDataForPeriod), cx).into_any_element());
      return parts;
    };
    let pointer = self.pointer(history.range, self.pointed_at(window), Wheel::Always);
    let card = self.card(metric.untitled(), IN_DIALOG, history, pointer, cx);
    let grid = self.grid("enlarged", cx).flex_1().min_h_0();
    parts.push(grid.child(card.h_auto()).into_any_element());
    parts
  }

  /// Where the pointer is on the charts. Windows does not report the pointer leaving
  /// the window as a move.
  fn pointed_at(&self, window: &Window) -> Option<f32> {
    let is_pointed_at = window.is_window_hovered();
    self.hover.filter(|_| is_pointed_at || self.drag.is_some())
  }

  fn pointer(&self, range: Range, hover: Option<f32>, wheel: Wheel) -> Pointer {
    Pointer {
      hover: hover.map(|share| range.position_at(share)),
      selection: self
        .drag
        .map(|drag| (range.position(drag.from), range.position(drag.to))),
      wheel,
    }
  }

  /// Around charts, which are dimmed while newer ones are read.
  fn grid(&self, id: &'static str, cx: &mut Context<Self>) -> Stateful<Div> {
    // Every small step reads, and dimming each of them would flicker.
    let is_moving = self.drag.is_some() || self.is_passing;
    let opacity = if self.is_refreshing && !is_moving {
      0.75
    } else {
      1.
    };
    div()
      .id(id)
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
      }))
  }

  /// `source` tells the charts apart for a drag.
  fn card(
    &self,
    metric: Metric,
    source: &'static str,
    history: &History,
    pointer: Pointer,
    cx: &mut Context<Self>,
  ) -> Div {
    let (view, range) = (cx.weak_entity(), history.range);
    metric.card(
      history,
      pointer,
      move |event, _, cx| {
        let _ = view.update(cx, |this, cx| this.on_chart(source, event, range, cx));
      },
      cx.listener(|this, _, _, cx| this.read(Duration::ZERO, cx)),
      cx,
    )
  }

  /// The history, or what is shown until it can be.
  fn ready(&self, cx: &mut Context<Self>) -> Result<&History, AnyElement> {
    match &self.history {
      Loadable::Ready(history) => Ok(history),
      Loadable::Loading => Err(
        column(vec![skeleton(CHART_HEIGHT), skeleton(CHART_HEIGHT)]).into_any_element(),
      ),
      Loadable::Failed => Err(
        load_failure(
          "retry-history",
          Text::LoadFailed,
          cx.listener(|this, _, _, cx| this.read(Duration::ZERO, cx)),
          cx,
        )
        .into_any_element(),
      ),
    }
  }

  /// Every chart there is something to show on.
  fn metrics(&self, history: &History, cx: &App) -> Vec<Metric> {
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
    charts
  }

  /// Which GPU the charts describe, when there is a choice.
  fn gpu_parts(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
    let mut parts = Vec::new();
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
    parts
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
    .on_click(cx.listener(move |_, _, window, cx| {
      enlarged::open(cx.entity(), chart, title, window, cx);
    }))
}

/// The first and the last moment of a period.
fn period(range: Range, cx: &App) -> Div {
  let language = Settings::get(cx).language();
  numeric(format!(
    "{} – {}",
    moment(range.start.timestamp_millis(), range, language),
    moment(range.end.timestamp_millis(), range, language)
  ))
  .text_size(px(12.))
  .text_color(Palette::get(cx).muted_foreground)
}

/// Tells what the mouse does on the charts.
fn how_to(cx: &App) -> Popover {
  Popover::new("how-to")
    .trigger(opener(
      Button::new("how-to-open")
        .ghost()
        .small()
        .label(t(cx, Text::ChartControls)),
    ))
    .content(|_, _, cx| {
      let hint = message::drag_to_zoom(cx, zoom_key(cx));
      let lines = hint.lines().map(|line| note(line.to_owned(), cx));
      div()
        .flex()
        .flex_col()
        .gap_1()
        .max_w(px(360.))
        .children(lines.collect::<Vec<_>>())
    })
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
    let hover = self.pointed_at(window);
    self.apps.update(cx, |apps, _| apps.set_width(width));
    RangeForm::follow(&self.form, self.selection, window, cx);
    column(self.parts(width, hover, cx))
  }
}
