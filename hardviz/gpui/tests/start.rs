//! Starts the real executable on this machine's data and looks at the screen,
//! because a process that runs may still show a black or empty window.
//!
//! It opens a window and reads the whole screen, so it runs only when asked for:
//! `cargo nextest run -p hardviz-gpui --test start --run-ignored only`.
//! The last picture is kept as `target/tmp/start.png`.

use std::{
  path::Path,
  process::{Child, Command},
  time::{Duration, Instant},
};

use image::RgbImage;

const LIMIT: Duration = Duration::from_secs(60);

/// Shares of the screen and of the window, in percent.
const SMALLEST_WINDOW: usize = 20;
const LEAST_CONTENT: usize = 20;

#[test]
#[ignore = "opens a window and reads the screen"]
fn the_first_screen_is_drawn() {
  let folder = Path::new(env!("CARGO_TARGET_TMPDIR"));
  let picture = folder.join("start.png");
  let data = folder.join("start-data");
  let _ = std::fs::remove_dir_all(&data);
  let before = screen(&picture);

  let mut app = App(
    Command::new(env!("CARGO_BIN_EXE_hardviz-gpui"))
      .arg("--data-dir")
      .arg(&data)
      .spawn()
      .unwrap(),
  );
  let started = Instant::now();
  loop {
    std::thread::sleep(Duration::from_secs(1));
    if let Some(status) = app.0.try_wait().unwrap() {
      panic!("the app ended by itself: {status}");
    }
    let (window, content) = drawn(&before, &screen(&picture));
    if window >= SMALLEST_WINDOW && content >= LEAST_CONTENT {
      #[cfg(unix)]
      assert_ends_when_asked(&mut app, &data);
      return;
    }
    assert!(
      started.elapsed() < LIMIT,
      "nothing readable after {LIMIT:?}: {window}% of the screen changed and \
       {content}% of that differs from its main color, see {}",
      picture.display()
    );
  }
}

/// Linux and macOS ask with SIGTERM, for example when the system shuts down.
#[cfg(unix)]
fn assert_ends_when_asked(app: &mut App, data: &Path) {
  let asked = Command::new("kill").arg(app.0.id().to_string()).status();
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
