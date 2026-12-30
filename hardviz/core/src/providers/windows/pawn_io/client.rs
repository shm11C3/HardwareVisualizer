use std::ffi::{CStr, c_char};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::utils::sync::lock_unpoisoned;
use libloading::Library;
use windows::Win32::Foundation::{
  CloseHandle, ERROR_ALREADY_EXISTS, ERROR_SUCCESS, GetLastError, HANDLE, HLOCAL,
  LocalFree, WAIT_ABANDONED, WAIT_EVENT, WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows::Win32::Security::Authorization::{
  ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
use windows::Win32::System::LibraryLoader::{
  LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32,
};
use windows::Win32::System::Registry::{
  HKEY, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_64KEY, REG_SZ, REG_VALUE_TYPE,
  RegCloseKey, RegOpenKeyExW, RegQueryValueExW,
};
use windows::Win32::System::Threading::{
  CreateMutexW, MUTEX_MODIFY_STATE, OpenMutexW, ReleaseMutex,
  SYNCHRONIZATION_SYNCHRONIZE, WaitForSingleObject,
};
use windows::core::{PCWSTR, w};

const PAWNIO_DLL_NAME: &str = "PawnIOLib.dll";
const INTEL_MSR_MODULE_FILE: &str = "IntelMSR.bin";
const INTEL_MSR_LEGACY_MODULE_FILE: &str = "IntelMSR.amx";
const RYZEN_SMU_MODULE_FILE: &str = "RyzenSMU.bin";
const RYZEN_SMU_LEGACY_MODULE_FILE: &str = "RyzenSMU.amx";
const AMD_FAMILY17_MODULE_FILE: &str = "AMDFamily17.bin";
const AMD_FAMILY17_LEGACY_MODULE_FILE: &str = "AMDFamily17.amx";
const LPC_IO_MODULE_FILE: &str = "LpcIO.bin";
const LPC_IO_LEGACY_MODULE_FILE: &str = "LpcIO.amx";
const AMD_FAMILY10_MODULE_FILE: &str = "AMDFamily10.bin";

pub(crate) const ACCESS_PCI_MUTEX: &str = "Global\\Access_PCI";
pub(crate) const ACCESS_ISABUS_MUTEX: &str = "Global\\Access_ISABUS.HTP.Method";

/// A failed request to a loaded PawnIO module.
///
/// The `Display` text is the surfaced reason: guidance classification and
/// the service log read it, so keep it stable.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(crate) enum PawnIoError {
  #[error("pawnio_execute {function} failed: {}", format_hresult(*.hresult))]
  Execute {
    function: &'static str,
    hresult: i32,
  },
  #[error("pawnio_execute {function} returned no output cells")]
  NoOutput { function: &'static str },
  #[error(transparent)]
  Mutex(#[from] MutexError),
  #[error("shared IntelMSR client lock poisoned")]
  SharedClientPoisoned,
}

/// A failure to take an ecosystem mutex shared with other monitoring tools.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(crate) enum MutexError {
  #[error("failed to open/create mutex {name}: open={open:?}; create={create:?}")]
  OpenOrCreate {
    name: &'static str,
    open: windows::core::Error,
    create: windows::core::Error,
  },
  #[error("timed out waiting for mutex {name}")]
  Timeout { name: &'static str },
  #[error("failed waiting for mutex {name}: {wait:?}")]
  Wait {
    name: &'static str,
    wait: WAIT_EVENT,
  },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PawnIoModule {
  IntelMsr,
  RyzenSmu,
  AmdFamily17,
  LpcIo,
  AmdFamily10,
}

impl PawnIoModule {
  fn file_names(&self) -> &'static [&'static str] {
    match self {
      Self::IntelMsr => &[INTEL_MSR_MODULE_FILE, INTEL_MSR_LEGACY_MODULE_FILE],
      Self::RyzenSmu => &[RYZEN_SMU_MODULE_FILE, RYZEN_SMU_LEGACY_MODULE_FILE],
      Self::AmdFamily17 => &[AMD_FAMILY17_MODULE_FILE, AMD_FAMILY17_LEGACY_MODULE_FILE],
      Self::LpcIo => &[LPC_IO_MODULE_FILE, LPC_IO_LEGACY_MODULE_FILE],
      // Added after the service began rejecting `.amx`, so no unsigned
      // fallback name is searched for.
      Self::AmdFamily10 => &[AMD_FAMILY10_MODULE_FILE],
    }
  }

  fn not_found_reason(&self) -> String {
    format!("{} not found", self.file_names().join(" or "))
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PawnIoDiscovery {
  pub install_location: Option<PathBuf>,
  pub dll_path: Option<PathBuf>,
  pub module_path: Option<PathBuf>,
  pub pawnio_available: bool,
  pub library_loadable: bool,
  pub driver_openable: bool,
  pub module_loadable: bool,
  pub version: Option<u32>,
  pub fallback_reason: Option<String>,
}

impl PawnIoDiscovery {
  pub(crate) fn unavailable(reason: impl Into<String>) -> Self {
    Self {
      install_location: None,
      dll_path: None,
      module_path: None,
      pawnio_available: false,
      library_loadable: false,
      driver_openable: false,
      module_loadable: false,
      version: None,
      fallback_reason: Some(reason.into()),
    }
  }

  pub(crate) fn probe_install() -> Self {
    let candidates = pawnio_install_candidates();
    Self::probe_install_with_candidates(&candidates)
  }

  fn probe_install_with_candidates(candidates: &[PathBuf]) -> Self {
    let install_location = candidates.iter().find(|path| path.exists()).cloned();
    let dll_path = candidates
      .iter()
      .find_map(|path| find_named_file(path, PAWNIO_DLL_NAME, 4));
    let pawnio_available = dll_path.is_some();
    let fallback_reason =
      (!pawnio_available).then(|| format!("{PAWNIO_DLL_NAME} not found"));

    Self {
      install_location,
      dll_path,
      module_path: None,
      pawnio_available,
      library_loadable: false,
      driver_openable: false,
      module_loadable: false,
      version: None,
      fallback_reason,
    }
  }
}

pub(crate) struct PawnIoClient {
  library: PawnIoLibrary,
  handle: HANDLE,
}

#[derive(Debug, Clone)]
pub(crate) struct PawnIoInitError {
  pub(crate) discovery: Box<PawnIoDiscovery>,
  pub(crate) reason: String,
}

impl PawnIoClient {
  pub(crate) fn open(
    module: PawnIoModule,
  ) -> Result<(Self, PawnIoDiscovery), PawnIoInitError> {
    let mut discovery = discover_pawnio_files(&module);

    let dll_path = match discovery.dll_path.clone() {
      Some(path) => path,
      None => {
        let reason = format!("{PAWNIO_DLL_NAME} not found");
        discovery.fallback_reason = Some(reason.clone());
        return Err(PawnIoInitError {
          discovery: Box::new(discovery),
          reason,
        });
      }
    };

    let module_path = match discovery.module_path.clone() {
      Some(path) => path,
      None => {
        let reason = module.not_found_reason();
        discovery.fallback_reason = Some(reason.clone());
        return Err(PawnIoInitError {
          discovery: Box::new(discovery),
          reason,
        });
      }
    };

    let library = match PawnIoLibrary::load(&dll_path) {
      Ok(library) => {
        discovery.library_loadable = true;
        library
      }
      Err(reason) => {
        discovery.fallback_reason = Some(reason.clone());
        return Err(PawnIoInitError {
          discovery: Box::new(discovery),
          reason,
        });
      }
    };

    let mut version = 0_u32;
    let hr = unsafe { (library.version)(&mut version) };
    if hresult_succeeded(hr) {
      discovery.version = Some(version);
    }

    let mut handle = HANDLE::default();
    let hr = unsafe { (library.open)(&mut handle) };
    if hresult_failed(hr) || handle.is_invalid() {
      let reason = format!("pawnio_open failed: {}", format_hresult(hr));
      discovery.fallback_reason = Some(reason.clone());
      return Err(PawnIoInitError {
        discovery: Box::new(discovery),
        reason,
      });
    }
    discovery.driver_openable = true;

    let blob = match read_protected_module(&module_path) {
      Ok(blob) => blob,
      Err(e) => {
        let _ = unsafe { (library.close)(handle) };
        let reason = format!("failed to read {}: {e}", module_path.display());
        discovery.fallback_reason = Some(reason.clone());
        return Err(PawnIoInitError {
          discovery: Box::new(discovery),
          reason,
        });
      }
    };

    let hr = unsafe { (library.load)(handle, blob.as_ptr(), blob.len()) };
    if hresult_failed(hr) {
      let _ = unsafe { (library.close)(handle) };
      let reason = format!("pawnio_load failed: {}", format_hresult(hr));
      discovery.fallback_reason = Some(reason.clone());
      return Err(PawnIoInitError {
        discovery: Box::new(discovery),
        reason,
      });
    }
    discovery.module_loadable = true;

    Ok((Self { library, handle }, discovery))
  }

  pub(crate) fn read_msr(&self, msr: u64) -> Result<u64, PawnIoError> {
    self.execute_one(c"ioctl_read_msr", &[msr])
  }

  pub(crate) fn read_smu_register(&self, address: u64) -> Result<u64, PawnIoError> {
    // RyzenSMU does not serialize the host bridge index/data pair for callers.
    let _mutex = NamedMutex::acquire(ACCESS_PCI_MUTEX, Duration::from_millis(50))?;
    self.execute_one(c"ioctl_read_smu_register", &[address])
  }

  /// `AMDFamily10` `ioctl_read_miscctl`: PCI bus 0, device `0x18 + node`,
  /// function 3. The module documents no caller mutex for it.
  pub(crate) fn read_amd_family10_miscctl(
    &self,
    node: u64,
    offset: u64,
  ) -> Result<u64, PawnIoError> {
    self.execute_one(c"ioctl_read_miscctl", &[node, offset])
  }

  /// `AMDFamily10` `ioctl_read_smu`. The module writes the host bridge index
  /// without restoring it, so the caller must hold `Global\Access_PCI`.
  pub(crate) fn read_amd_family10_smu(&self, address: u64) -> Result<u64, PawnIoError> {
    self.execute_one(c"ioctl_read_smu", &[address])
  }

  pub(crate) fn select_lpc_slot(&self, slot: u64) -> Result<(), PawnIoError> {
    self.execute_no_output(c"ioctl_select_slot", &[slot])
  }

  pub(crate) fn find_lpc_bars(&self) -> Result<(), PawnIoError> {
    self.execute_no_output(c"ioctl_find_bars", &[])
  }

  pub(crate) fn pio_inb(&self, port: u16) -> Result<u8, PawnIoError> {
    self
      .execute_one(c"ioctl_pio_inb", &[port as u64])
      .map(|out| out as u8)
  }

  pub(crate) fn pio_outb(&self, port: u16, value: u8) -> Result<(), PawnIoError> {
    self.execute_no_output(c"ioctl_pio_outb", &[port as u64, value as u64])
  }

  pub(crate) fn superio_inb(&self, register: u8) -> Result<u8, PawnIoError> {
    self
      .execute_one(c"ioctl_superio_inb", &[register as u64])
      .map(|out| out as u8)
  }

  pub(crate) fn superio_outb(&self, register: u8, value: u8) -> Result<(), PawnIoError> {
    self.execute_no_output(c"ioctl_superio_outb", &[register as u64, value as u64])
  }

  fn execute_one(
    &self,
    function: &'static CStr,
    input: &[u64],
  ) -> Result<u64, PawnIoError> {
    let mut output = [0_u64; 1];
    let returned = self.execute_into(function, input, &mut output, 1)?;
    if returned == 0 {
      return Err(PawnIoError::NoOutput {
        function: function.to_str().unwrap_or(""),
      });
    }

    Ok(output[0])
  }

  fn execute_no_output(
    &self,
    function: &'static CStr,
    input: &[u64],
  ) -> Result<(), PawnIoError> {
    // Always back the output pointer with one stack cell so PawnIOLib
    // receives a valid, aligned, non-null pointer even for no-output IOCTLs,
    // while passing an output count of 0 so it never writes to the buffer.
    let mut output = [0_u64; 1];
    self.execute_into(function, input, &mut output, 0)?;
    Ok(())
  }

  fn execute_into(
    &self,
    function: &'static CStr,
    input: &[u64],
    output: &mut [u64],
    output_cells: usize,
  ) -> Result<usize, PawnIoError> {
    debug_assert!(output_cells <= output.len());
    let mut return_size = 0_usize;
    // SAFETY: `self.handle` is returned by `pawnio_open` and kept alive by
    // `PawnIoClient`; `function` is a static NUL-terminated `CStr`; `input`
    // and `output` pointers reference valid contiguous `u64` buffers for the
    // exact element counts passed to PawnIOLib (`output_cells <= output.len()`).
    // For no-output IOCTLs, `output_cells` is 0 while `output` still provides a
    // valid aligned non-null stack pointer.
    let hr = unsafe {
      (self.library.execute)(
        self.handle,
        function.as_ptr(),
        input.as_ptr(),
        input.len(),
        output.as_mut_ptr(),
        output_cells,
        &mut return_size,
      )
    };
    if hresult_failed(hr) {
      return Err(PawnIoError::Execute {
        function: function.to_str().unwrap_or(""),
        hresult: hr,
      });
    }

    Ok(return_size.min(output_cells))
  }
}

type SharedIntelMsr =
  Result<(Arc<Mutex<PawnIoClient>>, PawnIoDiscovery), PawnIoInitError>;

static SHARED_INTEL_MSR: Mutex<Option<(Instant, SharedIntelMsr)>> = Mutex::new(None);

/// Open the IntelMSR module once and share its executor handle across CPU
/// temperature and power providers.
pub(crate) fn open_shared_intel_msr() -> SharedIntelMsr {
  let mut shared = lock_unpoisoned(&SHARED_INTEL_MSR);

  if shared
    .as_ref()
    .is_some_and(|(at, value)| value.is_err() && at.elapsed() >= Duration::from_secs(30))
  {
    *shared = None;
  }

  shared
    .get_or_insert_with(|| {
      (
        Instant::now(),
        PawnIoClient::open(PawnIoModule::IntelMsr)
          .map(|(client, discovery)| (Arc::new(Mutex::new(client)), discovery)),
      )
    })
    .1
    .clone()
}

/// Read one MSR through the shared IntelMSR executor.
#[expect(
  clippy::disallowed_methods,
  reason = "a panic may have interrupted the driver session, so a poisoned executor is no longer used"
)]
pub(crate) fn read_shared_msr(
  client: &Mutex<PawnIoClient>,
  msr: u64,
) -> Result<u64, PawnIoError> {
  client
    .lock()
    .map_err(|_| PawnIoError::SharedClientPoisoned)?
    .read_msr(msr)
}

/// Called only after the service's temperature/power owners have been dropped.
/// A later demand must reprobe repaired components rather than cache a failure
/// or retain an executor forever while no application needs readings.
pub(crate) fn release_shared_intel_msr() {
  *lock_unpoisoned(&SHARED_INTEL_MSR) = None;
}

impl Drop for PawnIoClient {
  fn drop(&mut self) {
    let _ = unsafe { (self.library.close)(self.handle) };
  }
}

// SAFETY: the PawnIO handle is owned by `PawnIoClient` and closed exactly once
// in `Drop`. Callers serialize stateful module transactions with the
// appropriate ecosystem mutex (`Access_PCI` for SMN, `Access_ISABUS` for
// Super I/O). The DLL remains loaded for the full handle lifetime through
// `PawnIoLibrary`.
unsafe impl Send for PawnIoClient {}

type PawnIoVersion = unsafe extern "system" fn(*mut u32) -> i32;
type PawnIoOpen = unsafe extern "system" fn(*mut HANDLE) -> i32;
type PawnIoLoad = unsafe extern "system" fn(HANDLE, *const u8, usize) -> i32;
type PawnIoExecute = unsafe extern "system" fn(
  HANDLE,
  *const c_char,
  *const u64,
  usize,
  *mut u64,
  usize,
  *mut usize,
) -> i32;
type PawnIoClose = unsafe extern "system" fn(HANDLE) -> i32;

struct PawnIoLibrary {
  _library: Library,
  _file: std::fs::File,
  version: PawnIoVersion,
  open: PawnIoOpen,
  load: PawnIoLoad,
  execute: PawnIoExecute,
  close: PawnIoClose,
}

impl PawnIoLibrary {
  fn load(path: &Path) -> Result<Self, String> {
    let (resolved, file) =
      crate::sensor_service::windows::security::protected_file(path)?;

    let library: Library = unsafe {
      libloading::os::windows::Library::load_with_flags(
        &resolved,
        (LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32).0,
      )
    }
    .map(Into::into)
    .map_err(|e| format!("failed to load {}: {e}", resolved.display()))?;
    let version = *unsafe { library.get::<PawnIoVersion>(b"pawnio_version") }
      .map_err(|e| format!("missing pawnio_version: {e}"))?;
    let open = *unsafe { library.get::<PawnIoOpen>(b"pawnio_open") }
      .map_err(|e| format!("missing pawnio_open: {e}"))?;
    let load = *unsafe { library.get::<PawnIoLoad>(b"pawnio_load") }
      .map_err(|e| format!("missing pawnio_load: {e}"))?;
    let execute = *unsafe { library.get::<PawnIoExecute>(b"pawnio_execute") }
      .map_err(|e| format!("missing pawnio_execute: {e}"))?;
    let close = *unsafe { library.get::<PawnIoClose>(b"pawnio_close") }
      .map_err(|e| format!("missing pawnio_close: {e}"))?;

    Ok(Self {
      _library: library,
      _file: file,
      version,
      open,
      load,
      execute,
      close,
    })
  }
}

fn read_protected_module(path: &Path) -> Result<Vec<u8>, String> {
  if path.extension().and_then(|v| v.to_str()) != Some("bin") {
    return Err("The sensor service requires signed .bin modules".into());
  }

  let (_, mut file) = crate::sensor_service::windows::security::protected_file(path)?;

  if file.metadata().map_err(|e| e.to_string())?.len() > 1_048_576 {
    return Err("PawnIO module exceeds size limit".into());
  }

  let mut blob = Vec::new();
  file.read_to_end(&mut blob).map_err(|e| e.to_string())?;

  // An unrestricted driver would accept an unsigned blob renamed to .bin.
  // Only known signed release bytes may enter this SYSTEM process, even when
  // another application selected that unrestricted driver. Unknown user files
  // are retained, never replaced by a collection or repair attempt.
  let plan =
    crate::external_component_setup::setup_plan(crate::models::ExternalComponent::Pawnio)
      .ok_or("PawnIO release catalog unavailable")?;

  let name = path
    .file_name()
    .and_then(|v| v.to_str())
    .ok_or("Invalid PawnIO module name")?;

  let known = plan
    .file_bundle
    .files
    .iter()
    .find(|file| file.file_name.eq_ignore_ascii_case(name))
    .ok_or("Unknown PawnIO module")?;

  if known.classify(&blob)
    == crate::external_component_setup::ModuleFileCondition::Unrecognized
  {
    return Err(
      "Unrecognized PawnIO module: use a compatible signed release; \
       the existing file was kept"
        .into(),
    );
  }

  Ok(blob)
}

pub(crate) struct NamedMutex {
  handle: HANDLE,
  acquired: bool,
}

impl NamedMutex {
  pub(crate) fn acquire(
    name: &'static str,
    timeout: Duration,
  ) -> Result<Self, MutexError> {
    let wide_name = wide_null(name);
    let handle = open_or_create_mutex(name, PCWSTR(wide_name.as_ptr()))?;
    let wait = unsafe { WaitForSingleObject(handle, timeout.as_millis() as u32) };
    if wait == WAIT_OBJECT_0 || wait == WAIT_ABANDONED {
      Ok(Self {
        handle,
        acquired: true,
      })
    } else {
      let _ = unsafe { CloseHandle(handle) };
      if wait == WAIT_TIMEOUT {
        Err(MutexError::Timeout { name })
      } else {
        Err(MutexError::Wait { name, wait })
      }
    }
  }
}

impl Drop for NamedMutex {
  fn drop(&mut self) {
    if self.acquired {
      let _ = unsafe { ReleaseMutex(self.handle) };
    }
    let _ = unsafe { CloseHandle(self.handle) };
  }
}

fn open_or_create_mutex(
  name: &'static str,
  wide_name: PCWSTR,
) -> Result<HANDLE, MutexError> {
  let access = MUTEX_MODIFY_STATE | SYNCHRONIZATION_SYNCHRONIZE;
  match unsafe { OpenMutexW(access, false, wide_name) } {
    Ok(handle) => Ok(handle),
    Err(open) => create_shared_mutex(wide_name)
      .and_then(|()| unsafe { OpenMutexW(access, false, wide_name) })
      .map_err(|create| MutexError::OpenOrCreate { name, open, create }),
  }
}

/// `MUTEX_ALL_ACCESS` for everyone, the access the ecosystem gives these
/// mutexes. `CreateMutexW` on an existing mutex asks for all of it, so a
/// smaller grant would lock out monitors that do not open before they create.
const SHARED_MUTEX_SDDL: PCWSTR = w!("D:(A;;0x1f0001;;;WD)");

/// Create the mutex and leave it open for the life of this process.
///
/// Whichever process creates a shared mutex sets its access for everyone. If
/// this one closed its handle after each sample, the mutex would vanish and
/// another monitor could create it again without the right to wait on it,
/// which denies every reading until that monitor exits. The name exists for as
/// long as the handle stays open, so this leaves at most one handle per name.
fn create_shared_mutex(wide_name: PCWSTR) -> windows::core::Result<()> {
  let mut descriptor = PSECURITY_DESCRIPTOR::default();
  unsafe {
    ConvertStringSecurityDescriptorToSecurityDescriptorW(
      SHARED_MUTEX_SDDL,
      SDDL_REVISION_1,
      &mut descriptor,
      None,
    )?;
    let attributes = SECURITY_ATTRIBUTES {
      nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
      lpSecurityDescriptor: descriptor.0,
      bInheritHandle: false.into(),
    };
    let created = CreateMutexW(Some(&attributes), false, wide_name);
    let already_existed = GetLastError() == ERROR_ALREADY_EXISTS;
    let _ = LocalFree(Some(HLOCAL(descriptor.0)));

    let handle = created?;
    if already_existed {
      // Another process won the race. Do not prolong the access it chose.
      let _ = CloseHandle(handle);
    }
  }
  Ok(())
}

/// Create the shared mutexes that do not exist yet, before another monitor
/// does. A failure is left to the first sample, which reports it.
pub(crate) fn hold_shared_mutexes() {
  for name in [ACCESS_ISABUS_MUTEX, ACCESS_PCI_MUTEX] {
    let wide_name = wide_null(name);
    if let Ok(handle) = open_or_create_mutex(name, PCWSTR(wide_name.as_ptr())) {
      let _ = unsafe { CloseHandle(handle) };
    }
  }
}

fn discover_pawnio_files(module: &PawnIoModule) -> PawnIoDiscovery {
  let candidates = pawnio_install_candidates();
  let mut discovery = PawnIoDiscovery::probe_install_with_candidates(&candidates);
  let module_path = find_first_module_file(&candidates, module.file_names(), 4);

  discovery.module_path = module_path;
  if discovery.pawnio_available && discovery.module_path.is_none() {
    discovery.fallback_reason = Some(module.not_found_reason());
  }
  discovery
}

fn pawnio_install_candidates() -> Vec<PathBuf> {
  let mut candidates = Vec::new();
  if let Some(registry_path) = pawnio_install_location_from_registry() {
    candidates.push(registry_path);
  }
  for var in ["ProgramFiles", "ProgramW6432", "ProgramFiles(x86)"] {
    if let Some(value) = std::env::var_os(var) {
      let path = PathBuf::from(value).join("PawnIO");
      if !candidates.iter().any(|candidate| candidate == &path) {
        candidates.push(path);
      }
    }
  }
  candidates
}

const PAWNIO_UNINSTALL_SUBKEY: &str =
  r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\PawnIO";
const MAX_REGISTRY_PATH_BYTES: u32 = 64 * 1024;

struct RegKeyGuard(HKEY);

impl Drop for RegKeyGuard {
  fn drop(&mut self) {
    let _ = unsafe { RegCloseKey(self.0) };
  }
}

fn pawnio_install_location_from_registry() -> Option<PathBuf> {
  let subkey_w = wide_null(PAWNIO_UNINSTALL_SUBKEY);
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
  if opened != ERROR_SUCCESS {
    return None;
  }
  let _guard = RegKeyGuard(key);

  let value_w = wide_null("InstallLocation");
  let mut kind = REG_VALUE_TYPE::default();
  let mut size: u32 = 0;
  let probed = unsafe {
    RegQueryValueExW(
      key,
      PCWSTR(value_w.as_ptr()),
      None,
      Some(&mut kind),
      None,
      Some(&mut size),
    )
  };
  if probed != ERROR_SUCCESS
    || kind != REG_SZ
    || size == 0
    || size > MAX_REGISTRY_PATH_BYTES
  {
    return None;
  }

  let mut buffer = vec![0_u8; size as usize];
  let read = unsafe {
    RegQueryValueExW(
      key,
      PCWSTR(value_w.as_ptr()),
      None,
      Some(&mut kind),
      Some(buffer.as_mut_ptr()),
      Some(&mut size),
    )
  };
  if read != ERROR_SUCCESS || kind != REG_SZ {
    return None;
  }

  decode_registry_utf16_path(&buffer[..buffer.len().min(size as usize)])
}

fn decode_registry_utf16_path(bytes: &[u8]) -> Option<PathBuf> {
  let (pairs, _) = bytes.as_chunks::<2>();
  let units: Vec<u16> = pairs.iter().map(|pair| u16::from_le_bytes(*pair)).collect();
  let end = units
    .iter()
    .position(|&unit| unit == 0)
    .unwrap_or(units.len());
  let value = String::from_utf16_lossy(&units[..end]);
  let trimmed = value.trim();
  (!trimmed.is_empty()).then(|| PathBuf::from(trimmed))
}

fn find_first_module_file(
  roots: &[PathBuf],
  file_names: &[&str],
  max_depth: usize,
) -> Option<PathBuf> {
  file_names.iter().find_map(|file_name| {
    roots
      .iter()
      .find_map(|root| find_named_file(root, file_name, max_depth))
  })
}

fn find_named_file(root: &Path, file_name: &str, max_depth: usize) -> Option<PathBuf> {
  if max_depth == 0 || !root.exists() {
    return None;
  }

  let direct = root.join(file_name);
  if direct.is_file() {
    return Some(direct);
  }

  let entries = fs::read_dir(root).ok()?;
  for entry in entries.flatten() {
    let path = entry.path();
    if path.is_file()
      && path
        .file_name()
        .and_then(|name| name.to_str())
        .map(|name| name.eq_ignore_ascii_case(file_name))
        .unwrap_or(false)
    {
      return Some(path);
    }
    if path.is_dir()
      && let Some(found) = find_named_file(&path, file_name, max_depth - 1)
    {
      return Some(found);
    }
  }

  None
}

fn hresult_succeeded(hr: i32) -> bool {
  hr >= 0
}

fn hresult_failed(hr: i32) -> bool {
  !hresult_succeeded(hr)
}

fn format_hresult(hr: i32) -> String {
  format!("0x{:08X}", hr as u32)
}

fn wide_null(value: &str) -> Vec<u16> {
  value.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn production_signed_modules_are_preferred() {
    assert_eq!(
      PawnIoModule::IntelMsr.file_names(),
      ["IntelMSR.bin", "IntelMSR.amx"]
    );
    assert_eq!(
      PawnIoModule::RyzenSmu.file_names(),
      ["RyzenSMU.bin", "RyzenSMU.amx"]
    );
    assert_eq!(
      PawnIoModule::AmdFamily17.file_names(),
      ["AMDFamily17.bin", "AMDFamily17.amx"]
    );
    assert_eq!(PawnIoModule::LpcIo.file_names(), ["LpcIO.bin", "LpcIO.amx"]);
    assert_eq!(PawnIoModule::AmdFamily10.file_names(), ["AMDFamily10.bin"]);
  }

  #[test]
  fn a_missing_amd_family10_module_names_only_its_own_file() {
    let reason = PawnIoModule::AmdFamily10.not_found_reason();

    assert_eq!(reason, "AMDFamily10.bin not found");
    assert_eq!(
      crate::models::external_component_guidance::classify_external_component_reason(
        &reason
      ),
      crate::models::ExternalComponentReasonKind::Missing
    );
  }

  #[test]
  fn execute_failure_keeps_the_surfaced_reason_and_its_guidance_kind() {
    let error = PawnIoError::Execute {
      function: "ioctl_pio_inb",
      hresult: 0x8007_0005_u32 as i32,
    };

    assert_eq!(
      error.to_string(),
      "pawnio_execute ioctl_pio_inb failed: 0x80070005"
    );
    assert_eq!(
      crate::models::external_component_guidance::classify_external_component_reason(
        &error.to_string()
      ),
      crate::models::ExternalComponentReasonKind::Permission
    );
  }

  #[test]
  fn poisoned_shared_client_keeps_its_surfaced_reason() {
    assert_eq!(
      PawnIoError::SharedClientPoisoned.to_string(),
      "shared IntelMSR client lock poisoned"
    );
  }

  #[test]
  fn missing_output_names_the_function() {
    assert_eq!(
      PawnIoError::NoOutput {
        function: "ioctl_read_msr"
      }
      .to_string(),
      "pawnio_execute ioctl_read_msr returned no output cells"
    );
  }

  #[test]
  fn mutex_failures_keep_their_text_through_the_client_error() {
    let timeout = MutexError::Timeout {
      name: ACCESS_ISABUS_MUTEX,
    };
    let wait = MutexError::Wait {
      name: ACCESS_PCI_MUTEX,
      wait: WAIT_EVENT(u32::MAX),
    };

    assert_eq!(
      PawnIoError::from(timeout).to_string(),
      "timed out waiting for mutex Global\\Access_ISABUS.HTP.Method"
    );
    assert_eq!(
      wait.to_string(),
      "failed waiting for mutex Global\\Access_PCI: WAIT_EVENT(4294967295)"
    );
  }

  /// Create `name` with `sddl`, as another monitor would.
  fn foreign_mutex(name: &str, sddl: PCWSTR) -> HANDLE {
    let mut descriptor = PSECURITY_DESCRIPTOR::default();
    unsafe {
      ConvertStringSecurityDescriptorToSecurityDescriptorW(
        sddl,
        SDDL_REVISION_1,
        &mut descriptor,
        None,
      )
      .unwrap();
      let attributes = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor.0,
        bInheritHandle: false.into(),
      };
      let handle =
        CreateMutexW(Some(&attributes), false, PCWSTR(wide_null(name).as_ptr())).unwrap();
      let _ = LocalFree(Some(HLOCAL(descriptor.0)));
      handle
    }
  }

  fn mutex_exists(name: &str) -> bool {
    let wide_name = wide_null(name);
    unsafe {
      OpenMutexW(
        SYNCHRONIZATION_SYNCHRONIZE,
        false,
        PCWSTR(wide_name.as_ptr()),
      )
      .map(|handle| CloseHandle(handle).unwrap())
      .is_ok()
    }
  }

  #[test]
  fn a_mutex_created_here_outlives_the_guard_with_full_access_for_everyone() {
    use windows::Win32::System::Threading::MUTEX_ALL_ACCESS;

    let name = "Local\\HardwareVisualizer.Test.CreatedHere";
    drop(NamedMutex::acquire(name, Duration::from_millis(50)).unwrap());

    let wide_name = wide_null(name);
    let other =
      unsafe { OpenMutexW(MUTEX_ALL_ACCESS, false, PCWSTR(wide_name.as_ptr())) }.unwrap();
    assert_eq!(dacl_sddl(other), "D:(A;;0x1f0001;;;WD)");
    unsafe { CloseHandle(other) }.unwrap();
    // The released mutex can be taken again.
    NamedMutex::acquire(name, Duration::from_millis(50)).unwrap();
  }

  #[test]
  fn a_mutex_of_another_monitor_is_not_kept_after_the_guard() {
    let name = "Local\\HardwareVisualizer.Test.Foreign";
    let foreign = foreign_mutex(name, w!("D:(A;;0x1f0001;;;WD)"));
    drop(NamedMutex::acquire(name, Duration::from_millis(50)).unwrap());

    unsafe { CloseHandle(foreign) }.unwrap();

    assert!(!mutex_exists(name));
  }

  #[test]
  fn a_mutex_without_the_right_to_wait_is_denied_until_its_owner_exits() {
    let name = "Local\\HardwareVisualizer.Test.NoSynchronize";
    // Read from `Global\Access_ISABUS.HTP.Method` on a PC running NZXT CAM
    // 4.76.9.72: everyone may do anything except wait (SYNCHRONIZE).
    let foreign = foreign_mutex(name, w!("D:(A;;CCSDRCWDWO;;;WD)"));

    assert!(matches!(
      NamedMutex::acquire(name, Duration::from_millis(50)),
      Err(MutexError::OpenOrCreate { .. })
    ));

    unsafe { CloseHandle(foreign) }.unwrap();
    NamedMutex::acquire(name, Duration::from_millis(50)).unwrap();
    assert!(mutex_exists(name));
  }

  fn dacl_sddl(handle: HANDLE) -> String {
    use windows::Win32::Security::Authorization::{
      ConvertSecurityDescriptorToStringSecurityDescriptorW, GetSecurityInfo,
      SE_KERNEL_OBJECT,
    };
    use windows::Win32::Security::DACL_SECURITY_INFORMATION;

    let mut descriptor = PSECURITY_DESCRIPTOR::default();
    let mut text = windows::core::PWSTR::null();
    unsafe {
      GetSecurityInfo(
        handle,
        SE_KERNEL_OBJECT,
        DACL_SECURITY_INFORMATION,
        None,
        None,
        None,
        None,
        Some(&mut descriptor),
      )
      .ok()
      .unwrap();
      ConvertSecurityDescriptorToStringSecurityDescriptorW(
        descriptor,
        SDDL_REVISION_1,
        DACL_SECURITY_INFORMATION,
        &mut text,
        None,
      )
      .unwrap();
      let sddl = text.to_string().unwrap();
      let _ = LocalFree(Some(HLOCAL(text.0.cast())));
      let _ = LocalFree(Some(HLOCAL(descriptor.0)));
      sddl
    }
  }

  #[test]
  fn registry_utf16_path_stops_at_first_nul_and_trims() {
    let wide: Vec<u16> = "  C:\\Program Files\\PawnIO \0ignored\0"
      .encode_utf16()
      .collect();
    let bytes: Vec<u8> = wide.into_iter().flat_map(u16::to_le_bytes).collect();
    assert_eq!(
      decode_registry_utf16_path(&bytes),
      Some(PathBuf::from(r"C:\Program Files\PawnIO"))
    );

    let blank: Vec<u8> = "   \0".encode_utf16().flat_map(u16::to_le_bytes).collect();
    assert_eq!(decode_registry_utf16_path(&blank), None);
  }
}
