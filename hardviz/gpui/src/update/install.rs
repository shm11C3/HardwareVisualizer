//! Installs a downloaded update in the way of each kind of package.

#[cfg(target_os = "linux")]
#[path = "install/linux.rs"]
mod system;
#[cfg(target_os = "macos")]
#[path = "install/macos.rs"]
mod system;
#[cfg(windows)]
#[path = "install/windows.rs"]
mod system;

#[cfg(windows)]
pub use system::start_installer;

use std::path::PathBuf;

use gpui::App;

use super::package::Package;

/// Takes as long as the installation, except on Windows: see [`start_installer`].
pub fn install(package: Package, content: &[u8]) -> Result<(), String> {
  system::install(package, content)
}

/// Lets the new version take over.
pub fn finish(cx: &mut App) {
  #[cfg(windows)]
  crate::window::main_window::quit(cx);
  #[cfg(not(windows))]
  crate::window::main_window::restart_app(cx);
}

/// Where the app is started from again. The system no longer knows the path of a
/// running app whose file an update has replaced, so it is asked for at the start.
pub fn remember_path(cx: &mut App) {
  #[cfg(target_os = "linux")]
  if let Some(app) = system::path_to_start() {
    cx.set_restart_path(app);
  }
  #[cfg(not(target_os = "linux"))]
  let _ = cx;
}

/// A folder that only this user can change. Other programs of this user can, too, so
/// what an administrator is asked to install is checked again on that side.
fn folder() -> Result<tempfile::TempDir, String> {
  let folder = tempfile::Builder::new().prefix("hardviz-update-").tempdir();
  folder.map_err(|error| error.to_string())
}

fn write(
  folder: &tempfile::TempDir,
  name: &str,
  content: &[u8],
) -> Result<PathBuf, String> {
  let file = folder.path().join(name);
  std::fs::write(&file, content).map_err(|error| error.to_string())?;
  Ok(file)
}

/// Runs a program that changes the installation. It writes to a file, because a pipe
/// would break, and end it halfway, when the app quits before it.
#[cfg(unix)]
fn run(
  command: &mut std::process::Command,
  folder: &tempfile::TempDir,
  is_success: impl Fn(i32) -> bool,
) -> Result<(), String> {
  let path = folder.path().join("output");
  let program = command.get_program().to_string_lossy().into_owned();
  let mut start = || {
    let output = std::fs::File::create(&path)?;
    command
      .stdin(std::process::Stdio::null())
      .stdout(output.try_clone()?)
      .stderr(output)
      .status()
  };
  let status = start();
  let status = status.map_err(|error: std::io::Error| format!("{program}: {error}"))?;
  if status.code().is_some_and(is_success) {
    return Ok(());
  }
  let output = std::fs::read(&path).unwrap_or_default();
  let output = String::from_utf8_lossy(&output);
  tracing::warn!(%status, %output, "could not install the update");
  let mut lines: Vec<&str> = output
    .lines()
    .map(str::trim)
    .filter(|line| !line.is_empty())
    .rev()
    .take(5)
    .collect();
  lines.reverse();
  Err(format!("{status}\n{}", lines.join("\n")))
}
