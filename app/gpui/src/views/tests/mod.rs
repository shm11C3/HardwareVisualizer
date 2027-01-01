//! The app as a user meets it, on generated data and without a display.
//!
//! Controls are found by their role and name in the accessibility tree and used
//! with the keyboard, so a test also fails when a screen reader or the keyboard can
//! no longer reach one.

mod app_menu;
mod assistive;
mod consent;
mod drawn;
mod external_access;
mod failures;
mod insights;
mod notices;
mod performance;
mod reads;
mod settings;
mod shell;
mod specifications;
mod update;
mod window;

use std::{path::Path, sync::Arc, time::Duration};

use gpui::{
  KeyDownEvent, KeyUpEvent, Keystroke, Modifiers, MouseButton, Pixels, Point, Render,
  ScrollDelta, ScrollEvent, Size, TestAppContext, VisualTestContext, point, prelude::*,
  px, size,
};
use gpui_component::Root;
use serde_json::Value;
use tokio::{
  runtime::{Builder, Runtime},
  sync::mpsc::unbounded_channel,
  task::yield_now,
  time::sleep,
};

use crate::{
  backend::{Backend, SharedBackend},
  monitoring::live::Live,
  saved::{settings::Settings, view_state::ViewState},
  text::i18n::Language,
  window::{main_window, placement},
};

/// More steps than any screen has controls.
const FOCUS_LIMIT: usize = 100;

/// Lets every read finish and the app take what came of it.
pub fn settle(runtime: &Runtime, cx: &TestAppContext) {
  for _ in 0..8 {
    runtime.block_on(async {
      for _ in 0..32 {
        yield_now().await;
      }
    });
    cx.run_until_parked();
  }
}

/// Starts the app on generated data, as the system does at sign-in or as a user does.
pub fn launch(
  settings: Settings,
  folder: Option<&Path>,
  by_system: bool,
  cx: &mut TestAppContext,
) -> Runtime {
  let runtime = Builder::new_current_thread().enable_time().build().unwrap();
  let (backend, receiver) = Backend::demo(runtime.handle().clone());
  let (_, requests) = unbounded_channel();
  cx.update(|cx| {
    crate::prepare(settings, cx);
    ViewState::load(folder.map(|folder| folder.join("store.json")), cx);
    if let Some(folder) = folder {
      placement::take_over(folder, cx);
    }
    cx.set_global(SharedBackend(Arc::new(backend)));
    cx.observe_global::<Settings>(crate::follow_settings)
      .detach();
    ViewState::follow(cx, crate::follow_view_state);
    crate::appearance::pictures::start(folder.map(Into::into), cx);
    super::shell::bind_keys(cx);
    // Whatever the system of this machine speaks.
    Settings::update(cx, |values| {
      values.language.get_or_insert(Language::En);
    });
    crate::window::app_menu::start(true, cx);
    let live = cx.new(|cx| Live::new(receiver, cx));
    main_window::save_at_quit(cx);
    main_window::start(live, by_system, None, requests, cx);
  });
  cx.run_until_parked();
  runtime
}

pub struct Interface {
  pub window: VisualTestContext,
  /// Runs on this thread and only when asked to, so that a test sees every read
  /// finished and none half done.
  runtime: Runtime,
}

/// One control or landmark, with what a screen reader says about it.
#[derive(Debug, Clone, PartialEq)]
pub struct Node {
  key: String,
  role: String,
  name: String,
  aria: Value,
}

impl Node {
  /// Whether it is `selected`, `toggled` or `expanded`.
  pub fn is(&self, state: &str) -> bool {
    match &self.aria[state] {
      Value::Bool(value) => *value,
      Value::String(value) => value == "True",
      _ => false,
    }
  }

  /// What it says beside its name, such as how a table is sorted by it.
  pub fn description(&self) -> &str {
    self.aria["description"].as_str().unwrap_or_default()
  }

  fn actions(&self) -> impl Iterator<Item = &str> {
    let actions = self.aria["on_action"].as_array().into_iter().flatten();
    actions.filter_map(Value::as_str)
  }

  /// A disabled control offers no action, but a button can keep the focus.
  pub fn is_enabled(&self) -> bool {
    self.actions().any(|action| action != "Focus")
  }
}

impl Interface {
  /// Opens the main window with nothing saved.
  pub fn open(cx: &mut TestAppContext) -> Self {
    Self::open_with(Settings::in_memory(), None, cx)
  }

  /// Opens it with the files of `folder`, which it also writes.
  fn open_in(folder: &Path, cx: &mut TestAppContext) -> Self {
    let settings = Settings::load(folder.join("settings.json"));
    Self::open_with(settings, Some(folder), cx)
  }

  fn open_with(
    settings: Settings,
    folder: Option<&Path>,
    cx: &mut TestAppContext,
  ) -> Self {
    let runtime = launch(settings, folder, false, cx);
    Self::of(runtime, cx)
  }

  /// Opens the small window that is there in place of the app.
  pub fn open_notice<V: Render>(notice: V, cx: &mut TestAppContext) -> Self {
    let runtime = Builder::new_current_thread().build().unwrap();
    cx.update(|cx| {
      crate::prepare(Settings::in_memory(), cx);
      Settings::update(cx, |values| values.language = Some(Language::En));
    });
    cx.add_window(|window, cx| {
      let notice = cx.new(|_| notice);
      Root::new(notice, window, cx)
    });
    Self::of(runtime, cx)
  }

  fn of(runtime: Runtime, cx: &TestAppContext) -> Self {
    let window = cx.windows()[0];
    let mut window = VisualTestContext::from_window(window, cx);
    window.simulate_accessibility_activation();
    let mut interface = Self { window, runtime };
    interface.settle();
    interface
  }

  /// Goes on in the window that was opened after this one.
  pub fn reopened(self) -> Self {
    Self::of(self.runtime, &self.window)
  }

  pub fn settle(&mut self) {
    settle(&self.runtime, &self.window);
  }

  /// Lets a pause of the app pass, for example before it reads what was chosen.
  pub fn pause(&mut self, pause: Duration) {
    self.window.executor().advance_clock(pause);
    self.settle();
  }

  /// Lets work that takes a while go on, such as one that the demo imitates.
  fn wait(&mut self, time: Duration) {
    self.runtime.block_on(async { sleep(time).await });
    self.settle();
  }

  pub fn is_open(&self) -> bool {
    !self.window.windows().is_empty()
  }

  fn resize(&mut self, size: Size<Pixels>) {
    self.window.simulate_resize(size);
    self.settle();
  }

  /// Presses and releases keys, given with spaces between them.
  pub fn press(&mut self, keys: &str) {
    let os = self.window.read(|cx| cx.platform_info().os);
    for key in keys.split(' ') {
      let keystroke = Keystroke::parse_with_os(key, os).unwrap();
      self.window.simulate_event(KeyDownEvent {
        keystroke: keystroke.clone(),
        is_held: false,
        prefer_character_input: false,
      });
      // The mini monitor closes as soon as a key is down.
      let window = self.window.window_handle();
      if !self.window.windows().contains(&window) {
        break;
      }
      // Controls react to the release.
      self.window.simulate_event(KeyUpEvent { keystroke });
    }
    self.settle();
  }

  /// Where something is that only the pointer can use, by its debug selector.
  fn place(&mut self, selector: &'static str) -> Point<Pixels> {
    self.tree();
    let bounds = self.window.debug_bounds(selector);
    bounds.expect(selector).center()
  }

  /// Turns the wheel by some lines, away from the user when `lines` is positive.
  /// Pixels would be a touchpad, whose gesture macOS keeps with what it began on.
  fn turn_wheel(&mut self, selector: &'static str, lines: f32) {
    self.turn_wheel_with(Modifiers::default(), selector, lines);
  }

  /// Turns the wheel while keys such as Shift are held.
  fn turn_wheel_with(
    &mut self,
    modifiers: Modifiers,
    selector: &'static str,
    lines: f32,
  ) {
    self.scroll(modifiers, selector, ScrollDelta::Lines(point(0., lines)));
  }

  /// Scrolls with a mouse wheel or a touchpad.
  fn scroll(&mut self, modifiers: Modifiers, selector: &'static str, delta: ScrollDelta) {
    let position = self.place(selector);
    self.window.simulate_mouse_move(position, None, modifiers);
    self.window.simulate_event(ScrollEvent {
      position,
      modifiers,
      delta,
      ..ScrollEvent::default()
    });
    self.settle();
  }

  /// Holds the mouse button down on something for `time`. When it `slips`, the
  /// pointer leaves and comes back before the button is released.
  fn hold(&mut self, selector: &'static str, time: Duration, slips: bool) {
    let (position, none) = (self.place(selector), Modifiers::default());
    self.window.simulate_mouse_move(position, None, none);
    self
      .window
      .simulate_mouse_down(position, MouseButton::Left, none);
    let step = Duration::from_millis(50);
    for _ in 0..time.as_millis() / step.as_millis() {
      self.pause(step);
    }
    if slips {
      let (left, button) = (Point::default(), MouseButton::Left);
      self.window.simulate_mouse_move(left, button, none);
      self.settle();
      self.window.simulate_mouse_move(position, button, none);
      self.settle();
    }
    self
      .window
      .simulate_mouse_up(position, MouseButton::Left, none);
    self.settle();
  }

  /// Drags between two shares of the width of what has this selector.
  fn drag(&mut self, selector: &'static str, from: f32, to: f32) {
    self.tree();
    let bounds = self.window.debug_bounds(selector).unwrap();
    let [from, to] = [from, to].map(|across| {
      let x = bounds.left() + bounds.size.width * across;
      point(x, bounds.center().y)
    });
    let (left, none) = (MouseButton::Left, Modifiers::none());
    self.window.simulate_mouse_move(from, None, none);
    self.window.simulate_mouse_down(from, left, none);
    self.window.simulate_mouse_move(to, left, none);
    self.window.simulate_mouse_up(to, left, none);
    self.settle();
  }

  /// Clicks at a share of the width of what has this selector. Only for what
  /// also has another way, such as a chart beside a field.
  fn click_at(&mut self, selector: &'static str, across: f32) {
    self.tree();
    let bounds = self.window.debug_bounds(selector).unwrap();
    let at = point(
      bounds.left() + bounds.size.width * across,
      bounds.center().y,
    );
    self.window.simulate_mouse_move(at, None, Modifiers::none());
    self.window.simulate_click(at, Modifiers::none());
    self.settle();
  }

  fn type_text(&mut self, text: &str) {
    self.window.simulate_input(text);
    self.settle();
  }

  /// What assistive technology is told about the window. Nothing is drawn anew that
  /// the app would reuse, because a reused view can be missing here.
  fn tree(&mut self) -> Value {
    let json = self.window.update(|window, cx| {
      window.draw(cx).clear(cx);
      window.debug_a11y_tree_json()
    });
    serde_json::from_str(&json.unwrap()).unwrap()
  }

  fn nodes(&mut self) -> Vec<Node> {
    let tree = self.tree();
    let nodes = tree["nodes"].as_object().unwrap();
    let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
    nodes
      .iter()
      .map(|(key, node)| Node {
        key: key.clone(),
        role: text(&node["aria"]["role"]),
        // The name of a text is what it says.
        name: text(match node["aria"]["role"].as_str() {
          Some("Label") => &node["aria"]["value"],
          _ => &node["aria"]["label"],
        }),
        aria: node["aria"].clone(),
      })
      .collect()
  }

  pub fn find(&mut self, role: &str, name: &str) -> Option<Node> {
    let mut nodes = self.nodes().into_iter();
    nodes.find(|node| node.role == role && node.name == name)
  }

  pub fn get(&mut self, role: &str, name: &str) -> Node {
    self.find(role, name).unwrap_or_else(|| {
      let nodes = self.nodes();
      let nodes = nodes.iter().map(|n| format!("{} {:?}", n.role, n.name));
      let nodes = nodes.collect::<Vec<_>>().join("\n");
      panic!("no {role} {name:?} among:\n{nodes}")
    })
  }

  fn focused(&mut self) -> Option<Node> {
    let tree = self.tree();
    let key = tree["gpui_focus"].as_str()?;
    self.nodes().into_iter().find(|node| node.key == key)
  }

  /// Moves the focus to a control: with the Tab key, and with the arrow keys inside
  /// a group, which the Tab key enters only once.
  fn focus(&mut self, role: &str, name: &str) {
    let mut passed = Vec::new();
    while passed.len() < FOCUS_LIMIT {
      if let Some(node) = self.focused() {
        if node.role == role && node.name == name {
          return;
        }
        let is_in_group = self.is_in_group_with(&node, role, name);
        passed.push(format!("{} {:?}", node.role, node.name));
        self.press(if is_in_group { "right" } else { "tab" });
      } else {
        passed.push("nothing".to_owned());
        self.press("tab");
      }
    }
    panic!(
      "the keyboard does not reach {role} {name:?}, only:\n{}",
      passed.join("\n")
    );
  }

  /// Names of everything with this role.
  fn names(&mut self, role: &str) -> Vec<String> {
    let nodes = self.nodes().into_iter();
    nodes
      .filter(|node| node.role == role)
      .map(|node| node.name)
      .collect()
  }

  fn is_in_group_with(&mut self, node: &Node, role: &str, name: &str) -> bool {
    if node.aria["position_in_set"].is_null() || node.role != role {
      return false;
    }
    let tree = self.tree();
    let nodes = tree["nodes"].as_object().unwrap();
    let members = |parent: &Value| parent["children"].as_array().cloned();
    let group = nodes
      .values()
      .filter_map(members)
      .find(|members| members.iter().any(|member| *member == node.key.as_str()));
    group.is_some_and(|members| {
      members.iter().any(|member| {
        let member = &nodes[member.as_str().unwrap()]["aria"];
        member["role"] == role && member["label"] == name
      })
    })
  }

  /// Reaches a control with the keyboard and presses it, unless reaching it was
  /// enough to choose it.
  pub fn activate(&mut self, role: &str, name: &str) {
    self.focus(role, name);
    let is_chosen = self
      .focused()
      .is_some_and(|node| !node.aria["position_in_set"].is_null() && node.is("selected"));
    if !is_chosen {
      self.press("enter");
    }
  }

  pub fn settings<T>(&mut self, read: impl FnOnce(&Settings) -> T) -> T {
    self.window.update(|_, cx| read(Settings::get(cx)))
  }
}
