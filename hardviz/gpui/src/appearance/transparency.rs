//! Lets what is behind the main window show through it. The settings are those
//! of 1.x.

use gpui::{App, Global, Window, WindowBackgroundAppearance};
use serde::{Deserialize, Serialize};

use crate::{
  appearance::theme,
  saved::settings::{Settings, Values},
  text::i18n::Text,
};

/// Less would leave nothing to read.
pub const LEAST_OPACITY: u8 = 20;

/// In percent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowOpacity(pub u8);

impl Default for WindowOpacity {
  fn default() -> Self {
    Self(86)
  }
}

/// What 1.x calls the blur in pixels, or on macOS a range for each material.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct GlassBlur(pub u8);

impl Default for GlassBlur {
  fn default() -> Self {
    Self(10)
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Blur {
  Off,
  Low,
  Medium,
  High,
}

impl Blur {
  /// Only macOS has more than one.
  pub const ALL: &[Self] = if cfg!(target_os = "macos") {
    &[Self::Off, Self::Low, Self::Medium, Self::High]
  } else {
    &[Self::Off, Self::Medium]
  };

  pub fn label(self) -> Text {
    match self {
      Self::Off => Text::BlurOff,
      Self::Low => Text::BlurLow,
      Self::Medium if Self::ALL.len() == 2 => Text::BlurOn,
      Self::Medium => Text::BlurMedium,
      Self::High => Text::BlurHigh,
    }
  }
}

impl From<GlassBlur> for Blur {
  fn from(blur: GlassBlur) -> Self {
    match blur.0 {
      0 => Self::Off,
      _ if Self::ALL.len() == 2 => Self::Medium,
      1..=10 => Self::Low,
      11..=20 => Self::Medium,
      _ => Self::High,
    }
  }
}

impl From<Blur> for GlassBlur {
  fn from(blur: Blur) -> Self {
    Self(match blur {
      Blur::Off => 0,
      Blur::Low => 8,
      Blur::Medium => 16,
      Blur::High => 26,
    })
  }
}

/// While the slider moves, before it is saved.
#[derive(Default)]
struct Preview(Option<u8>);

impl Global for Preview {}

/// Shows an opacity that is not saved yet. `None` shows the saved one.
pub fn preview(opacity: Option<u8>, cx: &mut App) {
  cx.default_global::<Preview>().0 = opacity;
  theme::apply(cx);
}

pub fn is_previewing(cx: &App) -> bool {
  cx.try_global::<Preview>().is_some_and(|it| it.0.is_some())
}

/// In percent.
fn chosen(cx: &App) -> Option<f32> {
  let values = Settings::get(cx).values();
  let preview = cx.try_global::<Preview>().and_then(|preview| preview.0);
  let opacity = preview.unwrap_or(values.window_opacity.0);
  values
    .transparent_ui
    .then(|| f32::from(opacity.clamp(LEAST_OPACITY, 100)))
}

/// Of the background of the main window.
pub fn window(cx: &App) -> f32 {
  chosen(cx).map_or(1., |opacity| opacity / 100.)
}

/// Of the panels, which lie on that background.
pub fn panels(cx: &App) -> f32 {
  chosen(cx).map_or(1., |opacity| (opacity * 0.0064).clamp(0.34, 0.7))
}

fn appearance(values: &Values) -> WindowBackgroundAppearance {
  if !values.transparent_ui {
    WindowBackgroundAppearance::Opaque
  } else if cfg!(target_os = "macos") || Blur::from(values.glass_blur) == Blur::Off {
    // GPUI has one blur; macOS gets its materials from below.
    WindowBackgroundAppearance::Transparent
  } else {
    WindowBackgroundAppearance::Blurred
  }
}

/// Tells the system about the settings.
pub fn apply(window: &Window, cx: &App) {
  let values = Settings::get(cx).values();
  window.set_background_appearance(appearance(values));
  #[cfg(target_os = "macos")]
  material::apply(
    window,
    if values.transparent_ui {
      values.glass_blur.into()
    } else {
      Blur::Off
    },
  );
}

#[cfg(target_os = "macos")]
mod material {
  use gpui::Window;
  use objc2::{MainThreadMarker, MainThreadOnly};
  use objc2_app_kit::{
    NSAutoresizingMaskOptions, NSView, NSVisualEffectBlendingMode,
    NSVisualEffectMaterial, NSVisualEffectState, NSVisualEffectView,
    NSWindowOrderingMode,
  };
  use raw_window_handle::{HasWindowHandle, RawWindowHandle};

  use super::Blur;

  /// Puts the material under everything that GPUI draws.
  pub fn apply(window: &Window, blur: Blur) {
    let handle = HasWindowHandle::window_handle(window).map(|handle| handle.as_raw());
    let (Ok(RawWindowHandle::AppKit(handle)), Some(main_thread)) =
      (handle, MainThreadMarker::new())
    else {
      return;
    };
    // SAFETY: GPUI's own view, which lives as long as the window, and this is the
    // main thread.
    let view: &NSView = unsafe { handle.ns_view.cast().as_ref() };
    let Some(content) = view.window().and_then(|window| window.contentView()) else {
      return;
    };
    for view in content.subviews().to_vec() {
      if view.downcast_ref::<NSVisualEffectView>().is_some() {
        view.removeFromSuperview();
      }
    }
    let material = match blur {
      Blur::Off => return,
      Blur::Low => NSVisualEffectMaterial::HUDWindow,
      Blur::Medium => NSVisualEffectMaterial::Menu,
      Blur::High => NSVisualEffectMaterial::UnderWindowBackground,
    };
    let effect = NSVisualEffectView::initWithFrame(
      NSVisualEffectView::alloc(main_thread),
      content.bounds(),
    );
    effect.setMaterial(material);
    effect.setBlendingMode(NSVisualEffectBlendingMode::BehindWindow);
    effect.setState(NSVisualEffectState::FollowsWindowActiveState);
    effect.setAutoresizingMask(
      NSAutoresizingMaskOptions::ViewWidthSizable
        | NSAutoresizingMaskOptions::ViewHeightSizable,
    );
    content.addSubview_positioned_relativeTo(&effect, NSWindowOrderingMode::Below, None);
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn every_blur_is_read_back_as_it_was_saved() {
    for blur in Blur::ALL {
      assert_eq!(Blur::from(GlassBlur::from(*blur)), *blur);
    }
    assert_ne!(Blur::from(GlassBlur::default()), Blur::Off);
  }

  #[test]
  fn the_window_is_only_transparent_when_asked_to() {
    let mut values = Values::default();
    assert_eq!(appearance(&values), WindowBackgroundAppearance::Opaque);
    values.transparent_ui = true;
    assert_ne!(appearance(&values), WindowBackgroundAppearance::Opaque);
    values.glass_blur = Blur::Off.into();
    assert_eq!(appearance(&values), WindowBackgroundAppearance::Transparent);
  }
}
