//! Clock limit reasons from the NVIDIA driver's `nvml.dll`. NVAPI's own query,
//! `NvAPI_GPU_GetPerfDecreaseInfo`, reports no reason while NVML names a
//! voltage or reliability limit, so NVML is read beside NVAPI (#2982).

use std::collections::HashMap;
use std::ffi::{CString, c_char, c_int, c_ulonglong, c_void};
use std::sync::OnceLock;
use std::thread;
use std::time::Duration;
use tokio::sync::{Semaphore, oneshot};
use tokio::time::timeout;

use super::system_dll::load_system_dll;
use crate::infrastructure::providers::nvml_clock_limits;
use crate::log_debug;
use crate::models::GpuClockLimits;

const NVML_DLL_NAME: &str = "nvml.dll";
// Leave the rest of the one-second collector cycle time for other providers.
const NVML_WAIT_BUDGET: Duration = Duration::from_millis(500);

const NVML_SUCCESS: c_int = 0;
const NVML_ERROR_NOT_SUPPORTED: c_int = 3;

type InitFn = unsafe extern "C" fn() -> c_int;
type DeviceByPciBusIdFn =
  unsafe extern "C" fn(pci_bus_id: *const c_char, device: *mut *mut c_void) -> c_int;
type ClockEventReasonsFn =
  unsafe extern "C" fn(device: *mut c_void, reasons: *mut c_ulonglong) -> c_int;

struct Nvml {
  device_by_pci_bus_id: DeviceByPciBusIdFn,
  clock_event_reasons: ClockEventReasonsFn,
  /// Keeps the entry points above valid.
  _library: libloading::Library,
}

enum LoadError {
  /// The installed driver has no usable NVML.
  Missing,
  /// NVML is there but did not start; a later cycle may succeed.
  Init(c_int),
}

impl Nvml {
  fn load() -> Result<Self, LoadError> {
    // SAFETY: only the NVIDIA driver's DLL in System32 can be loaded, and the
    // signatures are those `nvml.h` declares for these exports.
    unsafe {
      let library = load_system_dll(NVML_DLL_NAME).map_err(|_| LoadError::Missing)?;
      let init = *library
        .get::<InitFn>(b"nvmlInit_v2\0")
        .map_err(|_| LoadError::Missing)?;
      let device_by_pci_bus_id = *library
        .get::<DeviceByPciBusIdFn>(b"nvmlDeviceGetHandleByPciBusId_v2\0")
        .map_err(|_| LoadError::Missing)?;
      // Older drivers export the query only under its former name.
      let clock_event_reasons = *library
        .get::<ClockEventReasonsFn>(b"nvmlDeviceGetCurrentClocksEventReasons\0")
        .or_else(|_| library.get(b"nvmlDeviceGetCurrentClocksThrottleReasons\0"))
        .map_err(|_| LoadError::Missing)?;
      match init() {
        NVML_SUCCESS => Ok(Self {
          device_by_pci_bus_id,
          clock_event_reasons,
          _library: library,
        }),
        status => Err(LoadError::Init(status)),
      }
    }
  }

  fn clock_limits(&self, pci_address: &str) -> GpuClockLimits {
    let Ok(pci_address) = CString::new(pci_address) else {
      return GpuClockLimits::Unknown;
    };
    let mut device = std::ptr::null_mut();
    let mut reasons = 0;
    // SAFETY: NVML is initialized, the address is a NUL-terminated string, and
    // the handle is used only after the lookup that filled it succeeded.
    let status = unsafe {
      match (self.device_by_pci_bus_id)(pci_address.as_ptr(), &mut device) {
        NVML_SUCCESS => (self.clock_event_reasons)(device, &mut reasons),
        status => status,
      }
    };
    limits_from_status(status, reasons)
  }
}

fn limits_from_status(status: c_int, reasons: u64) -> GpuClockLimits {
  match status {
    NVML_SUCCESS => nvml_clock_limits::from_event_reasons(reasons),
    NVML_ERROR_NOT_SUPPORTED => GpuClockLimits::Unsupported,
    status => {
      log_debug!(
        "nvml_clock_event_reasons_failed",
        "limits_from_status",
        Some(&format!("NVML status {status}"))
      );
      GpuClockLimits::Unknown
    }
  }
}

/// The clock limits of the GPUs at `pci_addresses`, keyed by address. A GPU is
/// absent when NVML did not answer in time.
pub(crate) async fn clock_limits(
  pci_addresses: Vec<String>,
) -> HashMap<String, GpuClockLimits> {
  static READER: Semaphore = Semaphore::const_new(1);
  if pci_addresses.is_empty() {
    return HashMap::new();
  }
  read_within(&READER, NVML_WAIT_BUDGET, move || {
    read_clock_limits(pci_addresses)
  })
  .await
  .unwrap_or_default()
}

fn read_clock_limits(pci_addresses: Vec<String>) -> HashMap<String, GpuClockLimits> {
  static NVML: OnceLock<Nvml> = OnceLock::new();
  let nvml = match NVML.get() {
    Some(nvml) => Ok(nvml),
    None => Nvml::load().map(|nvml| NVML.get_or_init(|| nvml)),
  };
  pci_addresses
    .into_iter()
    .map(|address| {
      let limits = match &nvml {
        Ok(nvml) => nvml.clock_limits(&address),
        Err(LoadError::Missing) => GpuClockLimits::Unsupported,
        Err(LoadError::Init(status)) => limits_from_status(*status, 0),
      };
      (address, limits)
    })
    .collect()
}

/// Run a driver read on its own thread and wait at most `budget` for it. A
/// read that is late keeps `reader` until the driver returns, so a stalled
/// driver holds one thread and later cycles skip the read.
async fn read_within<T: Send + 'static>(
  reader: &'static Semaphore,
  budget: Duration,
  read: impl FnOnce() -> T + Send + 'static,
) -> Option<T> {
  let permit = reader.try_acquire().ok()?;
  let (sender, receiver) = oneshot::channel();
  thread::Builder::new()
    .name("nvml-sample".into())
    .spawn(move || {
      let _permit = permit;
      let _ = sender.send(read());
    })
    .ok()?;
  timeout(budget, receiver).await.ok()?.ok()
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::models::GpuClockLimitReason;
  use std::sync::mpsc;

  #[test]
  fn only_not_supported_proves_that_a_gpu_has_no_reasons() {
    const NVML_ERROR_GPU_IS_LOST: c_int = 15;
    assert_eq!(
      limits_from_status(NVML_SUCCESS, 0x4),
      GpuClockLimits::Reported(vec![GpuClockLimitReason::PowerLimit])
    );
    assert_eq!(
      limits_from_status(NVML_ERROR_NOT_SUPPORTED, 0),
      GpuClockLimits::Unsupported
    );
    assert_eq!(
      limits_from_status(NVML_ERROR_GPU_IS_LOST, 0),
      GpuClockLimits::Unknown
    );
  }

  #[tokio::test]
  async fn a_stalled_read_is_abandoned_and_not_started_again() {
    static READER: Semaphore = Semaphore::const_new(1);
    let (release, stalled) = mpsc::channel::<()>();

    let late = read_within(&READER, Duration::from_millis(20), move || {
      let _ = stalled.recv();
    })
    .await;
    assert_eq!(late, None);

    let budget = Duration::from_secs(5);
    assert_eq!(read_within(&READER, budget, || 1).await, None);

    release.send(()).unwrap();
    drop(READER.acquire().await.unwrap());
    assert_eq!(read_within(&READER, budget, || 2).await, Some(2));
  }
}
