//! One running app per user. The names and messages are those of
//! HardwareVisualizer 1.x, so a 1.x and a GPUI version also find each other and
//! never own the same history together.

#[cfg_attr(windows, path = "windows.rs")]
#[cfg_attr(target_os = "macos", path = "macos.rs")]
#[cfg_attr(target_os = "linux", path = "linux.rs")]
mod platform;

use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

pub enum Launch {
  /// Nothing else was running. Each message asks to show the window, because
  /// the app was started again.
  First(UnboundedReceiver<()>),
  /// The running app was asked to show its window.
  HandedOver,
}

/// Call this before anything opens the settings or the history. The claim is
/// never given back: it ends with the process, after the history is closed.
pub fn claim(identifier: &str) -> Result<Launch, String> {
  let (sender, receiver) = unbounded_channel();
  // Without a receiver the window is gone and there is nothing left to show.
  let open = move || {
    let _ = sender.send(());
  };
  Ok(if platform::claim(identifier, open)? {
    Launch::First(receiver)
  } else {
    Launch::HandedOver
  })
}

#[cfg(test)]
mod tests {
  use std::time::Duration;

  use super::*;

  #[test]
  fn a_second_launch_opens_the_first_and_starts_nothing() {
    let identifier = format!("HardvizInstanceTest{}", std::process::id());
    let Ok(Launch::First(mut opened)) = claim(&identifier) else {
      panic!("the first launch found another one");
    };
    assert!(opened.try_recv().is_err());

    for _ in 0..2 {
      assert!(matches!(claim(&identifier), Ok(Launch::HandedOver)));
      let started = std::time::Instant::now();
      while opened.try_recv().is_err() {
        assert!(started.elapsed() < Duration::from_secs(10), "no message");
        std::thread::sleep(Duration::from_millis(10));
      }
    }
  }
}
