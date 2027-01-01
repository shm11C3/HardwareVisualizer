//! The small window beside the Windows taskbar with the readings of the tray.

use gpui::{
  AnyWindowHandle, App, Bounds, Context, DisplayId, FocusHandle, Global, IntoElement,
  KeyDownEvent, Pixels, Point, Render, Role, Size, WeakEntity, Window,
  WindowBackgroundAppearance, WindowBounds, WindowKind, WindowOptions, div, point,
  prelude::*, px, size,
};
use gpui_component::{
  Root, Sizable,
  button::{Button, ButtonVariants},
};
use hardviz_product_analytics::{Capability, ProductEvent};
use tray_icon::Rect;
use windows::Win32::{
  Foundation::POINT,
  Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromPoint},
  UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI},
};

use super::widget::Metric;
use crate::{
  appearance::theme::Palette,
  backend::Backend,
  saved::folders::IDENTIFIER,
  text::i18n::{Text, t},
  ui::{
    icon::{Icon, icon},
    label::named,
    parts::numeric,
  },
  window::main_window,
};

/// Room for every reading.
const SIZE: Size<Pixels> = size(px(300.), px(160.));
/// Between the window and the tray icon or an edge of the screen.
const GAP: Pixels = px(12.);

enum State {
  Closed,
  Opening,
  Open(AnyWindowHandle, WeakEntity<Flyout>),
}

impl Global for State {}

/// Opens the window beside the tray icon at `icon`, or closes it.
pub fn toggle(icon: Rect, cx: &mut App) {
  match cx.try_global::<State>() {
    Some(State::Opening) => {}
    Some(State::Open(..)) => close(cx),
    Some(State::Closed) | None => open(icon, cx),
  }
}

/// Also needed before the app can end with its last window.
pub fn close(cx: &mut App) {
  if let Some(State::Open(window, _)) = cx.try_global::<State>() {
    let window = *window;
    let _ = window.update(cx, |_, window, _| window.remove_window());
    cx.set_global(State::Closed);
  }
}

/// For the window itself, which has to finish handling its input first.
fn close_soon(cx: &App) {
  cx.spawn(async |cx| cx.update(close)).detach();
}

/// The readings changed.
pub fn refresh(cx: &mut App) {
  if let Some(State::Open(_, flyout)) = cx.try_global::<State>() {
    let _ = flyout.clone().update(cx, |_, cx| cx.notify());
  }
}

fn open(icon: Rect, cx: &mut App) {
  let Some((display_id, bounds)) = bounds(icon, cx) else {
    tracing::warn!("no display for the tray flyout");
    return main_window::show(cx);
  };
  let opened = Capability::TrayWidgetOpened;
  Backend::get(cx).record(ProductEvent::Capability(opened));
  cx.set_global(State::Opening);
  let options = WindowOptions {
    window_bounds: Some(WindowBounds::Windowed(bounds)),
    display_id: Some(display_id),
    titlebar: None,
    kind: WindowKind::PopUp,
    is_movable: false,
    is_resizable: false,
    is_minimizable: false,
    window_background: WindowBackgroundAppearance::Transparent,
    ..WindowOptions::default()
  };
  cx.spawn(async move |cx| {
    let flyout = cx.new(|cx| Flyout {
      focus: cx.focus_handle(),
    });
    let content = flyout.downgrade();
    let window = cx.update(|cx| {
      cx.open_window(options, move |window, cx| {
        window.set_window_title(IDENTIFIER);
        window.on_window_should_close(cx, |_, cx| {
          cx.set_global(State::Closed);
          true
        });
        // Also runs once now. The main window may not be there to follow the system.
        window
          .observe_window_appearance(|_, cx| crate::appearance::theme::apply(cx))
          .detach();
        flyout.read(cx).focus.clone().focus(window, cx);
        cx.new(|cx| Root::new(flyout, window, cx))
      })
    });
    let window = window.await;
    cx.update(|cx| match window {
      Ok(window) => cx.set_global(State::Open(window.into(), content)),
      Err(error) => {
        tracing::error!("could not open the tray flyout: {error:#}");
        cx.set_global(State::Closed);
        main_window::show(cx);
      }
    });
  })
  .detach();
}

/// Windows gives the place of the icon in real pixels. GPUI divides them by the
/// scale of the display.
fn bounds(icon: Rect, cx: &App) -> Option<(DisplayId, Bounds<Pixels>)> {
  let corner = POINT {
    x: icon.position.x as i32,
    y: icon.position.y as i32,
  };
  let (mut dpi, mut same) = (0, 0);
  // SAFETY: only reads which display is at a point, and its scale.
  let monitor = unsafe {
    let monitor = MonitorFromPoint(corner, MONITOR_DEFAULTTONEAREST);
    GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut same).ok()?;
    monitor
  };
  let display = cx.find_display(DisplayId::new(monitor.0 as u64))?;
  let scale = f64::from(dpi) / 96.;
  let logical = |value: f64| px((value / scale) as f32);
  let icon = Bounds::new(
    point(logical(icon.position.x), logical(icon.position.y)),
    size(
      logical(icon.size.width.into()),
      logical(icon.size.height.into()),
    ),
  );
  let origin = place(icon, display.visible_bounds());
  Some((display.id(), Bounds::new(origin, SIZE)))
}

/// Beside the icon, on the side away from the taskbar. `screen` is the part of
/// the display that the taskbar leaves free.
fn place(icon: Bounds<Pixels>, screen: Bounds<Pixels>) -> Point<Pixels> {
  let middle = icon.center() - point(SIZE.width / 2., SIZE.height / 2.);
  let origin = if icon.bottom() <= screen.top() {
    point(middle.x, icon.bottom() + GAP)
  } else if icon.right() <= screen.left() {
    point(icon.right() + GAP, middle.y)
  } else if icon.left() >= screen.right() {
    point(icon.left() - SIZE.width - GAP, middle.y)
  } else {
    point(middle.x, icon.top() - SIZE.height - GAP)
  };
  let last = screen.bottom_right() - point(SIZE.width + GAP, SIZE.height + GAP);
  point(
    origin.x.min(last.x).max(screen.left() + GAP),
    origin.y.min(last.y).max(screen.top() + GAP),
  )
}

struct Flyout {
  focus: FocusHandle,
}

impl Render for Flyout {
  fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
    let palette = Palette::get(cx);
    let button = |id, symbol, label| {
      Button::new(id)
        .ghost()
        .small()
        .icon(gpui_component::Icon::default().path(symbol))
        .tooltip(t(cx, label))
        .accessibility_label(t(cx, label))
    };
    let header = div()
      .flex()
      .items_center()
      .gap_1()
      .child(
        div()
          .flex_1()
          .text_size(px(13.))
          .text_color(palette.muted_foreground)
          .child(IDENTIFIER),
      )
      .child(
        button("open", "icons/external-link.svg", Text::OpenMainWindow).on_click(
          |_, _, cx| {
            close_soon(cx);
            main_window::show(cx);
          },
        ),
      )
      .child(
        button("close", "icons/close.svg", Text::Close)
          .on_click(|_, _, cx| close_soon(cx)),
      );
    let readings = super::shown_readings(cx).iter().map(|(metric, text)| {
      let name = t(cx, metric.label());
      let symbol = match metric {
        Metric::Cpu => Icon::Cpu,
        Metric::Gpu => Icon::GraphicsCard,
        Metric::GpuTemp => Icon::ThermometerLine,
      };
      let row = div()
        .id(name)
        .role(Role::Meter)
        .aria_label(format!("{name} {text}"))
        .flex()
        .items_center()
        .gap_2()
        .text_size(px(14.))
        .child(icon(symbol, px(18.), palette.muted_foreground))
        .child(div().flex_1().child(name))
        .child(numeric(text.clone()).text_size(px(16.)));
      named(row)
    });
    div()
      .id("tray-flyout")
      .role(Role::Dialog)
      .aria_label(IDENTIFIER)
      .track_focus(&self.focus)
      .on_key_down(|event: &KeyDownEvent, _, cx| {
        if event.keystroke.key == "escape" {
          close_soon(cx);
        }
      })
      .flex()
      .flex_col()
      .size_full()
      .pl_4()
      .pr_3()
      .py_2()
      .rounded(px(8.))
      .border_1()
      .border_color(palette.muted_foreground.opacity(0.3))
      .bg(palette.background)
      .text_color(palette.foreground)
      .child(header)
      .child(
        div()
          .flex()
          .flex_col()
          .flex_1()
          .justify_center()
          .gap_2()
          .pr_1()
          .children(readings),
      )
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  /// The place for an icon of 24 by 24, on a display of 1920 by 1080 whose
  /// taskbar takes 48 of one edge.
  fn placed(icon: (f32, f32), free: [f32; 4]) -> (f32, f32) {
    let [left, top, right, bottom] = free.map(px);
    let icon = Bounds::new(point(px(icon.0), px(icon.1)), size(px(24.), px(24.)));
    let screen = Bounds::from_corners(point(left, top), point(right, bottom));
    let origin = place(icon, screen);
    (origin.x.as_f32(), origin.y.as_f32())
  }

  #[test]
  fn it_opens_beside_the_icon_and_away_from_the_taskbar() {
    let bottom = [0., 0., 1920., 1032.];
    assert_eq!(placed((1500., 1044.), bottom), (1362., 860.));
    let top = [0., 48., 1920., 1080.];
    assert_eq!(placed((1500., 12.), top), (1362., 60.));
    let left = [48., 0., 1920., 1080.];
    assert_eq!(placed((12., 700.), left), (60., 632.));
    let right = [0., 0., 1872., 1080.];
    assert_eq!(placed((1884., 700.), right), (1560., 632.));
  }

  #[test]
  fn it_stays_on_the_screen() {
    let bottom = [0., 0., 1920., 1032.];
    assert_eq!(placed((1890., 1044.), bottom), (1608., 860.));
    let second_display = [1920., 0., 3840., 1032.];
    assert_eq!(placed((1925., 1044.), second_display), (1932., 860.));
  }
}
