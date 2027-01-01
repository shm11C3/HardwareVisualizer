//! The HardwareVisualizer interface on GPUI, running Core in the same process
//! instead of behind Tauri IPC. See `README.md`.

// A console window would open beside the app in a release build.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#![cfg_attr(not(test), deny(unused_crate_dependencies))]
#![cfg_attr(not(test), warn(clippy::disallowed_methods, clippy::string_slice))]

mod appearance;
mod backend;
mod clock;
mod insights;
mod monitoring;
mod notices;
mod saved;
mod startup;
mod text;
mod tray;
mod ui;
mod update;
mod views;
mod window;

use std::{
  fs::{File, TryLockError},
  path::{Path, PathBuf},
  sync::{Arc, OnceLock},
  time::{Duration, Instant},
};

use gpui::{
  App, Application, Bounds, Context, Pixels, QuitMode, Render, TitlebarOptions,
  WindowBounds, WindowOptions, prelude::*, px, size,
};
use gpui_component::Root;
use hardviz_core::models::MetricsSnapshot;
use tokio::{
  runtime::Handle,
  sync::{broadcast::Receiver, mpsc::UnboundedReceiver},
  task::JoinHandle,
};

#[cfg(windows)]
use crate::startup::{elevation, former_setup, installer};
use crate::{
  appearance::{motion, pictures, theme},
  backend::{Backend, SharedBackend},
  monitoring::live::Live,
  notices::history_problem,
  saved::{
    backup,
    folders::{Folders, IDENTIFIER},
    settings::Settings,
    view_state::ViewState,
  },
  startup::{
    autostart, crash,
    instance::{self, Launch},
    logging, mcp,
  },
  text::i18n::Text,
  ui::icon::Assets,
  views::{
    notice::{Problem, Unconverted},
    shell,
  },
  window::{app_menu, main_window, placement},
};

/// Why no window could be opened. Read after the event loop has ended.
static WINDOW_PROBLEM: OnceLock<String> = OnceLock::new();

/// Longer than a normal shutdown takes.
const LOCK_WAIT: Duration = Duration::from_secs(8);

struct Options {
  demo: bool,
  data_directory: Option<PathBuf>,
}

impl Options {
  fn folders(&self) -> Option<Folders> {
    match &self.data_directory {
      Some(directory) => Some(Folders::at(directory.clone())),
      None => Folders::of_this_user(),
    }
  }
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
        // Where `main` replaced something, this would be another folder.
        if path.contains(char::REPLACEMENT_CHARACTER) {
          return Err("--data-dir needs a path in Unicode".to_owned());
        }
        options.data_directory = Some(path.into());
      }
      // A misspelled `--data-dir` must not open the history of this user.
      other if other.starts_with('-') => {
        return Err(format!("unknown argument: {other}"));
      }
      // Something that starts the app can add its own, such as the name of a file.
      _ => {}
    }
  }
  Ok(options)
}

/// Everything that has to outlive the window.
struct Started {
  backend: Arc<Backend>,
  settings: Settings,
  /// `None` in demo mode, which saves nothing.
  view_state_file: Option<PathBuf>,
  /// The same.
  data_folder: Option<PathBuf>,
  receiver: Receiver<Arc<MetricsSnapshot>>,
  looks_for_updates: bool,
  /// Held until the database is closed.
  _lock: Option<File>,
}

enum Start {
  Ready(Started),
  /// Another process takes over: the one that already runs, or this app started
  /// again as administrator.
  HandedOver,
  /// The history is still SQLite, and nothing was written. The settings are only
  /// for how the notice looks.
  Unconverted(Settings),
}

/// `arguments` are for starting again as administrator.
///
/// `shown_again` asks to show the window, because the app was started again. It
/// is set even when the rest fails: from the claim on, a second launch leaves
/// everything to this process, whichever window it opens.
fn start(
  options: Options,
  #[cfg_attr(not(windows), allow(unused))] arguments: &[String],
  runtime: &Handle,
  shown_again: &mut Option<UnboundedReceiver<()>>,
) -> Result<Start, String> {
  if options.demo {
    let (backend, receiver) = Backend::demo(runtime.clone());
    return Ok(Start::Ready(Started {
      backend: Arc::new(backend),
      settings: Settings::in_memory(),
      view_state_file: None,
      data_folder: None,
      receiver,
      looks_for_updates: false,
      _lock: None,
    }));
  }
  let folders = options
    .folders()
    .ok_or("no user data directory; pass --data-dir")?;
  logging::init(Some(folders.logs));
  // A folder given by hand is somebody's copy, which has nothing to do with the
  // instance that owns the usual one.
  if options.data_directory.is_none() {
    // Before the claim, which would hand over to a former version that still runs.
    #[cfg(windows)]
    former_setup::remove_at_start();
    match instance::claim(IDENTIFIER)? {
      Launch::First(launches) => *shown_again = Some(launches),
      Launch::HandedOver => return Ok(Start::HandedOver),
    }
  }
  let settings_file = folders.data.join("settings.json");
  // Before the first write: the version that converts has to find the folder as
  // it was left.
  if backend::is_unconverted(&folders.data) {
    return Ok(Start::Unconverted(Settings::load(settings_file)));
  }
  tracing::info!(version = env!("CARGO_PKG_VERSION"), "starting");
  for folder in [&folders.data, &folders.view_state] {
    std::fs::create_dir_all(folder).map_err(|e| at(folder, &e))?;
  }
  let lock = lock(&folders.data, LOCK_WAIT)?;
  let mut settings = Settings::load(settings_file);
  #[cfg(windows)]
  if settings.values().elevated_startup_mode && elevation::relaunch(arguments) {
    return Ok(Start::HandedOver);
  }
  if options.data_directory.is_none() {
    autostart::take_over();
  }
  let view_state_file = folders.view_state.join("store.json");
  let panels = ViewState::read(&view_state_file).panels();
  let label = backup::label(settings.file(), &panels);
  let (backend, receiver) = Backend::machine(
    runtime.clone(),
    &folders.data,
    &mut settings,
    label,
    options.data_directory.is_none(),
  );
  Ok(Start::Ready(Started {
    backend: Arc::new(backend),
    settings,
    view_state_file: Some(view_state_file),
    data_folder: Some(folders.data),
    receiver,
    // A folder given by hand is for a trial beside the installed app.
    looks_for_updates: !cfg!(debug_assertions)
      && options.data_directory.is_none()
      && update::release::is_packaged(),
    _lock: Some(lock),
  }))
}

/// The system's own text does not say which file it is about.
fn at(path: &Path, error: &std::io::Error) -> String {
  format!("{}: {error}", path.display())
}

/// Settings and history have one owner. An instance that was just closed may
/// still be writing, so wait for it before giving up.
fn lock(directory: &Path, wait: Duration) -> Result<File, String> {
  let path = directory.join("instance.lock");
  let file = File::create(&path).map_err(|e| at(&path, &e))?;
  let started = Instant::now();
  loop {
    match file.try_lock() {
      Ok(()) => return Ok(file),
      Err(TryLockError::WouldBlock) if started.elapsed() < wait => {
        std::thread::sleep(Duration::from_millis(100));
      }
      Err(TryLockError::WouldBlock) => {
        // Also in the language of the window that shows it.
        let settings = Settings::load(directory.join("settings.json"));
        return Err(
          Text::AlreadyRunning
            .in_language(settings.language())
            .to_owned(),
        );
      }
      Err(TryLockError::Error(error)) => return Err(at(&path, &error)),
    }
  }
}

fn window_options(bounds: WindowBounds) -> WindowOptions {
  WindowOptions {
    // Without it Wayland ignores a request to bring the window to the front.
    app_id: Some(IDENTIFIER.into()),
    window_bounds: Some(bounds),
    window_min_size: Some(size(px(340.), px(170.))),
    titlebar: Some(TitlebarOptions {
      title: Some(IDENTIFIER.into()),
      ..Default::default()
    }),
    ..Default::default()
  }
}

fn main() -> Result<(), String> {
  // `args` would panic on an argument that is not Unicode.
  let arguments = std::env::args_os().skip(1);
  let mut arguments: Vec<String> = arguments
    .map(|argument| argument.to_string_lossy().into_owned())
    .collect();
  // First, because an AI client starts one for itself beside the running app, and
  // nothing but the server may write to standard output.
  if mcp::is_wanted(&arguments) {
    return mcp::run().map_err(|e| e.to_string());
  }
  #[cfg(windows)]
  if let Some(exit_code) =
    installer::handle(&arguments).or_else(|| former_setup::handle(&arguments))
  {
    std::process::exit(exit_code);
  }
  if !has_display() {
    return Err("no display: neither WAYLAND_DISPLAY nor DISPLAY is set".to_owned());
  }

  if arguments
    .first()
    .is_some_and(|argument| argument == crash::FLAG)
  {
    let details = arguments.drain(..arguments.len().min(2)).next_back();
    logging::init(None);
    show_problem(true, details.unwrap_or_default(), arguments, None);
    return WINDOW_PROBLEM.get().cloned().map_or(Ok(()), Err);
  }
  #[cfg(windows)]
  let parent = elevation::take_parent(&mut arguments);
  let all_arguments = arguments.clone();
  let by_system = arguments.iter().any(|argument| argument == autostart::FLAG);
  // Starting again after a crash is up to the user, who then expects a window.
  arguments.retain(|argument| argument != autostart::FLAG);
  crash::watch_this_thread(arguments.clone());

  let runtime = tokio::runtime::Builder::new_multi_thread()
    .worker_threads(2)
    .enable_all()
    .thread_name("hardviz-core")
    .build()
    .map_err(|e| e.to_string())?;

  // A release build on Windows has no console, so mistakes in the arguments are
  // shown in the window as well.
  let mut shown_again = None;
  let options = parse(arguments.iter().cloned());
  #[cfg(windows)]
  let options = options.and_then(|options| {
    parent?.as_ref().map_or(Ok(()), elevation::wait_for)?;
    Ok(options)
  });
  let started = options.and_then(|options| {
    start(options, &all_arguments, runtime.handle(), &mut shown_again)
  });
  // For a mistake in the arguments, which name the folder of the log file.
  logging::init(None);
  match started {
    Ok(Start::Ready(started)) => {
      // Not for a notice, which has nothing to save.
      let asked_to_end = runtime.spawn(asked_to_end());
      run(started, by_system, shown_again, asked_to_end);
    }
    Ok(Start::HandedOver) => {}
    Ok(Start::Unconverted(settings)) => {
      tracing::warn!("the history is still SQLite");
      show_notice(settings, shown_again, px(420.), |_| Unconverted::new());
    }
    Err(problem) => {
      tracing::error!(%problem, "could not start");
      show_problem(false, problem, arguments, shown_again);
    }
  }
  runtime.shutdown_background();
  #[cfg(windows)]
  update::start_installer();
  WINDOW_PROBLEM.get().cloned().map_or(Ok(()), Err)
}

/// Waits for SIGTERM, with which Linux and macOS end an app, for example when the
/// system shuts down. Without this the last minute of the history would be lost.
async fn asked_to_end() {
  #[cfg(unix)]
  {
    use tokio::signal::unix::{SignalKind, signal};

    match signal(SignalKind::terminate()) {
      Ok(mut signal) => {
        signal.recv().await;
        return;
      }
      Err(error) => tracing::warn!(%error, "SIGTERM will end the app at once"),
    }
  }
  std::future::pending().await
}

fn run(
  started: Started,
  by_system: bool,
  shown_again: Option<UnboundedReceiver<()>>,
  asked_to_end: JoinHandle<()>,
) {
  let Started {
    backend,
    settings,
    view_state_file,
    data_folder,
    receiver,
    looks_for_updates,
    _lock,
  } = started;
  let shared = SharedBackend(Arc::clone(&backend));
  let at_quit = Arc::clone(&backend);
  let application = application();
  // The Dock icon, clicked while no window is open.
  application.on_reopen(main_window::show);
  application.run(move |cx| {
    main_window::save_at_quit(cx);
    // Signing out ends the process without returning from `run`. The work is
    // done in the handler itself, because the future it returns gets 200 ms.
    cx.on_app_quit(move |cx| {
      tray::remove(cx);
      backup::finish_at_quit(cx);
      at_quit.shutdown();
      async {}
    })
    .detach();
    prepare(settings, cx);
    ViewState::load(view_state_file, cx);
    history_problem::start(shared.0.history_problem(), cx);
    cx.set_global(shared);
    if let Some(folder) = &data_folder {
      placement::take_over(folder, cx);
    }
    pictures::start(data_folder, cx);
    cx.observe_global::<Settings>(follow_settings).detach();
    ViewState::follow(cx, follow_view_state);
    #[cfg(windows)]
    elevation::check(cx);
    shell::bind_keys(cx);
    app_menu::start(true, cx);
    motion::start(cx);
    cx.spawn(async move |cx| {
      if asked_to_end.await.is_ok() {
        tracing::info!("asked to end");
        cx.update(main_window::quit);
      }
    })
    .detach();

    let live = cx.new(|cx| Live::new(receiver, cx));
    let requests = tray::create(&live, cx);
    main_window::start(live, by_system, shown_again, requests, cx);
    if looks_for_updates {
      update::start(cx);
    }
  });
  // Does nothing when the quit handler already ran.
  backend.shutdown();
}

/// Applies what a setting changes outside the screens, so that a screen only has to
/// save it. Runs before the next frame. After a change that could not be saved, the
/// values are the old ones.
fn follow_settings(cx: &mut App) {
  let settings = Settings::get(cx);
  gpui_component::set_locale(settings.language().code());
  Backend::get(cx).follow(settings.values());
  app_menu::follow_language(cx);
  theme::apply(cx);
}

/// Tells product analytics which view of Performance is in use.
fn follow_view_state(cx: &mut App) {
  let view = ViewState::get(cx).reported_view();
  Backend::get(cx).analytics().follow_view(view);
}

fn show_problem(
  crashed: bool,
  details: String,
  arguments: Vec<String>,
  shown_again: Option<UnboundedReceiver<()>>,
) {
  let folders = parse(arguments.iter().cloned())
    .ok()
    .filter(|options| !options.demo)
    .and_then(|options| options.folders());
  let settings = folders
    .as_ref()
    .map_or_else(Settings::in_memory, |folders| {
      Settings::load(folders.data.join("settings.json"))
    });
  let logs = folders
    .and_then(|folders| std::path::absolute(folders.logs).ok())
    .filter(|logs| logs.is_dir());
  show_notice(settings, shown_again, px(360.), move |_| Problem {
    crashed,
    details,
    logs,
    arguments,
    copied: false,
    starting: false,
  });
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
    app_menu::start(false, cx);
    let size = size(px(560.), height);
    let bounds = Bounds::centered(None, size, cx);
    // The text and the button do not fit in less.
    let options = WindowOptions {
      window_min_size: Some(size),
      ..window_options(WindowBounds::Windowed(bounds))
    };
    let window = cx.open_window(options, move |window, cx| {
      let notice = cx.new(view);
      cx.new(|cx| Root::new(notice, window, cx))
    });
    cx.spawn(async move |cx| {
      let window = match window.await {
        Ok(window) => window,
        Err(error) => return cx.update(|cx| end_without_window(&error, cx)),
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
  });
}

/// The app would keep running with nothing to see or close.
fn end_without_window(error: &dyn std::fmt::Display, cx: &App) {
  let problem = format!("could not open a window: {error:#}");
  tracing::error!("{problem}");
  let _ = WINDOW_PROBLEM.set(problem);
  cx.quit();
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

fn prepare(settings: Settings, cx: &mut App) {
  gpui_component::init(cx);
  update::remember_path(cx);
  gpui_component::set_locale(settings.language().code());
  cx.set_global(settings);
  theme::apply(cx);
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::text::i18n::Language;

  fn arguments(list: &[&str]) -> Result<Options, String> {
    parse(list.iter().map(|argument| (*argument).to_owned()))
  }

  #[test]
  fn arguments_are_read_and_mistakes_are_reported() {
    let options = arguments(&["--demo", "--data-dir", "somewhere"]).unwrap();
    assert!(options.demo);
    assert_eq!(options.data_directory, Some("somewhere".into()));
    assert!(arguments(&["--data-dir"]).is_err());
    assert!(arguments(&["--data-dir", "some\u{fffd}where"]).is_err());
    assert!(arguments(&["--dmo"]).is_err());
    assert!(arguments(&["--data-dri", "somewhere"]).is_err());
    assert!(arguments(&["-data-dir", "somewhere"]).is_err());
    let options = arguments(&["notes.txt", "--demo"]).unwrap();
    assert!(options.demo && options.data_directory.is_none());
  }

  #[test]
  fn a_folder_has_one_owner_at_a_time() {
    let directory =
      std::env::temp_dir().join(format!("hardviz-gpui-lock-{}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();
    let first = lock(&directory, Duration::ZERO).unwrap();
    for language in Language::ALL {
      let settings = format!(r#"{{ "language": "{}" }}"#, language.code());
      std::fs::write(directory.join("settings.json"), settings).unwrap();
      let refused = lock(&directory, Duration::ZERO).unwrap_err();
      assert_eq!(refused, Text::AlreadyRunning.in_language(*language));
    }
    drop(first);
    assert!(lock(&directory, Duration::ZERO).is_ok());
  }
}
