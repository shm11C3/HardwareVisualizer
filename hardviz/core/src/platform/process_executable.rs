//! The executable behind a running process and the icon that file carries.
//!
//! Only Windows answers today. Elsewhere both functions return `None`, which a
//! caller shows as "no icon", the same as for a process Windows does not let
//! this user query.

use std::path::Path;

/// An icon's pixels: 8-bit RGBA with straight alpha, top row first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IconPixels {
  pub width: u32,
  pub height: u32,
  pub rgba: Vec<u8>,
}

/// The full path of the executable `pid` runs, when its file name is still
/// `process_name`. The name check keeps a PID that was reused since the caller
/// saw it from answering with another program's path.
pub fn executable_path(pid: u32, process_name: &str) -> Option<String> {
  #[cfg(target_os = "windows")]
  {
    super::windows::process_executable::image_path(pid)
      .filter(|path| file_name_is(path, process_name))
  }
  #[cfg(not(target_os = "windows"))]
  {
    let _ = (pid, process_name);
    None
  }
}

/// The icon stored in the executable at `path`. `None` when the file is gone
/// or holds no icon. Reads the file, so call it off the async runtime.
pub fn executable_icon(path: &Path) -> Option<IconPixels> {
  #[cfg(target_os = "windows")]
  {
    super::windows::process_executable::icon(path)
  }
  #[cfg(not(target_os = "windows"))]
  {
    let _ = path;
    None
  }
}

#[cfg(target_os = "windows")]
fn file_name_is(path: &str, process_name: &str) -> bool {
  Path::new(path)
    .file_name()
    .is_some_and(|name| name.eq_ignore_ascii_case(process_name))
}
