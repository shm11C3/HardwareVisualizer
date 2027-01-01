//! The icon of an app, beside its name.

use std::sync::Arc;

use gpui::{
  AnyElement, App, DevicePixels, IntoElement, ParsedSvg, RenderImage, Styled,
  SvgRenderer, SvgSize, img, px,
};
use hardviz_core::platform::process_executable::{AppIcon, IconPixels};
use image::{Frame, ImageFormat, RgbaImage, imageops};

use super::icon::{Icon, icon};
use crate::appearance::theme::Palette;

/// It only decorates the name that is next to it. An app without a picture has the
/// general icon.
pub fn app_icon(picture: Option<&Arc<RenderImage>>, size: f32, cx: &App) -> AnyElement {
  match picture {
    Some(picture) => img(picture.clone())
      .flex_none()
      .size(px(size))
      .into_any_element(),
    None => icon(Icon::AppWindow, px(size), Palette::get(cx).muted_foreground)
      .flex_none()
      .into_any_element(),
  }
}

pub fn picture(icon: IconPixels) -> Option<Arc<RenderImage>> {
  let picture = RgbaImage::from_raw(icon.width, icon.height, icon.rgba)?;
  Some(drawable(picture))
}

/// `icon` in a square of `size` pixels. Decodes it, so call it in the background.
pub fn sized_picture(
  icon: AppIcon,
  size: u32,
  renderer: &SvgRenderer,
) -> Option<Arc<RenderImage>> {
  match icon {
    AppIcon::Pixels(pixels) => picture(pixels),
    AppIcon::Png(file) => {
      let picture = image::load_from_memory_with_format(&file, ImageFormat::Png);
      let picture = picture.ok()?.into_rgba8();
      let filter = imageops::FilterType::Triangle;
      Some(drawable(imageops::resize(&picture, size, size, filter)))
    }
    AppIcon::Svg(file) => {
      let picture: ParsedSvg = renderer.parse_svg(&file).ok()?;
      let side = DevicePixels(size as i32);
      let size = SvgSize::ExactSize(gpui::size(side, side));
      renderer.render_parsed(&picture, size).ok()
    }
  }
}

fn drawable(mut picture: RgbaImage) -> Arc<RenderImage> {
  // GPUI wants blue first.
  for pixel in picture.pixels_mut() {
    pixel.0.swap(0, 2);
  }
  Arc::new(RenderImage::new(vec![Frame::new(picture)]))
}

#[cfg(test)]
mod tests {
  use std::io::Cursor;

  use gpui::TestAppContext;
  use image::Rgba;

  use super::*;

  #[gpui::test]
  fn every_kind_of_icon_gets_the_size_and_the_color(cx: &mut TestAppContext) {
    let red = RgbaImage::from_pixel(8, 8, Rgba([255, 0, 0, 255]));
    let mut png = Cursor::new(Vec::new());
    red.write_to(&mut png, ImageFormat::Png).unwrap();
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 8 8">
      <rect width="8" height="8" fill="#f00"/></svg>"##;
    let pixels = IconPixels {
      width: 4,
      height: 4,
      rgba: [255, 0, 0, 255].repeat(16),
    };
    let renderer = cx.update(|cx| cx.svg_renderer());
    for icon in [
      AppIcon::Pixels(pixels),
      AppIcon::Png(png.into_inner()),
      AppIcon::Svg(svg.into()),
    ] {
      let picture = sized_picture(icon.clone(), 4, &renderer).unwrap();
      let expected = [0, 0, 255, 255].repeat(16);
      assert_eq!(picture.as_bytes(0), Some(&expected[..]), "{icon:?}");
    }
    let broken = AppIcon::Png(b"no picture".into());
    assert_eq!(sized_picture(broken, 4, &renderer), None);
  }
}
