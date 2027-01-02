//! The installed build of Windows.

use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::{
  HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RegGetValueW,
};
use windows::core::w;

/// The build and its revision, such as `26100.4351`. A monthly update changes only the
/// revision.
pub fn os_build() -> Option<String> {
  let build = sysinfo::System::kernel_version().ok()?;
  Some(format!("{build}.{}", revision()?))
}

fn revision() -> Option<u32> {
  let mut revision = 0u32;
  let mut size = size_of::<u32>() as u32;
  // SAFETY: `revision` is writable for the `size` bytes of a REG_DWORD, the only type the
  // call accepts, and both outlive it.
  let read = unsafe {
    RegGetValueW(
      HKEY_LOCAL_MACHINE,
      w!(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion"),
      w!("UBR"),
      RRF_RT_REG_DWORD,
      None,
      Some((&raw mut revision).cast()),
      Some(&mut size),
    )
  };
  (read == ERROR_SUCCESS).then_some(revision)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn reads_the_build_and_the_revision_of_this_windows() {
    let build = os_build().expect("every supported Windows states both");
    let (build, revision) = build.split_once('.').unwrap();
    assert!(build.parse::<u32>().unwrap() >= 10_240, "{build}");
    revision.parse::<u32>().unwrap();
  }
}
