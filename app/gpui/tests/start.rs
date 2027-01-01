//! Starts the real executable with an empty data folder and looks at the screen,
//! because a process that runs may still show a black or empty window. Then it
//! starts it again and reads what the first run recorded about this machine.
//!
//! It opens a window and reads the whole screen, so it runs only when asked for:
//! `cargo nextest run -p hardviz-gpui --test start --run-ignored only`.
//! The last picture is kept as `target/tmp/start.png`.

use std::{
  path::Path,
  process::{Child, Command},
  time::{Duration, Instant},
};

use chrono::{DateTime, Utc};
use hardviz_persistence::database::{
  archive_queries::{ArchiveBucketTimestamp, DataArchiveColumn},
  dispatch,
  native_database::AuthorityPaths,
  native_schema::NATIVE_SCHEMA_VERSION,
};
use image::RgbImage;
use serde_json::Value;

const LIMIT: Duration = Duration::from_secs(60);
/// The sensors are read once a second.
const RECORDING: Duration = Duration::from_secs(5);

/// Shares of the screen and of the window, in percent.
const SMALLEST_WINDOW: usize = 20;
const LEAST_CONTENT: usize = 20;

#[test]
#[ignore = "opens a window and reads the screen"]
fn the_first_screen_is_drawn_and_the_history_is_there_after_a_restart() {
  let folder = Path::new(env!("CARGO_TARGET_TMPDIR"));
  let picture = folder.join("start.png");
  let data = folder.join("start-data");
  let _ = std::fs::remove_dir_all(&data);
  std::fs::create_dir(&data).unwrap();
  // Closing the window would ask otherwise.
  let answer = r#"{ "closeToTray": false, "closeToTrayChoiceMade": true }"#;
  std::fs::write(data.join("settings.json"), answer).unwrap();

  let first_start = Utc::now();
  run(&data, &picture);
  assert_first_run_left_what_it_should(&data);
  let second_start = Utc::now();
  run(&data, &picture);
  assert_recorded(&data, first_start, second_start);
}

/// Starts the app, waits for its screen, lets it record for a moment and ends it.
fn run(data: &Path, picture: &Path) {
  let before = screen(picture);
  let mut app = App(
    Command::new(env!("CARGO_BIN_EXE_hardviz-gpui"))
      .arg("--data-dir")
      .arg(data)
      .spawn()
      .unwrap(),
  );
  let started = Instant::now();
  loop {
    std::thread::sleep(Duration::from_secs(1));
    if let Some(status) = app.0.try_wait().unwrap() {
      panic!("the app ended by itself: {status}");
    }
    let (window, content) = drawn(&before, &screen(picture));
    if window >= SMALLEST_WINDOW && content >= LEAST_CONTENT {
      break;
    }
    assert!(
      started.elapsed() < LIMIT,
      "nothing readable after {LIMIT:?}: {window}% of the screen changed and \
       {content}% of that differs from its main color, see {}",
      picture.display()
    );
  }
  std::thread::sleep(RECORDING);
  assert_ends_when_asked(&mut app, data);
}

/// Linux and macOS ask with SIGTERM, for example when the system shuts down. On
/// Windows the window is closed.
fn assert_ends_when_asked(app: &mut App, data: &Path) {
  let id = app.0.id().to_string();
  let asked = if cfg!(windows) {
    let close = format!("if (!(Get-Process -Id {id}).CloseMainWindow()) {{ exit 1 }}");
    let mut command = Command::new("powershell");
    command.args(["-NoProfile", "-Command", &close]).status()
  } else {
    Command::new("kill").arg(id).status()
  };
  assert!(asked.unwrap().success());
  let asked = Instant::now();
  let status = loop {
    if let Some(status) = app.0.try_wait().unwrap() {
      break status;
    }
    assert!(asked.elapsed() < LIMIT, "still running after {LIMIT:?}");
    std::thread::sleep(Duration::from_millis(100));
  };
  assert!(status.success(), "{status}");
  let saved = std::fs::read_to_string(data.join("store.json")).unwrap();
  assert!(saved.contains("windowPlacement"), "{saved}");
}

/// A new installation has no history of 1.x to convert, and what the user has not
/// chosen is not saved, so that a later version can have a better default.
fn assert_first_run_left_what_it_should(data: &Path) {
  for (file, is_there) in [
    ("hv-database.duckdb", true),
    ("hv-database.authority.json", true),
    ("hv-database.db", false),
  ] {
    assert_eq!(data.join(file).exists(), is_there, "{file}");
  }
  let settings = std::fs::read(data.join("settings.json")).unwrap();
  let settings: Value = serde_json::from_slice(&settings).unwrap();
  for key in ["retentionDays", "refreshIntervalDays"] {
    let saved = &settings["hardwareArchive"][key];
    assert!(saved.is_null(), "{key}: {saved}");
  }
}

/// The CPU and the memory from `start` to `end`. Only while the app is not running.
#[tokio::main(flavor = "current_thread")]
async fn assert_recorded(data: &Path, start: DateTime<Utc>, end: DateTime<Utc>) {
  let paths = AuthorityPaths::in_directory(data, "hv-database.db", "hv-database.duckdb");
  dispatch::init(paths, NATIVE_SCHEMA_VERSION);
  dispatch::adopt_startup_native_selected().await.unwrap();
  for column in [DataArchiveColumn::CpuAvg, DataArchiveColumn::RamAvg] {
    let series = dispatch::data_archive::select_data_archive_series(
      column,
      &start,
      &end,
      1_000,
      ArchiveBucketTimestamp::Start,
    );
    let values = series.await.unwrap().into_iter().map(|point| point.value);
    let values: Vec<_> = values.flatten().collect();
    assert!(
      values.iter().any(|percent| (0. ..=100.).contains(percent)),
      "{column:?} of the first run: {values:?}"
    );
  }
  dispatch::shutdown().await.unwrap();
}

/// Ends the app even when the test fails.
struct App(Child);

impl Drop for App {
  fn drop(&mut self) {
    let _ = self.0.kill();
    let _ = self.0.wait();
  }
}

/// How much of the screen changed, and how much of the changed part is not in
/// its most common color. A window that draws nothing has a title bar at most.
fn drawn(before: &RgbImage, after: &RgbImage) -> (usize, usize) {
  let mut colors = std::collections::HashMap::<_, usize>::new();
  for (old, new) in before.pixels().zip(after.pixels()) {
    if old != new {
      *colors.entry(new).or_default() += 1;
    }
  }
  let changed: usize = colors.values().sum();
  let main = colors.values().copied().max().unwrap_or(0);
  (
    changed * 100 / before.pixels().len(),
    (changed - main) * 100 / changed.max(1),
  )
}

fn screen(file: &Path) -> RgbImage {
  let mut command = if cfg!(windows) {
    let mut command = Command::new("powershell");
    command.args(["-NoProfile", "-Command"]).arg(format!(
      "Add-Type -AssemblyName System.Drawing, System.Windows.Forms; \
       $area = [Windows.Forms.Screen]::PrimaryScreen.Bounds; \
       $picture = New-Object Drawing.Bitmap $area.Width, $area.Height; \
       $canvas = [Drawing.Graphics]::FromImage($picture); \
       $canvas.CopyFromScreen($area.Location, [Drawing.Point]::Empty, $area.Size); \
       $picture.Save('{}')",
      file.display()
    ));
    command
  } else if cfg!(target_os = "macos") {
    let mut command = Command::new("screencapture");
    command.arg("-x").arg(file);
    command
  } else {
    let mut command = Command::new("import");
    command.args(["-window", "root"]).arg(file);
    command
  };
  assert!(command.status().unwrap().success(), "no picture was taken");
  image::open(file).unwrap().into_rgb8()
}
