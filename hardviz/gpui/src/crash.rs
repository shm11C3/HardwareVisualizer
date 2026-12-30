//! What the user sees after a panic.
//!
//! The window cannot be kept: on Windows and macOS the panic happens inside a
//! callback of the system, which cannot be unwound. A second process, started
//! with [`FLAG`], tells the user instead.

use std::{io, panic, process, thread};

/// Followed by the message, and then by the arguments of the app that ended.
pub const FLAG: &str = "--crashed";

/// Writes every panic to the log. One on this thread, which draws the window,
/// also opens the crash window and ends the app. Core and its workers contain
/// their own.
pub fn watch_this_thread(arguments: Vec<String>) {
  let window = thread::current().id();
  let default = panic::take_hook();
  panic::set_hook(Box::new(move |info| {
    default(info);
    let thread = thread::current();
    tracing::error!(thread = thread.name(), "{info}");
    if thread.id() != window {
      return;
    }
    let shown = std::env::current_exe().and_then(|app| {
      process::Command::new(app)
        .arg(FLAG)
        .arg(info.to_string())
        .args(&arguments)
        .stdin(process::Stdio::piped())
        .spawn()
    });
    if let Err(error) = &shown {
      tracing::error!(%error, "could not open the crash window");
    }
    // Unwinding, where it is possible, would wait for running work. `shown`
    // still holds the pipe, for `wait_for_the_end`.
    process::abort();
  }));
}

/// For the crash window. The crashed app may stay for seconds while the system
/// writes its own report, and until it is gone a new start would hand over to it.
pub fn wait_for_the_end() {
  let _ = io::copy(&mut io::stdin(), &mut io::sink());
}
