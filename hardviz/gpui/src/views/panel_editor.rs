//! The edit mode of the panels on the live screen, as in 1.x: a strip of the hidden
//! panels, and on each panel a button to hide it and a grip to move it by, with the
//! pointer or with the keyboard.

use std::time::{Duration, Instant};

use gpui::{
  AnyElement, App, Bounds, Context, CursorStyle, DispatchPhase, Div, Element, ElementId,
  Entity, FocusHandle, Global, GlobalElementId, InspectorElementId, IntoElement,
  KeyDownEvent, LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
  ParentElement, Pixels, Point, Role, ScrollHandle, SharedString, Styled, Task,
  WeakEntity, Window, accesskit::Action, canvas, deferred, div, prelude::*, px,
};
use gpui_component::{
  Sizable,
  button::{Button, ButtonVariants},
  live_region::LiveRegion,
  tooltip::Tooltip,
};

use crate::{
  appearance::theme::{CARD_RADIUS, Palette},
  monitoring::panels::{Layout, Panel},
  saved::view_state::ViewState,
  text::i18n::{Text, message, t},
  ui::{
    icon::{Icon, icon},
    label::label,
    parts::heading,
  },
};

/// How long a panel takes to its new place.
const SLIDE: Duration = Duration::from_millis(200);
/// Between two steps of the page when a panel is held near its edge.
const SCROLL_STEP: Duration = Duration::from_millis(16);
/// The most that the page moves in a second.
const SCROLL_SPEED: f32 = 1_500.;
/// The share of the page at the top and at the bottom where it starts to move.
const SCROLL_ZONE: f32 = 0.2;

/// The heading of every panel, whatever is in it, so that the controls of two panels side
/// by side are level.
pub const HEADER: f32 = 24.;

pub struct PanelEditor {
  is_editing: bool,
  /// The panels there is something to show in.
  available: Vec<Panel>,
  /// Those on screen, in the saved order.
  shown: Vec<Panel>,
  columns: usize,
  moving: Option<Moving>,
  /// Drawn above the others, also while it slides to its place.
  raised: Option<Panel>,
  settles_until: Option<Instant>,
  /// What a screen reader says about the move.
  said: SharedString,
  grips: [FocusHandle; Panel::ALL.len()],
  places: [Place; Panel::ALL.len()],
  /// Where the panels begin in the window.
  origin: Point<Pixels>,
  scroll: ScrollHandle,
  scrolling: Option<Task<()>>,
}

struct Moving {
  panel: Panel,
  by: By,
}

enum By {
  Pointer {
    /// Where the button went down, from where the panels begin.
    start: Point<Pixels>,
    /// How far down in the window that was, which stays when the page scrolls.
    pressed: Pixels,
    /// In the window.
    now: Point<Pixels>,
    /// Where the panels were then. They would move away from the pointer otherwise.
    places: Vec<(Panel, Bounds<Pixels>)>,
  },
  Keyboard {
    target: Panel,
    /// The page has yet to follow.
    is_out_of_sight: bool,
  },
}

/// Where a panel is, from where the panels begin.
#[derive(Clone, Copy, Default)]
struct Place {
  bounds: Bounds<Pixels>,
  drawn: Point<Pixels>,
  slide: Option<Slide>,
}

#[derive(Clone, Copy)]
struct Slide {
  from: Point<Pixels>,
  to: Point<Pixels>,
  since: Instant,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Direction {
  Up,
  Down,
  Left,
  Right,
}

/// The panels draw their own headings, so they need to find it. Weak, so that a move
/// ends with the window.
struct Current(WeakEntity<PanelEditor>);

impl Global for Current {}

impl PanelEditor {
  pub fn start(scroll: ScrollHandle, cx: &mut App) -> Entity<Self> {
    let editor = cx.new(|cx| Self {
      is_editing: false,
      available: Panel::ALL.to_vec(),
      shown: Vec::new(),
      columns: 1,
      moving: None,
      raised: None,
      settles_until: None,
      said: SharedString::default(),
      grips: Panel::ALL.map(|_| cx.focus_handle().tab_stop(true)),
      places: Default::default(),
      origin: Point::default(),
      scroll,
      scrolling: None,
    });
    cx.set_global(Current(editor.downgrade()));
    editor
  }

  pub fn set_editing(&mut self, is_editing: bool, cx: &mut Context<Self>) {
    if self.is_editing != is_editing {
      self.is_editing = is_editing;
      self.moving = None;
      self.said = SharedString::default();
      self.see(cx);
      cx.notify();
    }
  }

  /// The panels to draw, in this order, out of those there is something to show in.
  pub fn arrange(
    &mut self,
    available: Vec<Panel>,
    columns: usize,
    window: &Window,
    cx: &mut Context<Self>,
  ) -> Vec<Panel> {
    // The Tab key or a click took the keyboard elsewhere.
    if let Some(moving) = &self.moving
      && matches!(moving.by, By::Keyboard { .. })
      && !self.grips[moving.panel as usize].is_focused(window)
    {
      self.put_down(cx);
    }
    if self.available != available {
      self.available = available;
      self.see(cx);
    }
    let mut panels = ViewState::get(cx).panels();
    let shown = self.visible(&panels);
    if self.shown != shown || self.columns != columns {
      self.shown = shown;
      self.columns = columns;
      self.moving = None;
    }
    if let Some(moving) = &self.moving {
      panels.reorder(&self.moved(moving.panel, self.target(moving)));
    }
    self.visible(&panels)
  }

  fn visible(&self, panels: &Layout) -> Vec<Panel> {
    let mut order = panels.order();
    order.retain(|panel| panels.is_visible(*panel) && self.available.contains(panel));
    order
  }

  fn hidden(&self, cx: &App) -> Vec<Panel> {
    let panels = ViewState::get(cx).panels();
    let mut order = panels.order();
    order.retain(|panel| !panels.is_visible(*panel) && self.available.contains(panel));
    order
  }

  /// They came with an update, and the user has not seen them in the strip.
  fn unseen(&self, cx: &App) -> Vec<Panel> {
    let panels = ViewState::get(cx).panels();
    let mut unseen = self.available.clone();
    unseen.retain(|panel| panels.is_new(*panel));
    unseen
  }

  fn see(&self, cx: &mut App) {
    let unseen = self.unseen(cx);
    if self.is_editing && !unseen.is_empty() {
      ViewState::change_panels(cx, |panels| panels.acknowledge(&unseen));
    }
  }

  fn grab(&mut self, panel: Panel, pointer: Point<Pixels>, cx: &mut Context<Self>) {
    self.put_down(cx);
    // The new order, or the next frame would take it for a change from elsewhere.
    self.shown = self.visible(&ViewState::get(cx).panels());
    let place = |panel: &Panel| (*panel, self.places[*panel as usize].bounds);
    self.raised = Some(panel);
    self.moving = Some(Moving {
      panel,
      by: By::Pointer {
        start: pointer - self.origin,
        pressed: pointer.y,
        now: pointer,
        places: self.shown.iter().map(place).collect(),
      },
    });
    self.scrolling = Some(cx.spawn(async move |this, cx| {
      let mut last = cx.background_executor().now();
      loop {
        cx.background_executor().timer(SCROLL_STEP).await;
        // A slow computer makes fewer steps.
        let now = cx.background_executor().now();
        let passed = (now - last).min(SLIDE);
        last = now;
        match this.update(cx, |this, cx| this.scroll_at_edge(passed, cx)) {
          Ok(true) => {}
          _ => break,
        }
      }
    }));
    cx.notify();
  }

  fn drag_to(&mut self, pointer: Point<Pixels>, cx: &mut Context<Self>) {
    if let Some(Moving {
      by: By::Pointer { now, .. },
      ..
    }) = &mut self.moving
    {
      *now = pointer;
      cx.notify();
    }
  }

  /// Moves the page while a panel is held near its edge. Says whether one is held.
  fn scroll_at_edge(&mut self, passed: Duration, cx: &mut Context<Self>) -> bool {
    let Some(Moving {
      by: By::Pointer { pressed, now, .. },
      ..
    }) = &self.moving
    else {
      return false;
    };
    let page = self.scroll.bounds();
    let speed = scroll_speed(page.top(), page.bottom(), now.y, now.y - *pressed);
    let step = speed * passed.as_secs_f32();
    let mut offset = self.scroll.offset();
    let y = (offset.y - step).clamp(-self.scroll.max_offset().y, px(0.));
    if y != offset.y {
      offset.y = y;
      self.scroll.set_offset(offset);
      cx.notify();
    }
    true
  }

  /// The Space key picks a panel up and puts it down.
  fn toggle_pick_up(&mut self, panel: Panel, cx: &mut Context<Self>) {
    if self.moving.is_some() {
      self.put_down(cx);
      return;
    }
    self.raised = Some(panel);
    self.moving = Some(Moving {
      panel,
      by: By::Keyboard {
        target: panel,
        is_out_of_sight: false,
      },
    });
    self.said = message::panel_picked_up(cx, t(cx, panel.title())).into();
    cx.notify();
  }

  fn step(&mut self, direction: Direction, cx: &mut Context<Self>) {
    let Some(Moving {
      panel,
      by: By::Keyboard {
        target,
        is_out_of_sight,
      },
    }) = &mut self.moving
    else {
      return;
    };
    let index = self.shown.iter().position(|panel| panel == target);
    let next =
      index.and_then(|index| neighbor(index, self.shown.len(), self.columns, direction));
    if let Some(next) = next {
      *target = self.shown[next];
      *is_out_of_sight = true;
      let (name, count) = (t(cx, panel.title()), self.shown.len());
      self.said = message::panel_position(cx, name, next + 1, count).into();
      cx.notify();
    }
  }

  fn target(&self, moving: &Moving) -> Panel {
    match &moving.by {
      By::Keyboard { target, .. } => *target,
      By::Pointer {
        start, now, places, ..
      } => {
        let moved = *now - self.origin - *start;
        nearest(moving.panel, moved, places)
      }
    }
  }

  /// The order with `panel` in the place of `target`.
  fn moved(&self, panel: Panel, target: Panel) -> Vec<Panel> {
    let mut order = self.shown.clone();
    let place = |wanted| order.iter().position(|panel| *panel == wanted);
    if let (Some(from), Some(to)) = (place(panel), place(target)) {
      move_straight(&mut order, from, to, self.columns);
    }
    order
  }

  fn put_down(&mut self, cx: &mut Context<Self>) {
    if let Some(moving) = self.moving.take() {
      let (panel, target) = (moving.panel, self.target(&moving));
      if panel != target {
        let order = self.moved(panel, target);
        ViewState::change_panels(cx, |panels| panels.reorder(&order));
      }
      let place = self.shown.iter().position(|other| *other == target);
      if let Some(place) = place {
        let (name, count) = (t(cx, panel.title()), self.shown.len());
        self.said = message::panel_put_down(cx, name, place + 1, count).into();
      }
      self.settle(cx);
    }
  }

  fn put_back(&mut self, cx: &mut Context<Self>) {
    if let Some(moving) = self.moving.take() {
      self.said = message::panel_put_back(cx, t(cx, moving.panel.title())).into();
      self.settle(cx);
    }
  }

  fn settle(&mut self, cx: &mut Context<Self>) {
    self.scrolling = None;
    self.settles_until = Some(cx.background_executor().now() + SLIDE);
    cx.notify();
  }

  fn key_down(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
    if self.moving.is_none() {
      return;
    }
    let direction = match event.keystroke.key.as_str() {
      "up" => Direction::Up,
      "down" => Direction::Down,
      "left" => Direction::Left,
      "right" => Direction::Right,
      "escape" => {
        self.put_back(cx);
        cx.stop_propagation();
        return;
      }
      _ => return,
    };
    self.step(direction, cx);
    cx.stop_propagation();
  }

  /// How far from its place a panel is drawn: below the pointer, or on its way.
  fn offset(
    &mut self,
    panel: Panel,
    bounds: Bounds<Pixels>,
    window: &Window,
    cx: &App,
  ) -> Point<Pixels> {
    let now = cx.background_executor().now();
    let is_settling = self.settles_until.is_some_and(|until| now < until);
    if self.moving.is_none() && !is_settling {
      self.raised = None;
    }
    let slides = (self.moving.is_some() || is_settling) && !cx.reduce_motion();
    let to = bounds.origin - self.origin;
    let place = &mut self.places[panel as usize];
    place.bounds = Bounds::new(to, bounds.size);
    match &mut self.moving {
      Some(moving) if moving.panel == panel => match &mut moving.by {
        By::Pointer {
          start, now, places, ..
        } => {
          let home = places.iter().find(|(other, _)| *other == panel);
          let home = home.map_or(to, |(_, bounds)| bounds.origin);
          place.slide = None;
          place.drawn = home + (*now - self.origin - *start);
          return place.drawn - to;
        }
        By::Keyboard {
          is_out_of_sight, ..
        } => {
          if std::mem::take(is_out_of_sight) {
            reveal(&self.scroll, bounds);
            window.request_animation_frame();
          }
        }
      },
      _ => {}
    }
    if !slides {
      place.slide = None;
      place.drawn = to;
      return Point::default();
    }
    // A scrolled page does not put them on exactly the same pixel again.
    let is_at = |a: Point<Pixels>, b: Point<Pixels>| (a - b).magnitude() < 1.;
    if !place.slide.is_some_and(|slide| is_at(slide.to, to)) {
      place.slide = (!is_at(place.drawn, to)).then_some(Slide {
        from: place.drawn,
        to,
        since: now,
      });
    }
    place.drawn = to;
    if let Some(slide) = place.slide {
      let passed = (now - slide.since).as_secs_f32() / SLIDE.as_secs_f32();
      let left = (1. - passed.min(1.)).powi(3);
      place.drawn = to + (slide.from - slide.to) * left;
      if passed < 1. {
        window.request_animation_frame();
      }
    }
    place.drawn - to
  }

  /// Turns the edit mode on and off.
  pub fn button(editor: &Entity<Self>, cx: &App) -> impl IntoElement + use<> {
    let this = editor.read(cx);
    let is_editing = this.is_editing;
    let unseen = if is_editing { 0 } else { this.unseen(cx).len() };
    let (symbol, text) = if is_editing {
      (Icon::Check, Text::DoneEditing)
    } else {
      (Icon::Sliders, Text::EditPanels)
    };
    let palette = Palette::get(cx);
    let badge = (unseen > 0).then(|| {
      div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .min_w(px(16.))
        .h(px(16.))
        .px_1()
        .rounded_full()
        .bg(palette.primary)
        .text_color(palette.primary_foreground)
        .text_size(px(10.))
        .child(unseen.to_string())
    });
    let editor = editor.clone();
    Button::new("edit-panels")
      .map(|button| {
        if is_editing {
          button.primary()
        } else {
          button.outline()
        }
      })
      .icon(gpui_component::Icon::default().path(symbol.path()))
      .label(t(cx, text))
      .toggled(is_editing)
      .when(unseen > 0, |button| {
        let label = message::edit_panels_with_unseen(cx, unseen as i64);
        button.accessibility_label(label)
      })
      .children(badge)
      .on_click(move |_, _, cx| {
        editor.update(cx, |editor, cx| editor.set_editing(!is_editing, cx));
      })
  }

  /// The hidden panels, each with a button that shows it again.
  pub fn strip(editor: &Entity<Self>, cx: &App) -> Option<Div> {
    let this = editor.read(cx);
    let hidden = this.hidden(cx);
    if !this.is_editing || hidden.is_empty() {
      return None;
    }
    let palette = Palette::get(cx);
    let buttons = hidden.into_iter().map(|panel| {
      let name = t(cx, panel.title());
      Button::new(("show-panel", panel as usize))
        .outline()
        .small()
        .rounded(px(14.))
        .bg(palette.card)
        .border_color(palette.muted_foreground.opacity(0.4))
        .icon(gpui_component::Icon::default().path(Icon::Plus.path()))
        .label(name)
        .accessibility_label(message::show_panel(cx, name))
        .on_click(move |_, _, cx| {
          ViewState::change_panels(cx, |panels| panels.set_visible(panel, true));
        })
    });
    Some(
      div()
        .flex()
        .flex_none()
        .flex_wrap()
        .items_center()
        .gap_2()
        .px_4()
        .py(px(10.))
        .rounded(px(CARD_RADIUS))
        .border_1()
        .border_dashed()
        .border_color(palette.muted_foreground.opacity(0.4))
        .text_size(px(12.))
        .text_color(palette.muted_foreground)
        .child(label(t(cx, Text::HiddenPanels)))
        .children(buttons),
    )
  }

  /// Holds the rows of panels, and follows the pointer while it has one of them.
  pub fn grid(editor: &Entity<Self>, rows: Vec<Div>, gap: f32, cx: &App) -> Div {
    let said = editor.read(cx).said.clone();
    let (measured, followed) = (editor.clone(), editor.clone());
    let pointer = canvas(
      move |bounds, _, cx| measured.update(cx, |this, _| this.origin = bounds.origin),
      move |_, _, window, cx| follow_pointer(&followed, window, cx),
    );
    div()
      .relative()
      .flex()
      .flex_col()
      .flex_none()
      .gap(px(gap))
      // Before the panels, which are placed from where it is.
      .child(pointer.absolute().inset_0())
      .child(
        LiveRegion::new("panel-move", said)
          .absolute()
          .size_0()
          .overflow_hidden(),
      )
      .children(rows)
  }
}

/// Lets go of a panel wherever the button comes up, also outside of the window.
fn follow_pointer(editor: &Entity<PanelEditor>, window: &mut Window, cx: &App) {
  let moving = editor.read(cx).moving.as_ref();
  if !moving.is_some_and(|moving| matches!(moving.by, By::Pointer { .. })) {
    return;
  }
  window.set_window_cursor_style(CursorStyle::ClosedHand);
  let this = editor.clone();
  window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
    if phase == DispatchPhase::Capture {
      this.update(cx, |this, cx| {
        if event.pressed_button == Some(MouseButton::Left) {
          this.drag_to(event.position, cx);
        } else {
          this.put_down(cx);
        }
      });
      // Nothing below the panel reacts.
      cx.stop_propagation();
    }
  });
  let this = editor.clone();
  window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
    if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
      this.update(cx, |this, cx| {
        this.drag_to(event.position, cx);
        this.put_down(cx);
      });
    }
  });
}

/// How fast the page moves while the pointer is at `y`, per second. Only the way the pointer
/// went, because the grip of a panel can be near the edge from the start.
fn scroll_speed(top: Pixels, bottom: Pixels, y: Pixels, moved: Pixels) -> Pixels {
  let zone = (bottom - top) * SCROLL_ZONE;
  if zone <= px(0.) {
    return px(0.);
  }
  let (above, below) = ((top + zone - y) / zone, (y - bottom + zone) / zone);
  if above > 0. && moved < px(0.) {
    px(-SCROLL_SPEED * above.min(1.))
  } else if below > 0. && moved > px(0.) {
    px(SCROLL_SPEED * below.min(1.))
  } else {
    px(0.)
  }
}

/// The panel whose middle is the nearest to the one of `panel`, `moved` this far.
fn nearest(
  panel: Panel,
  moved: Point<Pixels>,
  places: &[(Panel, Bounds<Pixels>)],
) -> Panel {
  let home = places.iter().find(|(other, _)| *other == panel);
  let Some(center) = home.map(|(_, bounds)| bounds.center() + moved) else {
    return panel;
  };
  let distance = |bounds: &Bounds<Pixels>| (bounds.center() - center).magnitude();
  let nearest = places
    .iter()
    .min_by(|(_, a), (_, b)| distance(a).total_cmp(&distance(b)));
  nearest.map_or(panel, |(panel, _)| *panel)
}

/// Within a column those between them close up. To the other column the two change places.
/// So no other panel goes sideways when one is moved up or down.
fn move_straight(order: &mut [Panel], from: usize, to: usize, columns: usize) {
  if from % columns != to % columns {
    order.swap(from, to);
    return;
  }
  let mut place = from;
  while place != to {
    let next = if place < to {
      place + columns
    } else {
      place - columns
    };
    order.swap(place, next);
    place = next;
  }
}

/// The place beside `index`, where `count` are in rows of `columns`.
fn neighbor(
  index: usize,
  count: usize,
  columns: usize,
  direction: Direction,
) -> Option<usize> {
  let column = index % columns;
  let last = count.checked_sub(1)?;
  match direction {
    Direction::Up => index.checked_sub(columns),
    // The last row can be shorter.
    Direction::Down => {
      (index / columns < last / columns).then(|| (index + columns).min(last))
    }
    Direction::Left => (column > 0).then(|| index - 1),
    Direction::Right => (column + 1 < columns && index < last).then(|| index + 1),
  }
}

/// Moves the page so that a panel is on it, from its top when it is too high.
fn reveal(scroll: &ScrollHandle, bounds: Bounds<Pixels>) {
  let page = scroll.bounds();
  let mut offset = scroll.offset();
  if bounds.top() < page.top() || bounds.size.height > page.size.height {
    offset.y += page.top() - bounds.top();
  } else if bounds.bottom() > page.bottom() {
    offset.y += page.bottom() - bounds.bottom();
  }
  offset.y = offset.y.clamp(-scroll.max_offset().y, px(0.));
  scroll.set_offset(offset);
}

/// The top of a panel: its name, what else belongs there, and in the edit mode the
/// controls at the end.
pub fn panel_header(panel: Panel, aside: Option<AnyElement>, cx: &App) -> Div {
  let title = heading(panel.symbol(), panel.hue(cx), t(cx, panel.title()), cx);
  div()
    .flex()
    .items_center()
    .gap_2()
    .h(px(HEADER))
    .child(title.flex_none())
    .child(
      div()
        .flex()
        .flex_1()
        .min_w_0()
        .justify_end()
        .children(aside),
    )
    .children(panel_controls(panel, cx))
}

/// Hides and moves a panel. Only there in the edit mode.
pub fn panel_controls(panel: Panel, cx: &App) -> Option<Div> {
  let editor = &cx.try_global::<Current>()?.0.upgrade()?;
  let this = editor.read(cx);
  if !this.is_editing {
    return None;
  }
  let name = t(cx, panel.title());
  let hide = message::hide_panel(cx, name);
  Some(
    div()
      .flex()
      .flex_none()
      .items_center()
      .gap_1()
      // They are higher than a heading. What is beside them can take more than one line.
      .h(px(HEADER))
      .self_start()
      .child(
        Button::new(("hide-panel", panel as usize))
          .ghost()
          .small()
          .size(px(28.))
          .icon(
            gpui_component::Icon::default()
              .path(Icon::EyeSlash.path())
              .text_color(Palette::get(cx).muted_foreground),
          )
          .tooltip(hide.clone())
          .accessibility_label(hide)
          .on_click(move |_, _, cx| {
            ViewState::change_panels(cx, |panels| panels.set_visible(panel, false));
          }),
      )
      .child(grip(panel, editor, this, cx)),
  )
}

fn grip(
  panel: Panel,
  editor: &Entity<PanelEditor>,
  this: &PanelEditor,
  cx: &App,
) -> impl IntoElement + use<> {
  let palette = Palette::get(cx);
  let label = SharedString::from(message::reorder_panel(cx, t(cx, panel.title())));
  let is_held = this.moving.as_ref().is_some_and(|it| it.panel == panel);
  let [grabbed, pressed, asked, keys] = [(); 4].map(|()| editor.clone());
  div()
    .id(("reorder-panel", panel as usize))
    .debug_selector(move || format!("reorder-{panel:?}"))
    .role(Role::Button)
    .aria_label(label.clone())
    .aria_description(t(cx, Text::ReorderPanelHint))
    .track_focus(&this.grips[panel as usize])
    .tab_index(0)
    .flex()
    .flex_none()
    .items_center()
    .justify_center()
    .size(px(28.))
    .rounded(px(8.))
    .cursor_grab()
    .hover(|style| style.bg(palette.muted))
    .when(is_held, |grip| grip.bg(palette.muted))
    .focus_visible(|style| style.border_1().border_color(palette.foreground))
    .when(!is_held, |grip| {
      grip.tooltip(move |window, cx| Tooltip::new(label.clone()).build(window, cx))
    })
    .on_mouse_down(MouseButton::Left, move |event: &MouseDownEvent, _, cx| {
      grabbed.update(cx, |this, cx| this.grab(panel, event.position, cx));
    })
    .on_click(move |event, _, cx| {
      if event.is_keyboard() {
        pressed.update(cx, |this, cx| this.toggle_pick_up(panel, cx));
      }
    })
    // Would press the mouse button and release it at once.
    .on_a11y_action(Action::Click, move |_, window, cx| {
      asked.update(cx, |this, cx| {
        this.grips[panel as usize].focus(window, cx);
        this.toggle_pick_up(panel, cx);
      });
    })
    .on_key_down(move |event, _, cx| {
      keys.update(cx, |this, cx| this.key_down(event, cx));
    })
    .child(icon(Icon::Grip, px(16.), palette.muted_foreground))
}

/// A panel in its place, or drawn away from it while it moves.
pub struct Slot {
  panel: Panel,
  editor: Entity<PanelEditor>,
  content: AnyElement,
}

impl Slot {
  pub fn new(panel: Panel, editor: &Entity<PanelEditor>, content: Div, cx: &App) -> Self {
    let is_raised = editor.read(cx).raised == Some(panel);
    Self {
      panel,
      editor: editor.clone(),
      content: if is_raised {
        deferred(content.rounded(px(CARD_RADIUS)).shadow_lg()).into_any_element()
      } else {
        content.into_any_element()
      },
    }
  }
}

impl Element for Slot {
  type RequestLayoutState = ();
  type PrepaintState = ();

  fn id(&self) -> Option<ElementId> {
    None
  }

  fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
    None
  }

  fn request_layout(
    &mut self,
    _: Option<&GlobalElementId>,
    _: Option<&InspectorElementId>,
    window: &mut Window,
    cx: &mut App,
  ) -> (LayoutId, ()) {
    (self.content.request_layout(window, cx), ())
  }

  fn prepaint(
    &mut self,
    _: Option<&GlobalElementId>,
    _: Option<&InspectorElementId>,
    bounds: Bounds<Pixels>,
    (): &mut (),
    window: &mut Window,
    cx: &mut App,
  ) {
    let offset = self.editor.update(cx, |editor, cx| {
      editor.offset(self.panel, bounds, window, cx)
    });
    window.with_element_offset(offset, |window| self.content.prepaint(window, cx));
  }

  fn paint(
    &mut self,
    _: Option<&GlobalElementId>,
    _: Option<&InspectorElementId>,
    _: Bounds<Pixels>,
    (): &mut (),
    (): &mut (),
    window: &mut Window,
    cx: &mut App,
  ) {
    self.content.paint(window, cx);
  }
}

#[cfg(test)]
mod tests {
  use gpui::{TestAppContext, point, size};

  use super::*;
  use crate::{views::tests::Interface, window::main_window};

  #[gpui::test]
  fn a_move_ends_with_the_window(cx: &mut TestAppContext) {
    let mut app = Interface::open(cx);
    app.activate("Button", "Edit panels");
    let editor = app.window.read(|cx| cx.global::<Current>().0.clone());
    let grabbed = editor.update(&mut app.window, |this, cx| {
      this.grab(Panel::Usage, Point::default(), cx);
    });
    grabbed.unwrap();
    app.pause(SCROLL_STEP);
    assert!(editor.upgrade().is_some());
    app.window.update(main_window::keep_running);
    app.settle();
    // The page no longer scrolls for it, because that ends with the editor.
    assert!(editor.upgrade().is_none());
  }

  #[test]
  fn the_arrow_keys_go_to_the_panel_beside() {
    use Direction::*;
    let steps = |index, count, columns| {
      [Up, Down, Left, Right].map(|way| neighbor(index, count, columns, way))
    };
    assert_eq!(steps(0, 3, 1), [None, Some(1), None, None]);
    assert_eq!(steps(2, 3, 1), [Some(1), None, None, None]);
    // Two columns with three rows, of which the last has one panel.
    assert_eq!(steps(0, 5, 2), [None, Some(2), None, Some(1)]);
    assert_eq!(steps(3, 5, 2), [Some(1), Some(4), Some(2), None]);
    assert_eq!(steps(4, 5, 2), [Some(2), None, None, None]);
  }

  #[test]
  fn no_other_panel_goes_sideways_when_one_is_moved_up_or_down() {
    let moved = |from, to, columns| {
      let mut order = Panel::ALL;
      move_straight(&mut order, from, to, columns);
      order.map(|panel| panel as usize)
    };
    assert_eq!(moved(0, 4, 2), [2, 1, 4, 3, 0, 5, 6]);
    assert_eq!(moved(5, 1, 2), [0, 5, 2, 1, 4, 3, 6]);
    // To the other column only two panels move.
    assert_eq!(moved(0, 3, 2), [3, 1, 2, 0, 4, 5, 6]);
    assert_eq!(moved(3, 1, 1), [0, 3, 1, 2, 4, 5, 6]);
    assert_eq!(moved(2, 2, 2), [0, 1, 2, 3, 4, 5, 6]);
  }

  #[test]
  fn a_dragged_panel_takes_the_place_whose_middle_is_nearest() {
    let place = |panel, top: f32, height: f32| {
      let origin = point(px(0.), px(top));
      (panel, Bounds::new(origin, size(px(500.), px(height))))
    };
    let places = [
      place(Panel::Usage, 0., 400.),
      place(Panel::Power, 412., 200.),
      place(Panel::Cores, 624., 100.),
    ];
    let moved = |y: f32| nearest(Panel::Usage, point(px(0.), px(y)), &places);
    // The middles are at 200, 512 and 674.
    assert_eq!(moved(-500.), Panel::Usage);
    assert_eq!(moved(150.), Panel::Usage);
    assert_eq!(moved(160.), Panel::Power);
    assert_eq!(moved(400.), Panel::Cores);
  }

  #[test]
  fn the_page_scrolls_only_the_way_the_panel_goes() {
    let speed = |y: f32, moved: f32| {
      let (top, bottom) = (px(100.), px(600.));
      f32::from(scroll_speed(top, bottom, px(y), px(moved)))
    };
    assert_eq!(speed(350., 50.), 0.);
    // A grip that is near the top from the start.
    assert_eq!(speed(110., 5.), 0.);
    assert_eq!(speed(150., -5.), -SCROLL_SPEED / 2.);
    assert_eq!(speed(20., -5.), -SCROLL_SPEED);
    assert_eq!(speed(550., 5.), SCROLL_SPEED / 2.);
    assert_eq!(speed(550., -5.), 0.);
  }
}
