//! Copying with a result, which GPUI does not give.

use gpui::{App, ClipboardItem};

/// Returns whether the clipboard has the text now. GPUI does not report a failure,
/// such as another app that keeps the clipboard of Windows open. Linux gives back
/// what this app holds itself, or on Wayland an older text, so it proves nothing.
pub fn write_to_clipboard(text: String, cx: &App) -> bool {
  cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
  if cfg!(target_os = "linux") {
    return true;
  }
  let held = cx.read_from_clipboard().and_then(|item| item.text());
  held.is_some_and(|held| is_same_text(&held, &text))
}

/// Windows can change the line ends.
fn is_same_text(held: &str, text: &str) -> bool {
  held.lines().eq(text.lines())
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_copy_is_recognized_with_the_line_ends_of_windows() {
    assert!(is_same_text("CPU\r\nName: x", "CPU\nName: x"));
    assert!(!is_same_text("something else", "CPU\nName: x"));
  }
}
