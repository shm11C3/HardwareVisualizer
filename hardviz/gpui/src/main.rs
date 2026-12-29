//! The HardwareVisualizer interface on GPUI, running Core in the same process
//! instead of behind Tauri IPC. See `README.md`.

// A console window would open beside the app in a release build.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#![cfg_attr(not(test), deny(unused_crate_dependencies))]
#![cfg_attr(not(test), warn(clippy::disallowed_methods, clippy::string_slice))]

mod backend;
mod document;
mod format;
mod history;
mod i18n;
mod instance;
mod live;
mod plural;
mod settings;
mod theme;
mod ui;
mod view_state;
mod views;

use std::{
  fs::{File, TryLockError},
  path::{Path, PathBuf},
  sync::{Arc, OnceLock},
  time::{Duration, Instant},
};

use gpui::{
  App, Application, Bounds, Context, Entity, Pixels, QuitMode, Render, TitlebarOptions,
  Window, WindowBounds, WindowOptions, point, prelude::*, px, size,
};
use gpui_component::Root;
use hardviz_core::models::MetricsSnapshot;
use tokio::{
  runtime::Handle,
  sync::{broadcast::Receiver, mpsc::UnboundedReceiver},
};
use tracing_subscriber::EnvFilter;

use crate::{
  backend::{Backend, SharedBackend},
  i18n::{Language, Text},
  instance::Launch,
  live::Live,
  settings::Settings,
  ui::icon::Assets,
  view_state::{Placement, ViewState},
  views::{
    notice::{Notice, Unconverted},
    shell::{self, Shell},
  },
};

/// Folder name under the user's data directory. Never the shipped app's.
const IDENTIFIER: &str = "HardwareVisualizerGpuiPoc";

/// Why no window could be opened. Read after the event loop has ended.
static WINDOW_PROBLEM: OnceLock<String> = OnceLock::new();

/// Longer than a normal shutdown takes.
const LOCK_WAIT: Duration = Duration::from_secs(8);

struct Options {
  demo: bool,
  data_directory: Option<PathBuf>,
}

fn parse(arguments: impl Iterator<Item = String>) -> Result<Options, String> {
  let mut options = Options {
    demo: false,
    data_directory: None,
  };
  let mut arguments = arguments;
  while let Some(argument) = arguments.next() {
    match argument.as_str() {
      "--demo" => options.demo = true,
      "--data-dir" => {
        let path = arguments.next().ok_or("--data-dir needs a path")?;
        options.data_directory = Some(path.into());
      }
      other => return Err(format!("unknown argument: {other}")),
    }
  }
  Ok(options)
}

/// The MSI of the shipped app runs these modes as LocalSystem and waits for them.
/// A window would open where nobody can see or close it.
fn is_installer_call(argument: &str) -> bool {
  argument.starts_with("--external-component-")
}

fn default_data_directory() -> Option<PathBuf> {
  let from = |name| std::env::var_os(name).map(PathBuf::from);
  let base = if cfg!(windows) {
    from("APPDATA")
  } else if cfg!(target_os = "macos") {
    from("HOME").map(|home| home.join("Library/Application Support"))
  } else {
    from("HOME").map(|home| home.join(".config"))
  };
  Some(base?.join(IDENTIFIER))
}

/// Everything that has to outlive the window.
struct Started {
  backend: Arc<Backend>,
  settings: Settings,
  /// `None` in demo mode, which saves nothing.
  view_state_file: Option<PathBuf>,
  receiver: Receiver<Arc<MetricsSnapshot>>,
  /// Held until the database is closed.
  _lock: Option<File>,
}

enum Start {
  Ready(Started),
  /// Another instance is running and shows its window instead.
  HandedOver,
  /// The history is still SQLite, and nothing was written. The settings are only
  /// for how the notice looks.
  Unconverted(Settings),
}

/// `shown_again` asks to show the window, because the app was started again. It
/// is set even when the rest fails: from the claim on, a second launch leaves
/// everything to this process, whichever window it opens.
fn start(
  options: Options,
  runtime: &Handle,
  shown_again: &mut Option<UnboundedReceiver<()>>,
) -> Result<Start, String> {
  if options.demo {
    let (backend, receiver) = Backend::demo(runtime.clone());
    return Ok(Start::Ready(Started {
      backend: Arc::new(backend),
      settings: Settings::in_memory(),
      view_state_file: None,
      receiver,
      _lock: None,
    }));
  }
  // A folder given by hand is somebody's copy, which has nothing to do with the
  // instance that owns the usual one.
  if options.data_directory.is_none() {
    match instance::claim(IDENTIFIER)? {
      Launch::First(launches) => *shown_again = Some(launches),
      Launch::HandedOver => return Ok(Start::HandedOver),
    }
  }
  let directory = options
    .data_directory
    .or_else(default_data_directory)
    .ok_or("no user data directory; pass --data-dir")?;
  let settings_file = directory.join("settings.json");
  // Before the first write: the version that converts has to find the folder as
  // it was left.
  if backend::is_unconverted(&directory) {
    return Ok(Start::Unconverted(Settings::load(settings_file)));
  }
  std::fs::create_dir_all(&directory).map_err(|e| e.to_string())?;
  let lock = lock(&directory, LOCK_WAIT)?;
  let mut settings = Settings::load(settings_file);
  let (backend, receiver) = Backend::machine(runtime.clone(), &directory, &mut settings);
  Ok(Start::Ready(Started {
    backend: Arc::new(backend),
    settings,
    view_state_file: Some(directory.join("store.json")),
    receiver,
    _lock: Some(lock),
  }))
}

/// Settings and history have one owner. An instance that was just closed may
/// still be writing, so wait for it before giving up.
fn lock(directory: &Path, wait: Duration) -> Result<File, String> {
  let file = File::create(directory.join("instance.lock")).map_err(|e| e.to_string())?;
  let started = Instant::now();
  loop {
    match file.try_lock() {
      Ok(()) => return Ok(file),
      Err(TryLockError::WouldBlock) if started.elapsed() < wait => {
        std::thread::sleep(Duration::from_millis(100));
      }
      Err(TryLockError::WouldBlock) => {
        let text = Text::AlreadyRunning.in_language(Language::from_os());
        return Err(text.to_owned());
      }
      Err(TryLockError::Error(error)) => return Err(error.to_string()),
    }
  }
}

/// The saved placement, unless its display is no longer connected.
fn window_bounds(saved: Option<Placement>, cx: &App) -> WindowBounds {
  if let Some(saved) = saved {
    let bounds = Bounds::new(
      point(px(saved.x), px(saved.y)),
      size(px(saved.width), px(saved.height)),
    );
    if cx.displays().iter().any(|d| d.bounds().intersects(&bounds)) {
      return if saved.maximized {
        WindowBounds::Maximized(bounds)
      } else {
        WindowBounds::Windowed(bounds)
      };
    }
  }
  // GPUI adds the title bar and borders on top of this size.
  let mut size = size(px(1_320.), px(900.));
  if let Some(display) = cx.primary_display() {
    let room = display.visible_bounds().size;
    size.width = size.width.min(room.width - px(16.));
    size.height = size.height.min(room.height - px(40.));
  }
  WindowBounds::Windowed(Bounds::centered(None, size, cx))
}

fn window_options(bounds: WindowBounds) -> WindowOptions {
  WindowOptions {
    window_bounds: Some(bounds),
    window_min_size: Some(size(px(340.), px(170.))),
    titlebar: Some(TitlebarOptions {
      title: Some("HardwareVisualizer (GPUI PoC)".into()),
      ..Default::default()
    }),
    ..Default::default()
  }
}

fn main() -> Result<(), String> {
  let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| "warn".into());
  tracing_subscriber::fmt().with_env_filter(filter).init();
  if std::env::args()
    .skip(1)
    .any(|argument| is_installer_call(&argument))
  {
    return Err("setting up external components is not part of this version".to_owned());
  }
  if !has_display() {
    return Err("no display: neither WAYLAND_DISPLAY nor DISPLAY is set".to_owned());
  }

  let runtime = tokio::runtime::Builder::new_multi_thread()
    .worker_threads(2)
    .enable_all()
    .thread_name("hardviz-core")
    .build()
    .map_err(|e| e.to_string())?;

  // A release build on Windows has no console, so mistakes in the arguments are
  // shown in the window as well.
  let mut shown_again = None;
  let started = parse(std::env::args().skip(1))
    .and_then(|options| start(options, runtime.handle(), &mut shown_again));
  match started {
    Ok(Start::Ready(started)) => run(started, shown_again),
    Ok(Start::HandedOver) => {}
    Ok(Start::Unconverted(settings)) => {
      tracing::warn!("the history is still SQLite");
      show_notice(settings, shown_again, px(420.), |_| Unconverted);
    }
    Err(problem) => {
      tracing::error!(%problem, "could not start");
      show_notice(Settings::in_memory(), shown_again, px(200.), |_| {
        Notice(problem)
      });
    }
  }
  runtime.shutdown_background();
  WINDOW_PROBLEM.get().cloned().map_or(Ok(()), Err)
}

fn run(started: Started, shown_again: Option<UnboundedReceiver<()>>) {
  let Started {
    backend,
    settings,
    view_state_file,
    receiver,
    _lock,
  } = started;
  let shared = SharedBackend(Arc::clone(&backend));
  let at_quit = Arc::clone(&backend);
  application().run(move |cx| {
    // Signing out ends the process without returning from `run`. The work is
    // done in the handler itself, because the future it returns gets 200 ms.
    cx.on_app_quit(move |_| {
      at_quit.shutdown();
      async {}
    })
    .detach();
    prepare(settings, cx);
    ViewState::load(view_state_file, cx);
    cx.set_global(shared);
    shell::bind_keys(cx);

    let live = cx.new(|cx| Live::new(receiver, cx));
    let bounds = window_bounds(ViewState::get(cx).window, cx);
    open(
      window_options(bounds),
      shown_again,
      cx,
      move |window, cx| {
        let shell = cx.new(|cx| Shell::new(live, window, cx));
        cx.new(|cx| Root::new(shell, window, cx))
      },
    );
  });
  // Does nothing when the quit handler already ran.
  backend.shutdown();
}

/// A small window in place of the app.
fn show_notice<V: Render>(
  settings: Settings,
  shown_again: Option<UnboundedReceiver<()>>,
  height: Pixels,
  view: impl FnOnce(&mut Context<V>) -> V + 'static,
) {
  application().run(move |cx| {
    prepare(settings, cx);
    let size = size(px(560.), height);
    let bounds = Bounds::centered(None, size, cx);
    // The text and the button do not fit in less.
    let options = WindowOptions {
      window_min_size: Some(size),
      ..window_options(WindowBounds::Windowed(bounds))
    };
    open(options, shown_again, cx, move |window, cx| {
      let notice = cx.new(view);
      cx.new(|cx| Root::new(notice, window, cx))
    });
  });
}

/// Opens the only window. Without it the app would keep running with nothing to
/// see or close, so a failure ends it.
fn open(
  options: WindowOptions,
  shown_again: Option<UnboundedReceiver<()>>,
  cx: &mut App,
  root: impl FnOnce(&mut Window, &mut App) -> Entity<Root> + 'static,
) {
  let window = cx.open_window(options, root);
  cx.spawn(async move |cx| {
    let window = match window.await {
      Ok(window) => window,
      Err(error) => {
        let _ = WINDOW_PROBLEM.set(format!("could not open a window: {error:#}"));
        cx.update(|cx| cx.quit());
        return;
      }
    };
    let Some(mut shown_again) = shown_again else {
      return;
    };
    while shown_again.recv().await.is_some() {
      let _ = window.update(cx, |_, window, cx| {
        cx.activate(true);
        window.activate_window();
      });
    }
  })
  .detach();
  cx.activate(true);
}

/// Without a display GPUI runs on, with windows that nobody can see.
fn has_display() -> bool {
  let named = |name| std::env::var_os(name).is_some_and(|value| !value.is_empty());
  !cfg!(target_os = "linux")
    || ["WAYLAND_DISPLAY", "WAYLAND_SOCKET", "DISPLAY"]
      .into_iter()
      .any(named)
}

fn application() -> Application {
  gpui_platform::application()
    .with_assets(Assets)
    // By default macOS keeps an app without windows running, and nothing here
    // could open one again.
    .with_quit_mode(QuitMode::LastWindowClosed)
}

/// Whether the user turned animations off for the whole system. GPUI leaves this
/// to the app.
#[cfg(windows)]
fn system_reduces_motion() -> bool {
  use windows::{
    Win32::UI::WindowsAndMessaging::{
      SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
      SystemParametersInfoW,
    },
    core::BOOL,
  };

  let mut animates = BOOL(1);
  // SAFETY: this action writes one BOOL to the pointer, which is valid for it.
  let read = unsafe {
    SystemParametersInfoW(
      SPI_GETCLIENTAREAANIMATION,
      0,
      Some((&raw mut animates).cast()),
      SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
    )
  };
  read.is_ok() && !animates.as_bool()
}

/// Not read on macOS and Linux yet.
#[cfg(not(windows))]
fn system_reduces_motion() -> bool {
  false
}

fn prepare(settings: Settings, cx: &mut App) {
  gpui_component::init(cx);
  gpui_component::set_locale(settings.language().code());
  cx.set_global(settings);
  cx.set_reduce_motion(system_reduces_motion());
  theme::apply(cx);
}

#[cfg(test)]
mod tests {
  use super::*;

  fn arguments(list: &[&str]) -> Result<Options, String> {
    parse(list.iter().map(|argument| (*argument).to_owned()))
  }

  #[test]
  fn installer_calls_are_recognized() {
    assert!(is_installer_call("--external-component-refresh"));
    assert!(!is_installer_call("--demo"));
  }

  #[test]
  fn arguments_are_read_and_mistakes_are_reported() {
    let options = arguments(&["--demo", "--data-dir", "somewhere"]).unwrap();
    assert!(options.demo);
    assert_eq!(options.data_directory, Some("somewhere".into()));
    assert!(arguments(&["--data-dir"]).is_err());
    assert!(arguments(&["--dmo"]).is_err());
  }

  #[test]
  fn the_data_directory_is_not_the_shipped_app_s() {
    let directory = default_data_directory().unwrap();
    assert_eq!(directory.file_name().unwrap(), IDENTIFIER);
    assert_ne!(IDENTIFIER, "HardwareVisualizer");
    assert_ne!(IDENTIFIER, "HardwareVisualizerDev");
  }

  #[test]
  fn a_folder_has_one_owner_at_a_time() {
    let directory =
      std::env::temp_dir().join(format!("hardviz-gpui-lock-{}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();
    let first = lock(&directory, Duration::ZERO).unwrap();
    assert!(lock(&directory, Duration::ZERO).is_err());
    drop(first);
    assert!(lock(&directory, Duration::ZERO).is_ok());
  }
}
