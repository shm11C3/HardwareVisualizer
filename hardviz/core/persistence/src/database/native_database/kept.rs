//! The histories that stay beside the live one after it was replaced (#3314).
//!
//! Their names say why and when, and nothing else records them.

use std::ffi::OsStr;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use chrono::{DateTime, NaiveDateTime, Utc};

use super::NativeDatabaseError;
use crate::backup::{KeptHistory, KeptReason};

const TIME: &str = "%Y%m%dT%H%M%S%3fZ";

impl KeptReason {
  const ALL: [Self; 3] = [Self::Restore, Self::Upgrade, Self::Unopened];

  /// In the name of the file or folder.
  fn name(self) -> &'static str {
    match self {
      Self::Restore => "before-restore",
      Self::Upgrade => "before-upgrade",
      Self::Unopened => "unopened",
    }
  }

  /// A history that could not be opened is a folder with all of its files.
  fn extension(self) -> &'static str {
    match self {
      Self::Restore | Self::Upgrade => ".duckdb",
      Self::Unopened => "",
    }
  }
}

fn stem(live: &Path) -> Result<&OsStr, NativeDatabaseError> {
  live
    .file_stem()
    .ok_or_else(|| NativeDatabaseError::Unavailable {
      path: live.to_owned(),
    })
}

/// `<name of live>-<reason>-<time><extension>` in the folder of `live`.
pub(super) fn beside(
  live: &Path,
  reason: KeptReason,
  at: DateTime<Utc>,
) -> Result<PathBuf, NativeDatabaseError> {
  let mut name = stem(live)?.to_owned();
  let (what, time) = (reason.name(), at.format(TIME));
  name.push(format!("-{what}-{time}{}", reason.extension()));
  Ok(live.with_file_name(name))
}

/// The reason and the time in a name that [`beside`] made.
fn parse(name: &str, stem: &str) -> Option<(KeptReason, DateTime<Utc>)> {
  let rest = name.strip_prefix(stem)?.strip_prefix('-')?;
  KeptReason::ALL.into_iter().find_map(|reason| {
    let time = rest.strip_prefix(reason.name())?.strip_prefix('-')?;
    let time = time.strip_suffix(reason.extension())?;
    let at = NaiveDateTime::parse_from_str(time, TIME).ok()?;
    Some((reason, at.and_utc()))
  })
}

/// The newest one first.
pub(crate) fn list(live: &Path) -> io::Result<Vec<KeptHistory>> {
  let Some((folder, stem)) = live.parent().zip(live.file_stem()) else {
    return Ok(Vec::new());
  };
  let stem = stem.to_string_lossy();
  let mut kept = Vec::new();
  for entry in fs::read_dir(folder)? {
    let entry = entry?;
    let Some((reason, at)) = parse(&entry.file_name().to_string_lossy(), &stem) else {
      continue;
    };
    // Of the entry itself: a link is not one that the app made.
    let metadata = entry.metadata()?;
    let bytes = match reason {
      KeptReason::Unopened if metadata.is_dir() => bytes_in(&entry.path())?,
      KeptReason::Restore | KeptReason::Upgrade if metadata.is_file() => metadata.len(),
      _ => continue,
    };
    kept.push(KeptHistory {
      path: entry.path(),
      reason,
      at,
      bytes,
    });
  }
  kept.sort_by(|a, b| b.at.cmp(&a.at).then_with(|| a.path.cmp(&b.path)));
  Ok(kept)
}

fn bytes_in(folder: &Path) -> io::Result<u64> {
  let mut bytes = 0;
  for entry in fs::read_dir(folder)? {
    let entry = entry?;
    // Of the entry itself, so a link is not followed.
    let metadata = entry.metadata()?;
    bytes += if metadata.is_dir() {
      bytes_in(&entry.path())?
    } else {
      metadata.len()
    };
  }
  Ok(bytes)
}

/// Looks again first, so that only what [`list`] finds can be removed.
pub(crate) fn remove(live: &Path, path: &Path) -> io::Result<()> {
  let Some(kept) = list(live)?.into_iter().find(|kept| kept.path == path) else {
    return Err(io::ErrorKind::NotFound.into());
  };
  match kept.reason {
    KeptReason::Restore | KeptReason::Upgrade => fs::remove_file(path),
    KeptReason::Unopened => fs::remove_dir_all(path),
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn only_what_the_app_kept_is_listed_and_removed() {
    let data = tempfile::tempdir().unwrap();
    let live = data.path().join("hv.duckdb");
    let at = |day: u32| -> DateTime<Utc> {
      format!("2026-12-0{day}T10:20:30.045Z").parse().unwrap()
    };
    let name = |reason, day| beside(&live, reason, at(day)).unwrap();
    let restore = name(KeptReason::Restore, 1);
    let upgrade = name(KeptReason::Upgrade, 3);
    let unopened = name(KeptReason::Unopened, 2);
    fs::write(&restore, "123").unwrap();
    fs::write(&upgrade, "12345").unwrap();
    fs::create_dir(&unopened).unwrap();
    fs::write(unopened.join("hv.duckdb"), "1234").unwrap();
    fs::write(unopened.join("marker"), "12").unwrap();
    // The work of a conversion that was interrupted.
    fs::create_dir(unopened.join("work")).unwrap();
    fs::write(unopened.join("work").join("candidate"), "12345678").unwrap();

    // --- Neither the live one nor what only looks like a kept one. ---
    let others = [
      "hv.duckdb",
      "hv.db.retired",
      "hv-before-restore-20261201T102030045Z.duckdb.wal",
      "hv-before-restore-yesterday.duckdb",
      "other-before-restore-20261201T102030045Z.duckdb",
      "hv-unopened-20261204T102030045Z",
    ]
    .map(|name| data.path().join(name));
    for file in &others {
      fs::write(file, "").unwrap();
    }
    fs::create_dir(name(KeptReason::Restore, 5)).unwrap();

    let kept = |path: &Path, reason, day, bytes| KeptHistory {
      path: path.to_owned(),
      reason,
      at: at(day),
      bytes,
    };
    let expected = [
      kept(&upgrade, KeptReason::Upgrade, 3, 5),
      kept(&unopened, KeptReason::Unopened, 2, 14),
      kept(&restore, KeptReason::Restore, 1, 3),
    ];
    assert_eq!(list(&live).unwrap(), expected);

    for file in &others {
      assert!(remove(&live, file).is_err());
      assert!(file.exists());
    }
    for kept in &expected {
      remove(&live, &kept.path).unwrap();
      assert!(!kept.path.exists());
    }
    assert_eq!(list(&live).unwrap(), []);
  }
}
