use chrono::Local;
use std::path::{Path, PathBuf};
use std::{fs, io};
use tracing_subscriber::EnvFilter;

pub fn init(log_dir: Option<PathBuf>) {
  let env_filter = if cfg!(debug_assertions) {
    // Development environment (debug build)
    EnvFilter::new("debug")
  } else {
    // Release environment
    EnvFilter::new("info")
  };

  let log_file = log_dir.and_then(|dir| match open_log_file(&dir) {
    Ok(file) => Some(file),
    Err(error) => {
      eprintln!(
        "Failed to initialize log file in {} ({error}); falling back to stderr",
        dir.display()
      );
      None
    }
  });

  match log_file {
    Some(file) => {
      let _ = tracing_subscriber::fmt()
        .with_ansi(false)
        .with_writer(std::sync::Arc::new(file))
        .with_env_filter(env_filter)
        .try_init();
    }
    None => {
      let _ = tracing_subscriber::fmt()
        .with_ansi(false)
        .with_writer(io::stderr)
        .with_env_filter(env_filter)
        .try_init();
    }
  }
}

fn open_log_file(log_dir: &Path) -> io::Result<fs::File> {
  if !log_dir.exists() {
    fs::create_dir_all(log_dir)?;
  }

  // --- Log retention period (days) specified as constant (3 months = 90 days) ---
  const LOG_RETENTION_DAYS: i64 = 90;

  // Delete old log files
  if let Ok(entries) = fs::read_dir(log_dir) {
    let now = chrono::Local::now();
    for entry in entries.flatten() {
      let path = entry.path();
      if !path.is_file() {
        continue;
      }
      let metadata = match fs::metadata(&path) {
        Ok(m) => m,
        Err(_) => continue,
      };
      let modified = match metadata.modified() {
        Ok(m) => m,
        Err(_) => continue,
      };

      let modified = chrono::DateTime::<chrono::Local>::from(modified);

      let age = now.signed_duration_since(modified).num_days();
      if age > LOG_RETENTION_DAYS {
        let _ = fs::remove_file(&path);
      }
    }
  }

  // Create log filename
  let now = Local::now();
  let formatted_date = now.format("%Y-%m-%d_%H-%M-%S").to_string();
  let log_filename = format!("app_log_{formatted_date}.log");

  fs::File::create(log_dir.join(log_filename))
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn open_log_file_creates_directory_and_file() {
    let dir = tempfile::tempdir().unwrap();
    let nested = dir.path().join("logs");
    let file = open_log_file(&nested).expect("log file creation should succeed");
    drop(file);
    assert!(nested.is_dir());
    assert_eq!(fs::read_dir(&nested).unwrap().count(), 1);
  }

  #[test]
  fn open_log_file_returns_error_when_log_dir_is_unwritable_file() {
    let dir = tempfile::tempdir().unwrap();
    let blocker = dir.path().join("not-a-directory");
    fs::write(&blocker, b"occupied").unwrap();
    assert!(open_log_file(&blocker).is_err());
  }
}
