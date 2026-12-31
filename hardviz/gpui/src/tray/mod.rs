//! The icon beside the clock, which keeps the app within reach without a window.

#[cfg(windows)]
pub mod flyout;
pub mod widget;

use std::{
  sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
  },
  time::Instant,
};

use gpui::{App, Entity, Global, Task};
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use tray_icon::{
  Icon, MouseButton, MouseButtonState, Rect, TrayIcon, TrayIconBuilder, TrayIconEvent,
  menu::{Menu, MenuEvent, MenuItem},
};

use crate::{
  monitoring::live::Live,
  saved::{folders::IDENTIFIER, settings::Settings},
  text::i18n::{Text, message, t},
  update::{self, Update},
};

const OPEN: &str = "open";
const UPDATE: &str = "update";
const QUIT: &str = "quit";

/// What the user asked for at the icon or in its menu.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Request {
  /// A click on the icon, which is at this place.
  #[cfg(windows)]
  Icon(Rect),
  Open,
  /// Tell of the newer version.
  Update,
  Quit,
}

struct Tray {
  icon: TrayIcon,
  menu: Menu,
  open: MenuItem,
  /// Before the last one while there is a newer version.
  update: MenuItem,
  quit: MenuItem,
  /// At the top of the menu while there are readings, because GNOME shows no
  /// tooltip.
  #[cfg(target_os = "linux")]
  readings: MenuItem,
  shown: Option<Shown>,
}

/// What the icon shows now.
struct Shown {
  #[cfg(windows)]
  readings: Vec<(widget::Metric, String)>,
  tooltip: String,
  at: Instant,
}

impl Global for Tray {}

#[cfg(windows)]
fn on_click(icon: Rect) -> Request {
  Request::Icon(icon)
}

#[cfg(not(windows))]
fn on_click(_: Rect) -> Request {
  Request::Open
}

/// Without a tray the app still works, but closing its window ends it.
pub fn create(live: &Entity<Live>, cx: &mut App) -> UnboundedReceiver<Request> {
  let (sender, requests) = unbounded_channel();
  // The handlers run inside the system's own event handling, or on a thread of
  // the tray on Linux, so they only pass the request on.
  let clicked = sender.clone();
  let is_double_click = AtomicBool::new(false);
  TrayIconEvent::set_event_handler(Some(move |event| match event {
    TrayIconEvent::DoubleClick {
      button: MouseButton::Left,
      ..
    } => is_double_click.store(true, Ordering::Relaxed),
    TrayIconEvent::Click {
      button: MouseButton::Left,
      button_state: MouseButtonState::Up,
      rect,
      ..
    } => {
      // The second release of a double click would undo the first.
      if !is_double_click.swap(false, Ordering::Relaxed) {
        let _ = clicked.send(on_click(rect));
      }
    }
    _ => {}
  }));
  MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
    let request = match event.id().as_ref() {
      OPEN => Request::Open,
      UPDATE => Request::Update,
      QUIT => Request::Quit,
      _ => return,
    };
    let _ = sender.send(request);
  })));

  match build(cx) {
    Ok(tray) => {
      cx.set_global(tray);
      let readings = live.clone();
      cx.observe_global::<Settings>(move |cx| {
        translate(cx);
        show_readings(&readings, true, cx);
      })
      .detach();
      cx.observe_global::<Update>(show_update).detach();
      cx.observe(live, |live, cx| show_readings(&live, false, cx))
        .detach();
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
    .with_menu(Box::new(menu.clone()))
    .with_menu_on_left_click(false)
    .build()
    .map_err(|e| e.to_string())?;
  Ok(Tray {
    icon,
    menu,
    open,
    update: MenuItem::with_id(UPDATE, "", true, None),
    quit,
    #[cfg(target_os = "linux")]
    readings: MenuItem::new("", false, None),
    shown: None,
  })
}

/// Puts the live readings at the icon. `now` does not wait for the interval.
fn show_readings(live: &Entity<Live>, now: bool, cx: &mut App) {
  let Some(tray) = cx.try_global::<Tray>() else {
    return;
  };
  let widget = &Settings::get(cx).values().tray_widget;
  let shown = tray.shown.as_ref();
  if !now && shown.is_some_and(|shown| !widget.is_due(shown.at.elapsed())) {
    return;
  }
  let readings = widget::readings(live.read(cx), cx);
  let tooltip = readings.as_ref().map_or_else(
    || IDENTIFIER.to_owned(),
    |readings| widget::labelled(readings, "\n", cx),
  );
  if shown.is_some_and(|shown| shown.tooltip == tooltip) {
    return;
  }
  let tooltip = match tray.icon.set_tooltip(Some(&tooltip)) {
    Ok(()) => tooltip,
    Err(error) => {
      tracing::debug!(%error, "the tray icon did not take its tooltip");
      // Never the same as the next one, so that is tried in any case.
      String::new()
    }
  };
  #[cfg(target_os = "macos")]
  tray.icon.set_title(readings.as_deref().map(widget::title));
  #[cfg(target_os = "linux")]
  {
    let (menu, item) = (&tray.menu, &tray.readings);
    match &readings {
      Some(readings) => {
        item.set_text(widget::labelled(readings, "  ·  ", cx));
        if !has(menu, item) {
          let _ = menu.prepend(item);
        }
      }
      None => {
        let _ = menu.remove(item);
      }
    }
  }
  #[cfg(windows)]
  let readings = readings.unwrap_or_default();
  #[cfg(windows)]
  if readings.is_empty() {
    flyout::close(cx);
  } else {
    flyout::refresh(cx);
  }
  cx.global_mut::<Tray>().shown = Some(Shown {
    #[cfg(windows)]
    readings,
    tooltip,
    at: Instant::now(),
  });
}

fn has(menu: &Menu, item: &MenuItem) -> bool {
  menu.items().iter().any(|other| other.id() == item.id())
}

fn show_update(cx: &mut App) {
  let Some(Tray { menu, update, .. }) = cx.try_global::<Tray>() else {
    return;
  };
  match update::available(cx) {
    Some(release) => {
      update.set_text(message::update_to(cx, release.tag()));
      if !has(menu, update) {
        let _ = menu.insert(update, menu.items().len().saturating_sub(1));
      }
    }
    None => {
      let _ = menu.remove(update);
    }
  }
}

/// Empty when the user wants none or none has arrived.
#[cfg(windows)]
pub fn shown_readings(cx: &App) -> &[(widget::Metric, String)] {
  let shown = cx.try_global::<Tray>().and_then(|tray| tray.shown.as_ref());
  shown.map_or(&[], |shown| &shown.readings)
}

fn translate(cx: &mut App) {
  let Some(tray) = cx.try_global::<Tray>() else {
    return;
  };
  tray.open.set_text(t(cx, Text::TrayOpen));
  tray.quit.set_text(t(cx, Text::TrayQuit));
  show_update(cx);
}

/// Windows keeps an icon that was not taken back until the mouse passes over it.
pub fn remove(cx: &mut App) {
  if cx.has_global::<Tray>() {
    cx.remove_global::<Tray>();
  }
}

/// Whether the taskbar has the icon, asking for it again if not. A busy taskbar
/// refuses it, as after signing in, and `tray-icon` neither tells nor retries.
#[cfg(windows)]
pub fn insist(cx: &mut App) -> bool {
  let tray = cx.try_global::<Tray>();
  if tray.is_some_and(|tray| tray.icon.rect().is_some()) {
    return true;
  }
  tracing::info!("the taskbar did not take the icon");
  if let Ok(tray) = build(cx) {
    cx.set_global(tray);
    show_update(cx);
  }
  false
}

/// Says in a test that this desktop shows the icon.
#[cfg(test)]
pub struct OnDesktop;

#[cfg(test)]
impl gpui::Global for OnDesktop {}

/// Whether the user can see the icon, and so get back to an app without a window.
pub fn is_reachable(cx: &App) -> Task<bool> {
  #[cfg(test)]
  if cx.has_global::<OnDesktop>() {
    return Task::ready(true);
  }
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
    let bytes: &[u8] = include_bytes!("../../assets/tray-template.svg");
    (ImageFormat::Svg, bytes)
  } else {
    let bytes: &[u8] = include_bytes!("../../assets/tray.png");
    (ImageFormat::Png, bytes)
  };
  let picture = Image::from_bytes(format, bytes.to_vec())
    .to_image_data(cx.svg_renderer())
    .map_err(|e| e.to_string())?;
  let size = picture.size(0);
  let mut pixels = picture.as_bytes(0).unwrap_or_default().to_vec();
  // GPUI keeps blue first.
  for pixel in pixels.as_chunks_mut::<4>().0 {
    pixel.swap(0, 2);
  }
  Icon::from_rgba(pixels, size.width.into(), size.height.into())
    .map_err(|e| e.to_string())
}

/// GNOME shows tray icons only with an extension. The icon can be created
/// without one, so ask the desktop.
#[cfg(target_os = "linux")]
mod host {
  use std::time::Duration;

  use zbus::{Proxy, connection::Builder, proxy};

  pub fn is_there() -> zbus::Result<bool> {
    zbus::block_on(async {
      // A desktop that is still starting may own the name and not answer yet.
      let session = Builder::session()
        .method_timeout(Duration::from_secs(2))
        .build()
        .await?;
      // Filling the cache would wait without a limit.
      let watcher = proxy::Builder::<Proxy>::new(&session)
        .destination("org.kde.StatusNotifierWatcher")
        .path("/StatusNotifierWatcher")
        .interface("org.kde.StatusNotifierWatcher")
        .cache_properties(proxy::CacheProperties::No)
        .build()
        .await?;
      watcher.get_property("IsStatusNotifierHostRegistered").await
    })
  }

  #[cfg(test)]
  mod tests {
    use zbus::interface;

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
      let desktop = Builder::session()
        .name("org.kde.StatusNotifierWatcher")
        .serve_at("/StatusNotifierWatcher", Desktop);
      let _desktop = zbus::block_on(desktop.build()).unwrap();
      assert!(is_there().unwrap());
    }
  }
}
