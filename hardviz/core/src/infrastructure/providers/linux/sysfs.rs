//! Generic sysfs link and identity checks shared by the Linux providers that
//! qualify an already-bound kernel endpoint before reading it.

use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::sync::OnceLock;

/// Boot-immutable Linux DMI baseboard/system identity read once from
/// `/sys/class/dmi/id`. Caching this avoids opening and reading several sysfs
/// files on every 1 Hz collector tick across unsupported boards.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LinuxDmiBoardIdentity {
  pub(crate) sys_vendor: Option<String>,
  pub(crate) board_vendor: Option<String>,
  pub(crate) board_name: Option<String>,
}

impl LinuxDmiBoardIdentity {
  pub(crate) fn read_from(dmi: &Path) -> Self {
    Self {
      sys_vendor: read_dmi_attribute(dmi, "sys_vendor"),
      board_vendor: read_dmi_attribute(dmi, "board_vendor"),
      board_name: read_dmi_attribute(dmi, "board_name"),
    }
  }
}

fn read_dmi_attribute(dmi: &Path, name: &str) -> Option<String> {
  let raw = fs::read_to_string(dmi.join(name)).ok()?;
  let trimmed = raw.trim_end_matches(['\r', '\n']);
  (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

pub(crate) fn system_dmi_board_identity() -> &'static LinuxDmiBoardIdentity {
  static IDENTITY: OnceLock<LinuxDmiBoardIdentity> = OnceLock::new();
  IDENTITY
    .get_or_init(|| LinuxDmiBoardIdentity::read_from(Path::new("/sys/class/dmi/id")))
}

/// The device and inode pair that tells a replaced sysfs node from the one
/// a sample started with, even when the kernel reuses its path.
pub(crate) fn file_identity(metadata: &fs::Metadata) -> (u64, u64) {
  (metadata.dev(), metadata.ino())
}

/// Whether `name` is a hwmon class device name, `hwmon` followed by one or
/// more ASCII digits.
pub(crate) fn is_hwmon_name(name: &str) -> bool {
  name.strip_prefix("hwmon").is_some_and(|index| {
    !index.is_empty() && index.bytes().all(|byte| byte.is_ascii_digit())
  })
}

/// Whether `link` canonicalizes to exactly `expected`.
pub(crate) fn resolves_to(link: &Path, expected: &Path) -> bool {
  fs::canonicalize(link).is_ok_and(|target| target == expected)
}
