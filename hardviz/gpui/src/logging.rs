//! One log file per start, where HardwareVisualizer 1.x keeps them.

use std::{
  fs::{self, File},
  io::{self, Write},
  path::{Path, PathBuf},
  sync::OnceLock,
  time::Duration,
};

use tracing_subscriber::{
  EnvFilter,
  fmt::{
    MakeWriter,
    writer::{BoxMakeWriter, MakeWriterExt},
  },
};

const KEEP: Duration = Duration::from_secs(90 * 24 * 60 * 60);

/// Created by the first message, because a start that hands over to the running
/// app has nothing to log.
struct LogFile {
  folder: PathBuf,
  /// `None` when it could not be created.
  file: OnceLock<Option<File>>,
}

impl<'a> MakeWriter<'a> for LogFile {
  type Writer = Box<dyn Write + 'a>;

  fn make_writer(&'a self) -> Self::Writer {
    let file = self.file.get_or_init(|| {
      create(&self.folder)
        .inspect_err(|error| eprintln!("could not create a log file: {error}"))
        .ok()
    });
    match file {
      Some(file) => Box::new(file),
      None => Box::new(io::stderr()),
    }
  }
}

/// `RUST_LOG` replaces the usual filter. Only the first call has an effect.
pub fn init(folder: Option<PathBuf>) {
  let writer = match folder {
    Some(folder) => {
      let file = LogFile {
        folder,
        file: OnceLock::new(),
      };
      // Whoever runs a debug build has a terminal to look at.
      if cfg!(debug_assertions) {
        BoxMakeWriter::new(file.and(io::stderr))
      } else {
        BoxMakeWriter::new(file)
      }
    }
    None => BoxMakeWriter::new(io::stderr),
  };
  let filter =
    EnvFilter::try_from_default_env().unwrap_or_else(|_| "warn,hardviz=info".into());
  let _ = tracing_subscriber::fmt()
    .with_ansi(false)
    .with_writer(writer)
    .with_env_filter(filter)
    .try_init();
}

fn create(folder: &Path) -> io::Result<File> {
  fs::create_dir_all(folder)?;
  delete_old(folder)?;
  let now = crate::clock::local_now().format("%Y-%m-%d_%H-%M-%S");
  // Two starts within a second share the file.
  File::options()
    .append(true)
    .create(true)
    .open(folder.join(format!("app_log_{now}.log")))
}

fn delete_old(folder: &Path) -> io::Result<()> {
  for entry in fs::read_dir(folder)?.flatten() {
    let name = entry.file_name();
    let is_log = name
      .to_str()
      .is_some_and(|name| name.starts_with("app_log_") && name.ends_with(".log"));
    let is_old = entry
      .metadata()
      .and_then(|metadata| metadata.modified())
      .is_ok_and(|modified| modified.elapsed().is_ok_and(|age| age > KEEP));
    if is_log && is_old {
      let _ = fs::remove_file(entry.path());
    }
  }
  Ok(())
}

#[cfg(test)]
mod tests {
  use std::time::SystemTime;

  use super::*;

  #[test]
  fn a_start_adds_a_file_and_deletes_the_old_ones() {
    let folder =
      std::env::temp_dir().join(format!("hardviz-gpui-logs-{}", std::process::id()));
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(&folder).unwrap();
    let add = |name, days: u64| {
      let modified = SystemTime::now() - Duration::from_secs(days * 24 * 60 * 60);
      let file = File::create(folder.join(name)).unwrap();
      file.set_modified(modified).unwrap();
    };
    add("app_log_old.log", 91);
    add("app_log_recent.log", 89);
    add("notes.txt", 91);

    create(&folder).unwrap();

    let exists = |name| folder.join(name).exists();
    assert!(!exists("app_log_old.log"));
    assert!(exists("app_log_recent.log"));
    assert!(exists("notes.txt"));
    assert_eq!(fs::read_dir(&folder).unwrap().count(), 3);
    fs::remove_dir_all(&folder).unwrap();
  }

  #[test]
  fn a_second_start_right_away_keeps_the_log_of_the_first() {
    let folder = tempfile::tempdir().unwrap();
    for message in ["first", "second"] {
      let mut file = create(folder.path()).unwrap();
      file.write_all(message.as_bytes()).unwrap();
    }
    let mut files: Vec<_> = fs::read_dir(folder.path())
      .unwrap()
      .map(|file| file.unwrap().path())
      .collect();
    files.sort();
    let logs: String = files
      .iter()
      .map(|file| fs::read_to_string(file).unwrap())
      .collect();
    assert_eq!(logs, "firstsecond");
  }
}
