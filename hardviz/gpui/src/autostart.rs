//! Starting with the system, through the entry that 1.x also uses.

use std::path::PathBuf;

use auto_launch::{AutoLaunch, AutoLaunchBuilder};

use crate::folders::IDENTIFIER;

/// Tells a start by the system from one by the user.
pub const FLAG: &str = "--autostart";

pub fn is_enabled() -> Result<bool, String> {
  let is_there = entry()?.is_enabled().map_err(|e| e.to_string())?;
  Ok(is_there && !platform::is_turned_off())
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
      .is_some_and(|command| command.contains(&app) && !command.contains(FLAG));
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
  use auto_launch::{AutoLaunchBuilder, WindowsEnableMode};
  use windows_registry::{CURRENT_USER, Key, LOCAL_MACHINE};

  use super::IDENTIFIER;

  const RUN: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Run";

  fn command_in(root: &Key) -> Option<String> {
    let key = root.open(RUN);
    key.and_then(|key| key.get_string(IDENTIFIER)).ok()
  }

  pub fn command() -> Option<String> {
    command_in(LOCAL_MACHINE).or_else(|| command_in(CURRENT_USER))
  }

  /// `auto-launch` knows what the user did in Task Manager.
  pub fn is_turned_off() -> bool {
    false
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
}

#[cfg(not(windows))]
mod platform {
  use auto_launch::AutoLaunchBuilder;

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
  pub fn is_turned_off() -> bool {
    command().is_some_and(|entry| {
      let marks = ["Hidden=true", "X-GNOME-Autostart-enabled=false"];
      entry.lines().any(|line| marks.contains(&line.trim()))
    })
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
