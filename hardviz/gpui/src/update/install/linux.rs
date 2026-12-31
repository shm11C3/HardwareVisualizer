use std::{
  io::Write,
  path::{Path, PathBuf},
  process::Command,
};

use super::{Package, folder, run, write};
use crate::update::package::app_image;

pub fn install(package: Package, content: &[u8]) -> Result<(), String> {
  let (name, installer): (_, &[&str]) = match package {
    Package::AppImage => {
      let app = std::env::current_exe().map_err(|error| error.to_string())?;
      let file = app_image(&app).ok_or("the AppImage is unknown")?;
      return replace(&file, content);
    }
    // Not `dpkg` and `rpm`, which do not install what the new version needs in
    // addition.
    Package::Deb => ("update.deb", &["apt-get", "install", "-y"]),
    Package::Rpm => {
      let system = std::fs::read_to_string("/etc/os-release").unwrap_or_default();
      ("update.rpm", rpm_installer(&system))
    }
  };
  let folder = folder()?;
  let file = write(&folder, name, content)?;
  let mut command = Command::new("pkexec");
  command.args(installer).arg(file);
  run(&mut command, &folder, |code| is_success(installer[0], code))
}

fn rpm_installer(system: &str) -> &'static [&'static str] {
  let ids = system
    .lines()
    .filter_map(|line| line.strip_prefix("ID=").or(line.strip_prefix("ID_LIKE=")));
  if ids.into_iter().any(|ids| ids.contains("suse")) {
    // The package has no signature of its own. That of the update was checked.
    &[
      "zypper",
      "--non-interactive",
      "install",
      "--allow-unsigned-rpm",
    ]
  } else {
    &["dnf", "install", "-y"]
  }
}

/// zypper installs and then has a remark: a restart is due (102, 103), a repository
/// could not be reached (106), or a script of a package failed (107).
fn is_success(program: &str, code: i32) -> bool {
  code == 0 || program == "zypper" && matches!(code, 102 | 103 | 106 | 107)
}

/// The running app keeps the old file open, and there is no moment without a whole
/// file.
fn replace(file: &Path, content: &[u8]) -> Result<(), String> {
  let replace = || {
    // Not a link in its place.
    let file = file.canonicalize()?;
    let folder = file.parent().unwrap_or(Path::new("/"));
    let mut new = tempfile::NamedTempFile::new_in(folder)?;
    new.write_all(content)?;
    let permissions = file.metadata()?.permissions();
    new.as_file().set_permissions(permissions)?;
    new.as_file().sync_all()?;
    new.persist(&file)?;
    Ok(())
  };
  replace().map_err(|error: std::io::Error| format!("{}: {error}", file.display()))
}

pub fn path_to_start() -> Option<PathBuf> {
  let app = std::env::current_exe().ok()?;
  // What an AppImage contains is gone as soon as it ends.
  Some(app_image(&app).unwrap_or(app))
}

#[cfg(test)]
mod tests {
  use std::os::unix::fs::PermissionsExt;

  use super::*;

  #[test]
  fn each_distribution_has_its_installer() {
    let installer = |system| rpm_installer(system)[0];
    assert_eq!(installer("NAME=Fedora\nID=fedora\n"), "dnf");
    assert_eq!(installer("ID=rhel\nID_LIKE=\"fedora\"\n"), "dnf");
    assert_eq!(installer(""), "dnf");
    assert_eq!(installer("ID=\"opensuse-tumbleweed\"\n"), "zypper");
    assert_eq!(installer("ID=x\nID_LIKE=\"suse opensuse\"\n"), "zypper");
  }

  #[test]
  fn a_remark_of_zypper_is_no_failure() {
    for code in [0, 102, 103, 106, 107] {
      assert!(is_success("zypper", code), "{code}");
      assert_eq!(is_success("dnf", code), code == 0, "{code}");
    }
    for code in [1, 4, 8, 104, 126, 127] {
      assert!(!is_success("zypper", code), "{code}");
    }
  }

  #[test]
  fn a_failure_tells_the_last_lines_of_the_installer() {
    let folder = folder().unwrap();
    let shell = |script: &str| {
      let mut command = Command::new("sh");
      run(command.args(["-c", script]), &folder, |code| code == 0)
    };
    assert_eq!(shell("echo fine"), Ok(()));
    let error = shell("seq 9; echo; echo 'E: broken' >&2; exit 100").unwrap_err();
    assert_eq!(error, "exit status: 100\n6\n7\n8\n9\nE: broken");
    let error = run(&mut Command::new("/no/such"), &folder, |_| true).unwrap_err();
    assert!(error.starts_with("/no/such: "), "{error}");
  }

  #[test]
  fn an_app_image_is_replaced_where_it_is() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("Hardware.AppImage");
    let link = folder.path().join("link");
    std::fs::write(&file, "old").unwrap();
    std::fs::set_permissions(&file, PermissionsExt::from_mode(0o750)).unwrap();
    std::os::unix::fs::symlink(&file, &link).unwrap();

    replace(&link, b"new").unwrap();
    assert_eq!(std::fs::read(&file).unwrap(), b"new");
    let mode = file.metadata().unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o750);
    assert!(link.is_symlink());
    assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 2);

    let missing = folder.path().join("missing");
    assert!(replace(&missing, b"new").is_err());
    assert!(!missing.exists());
  }
}
