//! Colors of the existing UI, converted from the CSS tokens in
//! `hardviz/frontend/src/index.css`.

mod backdrop;

use std::{
  rc::Rc,
  sync::{Arc, OnceLock},
};

use gpui::{
  App, Global, Hsla, IntoElement, ObjectFit, ParentElement, RenderImage, SharedString,
  Styled, StyledImage, WindowAppearance, div, img, rgba,
};
use gpui_component::{ActiveTheme, Theme, ThemeMode, ThemeSet};
use serde_json::json;

use self::backdrop::{Gradient, Layer};
use crate::{
  appearance::transparency,
  saved::settings::{GraphColors, Load, Settings, ThemeChoice},
};

/// Card radius of the existing UI (`rounded-2xl` under `--radius: 1rem`).
pub const CARD_RADIUS: f32 = 16.;

/// One theme, as `0xRRGGBBAA`.
struct Tokens {
  dark: bool,
  /// Behind text and in small windows. The middle of `backdrop`, if there is one.
  background: u32,
  /// Drawn over `background` in the main window.
  backdrop: &'static [Layer],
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
  backdrop: &[],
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
  backdrop: &[],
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

const SKY: Tokens = Tokens {
  background: 0xcbeafbff,
  foreground: 0x003850ff,
  card: 0xbeddedcc,
  popover: 0xb4d3e3ff,
  primary: 0x0092bdff,
  primary_foreground: 0xe8f0f4ff,
  secondary: 0x87c8e8ff,
  muted: 0xbbd2deff,
  muted_foreground: 0x304c59ff,
  accent: 0x4aadc9ff,
  border: 0x95b3c3ff,
  input: 0x526771ff,
  gauge_face: 0xcbeafb80,
  storage: 0x25afd2ff,
  process: 0x00aab5ff,
  ..LIGHT
};

const GROVE: Tokens = Tokens {
  background: 0xc8e1c6ff,
  backdrop: &[Layer {
    gradient: Gradient::Diagonal,
    stops: &[(0., 0xd7ebdaff), (1., 0xbad8b3ff)],
  }],
  foreground: 0x0d2814ff,
  card: 0xc1e1c6cc,
  popover: 0xb8d8bdff,
  primary: 0x499537ff,
  secondary: 0xa3c9aaff,
  muted: 0xbcd6c0ff,
  accent: 0x75b168ff,
  border: 0x98b79eff,
  input: 0x57685aff,
  gauge_face: 0xd7ebda80,
  ..LIGHT
};

const SUNSET: Tokens = Tokens {
  background: 0xff9d74ff,
  backdrop: &[Layer {
    gradient: Gradient::Diagonal,
    stops: &[(0., 0xffd083ff), (0.4, 0xff966aff), (1., 0xff8386ff)],
  }],
  foreground: 0x361713ff,
  card: 0xf6cdbfcc,
  popover: 0xecc4b6ff,
  primary: 0xe85a48ff,
  primary_foreground: 0xfff6f6ff,
  secondary: 0xebad97ff,
  muted: 0xecc4b6ff,
  // The CSS value #785c52 has a contrast of only 2.6 on the backdrop.
  muted_foreground: 0x4f362eff,
  accent: 0xec785bff,
  border: 0xd5ada0ff,
  input: 0x785c52ff,
  danger: 0x991b1bff,
  gauge_face: 0xffd08380,
  ..LIGHT
};

const NEBULA: Tokens = Tokens {
  background: 0x17151aff,
  backdrop: &[
    Layer {
      gradient: Gradient::Diagonal,
      stops: &[(0., 0x060509ff), (1., 0x1f1820ff)],
    },
    Layer {
      gradient: Gradient::Circle(0.55, 0.15),
      stops: &[(0., 0x00838866), (0.8, 0x00838800)],
    },
    Layer {
      gradient: Gradient::Circle(0.65, 0.85),
      stops: &[(0., 0x7e206699), (0.8, 0x7e206600)],
    },
    Layer {
      gradient: Gradient::Circle(0.4, 0.75),
      stops: &[(0., 0x00719280), (0.75, 0x00719200)],
    },
    Layer {
      gradient: Gradient::Circle(0.8, 0.4),
      stops: &[(0., 0x7e3179a6), (0.7, 0x7e317900)],
    },
    Layer {
      gradient: Gradient::Circle(0.2, 0.3),
      stops: &[(0., 0x432b66b2), (0.6, 0x432b6600)],
    },
  ],
  foreground: 0xdfdde4ff,
  card: 0x1a1220b2,
  popover: 0x251d32cc,
  primary: 0x994caaff,
  primary_foreground: 0xf9f7feff,
  secondary: 0x553b68ff,
  muted: 0x322843ff,
  muted_foreground: 0xbfbbc9ff,
  accent: 0x2f3b97ff,
  border: 0x241e2eff,
  input: 0x6f3bb2ff,
  gauge_face: 0x17151a80,
  ..DARK
};

const ORBIT: Tokens = Tokens {
  background: 0xd4d9e1ff,
  backdrop: &[Layer {
    gradient: Gradient::Diagonal,
    stops: &[(0., 0xe1e5ebff), (1., 0xc8ced8ff)],
  }],
  foreground: 0x1f2227ff,
  card: 0xd2d8e2cc,
  popover: 0xc8ced8ff,
  primary: 0x6f819fff,
  secondary: 0xb6becbff,
  muted: 0xc8ced8ff,
  accent: 0x909fb8ff,
  border: 0xa7aebbff,
  input: 0x606369ff,
  gauge_face: 0xe1e5eb80,
  ..LIGHT
};

const CAPPUCCINO: Tokens = Tokens {
  background: 0xeae5ddff,
  backdrop: &[Layer {
    gradient: Gradient::Diagonal,
    stops: &[(0., 0xf1eee7ff), (1., 0xe3ddd3ff)],
  }],
  foreground: 0x322d22ff,
  card: 0xebe4d6cc,
  popover: 0xe3ddd3ff,
  primary: 0xa38a6eff,
  secondary: 0xd7cdb8ff,
  muted: 0xddd7c9ff,
  accent: 0xbfaa93ff,
  border: 0xc4bdb0ff,
  input: 0x67635aff,
  gauge_face: 0xf1eee780,
  ..LIGHT
};

const ESPRESSO: Tokens = Tokens {
  background: 0x2c1e16ff,
  backdrop: &[Layer {
    gradient: Gradient::Diagonal,
    stops: &[(0., 0x3a2a1fff), (1., 0x1e130eff)],
  }],
  foreground: 0xf4ede8ff,
  card: 0x45372ecc,
  popover: 0x291f18ff,
  primary: 0xddb499ff,
  secondary: 0x4b3526ff,
  muted: 0x312620ff,
  // The CSS value #94a3b8 has a contrast of only 4.5 on this card color.
  muted_foreground: 0xc4b5a8ff,
  accent: 0x6b4e3aff,
  border: 0x45372eff,
  input: 0x978d87ff,
  danger: 0xfca5a5ff,
  gauge_face: 0x3a2a1f80,
  ..DARK
};

/// Colors that do not depend on the theme: the user-facing defaults of
/// `line_graph_color` and the archive chart colors.
pub mod metric {
  pub const CPU: u32 = 0x4bc0c0ff;
  pub const MEMORY: u32 = 0xff6384ff;
  pub const GPU: u32 = 0xffce56ff;
  /// The same three, dark enough to stand out from every light card.
  pub const CPU_ON_LIGHT: u32 = 0x0f766eff;
  pub const MEMORY_ON_LIGHT: u32 = 0xbe123cff;
  pub const GPU_ON_LIGHT: u32 = 0xa16207ff;
  pub const TEMPERATURE: u32 = 0xfec039ff;
  pub const GPU_MEMORY: u32 = 0x5797ffff;
  /// The neural engine of Apple Silicon.
  pub const ANE: u32 = 0xa855f7ff;
  /// Everything on the CPU package together.
  pub const PACKAGE: u32 = 0xf59e0bff;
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

/// Red, green and blue without the transparency.
pub fn opaque(color: Hsla) -> [u8; 3] {
  let color = color.to_rgb();
  // The conversion of GPUI cuts the rest off, and the color would drift.
  [color.r, color.g, color.b].map(|part| (part.clamp(0., 1.) * 255.).round() as u8)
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
  /// Behind the main menu.
  pub menu: Hsla,
  pub danger: Hsla,
  pub gauge_rim: Hsla,
  pub gauge_face: Hsla,
  pub usage: Hsla,
  pub temperature: Hsla,
  pub storage: Hsla,
  pub process: Hsla,
  cpu: Hsla,
  memory: Hsla,
  gpu: Hsla,
}

impl Global for Palette {}

/// The picture of [`Tokens::backdrop`].
struct Backdrop {
  layers: &'static [Layer],
  picture: Option<Arc<RenderImage>>,
}

impl Global for Backdrop {}

/// Fills the main window, under everything else in it.
pub fn backdrop(cx: &App) -> impl IntoElement + use<> {
  let picture = cx.global::<Backdrop>().picture.clone();
  let backdrop = div().absolute().inset_0().opacity(transparency::window(cx));
  match picture {
    Some(picture) => backdrop.child(img(picture).size_full().object_fit(ObjectFit::Fill)),
    None => backdrop.bg(Palette::get(cx).background),
  }
}

impl Palette {
  fn new(tokens: &Tokens, chosen: &GraphColors) -> Self {
    let line = |load, on_dark, on_light| {
      let default = if tokens.dark { on_dark } else { on_light };
      chosen
        .chosen(load)
        .map_or(color(default), |[red, green, blue]| {
          color(u32::from_be_bytes([red, green, blue, 0xff]))
        })
    };
    Self {
      background: color(tokens.background),
      foreground: color(tokens.foreground),
      card: color(tokens.card),
      primary: color(tokens.primary),
      primary_foreground: color(tokens.primary_foreground),
      muted: color(tokens.muted),
      muted_foreground: color(tokens.muted_foreground),
      accent: color(tokens.accent),
      menu: color(tokens.accent),
      danger: color(tokens.danger),
      gauge_rim: color(tokens.gauge_rim),
      gauge_face: color(tokens.gauge_face),
      usage: color(tokens.usage),
      temperature: color(tokens.temperature),
      storage: color(tokens.storage),
      process: color(tokens.process),
      cpu: line(Load::Cpu, metric::CPU, metric::CPU_ON_LIGHT),
      memory: line(Load::Memory, metric::MEMORY, metric::MEMORY_ON_LIGHT),
      gpu: line(Load::Gpu, metric::GPU, metric::GPU_ON_LIGHT),
    }
  }

  /// The color of everything that shows this load.
  pub fn load(&self, load: Load) -> Hsla {
    match load {
      Load::Cpu => self.cpu,
      Load::Memory => self.memory,
      Load::Gpu => self.gpu,
    }
  }

  pub fn get(cx: &App) -> Self {
    *cx.global::<Self>()
  }
}

fn resolve(choice: ThemeChoice, os: WindowAppearance) -> &'static Tokens {
  match choice {
    ThemeChoice::Light => &LIGHT,
    ThemeChoice::Dark => &DARK,
    ThemeChoice::DarkPlus => &DARK_PLUS,
    ThemeChoice::Sky => &SKY,
    ThemeChoice::Grove => &GROVE,
    ThemeChoice::Sunset => &SUNSET,
    ThemeChoice::Nebula => &NEBULA,
    ThemeChoice::Orbit => &ORBIT,
    ThemeChoice::Cappuccino => &CAPPUCCINO,
    ThemeChoice::Espresso => &ESPRESSO,
    ThemeChoice::System => match os {
      WindowAppearance::Dark | WindowAppearance::VibrantDark => &DARK,
      WindowAppearance::Light | WindowAppearance::VibrantLight => &LIGHT,
    },
  }
}

static NUMERIC_FONT: OnceLock<SharedString> = OnceLock::new();

/// A font of this system whose digits are equally wide, so that numbers keep
/// their place from one update to the next.
pub fn numeric_font() -> SharedString {
  let found = NUMERIC_FONT.get().cloned();
  // GPUI's own name for a font that every system has.
  found.unwrap_or_else(|| ".SystemUIFont".into())
}

/// Apply the chosen theme to the app's own palette and to gpui-component.
pub fn apply(cx: &mut App) {
  let values = Settings::get(cx).values();
  let tokens = resolve(values.theme, cx.window_appearance());
  let mut palette = Palette::new(tokens, &values.line_graph_color);
  let panels = transparency::panels(cx);
  palette.card = palette.card.opacity(panels);
  palette.menu = palette.menu.opacity(panels);
  cx.set_global(palette);
  paint_backdrop(tokens.backdrop, cx);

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
  // The theme looks for an installed font once this update is done.
  cx.defer(|cx| {
    let _ = NUMERIC_FONT.set(cx.theme().mono_font_family.clone());
  });
  cx.refresh_windows();
}

/// Every changed setting applies the theme again, mostly the same one.
fn paint_backdrop(layers: &'static [Layer], cx: &mut App) {
  let previous = cx.try_global::<Backdrop>();
  if previous.is_some_and(|previous| std::ptr::eq(previous.layers, layers)) {
    return;
  }
  let previous = previous.and_then(|previous| previous.picture.clone());
  cx.set_global(Backdrop {
    layers,
    picture: backdrop::paint(layers),
  });
  if let Some(previous) = previous {
    cx.drop_image(previous, None);
  }
}

fn component_theme(tokens: &Tokens) -> serde_json::Value {
  let hex = |value: u32| format!("#{value:08x}");
  // The switch of 1.x: `neutral-800` and `neutral-950` of Tailwind in a dark theme.
  let (switch_off, switch_thumb) = if tokens.dark {
    (0x262626ff, 0x0a0a0aff)
  } else {
    (tokens.muted, 0xffffffff)
  };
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
        "switch.background": hex(switch_off),
        "switch.thumb.background": hex(switch_thumb),
        // What is behind the window's content goes on under it.
        "scrollbar.background": "#00000000",
      }
    }]
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_color_is_the_same_after_it_was_shown() {
    for value in [0x336699ff, 0x010203ff, 0xfefdfcff, 0x4bc0c0ff] {
      let [red, green, blue, _] = u32::to_be_bytes(value);
      assert_eq!(opaque(color(value)), [red, green, blue]);
    }
  }

  /// Contrast as WCAG defines it, of a color over the card and the page.
  fn contrast_on_card(line: Hsla, palette: &Palette) -> f32 {
    let luminance = |color: Hsla| {
      let [red, green, blue] = opaque(color).map(|part| {
        let part = f32::from(part) / 255.;
        if part <= 0.04045 {
          part / 12.92
        } else {
          ((part + 0.055) / 1.055).powf(2.4)
        }
      });
      0.2126 * red + 0.7152 * green + 0.0722 * blue
    };
    let line = luminance(line);
    let card = luminance(palette.background.blend(palette.card));
    (line.max(card) + 0.05) / (line.min(card) + 0.05)
  }

  #[test]
  fn the_lines_stand_out_in_every_theme() {
    for choice in ThemeChoice::ALL {
      let tokens = resolve(choice, WindowAppearance::Light);
      let palette = Palette::new(tokens, &GraphColors::default());
      for load in Load::ALL {
        let contrast = contrast_on_card(palette.load(load), &palette);
        assert!(contrast >= 3., "{choice:?} {load:?}: {contrast}");
      }
    }
  }

  #[test]
  fn every_component_theme_parses() {
    for choice in ThemeChoice::ALL {
      let tokens = resolve(choice, WindowAppearance::Dark);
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
