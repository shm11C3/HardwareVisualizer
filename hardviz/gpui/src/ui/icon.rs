//! The Phosphor icons the existing UI uses, plus gpui-component's own set.

use std::borrow::Cow;

use gpui::{AssetSource, Hsla, Pixels, Result, SharedString, Styled, Svg, svg};

macro_rules! icons {
  ($($name:ident => $file:literal;)*) => {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Icon { $($name),* }

    impl Icon {
      pub fn path(self) -> &'static str {
        match self { $(Self::$name => concat!("phosphor/", $file, ".svg")),* }
      }
    }

    fn bytes(path: &str) -> Option<&'static [u8]> {
      $(if path == concat!("phosphor/", $file, ".svg") {
        return Some(include_bytes!(concat!("../../assets/icons/", $file, ".svg")));
      })*
      None
    }

    #[cfg(test)]
    const ALL: &[Icon] = &[$(Icon::$name),*];
  };
}

icons! {
  Gauge => "gauge";
  ComputerTower => "computer-tower";
  ChartLine => "chart-line";
  Gear => "gear";
  Translate => "translate";
  ThermometerSimple => "thermometer-simple";
  Power => "power";
  Shield => "shield";
  Tray => "tray";
  Palette => "palette";
  TextT => "text-t";
  DropHalf => "drop-half";
  Eyedropper => "eyedropper";
  Wave => "wave-sine";
  Eye => "eye";
  Stack => "stack";
  Clock => "clock";
  Archive => "archive";
  ClockBack => "clock-counter-clockwise";
  Puzzle => "puzzle-piece";
  ChartBar => "chart-bar";
  CircleHalf => "circle-half";
  Info => "info";
  Lock => "lock-simple";
  PlugsConnected => "plugs-connected";
  PaintBucket => "paint-bucket";
  Folder => "folder";
  Off => "prohibit-inset";
  GitHub => "github-logo";
  Clipboard => "clipboard-text";
  ExternalLink => "arrow-square-out";
  Cpu => "cpu";
  Memory => "memory";
  GraphicsCard => "graphics-card";
  CaretDoubleLeft => "caret-double-left";
  CaretDoubleRight => "caret-double-right";
  CaretUp => "caret-up";
  CaretDown => "caret-down";
  HardDrives => "hard-drives";
  Circuitry => "circuitry";
  Wifi => "wifi-high";
  Copy => "copy";
  Check => "check";
  Lightning => "lightning-duotone";
  Thermometer => "thermometer-duotone";
  ThermometerLine => "thermometer";
  Search => "magnifying-glass";
  Good => "check-circle";
  Warning => "warning-circle";
  Critical => "xcircle";
  Unknown => "question";
  List => "list-bullets";
  Monitor => "monitor";
  Grid => "grid-nine";
  Grip => "dots-six-vertical";
  Wrench => "wrench";
  AppWindow => "app-window";
  Sliders => "sliders-horizontal";
  Enlarge => "arrows-out";
  Shrink => "arrows-in";
  EnterFullScreen => "corners-out";
  LeaveFullScreen => "corners-in";
  MiniMonitor => "picture-in-picture";
  Image => "image-square";
  Plus => "plus";
  Download => "download-simple";
  Minus => "minus";
  EyeSlash => "eye-slash";
}

pub fn icon(icon: Icon, size: impl Into<Pixels>, color: Hsla) -> Svg {
  let size = size.into();
  svg()
    .path(icon.path())
    .size(size)
    .flex_none()
    .text_color(color)
}

pub struct Assets;

impl AssetSource for Assets {
  fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
    match bytes(path) {
      Some(bytes) => Ok(Some(Cow::Borrowed(bytes))),
      None => gpui_kit_assets::Assets.load(path),
    }
  }

  fn list(&self, path: &str) -> Result<Vec<SharedString>> {
    gpui_kit_assets::Assets.list(path)
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn every_icon_is_embedded() {
    for icon in ALL {
      let loaded = Assets.load(icon.path()).unwrap().unwrap();
      assert!(loaded.starts_with(b"<svg"), "{icon:?}");
    }
  }
}
