//! Where the app is, for whoever starts it later.

use std::path::PathBuf;

/// The file to start next time. Inside an AppImage the running one is gone by
/// then.
pub fn executable() -> Result<String, String> {
  let running = std::env::current_exe().map_err(|e| e.to_string())?;
  let variable = |name| std::env::var_os(name).map(PathBuf::from);
  let image = variable("APPDIR")
    .filter(|mounted| cfg!(target_os = "linux") && running.starts_with(mounted))
    .and_then(|_| variable("APPIMAGE"));
  let path = image.unwrap_or(running).into_os_string();
  path
    .into_string()
    .map_err(|path| format!("{} is not Unicode", path.display()))
}
