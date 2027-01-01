//! Clock limit reasons and board power from the NVIDIA driver's `nvml.dll`.
//! NVAPI's own query, `NvAPI_GPU_GetPerfDecreaseInfo`, reports no reason while
//! NVML names a voltage or reliability limit, so NVML is read beside NVAPI
//! (#2982). `docs/specs/sensors/gpu-nvidia-nvml.md` specifies the power reading.

use std::collections::HashMap;
use std::ffi::{CString, c_char, c_int, c_uint, c_ulonglong, c_void};
use std::sync::OnceLock;
use std::thread;
use std::time::Duration;
use tokio::sync::{Semaphore, oneshot};
use tokio::time::timeout;

use super::system_dll::load_system_dll;
use crate::log_debug;
use crate::models::{GpuClockLimits, GpuPower};
use crate::providers::{nvml_clock_limits, nvml_power};

const NVML_DLL_NAME: &str = "nvml.dll";
// Leave the rest of the one-second collector cycle time for other providers.
const NVML_WAIT_BUDGET: Duration = Duration::from_millis(500);

const NVML_SUCCESS: c_int = 0;
const NVML_ERROR_NOT_SUPPORTED: c_int = 3;
const NVML_ERROR_FUNCTION_NOT_FOUND: c_int = 13;

type InitFn = unsafe extern "C" fn() -> c_int;
type DeviceByPciBusIdFn =
  unsafe extern "C" fn(pci_bus_id: *const c_char, device: *mut *mut c_void) -> c_int;
type ClockEventReasonsFn =
  unsafe extern "C" fn(device: *mut c_void, reasons: *mut c_ulonglong) -> c_int;
type PowerUsageFn =
  unsafe extern "C" fn(device: *mut c_void, milliwatts: *mut c_uint) -> c_int;

/// What NVML reads for one GPU beside NVAPI.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct NvmlReadings {
  pub(crate) clock_limits: GpuClockLimits,
  pub(crate) power: GpuPower,
}

struct Nvml {
  device_by_pci_bus_id: DeviceByPciBusIdFn,
  /// `None` when the driver is too old to export the query.
  clock_event_reasons: Option<ClockEventReasonsFn>,
  power_usage: Option<PowerUsageFn>,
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
      let clock_event_reasons = library
        .get::<ClockEventReasonsFn>(b"nvmlDeviceGetCurrentClocksEventReasons\0")
        .or_else(|_| library.get(b"nvmlDeviceGetCurrentClocksThrottleReasons\0"))
        .ok()
        .map(|query| *query);
      let power_usage = library
        .get::<PowerUsageFn>(b"nvmlDeviceGetPowerUsage\0")
        .ok()
        .map(|query| *query);
      match init() {
        NVML_SUCCESS => Ok(Self {
          device_by_pci_bus_id,
          clock_event_reasons,
          power_usage,
          _library: library,
        }),
        status => Err(LoadError::Init(status)),
      }
    }
  }

  fn readings(&self, pci_address: &str) -> NvmlReadings {
    let Ok(pci_address) = CString::new(pci_address) else {
      return NvmlReadings::default();
    };
    let mut device = std::ptr::null_mut();
    // SAFETY: NVML is initialized and the address is a NUL-terminated string.
    let status =
      unsafe { (self.device_by_pci_bus_id)(pci_address.as_ptr(), &mut device) };
    if status != NVML_SUCCESS {
      return NvmlReadings {
        clock_limits: limits_from_status(status, 0),
        power: power_from_status(status, 0),
      };
    }

    let mut reasons = 0;
    let mut milliwatts = 0;
    // SAFETY: the lookup above succeeded and filled the handle, and each query
    // writes one integer of the type `nvml.h` declares.
    let (reasons_status, power_status) = unsafe {
      (
        self
          .clock_event_reasons
          .map_or(NVML_ERROR_FUNCTION_NOT_FOUND, |read| {
            read(device, &mut reasons)
          }),
        self
          .power_usage
          .map_or(NVML_ERROR_FUNCTION_NOT_FOUND, |read| {
            read(device, &mut milliwatts)
          }),
      )
    };
    NvmlReadings {
      clock_limits: limits_from_status(reasons_status, reasons),
      power: power_from_status(power_status, milliwatts),
    }
  }
}

fn limits_from_status(status: c_int, reasons: u64) -> GpuClockLimits {
  match status {
    NVML_SUCCESS => nvml_clock_limits::from_event_reasons(reasons),
    NVML_ERROR_NOT_SUPPORTED | NVML_ERROR_FUNCTION_NOT_FOUND => {
      GpuClockLimits::Unsupported
    }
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

fn power_from_status(status: c_int, milliwatts: u32) -> GpuPower {
  match status {
    NVML_SUCCESS => nvml_power::from_milliwatts(milliwatts),
    NVML_ERROR_NOT_SUPPORTED | NVML_ERROR_FUNCTION_NOT_FOUND => GpuPower::Unsupported,
    status => {
      log_debug!(
        "nvml_power_usage_failed",
        "power_from_status",
        Some(&format!("NVML status {status}"))
      );
      GpuPower::Unknown
    }
  }
}

/// What NVML reads for the GPUs at `pci_addresses`, keyed by address. A GPU is
/// absent when NVML did not answer in time.
pub(crate) async fn readings(
  pci_addresses: Vec<String>,
) -> HashMap<String, NvmlReadings> {
  static READER: Semaphore = Semaphore::const_new(1);
  if pci_addresses.is_empty() {
    return HashMap::new();
  }
  read_within(&READER, NVML_WAIT_BUDGET, move || read_all(pci_addresses))
    .await
    .unwrap_or_default()
}

fn read_all(pci_addresses: Vec<String>) -> HashMap<String, NvmlReadings> {
  static NVML: OnceLock<Nvml> = OnceLock::new();
  let nvml = match NVML.get() {
    Some(nvml) => Ok(nvml),
    None => Nvml::load().map(|nvml| NVML.get_or_init(|| nvml)),
  };
  pci_addresses
    .into_iter()
    .map(|address| {
      let readings = match &nvml {
        Ok(nvml) => nvml.readings(&address),
        Err(LoadError::Missing) => NvmlReadings {
          clock_limits: GpuClockLimits::Unsupported,
          power: GpuPower::Unsupported,
        },
        Err(LoadError::Init(status)) => NvmlReadings {
          clock_limits: limits_from_status(*status, 0),
          power: power_from_status(*status, 0),
        },
      };
      (address, readings)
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

  #[test]
  fn a_failed_power_read_is_never_zero_watts() {
    const NVML_ERROR_GPU_IS_LOST: c_int = 15;
    assert_eq!(
      power_from_status(NVML_SUCCESS, 45_000),
      GpuPower::Watts(45.0)
    );
    for status in [NVML_ERROR_NOT_SUPPORTED, NVML_ERROR_FUNCTION_NOT_FOUND] {
      assert_eq!(power_from_status(status, 0), GpuPower::Unsupported);
    }
    assert_eq!(
      power_from_status(NVML_ERROR_GPU_IS_LOST, 0),
      GpuPower::Unknown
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
