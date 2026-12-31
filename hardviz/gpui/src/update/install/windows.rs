use std::{
  ffi::OsString,
  fs::File,
  io::Read,
  os::windows::{fs::OpenOptionsExt, process::CommandExt},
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
  /// See [`hold`].
  file: File,
}

static INSTALLER: Mutex<Option<Installer>> = Mutex::new(None);

/// The files of a running app cannot be replaced, so the installer starts after the
/// app has closed its history: see [`start_installer`].
pub fn install(package: Package, content: &[u8]) -> Result<(), String> {
  let folder = folder()?;
  let name = match package {
    Package::Msi => "HardwareVisualizer.msi",
    Package::Setup => "HardwareVisualizer-setup.exe",
  };
  let file = write(&folder, name, content)?;
  let held = hold(&file, content).map_err(|error| error.to_string())?;
  let (program, arguments) = match package {
    Package::Msi => msi(&file),
    Package::Setup => setup(file),
  };
  // The installer reads it after this process has ended.
  let _ = folder.keep();
  *lock_unpoisoned(&INSTALLER) = Some(Installer {
    program,
    arguments,
    file: held,
  });
  Ok(())
}

/// Other programs of this user must not exchange the file while Windows asks for
/// administrator rights. As long as this handle is open, nobody can write, move or
/// delete it.
fn hold(file: &Path, content: &[u8]) -> std::io::Result<File> {
  const FILE_SHARE_READ: u32 = 1;
  let mut options = File::options();
  let mut held = options.read(true).share_mode(FILE_SHARE_READ).open(file)?;
  // Whatever happened before it was held.
  let mut found = Vec::with_capacity(content.len());
  held.read_to_end(&mut found)?;
  if found != content {
    return Err(std::io::Error::other("the update was changed on the disk"));
  }
  Ok(held)
}

/// Shows its progress without questions and starts the app at the end, like in 1.x.
fn msi(file: &Path) -> (PathBuf, OsString) {
  let mut arguments = OsString::from("/i \"");
  arguments.push(file);
  arguments.push("\" /passive /promptrestart AUTOLAUNCHAPP=True");
  (system("msiexec.exe"), arguments)
}

/// Not whatever has this name beside the app.
fn system(program: &str) -> PathBuf {
  let folder = std::env::var_os("SYSTEMROOT").unwrap_or("C:\\Windows".into());
  Path::new(&folder).join("System32").join(program)
}

fn setup(program: PathBuf) -> (PathBuf, OsString) {
  (program, "/P /R /UPDATE".into())
}

/// Called at the end of the process. Does nothing without an update.
pub fn start_installer() {
  let Some(installer) = lock_unpoisoned(&INSTALLER).take() else {
    return;
  };
  let started = std::env::current_exe().and_then(|app| {
    let start = start(installer, &app).spawn();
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
/// was when there is no new version to do that: after any code but 0 and 3010, which
/// msiexec gives when Windows has to restart. `||` does not look at the code of what
/// `start` has waited for. The paths are in variables that are expanded last, because
/// the shell would replace what looks like a variable in them.
fn start(installer: Installer, app: &Path) -> Command {
  const LINE: &str = concat!(
    r#"/d /v:on /s /c "start "" /wait "!HARDVIZ_INSTALLER!" !HARDVIZ_ARGUMENTS!"#,
    r#" & if !errorlevel! neq 0 if !errorlevel! neq 3010 start "" "!HARDVIZ_APP!"""#,
  );
  let mut command = Command::new(system("cmd.exe"));
  command
    .raw_arg(LINE)
    .env("HARDVIZ_INSTALLER", &installer.program)
    .env("HARDVIZ_ARGUMENTS", &installer.arguments)
    .env("HARDVIZ_APP", app)
    // The shell does not read it, but keeps it open until the installer has ended.
    .stdin(installer.file)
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
    let (program, arguments) = msi(file);
    assert!(program.is_file());
    let arguments = arguments.to_str().unwrap();
    let after = arguments.strip_prefix("/i \"C:\\a b\\new.msi\" ").unwrap();
    assert!(script.contains(after), "{after}");
    let arguments = setup(file.into()).1;
    let arguments = arguments.to_str().unwrap();
    assert!(script.contains(&format!("'{arguments}'")), "{arguments}");
  }

  #[test]
  fn nobody_can_exchange_the_file_while_it_is_held() {
    let folder = tempfile::tempdir().unwrap();
    let parent = folder.path().join("update");
    std::fs::create_dir(&parent).unwrap();
    let file = parent.join("new.msi");
    std::fs::write(&file, "checked").unwrap();
    hold(&file, b"something else").unwrap_err();

    let held = hold(&file, b"checked").unwrap();
    std::fs::write(&file, "exchanged").unwrap_err();
    std::fs::remove_file(&file).unwrap_err();
    std::fs::rename(&file, parent.join("away")).unwrap_err();
    std::fs::rename(&parent, folder.path().join("away")).unwrap_err();
    assert_eq!(std::fs::read(&file).unwrap(), b"checked");
    drop(held);
    std::fs::write(&file, "free again").unwrap();
  }

  #[test]
  fn the_app_starts_again_only_when_the_installer_fails() {
    let folder = tempfile::Builder::new().prefix("a b").tempdir().unwrap();
    let app = folder.path().join("the app.cmd");
    let started = folder.path().join("started");
    // `exit` closes the window that `start` opens for it.
    std::fs::write(&app, "@echo x> \"%~dp0started\"\r\n@exit\r\n").unwrap();
    // Held, like a setup.exe is when it starts.
    let downloads = folder.path().join("50 %OS% & more");
    std::fs::create_dir(&downloads).unwrap();
    let program = downloads.join("setup.exe");
    std::fs::copy(system("cmd.exe"), &program).unwrap();
    let content = std::fs::read(&program).unwrap();
    let run = |arguments: &str| {
      let installer = Installer {
        file: hold(&program, &content).unwrap(),
        program: program.clone(),
        arguments: arguments.into(),
      };
      start(installer, &app).status().unwrap();
    };
    run("/c exit 0");
    run("/c exit 3010");
    std::thread::sleep(std::time::Duration::from_secs(2));
    assert!(!started.exists());

    run("/c exit 3");
    for _ in 0..100 {
      if started.exists() {
        return;
      }
      std::thread::sleep(std::time::Duration::from_millis(100));
    }
    panic!("the app did not start again");
  }
}
