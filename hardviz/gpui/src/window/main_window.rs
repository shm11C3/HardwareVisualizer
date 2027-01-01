//! The main window, which comes and goes while the app keeps recording.

use std::time::{Duration, Instant};

use gpui::{
  Action, AnyWindowHandle, App, Bounds, Entity, Global, Pixels, QuitMode, Window,
  WindowBounds, WindowOptions, point, prelude::*, px, size,
};
use gpui_component::{
  Root, WindowExt,
  button::{Button, ButtonVariants},
  dialog::DialogFooter,
};
use tokio::sync::mpsc::UnboundedReceiver;

#[cfg(windows)]
use crate::startup::elevation;
use crate::{
  monitoring::live::Live,
  notices::{consent, history_problem},
  saved::{
    settings::{Settings, Values},
    view_state::{Placement, ViewState},
  },
  startup::autostart,
  text::i18n::{Text, t},
  tray::{self, Request},
  update,
  views::{
    insights,
    shell::{Shell, ShowUpdate},
  },
  window::placement::{self, Place},
};

/// Closes to the tray without asking and whatever is saved, for measuring the
/// app in the background. 1.x has it as well.
const CLOSE_TO_BACKGROUND: &str = "HARDVIZ_CLOSE_TO_BACKGROUND";

struct MainWindow {
  live: Entity<Live>,
  state: State,
  /// Whether the app goes on when the window cannot be opened.
  may_stay_closed: bool,
  normal: Normal,
  /// For the window that is about to open.
  then: Option<Box<dyn Action>>,
  is_passing_on: bool,
}

enum State {
  Closed,
  Opening,
  Open(AnyWindowHandle),
}

impl Global for MainWindow {}

#[cfg(test)]
pub fn live(cx: &App) -> Entity<Live> {
  cx.global::<MainWindow>().live.clone()
}

/// Opens the window, unless the system started the app, and follows the tray and
/// later launches of the app.
pub fn start(
  live: Entity<Live>,
  by_system: bool,
  shown_again: Option<UnboundedReceiver<()>>,
  mut requests: UnboundedReceiver<Request>,
  cx: &mut App,
) {
  cx.set_global(MainWindow {
    live,
    state: State::Closed,
    may_stay_closed: false,
    normal: Normal::default(),
    then: None,
    is_passing_on: false,
  });
  let has_problem = history_problem::exists(cx);
  if has_problem {
    ViewState::update(cx, |state| state.set_mini(false));
  }
  // Nothing is recorded with a problem, which the tray would hide.
  if by_system && !has_problem {
    stay_in_tray(cx);
  } else {
    show(cx);
  }
  cx.spawn(async move |cx| {
    while let Some(request) = requests.recv().await {
      cx.update(|cx| match request {
        #[cfg(windows)]
        Request::Icon(icon) if !tray::shown_readings(cx).is_empty() => {
          tray::flyout::toggle(icon, cx);
        }
        #[cfg(windows)]
        Request::Icon(_) => show(cx),
        Request::Open => show(cx),
        Request::Update => show_update(cx),
        Request::Quit => quit(cx),
      });
    }
  })
  .detach();
  if let Some(mut shown_again) = shown_again {
    cx.spawn(async move |cx| {
      while shown_again.recv().await.is_some() {
        cx.update(show);
      }
    })
    .detach();
  }
}

/// Keeps the place of a window that is still open when the app ends, such as when the
/// user signs out. It has to be the first to hear of it: the system may not wait for
/// the others.
pub fn save_at_quit(cx: &App) {
  cx.on_app_quit(|cx| {
    if let Some(MainWindow {
      state: State::Open(window),
      ..
    }) = cx.try_global()
    {
      let _ = window.update(cx, |_, window, cx| remember_placement(window, cx));
    }
    async {}
  })
  .detach();
}

/// Leaves the window closed, unless there is no icon to open it from. The desktop
/// may still be starting, so the icon gets a few seconds.
fn stay_in_tray(cx: &mut App) {
  cx.set_quit_mode(QuitMode::Explicit);
  let given_up = cx.background_executor().now() + Duration::from_secs(10);
  cx.spawn(async move |cx| {
    while cx.background_executor().now() < given_up {
      let is_reachable = cx.update(|cx| tray::is_reachable(cx)).await;
      #[cfg(windows)]
      let is_reachable = is_reachable && cx.update(tray::insist);
      if is_reachable {
        cx.update(|cx| cx.global_mut::<MainWindow>().may_stay_closed = true);
        return;
      }
      cx.background_executor()
        .timer(Duration::from_millis(500))
        .await;
    }
    cx.update(|cx| {
      if matches!(cx.global::<MainWindow>().state, State::Closed) {
        show(cx);
      }
    });
  })
  .detach();
}

/// Brings the window to the front, or opens it again.
pub fn show(cx: &mut App) {
  let Some(main) = cx.try_global::<MainWindow>() else {
    return;
  };
  cx.activate(true);
  match main.state {
    State::Closed => open(cx),
    State::Opening => {}
    State::Open(window) => {
      let _ = window.update(cx, |_, window, _| window.activate_window());
    }
  }
}

/// Does something in the window. Returns whether there is one.
pub fn update(cx: &mut App, change: impl FnOnce(&mut Window, &mut App)) -> bool {
  let Some(MainWindow {
    state: State::Open(window),
    ..
  }) = cx.try_global()
  else {
    return false;
  };
  let window = *window;
  window
    .update(cx, |_, window, cx| change(window, cx))
    .is_ok()
}

/// Brings the window to the front, or opens it, and gives it an action. For one that
/// did not reach the shell because the window is closed or minimized. A dialog keeps it
/// from the shell as well, and then it comes here again.
pub fn show_with(action: impl Action, cx: &mut App) {
  let Some(main) = cx.try_global::<MainWindow>() else {
    return;
  };
  if main.is_passing_on {
    return;
  }
  let open = match main.state {
    State::Open(window) => Some(window),
    State::Closed | State::Opening => None,
  };
  show(cx);
  if let Some(window) = open {
    pass_on(Box::new(action), window, cx);
  } else {
    then(action, cx);
  }
}

/// Shows the window with the newer version. A dialog that is open keeps the action from
/// the shell, so the wish is noted for when it closes.
pub fn show_update(cx: &mut App) {
  let mut has_dialog = false;
  update(cx, |window, cx| {
    has_dialog = window.has_active_dialog(cx);
    if has_dialog {
      crate::update::show(window, cx);
    }
  });
  if has_dialog {
    show(cx);
  } else {
    show_with(ShowUpdate, cx);
  }
}

/// Gives an action to the window that is about to open.
pub fn then(action: impl Action, cx: &mut App) {
  cx.global_mut::<MainWindow>().then = Some(Box::new(action));
}

fn pass_on(action: Box<dyn Action>, window: AnyWindowHandle, cx: &mut App) {
  cx.global_mut::<MainWindow>().is_passing_on = true;
  // The window takes it later as well, but before the end of this.
  let _ = window.update(cx, |_, window, cx| window.dispatch_action(action, cx));
  cx.defer(|cx| cx.global_mut::<MainWindow>().is_passing_on = false);
}

fn open(cx: &mut App) {
  let main = cx.global_mut::<MainWindow>();
  main.state = State::Opening;
  let live = main.live.clone();
  let state = ViewState::get(cx);
  let is_full_screen = !state.is_mini() && state.is_full_screen();
  let place = if state.is_mini() {
    mini_place(state.mini_window, cx)
  } else {
    window_place(state.window, cx)
  };
  cx.global_mut::<MainWindow>().normal = Normal::opened_at(place.bounds);
  let options = WindowOptions {
    display_id: place.display,
    ..crate::window_options(place.bounds)
  };
  let window = cx.open_window(options, move |window, cx| {
    window.on_window_should_close(cx, |window, cx| {
      close(window, cx);
      false
    });
    // Before full screen, which remembers this place.
    placement::insist(place.bounds.get_bounds(), window, cx);
    // With X11 GPUI asks to maximize the window before there is one.
    let is_maximized = matches!(place.bounds, WindowBounds::Maximized(_));
    if is_maximized && cx.compositor_name() == "X11" {
      window.zoom_window();
    }
    // Not with the bounds, which cannot say that it is maximized as well.
    if is_full_screen {
      window.toggle_fullscreen();
    }
    let shell = cx.new(|cx| Shell::new(live, window, cx));
    // The shell has a background of its own, which can be transparent.
    cx.new(|cx| Root::new(shell, window, cx).bg(gpui::transparent_black()))
  });
  cx.spawn(async move |cx| {
    let window = window.await;
    cx.update(|cx| {
      let main = cx.global_mut::<MainWindow>();
      match window {
        Ok(window) => {
          main.state = State::Open(window.into());
          main.may_stay_closed = true;
          cx.set_quit_mode(QuitMode::LastWindowClosed);
          let window = AnyWindowHandle::from(window);
          if let Some(action) = cx.global_mut::<MainWindow>().then.take() {
            pass_on(action, window, cx);
          }
          // One at a time. Each offers the next one itself when it closes.
          let _ = window.update(cx, |_, window, cx| {
            if !history_problem::offer(window, cx) {
              consent::offer(window, cx);
            }
          });
        }
        // Recording goes on, and the tray icon can try again.
        Err(error) if main.may_stay_closed => {
          main.state = State::Closed;
          tracing::error!("could not open the window again: {error:#}");
        }
        Err(error) => crate::end_without_window(&error, cx),
      }
    });
  })
  .detach();
}

#[derive(Debug, PartialEq, Eq)]
enum Closing {
  Quit,
  KeepRunning,
  Ask,
}

fn closing(is_forced: bool, is_reachable: bool, values: &Values) -> Closing {
  if is_forced {
    Closing::KeepRunning
  } else if !is_reachable {
    Closing::Quit
  } else if !values.close_to_tray_choice_made {
    Closing::Ask
  } else if values.close_to_tray {
    Closing::KeepRunning
  } else {
    Closing::Quit
  }
}

fn is_truthy(value: &str) -> bool {
  let value = value.trim();
  ["1", "true", "yes"]
    .iter()
    .any(|yes| value.eq_ignore_ascii_case(yes))
}

pub fn close(window: &mut Window, cx: &mut App) {
  let is_reachable = tray::is_reachable(cx);
  let closing = window.spawn(cx, async move |cx| {
    let is_reachable = is_reachable.await;
    let is_forced =
      std::env::var(CLOSE_TO_BACKGROUND).is_ok_and(|value| is_truthy(&value));
    let _ = cx.update(|window, cx| {
      match closing(is_forced, is_reachable, Settings::get(cx).values()) {
        Closing::Quit => end(window, cx),
        Closing::KeepRunning => keep_running(window, cx),
        Closing::Ask => ask(window, cx),
      }
    });
  });
  closing.detach();
}

/// Closing the last window ends the app. The window goes first, because writing
/// the last history can take a moment.
fn end(window: &mut Window, cx: &mut App) {
  #[cfg(windows)]
  tray::flyout::close(cx);
  leave(window, cx);
}

fn leave(window: &mut Window, cx: &mut App) {
  remember_placement(window, cx);
  window.remove_window();
}

pub fn set_mini(is_mini: bool, window: &mut Window, cx: &mut App) {
  reopen(window, cx, |state| state.set_mini(is_mini));
}

/// Changes between the mini monitor and the usual window. Each is a window of its
/// own, because GPUI can neither move a window nor, on Windows, make a maximized one
/// smaller.
pub fn reopen(window: &mut Window, cx: &mut App, change: impl FnOnce(&mut ViewState)) {
  cx.set_quit_mode(QuitMode::Explicit);
  leave(window, cx);
  ViewState::update(cx, change);
  // Without a window there may be no way back to the app.
  cx.global_mut::<MainWindow>().may_stay_closed = false;
  open(cx);
}

/// Works while a dialog is open, unlike an action of the shell.
pub fn toggle_full_screen(cx: &mut App) {
  if let State::Open(window) = cx.global::<MainWindow>().state {
    // The window is still busy with the key.
    cx.defer(move |cx| {
      let _ = window.update(cx, |_, window, _| window.toggle_fullscreen());
    });
  }
}

/// The window goes instead of being hidden, so nothing is read or drawn for it.
pub fn keep_running(window: &mut Window, cx: &mut App) {
  cx.set_quit_mode(QuitMode::Explicit);
  let main = cx.global_mut::<MainWindow>();
  main.state = State::Closed;
  let live = main.live.clone();
  live.update(cx, |live, cx| live.set_reads(None, cx));
  leave(window, cx);
}

pub fn quit(cx: &mut App) {
  if let Some(MainWindow {
    state: State::Open(window),
    ..
  }) = cx.try_global()
    && window.update(cx, |_, window, cx| end(window, cx)).is_ok()
  {
    return;
  }
  cx.quit();
}

/// Asked once, at the first close. Dismissing the question keeps the window open
/// and saves nothing.
fn ask(window: &mut Window, cx: &mut App) {
  // It can be closed from the taskbar while it is minimized.
  window.activate_window();
  history_problem::dismiss(window, cx);
  consent::dismiss(window, cx);
  update::dismiss(window, cx);
  insights::dismiss(window, cx);
  if window.has_active_dialog(cx) {
    return;
  }
  window.open_alert_dialog(cx, |dialog, _, cx| {
    dialog
      .title(t(cx, Text::KeepRunningTitle))
      .description(t(cx, Text::KeepRunningBody))
      .close_button(true)
      .on_ok(|_, window, cx| {
        choose(true, window, cx);
        true
      })
      .footer(
        DialogFooter::new()
          .child(
            Button::new("quit")
              .outline()
              .label(t(cx, Text::QuitApp))
              .on_click(|_, window, cx| choose(false, window, cx)),
          )
          .child(
            Button::new("keep-running")
              .primary()
              .label(t(cx, Text::KeepRunning))
              .on_click(|_, window, cx| choose(true, window, cx)),
          ),
      )
  });
}

/// Does what was chosen even when it cannot be saved. Then the next close asks
/// again.
fn choose(keeps_running: bool, window: &mut Window, cx: &mut App) {
  Settings::update(cx, |values| values.set_close_to_tray(keeps_running));
  if keeps_running {
    keep_running(window, cx);
  } else {
    end(window, cx);
  }
}

/// Whether the window is minimized and was maximized before, which GPUI does not
/// tell from a normal one.
#[cfg(windows)]
fn returns_maximized(window: &Window) -> bool {
  use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowPlacement, SW_SHOWMINIMIZED, WINDOWPLACEMENT, WPF_RESTORETOMAXIMIZED,
  };

  let Some(handle) = placement::handle(window) else {
    return false;
  };
  let mut placement = WINDOWPLACEMENT {
    length: size_of::<WINDOWPLACEMENT>() as u32,
    ..Default::default()
  };
  // SAFETY: only reads the state of a window of this app.
  let read = unsafe { GetWindowPlacement(handle, &mut placement) };
  read.is_ok()
    && placement.showCmd == SW_SHOWMINIMIZED.0 as u32
    && placement.flags.contains(WPF_RESTORETOMAXIMIZED)
}

#[cfg(not(windows))]
fn returns_maximized(_: &Window) -> bool {
  false
}

/// Ends this process and starts the app again with the window open.
pub fn restart(window: &Window, cx: &mut App) {
  remember_placement(window, cx);
  restart_without_window(cx);
}

/// [`restart`], also when the window was closed to the tray in the meantime.
pub fn restart_app(cx: &mut App) {
  if let Some(MainWindow {
    state: State::Open(window),
    ..
  }) = cx.try_global()
    && window
      .update(cx, |_, window, cx| restart(window, cx))
      .is_ok()
  {
    return;
  }
  restart_without_window(cx);
}

fn restart_without_window(cx: &mut App) {
  #[cfg_attr(not(windows), expect(unused_mut))]
  let mut arguments: Vec<String> = std::env::args_os()
    .skip(1)
    .map(|argument| argument.to_string_lossy().into_owned())
    .filter(|argument| argument != autostart::FLAG)
    .collect();
  #[cfg(windows)]
  let _ = elevation::take_parent(&mut arguments);
  if let Err(error) = start_again(arguments, cx) {
    tracing::error!(%error, "could not start again");
  }
}

/// Ends this process and starts the app with `arguments`.
pub fn start_again(arguments: Vec<String>, cx: &mut App) -> std::io::Result<()> {
  // GPUI restarts with `open` on macOS, which loses the arguments of an
  // executable outside of a bundle, and with them the folder to use. Not in a
  // test: its executable and arguments would run the same test without end.
  if cfg!(all(target_os = "macos", not(test))) && !arguments.is_empty() {
    let app = std::env::current_exe()?;
    std::process::Command::new(app).args(&arguments).spawn()?;
    cx.quit();
    return Ok(());
  }
  cx.set_restart_arguments(arguments.into_iter().map(Into::into).collect());
  cx.restart();
  Ok(())
}

/// What GPUI adds to the height of a window that it opens and leaves in the bounds
/// that it reports. On other systems both are the size of the content.
#[cfg(target_os = "macos")]
fn title_bar_height() -> Pixels {
  use objc2::MainThreadMarker;
  use objc2_app_kit::{NSWindow, NSWindowStyleMask};

  let Some(main_thread) = MainThreadMarker::new() else {
    return Pixels::ZERO;
  };
  // The style of GPUI's windows. The window itself has another one in full screen.
  let style = NSWindowStyleMask::Titled
    | NSWindowStyleMask::Closable
    | NSWindowStyleMask::Miniaturizable
    | NSWindowStyleMask::Resizable;
  let frame =
    NSWindow::frameRectForContentRect_styleMask(Default::default(), style, main_thread);
  px(frame.size.height as f32)
}

#[cfg(not(target_os = "macos"))]
fn title_bar_height() -> Pixels {
  Pixels::ZERO
}

fn placement(bounds: WindowBounds, title_bar: Pixels) -> Placement {
  let maximized = !matches!(bounds, WindowBounds::Windowed(_));
  let bounds = bounds.get_bounds();
  Placement {
    x: bounds.origin.x.as_f32(),
    y: bounds.origin.y.as_f32(),
    width: bounds.size.width.as_f32(),
    height: (bounds.size.height - title_bar).as_f32(),
    maximized,
    display: None,
  }
}

/// What a window looks like at one moment.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Shape {
  Normal(Placement),
  Maximized,
  FullScreen,
}

fn shape(window: &Window) -> Shape {
  if window.is_fullscreen() {
    Shape::FullScreen
  } else if window.is_maximized() {
    Shape::Maximized
  } else {
    Shape::Normal(placement(window.window_bounds(), title_bar_height()))
  }
}

/// What the window returns to from full screen and from being maximized. Only on
/// Windows does GPUI always tell the normal place, and nowhere whether the window was
/// maximized before full screen.
#[derive(Default)]
struct Normal {
  latest: Option<(Shape, Instant)>,
  placement: Option<Placement>,
  is_maximized: bool,
}

impl Normal {
  /// macOS changes the size in steps when it maximizes a window. A size that stays
  /// for less than this is one of them.
  const STEP: Duration = Duration::from_millis(300);

  fn opened_at(bounds: WindowBounds) -> Self {
    // The window opens with the size of its content.
    let placement = placement(bounds, Pixels::ZERO);
    Self {
      latest: None,
      placement: Some(placement),
      is_maximized: placement.maximized,
    }
  }

  fn follow(&mut self, shape: Shape, now: Instant) {
    if let Some((latest, since)) = self.latest.replace((shape, now))
      && now.duration_since(since) >= Self::STEP
    {
      match latest {
        Shape::Normal(placement) => {
          self.placement = Some(placement);
          self.is_maximized = false;
        }
        Shape::Maximized => self.is_maximized = true,
        Shape::FullScreen => {}
      }
    }
  }

  /// The place to open the window at again. `reported` is what GPUI says.
  fn place(&self, shape: Shape, reported: Placement) -> Placement {
    let mut place = match shape {
      Shape::Normal(placement) => placement,
      _ if cfg!(windows) => reported,
      _ => self.placement.unwrap_or(reported),
    };
    place.maximized = match shape {
      Shape::Normal(_) => false,
      Shape::Maximized => true,
      Shape::FullScreen => self.is_maximized,
    };
    place
  }
}

/// To be called when the window was moved or changed its size.
pub fn follow_placement(window: &Window, cx: &mut App) {
  placement::measure_frame(window);
  let shape = shape(window);
  cx.global_mut::<MainWindow>()
    .normal
    .follow(shape, Instant::now());
}

fn remember_placement(window: &Window, cx: &mut App) {
  placement::measure_frame(window);
  let reported = placement(window.window_bounds(), title_bar_height());
  let normal = &cx.global::<MainWindow>().normal;
  let mut placement = normal.place(shape(window), reported);
  placement.maximized |= returns_maximized(window);
  placement.display = window.display(cx).and_then(|display| display.uuid().ok());
  let is_full_screen = window.is_fullscreen();
  ViewState::update(cx, |state| {
    if state.is_mini() {
      state.mini_window = Some(placement);
    } else {
      state.window = Some(placement);
      state.set_full_screen(is_full_screen);
    }
  });
}

/// In the lower right corner until the user moves it.
fn mini_place(saved: Option<Placement>, cx: &App) -> Place {
  if let Some(saved) = saved {
    return placement::place(saved, cx);
  }
  let size = size(px(420.), px(220.));
  let mut bounds = Bounds::centered(None, size, cx);
  if let Some(display) = cx.primary_display() {
    let corner = display.visible_bounds().bottom_right();
    bounds.origin = corner - point(size.width + px(24.), size.height + px(24.));
  }
  Place {
    bounds: WindowBounds::Windowed(bounds),
    display: None,
  }
}

fn window_place(saved: Option<Placement>, cx: &App) -> Place {
  if let Some(saved) = saved {
    return placement::place(saved, cx);
  }
  let size = size(px(1_320.), px(900.));
  let bounds = cx.primary_display().map_or_else(
    || Bounds::centered(None, size, cx),
    |display| placement::centered(size, display.visible_bounds()),
  );
  Place {
    bounds: WindowBounds::Windowed(bounds),
    display: None,
  }
}

#[cfg(test)]
mod tests {
  use gpui::TestAppContext;

  use super::*;
  use crate::views::tests::{Interface, launch};

  #[test]
  fn the_first_close_asks_and_later_ones_do_what_was_chosen() {
    let mut values = Values::default();
    assert_eq!(closing(false, true, &values), Closing::Ask);
    values.set_close_to_tray(true);
    assert_eq!(closing(false, true, &values), Closing::KeepRunning);
    values.set_close_to_tray(false);
    assert_eq!(closing(false, true, &values), Closing::Quit);
  }

  /// Otherwise the app would run on with no way to reach it.
  #[test]
  fn without_a_visible_tray_icon_closing_ends_the_app() {
    let mut values = Values::default();
    assert_eq!(closing(false, false, &values), Closing::Quit);
    values.set_close_to_tray(true);
    assert_eq!(closing(false, false, &values), Closing::Quit);
    assert_eq!(closing(true, false, &values), Closing::KeepRunning);
  }

  #[test]
  fn the_override_takes_the_same_values_as_in_1_x() {
    assert!([" 1 ", "TRUE", "yes"].into_iter().all(is_truthy));
    assert!(!["", "0", "false", "on"].into_iter().any(is_truthy));
  }

  /// Otherwise the window would be higher each time it opens.
  #[test]
  fn the_title_bar_is_not_part_of_the_saved_height() {
    let frame = Bounds::new(point(px(10.), px(20.)), size(px(1_320.), px(932.)));
    let expected = |maximized| Placement {
      x: 10.,
      y: 20.,
      width: 1_320.,
      height: 900.,
      maximized,
      display: None,
    };
    let saved = |bounds| placement(bounds, px(32.));
    assert_eq!(saved(WindowBounds::Windowed(frame)), expected(false));
    assert_eq!(saved(WindowBounds::Maximized(frame)), expected(true));
    assert_eq!(saved(WindowBounds::Fullscreen(frame)), expected(true));
  }

  fn at(width: f32, maximized: bool) -> Placement {
    Placement {
      x: 10.,
      y: 20.,
      width,
      height: 900.,
      maximized,
      display: None,
    }
  }

  fn opened(width: f32) -> Normal {
    let bounds = Bounds::new(point(px(10.), px(20.)), size(px(width), px(900.)));
    Normal::opened_at(WindowBounds::Windowed(bounds))
  }

  #[test]
  fn a_maximized_window_keeps_the_place_it_had_before() {
    let start = Instant::now();
    let after = |millis| start + Duration::from_millis(millis);
    let normal_at = |width| Shape::Normal(at(width, false));
    let mut normal = opened(1_320.);
    assert_eq!(normal.placement, Some(at(1_320., false)));

    // The steps on the way to the size of the screen do not count.
    normal.follow(normal_at(1_000.), after(0));
    normal.follow(normal_at(1_400.), after(300));
    normal.follow(normal_at(1_700.), after(599));
    normal.follow(Shape::Maximized, after(610));
    assert_eq!(normal.placement, Some(at(1_000., false)));

    // Nor do those on the way back, but the size that it stays at does.
    normal.follow(normal_at(1_500.), after(5_000));
    normal.follow(normal_at(1_100.), after(5_020));
    normal.follow(Shape::Maximized, after(9_000));
    assert_eq!(normal.placement, Some(at(1_100., false)));
  }

  /// GPUI can report the size of the screen for both.
  #[test]
  fn full_screen_keeps_the_place_and_whether_the_window_was_maximized() {
    let start = Instant::now();
    let mut now = start;
    let mut follow = |normal: &mut Normal, shape| {
      now += Duration::from_secs(1);
      normal.follow(shape, now);
    };
    let screen = at(1_920., true);
    // Windows names the normal place itself.
    let width = if cfg!(windows) { 1_920. } else { 1_320. };

    let mut normal = opened(1_320.);
    follow(&mut normal, Shape::Normal(at(1_320., false)));
    follow(&mut normal, Shape::FullScreen);
    let place = normal.place(Shape::FullScreen, screen);
    assert_eq!(place, at(width, false));

    follow(&mut normal, Shape::Maximized);
    assert_eq!(normal.place(Shape::Maximized, screen), at(width, true));
    follow(&mut normal, Shape::FullScreen);
    assert_eq!(normal.place(Shape::FullScreen, screen), at(width, true));

    let shape = Shape::Normal(at(1_000., false));
    assert_eq!(normal.place(shape, screen), at(1_000., false));
  }

  /// The system started the app, and there is no icon to open the window from.
  #[gpui::test]
  fn a_window_that_no_icon_can_open_opens_by_itself(cx: &mut TestAppContext) {
    let _runtime = launch(Settings::in_memory(), None, true, cx);
    let wait = |steps: u32| {
      for _ in 0..steps {
        cx.executor().advance_clock(Duration::from_millis(500));
        cx.run_until_parked();
      }
      cx.windows().len()
    };
    assert_eq!(wait(19), 0);
    assert_eq!(wait(1), 1);
  }

  #[gpui::test]
  fn a_dismissed_question_keeps_the_window_and_saves_nothing(cx: &mut TestAppContext) {
    let mut app = Interface::open(cx);
    app.window.update(ask);
    app.get("Button", "Quit app");
    app.press("escape");
    assert!(app.is_open());
    assert!(!app.settings(|s| s.values().close_to_tray_choice_made));
  }

  #[gpui::test]
  fn the_answer_to_closing_is_kept(cx: &mut TestAppContext) {
    let mut app = Interface::open(cx);
    app.window.update(ask);
    app.activate("Button", "Quit app");
    assert!(!app.is_open());
    let values = TestAppContext::update(&app.window, |cx| {
      let values = Settings::get(cx).values();
      (values.close_to_tray_choice_made, values.close_to_tray)
    });
    assert_eq!(values, (true, false));
  }

  /// Both questions at once would leave the window without a way to close it.
  #[gpui::test]
  fn closing_answers_the_question_about_sharing(cx: &mut TestAppContext) {
    let mut app = Interface::open(cx);
    app.window.update(consent::ask);
    app.settle();
    app.window.update(ask);
    app.settle();
    assert_eq!(app.find("Button", "Share"), None);
    app.activate("Button", "Quit app");
    assert!(!app.is_open());
  }

  #[gpui::test]
  fn an_export_goes_on_in_the_next_window(cx: &mut TestAppContext) {
    let mut app = Interface::open(cx);
    app.press("secondary-3");
    app.activate("Button", "Save as CSV");
    app.activate("Button", "Fans…");
    app.window.update(ask);
    app.activate("Button", "Continue in background");
    assert!(!app.is_open());
    TestAppContext::update(&app.window, show);
    app.settle();
    let mut app = app.reopened();
    app.press("secondary-3");
    app.activate("Button", "Save as CSV");
    assert!(!app.get("Button", "Fans…").is_enabled());

    app
      .window
      .simulate_new_path_selection(|_| Some("chosen.csv".into()));
    app.settle();
    assert!(app.get("Button", "Fans…").is_enabled());
    app.get("Status", "Saved: chosen.csv");
  }

  #[gpui::test]
  fn a_backup_goes_on_in_the_next_window(cx: &mut TestAppContext) {
    let mut app = Interface::open(cx);
    app.press("secondary-,");
    app.activate("Button", "Back Up Now…");
    app.window.update(ask);
    app.activate("Button", "Continue in background");
    assert!(!app.is_open());
    TestAppContext::update(&app.window, show);
    app.settle();
    let mut app = app.reopened();
    app.press("secondary-,");
    assert!(!app.get("Button", "Back Up Now…").is_enabled());
    assert!(!app.get("Button", "Restore…").is_enabled());

    app
      .window
      .simulate_new_path_selection(|_| Some("chosen.hvbackup".into()));
    app.settle();
    app.get("Status", "Saved: chosen.hvbackup");
    assert!(app.get("Button", "Restore…").is_enabled());
  }

  #[gpui::test]
  fn the_answer_is_saved_and_the_window_opens_again(cx: &mut TestAppContext) {
    let mut app = Interface::open(cx);
    app.activate("ColumnHeader", "Memory");
    app.window.update(ask);
    app.activate("Button", "Continue in background");
    assert!(!app.is_open());
    TestAppContext::update(&app.window, |cx| {
      let values = Settings::get(cx).values();
      assert!(values.close_to_tray && values.close_to_tray_choice_made);
      show(cx);
    });
    app.settle();
    let mut app = app.reopened();
    assert_eq!(
      app.get("ColumnHeader", "Memory").description(),
      "Sorted, highest first"
    );
  }
}
