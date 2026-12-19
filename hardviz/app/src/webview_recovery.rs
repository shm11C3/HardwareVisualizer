//! Windows WebView2 browser-process failure recovery (#3157).
//!
//! When the WebView2 browser process exits unexpectedly, every WebView of the
//! App moves to the closed state: the native windows stay open but render
//! only their background, and no reload can bring them back inside this
//! process. Neither wry nor tauri-runtime-wry subscribes to `ProcessFailed`,
//! so the App restarts itself through the graceful restart path.
//!
//! Renderer exits and unresponsive renderers are only logged: WebView2 shows
//! its own error page for them, and no such failure has been observed.

use tauri::WebviewWindow;

#[cfg(target_os = "windows")]
use crate::{log_error, log_warn};

/// Restart the App when the WebView2 browser process behind `window` exits.
///
/// All App WebViews share one browser process, so watching the main window
/// alone covers the tray flyout as well.
#[cfg(target_os = "windows")]
pub fn restart_on_browser_process_exit(window: &WebviewWindow) {
  use tauri::Manager;
  use webview2_com::{
    Microsoft::Web::WebView2::Win32::{
      COREWEBVIEW2_PROCESS_FAILED_KIND,
      COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED,
    },
    ProcessFailedEventHandler,
  };

  let app = window.app_handle().clone();
  let label = window.label().to_string();
  let operation_label = label.clone();
  let dispatch_result = window.with_webview(move |webview| {
    let handler = ProcessFailedEventHandler::create(Box::new(move |_, args| {
      let Some(args) = args else {
        return Ok(());
      };
      let mut kind = COREWEBVIEW2_PROCESS_FAILED_KIND::default();
      unsafe { args.ProcessFailedKind(&mut kind)? };

      if kind != COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED {
        log_warn!(
          &format!("WebView2 process failed (kind {})", kind.0),
          "webview_recovery::process_failed",
          None::<&str>
        );
        return Ok(());
      }

      log_error!(
        "WebView2 browser process exited unexpectedly; restarting the app",
        "webview_recovery::process_failed",
        None::<&str>
      );
      let app = app.clone();
      tauri::async_runtime::spawn(async move {
        if let Err(error) = crate::services::system_service::restart_app(&app).await {
          log_error!(
            "Failed to restart after the WebView2 browser process exited",
            "webview_recovery::process_failed",
            Some(error)
          );
        }
      });
      Ok(())
    }));

    let mut token = 0i64;
    let subscription: windows_core::Result<()> = unsafe {
      webview
        .controller()
        .CoreWebView2()
        .and_then(|core_webview| core_webview.add_ProcessFailed(&handler, &mut token))
    };
    if let Err(error) = subscription {
      log_warn!(
        &format!(
          "failed to watch WebView2 process failures for {operation_label}: {error}"
        ),
        "webview_recovery::restart_on_browser_process_exit",
        None::<&str>
      );
    }
  });

  if let Err(error) = dispatch_result {
    log_warn!(
      &format!("failed to access WebView2 for {label}: {error}"),
      "webview_recovery::restart_on_browser_process_exit",
      None::<&str>
    );
  }
}

#[cfg(not(target_os = "windows"))]
pub fn restart_on_browser_process_exit(_window: &WebviewWindow) {}
