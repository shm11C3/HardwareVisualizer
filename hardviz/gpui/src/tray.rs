//! The icon beside the clock, which keeps the app within reach without a window.

use std::sync::Arc;

use gpui::{App, Global, Task};
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use tray_icon::{
  Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent,
  menu::{Menu, MenuEvent, MenuItem},
};

use crate::{
  folders::IDENTIFIER,
  i18n::{Text, t},
  settings::Settings,
};

const OPEN: &str = "open";
const QUIT: &str = "quit";

/// What the user asked for at the icon or in its menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Request {
  Open,
  Quit,
}

struct Tray {
  _icon: TrayIcon,
  open: MenuItem,
  quit: MenuItem,
}

impl Global for Tray {}

/// Without a tray the app still works, but closing its window ends it.
pub fn create(cx: &mut App) -> UnboundedReceiver<Request> {
  let (sender, requests) = unbounded_channel();
  // The handlers run inside the system's own event handling, or on a thread of
  // the tray on Linux, so they only pass the request on.
  let clicked = sender.clone();
  TrayIconEvent::set_event_handler(Some(move |event| {
    if let TrayIconEvent::Click {
      button: MouseButton::Left,
      button_state: MouseButtonState::Up,
      ..
    } = event
    {
      let _ = clicked.send(Request::Open);
    }
  }));
  MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
    let request = match event.id().as_ref() {
      OPEN => Request::Open,
      QUIT => Request::Quit,
      _ => return,
    };
    let _ = sender.send(request);
  })));

  match build(cx) {
    Ok(tray) => {
      cx.set_global(tray);
      cx.observe_global::<Settings>(translate).detach();
    }
    Err(error) => tracing::warn!(%error, "no tray icon"),
  }
  requests
}

fn build(cx: &App) -> Result<Tray, String> {
  let open = MenuItem::with_id(OPEN, t(cx, Text::TrayOpen), true, None);
  let quit = MenuItem::with_id(QUIT, t(cx, Text::TrayQuit), true, None);
  let menu = Menu::with_items(&[&open, &quit]).map_err(|e| e.to_string())?;
  let icon = TrayIconBuilder::new()
    .with_id(IDENTIFIER)
    .with_tooltip(IDENTIFIER);
  let picture = picture(cx)?;
  // macOS draws it in the color of the menu bar.
  #[cfg(target_os = "macos")]
  let icon = icon.with_icon_templated(picture);
  #[cfg(not(target_os = "macos"))]
  let icon = icon.with_icon(picture);
  let icon = icon
    .with_menu(Box::new(menu))
    .with_menu_on_left_click(false)
    .build()
    .map_err(|e| e.to_string())?;
  Ok(Tray {
    _icon: icon,
    open,
    quit,
  })
}

fn translate(cx: &mut App) {
  let Some(tray) = cx.try_global::<Tray>() else {
    return;
  };
  tray.open.set_text(t(cx, Text::TrayOpen));
  tray.quit.set_text(t(cx, Text::TrayQuit));
}

/// Windows keeps an icon that was not taken back until the mouse passes over it.
pub fn remove(cx: &mut App) {
  if cx.has_global::<Tray>() {
    cx.remove_global::<Tray>();
  }
}

/// Whether the user can see the icon, and so get back to an app without a window.
pub fn is_reachable(cx: &App) -> Task<bool> {
  if !cx.has_global::<Tray>() {
    return Task::ready(false);
  }
  #[cfg(target_os = "linux")]
  return cx.background_executor().spawn(async {
    host::is_there().unwrap_or_else(|error| {
      tracing::info!(%error, "this desktop shows no tray icons");
      false
    })
  });
  #[cfg(not(target_os = "linux"))]
  Task::ready(true)
}

/// The icon of the executable, in the size the taskbar uses.
#[cfg(windows)]
fn picture(_: &App) -> Result<Icon, String> {
  use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, SM_CXSMICON, SM_CYSMICON,
  };

  // SAFETY: only reads two numbers.
  let size =
    unsafe { [SM_CXSMICON, SM_CYSMICON].map(|side| GetSystemMetrics(side) as u32) };
  Icon::from_resource(1, Some((size[0], size[1]))).map_err(|e| e.to_string())
}

#[cfg(not(windows))]
fn picture(cx: &App) -> Result<Icon, String> {
  use gpui::{Image, ImageFormat};

  let (format, bytes) = if cfg!(target_os = "macos") {
    let bytes: &[u8] = include_bytes!("../assets/tray-template.svg");
    (ImageFormat::Svg, bytes)
  } else {
    let bytes: &[u8] = include_bytes!("../assets/tray.png");
    (ImageFormat::Png, bytes)
  };
  let picture = Image::from_bytes(format, bytes.to_vec())
    .to_image_data(cx.svg_renderer())
    .map_err(|e| e.to_string())?;
  let size = picture.size(0);
  let mut pixels = picture.as_bytes(0).unwrap_or_default().to_vec();
  // GPUI keeps blue first.
  for pixel in pixels.chunks_exact_mut(4) {
    pixel.swap(0, 2);
  }
  Icon::from_rgba(pixels, size.width.into(), size.height.into())
    .map_err(|e| e.to_string())
}

/// GNOME shows tray icons only with an extension. The icon can be created
/// without one, so ask the desktop.
#[cfg(target_os = "linux")]
mod host {
  use zbus::{Connection, Proxy};

  pub fn is_there() -> zbus::Result<bool> {
    zbus::block_on(async {
      let session = Connection::session().await?;
      let watcher = Proxy::new(
        &session,
        "org.kde.StatusNotifierWatcher",
        "/StatusNotifierWatcher",
        "org.kde.StatusNotifierWatcher",
      )
      .await?;
      watcher.get_property("IsStatusNotifierHostRegistered").await
    })
  }

  #[cfg(test)]
  mod tests {
    use zbus::{blocking::connection::Builder, interface};

    use super::*;

    struct Desktop;

    #[interface(name = "org.kde.StatusNotifierWatcher")]
    impl Desktop {
      #[zbus(property)]
      fn is_status_notifier_host_registered(&self) -> bool {
        true
      }
    }

    #[test]
    fn a_desktop_with_tray_icons_is_told_from_one_without() {
      assert!(!is_there().unwrap_or(false));
      let _desktop = Builder::session()
        .unwrap()
        .name("org.kde.StatusNotifierWatcher")
        .unwrap()
        .serve_at("/StatusNotifierWatcher", Desktop)
        .unwrap()
        .build()
        .unwrap();
      assert!(is_there().unwrap());
    }
  }
}
