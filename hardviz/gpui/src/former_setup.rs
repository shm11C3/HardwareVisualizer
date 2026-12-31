//! Removes what `setup.exe`, the second installer of 1.x, has installed for this user,
//! after the MSI has installed the app (#3531). Settings and history are in another
//! folder.
//!
//! It does not start the uninstaller. That one would forget that the app starts with the
//! system, and an MSI that was started as administrator would run a file with these
//! rights that any program of the user can exchange.

use std::{
  fs, io,
  path::{Path, PathBuf},
  time::{Duration, Instant},
};

use windows_registry::{CURRENT_USER, Key, LOCAL_MACHINE};

/// The MSI starts the app with it, see `replace-setup.wxs`.
const MODE: &str = "--replace-setup";

const EXECUTABLE: &str = "hardware-visualizer.exe";
/// The same in every version of 1.x. The folder can also hold the log files.
const OTHER_FILES: [&str; 5] = [
  "LICENSE",
  "LICENSE_INFORMATION.md",
  "MIT-pre-relicense.txt",
  "THIRD_PARTY_NOTICES.md",
  UNINSTALLER,
];
const UNINSTALLER: &str = "uninstall.exe";

const NAME: &str = "HardwareVisualizer";
const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
/// What "Installed apps" of Windows shows.
const ENTRY: &str =
  r"Software\Microsoft\Windows\CurrentVersion\Uninstall\HardwareVisualizer";
/// The MSI has values of its own in it.
const PRODUCT: &str = r"Software\HardwareVisualizer\HardwareVisualizer";

/// How long an app that was just ended can keep its file.
const FILE_WAIT: Duration = Duration::from_secs(10);

/// For the user who runs the MSI (`user`), and for the entry that starts the app with the
/// system for every user (`machine`), which takes the rights of the MSI.
pub fn handle(arguments: &[String]) -> Option<i32> {
  let [mode, scope] = arguments else {
    return None;
  };
  if mode != MODE {
    return None;
  }
  let done = std::env::current_exe()
    .map_err(|error| error.to_string())
    .and_then(|app| match scope.as_str() {
      "user" => {
        crate::logging::init(crate::folders::Folders::of_this_user().map(|f| f.logs));
        replace(CURRENT_USER, &app)
      }
      "machine" => {
        move_autostart(LOCAL_MACHINE, None, &app).map_err(|error| error.to_string())
      }
      _ => Err(format!("unknown scope: {scope}")),
    });
  Some(match done {
    Ok(()) => 0,
    Err(error) => {
      tracing::warn!(%error, "could not remove what setup.exe has installed");
      1
    }
  })
}

/// For what the MSI could not remove, and for the other users of this PC.
pub fn remove_at_start() {
  let Ok(app) = std::env::current_exe() else {
    return;
  };
  let former = former_folder(CURRENT_USER);
  if former.is_none_or(|folder| is_same(app.parent(), &folder))
    || !is_from_msi(CURRENT_USER, &app)
  {
    return;
  }
  if let Err(error) = replace(CURRENT_USER, &app) {
    tracing::warn!(%error, "could not remove what setup.exe has installed");
  }
}

/// A build of a developer must not remove the installed app.
fn is_from_msi(user: &Key, app: &Path) -> bool {
  let program_files = std::env::var_os("ProgramFiles").map(PathBuf::from);
  let chosen = user
    .open(PRODUCT)
    .and_then(|key| key.get_string("InstallDir"));
  program_files.is_some_and(|folder| is_same(app.parent(), &folder.join(NAME)))
    || chosen.is_ok_and(|folder| is_same(app.parent(), Path::new(&folder)))
}

fn is_same(folder: Option<&Path>, other: &Path) -> bool {
  // Without the separator that the MSI writes at the end.
  let other: PathBuf = other.components().collect();
  folder.is_some_and(|folder| folder.as_os_str().eq_ignore_ascii_case(&other))
}

/// Windows can write a path with short names, such as `RUNNER~1`.
fn is_same_file(one: &Path, other: &Path) -> bool {
  let whole = |path: &Path| fs::canonicalize(path).unwrap_or_else(|_| path.to_owned());
  whole(one).as_os_str().eq_ignore_ascii_case(whole(other))
}

/// The entry in "Installed apps" goes last. While it is there, the next start tries
/// again.
fn replace(user: &Key, app: &Path) -> Result<(), String> {
  let Some(folder) = former_folder(user) else {
    return Ok(());
  };
  let former = folder.join(EXECUTABLE);
  move_autostart(user, Some(&former), app).map_err(|error| error.to_string())?;
  if has_raised_rights() {
    return Err("this is left to a start without administrator rights".to_owned());
  }
  let (from, to) = (former.clone(), app.to_path_buf());
  // COM is set up for a thread, and that of the window needs it in another way.
  let moved = std::thread::spawn(move || shortcuts::replace(&from, &to)).join();
  if !matches!(moved, Ok(Ok(()))) {
    tracing::warn!(?moved, "could not replace every shortcut");
  }
  // The user can choose the same folder for the MSI, which has then replaced the files.
  let is_shared = is_same(app.parent(), &folder);
  if !is_shared {
    end(&former);
    delete(&former).map_err(|error| format!("{}: {error}", former.display()))?;
  }
  for file in OTHER_FILES {
    if is_shared && file != UNINSTALLER {
      continue;
    }
    if let Err(error) = delete(&folder.join(file)) {
      tracing::warn!(%error, file, "could not delete a file of setup.exe");
    }
  }
  // Fails while something else is in it, such as the log files.
  let _ = fs::remove_dir(&folder);
  forget(user).map_err(|error| error.to_string())?;
  tracing::info!(folder = %folder.display(), "removed what setup.exe had installed");
  Ok(())
}

/// The user agreed to rights that their other programs do not have. The registry of the
/// user names the folder, so any of these programs could have files of others deleted.
fn has_raised_rights() -> bool {
  use windows::Win32::{
    Foundation::{CloseHandle, HANDLE},
    Security::{
      GetTokenInformation, TOKEN_ELEVATION_TYPE, TOKEN_QUERY, TokenElevationType,
      TokenElevationTypeFull,
    },
    System::Threading::{GetCurrentProcess, OpenProcessToken},
  };

  let mut token = HANDLE::default();
  let mut kind = TOKEN_ELEVATION_TYPE::default();
  let mut length = 0;
  // SAFETY: every pointer is valid for its call, and the handle is closed once.
  let read = unsafe {
    OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).and_then(|()| {
      let read = GetTokenInformation(
        token,
        TokenElevationType,
        Some((&raw mut kind).cast()),
        size_of::<TOKEN_ELEVATION_TYPE>() as u32,
        &mut length,
      );
      let _ = CloseHandle(token);
      read
    })
  };
  read.is_err() || kind == TokenElevationTypeFull
}

fn former_folder(user: &Key) -> Option<PathBuf> {
  let location = user.open(ENTRY).ok()?.get_string("InstallLocation").ok()?;
  let folder = PathBuf::from(location.trim_matches('"'));
  folder.is_absolute().then_some(folder)
}

/// Whether the user has turned the entry off in Task Manager is kept elsewhere, and
/// stays. Without `from` the entry can name any other installation, because Windows
/// starts only one app of this name.
fn move_autostart(
  root: &Key,
  from: Option<&Path>,
  to: &Path,
) -> windows_registry::Result<()> {
  let Ok(command) = root.open(RUN).and_then(|key| key.get_string(NAME)) else {
    return Ok(());
  };
  let Some(moved) = moved_command(&command, from, to) else {
    return Ok(());
  };
  root
    .options()
    .write()
    .open(RUN)
    .and_then(|key| key.set_string(NAME, &moved))
}

/// 1.x has not put its path in quotes, which the one in Program Files needs.
fn moved_command(command: &str, from: Option<&Path>, to: &Path) -> Option<String> {
  let end = command.to_ascii_lowercase().find(EXECUTABLE)? + EXECUTABLE.len();
  let (program, arguments) = command.split_at(end);
  let program = Path::new(program.trim_start_matches('"'));
  let is_former = match from {
    Some(from) => program.as_os_str().eq_ignore_ascii_case(from),
    None => !program.as_os_str().eq_ignore_ascii_case(to),
  };
  let arguments = arguments.trim_start_matches('"');
  is_former.then(|| format!("\"{}\"{arguments}", to.display()))
}

/// In the tray it would take over the start of the new version.
fn end(app: &Path) {
  let Ok(mut system) = sysinfo::System::new() else {
    return;
  };
  system.refresh_processes(sysinfo::ProcessesToUpdate::All, true);
  for process in system.processes().values() {
    let is_former = process.exe().is_some_and(|exe| is_same_file(exe, app));
    if is_former {
      process.kill();
    }
  }
}

fn delete(file: &Path) -> io::Result<()> {
  let started = Instant::now();
  loop {
    match fs::remove_file(file) {
      Err(error)
        if error.kind() != io::ErrorKind::NotFound && started.elapsed() < FILE_WAIT =>
      {
        std::thread::sleep(Duration::from_millis(200));
      }
      Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
      _ => return Ok(()),
    }
  }
}

/// The folder also has to go, because the MSI would offer it for its next installation.
fn forget(user: &Key) -> windows_registry::Result<()> {
  if let Ok(product) = user.options().write().open(PRODUCT) {
    let _ = product.remove_value("");
    let _ = product.remove_value("Installer Language");
  }
  user.remove_tree(ENTRY)
}

mod shortcuts {
  use std::{
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
  };

  use windows::{
    Win32::{
      System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
        CoTaskMemFree, CoUninitialize, IPersistFile, STGM_READWRITE,
      },
      UI::Shell::{
        FOLDERID_Desktop, FOLDERID_Programs, FOLDERID_RoamingAppData, FOLDERID_Startup,
        IShellLinkW, KF_FLAG_DEFAULT, SHGetKnownFolderPath, SLGP_RAWPATH, ShellLink,
      },
    },
    core::{GUID, HSTRING, Interface, Result},
  };

  use super::NAME;

  const PINNED: &str = r"Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar";

  /// The MSI adds its own shortcuts for every user, so those of `setup.exe` go. Those
  /// that the user has made or pinned stay and start the new version.
  pub fn replace(from: &Path, to: &Path) -> Result<()> {
    // SAFETY: this thread is new and ends with the call.
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()? };
    let done = in_folders(from, to);
    // SAFETY: every object of `in_folders` is gone.
    unsafe { CoUninitialize() };
    done
  }

  fn in_folders(from: &Path, to: &Path) -> Result<()> {
    let programs = known(&FOLDERID_Programs)?;
    let own = programs.join(NAME);
    let folders = [
      (own.clone(), true),
      (programs, true),
      (known(&FOLDERID_Desktop)?, true),
      (known(&FOLDERID_Startup)?, false),
      (known(&FOLDERID_RoamingAppData)?.join(PINNED), false),
    ];
    for (folder, has_those_of_setup) in folders {
      for entry in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
        let file = entry.path();
        let ending = file.extension().unwrap_or_default();
        if !ending.eq_ignore_ascii_case("lnk") {
          continue;
        }
        let is_of_setup =
          has_those_of_setup && file.file_stem().is_some_and(|name| name == NAME);
        if let Err(error) = change(&file, from, to, is_of_setup) {
          tracing::warn!(%error, file = %file.display(), "could not replace a shortcut");
        }
      }
    }
    // Fails unless it is empty.
    let _ = std::fs::remove_dir(&own);
    Ok(())
  }

  pub(super) fn change(file: &Path, from: &Path, to: &Path, delete: bool) -> Result<()> {
    let path = HSTRING::from(file);
    // SAFETY: COM is set up, and every pointer is valid for its call.
    unsafe {
      let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
      let saved: IPersistFile = link.cast()?;
      saved.Load(&path, STGM_READWRITE)?;
      if !super::is_same_file(&target(&link)?, from) {
        return Ok(());
      }
      if delete {
        // Windows closes the file with the last object that has loaded it.
        drop((link, saved));
        return Ok(std::fs::remove_file(file)?);
      }
      link.SetPath(&HSTRING::from(to))?;
      link.SetWorkingDirectory(&HSTRING::from(to.parent().unwrap_or(to)))?;
      saved.Save(&path, true)
    }
  }

  pub(super) fn target(link: &IShellLinkW) -> Result<PathBuf> {
    let mut path = [0; 1024];
    // SAFETY: the call writes at most as many characters as the buffer has.
    unsafe { link.GetPath(&mut path, std::ptr::null_mut(), SLGP_RAWPATH.0 as u32)? };
    let length = path.iter().position(|c| *c == 0).unwrap_or(path.len());
    Ok(std::ffi::OsString::from_wide(&path[..length]).into())
  }

  fn known(folder: &GUID) -> Result<PathBuf> {
    // SAFETY: the text is copied before it is freed, once.
    unsafe {
      let path = SHGetKnownFolderPath(folder, KF_FLAG_DEFAULT, None)?;
      let copy = std::ffi::OsString::from_wide(path.as_wide());
      CoTaskMemFree(Some(path.as_ptr().cast()));
      Ok(copy.into())
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  /// A key that stands for the registry of a user.
  struct User(String);

  impl User {
    fn new(name: &str) -> (Self, Key) {
      let path = format!(r"Software\hardviz-test\{name}-{}", std::process::id());
      let key = CURRENT_USER.create(&path).unwrap();
      (Self(path), key)
    }
  }

  impl Drop for User {
    fn drop(&mut self) {
      let _ = CURRENT_USER.remove_tree(&self.0);
    }
  }

  fn install(user: &Key, folder: &Path) -> PathBuf {
    for file in OTHER_FILES.into_iter().chain([EXECUTABLE]) {
      fs::write(folder.join(file), "").unwrap();
    }
    let entry = user.create(ENTRY).unwrap();
    let location = format!("\"{}\"", folder.display());
    entry.set_string("InstallLocation", &location).unwrap();
    let product = user.create(PRODUCT).unwrap();
    product
      .set_string("", folder.display().to_string())
      .unwrap();
    product
      .set_string("InstallDir", r"C:\Program Files\HardwareVisualizer\")
      .unwrap();
    folder.join(EXECUTABLE)
  }

  #[test]
  fn the_installation_of_setup_goes_and_the_rest_stays() {
    let (_guard, user) = User::new("replace");
    let folder = tempfile::tempdir().unwrap();
    let former = install(&user, folder.path());
    fs::create_dir(folder.path().join("logs")).unwrap();
    let run = user.create(RUN).unwrap();
    run
      .set_string(NAME, format!("{} --autostart", former.display()))
      .unwrap();
    let app = Path::new(r"C:\Program Files\HardwareVisualizer\hardware-visualizer.exe");

    replace(&user, app).unwrap();

    let left: Vec<_> = fs::read_dir(folder.path()).unwrap().flatten().collect();
    assert_eq!(left.len(), 1, "{left:?}");
    assert!(user.open(ENTRY).is_err());
    let product = user.open(PRODUCT).unwrap();
    assert!(product.get_string("").is_err());
    assert!(product.get_string("InstallDir").is_ok());
    assert_eq!(
      run.get_string(NAME).unwrap(),
      format!("\"{}\" --autostart", app.display())
    );
    // There is nothing left to do.
    replace(&user, app).unwrap();
  }

  #[test]
  fn an_app_that_cannot_be_deleted_is_tried_again() {
    let (_guard, user) = User::new("locked");
    let folder = tempfile::tempdir().unwrap();
    let former = install(&user, folder.path());
    // `remove_file` refuses a folder in every version of Windows.
    fs::remove_file(&former).unwrap();
    fs::create_dir(&former).unwrap();
    assert!(replace(&user, Path::new(r"C:\new\hardware-visualizer.exe")).is_err());
    assert!(user.open(ENTRY).is_ok());
    assert!(folder.path().join(UNINSTALLER).is_file());
  }

  #[test]
  fn the_files_of_the_msi_stay_in_a_shared_folder() {
    let (_guard, user) = User::new("shared");
    let folder = tempfile::tempdir().unwrap();
    let app = install(&user, folder.path());
    replace(&user, &app).unwrap();
    let left = fs::read_dir(folder.path()).unwrap().count();
    assert_eq!(left, OTHER_FILES.len());
    assert!(!folder.path().join(UNINSTALLER).exists());
    assert!(user.open(ENTRY).is_err());
  }

  #[test]
  fn only_the_copy_of_the_msi_removes_the_other_one() {
    let (_guard, user) = User::new("msi");
    let key = user.create(PRODUCT).unwrap();
    key.set_string("InstallDir", r"D:\Apps\HV\").unwrap();
    let is_from_msi = |app: &str| is_from_msi(&user, Path::new(app));
    assert!(is_from_msi(r"d:\apps\hv\hardware-visualizer.exe"));
    assert!(is_from_msi(
      r"C:\Program Files\HardwareVisualizer\hardware-visualizer.exe"
    ));
    assert!(!is_from_msi(r"C:\code\target\debug\hardviz-gpui.exe"));
  }

  #[test]
  fn an_entry_for_another_program_is_not_changed() {
    let from =
      Path::new(r"C:\Users\Zoë\AppData\Local\HardwareVisualizer").join(EXECUTABLE);
    let to = Path::new(r"C:\Program Files\HardwareVisualizer\hardware-visualizer.exe");
    let moved = |command: &str| moved_command(command, Some(&from), to);
    let quoted = format!("\"{}\"", to.display());
    assert_eq!(moved(&from.display().to_string()), Some(quoted.clone()));
    assert_eq!(
      moved(&format!("\"{}\" --autostart", from.display())),
      Some(format!("{quoted} --autostart"))
    );
    assert_eq!(moved(r"D:\portable\hardware-visualizer.exe"), None);
    assert_eq!(moved(r"C:\Windows\notepad.exe"), None);
    assert_eq!(moved_command(&quoted, None, to), None);
    let machine = moved_command(&from.display().to_string(), None, to);
    assert_eq!(machine, Some(quoted));
  }

  #[test]
  fn a_shortcut_of_the_user_starts_the_new_version() {
    use windows::{
      Win32::{
        System::Com::{
          CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance,
          CoInitializeEx, IPersistFile, STGM_READ,
        },
        UI::Shell::{IShellLinkW, ShellLink},
      },
      core::{HSTRING, Interface},
    };

    let folder = tempfile::tempdir().unwrap();
    let from = folder.path().join(EXECUTABLE);
    fs::write(&from, "").unwrap();
    let to = Path::new(r"C:\new").join(EXECUTABLE);
    let file = folder.path().join("mine.lnk");
    // SAFETY: the thread of a test ends with it, and every pointer is valid.
    let targets = unsafe {
      CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().unwrap();
      let link: IShellLinkW =
        CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
      link.SetPath(&HSTRING::from(from.as_path())).unwrap();
      let saved: IPersistFile = link.cast().unwrap();
      saved.Save(&HSTRING::from(file.as_path()), true).unwrap();
      drop((link, saved));
      [Path::new(r"C:\other.exe"), &from].map(|former| {
        shortcuts::change(&file, former, &to, false).unwrap();
        let link: IShellLinkW =
          CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
        let saved: IPersistFile = link.cast().unwrap();
        saved
          .Load(&HSTRING::from(file.as_path()), STGM_READ)
          .unwrap();
        shortcuts::target(&link).unwrap()
      })
    };
    assert!(is_same_file(&targets[0], &from), "{targets:?}");
    assert_eq!(targets[1], to);
    shortcuts::change(&file, &to, &to, true).unwrap();
    assert!(!file.exists());
  }
}
