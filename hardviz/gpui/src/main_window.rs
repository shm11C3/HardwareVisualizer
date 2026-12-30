//! The main window, which comes and goes while the app keeps recording.

use std::time::{Duration, Instant};

use gpui::{
  AnyWindowHandle, App, Bounds, Entity, Global, Pixels, QuitMode, Window, WindowBounds,
  WindowOptions, point, prelude::*, px, size,
};
use gpui_component::{
  Root, WindowExt,
  button::{Button, ButtonVariants},
  dialog::DialogFooter,
};
use tokio::sync::mpsc::UnboundedReceiver;

#[cfg(windows)]
use crate::elevation;
use crate::{
  autostart, consent,
  i18n::{Text, t},
  live::Live,
  placement::{self, Place},
  settings::{Settings, Values},
  tray::{self, Request},
  view_state::{Placement, ViewState},
  views::shell::Shell,
};

/// Closes to the tray without asking and whatever is saved, for measuring the
/// app in the background. 1.x has it as well.
const CLOSE_TO_BACKGROUND: &str = "HARDVIZ_CLOSE_TO_BACKGROUND";

struct MainWindow {
  live: Entity<Live>,
  state: State,
  /// Whether the app goes on when the window cannot be opened.
  may_stay_closed: bool,
  normal: NormalPlacement,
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
    normal: NormalPlacement::default(),
  });
  if by_system {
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

fn open(cx: &mut App) {
  let main = cx.global_mut::<MainWindow>();
  main.state = State::Opening;
  let live = main.live.clone();
  let state = ViewState::get(cx);
  let place = if state.is_mini() {
    mini_place(state.mini_window, cx)
  } else {
    window_place(state.window, cx)
  };
  cx.global_mut::<MainWindow>().normal = NormalPlacement::opened_at(place.bounds);
  let options = WindowOptions {
    display_id: place.display,
    ..crate::window_options(place.bounds)
  };
  let window = cx.open_window(options, move |window, cx| {
    window.on_window_should_close(cx, |window, cx| {
      close(window, cx);
      false
    });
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
          let _ = window.update(cx, |_, window, cx| consent::offer(window, cx));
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

fn close(window: &mut Window, cx: &mut App) {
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

/// The window goes instead of being hidden, so nothing is read or drawn for it.
pub fn keep_running(window: &mut Window, cx: &mut App) {
  cx.set_quit_mode(QuitMode::Explicit);
  let main = cx.global_mut::<MainWindow>();
  main.state = State::Closed;
  let live = main.live.clone();
  live.update(cx, |live, cx| live.set_reads(None, cx));
  leave(window, cx);
}

fn quit(cx: &mut App) {
  if let State::Open(window) = cx.global::<MainWindow>().state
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
  consent::dismiss(window, cx);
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
  use raw_window_handle::{HasWindowHandle, RawWindowHandle};
  use windows::Win32::{
    Foundation::HWND,
    UI::WindowsAndMessaging::{
      GetWindowPlacement, SW_SHOWMINIMIZED, WINDOWPLACEMENT, WPF_RESTORETOMAXIMIZED,
    },
  };

  let handle = HasWindowHandle::window_handle(window).map(|handle| handle.as_raw());
  let Ok(RawWindowHandle::Win32(handle)) = handle else {
    return false;
  };
  let mut placement = WINDOWPLACEMENT {
    length: size_of::<WINDOWPLACEMENT>() as u32,
    ..Default::default()
  };
  // SAFETY: only reads the state of a window of this app.
  let read = unsafe { GetWindowPlacement(HWND(handle.hwnd.get() as _), &mut placement) };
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
  // executable outside of a bundle, and with them the folder to use.
  if cfg!(target_os = "macos") && !arguments.is_empty() {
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

/// Where the window was before it was maximized. GPUI does not tell this on macOS,
/// where it reports a maximized window as a normal one with the size of the screen.
#[derive(Default)]
struct NormalPlacement {
  latest: Option<(Placement, Instant)>,
  settled: Option<Placement>,
}

impl NormalPlacement {
  /// macOS changes the size in steps when it maximizes a window. A size that stays
  /// for less than this is one of them.
  const STEP: Duration = Duration::from_millis(300);

  fn opened_at(bounds: WindowBounds) -> Self {
    Self {
      latest: None,
      // The window opens with the size of its content.
      settled: Some(placement(bounds, Pixels::ZERO)),
    }
  }

  /// Takes the new place of the window, or `None` when it is maximized or in full
  /// screen.
  fn follow(&mut self, placement: Option<Placement>, now: Instant) {
    if let Some((latest, since)) = self.latest.take()
      && now.duration_since(since) >= Self::STEP
    {
      self.settled = Some(latest);
    }
    self.latest = placement.map(|placement| (placement, now));
  }
}

/// Whether GPUI may report the size of the screen as that of the normal window.
fn hides_normal_placement(
  bounds: WindowBounds,
  is_maximized: bool,
  is_macos: bool,
) -> bool {
  match bounds {
    WindowBounds::Windowed(_) => is_maximized,
    WindowBounds::Maximized(_) => false,
    // These are the bounds before full screen, when the window may have been maximized.
    WindowBounds::Fullscreen(_) => is_macos,
  }
}

fn hides_normal_placement_of(window: &Window) -> bool {
  hides_normal_placement(
    window.window_bounds(),
    window.is_maximized(),
    cfg!(target_os = "macos"),
  )
}

/// To be called when the window was moved or changed its size.
pub fn follow_placement(window: &Window, cx: &mut App) {
  let placement = (!hides_normal_placement_of(window))
    .then(|| placement(window.window_bounds(), title_bar_height()));
  cx.global_mut::<MainWindow>()
    .normal
    .follow(placement, Instant::now());
}

fn remember_placement(window: &Window, cx: &mut App) {
  let mut placement = placement(window.window_bounds(), title_bar_height());
  if hides_normal_placement_of(window) {
    let normal = cx.global::<MainWindow>().normal.settled;
    placement = normal.unwrap_or(placement);
    placement.maximized = true;
  }
  placement.maximized |= returns_maximized(window);
  placement.display = window.display(cx).and_then(|display| display.uuid().ok());
  ViewState::update(cx, |state| {
    if state.is_mini() {
      state.mini_window = Some(placement);
    } else {
      state.window = Some(placement);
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

  #[test]
  fn a_maximized_window_keeps_the_place_it_had_before() {
    let at = |width| Placement {
      x: 10.,
      y: 20.,
      width,
      height: 900.,
      maximized: false,
      display: None,
    };
    let start = Instant::now();
    let after = |millis| start + Duration::from_millis(millis);
    let mut normal = NormalPlacement::opened_at(WindowBounds::Windowed(Bounds::new(
      point(px(10.), px(20.)),
      size(px(1_320.), px(900.)),
    )));
    assert_eq!(normal.settled, Some(at(1_320.)));

    // The steps on the way to the size of the screen do not count.
    normal.follow(Some(at(1_000.)), after(0));
    normal.follow(Some(at(1_400.)), after(300));
    normal.follow(Some(at(1_700.)), after(599));
    normal.follow(None, after(610));
    assert_eq!(normal.settled, Some(at(1_000.)));

    // Nor do those on the way back, but the size that it stays at does.
    normal.follow(Some(at(1_500.)), after(5_000));
    normal.follow(Some(at(1_100.)), after(5_020));
    normal.follow(None, after(9_000));
    assert_eq!(normal.settled, Some(at(1_100.)));
  }

  /// Full screen reports the bounds from just before, here those of the screen.
  #[test]
  fn full_screen_from_a_maximized_window_keeps_the_place_before_both() {
    let bounds = |width| Bounds::new(point(px(0.), px(0.)), size(px(width), px(900.)));
    let start = Instant::now();
    let mut normal = NormalPlacement::opened_at(WindowBounds::Windowed(bounds(1_320.)));
    let before = normal.settled;

    let screen = bounds(1_920.);
    for (seconds, reported, is_maximized) in [
      (1, WindowBounds::Windowed(screen), true),
      (2, WindowBounds::Fullscreen(screen), false),
      (3, WindowBounds::Windowed(screen), true),
      (4, WindowBounds::Windowed(screen), true),
    ] {
      let is_hidden = hides_normal_placement(reported, is_maximized, true);
      let placement = (!is_hidden).then(|| placement(reported, Pixels::ZERO));
      normal.follow(placement, start + Duration::from_secs(seconds));
    }
    assert_eq!(normal.settled, before);

    // Windows and Linux name the normal bounds themselves.
    let reported = WindowBounds::Fullscreen(bounds(1_320.));
    assert!(!hides_normal_placement(reported, false, false));
    let reported = WindowBounds::Maximized(bounds(1_320.));
    assert!(!hides_normal_placement(reported, true, false));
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
