//! macOS side of [`crate::platform::process_executable::app_icons`].

use std::ffi::c_void;
use std::path::Path;

use objc2::rc::autoreleasepool;
use objc2_app_kit::NSWorkspace;
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_core_graphics::{
  CGBitmapContextCreate, CGColorSpace, CGContext, CGImage, CGImageAlphaInfo,
};
use objc2_foundation::{NSBundle, NSString};

use crate::platform::process_executable::IconPixels;

/// The icon that the Finder shows for the bundle at `path`. `None` for a bundle
/// without one of its own, where the Finder shows a blank app.
pub(crate) fn icon(path: &Path, size: u32) -> Option<IconPixels> {
  // AppKit has a general icon for a missing file too.
  if !path.exists() {
    return None;
  }
  let path = NSString::from_str(path.to_str()?);
  let mut area = CGRect::new(CGPoint::ZERO, CGSize::new(size.into(), size.into()));
  autoreleasepool(|_| {
    if !names_an_icon(&path) {
      return None;
    }
    let icon = NSWorkspace::sharedWorkspace().iconForFile(&path);
    // SAFETY: `area` outlives the call, and there are no hints.
    let image =
      unsafe { icon.CGImageForProposedRect_context_hints(&mut area, None, None) }?;
    pixels(&image, size)
  })
}

/// Whether the bundle says that it has an icon. Also true for a bundle that says
/// nothing of itself, such as the folder around an iPad app.
fn names_an_icon(bundle: &NSString) -> bool {
  let info = NSBundle::bundleWithPath(bundle).and_then(|bundle| bundle.infoDictionary());
  let Some(info) = info else {
    return true;
  };
  let says = |start: &str| {
    info.allKeys().iter().any(|key| {
      let value = info.objectForKey(&key);
      let text = value
        .as_deref()
        .and_then(|value| value.downcast_ref::<NSString>());
      key.to_string().starts_with(start) && text.is_none_or(|text| text.length() > 0)
    })
  };
  // `CFBundleIconFile`, `CFBundleIconName`, `CFBundleIcons`, and so on.
  says("CFBundleIcon") || !says("CFBundleIdentifier")
}

fn pixels(image: &CGImage, size: u32) -> Option<IconPixels> {
  let side = size as usize;
  let mut rgba = vec![0u8; side * side * 4];
  let colors = CGColorSpace::new_device_rgb()?;
  // SAFETY: `rgba` holds `side` rows of `side` pixels of 4 bytes and outlives the
  // context, which is released at the end of this function.
  let context = unsafe {
    CGBitmapContextCreate(
      rgba.as_mut_ptr().cast::<c_void>(),
      side,
      side,
      8,
      side * 4,
      Some(&colors),
      CGImageAlphaInfo::PremultipliedLast.0,
    )
  }?;
  let area = CGRect::new(CGPoint::ZERO, CGSize::new(size.into(), size.into()));
  CGContext::draw_image(Some(&context), area, Some(image));
  drop(context);
  for pixel in rgba.as_chunks_mut::<4>().0 {
    *pixel = straight(*pixel);
  }
  Some(IconPixels {
    width: size,
    height: size,
    rgba,
  })
}

/// Core Graphics draws only with colors that are multiplied by their alpha.
fn straight([red, green, blue, alpha]: [u8; 4]) -> [u8; 4] {
  let divide = |color: u8| match alpha {
    0 => 0,
    _ => (u32::from(color) * 255 / u32::from(alpha)).min(255) as u8,
  };
  [divide(red), divide(green), divide(blue), alpha]
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn reads_a_visible_icon_from_a_bundle() {
    let icon = icon(Path::new("/System/Library/CoreServices/Finder.app"), 32).unwrap();

    assert_eq!((icon.width, icon.height), (32, 32));
    let pixels = icon.rgba.as_chunks::<4>().0;
    let opaque = pixels.iter().filter(|p| p[3] == 255).count();
    let clear = pixels.iter().filter(|p| p[3] == 0).count();
    assert!(opaque > 0 && clear > 0, "opaque={opaque} clear={clear}");
  }

  #[test]
  fn answers_nothing_for_a_missing_bundle() {
    assert_eq!(icon(Path::new("/no/such/Program.app"), 32), None);
  }

  #[test]
  fn answers_nothing_for_a_bundle_without_an_icon_of_its_own() {
    let folder = tempfile::tempdir().unwrap();
    let icon_with = |name: &str, entries: &str| {
      let bundle = folder.path().join(name);
      std::fs::create_dir_all(bundle.join("Contents")).unwrap();
      let info = format!("<plist version=\"1.0\"><dict>{entries}</dict></plist>");
      std::fs::write(bundle.join("Contents/Info.plist"), info).unwrap();
      icon(&bundle, 32)
    };
    let id = "<key>CFBundleIdentifier</key><string>test.app</string>";
    let named = |icon| format!("{id}<key>CFBundleIconFile</key><string>{icon}</string>");

    assert_eq!(icon_with("None.app", id), None);
    assert_eq!(icon_with("Empty.app", &named("")), None);
    assert!(icon_with("Named.app", &named("AppIcon")).is_some());
    assert!(icon_with("Silent.app", "").is_some());
  }

  #[test]
  fn undoes_the_multiplication_by_alpha() {
    assert_eq!(straight([64, 128, 0, 128]), [127, 255, 0, 128]);
    assert_eq!(straight([10, 20, 30, 255]), [10, 20, 30, 255]);
    assert_eq!(straight([0, 0, 0, 0]), [0, 0, 0, 0]);
  }
}
