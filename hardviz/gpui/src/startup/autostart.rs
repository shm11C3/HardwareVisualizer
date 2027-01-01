//! Starting with the system, through the entry that 1.x also uses.

use std::path::PathBuf;

use auto_launch::{AutoLaunch, AutoLaunchBuilder};

use crate::saved::folders::IDENTIFIER;

/// Tells a start by the system from one by the user.
pub const FLAG: &str = "--autostart";

pub fn is_enabled() -> Result<bool, String> {
  platform::is_enabled(&entry()?)
}

/// Whether changing the entry takes administrator rights.
pub fn is_locked() -> bool {
  platform::is_locked()
}

/// Fails as well when the system keeps its entry.
pub fn set(enabled: bool) -> Result<(), String> {
  let entry = entry()?;
  let changed = if enabled {
    entry.enable()
  } else {
    entry.disable()
  };
  changed.map_err(|e| e.to_string())?;
  if is_enabled()? == enabled {
    Ok(())
  } else {
    Err("the system did not take the change".to_owned())
  }
}

/// 1.x registered the app without [`FLAG`], so its window would open. An entry
/// for another executable belongs to another installation and stays as it is.
pub fn take_over() {
  let taken = (|| {
    let app = executable()?;
    let is_older = platform::command()
      .is_some_and(|command| starts(&command, &app) && !command.contains(FLAG));
    if is_older && is_enabled()? {
      set(true)?;
      tracing::info!("the app now starts in the tray with the system");
    }
    Ok::<_, String>(())
  })();
  if let Err(error) = taken {
    tracing::warn!(%error, "could not renew the entry for starting with the system");
  }
}

/// Whether the entry names this executable, and not one whose path only begins or
/// ends with the same text.
fn starts(entry: &str, app: &str) -> bool {
  let is_edge = |next: Option<char>| {
    next.is_none_or(|next| next.is_whitespace() || "\"=<>".contains(next))
  };
  let around: Vec<&str> = entry.split(app).collect();
  around.windows(2).any(|parts| {
    let [before, after] = parts else { return false };
    is_edge(before.chars().next_back()) && is_edge(after.chars().next())
  })
}

fn entry() -> Result<AutoLaunch, String> {
  let mut entry = AutoLaunchBuilder::new();
  entry
    .set_app_name(IDENTIFIER)
    .set_app_path(&executable()?)
    .set_args(&[FLAG]);
  platform::configure(&mut entry);
  entry.build().map_err(|e| e.to_string())
}

/// The file to start next time. Inside an AppImage the running one is gone by
/// then.
fn executable() -> Result<String, String> {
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

#[cfg(windows)]
mod platform {
  use auto_launch::{AutoLaunch, AutoLaunchBuilder, WindowsEnableMode};
  use windows_registry::{CURRENT_USER, Key, LOCAL_MACHINE, Value};

  use super::IDENTIFIER;

  const RUN: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Run";
  /// What the user did in Task Manager.
  const APPROVED: &str =
    r"SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
  const NOT_FOUND: i32 = 0x8007_0002_u32 as i32;

  fn command_in(root: &Key) -> Option<String> {
    let key = root.open(RUN);
    key.and_then(|key| key.get_string(IDENTIFIER)).ok()
  }

  pub fn command() -> Option<String> {
    command_in(LOCAL_MACHINE).or_else(|| command_in(CURRENT_USER))
  }

  fn read(root: &Key, path: &str) -> Result<Option<Value>, String> {
    match root.open(path).and_then(|key| key.get_value(IDENTIFIER)) {
      Ok(value) => Ok(Some(value)),
      Err(error) if error.code().0 == NOT_FOUND => Ok(None),
      Err(error) => Err(error.to_string()),
    }
  }

  /// Not with `auto-launch`: it also counts what Task Manager has left behind for
  /// an entry that is gone, so the switch could never be turned on.
  pub fn is_enabled(_: &AutoLaunch) -> Result<bool, String> {
    for root in [LOCAL_MACHINE, CURRENT_USER] {
      if read(root, RUN)?.is_some()
        && read(root, APPROVED)?.is_none_or(|mark| is_approved(&mark))
      {
        return Ok(true);
      }
    }
    Ok(false)
  }

  /// The mark ends with the time when the user turned the entry off.
  fn is_approved(mark: &[u8]) -> bool {
    mark
      .last_chunk::<8>()
      .is_none_or(|time| time.iter().all(|byte| *byte == 0))
  }

  pub fn is_locked() -> bool {
    command_in(LOCAL_MACHINE).is_some()
      && LOCAL_MACHINE.options().write().open(RUN).is_err()
  }

  /// 1.x registered the app for all users when it ran as administrator. That
  /// entry is changed where it is, because a second one would start the app
  /// twice.
  pub fn configure(entry: &mut AutoLaunchBuilder) {
    entry.set_windows_enable_mode(if command_in(LOCAL_MACHINE).is_some() {
      WindowsEnableMode::System
    } else {
      WindowsEnableMode::CurrentUser
    });
  }

  #[test]
  fn task_manager_marks_what_is_turned_off() {
    assert!(is_approved(&[2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]));
    assert!(!is_approved(&[3, 0, 0, 0, 9, 8, 7, 6, 5, 4, 3, 1]));
  }
}

#[cfg(not(windows))]
mod platform {
  use auto_launch::{AutoLaunch, AutoLaunchBuilder};

  use super::IDENTIFIER;

  pub fn command() -> Option<String> {
    let folder = if cfg!(target_os = "macos") {
      "Library/LaunchAgents"
    } else {
      ".config/autostart"
    };
    let ending = if cfg!(target_os = "macos") {
      "plist"
    } else {
      "desktop"
    };
    let home = std::path::PathBuf::from(std::env::var_os("HOME")?);
    let file = home.join(folder).join(format!("{IDENTIFIER}.{ending}"));
    std::fs::read_to_string(file).ok()
  }

  /// The startup settings of Linux desktops keep the file and mark it.
  pub fn is_enabled(entry: &AutoLaunch) -> Result<bool, String> {
    let is_there = entry.is_enabled().map_err(|e| e.to_string())?;
    let is_turned_off = command().is_some_and(|entry| {
      let marks = ["Hidden=true", "X-GNOME-Autostart-enabled=false"];
      entry.lines().any(|line| marks.contains(&line.trim()))
    });
    Ok(is_there && !is_turned_off)
  }

  pub fn is_locked() -> bool {
    false
  }

  pub fn configure(entry: &mut AutoLaunchBuilder) {
    #[cfg(target_os = "macos")]
    entry.set_macos_launch_mode(auto_launch::MacOSLaunchMode::LaunchAgent);
    #[cfg(target_os = "linux")]
    entry.set_linux_launch_mode(auto_launch::LinuxLaunchMode::XdgAutostart);
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn an_entry_for_another_executable_is_not_taken_over() {
    assert!(starts(r#""C:\HV\hv.exe""#, r"C:\HV\hv.exe"));
    assert!(starts(r"C:\HV\hv.exe --flag", r"C:\HV\hv.exe"));
    assert!(starts("Exec=/opt/hv \nTerminal=false", "/opt/hv"));
    assert!(starts("<string>/opt/hv</string>", "/opt/hv"));
    assert!(!starts("Exec=/opt/hv-old", "/opt/hv"));
    assert!(!starts("Exec=/old/opt/hv", "/opt/hv"));
  }
}
