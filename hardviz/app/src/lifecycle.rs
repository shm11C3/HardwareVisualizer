//! App-side lifecycle wiring for Core start/stop.
//!
//! Closing the main window is user-configurable: the app can either
//! hide to the tray and keep monitoring, or stop workers and exit. The
//! transitional env-var override from #1408 remains available for tests
//! and debug sessions.

use std::{
  env,
  sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
  },
};

use tauri::{AppHandle, Emitter, Manager, Window};

use crate::analytics::AnalyticsService;
use crate::log_warn;
use crate::workers::WorkersState;

/// Env var that makes closing the main window hide it and keep monitoring,
/// regardless of the saved Close to Tray preference and without asking.
/// The performance workflow's background phase (`perf-monitor`) launches
/// the app with it, so it must keep working in release builds.
pub const CLOSE_TO_BACKGROUND_ENV: &str = "HARDVIZ_CLOSE_TO_BACKGROUND";
const EVENT_CLOSE_TO_TRAY_CHOICE_REQUESTED: &str = "close-to-tray-choice-requested";

/// Session-only lifecycle capability. `tray_available` starts true and
/// is flipped off when tray setup fails, so persisted preferences never
/// hide the only window on platforms without a working tray.
pub struct CloseToTrayRuntimeState {
  tray_available: AtomicBool,
  listener_ready: AtomicBool,
  choice_request_pending: AtomicBool,
}

impl Default for CloseToTrayRuntimeState {
  fn default() -> Self {
    Self {
      tray_available: AtomicBool::new(true),
      listener_ready: AtomicBool::new(false),
      choice_request_pending: AtomicBool::new(false),
    }
  }
}

impl CloseToTrayRuntimeState {
  pub fn disable_for_session(&self) {
    self.tray_available.store(false, Ordering::SeqCst);
  }

  pub fn is_available(&self) -> bool {
    self.tray_available.load(Ordering::SeqCst)
  }

  fn mark_listener_ready(&self) {
    self.listener_ready.store(true, Ordering::SeqCst);
  }

  fn is_listener_ready(&self) -> bool {
    self.listener_ready.load(Ordering::SeqCst)
  }

  fn set_choice_request_pending(&self) {
    self.choice_request_pending.store(true, Ordering::SeqCst);
  }

  fn take_choice_request_pending(&self) -> bool {
    self.choice_request_pending.swap(false, Ordering::SeqCst)
  }
}

/// `true` when the env var holds a truthy value (`1`, `true`, `yes`,
/// case-insensitive). Anything else — unset, empty, or any other
/// value — reads as off.
pub fn should_close_to_background() -> bool {
  env::var(CLOSE_TO_BACKGROUND_ENV)
    .ok()
    .as_deref()
    .map(is_truthy)
    .unwrap_or(false)
}

fn is_truthy(s: &str) -> bool {
  matches!(s.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes")
}

/// Hook into `on_window_event(CloseRequested)`. The Tauri callback
/// runs on the UI thread, so we always spawn the work onto the async
/// runtime — `terminate_all` awaits inside.
pub fn on_close_requested(window: &Window) {
  let app = window.app_handle().clone();
  let win = window.clone();
  tauri::async_runtime::spawn(async move {
    handle_close_request(app, win).await;
  });
}

/// Hook into second launch attempts while this process is already running.
pub fn on_second_instance(app: &tauri::AppHandle) {
  restore_main_window(app);
}

/// Hook into app-level runtime events that affect the main window lifecycle.
///
/// Every process exit Tauri runs reaches `ExitRequested` first: the OS or
/// menu quit, the last window closing, and every `app.exit` call. An exit
/// that arrives before the workers and the native database owner have shut
/// down is held back here and only let through once
/// [`prepare_for_process_shutdown`] has finished (#3067), so no path needs to
/// remember to shut down before exiting. A path that already shut down - a
/// quit, a restart handoff, an updater handoff - exits at once.
pub fn on_run_event(app: &tauri::AppHandle, event: tauri::RunEvent) {
  match event {
    // `AppHandle::restart` cannot be held back (Tauri ignores
    // `prevent_exit` for it), so it is left alone; nothing here calls it.
    tauri::RunEvent::ExitRequested { code, api, .. }
      if code != Some(tauri::RESTART_EXIT_CODE) =>
    {
      if exit_must_wait_for_shutdown(app) {
        api.prevent_exit();
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
          exit_after_shutdown(app, code.unwrap_or(0)).await;
        });
      }
    }
    #[cfg(target_os = "macos")]
    tauri::RunEvent::Reopen {
      has_visible_windows: false,
      ..
    } => {
      restore_main_window(app);
    }
    _ => {}
  }
}

/// Whether an exit requested now would skip the shutdown. `false` once a
/// shutdown has finished, whatever its result, so the exit that follows it
/// is never held back twice; also `false` before the workers are managed,
/// since nothing has started that needs stopping.
fn exit_must_wait_for_shutdown(app: &AppHandle) -> bool {
  app
    .try_state::<WorkersState>()
    .is_some_and(|workers| !workers.shutdown_finished())
}

pub fn restore_main_window(app: &AppHandle) {
  let Some(window) = app.get_webview_window("main") else {
    log_warn!(
      "main window not found while restoring app window",
      "lifecycle::restore_main_window",
      None::<&str>
    );
    return;
  };

  crate::webview_memory::resume(&window);

  // Showing the native window is the ownership handoff that makes a resumed
  // WebView useful. Restore the suspended state if that handoff fails.
  if let Err(e) = window.show() {
    log_warn!(
      &format!("failed to show main window: {e}"),
      "lifecycle::restore_main_window",
      None::<&str>
    );
    crate::webview_memory::suspend(&window);
    return;
  }

  // Unminimize and focus are best-effort: each may legitimately fail when the
  // window is already in the requested state or the OS denies focus.
  if let Err(e) = window.unminimize() {
    log_warn!(
      &format!("failed to unminimize main window: {e}"),
      "lifecycle::restore_main_window",
      None::<&str>
    );
  }
  if let Err(e) = window.set_focus() {
    log_warn!(
      &format!("failed to focus main window: {e}"),
      "lifecycle::restore_main_window",
      None::<&str>
    );
  }

  if matches!(window.is_visible(), Ok(false)) {
    log_warn!(
      "main window remained hidden after restore",
      "lifecycle::restore_main_window",
      None::<&str>
    );
    crate::webview_memory::suspend(&window);
    return;
  }

  emit_latest_window_snapshot(app);
}

fn emit_latest_window_snapshot(app: &AppHandle) {
  let Some(workers) = app.try_state::<WorkersState>() else {
    return;
  };

  let Ok(adapter) = workers.window_adapter.lock() else {
    log_warn!(
      "failed to lock window adapter while restoring app window",
      "lifecycle::emit_latest_window_snapshot",
      None::<&str>
    );
    return;
  };

  if let Some(adapter) = adapter.as_ref() {
    adapter.emit_latest_if_visible(app);
  }
}

/// Decide what closing the main window means.
async fn handle_close_request(app: AppHandle, window: Window) {
  if should_close_to_background() {
    if let Err(e) = hide_window_on_close(&window) {
      log_warn!(
        &format!(
          "failed to hide main window on env override close; quitting instead: {e}"
        ),
        "lifecycle::handle_close_request",
        None::<&str>
      );
      request_quit(app).await;
    }
    return;
  }

  if !is_close_to_tray_available(&app) {
    request_quit(app).await;
    return;
  }

  let close_to_tray_settings = read_close_to_tray_settings(&app);

  match close_to_tray_settings {
    settings if !settings.choice_made => {
      let state = app.state::<CloseToTrayRuntimeState>();
      state.set_choice_request_pending();

      if state.is_listener_ready() && state.take_choice_request_pending() {
        match emit_close_to_tray_choice_request(&app) {
          Ok(()) => {}
          Err(e) => {
            log_warn!(
              &format!("failed to emit close-to-tray choice request: {e}"),
              "lifecycle::handle_close_request",
              None::<&str>
            );
            request_quit(app).await;
          }
        }
      }
    }
    settings if settings.close_to_tray => {
      if let Err(e) = hide_window_on_close(&window) {
        log_warn!(
          &format!("failed to hide main window on close; quitting instead: {e}"),
          "lifecycle::handle_close_request",
          None::<&str>
        );
        request_quit(app).await;
      }
    }
    _ => request_quit(app).await,
  }
}

pub async fn mark_close_to_tray_listener_ready(app: AppHandle) -> Result<(), String> {
  let state = app.state::<CloseToTrayRuntimeState>();
  state.mark_listener_ready();

  if state.take_choice_request_pending()
    && let Err(e) = emit_close_to_tray_choice_request(&app)
  {
    log_warn!(
      &format!("failed to emit pending close-to-tray choice request: {e}"),
      "lifecycle::mark_close_to_tray_listener_ready",
      None::<&str>
    );
    request_quit(app).await;
    return Err(e);
  }

  Ok(())
}

fn emit_close_to_tray_choice_request(app: &AppHandle) -> Result<(), String> {
  app
    .emit(EVENT_CLOSE_TO_TRAY_CHOICE_REQUESTED, ())
    .map_err(|e| e.to_string())
}

pub fn is_close_to_tray_available(app: &AppHandle) -> bool {
  app
    .try_state::<CloseToTrayRuntimeState>()
    .map(|state| state.is_available())
    .unwrap_or(true)
}

/// Hide the main window and suspend its WebView for tray-resident operation.
pub fn hide_main_window_to_tray(app: &AppHandle) -> Result<(), String> {
  let window = app
    .get_webview_window("main")
    .ok_or_else(|| "main window not found while hiding to tray".to_string())?;

  window.hide().map_err(|e| e.to_string())?;
  crate::webview_memory::suspend(&window);
  Ok(())
}

fn hide_window_on_close(window: &Window) -> Result<(), tauri::Error> {
  window.hide()?;
  crate::webview_memory::suspend_for_window(window);
  Ok(())
}

struct CloseToTraySettings {
  close_to_tray: bool,
  choice_made: bool,
}

fn read_close_to_tray_settings(app: &AppHandle) -> CloseToTraySettings {
  app
    .try_state::<crate::commands::settings::AppState>()
    .and_then(|state| {
      state
        .settings
        .lock()
        .ok()
        .map(|settings| CloseToTraySettings {
          close_to_tray: settings.close_to_tray,
          choice_made: settings.close_to_tray_choice_made,
        })
    })
    .unwrap_or(CloseToTraySettings {
      close_to_tray: false,
      choice_made: false,
    })
}

/// Stop Core cleanly and exit the process.
///
/// Order matters:
/// 1. Move the monitoring state to `Stopped`. Best-effort: a second
///    call returns `InvalidTransition`, which we drop — terminal
///    states are idempotent for callers.
/// 2. `WorkersState::terminate_all` shuts the collector first, then
///    the window adapter, then the archive worker, then - as its last
///    step (#2134) - the native database dispatch boundary's live owner,
///    if any, now that every database-backed worker has drained. The
///    archive worker writes a final summary on the way out so DB writes
///    are flushed before that close.
/// 3. `app.exit(0)`.
pub async fn request_quit(app: AppHandle) {
  exit_after_shutdown(app, 0).await;
}

/// The one exit path: shut down, then exit with `code`. A shutdown error is
/// logged and the process still exits, since process exit releases whatever
/// handle is left and the next startup rechecks durable state.
async fn exit_after_shutdown(app: AppHandle, code: i32) {
  if let Err(error) = prepare_for_process_shutdown(&app).await {
    log_warn!(
      &format!("failed to prepare the app for process shutdown: {error}"),
      "lifecycle::exit_after_shutdown",
      Some(error.clone())
    );
  }
  app.exit(code);
}

/// Stop App workers and the native database owner before an updater handoff.
///
/// This shares the process-shutdown lifecycle order but leaves process exit to
/// the updater, which starts the installer only after this returns `Ok(())`.
#[cfg(target_os = "windows")]
pub async fn prepare_for_update_install(app: &AppHandle) -> Result<(), String> {
  prepare_for_process_shutdown(app).await
}

async fn prepare_for_process_shutdown(app: &AppHandle) -> Result<(), String> {
  // Leaving while the consent dialog is unanswered counts as a decline. It
  // runs before the workers stop so the decision is on disk.
  if let Some(analytics) = app.try_state::<Arc<AnalyticsService>>()
    && let Err(error) = analytics.decline_open_prompt().await
  {
    log_warn!(
      "failed to record the unanswered consent dialog as a decline",
      "lifecycle::prepare_for_process_shutdown",
      Some(error)
    );
  }
  let ws = app.state::<WorkersState>();
  // The state-machine error here means another caller already moved
  // us to Stopped; the workers terminate guard handles double-call
  // safety, so we don't need to short-circuit on it.
  let _ = ws
    .monitoring_state
    .lock()
    .unwrap_or_else(|e| e.into_inner())
    .stop();
  ws.terminate_all().await
}

#[cfg(test)]
mod tests {
  use super::*;

  // The env-var check uses process-global state; running multiple
  // tests against it in parallel would race. We can still test the
  // pure parser without touching the environment.

  #[test]
  fn truthy_values_match_case_insensitively() {
    assert!(is_truthy("1"));
    assert!(is_truthy("true"));
    assert!(is_truthy("TRUE"));
    assert!(is_truthy("True"));
    assert!(is_truthy("yes"));
    assert!(is_truthy("YES"));
  }

  #[test]
  fn truthy_tolerates_whitespace() {
    assert!(is_truthy(" 1 "));
    assert!(is_truthy("\ttrue\n"));
  }

  #[test]
  fn other_values_read_as_off() {
    assert!(!is_truthy(""));
    assert!(!is_truthy("0"));
    assert!(!is_truthy("false"));
    assert!(!is_truthy("no"));
    assert!(!is_truthy("on")); // intentionally not accepted — keep the set tight
    assert!(!is_truthy("anything"));
  }
}
