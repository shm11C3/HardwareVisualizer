//! Line chart with gaps, a min-max band, a shared crosshair and drag-to-select.
//!
//! gpui-component's charts bridge missing values, which would draw a line over
//! time nothing was recorded, so the chart is drawn here.

use std::rc::Rc;

use gpui::{
  AnyElement, App, BorderStyle, Bounds, ContentMask, CursorStyle, DispatchPhase, Div,
  Hitbox, HitboxBehavior, Hsla, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent,
  MouseUpEvent, PathBuilder, Pixels, Point, RenderOnce, ScrollDelta, ScrollEvent,
  SharedString, Styled, TextAlign, Window, canvas, div, fill, outline, point, prelude::*,
  px, relative, size,
};

use crate::{
  appearance::theme::Palette,
  saved::settings::{LineStyle, Settings},
};

const LEFT_GUTTER: f32 = 40.;
const BOTTOM_GUTTER: f32 = 20.;
const TOP_GUTTER: f32 = 6.;
const LABEL_SIZE: f32 = 11.;
/// Pixels for one line of the wheel.
const WHEEL_LINE: f32 = 20.;
/// Lines in one notch of a mouse wheel on most systems.
const NOTCH_LINES: f32 = 3.;
/// Opacity of the area under a line, as the existing chart effectively has.
const AREA_OPACITY: f32 = 0.18;
const BAND_OPACITY: f32 = 0.22;

#[derive(Clone)]
pub struct Series {
  pub color: Hsla,
  pub points: Vec<Option<f32>>,
  /// Minimum and maximum behind the line.
  pub band: Vec<Option<(f32, f32)>>,
  /// Fill down to the axis.
  pub area: bool,
  /// For a level to compare with, not a reading.
  pub dashed: bool,
  /// Where a trend leads, which nothing recorded.
  projection: Option<Projection>,
  /// A bar for each value in place of the line, to be used with [`Span::slots`].
  is_bars: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Projection {
  Open,
  /// The last point is as far as it can go.
  ReachesLimit,
}

impl Series {
  pub fn line(color: Hsla, points: Vec<Option<f32>>) -> Self {
    Self {
      color,
      points,
      band: Vec::new(),
      area: false,
      dashed: false,
      projection: None,
      is_bars: false,
    }
  }

  /// Amounts, each of a stretch of time of its own.
  pub fn bars(color: Hsla, points: Vec<Option<f32>>) -> Self {
    Self {
      is_bars: true,
      ..Self::line(color, points)
    }
  }

  /// Dotted, because a recorded line can be broken into dashes by gaps. With
  /// `reaches_limit` a dot marks its end.
  pub fn projection(color: Hsla, points: Vec<Option<f32>>, reaches_limit: bool) -> Self {
    let projection = if reaches_limit {
      Projection::ReachesLimit
    } else {
      Projection::Open
    };
    Self {
      projection: Some(projection),
      ..Self::line(color, points)
    }
  }

  pub fn filled(mut self, is_filled: bool) -> Self {
    self.area = is_filled;
    self
  }

  pub fn dashed(mut self) -> Self {
    self.dashed = true;
    self
  }

  pub fn band(mut self, band: Vec<Option<(f32, f32)>>) -> Self {
    self.band = band;
    self
  }

  /// Always filled, whatever the setting for the live graphs says.
  pub fn area(self) -> Self {
    self.filled(true)
  }
}

/// What the pointer did, as an index into the points.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ChartEvent {
  Hover(usize),
  Press(usize),
  /// Moved with the button held.
  Drag(usize),
  Release,
  /// The wheel, see [`Wheel`]. `at` is the share of the width where the pointer is.
  /// Away from the user is positive.
  Zoom {
    at: f32,
    turned: Turned,
  },
  /// The wheel with Shift or sideways. Later times are positive.
  Pan(Turned),
}

/// How far the wheel was turned.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Turned {
  /// Notches of a mouse wheel.
  Notches(f32),
  /// The way of the fingers on a touchpad.
  Fingers {
    way: Pixels,
    /// Of the chart.
    width: Pixels,
  },
}

/// What a chart does with the wheel. What it does not take scrolls the page.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Wheel {
  #[default]
  Scrolls,
  /// Zooms with Ctrl, or Cmd on macOS, and moves with Shift.
  WithKeys,
  /// Zooms without a key too, and moves when it is turned sideways.
  Always,
}

pub type Handler = Rc<dyn Fn(ChartEvent, &mut Window, &mut App)>;

/// Vertical scale and the labels along it.
#[derive(Clone)]
pub struct Axis {
  pub minimum: f32,
  pub maximum: f32,
  pub ticks: Vec<(f32, SharedString)>,
}

impl Axis {
  /// Follows the values, so that a few degrees show as a slope. The ends and the
  /// middle are whole numbers.
  pub fn around(
    values: impl IntoIterator<Item = f32>,
    label: impl Fn(f32) -> String,
  ) -> Self {
    let (minimum, maximum) = values
      .into_iter()
      .map(|value| (value, value))
      .reduce(|(low, high), (value, _)| (low.min(value), high.max(value)))
      .unwrap_or((0., 10.));
    let minimum = (minimum / 10.).floor() * 10.;
    let maximum = (maximum / 10.).ceil().max(minimum / 10. + 1.) * 10.;
    let ticks = [minimum, (minimum + maximum) / 2., maximum]
      .map(|value| (value, SharedString::from(label(value))));
    Self {
      minimum,
      maximum,
      ticks: ticks.to_vec(),
    }
  }

  pub fn percent() -> Self {
    Self::from_zero(100., |value| format!("{value:.0}%"))
  }

  /// Zero, half and full.
  pub fn from_zero(maximum: f32, label: impl Fn(f32) -> String) -> Self {
    Self::between(0., maximum, label)
  }

  /// Both ends and the middle.
  pub fn between(minimum: f32, maximum: f32, label: impl Fn(f32) -> String) -> Self {
    let ticks = [minimum, (minimum + maximum) / 2., maximum]
      .map(|value| (value, SharedString::from(label(value))));
    Self {
      minimum,
      maximum,
      ticks: ticks.to_vec(),
    }
  }

  fn fraction(&self, value: f32) -> f32 {
    ((value - self.minimum) / (self.maximum - self.minimum)).clamp(0., 1.)
  }
}

/// Where the points are across the plot.
#[derive(Debug, Clone, Copy)]
pub struct Span {
  /// Number of points between the left and the right edge, both included.
  visible: usize,
  /// How many points the last one is beyond the right edge.
  ahead: f32,
}

impl Span {
  pub fn moving(visible: usize, ahead: f32) -> Self {
    Self { visible, ahead }
  }

  /// Every point in the middle of a slot of its own.
  pub fn slots(count: usize) -> Self {
    Self::moving(count + 1, -0.5)
  }

  /// Every point, from edge to edge.
  fn all(count: usize) -> Self {
    Self::moving(count, 0.)
  }

  fn steps(self) -> f32 {
    self.visible.saturating_sub(1).max(1) as f32
  }

  /// 0 at the left edge and 1 at the right edge.
  fn fraction(self, index: usize, count: usize) -> f32 {
    let last = count.saturating_sub(1) as f32;
    // A single point has no right edge to sit at.
    if self.visible <= 1 {
      return 0.;
    }
    1. - (last - self.ahead - index as f32) / self.steps()
  }

  /// The point nearest to a place across the plot.
  fn index(self, fraction: f32, count: usize) -> usize {
    let last = count.saturating_sub(1);
    let index = last as f32 - self.ahead - (1. - fraction) * self.steps();
    (index.round().max(0.) as usize).min(last)
  }
}

#[derive(IntoElement)]
pub struct Chart {
  series: Vec<Series>,
  axis: Axis,
  span: Option<Span>,
  /// Place across the plot, from 0 to 1, and the label under it.
  times: Vec<(f32, SharedString)>,
  hover: Option<usize>,
  selection: Option<(usize, usize)>,
  marks: Vec<usize>,
  plain: bool,
  on_event: Option<Handler>,
  wheel: Wheel,
}

impl Chart {
  pub fn new(series: Vec<Series>, axis: Axis) -> Self {
    Self {
      series,
      axis,
      span: None,
      times: Vec::new(),
      hover: None,
      selection: None,
      marks: Vec::new(),
      plain: false,
      on_event: None,
      wheel: Wheel::Scrolls,
    }
  }

  pub fn span(mut self, span: Span) -> Self {
    self.span = Some(span);
    self
  }

  /// Leaves out every label and the room for them.
  pub fn plain(mut self) -> Self {
    self.plain = true;
    self
  }

  /// Labels under single points. Any [`Chart::span`] has to be set before.
  pub fn times(mut self, times: Vec<(usize, SharedString)>) -> Self {
    let count = self.count();
    let span = self.span.unwrap_or(Span::all(count));
    self.times = times
      .into_iter()
      .map(|(index, label)| (span.fraction(index, count), label))
      .collect();
    self
  }

  /// Labels that stay in place while the points move.
  pub fn fixed_times(mut self, times: Vec<(f32, SharedString)>) -> Self {
    self.times = times;
    self
  }

  pub fn hover(mut self, index: Option<usize>) -> Self {
    self.hover = index;
    self
  }

  pub fn selection(mut self, selection: Option<(usize, usize)>) -> Self {
    self.selection = selection;
    self
  }

  /// Points where something happened that the lines alone do not explain.
  pub fn marks(mut self, marks: Vec<usize>) -> Self {
    self.marks = marks;
    self
  }

  pub fn wheel(mut self, wheel: Wheel) -> Self {
    self.wheel = wheel;
    self
  }

  pub fn on_event(
    mut self,
    handler: impl Fn(ChartEvent, &mut Window, &mut App) + 'static,
  ) -> Self {
    self.on_event = Some(Rc::new(handler));
    self
  }
}

/// How much of the plot the label of a mark may take.
const MARK_WIDTH: f32 = 0.24;
const MARK_HEIGHT: f32 = 24.;

/// The labels of [`Chart::marks`], to be placed right above a chart with `count`
/// points. A label starts at its mark, or ends there near the right edge.
pub fn mark_labels(marks: Vec<(usize, AnyElement)>, count: usize) -> Div {
  let all = Span::all(count);
  let places: Vec<_> = marks
    .iter()
    .map(|(index, _)| all.fraction(*index, count))
    .collect();
  let rows = mark_rows(&places);
  let height = rows
    .iter()
    .max()
    .map_or(0., |row| (row + 1) as f32 * MARK_HEIGHT);
  let labels = marks.into_iter().zip(places).zip(rows);
  div()
    .relative()
    .flex_none()
    .ml(px(LEFT_GUTTER))
    .h(px(height))
    .children(labels.map(|(((_, label), at), row)| {
      div()
        .absolute()
        .bottom(px(row as f32 * MARK_HEIGHT))
        .max_w(relative(MARK_WIDTH))
        .map(|place| {
          if ends_at_mark(at) {
            place.right(relative(1. - at))
          } else {
            place.left(relative(at))
          }
        })
        .child(label)
    }))
}

fn ends_at_mark(at: f32) -> bool {
  at + MARK_WIDTH > 1.
}

/// The row of each label, counted from the chart, so that none covers another.
fn mark_rows(places: &[f32]) -> Vec<usize> {
  let mut rows = Vec::<Vec<f32>>::new();
  places
    .iter()
    .map(|at| {
      let start = if ends_at_mark(*at) {
        at - MARK_WIDTH
      } else {
        *at
      };
      let is_free =
        |row: &Vec<f32>| row.iter().all(|taken| (taken - start).abs() >= MARK_WIDTH);
      let row = rows.iter().position(is_free).unwrap_or_else(|| {
        rows.push(Vec::new());
        rows.len() - 1
      });
      rows[row].push(start);
      row
    })
    .collect()
}

impl RenderOnce for Chart {
  fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
    let interactive = self.on_event.is_some();
    let plain = self.plain;
    let area = move |bounds| if plain { bounds } else { plot_area(bounds) };
    canvas(
      move |bounds, window, _| {
        let plot = area(bounds);
        interactive.then(|| window.insert_hitbox(plot, HitboxBehavior::Normal))
      },
      move |bounds, hitbox, window, cx| {
        let plot = area(bounds);
        // Drawing curves costs the same where nobody can see them.
        if is_in_view(bounds, window) {
          self.draw(plot, window, cx);
        }
        self.listen(plot, hitbox, window);
      },
    )
    .size_full()
  }
}

fn is_in_view(bounds: Bounds<Pixels>, window: &Window) -> bool {
  window.content_mask().bounds.intersects(&bounds)
}

/// The chart without its label gutters.
fn plot_area(bounds: Bounds<Pixels>) -> Bounds<Pixels> {
  Bounds::new(
    bounds.origin + point(px(LEFT_GUTTER), px(TOP_GUTTER)),
    size(
      (bounds.size.width - px(LEFT_GUTTER)).max(px(1.)),
      (bounds.size.height - px(BOTTOM_GUTTER + TOP_GUTTER)).max(px(1.)),
    ),
  )
}

impl Chart {
  fn count(&self) -> usize {
    self.series.first().map_or(0, |series| series.points.len())
  }

  fn listen(self, plot: Bounds<Pixels>, hitbox: Option<Hitbox>, window: &mut Window) {
    let count = self.count();
    let span = self.span.unwrap_or(Span::all(count));
    if let (Some(hitbox), Some(handler)) = (hitbox, self.on_event) {
      if self.wheel != Wheel::Scrolls {
        listen_to_wheel(
          self.wheel,
          plot,
          hitbox.clone(),
          Rc::clone(&handler),
          window,
        );
      }
      window.set_cursor_style(CursorStyle::Crosshair, &hitbox);
      listen(plot, span, count, hitbox, handler, window);
    }
  }

  fn draw(&self, plot: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
    let palette = Palette::get(cx);
    let style = Settings::get(cx).values().line_graph_type;
    let count = self.count();
    let span = self.span.unwrap_or(Span::all(count));
    let across = |fraction: f32| plot.left() + plot.size.width * fraction;
    let x = |index: usize| across(span.fraction(index, count));
    let y = |value: f32| plot.bottom() - plot.size.height * self.axis.fraction(value);

    for (value, label) in &self.axis.ticks {
      let line =
        Bounds::new(point(plot.left(), y(*value)), size(plot.size.width, px(1.)));
      window.paint_quad(fill(line, palette.muted_foreground.opacity(0.18)));
      if self.plain {
        continue;
      }
      let at = point(plot.left() - px(6.), y(*value) - px(7.));
      paint_label(label, at, Align::Right, plot, window, cx);
    }
    for (fraction, label) in &self.times {
      let at = point(across(*fraction), plot.bottom() + px(4.));
      paint_label(label, at, Align::Center, plot, window, cx);
    }

    window.with_content_mask(
      Some(ContentMask {
        // Values end at the top of the plot, and a dot there is drawn whole.
        bounds: plot.extend(gpui::Edges {
          top: px(4.),
          ..gpui::Edges::all(px(1.))
        }),
      }),
      |window| {
        if let Some((from, to)) = self.selection {
          let (left, right) = (x(from.min(to)), x(from.max(to)));
          let area = Bounds::new(
            point(left, plot.top()),
            size(right - left, plot.size.height),
          );
          window.paint_quad(fill(area, palette.foreground.opacity(0.12)));
        }
        for series in &self.series {
          paint_series(series, plot, &x, &y, style, window);
        }
        for index in &self.marks {
          let mut line = PathBuilder::stroke(px(1.5)).dash_array(&[px(4.), px(3.)]);
          line.move_to(point(x(*index), plot.top()));
          line.line_to(point(x(*index), plot.bottom()));
          if let Ok(path) = line.build() {
            window.paint_path(path, palette.primary);
          }
        }
        if let Some(index) = self.hover.filter(|index| *index < count) {
          let line =
            Bounds::new(point(x(index), plot.top()), size(px(1.), plot.size.height));
          window.paint_quad(fill(line, palette.muted_foreground.opacity(0.6)));
          for series in &self.series {
            // A series without readings may have no points at all.
            if let Some(value) = series.points.get(index).copied().flatten() {
              paint_dot(
                point(x(index), y(value)),
                px(4.),
                palette.foreground,
                window,
              );
              paint_dot(point(x(index), y(value)), px(3.), series.color, window);
            }
          }
        }
      },
    );
  }
}

fn listen(
  plot: Bounds<Pixels>,
  span: Span,
  count: usize,
  hitbox: Hitbox,
  handler: Handler,
  window: &mut Window,
) {
  let index_at = move |position: Point<Pixels>| {
    span.index((position.x - plot.left()) / plot.size.width, count)
  };
  window.on_mouse_event({
    let (hitbox, handler) = (hitbox.clone(), Rc::clone(&handler));
    move |event: &MouseMoveEvent, phase, window, cx| {
      if phase != DispatchPhase::Bubble {
        return;
      }
      let index = index_at(event.position);
      if event.pressed_button == Some(MouseButton::Left) {
        // Not limited to the plot, so a drag can overshoot its edge.
        handler(ChartEvent::Drag(index), window, cx);
      } else if hitbox.is_hovered(window) {
        handler(ChartEvent::Hover(index), window, cx);
      }
    }
  });
  window.on_mouse_event({
    let handler = Rc::clone(&handler);
    move |event: &MouseDownEvent, phase, window, cx| {
      if phase == DispatchPhase::Bubble
        && event.button == MouseButton::Left
        && hitbox.is_hovered(window)
      {
        handler(ChartEvent::Press(index_at(event.position)), window, cx);
      }
    }
  });
  // Not limited to the plot: a drag may end anywhere in the window.
  window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
    if phase == DispatchPhase::Bubble && event.button == MouseButton::Left {
      handler(ChartEvent::Release, window, cx);
    }
  });
}

fn listen_to_wheel(
  wheel: Wheel,
  plot: Bounds<Pixels>,
  hitbox: Hitbox,
  handler: Handler,
  window: &mut Window,
) {
  window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
    // The page around takes the wheel on the way down, whenever it can scroll.
    if phase != DispatchPhase::Capture || !hitbox.is_hovered(window) {
      return;
    }
    let delta = event.delta.pixel_delta(px(WHEEL_LINE));
    // Some systems turn the wheel sideways while Shift is held.
    let is_sideways = delta.x.abs() > delta.y.abs();
    let turned = if is_sideways { delta.x } else { delta.y };
    let turned_by = |way: Pixels| match event.delta {
      ScrollDelta::Lines(_) => Turned::Notches(way / px(WHEEL_LINE * NOTCH_LINES)),
      ScrollDelta::Pixels(_) => Turned::Fingers {
        way,
        width: plot.size.width,
      },
    };
    let is_free = wheel == Wheel::Always;
    let action = if event.modifiers.shift || is_free && is_sideways {
      ChartEvent::Pan(turned_by(-turned))
    } else if event.modifiers.secondary(cx) || is_free {
      let at = (event.position.x - plot.left()) / plot.size.width;
      ChartEvent::Zoom {
        at: at.clamp(0., 1.),
        turned: turned_by(turned),
      }
    } else {
      return;
    };
    // The page must not scroll as well.
    cx.stop_propagation();
    handler(action, window, cx);
  });
}

fn paint_series(
  series: &Series,
  plot: Bounds<Pixels>,
  x: &impl Fn(usize) -> Pixels,
  y: &impl Fn(f32) -> Pixels,
  style: LineStyle,
  window: &mut Window,
) {
  for run in runs(&series.band) {
    let upper: Vec<_> = run
      .iter()
      .map(|(i, (_, max))| point(x(*i), y(*max)))
      .collect();
    let lower: Vec<_> = run
      .iter()
      .rev()
      .map(|(i, (min, _))| point(x(*i), y(*min)))
      .collect();
    let mut area = PathBuilder::fill();
    area.move_to(upper[0]);
    trace(&mut area, &upper, style);
    area.line_to(lower[0]);
    trace(&mut area, &lower, style);
    area.close();
    if let Ok(path) = area.build() {
      window.paint_path(path, series.color.opacity(BAND_OPACITY));
    }
  }
  if series.is_bars {
    let slot = (x(1) - x(0)).max(px(1.));
    // Without room for a gap, a day must not be left out either.
    let width = if slot > px(4.) { slot * 0.8 } else { slot };
    for (index, value) in series.points.iter().enumerate() {
      if let Some(value) = value {
        let top = point(x(index) - width / 2., y(*value));
        let bar = Bounds::new(top, size(width, plot.bottom() - top.y));
        window.paint_quad(fill(bar, series.color));
      }
    }
    return;
  }
  for run in runs(&series.points) {
    let points: Vec<_> = run
      .iter()
      .map(|(index, value)| point(x(*index), y(*value)))
      .collect();
    // A reading with gaps on both sides has no line to belong to.
    if let [only] = points[..] {
      paint_dot(only, px(1.5), series.color, window);
      continue;
    }
    if series.area {
      let mut area = PathBuilder::fill();
      area.move_to(point(points[0].x, plot.bottom()));
      area.line_to(points[0]);
      trace(&mut area, &points, style);
      area.line_to(point(points[points.len() - 1].x, plot.bottom()));
      area.close();
      if let Ok(path) = area.build() {
        window.paint_path(path, series.color.opacity(AREA_OPACITY));
      }
    }
    let mut line = PathBuilder::stroke(px(if series.dashed { 1.5 } else { 2. }));
    if series.projection.is_some() {
      line = line.dash_array(&[px(2.), px(4.)]);
    } else if series.dashed {
      line = line.dash_array(&[px(6.), px(4.)]);
    }
    if series.projection == Some(Projection::ReachesLimit) {
      paint_dot(points[points.len() - 1], px(3.5), series.color, window);
    }
    line.move_to(points[0]);
    trace(&mut line, &points, style);
    if let Ok(path) = line.build() {
      window.paint_path(path, series.color);
    }
  }
}

/// Stretches of consecutive values, so a missing one breaks the line.
fn runs<T: Copy>(values: &[Option<T>]) -> Vec<Vec<(usize, T)>> {
  let mut runs: Vec<Vec<(usize, T)>> = Vec::new();
  let mut open = false;
  for (index, value) in values.iter().enumerate() {
    match value {
      Some(value) => {
        if !open {
          runs.push(Vec::new());
        }
        open = true;
        if let Some(run) = runs.last_mut() {
          run.push((index, *value));
        }
      }
      None => open = false,
    }
  }
  runs
}

/// Continue a path through `points`. The path must already be at the first point.
fn trace(path: &mut PathBuilder, points: &[Point<Pixels>], style: LineStyle) {
  match style {
    LineStyle::Curved => trace_curve(path, points),
    LineStyle::Steps => {
      for pair in points.windows(2) {
        let (from, to) = (pair[0], pair[1]);
        let middle = from.x + (to.x - from.x) / 2.;
        path.line_to(point(middle, from.y));
        path.line_to(point(middle, to.y));
        path.line_to(to);
      }
    }
    LineStyle::Straight => {
      for to in points.iter().skip(1) {
        path.line_to(*to);
      }
    }
  }
}

/// The monotone cubic of 1.x.
fn trace_curve(path: &mut PathBuilder, points: &[Point<Pixels>]) {
  let slopes = tangents(
    &points
      .iter()
      .map(|p| (p.x.as_f32(), p.y.as_f32()))
      .collect::<Vec<_>>(),
  );
  for (index, pair) in points.windows(2).enumerate() {
    let (from, to) = (pair[0], pair[1]);
    let third = (to.x - from.x).as_f32() / 3.;
    path.cubic_bezier_to(
      to,
      point(from.x + px(third), from.y + px(third * slopes[index])),
      point(to.x - px(third), to.y - px(third * slopes[index + 1])),
    );
  }
}

/// Slope at each point, limited so the curve never overshoots its neighbours
/// (Fritsch-Carlson). A percentage must not be drawn above 100.
fn tangents(points: &[(f32, f32)]) -> Vec<f32> {
  let secants: Vec<f32> = points
    .windows(2)
    .map(|pair| (pair[1].1 - pair[0].1) / (pair[1].0 - pair[0].0))
    .collect();
  let (Some(first), Some(last)) = (secants.first(), secants.last()) else {
    return vec![0.; points.len()];
  };
  let mut slopes = vec![*first];
  for pair in secants.windows(2) {
    let (before, after) = (pair[0], pair[1]);
    slopes.push(if before * after <= 0. {
      0.
    } else {
      2. * before * after / (before + after)
    });
  }
  slopes.push(*last);
  slopes
}

pub fn paint_dot(
  center: Point<Pixels>,
  radius: Pixels,
  color: Hsla,
  window: &mut Window,
) {
  let bounds = Bounds::centered_at(center, size(radius * 2., radius * 2.));
  window.paint_quad(fill(bounds, color).corner_radii(radius));
}

enum Align {
  Center,
  Right,
}

fn paint_label(
  text: &SharedString,
  at: Point<Pixels>,
  align: Align,
  plot: Bounds<Pixels>,
  window: &mut Window,
  cx: &mut App,
) {
  let mut run = window.text_style().to_run(text.len());
  run.color = Palette::get(cx).muted_foreground;
  let line = window
    .text_system()
    .shape_line(text.clone(), px(LABEL_SIZE), &[run], None);
  let x = match align {
    // Keep the outer labels inside the chart.
    Align::Center => (at.x - line.width() / 2.)
      .min(plot.right() - line.width())
      .max(plot.left()),
    Align::Right => at.x - line.width(),
  };
  let _ = line.paint(point(x, at.y), px(14.), TextAlign::Left, None, window, cx);
}

/// One color per stretch of time, and an outline where nothing is known.
#[derive(IntoElement)]
pub struct Strip {
  pub cells: Vec<Option<Hsla>>,
  pub hover: Option<usize>,
  pub on_event: Handler,
}

impl RenderOnce for Strip {
  fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
    let palette = Palette::get(cx);
    canvas(
      |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
      move |bounds, hitbox, window, _| {
        let count = self.cells.len();
        let edge = |index: usize| {
          bounds.left() + bounds.size.width * (index as f32 / count.max(1) as f32)
        };
        let block = |from: usize, to: usize| {
          let start = point(edge(from), bounds.top());
          Bounds::new(start, size(edge(to) - edge(from), bounds.size.height))
        };
        let mut from = 0;
        // Equal neighbours are one block, so that no seams show.
        for cells in self.cells.chunk_by(|a, b| a == b) {
          let block = block(from, from + cells.len());
          window.paint_quad(match cells[0] {
            Some(color) => fill(block, color),
            None => outline(
              block,
              palette.muted_foreground.opacity(0.4),
              BorderStyle::Dashed,
            ),
          });
          from += cells.len();
        }
        if let Some(index) = self.hover.filter(|index| *index < count) {
          let mut cell = block(index, index + 1);
          cell.size.width = cell.size.width.max(px(2.));
          window.paint_quad(fill(cell, palette.foreground));
        }
        listen(
          bounds,
          Span::slots(count),
          count,
          hitbox,
          self.on_event,
          window,
        );
      },
    )
    .size_full()
  }
}

/// A small line without axes, for the instrument cards.
#[derive(IntoElement)]
pub struct Sparkline {
  pub color: Hsla,
  pub points: Vec<Option<f32>>,
  pub span: Span,
}

impl RenderOnce for Sparkline {
  fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
    let style = Settings::get(cx).values().line_graph_type;
    let baseline = Palette::get(cx).muted_foreground.opacity(0.2);
    canvas(
      |_, _, _| (),
      move |bounds, _, window, _| {
        if !is_in_view(bounds, window) {
          return;
        }
        let line = Bounds::new(
          point(bounds.left(), bounds.bottom() - px(1.)),
          size(bounds.size.width, px(1.)),
        );
        window.paint_quad(fill(line, baseline));
        // Leave room for half the stroke at both ends of the scale.
        let plot = bounds.inset(px(1.));
        let count = self.points.len();
        let series = Series::line(self.color, self.points);
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
          paint_series(
            &series,
            plot,
            &|index| plot.left() + plot.size.width * self.span.fraction(index, count),
            &|value| plot.bottom() - plot.size.height * (value / 100.).clamp(0., 1.),
            style,
            window,
          );
        });
      },
    )
    .size_full()
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_missing_value_breaks_the_line() {
    let runs = runs(&[None, Some(1.), Some(2.), None, Some(3.)]);
    assert_eq!(runs, vec![vec![(1, 1.), (2, 2.)], vec![(4, 3.)]]);
    assert!(super::runs::<f32>(&[None, None]).is_empty());
  }

  #[test]
  fn labels_of_marks_do_not_cover_each_other() {
    assert_eq!(mark_rows(&[0.1, 0.5]), vec![0, 0]);
    assert_eq!(mark_rows(&[0.1, 0.2, 0.3, 0.5]), vec![0, 1, 2, 0]);
    // The last one reaches back from its mark.
    assert_eq!(mark_rows(&[0.6, 0.8]), vec![0, 1]);
    assert!(mark_rows(&[]).is_empty());
  }

  #[test]
  fn a_peak_is_flat_so_the_curve_does_not_overshoot() {
    let slopes = tangents(&[(0., 0.), (1., 100.), (2., 100.), (3., 0.)]);
    assert_eq!(slopes[1], 0.);
    assert_eq!(slopes[2], 0.);
    assert_eq!(tangents(&[(0., 5.)]), vec![0.]);
  }

  #[test]
  fn points_reach_from_edge_to_edge_and_are_found_again() {
    let all = Span::all(5);
    assert_eq!(all.fraction(0, 5), 0.);
    assert_eq!(all.fraction(4, 5), 1.);
    assert_eq!(Span::all(1).fraction(0, 1), 0.);
    // Four slots, each with its point in the middle.
    let slots = Span::slots(4);
    assert_eq!(slots.fraction(0, 4), 0.125);
    assert_eq!(slots.fraction(3, 4), 0.875);
    assert_eq!([0., 0.3, 1.].map(|at| slots.index(at, 4)), [0, 1, 3]);
    // The last two of seven points are half a point and one and a half away.
    let moving = Span::moving(5, 1.5);
    assert_eq!(moving.fraction(4, 7), 0.875);
    for index in 1..5 {
      assert_eq!(all.index(all.fraction(index, 5), 5), index);
      assert_eq!(moving.index(moving.fraction(index, 7), 7), index);
    }
  }

  #[test]
  fn an_axis_clamps_values_outside_it() {
    let axis = Axis::percent();
    assert_eq!(axis.fraction(130.), 1.);
    assert_eq!(axis.fraction(-5.), 0.);
    assert_eq!(axis.fraction(50.), 0.5);
  }
}
