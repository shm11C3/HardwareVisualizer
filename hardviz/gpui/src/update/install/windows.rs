use std::{
  ffi::OsString,
  os::windows::process::CommandExt,
  path::{Path, PathBuf},
  process::Command,
  sync::Mutex,
};

use hardviz_core::utils::sync::lock_unpoisoned;
use windows::Win32::System::Threading::CREATE_NO_WINDOW;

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
  *lock_unpoisoned(&INSTALLER) = Some(installer);
  Ok(())
}

/// Shows its progress without questions and starts the app at the end, like in 1.x.
fn msi(file: &Path) -> Installer {
  let mut arguments = OsString::from("/i \"");
  arguments.push(file);
  arguments.push("\" /passive /promptrestart AUTOLAUNCHAPP=True");
  Installer {
    program: system("msiexec.exe"),
    arguments,
  }
}

/// Not whatever has this name beside the app.
fn system(program: &str) -> PathBuf {
  let folder = std::env::var_os("SYSTEMROOT").unwrap_or("C:\\Windows".into());
  Path::new(&folder).join("System32").join(program)
}

fn setup(program: PathBuf) -> Installer {
  Installer {
    program,
    arguments: "/P /R /UPDATE".into(),
  }
}

/// Called at the end of the process. Does nothing without an update.
pub fn start_installer() {
  let Some(installer) = lock_unpoisoned(&INSTALLER).take() else {
    return;
  };
  let started = std::env::current_exe().and_then(|app| {
    let start = start(&installer, &app).spawn();
    start.or_else(|error| {
      tracing::error!(%error, "could not start the installer");
      Command::new(app).spawn()
    })
  });
  if let Err(error) = started {
    tracing::error!(%error, "could not start again");
  }
}

/// Windows asks for administrator rights only after msiexec has started, so the answer
/// comes when this process is gone. The shell waits for it, and starts the app as it
/// was when there is no new version to do that.
fn start(installer: &Installer, app: &Path) -> Command {
  let mut line = OsString::from("/d /s /c \"start \"\" /wait \"");
  line.push(&installer.program);
  line.push("\" ");
  line.push(&installer.arguments);
  line.push(" || start \"\" \"");
  line.push(app);
  line.push("\"\"");
  let mut command = Command::new(system("cmd.exe"));
  command
    .raw_arg(line)
    // Not the folder of the app, which the installer replaces.
    .current_dir(system(""))
    .creation_flags(CREATE_NO_WINDOW.0);
  command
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
  fn the_app_starts_again_only_when_the_installer_fails() {
    let folder = tempfile::Builder::new().prefix("a b").tempdir().unwrap();
    let app = folder.path().join("the app.cmd");
    let started = folder.path().join("started");
    // `exit` closes the window that `start` opens for it.
    std::fs::write(&app, "@echo x> \"%~dp0started\"\r\n@exit\r\n").unwrap();
    let run = |program, arguments: &str| {
      let installer = Installer {
        program,
        arguments: arguments.into(),
      };
      start(&installer, &app).status().unwrap();
    };
    run(system("cmd.exe"), "/c exit 0");
    std::thread::sleep(std::time::Duration::from_secs(2));
    assert!(!started.exists());

    run(system("cmd.exe"), "/c exit 3");
    for _ in 0..100 {
      if started.exists() {
        return;
      }
      std::thread::sleep(std::time::Duration::from_millis(100));
    }
    panic!("the app did not start again");
  }
}
