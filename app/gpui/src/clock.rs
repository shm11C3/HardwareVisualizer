//! What time it is. Tests are always at the same time, because what the demo has
//! recorded and what the screens show of it depend on the time of the day.

use chrono::{DateTime, Local, Utc};

#[cfg(not(test))]
pub fn now() -> DateTime<Utc> {
  Utc::now()
}

/// Noon in the time zone of this machine, or `HARDVIZ_TEST_TIME`, such as
/// `2026-01-01T00:00:00`, to look for a test that fails at another time. It must be
/// in the past, because Core refuses what is later than its own clock.
#[cfg(test)]
pub fn now() -> DateTime<Utc> {
  let time = std::env::var("HARDVIZ_TEST_TIME");
  let time = time.as_deref().unwrap_or("2026-06-17T12:00:00");
  let time: chrono::NaiveDateTime = time.parse().unwrap();
  time.and_local_timezone(Local).earliest().unwrap().to_utc()
}

pub fn local_now() -> DateTime<Local> {
  now().into()
}

#[cfg(test)]
mod tests {
  use std::{fs, path::Path};

  fn assert_no_other_clock(folder: &Path) {
    for entry in fs::read_dir(folder).unwrap() {
      let path = entry.unwrap().path();
      if path.is_dir() {
        assert_no_other_clock(&path);
      } else if !path.ends_with("src/clock.rs") {
        let code = fs::read_to_string(&path).unwrap();
        let has = |clock| code.contains(clock);
        assert!(!has("Utc::now()") && !has("Local::now()"), "{path:?}");
      }
    }
  }

  /// A test beside such a call can fail at some times of the day only.
  #[test]
  fn nothing_else_asks_for_the_time() {
    assert_no_other_clock(Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/src")));
  }
}
