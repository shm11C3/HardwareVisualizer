//! The executable behind a running process and the icon of its app.
//!
//! [`executable_path`] and [`executable_icon`] serve the recorded history and
//! answer only on Windows. [`app_files`] and [`app_icons`] serve the live process
//! list on every system. Where there is no answer, for example for a process that
//! this user may not query, a caller shows "no icon".

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

/// An icon's pixels: 8-bit RGBA with straight alpha, top row first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IconPixels {
  pub width: u32,
  pub height: u32,
  pub rgba: Vec<u8>,
}

/// The icon of an app, as its system keeps it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppIcon {
  Pixels(IconPixels),
  /// The content of a PNG file of any size.
  Png(Vec<u8>),
  /// The content of an SVG file.
  Svg(Vec<u8>),
}

/// Process identity: `(pid, start_time in seconds since the epoch)`.
pub type ProcessKey = (u32, u64);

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

/// Twice the largest size the UI draws for a recorded app, so the icon stays sharp
/// at 200 %.
#[cfg(target_os = "windows")]
const RECORDED_ICON_SIZE: u32 = 48;

/// The icon stored in the executable at `path`. `None` when the file is gone
/// or holds no icon. Reads the file, so call it off the async runtime.
pub fn executable_icon(path: &Path) -> Option<IconPixels> {
  #[cfg(target_os = "windows")]
  {
    super::windows::process_executable::icon(path, RECORDED_ICON_SIZE)
  }
  #[cfg(not(target_os = "windows"))]
  {
    let _ = path;
    None
  }
}

/// The file that stands for the app of each process: on macOS the outermost app
/// bundle, so that a helper counts as its app, elsewhere the executable. A process
/// is missing when it has ended, when this user may not query it, or on macOS when
/// it belongs to no bundle. Blocking.
pub fn app_files(processes: &[ProcessKey]) -> HashMap<ProcessKey, PathBuf> {
  let pids: Vec<Pid> = processes
    .iter()
    .map(|(pid, _)| Pid::from_u32(*pid))
    .collect();
  let Ok(mut system) = System::new() else {
    return HashMap::new();
  };
  system.refresh_processes_specifics(
    ProcessesToUpdate::Some(&pids),
    true,
    ProcessRefreshKind::nothing().with_exe(UpdateKind::Always),
  );
  let file = |&(pid, start_time): &ProcessKey| {
    let process = system.process(Pid::from_u32(pid))?;
    // Linux derives the time from a boot time that can move by a second.
    let is_same = process.start_time().abs_diff(start_time) <= 1;
    let file = app_file(process.exe().filter(|_| is_same)?)?;
    Some(((pid, start_time), file))
  };
  processes.iter().filter_map(file).collect()
}

#[cfg(not(target_os = "macos"))]
fn app_file(executable: &Path) -> Option<PathBuf> {
  (!executable.as_os_str().is_empty()).then(|| executable.to_owned())
}

#[cfg(any(target_os = "macos", test))]
fn bundle(executable: &Path) -> Option<PathBuf> {
  let is_bundle = |path: &&Path| path.extension().is_some_and(|kind| kind == "app");
  let folders = executable.ancestors().skip(1);
  folders.filter(is_bundle).last().map(Path::to_owned)
}

#[cfg(target_os = "macos")]
use bundle as app_file;

/// The icons of what [`app_files`] found, for a square of `size` pixels. An app
/// without an icon is missing. Reads files, so call it off the async runtime.
pub fn app_icons(files: HashSet<PathBuf>, size: u32) -> HashMap<PathBuf, AppIcon> {
  #[cfg(target_os = "linux")]
  {
    // The files there have their own sizes.
    let _ = size;
    super::linux::app_icon::icons(files)
  }
  #[cfg(not(target_os = "linux"))]
  {
    #[cfg(target_os = "macos")]
    use super::macos::app_icon::icon;
    #[cfg(target_os = "windows")]
    use super::windows::process_executable::icon;

    let pixels = files.into_iter().filter_map(|file| {
      let icon = icon(&file, size)?;
      Some((file, AppIcon::Pixels(icon)))
    });
    pixels.collect()
  }
}

#[cfg(target_os = "windows")]
fn file_name_is(path: &str, process_name: &str) -> bool {
  Path::new(path)
    .file_name()
    .is_some_and(|name| name.eq_ignore_ascii_case(process_name))
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn finds_the_file_of_a_process_only_while_the_pid_is_still_its_own() {
    let pid = std::process::id();
    let own = Pid::from_u32(pid);
    let mut system = System::new().unwrap();
    system.refresh_processes(ProcessesToUpdate::Some(&[own]), true);
    let start_time = system.process(own).unwrap().start_time();

    let former = (pid, start_time - 60);
    let files = app_files(&[(pid, start_time), former]);

    assert_eq!(files.get(&former), None);
    let found = files.get(&(pid, start_time));
    if cfg!(target_os = "macos") {
      assert_eq!(found, None, "a test runs outside of a bundle");
    } else {
      assert_eq!(found, Some(&std::env::current_exe().unwrap()));
    }
  }

  #[test]
  fn a_helper_belongs_to_the_outermost_bundle() {
    let helper = "/Applications/Browser.app/Contents/Frameworks/Browser.framework/\
                  Helpers/Browser Helper.app/Contents/MacOS/Browser Helper";
    let app = Some(PathBuf::from("/Applications/Browser.app"));
    assert_eq!(bundle(Path::new(helper)), app);
    assert_eq!(bundle(Path::new("/usr/libexec/logd")), None);
    assert_eq!(bundle(Path::new("/opt/tool.app")), None);
  }
}
