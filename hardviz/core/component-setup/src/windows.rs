//! Windows execution of an External Component Setup plan.
//!
//! This module runs inside an already elevated process: the App launches the
//! executable elevated in its setup command-line mode, or the installer's
//! custom action calls it from its elevated context. It downloads the pinned
//! artifacts, verifies them, runs the runtime installer unattended, places the
//! module files that are missing, and replaces the ones whose contents match
//! an earlier upstream release (ADR 0026). It never replaces any other file,
//! never removes anything, and reports back through the process exit code
//! only.
//!
//! Elevation-boundary rules this file keeps:
//!
//! - The verified installer is staged in an administrator-only directory
//!   under the system Windows `Temp` folder (resolved via
//!   `GetSystemWindowsDirectoryW`, not inherited environment variables), not
//!   in the user's temp directory, and is held open with an exclusive share
//!   mode while it runs, so a same-user medium-integrity process cannot swap
//!   it between verification and start.
//! - Program Files roots are resolved via `SHGetKnownFolderPath` rather than
//!   inherited environment variables, so a medium-integrity caller cannot
//!   redirect elevated discovery or placement.
//! - Artifact downloads require HTTPS (`https_only`) and cap response body
//!   reads to the pinned artifact size before hashing.
//! - Missing module files are published atomically with no-clobber
//!   semantics, so a partial file never counts as present and a concurrent
//!   writer is never truncated. An outdated file is replaced by renaming a
//!   fully written sibling over it, after its contents were checked again.
//! - Enumeration failures are reported as unknown state, never as absence.

use std::borrow::Cow;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{Cursor, Read, Write};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use windows::Win32::Foundation::{
  CloseHandle, ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, HANDLE, HLOCAL, LocalFree,
  WAIT_OBJECT_0,
};
use windows::Win32::Security::Authorization::{
  ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
use windows::Win32::Storage::FileSystem::{
  CreateDirectoryW, FILE_SHARE_DELETE, FILE_SHARE_READ,
};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Diagnostics::ToolHelp::{
  CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
  TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Registry::{
  HKEY, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_64KEY, REG_SZ, REG_VALUE_TYPE,
  RegCloseKey, RegOpenKeyExW, RegQueryValueExW,
};
use windows::Win32::System::SystemInformation::GetSystemWindowsDirectoryW;
use windows::Win32::System::Threading::{
  OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
  QueryFullProcessImageNameW, WaitForSingleObject,
};
#[cfg(target_pointer_width = "64")]
use windows::Win32::UI::Shell::FOLDERID_ProgramFilesX64;
use windows::Win32::UI::Shell::{
  FOLDERID_ProgramFiles, FOLDERID_ProgramFilesX86, KF_FLAG_DEFAULT, SHGetKnownFolderPath,
};
use windows::core::{GUID, PCWSTR, PWSTR};

use hardviz_core::external_component_setup::{
  ExternalComponentSetupOutcome, ExternalComponentSetupPlan,
  ExternalComponentSetupResult, ExternalComponentSetupStatus,
  ExternalComponentSetupSupport, FileBundleStep, ModuleFile, ModuleFileCondition,
  ModuleFileState, PinnedArtifact, RuntimeInstallState, SetupFailureStage,
};
use hardviz_core::models::ExternalComponent;
use hardviz_core::{log_info, log_warn};

use crate::steps::{
  InstallerExitOutcome, interpret_installer_exit_code, select_bundle_entries,
  verify_artifact,
};

/// Uninstall registry key the PawnIO installer registers; `InstallLocation`
/// is the documented discovery path (`docs/specs/sensors/pawnio-interface.md`).
const PAWNIO_UNINSTALL_SUBKEY: &str =
  r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\PawnIO";
const PAWNIO_DIRECTORY_NAME: &str = "PawnIO";
/// Matches the provider's recursive module search depth so "present" here
/// agrees with what collection would find.
const MODULE_SEARCH_DEPTH: usize = 4;
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(300);
/// How long the runtime installer may run before it is terminated. A normal
/// unattended run finishes in seconds (driver registration and a few file
/// copies), so five minutes is headroom for a slow disk or a busy Windows
/// Installer service, not a working budget. A run that lasts longer is a hung
/// installer, typically a dialog raised despite `-silent` that nobody can
/// answer in session 0 when the MSI custom action runs it, and waiting on it
/// would otherwise block the product install or the Settings action forever.
const INSTALLER_TIMEOUT: Duration = Duration::from_secs(300);
/// How long [`run_bounded`] waits for a terminated installer to actually end.
/// `TerminateProcess` only requests termination; the process object is
/// signaled once the kernel has torn the process down, normally within
/// milliseconds, but pending I/O can delay it. A child still alive after this
/// is reported as unconfirmed rather than waited on without a limit, so the
/// installer bound keeps bounding the MSI custom action and the Settings task.
const TERMINATION_CONFIRM_TIMEOUT: Duration = Duration::from_secs(30);
/// Protected DACL: full control for Administrators and SYSTEM, nothing for
/// anyone else, no inheritance from `%SystemRoot%\Temp`.
const STAGING_DIRECTORY_SDDL: &str = "D:P(A;OICI;FA;;;BA)(A;OICI;FA;;;SY)";
/// Name prefix of every staging directory this module creates under
/// `%SystemRoot%\Temp`; a random suffix follows. A process whose executable
/// lives under such a directory is an installer a previous run left behind.
const STAGING_DIRECTORY_PREFIX: &str = "hardviz-external-component-setup-";
const PARTIAL_SUFFIX: &str = ".hardviz-partial";

pub fn status(plan: &ExternalComponentSetupPlan) -> ExternalComponentSetupStatus {
  scan(plan).0
}

/// The status together with the path of every module file found, in the
/// order of `status.module_files`.
fn scan(
  plan: &ExternalComponentSetupPlan,
) -> (ExternalComponentSetupStatus, Vec<LocatedModuleFile>) {
  let runtime = runtime_install_state(plan.component);
  scan_with(plan, runtime, known_folder_path)
}

fn scan_with(
  plan: &ExternalComponentSetupPlan,
  runtime: RuntimeInstallState,
  resolve_folder: impl FnMut(&GUID) -> Result<PathBuf, String>,
) -> (ExternalComponentSetupStatus, Vec<LocatedModuleFile>) {
  let (roots, root_resolution_error) = install_roots_with(&runtime, resolve_folder);
  let (located, locate_error) = locate_module_files(plan.file_bundle.files, &roots);
  let enumeration_error = root_resolution_error.or(locate_error);

  let status = ExternalComponentSetupStatus {
    component: plan.component,
    support: ExternalComponentSetupSupport::Supported,
    runtime,
    module_files: located.iter().map(|file| file.state.clone()).collect(),
    enumeration_error,
    pinned_runtime_version: plan.installer.artifact.version.to_string(),
    pinned_modules_version: plan.file_bundle.artifact.version.to_string(),
  };
  (status, located)
}

/// A module file as found on disk.
#[derive(Debug)]
struct LocatedModuleFile {
  file: &'static ModuleFile,
  state: ModuleFileState,
  /// Where it was found, when it was.
  path: Option<PathBuf>,
}

/// Find each file under `roots` in the provider's candidate order, so the
/// file judged here is the one collection loads, and classify its contents.
/// A directory or file that cannot be read is reported as an enumeration
/// error, because it is not evidence of absence or of any content.
fn locate_module_files(
  files: &'static [ModuleFile],
  roots: &[PathBuf],
) -> (Vec<LocatedModuleFile>, Option<String>) {
  let mut enumeration_error = None;
  let located = files
    .iter()
    .map(|file| {
      let mut path = None;
      for root in roots {
        match find_named_file(root, file.file_name, MODULE_SEARCH_DEPTH) {
          Ok(Some(found)) => {
            path = Some(found);
            break;
          }
          Ok(None) => {}
          Err(e) => {
            enumeration_error.get_or_insert_with(|| format!("{}: {e}", root.display()));
          }
        }
      }
      let condition = match &path {
        None => ModuleFileCondition::Missing,
        Some(found) => match fs::read(found) {
          Ok(contents) => file.classify(&contents),
          Err(e) => {
            enumeration_error.get_or_insert_with(|| format!("{}: {e}", found.display()));
            ModuleFileCondition::Unrecognized
          }
        },
      };
      LocatedModuleFile {
        file,
        state: ModuleFileState {
          file_name: file.file_name.to_string(),
          condition,
        },
        path,
      }
    })
    .collect();
  (located, enumeration_error)
}

pub fn run(plan: &ExternalComponentSetupPlan) -> ExternalComponentSetupResult {
  let mut result = ExternalComponentSetupResult {
    component: plan.component,
    outcome: ExternalComponentSetupOutcome::AlreadyInstalled,
    runtime_installed: false,
    module_files_placed: Vec::new(),
    module_files_replaced: Vec::new(),
  };

  let before = status(plan);
  if let Some(blocker) = before.setup_blocker() {
    result.outcome =
      ExternalComponentSetupOutcome::failed(SetupFailureStage::StateUnknown, blocker);
    return result;
  }
  if before.is_complete() {
    return result;
  }

  let mut reboot_required = false;
  if matches!(before.runtime, RuntimeInstallState::NotInstalled) {
    // A previous run may have abandoned its staging directory with the
    // installer still executing from it (exit code 24); an app restart
    // clears the app's in-flight mark but not that process, so it is looked
    // for here, before anything is created or started.
    if let Some(detail) = staged_installer_still_running() {
      result.outcome = ExternalComponentSetupOutcome::failed(
        SetupFailureStage::InstallerStillRunning,
        detail,
      );
      return result;
    }
    let mut staging = match StagingDirectory::create() {
      Ok(staging) => staging,
      Err(detail) => {
        result.outcome = ExternalComponentSetupOutcome::failed(
          SetupFailureStage::StagingDirectory,
          detail,
        );
        return result;
      }
    };
    match install_runtime(plan, &staging.path) {
      Ok(InstallerExitOutcome::Installed) => result.runtime_installed = true,
      Ok(InstallerExitOutcome::RebootRequired) => {
        result.runtime_installed = true;
        reboot_required = true;
      }
      Ok(InstallerExitOutcome::Failed(code)) => {
        result.outcome = ExternalComponentSetupOutcome::failed(
          SetupFailureStage::InstallerExit,
          format!(
            "{} exited with {}",
            plan.installer.artifact.file_name,
            code.map_or_else(|| "no exit code".to_string(), |code| code.to_string())
          ),
        );
        return result;
      }
      Err((stage, detail)) => {
        if stage == SetupFailureStage::InstallerStillRunning {
          // The installer may still be executing from the staged file;
          // removing the directory under it is not safe, so leave it.
          staging.abandon();
        }
        result.outcome = ExternalComponentSetupOutcome::failed(stage, detail);
        return result;
      }
    }
  }

  let (after, located) = scan(plan);
  if let Some(blocker) = after.setup_blocker() {
    result.outcome =
      ExternalComponentSetupOutcome::failed(SetupFailureStage::StateUnknown, blocker);
    return result;
  }
  let missing = after.missing_module_files();
  let outdated = outdated_files(&located);
  if !missing.is_empty() || !outdated.is_empty() {
    let destination = if missing.is_empty() {
      None
    } else {
      match module_destination(&after.runtime) {
        Ok(path) => Some(path),
        Err(detail) => {
          result.outcome = ExternalComponentSetupOutcome::failed(
            SetupFailureStage::PlaceModules,
            detail,
          );
          return result;
        }
      }
    };
    match update_module_files(
      &plan.file_bundle,
      &missing,
      &outdated,
      destination.as_deref(),
    ) {
      Ok(changes) => {
        result.module_files_placed = changes.placed;
        result.module_files_replaced = changes.replaced;
      }
      Err((stage, detail)) => {
        result.outcome = ExternalComponentSetupOutcome::failed(stage, detail);
        return result;
      }
    }
  }

  // Do not report success on the strength of the steps alone; the state after
  // the run is the only evidence the caller can act on.
  let final_state = status(plan);
  if !final_state.is_complete() && !reboot_required {
    let detail = final_state.setup_blocker().unwrap_or_else(|| {
      format!(
        "runtime {}, {} module file(s) still missing and {} still outdated",
        match final_state.runtime {
          RuntimeInstallState::Installed { .. } => "installed",
          _ => "not registered",
        },
        final_state.missing_module_files().len(),
        final_state.outdated_module_files().len()
      )
    });
    result.outcome =
      ExternalComponentSetupOutcome::failed(SetupFailureStage::Incomplete, detail);
    return result;
  }

  result.outcome = if reboot_required {
    ExternalComponentSetupOutcome::RebootRequired
  } else {
    ExternalComponentSetupOutcome::Installed
  };
  result
}

/// Replace the module files that match an earlier release with the pinned
/// release (ADR 0026), and nothing else: the runtime is not installed and a
/// missing file is not added. The MSI runs this when it upgrades
/// HardwareVisualizer. `AlreadyInstalled` means nothing was outdated;
/// `Installed` means every outdated file was replaced.
pub fn refresh(plan: &ExternalComponentSetupPlan) -> ExternalComponentSetupResult {
  let mut result = ExternalComponentSetupResult {
    component: plan.component,
    outcome: ExternalComponentSetupOutcome::AlreadyInstalled,
    runtime_installed: false,
    module_files_placed: Vec::new(),
    module_files_replaced: Vec::new(),
  };

  let (before, located) = scan(plan);
  if let Some(blocker) = before.setup_blocker() {
    result.outcome =
      ExternalComponentSetupOutcome::failed(SetupFailureStage::StateUnknown, blocker);
    return result;
  }
  let outdated = outdated_files(&located);
  if outdated.is_empty() {
    return result;
  }

  match update_module_files(&plan.file_bundle, &[], &outdated, None) {
    Ok(changes) => result.module_files_replaced = changes.replaced,
    Err((stage, detail)) => {
      result.outcome = ExternalComponentSetupOutcome::failed(stage, detail);
      return result;
    }
  }

  let after = status(plan);
  if let Some(blocker) = after.setup_blocker() {
    result.outcome =
      ExternalComponentSetupOutcome::failed(SetupFailureStage::StateUnknown, blocker);
    return result;
  }
  let still_outdated = after.outdated_module_files();
  result.outcome = if still_outdated.is_empty() {
    ExternalComponentSetupOutcome::Installed
  } else {
    ExternalComponentSetupOutcome::failed(
      SetupFailureStage::PlaceModules,
      format!("{} is still outdated", still_outdated.join(", ")),
    )
  };
  result
}

/// The outdated files among `located` with the path each was found at.
fn outdated_files(located: &[LocatedModuleFile]) -> Vec<(&'static ModuleFile, &Path)> {
  located
    .iter()
    .filter(|file| file.state.condition == ModuleFileCondition::Outdated)
    .filter_map(|file| file.path.as_deref().map(|path| (file.file, path)))
    .collect()
}

fn runtime_install_state(component: ExternalComponent) -> RuntimeInstallState {
  let subkey = match component {
    ExternalComponent::Pawnio => PAWNIO_UNINSTALL_SUBKEY,
    ExternalComponent::Smartctl => return RuntimeInstallState::NotInstalled,
  };

  let subkey_w = wide_null(subkey);
  let mut key = HKEY::default();
  let opened = unsafe {
    RegOpenKeyExW(
      HKEY_LOCAL_MACHINE,
      PCWSTR(subkey_w.as_ptr()),
      Some(0),
      KEY_READ | KEY_WOW64_64KEY,
      &mut key,
    )
  };
  if opened == ERROR_FILE_NOT_FOUND {
    return RuntimeInstallState::NotInstalled;
  }
  if opened != ERROR_SUCCESS {
    return RuntimeInstallState::Unknown {
      detail: format!("RegOpenKeyExW({subkey}) failed with {}", opened.0),
    };
  }

  let version = read_registry_string(key, "DisplayVersion");
  let install_location = read_registry_string(key, "InstallLocation").map(PathBuf::from);
  let _ = unsafe { RegCloseKey(key) };

  RuntimeInstallState::Installed {
    version,
    install_location,
  }
}

fn read_registry_string(key: HKEY, value_name: &str) -> Option<String> {
  let name_w = wide_null(value_name);
  let mut kind = REG_VALUE_TYPE::default();
  let mut size: u32 = 0;
  let probed = unsafe {
    RegQueryValueExW(
      key,
      PCWSTR(name_w.as_ptr()),
      None,
      Some(&mut kind),
      None,
      Some(&mut size),
    )
  };
  if probed != ERROR_SUCCESS || kind != REG_SZ || size == 0 {
    return None;
  }

  let mut buffer = vec![0u8; size as usize];
  let read = unsafe {
    RegQueryValueExW(
      key,
      PCWSTR(name_w.as_ptr()),
      None,
      Some(&mut kind),
      Some(buffer.as_mut_ptr()),
      Some(&mut size),
    )
  };
  if read != ERROR_SUCCESS {
    return None;
  }

  let (pairs, _) = buffer[..size as usize].as_chunks::<2>();
  let units = pairs
    .iter()
    .map(|pair| u16::from_le_bytes(*pair))
    .collect::<Vec<_>>();
  let end = units
    .iter()
    .position(|&unit| unit == 0)
    .unwrap_or(units.len());
  let value = String::from_utf16_lossy(&units[..end]);
  let value = value.trim();
  (!value.is_empty()).then(|| value.to_string())
}

/// Every directory where module files count as present, mirroring the
/// provider's candidate order while resolving Program Files roots via
/// `SHGetKnownFolderPath` rather than inherited environment variables.
///
/// Any applicable Program Files folder that fails to resolve is returned as an
/// enumeration error so callers treat the state as unknown rather than absence.
#[cfg(test)]
fn install_roots(runtime: &RuntimeInstallState) -> (Vec<PathBuf>, Option<String>) {
  install_roots_with(runtime, known_folder_path)
}

fn install_roots_with(
  runtime: &RuntimeInstallState,
  mut resolve_folder: impl FnMut(&GUID) -> Result<PathBuf, String>,
) -> (Vec<PathBuf>, Option<String>) {
  let mut roots = Vec::new();
  let mut resolution_error = None;
  if let RuntimeInstallState::Installed {
    install_location: Some(location),
    ..
  } = runtime
  {
    push_unique_path(&mut roots, location.clone());
  }
  let folders: &[(&str, &GUID)] = &[
    ("ProgramFiles", &FOLDERID_ProgramFiles),
    #[cfg(target_pointer_width = "64")]
    ("ProgramFilesX64", &FOLDERID_ProgramFilesX64),
    ("ProgramFilesX86", &FOLDERID_ProgramFilesX86),
  ];
  for (name, folder) in folders {
    match resolve_folder(folder) {
      Ok(root) => push_unique_path(&mut roots, root.join(PAWNIO_DIRECTORY_NAME)),
      Err(detail) => {
        let message = format!("failed to resolve {name} known folder: {detail}");
        log_warn!(
          message.clone(),
          "external_component_setup::install_roots",
          None::<&str>
        );
        resolution_error.get_or_insert(message);
      }
    }
  }
  (roots, resolution_error)
}

fn push_unique_path(paths: &mut Vec<PathBuf>, candidate: PathBuf) {
  let candidate_lower = candidate.to_string_lossy().to_lowercase();
  if !paths
    .iter()
    .any(|existing| existing.to_string_lossy().to_lowercase() == candidate_lower)
  {
    paths.push(candidate);
  }
}

/// Where new module files go: the registered install location, otherwise the
/// documented `Program Files\PawnIO` fallback resolved via
/// `SHGetKnownFolderPath`.
fn module_destination(runtime: &RuntimeInstallState) -> Result<PathBuf, String> {
  if let RuntimeInstallState::Installed {
    install_location: Some(location),
    ..
  } = runtime
  {
    return Ok(location.clone());
  }

  known_folder_path(&FOLDERID_ProgramFiles).map(|root| root.join(PAWNIO_DIRECTORY_NAME))
}

/// Resolve a Windows known folder via `SHGetKnownFolderPath` so elevated setup
/// does not trust inherited environment variables such as `ProgramFiles`.
fn known_folder_path(folder: &GUID) -> Result<PathBuf, String> {
  let path = unsafe { SHGetKnownFolderPath(folder, KF_FLAG_DEFAULT, None) }
    .map_err(|e| format!("SHGetKnownFolderPath failed: {e}"))?;
  let result = unsafe { path.to_string() }
    .map(PathBuf::from)
    .map_err(|e| format!("known folder path is not valid UTF-16: {e}"));
  unsafe { CoTaskMemFree(Some(path.0 as *const _)) };
  result
}

/// An administrator-only directory under `%SystemRoot%\Temp`, removed on
/// drop. `%SystemRoot%\Temp` lets standard users create entries but not list,
/// delete, or rename them, and the protected DACL keeps the contents
/// unreadable and unwritable for medium-integrity processes.
struct StagingDirectory {
  path: PathBuf,
  /// Set by [`Self::abandon`]: the directory is left in place on drop.
  abandoned: bool,
}

impl StagingDirectory {
  /// Leave the directory behind instead of removing it on drop, because a
  /// process may still be running from a file inside it. It stays under
  /// `%SystemRoot%\Temp` with the administrator-only DACL; the path is
  /// logged so an administrator can remove it once the process has ended.
  fn abandon(&mut self) {
    self.abandoned = true;
    log_warn!(
      format!(
        "leaving the staging directory {} in place; a process may still be running \
         from it",
        self.path.display()
      ),
      "external_component_setup::StagingDirectory::abandon",
      None::<&str>
    );
  }

  fn create() -> Result<Self, String> {
    let name = format!("{STAGING_DIRECTORY_PREFIX}{}", random_hex::<16>()?);
    let path = staging_root()?.join(name);

    let sddl = wide_null(STAGING_DIRECTORY_SDDL);
    let mut descriptor = PSECURITY_DESCRIPTOR::default();
    unsafe {
      ConvertStringSecurityDescriptorToSecurityDescriptorW(
        PCWSTR(sddl.as_ptr()),
        SDDL_REVISION_1,
        &mut descriptor,
        None,
      )
    }
    .map_err(|e| format!("security descriptor failed: {e}"))?;
    let attributes = SECURITY_ATTRIBUTES {
      nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
      lpSecurityDescriptor: descriptor.0,
      bInheritHandle: false.into(),
    };
    let path_w = os_wide_null(path.as_os_str());
    let created = unsafe { CreateDirectoryW(PCWSTR(path_w.as_ptr()), Some(&attributes)) };
    let _ = unsafe { LocalFree(Some(HLOCAL(descriptor.0))) };
    created.map_err(|e| format!("failed to create {}: {e}", path.display()))?;

    Ok(Self {
      path,
      abandoned: false,
    })
  }
}

/// System Windows `Temp` directory (`<SystemWindowsDirectory>\Temp`), the
/// parent of every staging directory. Resolved via `GetSystemWindowsDirectoryW`
/// rather than the inherited `SystemRoot` environment variable.
fn staging_root() -> Result<PathBuf, String> {
  Ok(system_windows_directory()?.join("Temp"))
}

/// Resolve the shared Windows directory from Win32 (`GetSystemWindowsDirectoryW`)
/// so a medium-integrity caller cannot redirect staging via `SystemRoot`.
fn system_windows_directory() -> Result<PathBuf, String> {
  let mut buffer = vec![0u16; 260];
  loop {
    let length = unsafe { GetSystemWindowsDirectoryW(Some(&mut buffer)) } as usize;
    if length == 0 {
      return Err(format!(
        "GetSystemWindowsDirectoryW failed: {}",
        windows::core::Error::from_thread()
      ));
    }
    if length < buffer.len() {
      return Ok(PathBuf::from(OsString::from_wide(&buffer[..length])));
    }
    buffer.resize(length + 1, 0);
  }
}

/// A detail naming the first process still executing from one of this
/// module's staging directories, or `None` when there is none. A staging
/// root that cannot be determined is treated as no process found: the
/// following `StagingDirectory::create` reports that failure precisely.
fn staged_installer_still_running() -> Option<String> {
  let root = staging_root().ok()?;
  let (pid, path) =
    first_process_under_staging(&root, STAGING_DIRECTORY_PREFIX, process_image_paths())?;
  Some(format!(
    "a runtime installer from a previous run is still running (pid {pid}, {}); wait \
     for it to end before trying again",
    path.display()
  ))
}

/// The first of `processes` whose image path lies under `root` in a directory
/// whose name starts with `prefix`. Components are compared
/// case-insensitively and on component boundaries, so `root` itself, a
/// sibling whose name merely starts with `root`'s, and a file directly in
/// `root` do not match.
fn first_process_under_staging(
  root: &Path,
  prefix: &str,
  processes: impl IntoIterator<Item = (u32, PathBuf)>,
) -> Option<(u32, PathBuf)> {
  let root: Vec<String> = root
    .components()
    .map(|component| component.as_os_str().to_string_lossy().to_lowercase())
    .collect();
  let prefix = prefix.to_lowercase();
  processes.into_iter().find(|(_, path)| {
    let mut components = path
      .components()
      .map(|component| component.as_os_str().to_string_lossy().to_lowercase());
    let under_root = root
      .iter()
      .all(|expected| components.next().as_ref() == Some(expected));
    let Some(directory) = components.next() else {
      return false;
    };
    // The staged file sits directly in the staging directory, so exactly one
    // component follows it.
    under_root
      && directory.starts_with(&prefix)
      && components.next().is_some()
      && components.next().is_none()
  })
}

/// `(pid, full image path)` of every process this process may query. Ones
/// that cannot be opened or whose path cannot be read are skipped: they are
/// system or other-user processes, never our staged installer, which runs
/// as an administrator like the caller.
fn process_image_paths() -> Vec<(u32, PathBuf)> {
  let Ok(snapshot) = (unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }) else {
    return Vec::new();
  };
  let mut entries = Vec::new();
  let mut entry = PROCESSENTRY32W {
    dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
    ..Default::default()
  };
  if unsafe { Process32FirstW(snapshot, &mut entry) }.is_ok() {
    loop {
      if let Some(path) = process_image_path(entry.th32ProcessID) {
        entries.push((entry.th32ProcessID, path));
      }
      if unsafe { Process32NextW(snapshot, &mut entry) }.is_err() {
        break;
      }
    }
  }
  let _ = unsafe { CloseHandle(snapshot) };
  entries
}

fn process_image_path(pid: u32) -> Option<PathBuf> {
  let process =
    unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
  let mut buffer = vec![0u16; 32_768];
  let mut length = buffer.len() as u32;
  let queried = unsafe {
    QueryFullProcessImageNameW(
      process,
      PROCESS_NAME_WIN32,
      PWSTR(buffer.as_mut_ptr()),
      &mut length,
    )
  };
  let _ = unsafe { CloseHandle(process) };
  queried.ok()?;
  Some(PathBuf::from(OsString::from_wide(
    &buffer[..length as usize],
  )))
}

impl Drop for StagingDirectory {
  fn drop(&mut self) {
    if self.abandoned {
      return;
    }
    // Errors are ignored: a leftover directory is not a setup failure, and a
    // drop must never panic.
    let _ = fs::remove_dir_all(&self.path);
  }
}

fn install_runtime(
  plan: &ExternalComponentSetupPlan,
  staging: &Path,
) -> Result<InstallerExitOutcome, (SetupFailureStage, String)> {
  let artifact = &plan.installer.artifact;
  let bytes = download_verified(artifact).map_err(|(stage, detail)| {
    (
      match stage {
        DownloadFailure::Transfer => SetupFailureStage::DownloadRuntime,
        DownloadFailure::Verification => SetupFailureStage::VerifyRuntime,
      },
      detail,
    )
  })?;
  let installer_path = staging.join(artifact.file_name);

  // Create exclusively, write, then hold a read handle that denies write and
  // delete sharing for as long as the installer runs. The loader opens the
  // image for read/execute, which this share mode allows.
  {
    let mut file = fs::OpenOptions::new()
      .write(true)
      .create_new(true)
      .share_mode(0)
      .open(&installer_path)
      .map_err(|e| {
        (
          SetupFailureStage::StagingDirectory,
          format!("failed to create {}: {e}", installer_path.display()),
        )
      })?;
    file
      .write_all(&bytes)
      .and_then(|()| file.sync_all())
      .map_err(|e| {
        (
          SetupFailureStage::StagingDirectory,
          format!("failed to write {}: {e}", installer_path.display()),
        )
      })?;
  }
  let mut guard = fs::OpenOptions::new()
    .read(true)
    .share_mode(FILE_SHARE_READ.0)
    .open(&installer_path)
    .map_err(|e| {
      (
        SetupFailureStage::StagingDirectory,
        format!("failed to reopen {}: {e}", installer_path.display()),
      )
    })?;
  let mut staged = Vec::with_capacity(bytes.len());
  guard.read_to_end(&mut staged).map_err(|e| {
    (
      SetupFailureStage::VerifyRuntime,
      format!("failed to read back {}: {e}", installer_path.display()),
    )
  })?;
  verify_artifact(&staged, artifact)
    .map_err(|detail| (SetupFailureStage::VerifyRuntime, detail))?;

  log_info!(
    format!(
      "running {} {}",
      artifact.file_name,
      plan.installer.unattended_args.join(" ")
    ),
    "external_component_setup::install_runtime",
    None::<&str>
  );
  let mut command = Command::new(&installer_path);
  command.args(plan.installer.unattended_args);
  let exit_code = run_bounded(&mut command, artifact.file_name, INSTALLER_TIMEOUT)?;
  drop(guard);

  Ok(interpret_installer_exit_code(&plan.installer, exit_code))
}

/// Run `command` and return its exit code, or terminate it once `limit` has
/// passed. A start failure is `StartInstaller`. A terminated run is
/// `InstallerTimedOut` once the child is confirmed gone and reaped, so the
/// staged executable is no longer in use when the staging directory is
/// removed; a child whose termination is refused or that has not ended
/// within [`TERMINATION_CONFIRM_TIMEOUT`] is `InstallerStillRunning`, and
/// the caller must not remove the staging directory under it.
fn run_bounded(
  command: &mut Command,
  file_name: &str,
  limit: Duration,
) -> Result<Option<i32>, (SetupFailureStage, String)> {
  run_bounded_confirming(command, file_name, limit, TERMINATION_CONFIRM_TIMEOUT)
}

fn run_bounded_confirming(
  command: &mut Command,
  file_name: &str,
  limit: Duration,
  confirm_limit: Duration,
) -> Result<Option<i32>, (SetupFailureStage, String)> {
  let mut child = command.spawn().map_err(|e| {
    (
      SetupFailureStage::StartInstaller,
      format!("failed to start {file_name}: {e}"),
    )
  })?;

  if wait_signaled(&child, limit) {
    let status = child.wait().map_err(|e| {
      (
        SetupFailureStage::InstallerExit,
        format!("failed to read the exit code of {file_name}: {e}"),
      )
    })?;
    return Ok(status.code());
  }

  log_warn!(
    format!(
      "{file_name} did not exit within {} s; terminating it",
      limit.as_secs()
    ),
    "external_component_setup::run_bounded",
    None::<&str>
  );
  if let Err(e) = child.kill() {
    return Err((
      SetupFailureStage::InstallerStillRunning,
      format!(
        "{file_name} did not exit within {} s and could not be terminated: {e}",
        limit.as_secs()
      ),
    ));
  }
  if !wait_signaled(&child, confirm_limit) {
    return Err((
      SetupFailureStage::InstallerStillRunning,
      format!(
        "{file_name} did not exit within {} s and had not ended {} s after termination \
         was requested",
        limit.as_secs(),
        confirm_limit.as_secs()
      ),
    ));
  }
  // The process object is signaled, so reaping returns at once.
  let _ = child.wait();
  Err((
    SetupFailureStage::InstallerTimedOut,
    format!(
      "{file_name} did not exit within {} s and was terminated",
      limit.as_secs()
    ),
  ))
}

/// `true` once `child`'s process object is signaled (it has ended) within
/// `limit`.
fn wait_signaled(child: &std::process::Child, limit: Duration) -> bool {
  let limit_ms = u32::try_from(limit.as_millis()).unwrap_or(u32::MAX);
  let waited = unsafe { WaitForSingleObject(HANDLE(child.as_raw_handle()), limit_ms) };
  waited == WAIT_OBJECT_0
}

/// Files a module-file update changed.
struct ModuleFileChanges {
  placed: Vec<String>,
  replaced: Vec<String>,
}

/// Download the pinned modules archive once, place `missing` files under
/// `destination`, and replace each `outdated` file where it was found. Every
/// extracted file must match its pinned digest, so an archive that disagrees
/// with the catalog changes nothing.
fn update_module_files(
  bundle: &FileBundleStep,
  missing: &[&str],
  outdated: &[(&'static ModuleFile, &Path)],
  destination: Option<&Path>,
) -> Result<ModuleFileChanges, (SetupFailureStage, String)> {
  let bytes = download_verified(&bundle.artifact).map_err(|(stage, detail)| {
    (
      match stage {
        DownloadFailure::Transfer => SetupFailureStage::DownloadModules,
        DownloadFailure::Verification => SetupFailureStage::VerifyModules,
      },
      detail,
    )
  })?;
  let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|e| {
    (
      SetupFailureStage::ArchiveContents,
      format!("failed to open {}: {e}", bundle.artifact.file_name),
    )
  })?;
  let needed = missing
    .iter()
    .copied()
    .chain(outdated.iter().map(|(file, _)| file.file_name))
    .collect::<Vec<_>>();
  let entry_names = archive
    .file_names()
    .map(|name| name.map(Cow::into_owned))
    .collect::<Result<Vec<_>, _>>()
    .map_err(|e| {
      (
        SetupFailureStage::ArchiveContents,
        format!("failed to list {}: {e}", bundle.artifact.file_name),
      )
    })?;
  let selected = select_bundle_entries(&entry_names, &needed);
  if selected.len() != needed.len() {
    let found = selected
      .iter()
      .map(|(_, file_name)| *file_name)
      .collect::<Vec<_>>();
    let absent = needed
      .iter()
      .filter(|file_name| !found.contains(file_name))
      .copied()
      .collect::<Vec<_>>();
    return Err((
      SetupFailureStage::ArchiveContents,
      format!(
        "{} does not contain {}",
        bundle.artifact.file_name,
        absent.join(", ")
      ),
    ));
  }

  let mut extracted = Vec::with_capacity(selected.len());
  for (entry_name, file_name) in selected {
    let mut entry = archive.by_name(entry_name).map_err(|e| {
      (
        SetupFailureStage::ArchiveContents,
        format!("failed to read {entry_name}: {e}"),
      )
    })?;
    let mut contents = Vec::with_capacity(entry.size() as usize);
    entry.read_to_end(&mut contents).map_err(|e| {
      (
        SetupFailureStage::ArchiveContents,
        format!("failed to read {entry_name}: {e}"),
      )
    })?;
    let matches_catalog = bundle
      .file(file_name)
      .is_some_and(|file| file.classify(&contents) == ModuleFileCondition::Current);
    if !matches_catalog {
      return Err((
        SetupFailureStage::ArchiveContents,
        format!(
          "{entry_name} in {} does not match its pinned digest",
          bundle.artifact.file_name
        ),
      ));
    }
    extracted.push((file_name, contents));
  }
  let contents_of = |file_name: &str| {
    extracted
      .iter()
      .find(|(name, _)| *name == file_name)
      .map(|(_, contents)| contents.as_slice())
      .unwrap_or_default()
  };

  let mut changes = ModuleFileChanges {
    placed: Vec::new(),
    replaced: Vec::new(),
  };
  if !missing.is_empty() {
    let destination = destination.ok_or_else(|| {
      (
        SetupFailureStage::PlaceModules,
        "module destination directory is required to place missing files".to_string(),
      )
    })?;
    fs::create_dir_all(destination).map_err(|e| {
      (
        SetupFailureStage::PlaceModules,
        format!("failed to create {}: {e}", destination.display()),
      )
    })?;
    for file_name in missing {
      if publish_file_no_clobber(destination, file_name, contents_of(file_name))
        .map_err(|detail| (SetupFailureStage::PlaceModules, detail))?
      {
        changes.placed.push((*file_name).to_string());
      }
    }
  }
  for (file, path) in outdated {
    if replace_outdated_file(path, file, contents_of(file.file_name))
      .map_err(|detail| (SetupFailureStage::PlaceModules, detail))?
    {
      log_info!(
        format!("replaced the outdated module file {}", path.display()),
        "external_component_setup::update_module_files",
        None::<&str>
      );
      changes.replaced.push(file.file_name.to_string());
    }
  }

  Ok(changes)
}

/// Replace `target` with `contents` when, and only when, it still holds the
/// contents of an earlier release of `file`. The new contents are written to
/// a sibling partial file first, the target is checked again, and the partial
/// file is renamed over it, so the target is never left partially written. A
/// target that is missing or no longer outdated is left alone and reported as
/// not replaced. The target lives under the PawnIO install directory, which
/// only administrators can modify, so no unelevated process can change it
/// between the last check and the rename.
fn replace_outdated_file(
  target: &Path,
  file: &ModuleFile,
  contents: &[u8],
) -> Result<bool, String> {
  if !is_outdated(target, file)? {
    return Ok(false);
  }
  let (Some(directory), Some(file_name)) = (target.parent(), target.file_name()) else {
    return Err(format!("{} has no parent directory", target.display()));
  };
  let partial = directory.join(format!(
    "{}{PARTIAL_SUFFIX}.{}",
    file_name.to_string_lossy(),
    random_hex::<8>()?
  ));

  let mut partial_file = fs::OpenOptions::new()
    .write(true)
    .create_new(true)
    .open(&partial)
    .map_err(|e| format!("failed to create {}: {e}", partial.display()))?;
  let written = partial_file
    .write_all(contents)
    .and_then(|()| partial_file.sync_all());
  drop(partial_file);
  if let Err(e) = written {
    let _ = fs::remove_file(&partial);
    return Err(format!("failed to write {}: {e}", partial.display()));
  }

  let guard = match open_if_outdated(target, file) {
    Ok(Some(guard)) => guard,
    other => {
      let _ = fs::remove_file(&partial);
      return other.map(|_| false);
    }
  };
  let renamed = fs::rename(&partial, target);
  drop(guard);
  if let Err(e) = renamed {
    let _ = fs::remove_file(&partial);
    return Err(format!("failed to replace {}: {e}", target.display()));
  }
  Ok(true)
}

/// Open `target` when it holds the contents of an earlier release of `file`,
/// and return the handle the contents were checked through. The handle denies
/// writes but allows the replacing rename, so while it is open the checked
/// contents cannot be rewritten in place. A missing target is not outdated.
fn open_if_outdated(
  target: &Path,
  file: &ModuleFile,
) -> Result<Option<fs::File>, String> {
  let mut guard = match fs::OpenOptions::new()
    .read(true)
    .share_mode(FILE_SHARE_READ.0 | FILE_SHARE_DELETE.0)
    .open(target)
  {
    Ok(guard) => guard,
    Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
    Err(e) => return Err(format!("failed to open {}: {e}", target.display())),
  };
  let mut contents = Vec::new();
  guard
    .read_to_end(&mut contents)
    .map_err(|e| format!("failed to read {}: {e}", target.display()))?;
  Ok((file.classify(&contents) == ModuleFileCondition::Outdated).then_some(guard))
}

/// Whether `target` holds the contents of an earlier release of `file`. A
/// missing target is not outdated.
fn is_outdated(target: &Path, file: &ModuleFile) -> Result<bool, String> {
  match fs::read(target) {
    Ok(contents) => Ok(file.classify(&contents) == ModuleFileCondition::Outdated),
    Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
    Err(e) => Err(format!("failed to read {}: {e}", target.display())),
  }
}

/// Write `contents` to `<directory>\<file_name>` atomically without ever
/// replacing an existing file. The data is staged in a sibling partial file
/// and linked into place; a link fails when the target already exists, so a
/// concurrent placement or a user-provided file is preserved untouched and a
/// partial file never appears under the final name. Returns whether the file
/// was placed by this call.
fn publish_file_no_clobber(
  directory: &Path,
  file_name: &str,
  contents: &[u8],
) -> Result<bool, String> {
  let target = directory.join(file_name);
  // Unique per attempt: a partial left behind by an interrupted run must not
  // block later attempts, and a partial another process is writing must not
  // be touched.
  let partial = directory.join(format!(
    "{file_name}{PARTIAL_SUFFIX}.{}",
    random_hex::<8>()?
  ));

  let mut file = fs::OpenOptions::new()
    .write(true)
    .create_new(true)
    .open(&partial)
    .map_err(|e| format!("failed to create {}: {e}", partial.display()))?;
  let written = file.write_all(contents).and_then(|()| file.sync_all());
  drop(file);
  if let Err(e) = written {
    let _ = fs::remove_file(&partial);
    return Err(format!("failed to write {}: {e}", partial.display()));
  }

  let linked = fs::hard_link(&partial, &target);
  let _ = fs::remove_file(&partial);
  match linked {
    Ok(()) => Ok(true),
    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(false),
    Err(e) => Err(format!("failed to place {}: {e}", target.display())),
  }
}

/// Build the HTTP client for artifact downloads.
///
/// reqwest is compiled with `rustls-no-provider`, which does not fall back to
/// the rustls crate-feature provider: the process must have a default
/// `CryptoProvider` installed before the first client is built, otherwise the
/// client's event-loop thread panics and takes the setup process down with
/// exit status 101. The GUI app never installs one either (its updater
/// installs its own only when used), so this boundary installs the `ring`
/// provider itself. A second installation returns `Err`, which is the
/// already-installed case and is fine.
fn download_client() -> Result<reqwest::blocking::Client, reqwest::Error> {
  // rustls 0.23.48 deprecates the ring provider for lacking post-quantum key
  // exchange. ring stays because the updater already ships it; switching to
  // aws-lc-rs here would add a second crypto library to the binary.
  #[allow(deprecated)]
  let _ = rustls::crypto::ring::default_provider().install_default();
  reqwest::blocking::Client::builder()
    .https_only(true)
    .timeout(DOWNLOAD_TIMEOUT)
    .user_agent(concat!("HardwareVisualizer/", env!("CARGO_PKG_VERSION")))
    .build()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DownloadFailure {
  Transfer,
  Verification,
}

fn validate_content_length(
  content_length: Option<u64>,
  artifact: &PinnedArtifact,
) -> Result<(), (DownloadFailure, String)> {
  if let Some(len) = content_length
    && len > artifact.size
  {
    return Err((
      DownloadFailure::Verification,
      format!(
        "{} size mismatch: expected {} bytes, server advertised {} bytes",
        artifact.file_name, artifact.size, len
      ),
    ));
  }
  Ok(())
}

/// Read the artifact body up to `artifact.size` bytes, stopping at
/// `artifact.size + 1` bytes so a hostile or misconfigured server cannot
/// force an unbounded allocation in the elevated setup process.
fn read_bounded_body(
  reader: impl Read,
  artifact: &PinnedArtifact,
) -> Result<Vec<u8>, (DownloadFailure, String)> {
  let limit = artifact
    .size
    .checked_add(1)
    .and_then(|n| usize::try_from(n).ok())
    .ok_or_else(|| {
      (
        DownloadFailure::Verification,
        format!(
          "{} pinned size {} exceeds addressable memory",
          artifact.file_name, artifact.size
        ),
      )
    })?;
  let max_bytes = limit - 1;
  let mut bytes = Vec::new();
  reader
    .take(limit as u64)
    .read_to_end(&mut bytes)
    .map_err(|e| {
      (
        DownloadFailure::Transfer,
        format!("failed to read {}: {e}", artifact.file_name),
      )
    })?;
  if bytes.len() > max_bytes {
    return Err((
      DownloadFailure::Verification,
      format!(
        "{} size mismatch: expected {} bytes, response exceeded {} bytes",
        artifact.file_name, artifact.size, artifact.size
      ),
    ));
  }
  Ok(bytes)
}

fn download_verified(
  artifact: &PinnedArtifact,
) -> Result<Vec<u8>, (DownloadFailure, String)> {
  log_info!(
    format!("downloading {}", artifact.url),
    "external_component_setup::download_verified",
    None::<&str>
  );
  let client = download_client().map_err(|e| {
    (
      DownloadFailure::Transfer,
      format!("failed to build the download client: {e}"),
    )
  })?;
  let response = client
    .get(artifact.url)
    .send()
    .and_then(|response| response.error_for_status())
    .map_err(|e| {
      (
        DownloadFailure::Transfer,
        format!("failed to download {}: {e}", artifact.file_name),
      )
    })?;
  if let Err((stage, detail)) =
    validate_content_length(response.content_length(), artifact)
  {
    log_warn!(
      detail.clone(),
      "external_component_setup::download_verified",
      None::<&str>
    );
    return Err((stage, detail));
  }
  let bytes = read_bounded_body(response, artifact).inspect_err(|(stage, detail)| {
    if *stage == DownloadFailure::Verification {
      log_warn!(
        detail.clone(),
        "external_component_setup::download_verified",
        None::<&str>
      );
    }
  })?;

  if let Err(detail) = verify_artifact(&bytes, artifact) {
    log_warn!(
      detail.clone(),
      "external_component_setup::download_verified",
      None::<&str>
    );
    return Err((DownloadFailure::Verification, detail));
  }

  Ok(bytes)
}

/// Search `root` for `file_name` up to `max_depth` levels. A missing root is
/// positive absence; a directory that cannot be read is an error, because a
/// permission or transient failure is not evidence that the file is absent.
fn find_named_file(
  root: &Path,
  file_name: &str,
  max_depth: usize,
) -> std::io::Result<Option<PathBuf>> {
  if max_depth == 0 || !root.exists() {
    return Ok(None);
  }

  let direct = root.join(file_name);
  if direct.is_file() {
    return Ok(Some(direct));
  }

  for entry in fs::read_dir(root)? {
    let path = entry?.path();
    if path.is_file()
      && path
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.eq_ignore_ascii_case(file_name))
    {
      return Ok(Some(path));
    }
    if path.is_dir()
      && let Some(found) = find_named_file(&path, file_name, max_depth - 1)?
    {
      return Ok(Some(found));
    }
  }

  Ok(None)
}

fn random_hex<const N: usize>() -> Result<String, String> {
  let mut random = [0u8; N];
  getrandom::fill(&mut random).map_err(|e| format!("random name failed: {e}"))?;
  Ok(random.iter().map(|b| format!("{b:02x}")).collect())
}

fn wide_null(value: &str) -> Vec<u16> {
  value.encode_utf16().chain(std::iter::once(0)).collect()
}

fn os_wide_null(value: &OsStr) -> Vec<u16> {
  value.encode_wide().chain(std::iter::once(0)).collect()
}

#[cfg(test)]
mod tests {
  use super::*;

  /// The client must be constructible in a process that never installed a
  /// rustls provider itself; without the installation in `download_client`
  /// this panics on the client's event-loop thread. No request is sent.
  #[test]
  fn download_client_builds_without_a_preinstalled_crypto_provider() {
    let client = download_client().expect("download client must build");
    drop(client);
    // Idempotent: a second call must not fail on the already-installed provider.
    download_client().expect("download client must build again");
  }

  #[test]
  fn run_bounded_returns_the_exit_code_of_a_child_that_finishes_in_time() {
    let mut command = Command::new("cmd");
    command.args(["/C", "exit", "7"]);

    assert_eq!(
      run_bounded(&mut command, "cmd.exe", Duration::from_secs(30)),
      Ok(Some(7))
    );
  }

  /// A command that keeps its child alive for about 30 s, far beyond any
  /// limit the bounded-run tests use.
  fn long_lived_command() -> Command {
    let mut command = Command::new("ping");
    command
      .args(["-n", "30", "127.0.0.1"])
      .stdout(std::process::Stdio::null());
    command
  }

  #[test]
  fn run_bounded_terminates_a_child_that_outlives_the_limit() {
    // The limit is far shorter than the child's life, so the child must be
    // terminated, confirmed gone, and reported as timed out.
    let mut command = long_lived_command();
    let started = std::time::Instant::now();

    let result = run_bounded(&mut command, "ping.exe", Duration::from_millis(500));

    let (stage, detail) = result.expect_err("a hung child is a failure");
    assert_eq!(stage, SetupFailureStage::InstallerTimedOut);
    assert!(detail.contains("was terminated"), "{detail}");
    assert!(
      started.elapsed() < Duration::from_secs(10),
      "the wait must end at the limit, not at the child's natural exit"
    );
  }

  #[test]
  fn run_bounded_never_reports_a_confirmed_stop_for_a_child_that_has_not_ended() {
    // With no time allowed for the termination to complete, whether the
    // kernel has already torn the child down is timing-dependent, so either
    // stage is acceptable; what must never happen is `InstallerTimedOut`
    // while the child is still alive, and the wait must not block on it.
    let mut command = long_lived_command();
    let started = std::time::Instant::now();

    let result = run_bounded_confirming(
      &mut command,
      "ping.exe",
      Duration::from_millis(500),
      Duration::ZERO,
    );

    let (stage, detail) = result.expect_err("a hung child is a failure");
    match stage {
      SetupFailureStage::InstallerTimedOut => {
        assert!(detail.contains("was terminated"), "{detail}");
      }
      SetupFailureStage::InstallerStillRunning => {
        assert!(detail.contains("had not ended"), "{detail}");
      }
      other => panic!("unexpected stage {other:?}"),
    }
    assert!(started.elapsed() < Duration::from_secs(10));
  }

  #[test]
  fn a_process_under_a_staging_directory_is_found_on_component_boundaries() {
    let root = Path::new(r"C:\Windows\Temp");
    let prefix = "hardviz-external-component-setup-";
    let staged = (
      7,
      PathBuf::from(
        r"c:\windows\temp\HARDVIZ-EXTERNAL-COMPONENT-SETUP-abc\PawnIO_setup.exe",
      ),
    );
    let processes = vec![
      (1, PathBuf::from(r"C:\Windows\Temp\PawnIO_setup.exe")),
      (
        2,
        PathBuf::from(r"C:\Windows\Temp2\hardviz-external-component-setup-x\a.exe"),
      ),
      (3, PathBuf::from(r"C:\Windows\Temp\hardviz-other-x\a.exe")),
      (
        4,
        PathBuf::from(r"C:\Windows\Temp\hardviz-external-component-setup-x\deep\a.exe"),
      ),
      (
        5,
        PathBuf::from(r"C:\Windows\Temp\hardviz-external-component-setup-x"),
      ),
      (6, PathBuf::from(r"C:\Windows\System32\svchost.exe")),
      staged.clone(),
    ];

    assert_eq!(
      first_process_under_staging(root, prefix, processes),
      Some(staged)
    );
    assert_eq!(first_process_under_staging(root, prefix, Vec::new()), None);
  }

  #[test]
  fn a_live_child_running_from_a_staging_directory_is_detected() {
    // A copy of cmd.exe runs from a directory named like a staging
    // directory under a temp root; the same copy running from a sibling
    // outside the prefix must not be reported.
    let root = std::env::temp_dir().join(format!(
      "hardviz-scan-root-{}",
      random_hex::<8>().expect("random name")
    ));
    let inside = root.join(format!("{STAGING_DIRECTORY_PREFIX}test"));
    let outside = root.join("unrelated-test");
    for directory in [&inside, &outside] {
      fs::create_dir_all(directory).expect("test directory is created");
    }
    let system_root = system_windows_directory().expect("Windows directory is resolved");
    let cmd = system_root.join("System32").join("cmd.exe");
    let inside_exe = inside.join("staged.exe");
    let outside_exe = outside.join("staged.exe");
    fs::copy(&cmd, &inside_exe).expect("cmd.exe is copied");
    fs::copy(&cmd, &outside_exe).expect("cmd.exe is copied");
    let spawn = |exe: &Path| {
      Command::new(exe)
        .args(["/C", "ping", "-n", "30", "127.0.0.1"])
        .stdout(std::process::Stdio::null())
        .spawn()
        .expect("the copied cmd.exe runs")
    };
    let mut inside_child = spawn(&inside_exe);
    let mut outside_child = spawn(&outside_exe);

    let found =
      first_process_under_staging(&root, STAGING_DIRECTORY_PREFIX, process_image_paths());

    let _ = inside_child.kill();
    let _ = outside_child.kill();
    let _ = inside_child.wait();
    let _ = outside_child.wait();
    let _ = fs::remove_dir_all(&root);

    let (pid, path) = found.expect("the staged child is detected");
    assert_eq!(pid, inside_child.id());
    assert_eq!(
      path.to_string_lossy().to_lowercase(),
      inside_exe.to_string_lossy().to_lowercase()
    );
  }

  #[test]
  fn an_abandoned_staging_directory_is_not_removed_on_drop() {
    // Built directly so the test does not depend on the DACL-protected
    // `%SystemRoot%\Temp`, which a non-administrator test run cannot clean.
    let path = std::env::temp_dir().join(format!(
      "hardviz-staging-abandon-{}",
      random_hex::<8>().expect("random name")
    ));
    fs::create_dir(&path).expect("test directory is created");

    let mut staging = StagingDirectory {
      path: path.clone(),
      abandoned: false,
    };
    staging.abandon();
    drop(staging);

    assert!(path.is_dir(), "the abandoned directory stays in place");
    fs::remove_dir_all(&path).expect("test directory is removed");
  }

  #[test]
  fn a_staging_directory_is_removed_on_drop_unless_abandoned() {
    let path = std::env::temp_dir().join(format!(
      "hardviz-staging-drop-{}",
      random_hex::<8>().expect("random name")
    ));
    fs::create_dir(&path).expect("test directory is created");

    drop(StagingDirectory {
      path: path.clone(),
      abandoned: false,
    });

    assert!(!path.exists(), "the directory is removed on drop");
  }

  /// Current contents are `hello world`, the one earlier release `hello`.
  const TEST_MODULE: ModuleFile = ModuleFile {
    file_name: "Test.bin",
    sha256_hex: "b94d27b9934d3e08a52e52d7da7dabfac484efe37a5380ee9088f7ace2efcde9",
    earlier_sha256_hex: &[
      "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824",
    ],
  };

  fn test_directory(label: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!(
      "hardviz-{label}-{}",
      random_hex::<8>().expect("random name")
    ));
    fs::create_dir(&path).expect("test directory is created");
    path
  }

  fn directory_entries(directory: &Path) -> Vec<String> {
    let mut names = fs::read_dir(directory)
      .expect("test directory is readable")
      .map(|entry| {
        entry
          .expect("entry")
          .file_name()
          .to_string_lossy()
          .into_owned()
      })
      .collect::<Vec<_>>();
    names.sort();
    names
  }

  #[test]
  fn an_outdated_file_is_replaced_in_place() {
    let directory = test_directory("replace-outdated");
    let target = directory.join("Test.bin");
    fs::write(&target, b"hello").expect("outdated file is written");

    let replaced = replace_outdated_file(&target, &TEST_MODULE, b"hello world");

    assert_eq!(replaced, Ok(true));
    assert_eq!(fs::read(&target).expect("target"), b"hello world");
    assert_eq!(directory_entries(&directory), vec!["Test.bin"]);
    fs::remove_dir_all(&directory).expect("test directory is removed");
  }

  #[test]
  fn a_file_that_is_no_longer_outdated_is_left_alone() {
    let directory = test_directory("replace-changed");
    let target = directory.join("Test.bin");
    fs::write(&target, b"a newer release").expect("unrecognized file is written");

    let replaced = replace_outdated_file(&target, &TEST_MODULE, b"hello world");

    assert_eq!(replaced, Ok(false));
    assert_eq!(fs::read(&target).expect("target"), b"a newer release");
    assert_eq!(directory_entries(&directory), vec!["Test.bin"]);
    fs::remove_dir_all(&directory).expect("test directory is removed");
  }

  #[test]
  fn a_checked_target_cannot_be_rewritten_but_can_be_replaced() {
    let directory = test_directory("replace-guard");
    let target = directory.join("Test.bin");
    fs::write(&target, b"hello").expect("outdated file is written");
    let partial = directory.join("Test.bin.partial");
    fs::write(&partial, b"hello world").expect("replacement is written");

    let guard = open_if_outdated(&target, &TEST_MODULE)
      .expect("target is readable")
      .expect("target is outdated");

    assert!(
      fs::OpenOptions::new().write(true).open(&target).is_err(),
      "the checked contents cannot be rewritten while the guard is open"
    );
    fs::rename(&partial, &target).expect("the rename replaces the guarded target");
    drop(guard);
    assert_eq!(fs::read(&target).expect("target"), b"hello world");
    fs::remove_dir_all(&directory).expect("test directory is removed");
  }

  #[test]
  fn a_missing_file_is_not_created_by_a_replacement() {
    let directory = test_directory("replace-missing");
    let target = directory.join("Test.bin");

    let replaced = replace_outdated_file(&target, &TEST_MODULE, b"hello world");

    assert_eq!(replaced, Ok(false));
    assert!(directory_entries(&directory).is_empty());
    fs::remove_dir_all(&directory).expect("test directory is removed");
  }

  #[test]
  fn located_module_files_are_classified_by_their_contents() {
    let directory = test_directory("locate");
    let nested = directory.join("modules");
    fs::create_dir(&nested).expect("nested directory is created");
    fs::write(nested.join("test.BIN"), b"hello").expect("module file is written");
    let roots = vec![directory.join("absent"), directory.clone()];

    let (located, error) = locate_module_files(&[TEST_MODULE], &roots);

    assert_eq!(error, None);
    assert_eq!(located.len(), 1);
    assert_eq!(located[0].state.condition, ModuleFileCondition::Outdated);
    // Windows paths compare case-insensitively; the search may return the
    // catalog spelling of the file name.
    assert_eq!(
      located[0]
        .path
        .as_ref()
        .map(|path| path.to_string_lossy().to_lowercase()),
      Some(nested.join("test.bin").to_string_lossy().to_lowercase())
    );

    fs::write(nested.join("test.BIN"), b"hello world").expect("module file is rewritten");
    let (located, _) = locate_module_files(&[TEST_MODULE], &roots);
    assert_eq!(located[0].state.condition, ModuleFileCondition::Current);

    fs::remove_dir_all(&directory).expect("test directory is removed");
    let (located, error) = locate_module_files(&[TEST_MODULE], &roots);
    assert_eq!(error, None);
    assert_eq!(located[0].state.condition, ModuleFileCondition::Missing);
    assert_eq!(located[0].path, None);
  }

  #[test]
  fn download_client_rejects_plaintext_http_urls() {
    let client = download_client().expect("download client must build");
    let err = client
      .get("http://127.0.0.1:1/artifact.bin")
      .send()
      .expect_err("https_only client must reject plaintext http URLs");
    assert!(
      err.is_builder(),
      "expected scheme rejection before any connection attempt, got: {err}"
    );
  }

  #[test]
  fn validate_content_length_rejects_sizes_above_pinned_limit() {
    let artifact = PinnedArtifact {
      version: "1",
      file_name: "artifact.bin",
      url: "https://example.invalid/artifact.bin",
      size: 64,
      sha256_hex: "0000000000000000000000000000000000000000000000000000000000000000",
    };

    assert_eq!(validate_content_length(None, &artifact), Ok(()));
    assert_eq!(validate_content_length(Some(32), &artifact), Ok(()));
    assert_eq!(validate_content_length(Some(64), &artifact), Ok(()));

    let (stage, detail) =
      validate_content_length(Some(65), &artifact).expect_err("oversized header fails");
    assert_eq!(stage, DownloadFailure::Verification);
    assert!(detail.contains("size mismatch"), "{detail}");
    assert!(detail.contains("65"), "{detail}");
  }

  #[test]
  fn read_bounded_body_stops_on_oversized_streams_and_preserves_short_or_exact_bodies() {
    let artifact = PinnedArtifact {
      version: "1",
      file_name: "artifact.bin",
      url: "https://example.invalid/artifact.bin",
      size: 16,
      sha256_hex: "0000000000000000000000000000000000000000000000000000000000000000",
    };

    let exact = read_bounded_body(Cursor::new(vec![b'x'; 16]), &artifact)
      .expect("exact-size body is accepted");
    assert_eq!(exact.len(), 16);

    let short = read_bounded_body(Cursor::new(vec![b'x'; 4]), &artifact)
      .expect("shorter body passes through to verify_artifact");
    assert_eq!(short.len(), 4);

    // An infinite stream must terminate at size + 1 bytes instead of exhausting memory.
    let (stage, detail) = read_bounded_body(std::io::repeat(b'a'), &artifact)
      .expect_err("oversized body must be rejected");
    assert_eq!(stage, DownloadFailure::Verification);
    assert!(detail.contains("size mismatch"), "{detail}");
  }

  #[test]
  fn read_bounded_body_reports_io_errors_as_transfer_failures() {
    struct FailingReader;
    impl Read for FailingReader {
      fn read(&mut self, _buf: &mut [u8]) -> std::io::Result<usize> {
        Err(std::io::Error::new(
          std::io::ErrorKind::ConnectionReset,
          "reset by peer",
        ))
      }
    }

    let artifact = PinnedArtifact {
      version: "1",
      file_name: "artifact.bin",
      url: "https://example.invalid/artifact.bin",
      size: 16,
      sha256_hex: "0000000000000000000000000000000000000000000000000000000000000000",
    };

    let (stage, detail) =
      read_bounded_body(FailingReader, &artifact).expect_err("I/O error must fail");
    assert_eq!(stage, DownloadFailure::Transfer);
    assert!(detail.contains("reset by peer"), "{detail}");
  }

  #[test]
  fn system_windows_directory_and_staging_root_resolve_via_win32() {
    let windows_dir = system_windows_directory().expect("Windows directory resolves");
    assert!(windows_dir.is_absolute(), "{windows_dir:?}");
    assert!(
      windows_dir.join("System32").is_dir(),
      "expected System32 under {windows_dir:?}"
    );
    assert_eq!(
      staging_root().expect("staging root resolves"),
      windows_dir.join("Temp")
    );
  }

  #[test]
  fn install_roots_and_module_destination_use_known_folders_and_deduplicate() {
    let program_files =
      known_folder_path(&FOLDERID_ProgramFiles).expect("Program Files known folder");
    let expected_default = program_files.join(PAWNIO_DIRECTORY_NAME);

    assert_eq!(
      module_destination(&RuntimeInstallState::NotInstalled),
      Ok(expected_default.clone())
    );

    let (default_roots, default_error) =
      install_roots(&RuntimeInstallState::NotInstalled);
    assert_eq!(default_error, None);
    assert!(!default_roots.is_empty());
    assert!(
      default_roots.iter().any(|root| {
        root.to_string_lossy().to_lowercase()
          == expected_default.to_string_lossy().to_lowercase()
      }),
      "expected {expected_default:?} in {default_roots:?}"
    );
    // Deduplication is case-insensitive on Windows.
    let upper = PathBuf::from(expected_default.to_string_lossy().to_uppercase());
    let installed_with_default = RuntimeInstallState::Installed {
      version: Some("2.2.0".to_string()),
      install_location: Some(upper.clone()),
    };
    let (deduped, deduped_error) = install_roots(&installed_with_default);
    assert_eq!(deduped_error, None);
    assert_eq!(deduped.first(), Some(&upper));
    assert_eq!(
      deduped
        .iter()
        .filter(|root| {
          root.to_string_lossy().to_lowercase()
            == expected_default.to_string_lossy().to_lowercase()
        })
        .count(),
      1
    );

    let custom = PathBuf::from(r"C:\Custom\PawnIO");
    let installed_custom = RuntimeInstallState::Installed {
      version: Some("2.2.0".to_string()),
      install_location: Some(custom.clone()),
    };
    assert_eq!(module_destination(&installed_custom), Ok(custom.clone()));
    let (custom_roots, custom_error) = install_roots(&installed_custom);
    assert_eq!(custom_error, None);
    assert_eq!(custom_roots.first(), Some(&custom));
  }

  #[test]
  fn failed_known_folder_lookups_surface_as_enumeration_errors_in_scan() {
    use hardviz_core::external_component_setup::setup_plan;

    let plan = setup_plan(ExternalComponent::Pawnio).expect("PawnIO plan exists");

    // Partial failure: resolved roots stay in order, and the failed lookup
    // still blocks setup via `enumeration_error`.
    let (roots, partial_error) = install_roots_with(
      &RuntimeInstallState::Installed {
        version: Some("2.2.0".to_string()),
        install_location: Some(PathBuf::from(r"C:\Registered\PawnIO")),
      },
      |folder| {
        if *folder == FOLDERID_ProgramFilesX86 {
          Err("simulated shell failure".to_string())
        } else {
          Ok(PathBuf::from(r"C:\Program Files"))
        }
      },
    );
    assert_eq!(
      roots,
      vec![
        PathBuf::from(r"C:\Registered\PawnIO"),
        PathBuf::from(r"C:\Program Files\PawnIO"),
      ]
    );
    let partial_detail = partial_error.expect("partial lookup failure must be reported");
    assert!(
      partial_detail.contains("ProgramFilesX86"),
      "{partial_detail}"
    );

    // Total failure: even when no roots are resolved, `scan_with` reports
    // unknown state instead of classifying all modules as absent.
    let (status, _) = scan_with(plan, RuntimeInstallState::NotInstalled, |_| {
      Err("simulated shell failure".to_string())
    });
    let error = status
      .enumeration_error
      .as_deref()
      .expect("failed Program Files lookup must populate enumeration_error");
    assert!(error.contains("ProgramFiles"), "{error}");
    assert!(
      status.setup_blocker().is_some(),
      "unknown enumeration state must block setup/refresh"
    );
  }

  #[test]
  fn run_bounded_reports_a_start_failure_at_the_start_stage() {
    let mut command = Command::new(r"C:\hardviz-does-not-exist\installer.exe");

    let (stage, _) = run_bounded(&mut command, "installer.exe", Duration::from_secs(1))
      .expect_err("a missing executable cannot start");
    assert_eq!(stage, SetupFailureStage::StartInstaller);
  }
}
