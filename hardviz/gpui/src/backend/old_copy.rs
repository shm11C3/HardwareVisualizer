//! The SQLite database that 1.x sets aside when it converts the history. Nothing
//! uses it any more and nothing but the user removes it.

use std::{
  io::{Error, ErrorKind, Result},
  path::{Path, PathBuf},
};

use chrono::{DateTime, Local};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OldCopy {
  pub bytes: u64,
  /// When it was last written, which is before it was set aside.
  pub last_used: Option<DateTime<Local>>,
}

/// The main file first: it is the one most likely to be refused, and then the
/// copy is still whole.
fn files(directory: &Path) -> [PathBuf; 3] {
  ["", "-wal", "-shm"]
    .map(|suffix| directory.join(format!("hv-database.db.retired{suffix}")))
}

/// `None` when no part of it is left.
pub fn find(directory: &Path) -> Result<Option<OldCopy>> {
  let mut found: Option<OldCopy> = None;
  for file in files(directory) {
    let metadata = match std::fs::metadata(&file) {
      Ok(metadata) => metadata,
      Err(error) if error.kind() == ErrorKind::NotFound => continue,
      Err(error) => return Err(error),
    };
    let copy = found.get_or_insert(OldCopy {
      bytes: 0,
      last_used: None,
    });
    copy.bytes += metadata.len();
    copy.last_used = copy.last_used.max(metadata.modified().ok().map(Into::into));
  }
  Ok(found)
}

pub fn remove(directory: &Path) -> Result<()> {
  for file in files(directory) {
    match std::fs::remove_file(&file) {
      Ok(()) => {}
      Err(error) if error.kind() == ErrorKind::NotFound => {}
      Err(error) => {
        let message = format!("{}: {error}", file.display());
        return Err(Error::new(error.kind(), message));
      }
    }
  }
  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn only_the_copy_is_counted_and_removed() {
    let folder = tempfile::tempdir().unwrap();
    let write = |name: &str| std::fs::write(folder.path().join(name), name).unwrap();
    write("hv-database.db");
    write("hv-database.duckdb");
    assert_eq!(find(folder.path()).unwrap(), None);

    write("hv-database.db.retired");
    write("hv-database.db.retired-wal");
    let copy = find(folder.path()).unwrap().unwrap();
    assert_eq!(copy.bytes, 22 + 26);
    assert!(copy.last_used.is_some());

    remove(folder.path()).unwrap();
    assert_eq!(find(folder.path()).unwrap(), None);
    assert!(folder.path().join("hv-database.db").exists());
    assert!(folder.path().join("hv-database.duckdb").exists());
  }

  /// Windows does not tell the two apart.
  #[cfg(unix)]
  #[test]
  fn a_copy_that_cannot_be_looked_at_is_not_a_missing_one() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("file");
    std::fs::write(&file, "").unwrap();
    assert!(find(&file).is_err());
    assert!(remove(&file).is_err());
  }

  #[test]
  fn a_refused_file_leaves_the_rest() {
    let folder = tempfile::tempdir().unwrap();
    // No system removes a folder as a file.
    std::fs::create_dir(folder.path().join("hv-database.db.retired")).unwrap();
    std::fs::write(folder.path().join("hv-database.db.retired-wal"), "wal").unwrap();
    assert!(remove(folder.path()).is_err());
    assert!(find(folder.path()).unwrap().is_some());
    assert!(folder.path().join("hv-database.db.retired-wal").exists());
  }
}
