//! Generic sysfs link and identity checks shared by the Linux providers that
//! qualify an already-bound kernel endpoint before reading it.

use std::fs;
use std::io::ErrorKind;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::sync::OnceLock;

/// Boot-immutable Linux DMI baseboard/system identity read from
/// `/sys/class/dmi/id`. Confirmed reads (present values, empty files, or
/// `NotFound`) are cached once per process so unsupported boards avoid
/// reopening sysfs files every 1 Hz tick, while transient I/O errors are not
/// cached and will be retried on subsequent calls.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LinuxDmiBoardIdentity {
  pub(crate) sys_vendor: Option<String>,
  pub(crate) board_vendor: Option<String>,
  pub(crate) board_name: Option<String>,
}

impl LinuxDmiBoardIdentity {
  fn try_read_from(dmi: &Path) -> Result<Self, Self> {
    let sys_vendor = read_dmi_attribute(dmi, "sys_vendor");
    let board_vendor = read_dmi_attribute(dmi, "board_vendor");
    let board_name = read_dmi_attribute(dmi, "board_name");

    let all_confirmed = sys_vendor.is_ok() && board_vendor.is_ok() && board_name.is_ok();
    let identity = Self {
      sys_vendor: sys_vendor.ok().flatten(),
      board_vendor: board_vendor.ok().flatten(),
      board_name: board_name.ok().flatten(),
    };

    if all_confirmed {
      Ok(identity)
    } else {
      Err(identity)
    }
  }
}

fn read_dmi_attribute(dmi: &Path, name: &str) -> Result<Option<String>, std::io::Error> {
  match fs::read_to_string(dmi.join(name)) {
    Ok(raw) => {
      let trimmed = raw.trim_end_matches(['\r', '\n']);
      Ok((!trimmed.is_empty()).then(|| trimmed.to_owned()))
    }
    Err(err) if err.kind() == ErrorKind::NotFound => Ok(None),
    Err(err) => Err(err),
  }
}

fn cached_dmi_identity_with(
  cache: &OnceLock<LinuxDmiBoardIdentity>,
  read: impl FnOnce() -> Result<LinuxDmiBoardIdentity, LinuxDmiBoardIdentity>,
) -> LinuxDmiBoardIdentity {
  if let Some(cached) = cache.get() {
    return cached.clone();
  }
  match read() {
    Ok(identity) => cache.get_or_init(|| identity).clone(),
    Err(partial) => partial,
  }
}

pub(crate) fn system_dmi_board_identity() -> LinuxDmiBoardIdentity {
  static IDENTITY: OnceLock<LinuxDmiBoardIdentity> = OnceLock::new();
  cached_dmi_identity_with(&IDENTITY, || {
    LinuxDmiBoardIdentity::try_read_from(Path::new("/sys/class/dmi/id"))
  })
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

#[cfg(test)]
mod tests {
  use super::*;

  /// Board identity of S3 in
  /// `docs/specs/sensors/ec-asus-crosshair-viii-linux-hwmon.md`
  /// (linux-hardware.org probe `1608711aa0`), as one DMI attribute file each.
  const S3_BOARD: [(&str, &str); 2] = [
    ("board_vendor", "ASUSTeK COMPUTER INC.\n"),
    ("board_name", "ROG CROSSHAIR VIII HERO\n"),
  ];

  fn dmi_directory(attributes: &[(&str, &str)]) -> tempfile::TempDir {
    let dmi = tempfile::tempdir().unwrap();
    for (name, value) in attributes {
      fs::write(dmi.path().join(name), value).unwrap();
    }
    dmi
  }

  #[test]
  fn dmi_identity_trims_values_and_confirms_a_missing_attribute_as_absent() {
    // The kernel creates no file for a DMI field the firmware leaves out.
    let dmi = dmi_directory(&S3_BOARD);

    assert_eq!(
      LinuxDmiBoardIdentity::try_read_from(dmi.path()),
      Ok(LinuxDmiBoardIdentity {
        sys_vendor: None,
        board_vendor: Some("ASUSTeK COMPUTER INC.".into()),
        board_name: Some("ROG CROSSHAIR VIII HERO".into()),
      })
    );
  }

  #[test]
  fn dmi_identity_of_a_captured_laptop_is_confirmed() {
    use crate::infrastructure::providers::linux::captured::{
      Capture, DELL_INSPIRON_5405,
    };

    let capture = Capture::load(DELL_INSPIRON_5405);

    assert_eq!(
      LinuxDmiBoardIdentity::try_read_from(&capture.sys().join("class/dmi/id")),
      Ok(LinuxDmiBoardIdentity {
        sys_vendor: Some("Dell Inc.".into()),
        board_vendor: Some("Dell Inc.".into()),
        board_name: Some("0YX59Y".into()),
      })
    );
  }

  #[test]
  fn dmi_identity_with_any_unreadable_attribute_is_partial() {
    for unreadable in ["sys_vendor", "board_vendor", "board_name"] {
      let readable: Vec<_> = S3_BOARD
        .into_iter()
        .filter(|(name, _)| *name != unreadable)
        .collect();
      let dmi = dmi_directory(&readable);
      // A directory in place of the file fails to read with an error
      // other than NotFound, as a transient sysfs read error does.
      fs::create_dir(dmi.path().join(unreadable)).unwrap();

      let partial =
        LinuxDmiBoardIdentity::try_read_from(dmi.path()).expect_err(unreadable);
      assert_eq!(
        partial.board_vendor.is_some(),
        unreadable != "board_vendor",
        "{unreadable}"
      );
      assert_eq!(
        partial.board_name.is_some(),
        unreadable != "board_name",
        "{unreadable}"
      );
    }
  }

  #[test]
  fn hwmon_name_needs_an_index() {
    assert!(is_hwmon_name("hwmon0"));
    assert!(is_hwmon_name("hwmon12"));
    // The `hwmon` directory that holds a device's `hwmonN` children.
    assert!(!is_hwmon_name("hwmon"));
  }

  #[test]
  fn dmi_cache_retries_after_transient_error_and_caches_confirmed_read() {
    let cache = OnceLock::new();
    let mut calls = 0;

    let partial = LinuxDmiBoardIdentity {
      sys_vendor: Some("Example".into()),
      board_vendor: None,
      board_name: None,
    };
    let confirmed = LinuxDmiBoardIdentity {
      sys_vendor: Some("Example".into()),
      board_vendor: Some("ASUSTeK COMPUTER INC.".into()),
      board_name: Some("ROG CROSSHAIR VIII HERO".into()),
    };

    let first = cached_dmi_identity_with(&cache, || {
      calls += 1;
      Err(partial.clone())
    });
    assert_eq!(first, partial);
    assert_eq!(calls, 1);
    assert!(
      cache.get().is_none(),
      "transient read error must not be cached"
    );

    let second = cached_dmi_identity_with(&cache, || {
      calls += 1;
      Ok(confirmed.clone())
    });
    assert_eq!(second, confirmed);
    assert_eq!(calls, 2);

    let third = cached_dmi_identity_with(&cache, || {
      calls += 1;
      Err(partial.clone())
    });
    assert_eq!(third, confirmed);
    assert_eq!(calls, 2, "confirmed identity should be served from cache");
  }
}
