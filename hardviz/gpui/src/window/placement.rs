//! On which display a window opens, and where on it.

use std::path::Path;

use gpui::{App, Bounds, DisplayId, Pixels, Size, WindowBounds, point, px, size};
use serde::Deserialize;
use uuid::Uuid;

use crate::saved::{
  document,
  view_state::{Placement, ViewState},
};

/// What a window needs to open where it was.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Place {
  pub bounds: WindowBounds,
  /// GPUI opens a window on the primary display when it is not told another one.
  pub display: Option<DisplayId>,
}

/// A connected display. The coordinates of two displays can overlap: on macOS each
/// has its own zero, and on Windows each is divided by its own scale.
#[derive(Debug, Clone, Copy)]
struct Display {
  id: DisplayId,
  uuid: Option<Uuid>,
  bounds: Bounds<Pixels>,
  /// Without the taskbar, the menu bar and the Dock.
  room: Bounds<Pixels>,
}

/// The primary display comes first.
fn displays(cx: &App) -> Vec<Display> {
  let primary = cx.primary_display().map(|display| display.id());
  let mut displays: Vec<_> = cx
    .displays()
    .iter()
    .map(|display| Display {
      id: display.id(),
      uuid: display.uuid().ok(),
      bounds: display.bounds(),
      room: display.visible_bounds(),
    })
    .collect();
  displays.sort_by_key(|display| Some(display.id) != primary);
  displays
}

/// Where a window was, or as near to it as the connected displays allow.
pub fn place(saved: Placement, cx: &App) -> Place {
  place_on(saved, &displays(cx))
}

fn place_on(saved: Placement, displays: &[Display]) -> Place {
  let mut bounds = Bounds::new(
    point(px(saved.x), px(saved.y)),
    size(px(saved.width), px(saved.height)),
  );
  // GPUI drops the size as well when the center is not on the display.
  let holds = |display: &&Display| display.bounds.contains(&bounds.center());
  let same = |display: &&Display| display.uuid.is_some() && display.uuid == saved.display;
  let display = displays
    .iter()
    .find(same)
    .or_else(|| displays.iter().find(holds))
    .or(displays.first());
  if let Some(display) = display.filter(|display| !holds(display)) {
    bounds = centered(bounds.size, display.room);
  }
  Place {
    bounds: if saved.maximized {
      WindowBounds::Maximized(bounds)
    } else {
      WindowBounds::Windowed(bounds)
    },
    display: display.map(|display| display.id),
  }
}

/// In the middle of `room`, and no larger than fits there.
pub fn centered(wanted: Size<Pixels>, room: Bounds<Pixels>) -> Bounds<Pixels> {
  // GPUI adds the title bar and borders on top of this size.
  let size = size(
    wanted.width.min(room.size.width - px(16.)),
    wanted.height.min(room.size.height - px(40.)),
  );
  Bounds::centered_at(room.center(), size)
}

/// The main window in the file where 1.x keeps it, in real pixels.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Old {
  x: f32,
  y: f32,
  /// Where it was before it was maximized.
  prev_x: f32,
  prev_y: f32,
  width: f32,
  height: f32,
  maximized: bool,
  fullscreen: bool,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct OldFile {
  main: Option<Old>,
}

/// A display with what it takes to convert the coordinates of 1.x.
#[derive(Debug, Clone, Copy)]
struct Screen {
  display: Display,
  /// Its corner in the space that all displays share, in real pixels.
  corner: (f32, f32),
  /// `None` where GPUI tells the scale only of a window.
  scale: Option<f32>,
  /// From the corner of a window, which 1.x keeps, to the place that GPUI calls its
  /// origin, in real pixels.
  frame: (f32, f32),
}

/// Until this app has saved a place of its own, the window opens where 1.x left it.
pub fn take_over(folder: &Path, cx: &mut App) {
  if ViewState::get(cx).window.is_some() {
    return;
  }
  let old = document::read::<OldFile>(&folder.join(".window-state.json"));
  let placement = match old {
    Ok(old) => old.main.and_then(|old| convert(&old, &screens(cx))),
    Err(error) => {
      tracing::warn!(%error, "could not read the window state of 1.x");
      None
    }
  };
  if placement.is_some() {
    ViewState::update(cx, |state| state.window = placement);
  }
}

fn convert(old: &Old, screens: &[Screen]) -> Option<Placement> {
  // In full screen 1.x saves the size of the screen.
  if old.fullscreen || old.width <= 0. || old.height <= 0. {
    return None;
  }
  let (x, y) = if old.maximized {
    (old.prev_x, old.prev_y)
  } else {
    (old.x, old.y)
  };
  let on = |screen: &Screen| {
    let scale = screen.scale.unwrap_or(1.);
    let relative = |value: f32, corner: f32| (value - corner) / scale;
    let origin = screen.display.bounds.origin;
    let mut placement = Placement {
      x: origin.x.as_f32() + relative(x + screen.frame.0, screen.corner.0),
      y: origin.y.as_f32() + relative(y + screen.frame.1, screen.corner.1),
      width: old.width / scale,
      height: old.height / scale,
      maximized: old.maximized,
      display: screen.display.uuid,
    };
    let center = point(
      px(placement.x + placement.width / 2.),
      px(placement.y + placement.height / 2.),
    );
    let bounds = screen.display.bounds;
    let fits = placement.width <= bounds.size.width.as_f32()
      && placement.height <= bounds.size.height.as_f32();
    // Real pixels that were not divided can be larger than the display. With a known
    // scale the user has made the window that large, for example across two displays.
    if !fits && screen.scale.is_none() {
      let size = size(px(placement.width), px(placement.height));
      let fitted = centered(size, screen.display.room);
      placement.x = fitted.origin.x.as_f32();
      placement.y = fitted.origin.y.as_f32();
      placement.width = fitted.size.width.as_f32();
      placement.height = fitted.size.height.as_f32();
    }
    (placement, bounds.contains(&center), fits)
  };
  let placements: Vec<_> = screens.iter().map(on).collect();
  // On macOS the same numbers can be on two displays with different scales. Then the
  // larger window is taken if it fits, because the other one could be too small to use.
  // On other systems the displays do not overlap in real pixels.
  let holding = placements.iter().filter(|(_, holds, _)| *holds).max_by(
    |(a, _, a_fits), (b, _, b_fits)| a_fits.cmp(b_fits).then(a.width.total_cmp(&b.width)),
  );
  holding
    .or(placements.first())
    .map(|(placement, ..)| *placement)
}

fn screens(cx: &App) -> Vec<Screen> {
  displays(cx).into_iter().filter_map(screen).collect()
}

#[cfg(windows)]
fn screen(display: Display) -> Option<Screen> {
  use windows::Win32::{
    Graphics::Gdi::HMONITOR,
    UI::{
      HiDpi::{GetDpiForMonitor, GetSystemMetricsForDpi, MDT_EFFECTIVE_DPI},
      WindowsAndMessaging::{
        SM_CXPADDEDBORDER, SM_CXSIZEFRAME, SM_CYCAPTION, SM_CYSIZEFRAME,
      },
    },
  };

  let monitor = HMONITOR(u64::from(display.id) as _);
  let (mut dpi, mut same) = (0, 0);
  // SAFETY: only reads the scale of a display.
  unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut same) }.ok()?;
  let scale = dpi as f32 / 96.;
  let origin = display.bounds.origin;
  // SAFETY: only reads a size.
  let metric = |index| unsafe { GetSystemMetricsForDpi(index, dpi) };
  let padding = metric(SM_CXPADDEDBORDER);
  let width = 2 * (metric(SM_CXSIZEFRAME) + padding);
  let height = 2 * (metric(SM_CYSIZEFRAME) + padding) + metric(SM_CYCAPTION);
  Some(Screen {
    display,
    corner: (origin.x.as_f32() * scale, origin.y.as_f32() * scale),
    scale: Some(scale),
    // GPUI counts half of the frame to each side, also of the title bar.
    frame: ((width / 2) as f32, (height / 2) as f32),
  })
}

#[cfg(target_os = "macos")]
fn screen(display: Display) -> Option<Screen> {
  use core_graphics::display::CGDisplay;

  let screen = CGDisplay::new(u32::try_from(u64::from(display.id)).ok()?);
  let mode = screen.display_mode()?;
  let scale = mode.pixel_width() as f32 / mode.width().max(1) as f32;
  let origin = screen.bounds().origin;
  Some(Screen {
    display,
    corner: (origin.x as f32 * scale, origin.y as f32 * scale),
    scale: Some(scale),
    frame: (0., 0.),
  })
}

#[cfg(target_os = "linux")]
fn screen(display: Display) -> Option<Screen> {
  let origin = display.bounds.origin;
  Some(Screen {
    display,
    corner: (origin.x.as_f32(), origin.y.as_f32()),
    scale: None,
    frame: (0., 0.),
  })
}

/// Puts a window that has just opened at `wanted`, when GPUI has not. A window starts on
/// the primary display, and when it moves to one with another scale, Windows proposes a
/// size for that scale. GPUI 0.3.0 takes it although it had already converted the size.
///
/// Leaves the window as it is when it already is there.
#[cfg(windows)]
pub fn insist(wanted: Bounds<Pixels>, window: &gpui::Window, cx: &App) {
  let Some(window) = handle(window) else {
    return;
  };
  // Windows calls GPUI back, which must not be busy with the window then.
  cx.spawn(async move |_| {
    if let Err(error) = move_to(wanted, window) {
      tracing::warn!(%error, "could not correct the size of the window");
    }
    measure(window);
  })
  .detach();
}

#[cfg(not(windows))]
pub fn insist(_: Bounds<Pixels>, _: &gpui::Window, _: &App) {}

/// Lets GPUI measure the frame of the window, before it is asked for the place and
/// before full screen, which takes the frame away.
///
/// GPUI 0.3.0 measures it too early when the window comes to a display with another
/// scale, and then goes on with the frame of the old scale. The size it reports is wrong
/// by the difference, so the window would shrink or grow each time it opens.
#[cfg(windows)]
pub fn measure_frame(window: &gpui::Window) {
  if !window.is_fullscreen()
    && let Some(window) = handle(window)
  {
    measure(window);
  }
}

#[cfg(not(windows))]
pub fn measure_frame(_: &gpui::Window) {}

/// Not for a window in full screen, which has no frame.
#[cfg(windows)]
fn measure(window: windows::Win32::Foundation::HWND) {
  use windows::Win32::{
    Foundation::{LPARAM, WPARAM},
    UI::WindowsAndMessaging::{
      IsIconic, SPI_SETNONCLIENTMETRICS, SendMessageW, WM_SETTINGCHANGE,
    },
  };

  // SAFETY: a window of this app and of this thread. The message is the one that Windows
  // sends when the user changes the size of frames. GPUI measures the frame for it and
  // does nothing else, so it may also be busy with the window.
  unsafe {
    // The frame of a minimized window is another one.
    if !IsIconic(window).as_bool() {
      let changed = WPARAM(SPI_SETNONCLIENTMETRICS.0 as usize);
      SendMessageW(window, WM_SETTINGCHANGE, Some(changed), Some(LPARAM(0)));
    }
  }
}

#[cfg(windows)]
pub fn handle(window: &gpui::Window) -> Option<windows::Win32::Foundation::HWND> {
  use raw_window_handle::{HasWindowHandle, RawWindowHandle};

  match HasWindowHandle::window_handle(window).ok()?.as_raw() {
    RawWindowHandle::Win32(handle) => {
      Some(windows::Win32::Foundation::HWND(handle.hwnd.get() as _))
    }
    _ => None,
  }
}

/// Changes only the normal place of a maximized window.
#[cfg(windows)]
fn move_to(
  wanted: Bounds<Pixels>,
  window: windows::Win32::Foundation::HWND,
) -> windows::core::Result<()> {
  use windows::Win32::{
    Foundation::RECT,
    UI::{
      HiDpi::GetDpiForWindow,
      WindowsAndMessaging::{
        GetClientRect, GetWindowPlacement, GetWindowRect, SetWindowPlacement,
        WINDOWPLACEMENT,
      },
    },
  };

  let (mut outer, mut content) = (RECT::default(), RECT::default());
  let mut placement = WINDOWPLACEMENT {
    length: size_of::<WINDOWPLACEMENT>() as u32,
    ..Default::default()
  };
  // SAFETY: only reads the state of a window of this app, into values of the right type.
  let scale = unsafe {
    GetWindowRect(window, &mut outer)?;
    GetClientRect(window, &mut content)?;
    GetWindowPlacement(window, &mut placement)?;
    GetDpiForWindow(window) as f32 / 96.
  };
  let frame = (
    (outer.right - outer.left) - (content.right - content.left),
    (outer.bottom - outer.top) - (content.bottom - content.top),
  );
  let [left, top, right, bottom] = with_frame(wanted, scale, frame);
  let place = RECT {
    left,
    top,
    right,
    bottom,
  };
  if placement.rcNormalPosition == place {
    return Ok(());
  }
  placement.rcNormalPosition = place;
  // SAFETY: the placement was read from the same window.
  unsafe { SetWindowPlacement(window, &placement) }
}

/// The edges of a window with this content in real pixels, as GPUI counts them: half of
/// the frame is on each side.
#[cfg(any(windows, test))]
fn with_frame(content: Bounds<Pixels>, scale: f32, frame: (i32, i32)) -> [i32; 4] {
  let content = content.to_device_pixels(scale);
  let (left, top) = (frame.0 / 2, frame.1 / 2);
  [
    content.left().0 - left,
    content.top().0 - top,
    content.right().0 + frame.0 - left,
    content.bottom().0 + frame.1 - top,
  ]
}

#[cfg(test)]
mod tests {
  use super::*;

  const FIRST: Uuid = Uuid::from_u128(1);
  const SECOND: Uuid = Uuid::from_u128(2);

  fn display(id: u64, uuid: Uuid, x: f32, width: f32, height: f32) -> Display {
    let bounds = Bounds::new(point(px(x), px(0.)), size(px(width), px(height)));
    Display {
      id: DisplayId::new(id),
      uuid: Some(uuid),
      bounds,
      // A taskbar at the bottom.
      room: Bounds::new(bounds.origin, bounds.size - size(px(0.), px(40.))),
    }
  }

  /// On Windows, 1920x1080 at 100% and to the right of it 3840x2160 at 200%. The
  /// second starts at half of the first.
  fn two() -> [Display; 2] {
    [
      display(7, FIRST, 0., 1_920., 1_080.),
      display(8, SECOND, 960., 1_920., 1_080.),
    ]
  }

  fn saved(x: f32, display: Option<Uuid>) -> Placement {
    Placement {
      x,
      y: 100.,
      width: 800.,
      height: 600.,
      maximized: false,
      display,
    }
  }

  fn windowed(id: u64, x: f32, y: f32, width: f32, height: f32) -> Place {
    let bounds = Bounds::new(point(px(x), px(y)), size(px(width), px(height)));
    Place {
      bounds: WindowBounds::Windowed(bounds),
      display: Some(DisplayId::new(id)),
    }
  }

  #[test]
  fn a_window_opens_on_the_display_it_was_on() {
    // The position is on both of them.
    let first = place_on(saved(1_000., Some(FIRST)), &two());
    assert_eq!(first, windowed(7, 1_000., 100., 800., 600.));
    let second = place_on(saved(1_000., Some(SECOND)), &two());
    assert_eq!(second, windowed(8, 1_000., 100., 800., 600.));

    // Without a name, or with one that the system has changed, the position decides.
    for unnamed in [None, Some(Uuid::from_u128(3))] {
      let place = place_on(saved(2_000., unnamed), &two());
      assert_eq!(place, windowed(8, 2_000., 100., 800., 600.));
    }
  }

  #[test]
  fn a_window_whose_place_is_gone_keeps_its_size() {
    let only = &two()[..1];
    let place = place_on(saved(2_000., Some(SECOND)), only);
    assert_eq!(place, windowed(7, 560., 220., 800., 600.));

    // Also when it was maximized, and unless it has become too large.
    let large = Placement {
      width: 3_000.,
      height: 2_000.,
      maximized: true,
      ..saved(2_000., Some(SECOND))
    };
    let expected = windowed(7, 8., 20., 1_904., 1_000.).bounds.get_bounds();
    let place = place_on(large, only);
    assert_eq!(place.bounds, WindowBounds::Maximized(expected));

    // Without a list of displays the system has to decide.
    let place = place_on(saved(2_000., None), &[]);
    assert_eq!(place.display, None);
    assert_eq!(place.bounds.get_bounds().origin.x, px(2_000.));
  }

  fn old(x: f32, y: f32) -> Old {
    Old {
      x,
      y,
      width: 1_600.,
      height: 1_200.,
      ..Default::default()
    }
  }

  #[test]
  fn the_place_in_1_x_is_converted_with_the_scale_of_its_display() {
    let [first, second] = two();
    let screen = |display, corner, scale| Screen {
      display,
      corner: (corner, 0.),
      scale: Some(scale),
      frame: (0., 0.),
    };
    let screens = [screen(first, 0., 1.), screen(second, 1_920., 2.)];
    let placed = |old: Old| convert(&old, &screens).unwrap();
    assert_eq!(
      placed(old(2_000., 200.)),
      saved(1_000., Some(SECOND)),
      "half the size, and 40 to the right of its display"
    );
    assert_eq!(placed(old(100., 50.)).width, 1_600.);

    // A maximized window is where it was before, not in the corner of its display.
    let maximized = Old {
      prev_x: 2_000.,
      prev_y: 200.,
      maximized: true,
      ..old(1_904., -16.)
    };
    let expected = Placement {
      maximized: true,
      ..saved(1_000., Some(SECOND))
    };
    assert_eq!(placed(maximized), expected);

    // Each display has its own zero on macOS.
    let second = display(8, SECOND, 0., 1_920., 1_080.);
    let screens = [screen(first, 0., 2.), screen(second, 3_840., 2.)];
    let placed = convert(&old(3_920., 200.), &screens).unwrap();
    assert_eq!(placed, saved(40., Some(SECOND)));

    // A Retina display, and to the right of it one with a scale of 1. The numbers are
    // on both, and the first would open the window at half its size.
    let screens = [
      screen(display(7, FIRST, 0., 1_440., 900.), 0., 2.),
      screen(display(8, SECOND, 0., 1_920., 1_080.), 1_440., 1.),
    ];
    let external = Old {
      width: 1_100.,
      height: 750.,
      ..old(1_540., 100.)
    };
    let placed = convert(&external, &screens).unwrap();
    assert_eq!((placed.x, placed.width), (100., 1_100.));
    assert_eq!(placed.display, Some(SECOND));
    // On both again, but too large for the second.
    let large = Old {
      width: 2_000.,
      height: 1_400.,
      ..old(1_800., 200.)
    };
    let placed = convert(&large, &screens).unwrap();
    assert_eq!((placed.width, placed.display), (1_000., Some(FIRST)));
    // Only on the first.
    assert_eq!(convert(&old(200., 100.), &screens).unwrap().width, 800.);

    // On no display: `place_on` keeps the size.
    let placed = convert(&old(90_000., 200.), &screens).unwrap();
    assert_eq!(placed.width, 800.);
  }

  /// 1100x750 at (50, 50) on a Linux desktop at 200%, which GPUI does not tell.
  #[test]
  fn a_window_from_1_x_fits_on_a_display_with_an_unknown_scale() {
    let mut screen = Screen {
      display: two()[0],
      corner: (0., 0.),
      scale: None,
      frame: (0., 0.),
    };
    let old = Old {
      width: 2_200.,
      height: 1_500.,
      ..old(100., 100.)
    };
    let placed = convert(&old, &[screen]).unwrap();
    let expected = Placement {
      x: 8.,
      y: 20.,
      width: 1_904.,
      height: 1_000.,
      ..saved(0., Some(FIRST))
    };
    assert_eq!(placed, expected);

    // With a known scale it was that large in 1.x, too.
    screen.scale = Some(1.);
    let placed = convert(&old, &[screen]).unwrap();
    assert_eq!((placed.x, placed.width), (100., 2_200.));
  }

  /// Measured on Windows 11 at 150%, where a window of 1.x opened 11 pixels too far to
  /// the left and 28 too high.
  #[test]
  fn the_frame_of_a_window_stays_where_1_x_left_it() {
    let screen = Screen {
      display: two()[0],
      corner: (0., 0.),
      scale: Some(1.5),
      frame: (11., 28.),
    };
    let old = Old {
      width: 1_200.,
      height: 900.,
      ..old(289., 272.)
    };
    let placed = convert(&old, &[screen]).unwrap();
    assert_eq!((placed.x, placed.y), (200., 200.));

    let bounds = Bounds::new(
      point(px(placed.x), px(placed.y)),
      size(px(placed.width), px(placed.height)),
    );
    let outer = with_frame(bounds, 1.5, (22, 56));
    assert_eq!(outer, [289, 272, 289 + 1_222, 272 + 956]);
  }

  #[test]
  fn a_window_that_was_in_full_screen_or_never_shown_is_not_taken_over() {
    let screens = [Screen {
      display: two()[0],
      corner: (0., 0.),
      scale: Some(1.),
      frame: (0., 0.),
    }];
    let full = Old {
      fullscreen: true,
      ..old(0., 0.)
    };
    assert_eq!(convert(&full, &screens), None);
    assert_eq!(convert(&Old::default(), &screens), None);
  }
}
