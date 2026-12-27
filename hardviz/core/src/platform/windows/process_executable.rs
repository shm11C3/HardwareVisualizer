//! Win32 side of [`crate::platform::process_executable`].

use std::ffi::c_void;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;

use windows::Win32::Foundation::CloseHandle;
use windows::Win32::Graphics::Gdi::{
  BI_RGB, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, DeleteObject, GetDC, GetDIBits,
  HBITMAP, ReleaseDC,
};
use windows::Win32::System::Threading::{
  OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
  QueryFullProcessImageNameW,
};
use windows::Win32::UI::Shell::SHDefExtractIconW;
use windows::Win32::UI::WindowsAndMessaging::{
  DestroyIcon, GetIconInfo, HICON, ICONINFO,
};
use windows::core::{PCWSTR, PWSTR};

use crate::platform::process_executable::IconPixels;

/// Twice the largest size the UI draws, so the icon stays sharp at 200 %.
const ICON_SIZE: u32 = 48;

/// The longest path Win32 returns, in UTF-16 units.
const MAX_PATH_UNITS: usize = 32_768;

pub(crate) fn image_path(pid: u32) -> Option<String> {
  let mut buffer = vec![0u16; MAX_PATH_UNITS];
  let mut length = buffer.len() as u32;
  // SAFETY: the handle is closed on every path below, and `length` bounds the
  // write into `buffer`.
  let queried = unsafe {
    let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
    let queried = QueryFullProcessImageNameW(
      process,
      PROCESS_NAME_WIN32,
      PWSTR(buffer.as_mut_ptr()),
      &mut length,
    );
    let _ = CloseHandle(process);
    queried
  };
  queried.ok()?;
  String::from_utf16(&buffer[..length as usize]).ok()
}

pub(crate) fn icon(path: &Path) -> Option<IconPixels> {
  let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
  let mut handle = HICON::default();
  // SAFETY: `wide` is NUL-terminated and outlives the call. A file without an
  // icon answers S_FALSE and leaves the handle null.
  let result = unsafe {
    SHDefExtractIconW(
      PCWSTR(wide.as_ptr()),
      0,
      0,
      Some(&mut handle),
      None,
      ICON_SIZE,
    )
  };
  if result.is_err() || handle.is_invalid() {
    return None;
  }
  let pixels = icon_pixels(handle);
  // SAFETY: the handle came from the call above and is not used again.
  let _ = unsafe { DestroyIcon(handle) };
  pixels
}

fn icon_pixels(icon: HICON) -> Option<IconPixels> {
  let mut info = ICONINFO::default();
  // SAFETY: `icon` is a live icon handle.
  unsafe { GetIconInfo(icon, &mut info) }.ok()?;
  let color = bitmap_bgra(info.hbmColor);
  let mask = bitmap_bgra(info.hbmMask);
  // SAFETY: GetIconInfo gave this caller ownership of both bitmaps. A
  // monochrome icon has no color bitmap, and deleting a null handle is a no-op.
  unsafe {
    let _ = DeleteObject(info.hbmColor.into());
    let _ = DeleteObject(info.hbmMask.into());
  }
  Some(IconPixels {
    width: ICON_SIZE,
    height: ICON_SIZE,
    rgba: to_rgba(color?, &mask?),
  })
}

/// The top-left `ICON_SIZE` square of `bitmap` as 32-bit BGRA, top row first.
fn bitmap_bgra(bitmap: HBITMAP) -> Option<Vec<u8>> {
  if bitmap.is_invalid() {
    return None;
  }
  let mut info = BITMAPINFO {
    bmiHeader: BITMAPINFOHEADER {
      biSize: size_of::<BITMAPINFOHEADER>() as u32,
      biWidth: ICON_SIZE as i32,
      // Negative asks for the top row first.
      biHeight: -(ICON_SIZE as i32),
      biPlanes: 1,
      biBitCount: 32,
      biCompression: BI_RGB.0,
      ..Default::default()
    },
    ..Default::default()
  };
  let mut pixels = vec![0u8; (ICON_SIZE * ICON_SIZE * 4) as usize];
  // SAFETY: `pixels` holds the ICON_SIZE rows of 32-bit pixels `info` asks
  // for, and the screen device context is released before returning.
  let rows = unsafe {
    let dc = GetDC(None);
    let rows = GetDIBits(
      dc,
      bitmap,
      0,
      ICON_SIZE,
      Some(pixels.as_mut_ptr().cast::<c_void>()),
      &mut info,
      DIB_RGB_COLORS,
    );
    ReleaseDC(None, dc);
    rows
  };
  (rows == ICON_SIZE as i32).then_some(pixels)
}

/// Swap BGRA to RGBA. An icon drawn without an alpha channel reads back as
/// alpha 0 everywhere; its transparency is in the mask, where a black pixel is
/// opaque.
fn to_rgba(mut color: Vec<u8>, mask: &[u8]) -> Vec<u8> {
  let has_alpha = color.as_chunks::<4>().0.iter().any(|pixel| pixel[3] != 0);
  let pixels = color.as_chunks_mut::<4>().0.iter_mut();
  for (pixel, mask) in pixels.zip(mask.as_chunks::<4>().0) {
    pixel.swap(0, 2);
    if !has_alpha {
      pixel[3] = if mask[0] == 0 { 255 } else { 0 };
    }
  }
  color
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::platform::process_executable::executable_path;

  #[test]
  fn finds_the_path_of_a_running_process_only_under_its_own_name() {
    let own = std::env::current_exe().unwrap();
    let name = own.file_name().unwrap().to_str().unwrap();

    let path = executable_path(std::process::id(), name).unwrap();
    assert!(path.eq_ignore_ascii_case(own.to_str().unwrap()));
    assert_eq!(executable_path(std::process::id(), "another.exe"), None);
  }

  #[test]
  fn reads_a_visible_icon_from_an_executable_that_has_one() {
    let explorer =
      Path::new(&std::env::var_os("SystemRoot").unwrap()).join("explorer.exe");

    let icon = icon(&explorer).unwrap();

    assert_eq!((icon.width, icon.height), (ICON_SIZE, ICON_SIZE));
    let pixels = icon.rgba.as_chunks::<4>().0;
    let opaque = pixels.iter().filter(|p| p[3] == 255).count();
    let clear = pixels.iter().filter(|p| p[3] == 0).count();
    assert!(opaque > 0 && clear > 0, "opaque={opaque} clear={clear}");
  }

  #[test]
  fn answers_nothing_for_a_file_without_an_icon_or_a_missing_one() {
    // A Rust test binary carries no icon resource.
    assert_eq!(icon(&std::env::current_exe().unwrap()), None);
    assert_eq!(icon(Path::new(r"C:\no\such\program.exe")), None);
  }

  #[test]
  fn takes_transparency_from_the_mask_only_without_an_alpha_channel() {
    let mask = [0, 0, 0, 0, 255, 255, 255, 0];
    assert_eq!(
      to_rgba(vec![1, 2, 3, 0, 4, 5, 6, 0], &mask),
      [3, 2, 1, 255, 6, 5, 4, 0]
    );
    assert_eq!(
      to_rgba(vec![1, 2, 3, 128, 4, 5, 6, 0], &mask),
      [3, 2, 1, 128, 6, 5, 4, 0]
    );
  }
}
