//! The gradients behind some themes. GPUI draws neither circles nor more than two
//! colors, so they are painted into a small picture that is stretched over the
//! window.

use std::sync::Arc;

use gpui::RenderImage;
use image::{Frame, Rgba, RgbaImage};

const WIDTH: u32 = 480;
const HEIGHT: u32 = 300;

pub enum Gradient {
  /// From the top left to the bottom right, 135° in CSS.
  Diagonal,
  /// From this point, as shares of the width and the height, to the corner
  /// farthest from it.
  Circle(f32, f32),
}

pub struct Layer {
  pub gradient: Gradient,
  /// Position from 0 to 1, and `0xRRGGBBAA`.
  pub stops: &'static [(f32, u32)],
}

/// The layers over each other, the first one at the bottom.
pub fn paint(layers: &[Layer]) -> Option<Arc<RenderImage>> {
  if layers.is_empty() {
    return None;
  }
  let picture = RgbaImage::from_fn(WIDTH, HEIGHT, |x, y| {
    let [red, green, blue] = color_at(layers, x as f32 + 0.5, y as f32 + 0.5);
    let byte = |value: f32| (value * 255.).round() as u8;
    // GPUI wants blue first.
    Rgba([byte(blue), byte(green), byte(red), 255])
  });
  Some(Arc::new(RenderImage::new(vec![Frame::new(picture)])))
}

fn color_at(layers: &[Layer], x: f32, y: f32) -> [f32; 3] {
  layers.iter().fold([0.; 3], |below, layer| {
    let (color, alpha) = mix(layer.stops, layer.gradient.position(x, y));
    std::array::from_fn(|i| color[i] * alpha + below[i] * (1. - alpha))
  })
}

impl Gradient {
  fn position(&self, x: f32, y: f32) -> f32 {
    let (width, height) = (WIDTH as f32, HEIGHT as f32);
    match *self {
      Self::Diagonal => (x + y) / (width + height),
      Self::Circle(left, top) => {
        let radius = (left.max(1. - left) * width).hypot(top.max(1. - top) * height);
        (x - left * width).hypot(y - top * height) / radius
      }
    }
  }
}

/// The color between two stops, mixed in Oklab as browsers do for the `oklch()`
/// colors of 1.x.
fn mix(stops: &[(f32, u32)], position: f32) -> ([f32; 3], f32) {
  let next = stops.partition_point(|(at, _)| *at <= position);
  let (from, to) = (
    stops[next.saturating_sub(1)],
    stops[next.min(stops.len() - 1)],
  );
  let share = if to.0 > from.0 {
    (position - from.0) / (to.0 - from.0)
  } else {
    0.
  };
  let between = |a: f32, b: f32| a + (b - a) * share;
  let ((a, a_alpha), (b, b_alpha)) = (oklab(from.1), oklab(to.1));
  let mixed = std::array::from_fn(|i| between(a[i], b[i]));
  (srgb(mixed), between(a_alpha, b_alpha))
}

/// <https://bottosson.github.io/posts/oklab/>
fn oklab(color: u32) -> ([f32; 3], f32) {
  let [red, green, blue, alpha] = color.to_be_bytes().map(|byte| byte as f32 / 255.);
  let [r, g, b] = [red, green, blue].map(|value| {
    if value <= 0.04045 {
      value / 12.92
    } else {
      ((value + 0.055) / 1.055).powf(2.4)
    }
  });
  let l = (0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
  let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
  let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
  let lab = [
    0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
    1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
    0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
  ];
  (lab, alpha)
}

fn srgb([lightness, a, b]: [f32; 3]) -> [f32; 3] {
  let l = (lightness + 0.396_337_78 * a + 0.215_803_76 * b).powi(3);
  let m = (lightness - 0.105_561_346 * a - 0.063_854_17 * b).powi(3);
  let s = (lightness - 0.089_484_18 * a - 1.291_485_5 * b).powi(3);
  [
    4.076_741_7 * l - 3.307_711_6 * m + 0.230_969_94 * s,
    -1.268_438 * l + 2.609_757_4 * m - 0.341_319_4 * s,
    -0.004_196_086_3 * l - 0.703_418_6 * m + 1.707_614_7 * s,
  ]
  .map(|value| {
    let value = value.clamp(0., 1.);
    if value <= 0.003_130_8 {
      value * 12.92
    } else {
      1.055 * value.powf(1. / 2.4) - 0.055
    }
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  fn hex(stops: &[(f32, u32)], position: f32) -> String {
    let (color, _) = mix(stops, position);
    color
      .map(|value| format!("{:02x}", (value * 255.).round() as u8))
      .concat()
  }

  #[test]
  fn a_gradient_passes_through_its_stops() {
    let stops = [(0., 0xffd083ff), (0.4, 0xff966aff), (1., 0xff8386ff)];
    assert_eq!(hex(&stops, 0.), "ffd083");
    assert_eq!(hex(&stops, 0.4), "ff966a");
    assert_eq!(hex(&stops, 1.), "ff8386");
  }

  #[test]
  fn a_circle_fades_out_and_stays_out() {
    let stops = [(0., 0x432b66b2), (0.6, 0x432b6600)];
    let alpha = |position| mix(&stops, position).1;
    assert!((alpha(0.) - 0.698).abs() < 0.001);
    assert!((alpha(0.3) - 0.349).abs() < 0.001);
    assert_eq!(alpha(0.6), 0.);
    assert_eq!(alpha(1.), 0.);
  }

  #[test]
  fn only_themes_with_a_gradient_need_a_picture() {
    assert!(paint(&[]).is_none());
  }
}
