use std::{
  ffi::{OsStr, OsString},
  os::windows::ffi::OsStrExt,
  path::{Path, PathBuf},
  sync::Mutex,
};

use windows::{
  Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL},
  core::{PCWSTR, w},
};

use super::{Package, folder, write};

struct Installer {
  program: PathBuf,
  arguments: OsString,
}

static INSTALLER: Mutex<Option<Installer>> = Mutex::new(None);

/// The files of a running app cannot be replaced, so the installer starts after the
/// app has closed its history: see [`start_installer`].
pub fn install(package: Package, content: &[u8]) -> Result<(), String> {
  let folder = folder()?;
  let installer = match package {
    Package::Msi => msi(&write(&folder, "HardwareVisualizer.msi", content)?),
    Package::Setup => setup(write(&folder, "HardwareVisualizer-setup.exe", content)?),
  };
  // The installer reads it after this process has ended.
  let _ = folder.keep();
  *INSTALLER.lock().unwrap_or_else(|lock| lock.into_inner()) = Some(installer);
  Ok(())
}

/// Shows its progress without questions and starts the app at the end, like in 1.x.
fn msi(file: &Path) -> Installer {
  let system = std::env::var_os("SYSTEMROOT").unwrap_or("C:\\Windows".into());
  let mut arguments = OsString::from("/i \"");
  arguments.push(file);
  arguments.push("\" /passive /promptrestart AUTOLAUNCHAPP=True");
  Installer {
    program: Path::new(&system).join("System32\\msiexec.exe"),
    arguments,
  }
}

fn setup(program: PathBuf) -> Installer {
  Installer {
    program,
    arguments: "/P /R /UPDATE".into(),
  }
}

/// Called at the end of the process. Does nothing without an update.
pub fn start_installer() {
  let installer = INSTALLER.lock().ok().and_then(|mut next| next.take());
  let Some(installer) = installer else {
    return;
  };
  let Err(error) = start(&installer) else {
    return;
  };
  tracing::error!(%error, "could not start the installer");
  // Refused by the user, for example. The app stays as it is.
  let app = std::env::current_exe().map(std::process::Command::new);
  if let Err(error) = app.and_then(|mut app| app.spawn()) {
    tracing::error!(%error, "could not start again");
  }
}

fn start(installer: &Installer) -> std::io::Result<()> {
  let program = wide(installer.program.as_os_str());
  let arguments = wide(&installer.arguments);
  // Asks for administrator rights where the installer needs them.
  // SAFETY: the texts end with a zero and live until the call returns.
  let result = unsafe {
    ShellExecuteW(
      None,
      w!("open"),
      PCWSTR(program.as_ptr()),
      PCWSTR(arguments.as_ptr()),
      PCWSTR::null(),
      SW_SHOWNORMAL,
    )
  };
  // By its documentation a value up to 32 is an error.
  if result.0 as isize > 32 {
    Ok(())
  } else {
    Err(std::io::Error::last_os_error())
  }
}

fn wide(text: &OsStr) -> Vec<u16> {
  text.encode_wide().chain([0]).collect()
}

#[cfg(test)]
mod tests {
  use super::*;

  /// `packager/windows/check-upgrade.ps1` tries the same arguments in CI.
  #[test]
  fn the_installers_get_the_arguments_that_ci_has_tried() {
    let script = include_str!("../../../../../packager/windows/check-upgrade.ps1");
    let file = Path::new("C:\\a b\\new.msi");
    let installer = msi(file);
    assert!(installer.program.is_file());
    let arguments = installer.arguments.to_str().unwrap();
    let after = arguments.strip_prefix("/i \"C:\\a b\\new.msi\" ").unwrap();
    assert!(script.contains(after), "{after}");
    let arguments = setup(file.into()).arguments;
    let arguments = arguments.to_str().unwrap();
    assert!(script.contains(&format!("'{arguments}'")), "{arguments}");
  }

  #[test]
  fn what_cannot_be_started_is_noticed() {
    let nothing = setup("C:\\no\\such\\setup.exe".into());
    start(&nothing).unwrap_err();
  }
}
