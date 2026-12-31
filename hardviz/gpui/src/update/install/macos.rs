use std::{cell::Cell, io::ErrorKind, path::Path, process::Command};

use hardviz_core::external_component_setup::sha256_hex;

use super::{Package, folder, run, write};

pub fn install(package: Package, content: &[u8]) -> Result<(), String> {
  let app = std::env::current_exe().map_err(|error| error.to_string())?;
  let Package::App = package;
  let bundle = Package::bundle(&app).ok_or("the app is in no bundle")?;
  let folder = folder()?;
  let archive = write(&folder, "update.tar.gz", content)?;
  let digest = sha256_hex(content);
  let arguments = [bundle, &archive, Path::new(&digest)];
  let is_denied = Cell::new(false);
  let end = run(&mut as_user(arguments), &folder, |code| {
    is_denied.set(code == DENIED);
    code == 0
  });
  if is_denied.get() && !is_read_only(bundle) {
    return run(&mut as_administrator(arguments), &folder, |code| code == 0);
  }
  end
}

/// As on the disk image of the app, or where macOS runs a downloaded app that was not
/// moved to Applications. An administrator cannot write there either.
fn is_read_only(bundle: &Path) -> bool {
  let parent = bundle.parent().unwrap_or(Path::new("/"));
  let file = tempfile::tempfile_in(parent);
  file.is_err_and(|error| error.kind() == ErrorKind::ReadOnlyFilesystem)
}

/// The exit code of [`REPLACE`] when it may not change the folder of the app. Nothing
/// has changed then.
const DENIED: i32 = 77;

/// The arguments are the installed app, the archive and its digest. Other programs of
/// the user can change the archive, so root uses a copy of its own. The versions are
/// exchanged beside the app, on the same volume, where a folder is moved in one step.
const REPLACE: &str = r#"set -e
checked=$(mktemp -d /tmp/hardviz-update-XXXXXX)
trap 'rm -rf "$checked"' EXIT
cp "$2" "$checked/update.tar.gz"
echo "$3  $checked/update.tar.gz" | shasum -a 256 -c -
beside=$(mktemp -d "$(dirname "$1")/.hardviz-update-XXXXXX") || exit 77
if ! { mkdir "$beside/new" && tar -xzof "$checked/update.tar.gz" -C "$beside/new"; }; then
  rm -rf "$beside"
  exit 1
fi
if ! mv "$1" "$beside/old.app"; then
  rm -rf "$beside"
  exit 77
fi
if ! mv "$beside/new/"*.app "$1"; then
  # Without a way back, the old version stays where it is.
  mv "$beside/old.app" "$1" || {
    echo "The old version is in $beside" >&2
    exit 1
  }
  rm -rf "$beside"
  exit 1
fi
rm -rf "$beside" || true
# Finder and the Dock look at the app again.
touch "$1"
"#;

fn as_user(arguments: [&Path; 3]) -> Command {
  let mut command = Command::new("/bin/sh");
  command
    .args(["-c", REPLACE, "sh"])
    .args(arguments)
    // The programs of the system, like for the administrator.
    .env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin");
  command
}

/// The same after the user has entered a password.
fn as_administrator(arguments: [&Path; 3]) -> Command {
  const SCRIPT: &str = r#"on run theArguments
  set theCommand to "/bin/sh -c"
  repeat with theArgument in theArguments
    set theCommand to theCommand & " " & quoted form of theArgument
  end repeat
  do shell script theCommand with administrator privileges
end run"#;
  let mut command = Command::new("/usr/bin/osascript");
  command.args(["-e", SCRIPT, REPLACE, "sh"]).args(arguments);
  command
}

#[cfg(test)]
mod tests {
  use std::{os::unix::fs::PermissionsExt, path::PathBuf};

  use super::*;

  struct Update {
    folder: tempfile::TempDir,
    installed: PathBuf,
    archive: PathBuf,
    digest: String,
  }

  impl Update {
    fn new() -> Self {
      let folder = folder().unwrap();
      let new = bundle(&folder.path().join("new"), "new");
      let archive = folder.path().join("it's packed");
      let packed = Command::new("/usr/bin/tar")
        .arg("-czf")
        .arg(&archive)
        .arg("-C")
        .arg(new.parent().unwrap())
        .arg("Hardware.app")
        .status();
      assert!(packed.unwrap().success());
      let installed = bundle(&folder.path().join("the user's"), "old");
      std::fs::write(installed.join("only-in-the-old-one"), "").unwrap();
      let digest = sha256_hex(&std::fs::read(&archive).unwrap());
      Self {
        folder,
        installed,
        archive,
        digest,
      }
    }

    fn arguments(&self) -> [&Path; 3] {
      [&self.installed, &self.archive, Path::new(&self.digest)]
    }

    fn run(&self, command: &mut Command) -> Result<(), String> {
      run(command, &self.folder, |code| code == 0)
    }

    fn version(&self) -> String {
      std::fs::read_to_string(self.installed.join("version")).unwrap()
    }

    /// Nothing is left beside the app.
    fn is_alone(&self) -> bool {
      let folder = std::fs::read_dir(self.installed.parent().unwrap());
      folder.unwrap().count() == 1
    }
  }

  fn bundle(folder: &Path, version: &str) -> PathBuf {
    let bundle = folder.join("Hardware.app");
    std::fs::create_dir_all(&bundle).unwrap();
    std::fs::write(bundle.join("version"), version).unwrap();
    bundle
  }

  #[test]
  fn the_app_is_replaced_by_the_one_in_the_archive() {
    let update = Update::new();
    update.run(&mut as_user(update.arguments())).unwrap();
    assert_eq!(update.version(), "new");
    assert!(!update.installed.join("only-in-the-old-one").exists());
    assert!(update.is_alone());
  }

  #[test]
  fn an_archive_that_was_exchanged_is_not_installed() {
    let update = Update::new();
    std::fs::write(&update.archive, "exchanged").unwrap();
    let error = update.run(&mut as_user(update.arguments())).unwrap_err();
    assert!(error.contains("FAILED"), "{error}");
    assert_eq!(update.version(), "old");
    assert!(update.is_alone());
  }

  /// Without the password, which nobody can enter here.
  #[test]
  fn the_administrator_gets_the_same_commands() {
    let update = Update::new();
    let command = as_administrator(update.arguments());
    let mut arguments: Vec<_> = command.get_args().map(ToOwned::to_owned).collect();
    let script = arguments[1].to_str().unwrap();
    let script = script.replace("with administrator privileges", "");
    arguments[1] = script.into();
    let mut command = Command::new(command.get_program());
    update.run(command.args(arguments)).unwrap();
    assert_eq!(update.version(), "new");
  }

  #[test]
  fn a_folder_that_the_user_may_not_change_needs_the_administrator() {
    let update = Update::new();
    let folder = update.installed.parent().unwrap();
    let allow = |mode| {
      std::fs::set_permissions(folder, PermissionsExt::from_mode(mode)).unwrap();
    };
    allow(0o555);
    let status = as_user(update.arguments()).status().unwrap();
    allow(0o755);
    assert_eq!(status.code(), Some(DENIED));
    assert_eq!(update.version(), "old");
    assert!(update.is_alone());
  }

  #[test]
  fn the_old_version_is_never_lost() {
    let update = Update::new();
    // A program that moves only to the places that match.
    let run = |places: &str| {
      let programs = update.folder.path().join("programs");
      std::fs::create_dir_all(&programs).unwrap();
      let program = programs.join("mv");
      let script = format!(
        "#!/bin/sh\ncase \"$1 $2\" in {places}) exec /bin/mv \"$@\";; esac\nexit 1\n"
      );
      std::fs::write(&program, script).unwrap();
      std::fs::set_permissions(&program, PermissionsExt::from_mode(0o755)).unwrap();
      let path = format!("{}:/usr/bin:/bin", programs.display());
      let mut command = as_user(update.arguments());
      update.run(command.env("PATH", path)).unwrap_err()
    };
    run("*old.app*");
    assert_eq!(update.version(), "old");
    assert!(update.is_alone());

    let error = run("*/old.app");
    let (_, beside) = error.split_once("The old version is in ").unwrap();
    let kept = Path::new(beside).join("old.app/version");
    assert_eq!(std::fs::read_to_string(kept).unwrap(), "old");
  }
}
