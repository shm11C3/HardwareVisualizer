//! Run-time loading of the vendor DLLs that drivers install in System32.

use windows::Win32::System::LibraryLoader::LOAD_LIBRARY_SEARCH_SYSTEM32;

/// Load `dll_name` from `%SystemRoot%\System32` only, so an untrusted file of
/// that name planted in the application directory, current working directory,
/// or `PATH` cannot be loaded into an elevated process.
///
/// # Safety
///
/// Loading runs the DLL's initialization code, as [`libloading::Library::new`]
/// describes.
pub(super) unsafe fn load_system_dll(
  dll_name: &str,
) -> Result<libloading::Library, libloading::Error> {
  unsafe {
    libloading::os::windows::Library::load_with_flags(
      dll_name,
      LOAD_LIBRARY_SEARCH_SYSTEM32.0,
    )
    .map(Into::into)
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn loads_a_system32_dll_and_reports_a_missing_one() {
    unsafe {
      assert!(load_system_dll("kernel32.dll").is_ok());
      assert!(load_system_dll("hardviz_nonexistent_test.dll").is_err());
    }
  }

  #[test]
  fn ignores_a_dll_outside_system32_that_the_default_search_finds() {
    const PLANTED: &str = "hardviz_planted_test.dll";
    let system_dll = std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap())
      .join(r"System32\version.dll");
    let planted = std::env::current_exe().unwrap().with_file_name(PLANTED);
    std::fs::copy(system_dll, &planted).unwrap();

    // The restricted load goes first: Windows returns a module that is already
    // loaded under the same name without searching for it.
    let restricted = unsafe { load_system_dll(PLANTED) }.is_ok();
    let default_search = unsafe { libloading::Library::new(PLANTED) }.is_ok();
    std::fs::remove_file(&planted).unwrap();

    assert!(default_search, "the planted DLL must be loadable");
    assert!(!restricted, "only System32 may be searched");
  }
}
