//! Windows final-path resolution against Program Files installation roots.
//!
//! Shared by both `process_elevation` (full core) and `sensor_service::windows::security`
//! (slim sensor-service core) so the LocalSystem sensor service binary does not
//! have to compile the elevation launcher or `platform::traits`.

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Storage::FileSystem::{
  CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_NAME_NORMALIZED, FILE_READ_ATTRIBUTES,
  FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, GETFINALPATHNAMEBYHANDLE_FLAGS,
  GetFinalPathNameByHandleW, OPEN_EXISTING, VOLUME_NAME_DOS,
};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::UI::Shell::{
  FOLDERID_ProgramFiles, FOLDERID_ProgramFilesX86, KF_FLAG_DEFAULT, SHGetKnownFolderPath,
};
use windows::core::{GUID, PCWSTR};

use crate::log_warn;

/// Resolve a privileged runtime input using the same machine installation
/// boundary as elevated launch. Callers still validate its ACL and hold it
/// against replacement when it will be loaded as executable code.
pub(crate) fn protected_file_path(path: &Path) -> Result<Option<PathBuf>, String> {
  let resolved = PathBuf::from(final_path(path)?);
  let resolved_dir = resolved
    .parent()
    .ok_or_else(|| "The executable path has no parent folder".to_string())?
    .to_string_lossy()
    .into_owned();

  let mut known_roots = Vec::new();
  for folder in [&FOLDERID_ProgramFiles, &FOLDERID_ProgramFilesX86] {
    known_roots.push(known_folder_path(folder)?);
  }
  let roots = resolved_roots(&known_roots, final_path);

  Ok(is_within_any_root(&resolved_dir, &roots).then_some(resolved))
}

/// The final paths of `roots`. A root that cannot be resolved is left out
/// rather than compared unresolved, so it can never make a folder protected;
/// the other root still counts, so one missing folder does not refuse a valid
/// install under the other.
pub(crate) fn resolved_roots(
  roots: &[String],
  resolve: impl Fn(&Path) -> Result<String, String>,
) -> Vec<String> {
  roots
    .iter()
    .filter_map(|root| match resolve(Path::new(root)) {
      Ok(resolved) => Some(resolved),
      Err(detail) => {
        log_warn!(
          format!("Ignoring a Program Files folder that could not be resolved: {detail}"),
          "protected_path::resolved_roots",
          None::<&str>
        );
        None
      }
    })
    .collect()
}

/// Case-insensitive check that `path` is one of `roots` or inside one of them,
/// on a path-component boundary.
pub(crate) fn is_within_any_root(path: &str, roots: &[String]) -> bool {
  let path = normalize_for_comparison(path);
  roots.iter().any(|root| {
    let root = normalize_for_comparison(root);
    !root.is_empty() && (path == root || path.starts_with(&format!("{root}\\")))
  })
}

fn normalize_for_comparison(path: &str) -> String {
  path.trim_end_matches(['\\', '/']).to_lowercase()
}

/// The path of `path` after resolving `..`, junctions, and symbolic links.
pub(crate) fn final_path(path: &Path) -> Result<String, String> {
  let wide_path = os_wide_null(path.as_os_str());
  let handle = unsafe {
    CreateFileW(
      PCWSTR(wide_path.as_ptr()),
      FILE_READ_ATTRIBUTES.0,
      FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
      None,
      OPEN_EXISTING,
      FILE_FLAG_BACKUP_SEMANTICS,
      None,
    )
  }
  .map_err(|e| format!("Failed to open {}: {e}", path.display()))?;

  let resolved = final_path_for_handle(handle);
  let _ = unsafe { CloseHandle(handle) };

  resolved.map_err(|error| format!("Failed to resolve {}: {error}", path.display()))
}

/// Resolve the name of an already open file without opening its path again.
pub(crate) fn final_path_for_handle(handle: HANDLE) -> windows::core::Result<String> {
  let mut buffer = vec![0u16; 512];

  loop {
    let length = unsafe {
      GetFinalPathNameByHandleW(
        handle,
        &mut buffer,
        GETFINALPATHNAMEBYHANDLE_FLAGS(FILE_NAME_NORMALIZED.0 | VOLUME_NAME_DOS.0),
      )
    } as usize;

    if length == 0 {
      return Err(windows::core::Error::from_thread());
    }

    if length < buffer.len() {
      let resolved = String::from_utf16_lossy(&buffer[..length]);
      return Ok(strip_verbatim_prefix(&resolved));
    }

    buffer.resize(length + 1, 0);
  }
}

pub(crate) fn strip_verbatim_prefix(path: &str) -> String {
  if let Some(rest) = path.strip_prefix(r"\\?\UNC\") {
    format!(r"\\{rest}")
  } else if let Some(rest) = path.strip_prefix(r"\\?\") {
    rest.to_string()
  } else {
    path.to_string()
  }
}

pub(crate) fn known_folder_path(folder: &GUID) -> Result<String, String> {
  let path = unsafe { SHGetKnownFolderPath(folder, KF_FLAG_DEFAULT, None) }
    .map_err(|e| format!("Failed to resolve a Program Files folder: {e}"))?;
  let result = unsafe { path.to_string() }
    .map_err(|e| format!("Program Files folder path is not valid UTF-16: {e}"));
  unsafe { CoTaskMemFree(Some(path.0 as *const _)) };
  result
}

pub(crate) fn os_wide_null(value: &OsStr) -> Vec<u16> {
  value.encode_wide().chain(std::iter::once(0)).collect()
}
