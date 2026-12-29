//! Colors of the existing UI, converted from the CSS tokens in
//! `hardviz/frontend/src/index.css`.

use std::rc::Rc;

use gpui::{App, Global, Hsla, WindowAppearance, rgba};
use gpui_component::{Theme, ThemeMode, ThemeSet};
use serde_json::json;

use crate::settings::{Settings, ThemeChoice};

/// Card radius of the existing UI (`rounded-2xl` under `--radius: 1rem`).
pub const CARD_RADIUS: f32 = 16.;

/// One theme, as `0xRRGGBBAA`.
struct Tokens {
  dark: bool,
  background: u32,
  foreground: u32,
  card: u32,
  popover: u32,
  primary: u32,
  primary_foreground: u32,
  secondary: u32,
  muted: u32,
  muted_foreground: u32,
  /// Background of the side menu.
  accent: u32,
  border: u32,
  input: u32,
  /// Red that stays readable as text on `card`.
  danger: u32,
  gauge_rim: u32,
  gauge_face: u32,
  usage: u32,
  temperature: u32,
  storage: u32,
  process: u32,
}

const LIGHT: Tokens = Tokens {
  dark: false,
  background: 0xe4e4e7ff,
  foreground: 0x020817ff,
  card: 0xd4d4d8ff,
  popover: 0xffffffff,
  primary: 0x0f172aff,
  primary_foreground: 0xf8fafcff,
  secondary: 0xf1f5f9ff,
  muted: 0xf1f5f9ff,
  // The CSS value #64748b has a contrast of only 3.2 on this card color.
  muted_foreground: 0x475569ff,
  accent: 0xf1f5f9ff,
  border: 0xb8bcc6ff,
  input: 0xe2e8f0ff,
  danger: 0xb91c1cff,
  gauge_rim: 0xf4f4f5ff,
  gauge_face: 0xe4e4e780,
  usage: 0x2a9d90ff,
  temperature: 0x274754ff,
  storage: 0x61a3e6ff,
  process: 0xb96bcbff,
};

const DARK: Tokens = Tokens {
  dark: true,
  background: 0x101828ff,
  foreground: 0xf8fafcff,
  card: 0x020618cc,
  popover: 0x020817ff,
  primary: 0xf8fafcff,
  primary_foreground: 0x0f172aff,
  secondary: 0x1e293bff,
  muted: 0x1e293bff,
  muted_foreground: 0x94a3b8ff,
  accent: 0x1e293bff,
  border: 0x1e293bff,
  input: 0x5c667aff,
  danger: 0xf87171ff,
  gauge_rim: 0x1e293bff,
  gauge_face: 0x020618b3,
  usage: 0x2eb88aff,
  temperature: 0xe88c30ff,
  storage: 0x80c3ffff,
  process: 0xf1b4ffff,
};

const DARK_PLUS: Tokens = Tokens {
  background: 0x000000ff,
  foreground: 0xe4e4e4ff,
  card: 0x0b0b0bff,
  popover: 0x0b0b0bff,
  primary: 0x4671b7ff,
  primary_foreground: 0xffffffff,
  secondary: 0x232933ff,
  muted: 0x1a1a1aff,
  accent: 0x171f2eff,
  border: 0x262626ff,
  input: 0x6f6f6fff,
  gauge_rim: 0x1a1a1aff,
  gauge_face: 0x00000099,
  storage: 0x7abdffff,
  process: 0xe7aaf5ff,
  ..DARK
};

/// Colors that do not depend on the theme: the user-facing defaults of
/// `line_graph_color` and the archive chart colors.
pub mod metric {
  pub const CPU: u32 = 0x4bc0c0ff;
  pub const MEMORY: u32 = 0xff6384ff;
  pub const GPU: u32 = 0xffce56ff;
  pub const TEMPERATURE: u32 = 0xfec039ff;
  pub const GPU_MEMORY: u32 = 0x5797ffff;
  pub const MOTHERBOARD: u32 = 0x54b66eff;
  pub const PLATFORM: u32 = 0x9aaedcff;
  pub const NETWORK: u32 = 0x00bcffff;
  pub const GOOD: u32 = 0x00bc7dff;
  pub const WARNING: u32 = 0xfe9a00ff;
  pub const CRITICAL: u32 = 0xfb2c36ff;
  pub const UNKNOWN: u32 = 0x9f9fa9ff;
}

pub fn color(value: u32) -> Hsla {
  rgba(value).into()
}

#[derive(Clone, Copy)]
pub struct Palette {
  pub background: Hsla,
  pub foreground: Hsla,
  pub card: Hsla,
  pub primary: Hsla,
  pub primary_foreground: Hsla,
  pub muted: Hsla,
  pub muted_foreground: Hsla,
  pub accent: Hsla,
  pub danger: Hsla,
  pub gauge_rim: Hsla,
  pub gauge_face: Hsla,
  pub usage: Hsla,
  pub temperature: Hsla,
  pub storage: Hsla,
  pub process: Hsla,
}

impl Global for Palette {}

impl From<&Tokens> for Palette {
  fn from(tokens: &Tokens) -> Self {
    Self {
      background: color(tokens.background),
      foreground: color(tokens.foreground),
      card: color(tokens.card),
      primary: color(tokens.primary),
      primary_foreground: color(tokens.primary_foreground),
      muted: color(tokens.muted),
      muted_foreground: color(tokens.muted_foreground),
      accent: color(tokens.accent),
      danger: color(tokens.danger),
      gauge_rim: color(tokens.gauge_rim),
      gauge_face: color(tokens.gauge_face),
      usage: color(tokens.usage),
      temperature: color(tokens.temperature),
      storage: color(tokens.storage),
      process: color(tokens.process),
    }
  }
}

impl Palette {
  pub fn get(cx: &App) -> Self {
    *cx.global::<Self>()
  }
}

fn resolve(choice: ThemeChoice, os: WindowAppearance) -> &'static Tokens {
  match choice {
    ThemeChoice::Light => &LIGHT,
    ThemeChoice::Dark => &DARK,
    ThemeChoice::DarkPlus => &DARK_PLUS,
    ThemeChoice::System => match os {
      WindowAppearance::Dark | WindowAppearance::VibrantDark => &DARK,
      WindowAppearance::Light | WindowAppearance::VibrantLight => &LIGHT,
    },
  }
}

/// Apply the chosen theme to the app's own palette and to gpui-component.
pub fn apply(cx: &mut App) {
  let tokens = resolve(Settings::get(cx).values().theme, cx.window_appearance());
  cx.set_global(Palette::from(tokens));

  let mode = if tokens.dark {
    ThemeMode::Dark
  } else {
    ThemeMode::Light
  };
  let set: ThemeSet =
    serde_json::from_value(component_theme(tokens)).expect("theme built from constants");
  Theme::update(cx, |theme| {
    for config in set.themes {
      let config = Rc::new(config);
      if tokens.dark {
        theme.dark_theme = config;
      } else {
        theme.light_theme = config;
      }
    }
  });
  Theme::change(mode, None, cx);
  cx.refresh_windows();
}

fn component_theme(tokens: &Tokens) -> serde_json::Value {
  let hex = |value: u32| format!("#{value:08x}");
  json!({
    "name": "HardwareVisualizer",
    "themes": [{
      "name": "HardwareVisualizer",
      "mode": if tokens.dark { "dark" } else { "light" },
      "radius": 12,
      "radius.lg": 16,
      "colors": {
        "background": hex(tokens.background),
        "foreground": hex(tokens.foreground),
        "border": hex(tokens.border),
        "input.border": hex(tokens.input),
        "ring": hex(tokens.muted_foreground),
        "muted.background": hex(tokens.muted),
        "muted.foreground": hex(tokens.muted_foreground),
        "accent.background": hex(tokens.muted),
        "accent.foreground": hex(tokens.foreground),
        "popover.background": hex(tokens.popover),
        "popover.foreground": hex(tokens.foreground),
        "primary.background": hex(tokens.primary),
        "primary.foreground": hex(tokens.primary_foreground),
        "secondary.background": hex(tokens.secondary),
        "secondary.foreground": hex(tokens.foreground),
        "tab_bar.segmented.background": hex(tokens.muted),
        "tab.active.background": hex(tokens.background),
        "tab.active.foreground": hex(tokens.foreground),
        "tab.foreground": hex(tokens.muted_foreground),
        "switch.background": hex(tokens.input),
      }
    }]
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn every_component_theme_parses() {
    for tokens in [&LIGHT, &DARK, &DARK_PLUS] {
      let set: ThemeSet = serde_json::from_value(component_theme(tokens)).unwrap();
      assert_eq!(set.themes.len(), 1);
    }
  }

  #[test]
  fn system_follows_the_os_and_a_fixed_choice_does_not() {
    assert!(resolve(ThemeChoice::System, WindowAppearance::Dark).dark);
    assert!(!resolve(ThemeChoice::System, WindowAppearance::Light).dark);
    assert!(!resolve(ThemeChoice::Light, WindowAppearance::Dark).dark);
  }
}
