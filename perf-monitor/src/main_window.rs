//! Drives the launched app's main window into the background.
//!
//! The background phase measures the app the way a user leaves it after
//! closing the main window to the tray. Sending the close request to the
//! real window, rather than starting the app hidden, exercises the same
//! close handler, window hide, and WebView suspension a user triggers. The
//! monitor launches the app with `HARDVIZ_CLOSE_TO_BACKGROUND=1`, so the
//! close hides the window regardless of the runner's persisted preference.
//!
//! Only Windows is implemented: it is the only platform the performance
//! workflow runs on, and the only one where the app suspends hidden WebViews.

/// The app's test override that turns a window close into close-to-tray.
pub const CLOSE_TO_BACKGROUND_ENV: &str = "HARDVIZ_CLOSE_TO_BACKGROUND";

/// The Win32 classes that tauri-runtime-wry and GPUI give every window of the
/// app. The app process also owns top-level windows that report themselves
/// visible but are not app windows (the single-instance plugin's and tao's
/// event target), so visibility alone neither finds the window to close nor
/// tells when it hid.
#[cfg(any(test, target_os = "windows"))]
const APP_WINDOW_CLASSES: [&str; 2] = ["Tauri Window", "Zed::Window"];

#[cfg(any(test, target_os = "windows"))]
fn is_visible_app_window(class_name: &str, visible: bool) -> bool {
  visible && APP_WINDOW_CLASSES.contains(&class_name)
}

#[cfg(target_os = "windows")]
pub use windows_impl::{has_visible_app_window, request_close};

#[cfg(target_os = "windows")]
mod windows_impl {
  use windows_sys::Win32::Foundation::{HWND, LPARAM};
  use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClassNameW, GetWindowThreadProcessId, IsWindowVisible, PostMessageW,
    WM_CLOSE,
  };

  use windows_sys::core::BOOL;

  use super::is_visible_app_window;

  /// Window class names are at most 256 characters.
  const CLASS_NAME_CAPACITY: usize = 257;

  struct WindowSearch {
    pid: u32,
    windows: Vec<HWND>,
  }

  /// Posts `WM_CLOSE` to every visible app window `pid` owns. Hidden
  /// windows, such as the tray flyout, are not touched.
  pub fn request_close(pid: u32) -> Result<(), String> {
    let windows = visible_app_windows(pid)?;
    if windows.is_empty() {
      return Err(format!("no visible app window found for PID {pid}"));
    }

    for hwnd in windows {
      // SAFETY: `hwnd` came from `EnumWindows`; posting to a window that was
      // destroyed since then fails without side effects.
      if unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) } == 0 {
        return Err(format!(
          "failed to post WM_CLOSE to a window of PID {pid}: {}",
          std::io::Error::last_os_error()
        ));
      }
    }

    Ok(())
  }

  pub fn has_visible_app_window(pid: u32) -> Result<bool, String> {
    visible_app_windows(pid).map(|windows| !windows.is_empty())
  }

  /// A failed enumeration is an error, not an empty result: an empty result
  /// means the window hid, and a partial one could miss the window.
  fn visible_app_windows(pid: u32) -> Result<Vec<HWND>, String> {
    let mut search = WindowSearch {
      pid,
      windows: Vec::new(),
    };
    // SAFETY: the callback only runs during this call and receives a pointer
    // to `search`, which outlives it.
    let enumerated = unsafe {
      EnumWindows(
        Some(collect_visible_app_window),
        &mut search as *mut WindowSearch as LPARAM,
      )
    };
    // The callback never stops the enumeration, so zero always means failure.
    if enumerated == 0 {
      return Err(format!(
        "failed to enumerate the windows of PID {pid}: {}",
        std::io::Error::last_os_error()
      ));
    }
    Ok(search.windows)
  }

  unsafe extern "system" fn collect_visible_app_window(
    hwnd: HWND,
    lparam: LPARAM,
  ) -> BOOL {
    // SAFETY: `visible_app_windows` passes a live `WindowSearch` as `lparam`.
    let search = unsafe { &mut *(lparam as *mut WindowSearch) };
    let mut owner_pid = 0;
    // SAFETY: `hwnd` is supplied by `EnumWindows` for the callback's duration.
    unsafe { GetWindowThreadProcessId(hwnd, &mut owner_pid) };
    if owner_pid != search.pid {
      return 1;
    }

    let mut class_name = [0u16; CLASS_NAME_CAPACITY];
    // SAFETY: the buffer length passed matches `class_name`.
    let length =
      unsafe { GetClassNameW(hwnd, class_name.as_mut_ptr(), class_name.len() as i32) };
    let class_name = String::from_utf16_lossy(&class_name[..length.max(0) as usize]);
    // SAFETY: `hwnd` is supplied by `EnumWindows` for the callback's duration.
    let visible = unsafe { IsWindowVisible(hwnd) } != 0;
    if is_visible_app_window(&class_name, visible) {
      search.windows.push(hwnd);
    }
    1
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn only_visible_windows_of_the_app_are_app_windows() {
    for class_name in APP_WINDOW_CLASSES {
      assert!(is_visible_app_window(class_name, true));
      assert!(!is_visible_app_window(class_name, false));
    }
    assert!(!is_visible_app_window("HardwareVisualizer-sic", true));
    assert!(!is_visible_app_window("Tao Thread Event Target", true));
  }
}
