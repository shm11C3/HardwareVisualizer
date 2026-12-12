//! Real Linux hardware captures, rebuilt as a filesystem for provider tests.
//!
//! `scripts/diagnostics/capture-linux-dump.sh` records what the providers
//! read on one machine, and `scripts/diagnostics/linux-capture-to-fixture.mjs`
//! turns that into `testdata/captures/<machine>/`: a `capture.json` with the
//! sysfs and procfs files as text and their symlinks, plus the command
//! outputs under `commands/`. Paths with colons and symlinks stay inside the
//! JSON, so the fixture checks out on every platform. [`Capture::load`]
//! writes them back into a temporary directory, where a provider's real entry
//! reads them through its injected root.

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use tempfile::TempDir;

const CAPTURES: &str = concat!(
  env!("CARGO_MANIFEST_DIR"),
  "/src/infrastructure/providers/linux/testdata/captures"
);
const SCHEMA: &str = "hardwarevisualizer.linux-fixture.v1";

/// A Dell Inspiron 5405 laptop: Ryzen 4000 (Renoir) APU with `card1` as its
/// only DRM card, Wi-Fi as its only network interface, one NVMe disk and
/// two DDR4 SODIMMs, on EndeavourOS with kernel 7.3.
pub(crate) const DELL_INSPIRON_5405: &str = "dell-inspiron-5405-renoir";

#[derive(Deserialize)]
struct Fixture {
  schema: String,
  dev: Vec<String>,
  commands: BTreeMap<String, Command>,
  links: BTreeMap<String, String>,
  files: BTreeMap<String, String>,
}

/// One command the capture ran, with its output files relative to the
/// fixture directory.
#[derive(Deserialize)]
pub(crate) struct Command {
  pub(crate) argv: Vec<String>,
  pub(crate) status: String,
  pub(crate) exit_code: Option<i32>,
  stdout: Option<String>,
}

/// A capture written out under a temporary root: `sys/`, `proc/` and a `dev/`
/// holding an empty file for each name the capture saw in `/dev`.
pub(crate) struct Capture {
  _directory: TempDir,
  root: PathBuf,
  fixture_dir: PathBuf,
  commands: BTreeMap<String, Command>,
}

impl Capture {
  pub(crate) fn load(machine: &str) -> Self {
    let fixture_dir = Path::new(CAPTURES).join(machine);
    let json = fs::read_to_string(fixture_dir.join("capture.json"))
      .unwrap_or_else(|e| panic!("read the {machine} capture: {e}"));
    let fixture: Fixture = serde_json::from_str(&json)
      .unwrap_or_else(|e| panic!("parse the {machine} capture: {e}"));
    assert_eq!(fixture.schema, SCHEMA, "{machine} capture schema");

    let directory = TempDir::new().unwrap();
    let root = directory.path().canonicalize().unwrap();
    for (path, content) in &fixture.files {
      let path = root.join(path);
      fs::create_dir_all(path.parent().unwrap()).unwrap();
      fs::write(path, content).unwrap();
    }
    for (path, target) in &fixture.links {
      let path = root.join(path);
      fs::create_dir_all(path.parent().unwrap()).unwrap();
      symlink(target, path).unwrap();
    }
    let dev = root.join("dev");
    fs::create_dir_all(&dev).unwrap();
    for name in &fixture.dev {
      fs::write(dev.join(name), "").unwrap();
    }

    Self {
      _directory: directory,
      root,
      fixture_dir,
      commands: fixture.commands,
    }
  }

  /// The capture's `/sys`.
  pub(crate) fn sys(&self) -> PathBuf {
    self.root.join("sys")
  }

  /// The capture's `/dev`, as names only.
  pub(crate) fn dev(&self) -> PathBuf {
    self.root.join("dev")
  }

  /// A captured file under `/proc`, such as `meminfo`.
  pub(crate) fn proc(&self, name: &str) -> String {
    fs::read_to_string(self.root.join("proc").join(name)).unwrap()
  }

  /// The command the capture ran with exactly `argv`.
  pub(crate) fn command(&self, argv: &[&str]) -> Option<&Command> {
    self.commands.values().find(|command| command.argv == argv)
  }

  /// The standard output of the command run with exactly `argv`, when it
  /// ran and printed something.
  pub(crate) fn stdout(&self, argv: &[&str]) -> Option<String> {
    let file = self.command(argv)?.stdout.as_ref()?;
    Some(fs::read_to_string(self.fixture_dir.join(file)).unwrap())
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn the_capture_rebuilds_symlinks_that_resolve_inside_the_tree() {
    let capture = Capture::load(DELL_INSPIRON_5405);

    let card = capture.sys().join("class/drm/card1");
    assert!(
      fs::symlink_metadata(&card)
        .unwrap()
        .file_type()
        .is_symlink()
    );
    assert_eq!(
      fs::read_to_string(card.join("device/vendor")).unwrap(),
      "0x1002\n"
    );
    assert!(card.canonicalize().unwrap().starts_with(capture.sys()));
  }

  #[test]
  fn commands_are_found_by_their_argv() {
    let capture = Capture::load(DELL_INSPIRON_5405);

    let lspci = capture.command(&["lspci", "-vmm", "-D"]).unwrap();
    assert_eq!((lspci.status.as_str(), lspci.exit_code), ("ran", Some(0)));
    assert!(
      capture
        .stdout(&["lspci", "-vmm", "-D"])
        .unwrap()
        .contains("Slot:\t0000:03:00.0")
    );
    assert!(capture.command(&["lspci"]).is_none());
  }
}
