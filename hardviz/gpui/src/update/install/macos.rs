use std::{
  io::ErrorKind,
  path::{Path, PathBuf},
  process::Command,
};

use super::{Package, folder, run, write};

pub fn install(package: Package, content: &[u8]) -> Result<(), String> {
  let app = std::env::current_exe().map_err(|error| error.to_string())?;
  let Package::App = package;
  let bundle = Package::bundle(&app).ok_or("the app is in no bundle")?;
  let folder = folder()?;
  let new = unpack(content, &folder)?;
  match replace(bundle, &new) {
    Err(error) if error.kind() == ErrorKind::PermissionDenied => {
      let mut command = as_administrator(bundle, &new, folder.path());
      run(&mut command, &folder, |code| code == 0)
    }
    end => end.map_err(|error| format!("{}: {error}", bundle.display())),
  }
}

fn unpack(content: &[u8], folder: &tempfile::TempDir) -> Result<PathBuf, String> {
  let archive = write(folder, "update.tar.gz", content)?;
  let unpacked = folder.path().join("new");
  std::fs::create_dir(&unpacked).map_err(|error| error.to_string())?;
  let mut command = Command::new("/usr/bin/tar");
  command.arg("-xzf").arg(archive).arg("-C").arg(&unpacked);
  run(&mut command, folder, |code| code == 0)?;
  let entries = std::fs::read_dir(&unpacked).map_err(|error| error.to_string())?;
  let mut bundles = entries
    .filter_map(|entry| Some(entry.ok()?.path()))
    .filter(|path| path.extension().is_some_and(|name| name == "app"));
  bundles
    .next()
    .ok_or_else(|| "the update has no app".to_owned())
}

/// Puts the old one back when the new one does not get to its place.
fn replace(bundle: &Path, new: &Path) -> std::io::Result<()> {
  let parent = bundle.parent().unwrap_or(Path::new("/"));
  // On the same volume, where a folder is moved in one step.
  let beside = tempfile::Builder::new()
    .prefix(".hardviz-update-")
    .tempdir_in(parent)?;
  let ready = beside.path().join("new.app");
  let old = beside.path().join("old.app");
  let copied = Command::new("/bin/cp")
    .arg("-R")
    .arg(new)
    .arg(&ready)
    .status()?;
  if !copied.success() {
    return Err(std::io::Error::other("could not copy the new version"));
  }
  std::fs::rename(bundle, &old)?;
  if let Err(error) = std::fs::rename(&ready, bundle) {
    std::fs::rename(&old, bundle)?;
    return Err(error);
  }
  // Finder and the Dock look at the bundle again.
  let _ = std::fs::File::open(bundle)
    .and_then(|bundle| bundle.set_modified(std::time::SystemTime::now()));
  Ok(())
}

/// The same after the user has entered a password.
fn as_administrator(bundle: &Path, new: &Path, folder: &Path) -> Command {
  const SCRIPT: &str = r#"on run {bundle, new, old}
  set {bundle, new, old} to {quoted form of bundle, quoted form of new, quoted form of old}
  set move to "/bin/mv " & bundle & " " & old
  set take to "/bin/cp -R " & new & " " & bundle
  set restore to "(/bin/rm -rf " & bundle & "; /bin/mv " & old & " " & bundle & "; exit 1)"
  do shell script move & " && { " & take & " || " & restore & "; }" with administrator privileges
end run"#;
  let mut command = Command::new("/usr/bin/osascript");
  command
    .args(["-e", SCRIPT])
    .args([bundle, new, &folder.join("old.app")]);
  command
}

#[cfg(test)]
mod tests {
  use super::*;

  fn bundle(folder: &Path, version: &str) -> PathBuf {
    let bundle = folder.join("Hardware.app");
    std::fs::create_dir_all(bundle.join("Contents")).unwrap();
    std::fs::write(bundle.join("Contents/version"), version).unwrap();
    bundle
  }

  #[test]
  fn the_bundle_is_replaced_by_the_one_in_the_archive() {
    let [source, target] = [(); 2].map(|()| folder().unwrap());
    bundle(source.path(), "new");
    let archive = source.path().join("archive");
    let packed = Command::new("/usr/bin/tar")
      .arg("-czf")
      .arg(&archive)
      .arg("-C")
      .arg(source.path())
      .arg("Hardware.app")
      .status();
    assert!(packed.unwrap().success());
    let installed = bundle(target.path(), "old");
    std::fs::write(installed.join("Contents/only-in-the-old-one"), "").unwrap();

    let work = folder().unwrap();
    let new = unpack(&std::fs::read(&archive).unwrap(), &work).unwrap();
    replace(&installed, &new).unwrap();
    let version = std::fs::read_to_string(installed.join("Contents/version"));
    assert_eq!(version.unwrap(), "new");
    assert!(!installed.join("Contents/only-in-the-old-one").exists());
    assert_eq!(std::fs::read_dir(target.path()).unwrap().count(), 1);

    replace(&installed, &work.path().join("missing")).unwrap_err();
    assert!(installed.join("Contents/version").exists());
    assert!(unpack(b"no archive", &folder().unwrap()).is_err());
  }

  /// Without the password, which nobody can enter here.
  #[test]
  fn the_script_for_the_administrator_is_correct() {
    let folder = folder().unwrap();
    let installed = bundle(folder.path(), "old");
    let new = bundle(&folder.path().join("it's new"), "new");
    let command = as_administrator(&installed, &new, folder.path());
    let mut arguments: Vec<_> = command.get_args().map(ToOwned::to_owned).collect();
    let script = arguments[1].to_str().unwrap();
    let script = script.replace("with administrator privileges", "");
    arguments[1] = script.into();
    let mut command = Command::new(command.get_program());
    run(command.args(arguments), &folder, |code| code == 0).unwrap();
    let version = std::fs::read_to_string(installed.join("Contents/version"));
    assert_eq!(version.unwrap(), "new");
  }
}
