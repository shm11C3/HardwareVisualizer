use super::system_dll::load_system_dll;
use crate::models;
use crate::{log_debug, log_error, log_warn};
use nvapi;
use nvapi::{Kibibytes, UtilizationDomain};
use std::collections::BTreeMap;
use std::fmt;
use std::sync::OnceLock;
use tokio::task::JoinError;
use tokio::task::spawn_blocking;

const NVAPI_DLL_NAME: &str = "nvapi64.dll";

/// Enumerate the NVIDIA GPUs, or return `LibraryNotFound` when no NVIDIA driver
/// is installed. Every other NVAPI call needs a GPU from here, so the DLL is
/// always bound first.
#[expect(
  clippy::disallowed_methods,
  reason = "NVAPI is bound to the System32 DLL on the line above"
)]
pub fn enumerate_physical_gpus() -> Result<Vec<nvapi::PhysicalGpu>, nvapi::Status> {
  bind_system_nvapi()?;
  nvapi::PhysicalGpu::enumerate()
}

/// Give the `nvapi` crate the entry point of the System32 DLL. Left alone, the
/// crate loads `nvapi64.dll` by bare name and, without an NVIDIA driver, repeats
/// the search on every call, so a DLL planted in `PATH` would be loaded into an
/// elevated process. The caller must not call NVAPI when this fails.
fn bind_system_nvapi() -> Result<(), nvapi::Status> {
  static NVAPI: OnceLock<libloading::Library> = OnceLock::new();
  if NVAPI.get().is_some() {
    return Ok(());
  }

  // SAFETY: only the NVIDIA driver's DLL in System32 can be loaded, and its
  // `nvapi_QueryInterface` export has this signature. The library stays loaded
  // for the life of the process, so the entry point stays valid. A thread that
  // loses the race to store it drops a second reference to the same module.
  unsafe {
    let library =
      load_system_dll(NVAPI_DLL_NAME).map_err(|_| nvapi::Status::LibraryNotFound)?;
    let query_interface = *library
      .get::<nvapi::sys::nvapi::QueryInterfaceFn>(nvapi::sys::nvapi::FN_NAME)
      .map_err(|_| nvapi::Status::LibraryNotFound)?;
    nvapi::sys::nvapi::set_query_interface(query_interface);
    let _ = NVAPI.set(library);
  }
  Ok(())
}

/// NVAPI memory size in `Kibibytes`, displayed with a KB / MB / GB unit.
struct RoundedKibibytes {
  kibibytes: Kibibytes,
  precision: u32,
}

///
/// ## Format `Kibibytes`
///
impl fmt::Display for RoundedKibibytes {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    let value = self.kibibytes.0;
    if value < 1000 {
      write!(f, "{value} KB")
    } else if value < 1000000 {
      let value_in_mib = value as f32 / 1024.0;
      write!(
        f,
        "{:.precision$} MB",
        value_in_mib,
        precision = self.precision as usize
      )
    } else {
      let value_in_gib = value as f32 / 1048576.0;
      write!(
        f,
        "{:.precision$} GB",
        value_in_gib,
        precision = self.precision as usize
      )
    }
  }
}

///
/// Get GPU usage (using NVAPI)
///
pub async fn get_nvidia_gpu_usage() -> Result<f32, nvapi::Status> {
  let handle = spawn_blocking(|| {
    log_debug!("start", "get_nvidia_gpu_usage", None::<&str>);

    let gpus = enumerate_physical_gpus()?;

    if gpus.is_empty() {
      log_debug!(
        "not found",
        "get_nvidia_gpu_usage",
        Some("gpu is not found")
      );
      return Err(nvapi::Status::Error); // Return error if GPU is not found
    }

    let mut total_usage = 0.0;
    let mut gpu_count = 0;

    for gpu in gpus.iter() {
      let usage = match gpu.usages() {
        Ok(usage) => usage,
        Err(e) => {
          log_error!("usages_failed", "get_nvidia_gpu_usage", Some(e.to_string()));
          return Err(e);
        }
      };

      if let Some(gpu_usage) = usage.get(&UtilizationDomain::Graphics) {
        let usage_f32 = gpu_usage.0 as f32 / 100.0; // Convert Percentage to f32
        total_usage += usage_f32;
        gpu_count += 1;
      }
    }

    log_debug!(
      &format!("gpu_count: {gpu_count:?}"),
      "get_nvidia_gpu_usage",
      None::<&str>
    );

    if gpu_count == 0 {
      log_warn!(
        "no_usage",
        "get_nvidia_gpu_usage",
        Some("No GPU usage data collected")
      );
      return Err(nvapi::Status::Error); // Error handling when usage cannot be obtained
    }

    let average_usage = total_usage / gpu_count as f32;

    log_debug!("end", "get_nvidia_gpu_usage", None::<&str>);

    Ok(average_usage)
  });

  handle.await.map_err(|e: JoinError| {
    log_error!("join_error", "get_nvidia_gpu_usage", Some(e.to_string()));
    nvapi::Status::Error
  })?
}

///
/// ## Get GPU temperature (using NVAPI)
///
pub async fn get_nvidia_gpu_temperature()
-> Result<Vec<models::hardware::NameValue>, nvapi::Status> {
  let handle = spawn_blocking(|| {
    log_debug!("start", "get_nvidia_gpu_temperature", None::<&str>);

    let gpus = enumerate_physical_gpus()?;

    if gpus.is_empty() {
      log_debug!(
        "not found",
        "get_nvidia_gpu_temperature",
        Some("gpu is not found")
      );
    }

    let mut temperatures = Vec::new();

    for gpu in gpus.iter() {
      // Get temperature information
      let thermal_settings = gpu.thermal_settings(None).map_err(|e| {
        log_debug!(
          "thermal_settings_failed",
          "get_nvidia_gpu_temperature",
          Some(&format!("{e:?}"))
        );
        nvapi::Status::Error
      })?;

      // Some GPUs (e.g. headless / virtual NVIDIA devices) expose no thermal
      // sensors, so skip them rather than fabricating 0 °C (DP-02).
      let Some(value) =
        first_sensor_reading(&thermal_settings, |t| t.current_temperature.0)
      else {
        continue;
      };

      temperatures.push(models::hardware::NameValue {
        name: gpu.full_name().unwrap_or("Unknown".to_string()),
        value,
      });
    }

    Ok(temperatures)
  });

  handle.await.map_err(|e: JoinError| {
    log_error!(
      "join_error",
      "get_nvidia_gpu_temperature",
      Some(e.to_string())
    );
    nvapi::Status::Error
  })?
}

///
/// Get GPU information
///
pub async fn get_nvidia_gpu_info() -> Result<Vec<models::hardware::GraphicInfo>, String> {
  let handle = spawn_blocking(|| {
    log_debug!("start", "get_nvidia_gpu_info", None::<&str>);

    let gpus = match enumerate_physical_gpus() {
      Ok(gpus) => gpus,
      Err(e) => {
        log_error!(
          "enumerate_failed",
          "get_nvidia_gpu_info",
          Some(e.to_string())
        );
        return Err(e.to_string());
      }
    };

    if gpus.is_empty() {
      log_debug!("not found", "get_nvidia_gpu_info", Some("gpu is not found"));
    }

    let mut gpu_info_list = Vec::new();

    for gpu in gpus.iter() {
      let clock = gpu
        .clock_frequencies(nvapi::ClockFrequencyType::Current)
        .ok()
        .and_then(|clocks| clocks.get(&nvapi::ClockDomain::Graphics).copied())
        .map_or(0, |nvapi::Kilohertz(khz)| khz);
      let memory = gpu.memory_info().ok();
      let format_memory = |kibibytes| {
        RoundedKibibytes {
          kibibytes,
          precision: 1,
        }
        .to_string()
      };
      gpu_info_list.push(models::hardware::GraphicInfo {
        id: gpu.gpu_id().map(|id| id.to_string()).unwrap_or_default(),
        name: gpu.full_name().unwrap_or_default(),
        vendor_name: "NVIDIA".to_string(),
        clock,
        memory_size: memory
          .as_ref()
          .map_or_else(|| "N/A".into(), |m| format_memory(m.shared)),
        memory_size_dedicated: memory
          .as_ref()
          .map_or_else(|| "N/A".into(), |m| format_memory(m.dedicated)),
        core_count: gpu
          .core_count()
          .ok()
          .filter(|&count| count > 0)
          .map(|count| count.to_string()),
      });
    }

    log_debug!("end", "get_nvidia_gpu_info", None::<&str>);

    Ok(gpu_info_list)
  });

  handle.await.map_err(|e: JoinError| {
    log_error!("join_error", "get_nvidia_gpu_info", Some(e.to_string()));
    nvapi::Status::Error.to_string()
  })?
}

fn first_sensor_reading<T>(items: &[T], read: impl FnOnce(&T) -> i32) -> Option<i32> {
  items.first().map(read)
}

fn compute_dedicated_memory_used_kb(dedicated: u32, available: u32) -> Option<u32> {
  // NVAPI may transiently report `available > dedicated`; return None rather
  // than fabricating 0 KB from inconsistent counters (DP-02).
  dedicated.checked_sub(available)
}

///
/// Get GPU usage from `PhysicalGpu`
///
pub fn get_gpu_usage_from_physical_gpu(gpu: &nvapi::PhysicalGpu) -> Option<f32> {
  let usage = match gpu.usages() {
    Ok(usage) => usage,
    Err(e) => {
      log_error!("usages_failed", "get_gpu_usage", Some(e.to_string()));
      return None;
    }
  };

  usage
    .get(&UtilizationDomain::Graphics)
    .map(|gpu_usage| gpu_usage.0 as f32)
}

///
/// Get GPU temperature from `PhysicalGpu`
///
pub fn get_gpu_temperature_from_physical_gpu(gpu: &nvapi::PhysicalGpu) -> Option<i32> {
  let thermal_settings = match gpu.thermal_settings(None) {
    Ok(thermal_settings) => thermal_settings,
    Err(e) => {
      log_warn!(
        "thermal_settings_failed",
        "get_gpu_temperature",
        Some(&format!("{e:?}"))
      );
      return None;
    }
  };

  // GPUs with no thermal sensor return an empty Vec; return None instead of 0.
  first_sensor_reading(&thermal_settings, |t| t.current_temperature.0)
}

///
/// Get GPU cooler level (fan speed %) from `PhysicalGpu`
///
pub fn get_gpu_cooler_level_from_physical_gpu(gpu: &nvapi::PhysicalGpu) -> Option<u32> {
  match gpu.cooler_settings(None) {
    Ok(coolers) => coolers.first().map(|c| c.current_level.0),
    Err(e) => {
      log_debug!(
        "cooler_settings_failed",
        "get_gpu_cooler_level",
        Some(&format!("{e:?}"))
      );
      None
    }
  }
}

///
/// Get the current core and memory clocks from `PhysicalGpu`
///
pub fn get_gpu_clocks_from_physical_gpu(gpu: &nvapi::PhysicalGpu) -> models::GpuClocks {
  match gpu.clock_frequencies(nvapi::ClockFrequencyType::Current) {
    Ok(frequencies) => gpu_clocks(&frequencies),
    Err(e) => {
      log_debug!(
        "clock_frequencies_failed",
        "get_gpu_clocks",
        Some(&format!("{e:?}"))
      );
      models::GpuClocks::default()
    }
  }
}

/// NVAPI lists only the clock domains the GPU has, in kHz.
fn gpu_clocks(
  frequencies: &BTreeMap<nvapi::ClockDomain, nvapi::Kilohertz>,
) -> models::GpuClocks {
  let mhz = |domain| {
    frequencies
      .get(&domain)
      .map(|&nvapi::Kilohertz(khz)| (f64::from(khz) / 1000.0).round() as u32)
  };
  models::GpuClocks::from_driver_mhz(
    mhz(nvapi::ClockDomain::Graphics),
    mhz(nvapi::ClockDomain::Memory),
  )
}

/// The PCI address of the GPU, in the form NVML looks a GPU up by. NVAPI does
/// not report a PCI domain or function; both are 0 for a GPU in a Windows PC.
pub(crate) fn get_pci_address_from_physical_gpu(
  gpu: &nvapi::PhysicalGpu,
) -> Option<String> {
  use nvapi::sys::nvid::Api;

  let bus = read_gpu_u32(gpu, Api::NvAPI_GPU_GetBusId)?;
  let device = read_gpu_u32(gpu, Api::NvAPI_GPU_GetBusSlotId)?;
  Some(format!("0000:{bus:02x}:{device:02x}.0"))
}

/// Call one of the bus queries, which the `nvapi` crate lists by id only.
fn read_gpu_u32(gpu: &nvapi::PhysicalGpu, query: nvapi::sys::nvid::Api) -> Option<u32> {
  #[expect(
    improper_ctypes_definitions,
    reason = "the handle is a one-pointer struct, passed as the `nvapi` crate passes it"
  )]
  type QueryFn = unsafe extern "C" fn(
    nvapi::sys::handles::NvPhysicalGpuHandle,
    *mut u32,
  ) -> nvapi::sys::status::NvAPI_Status;

  let entry = nvapi::sys::nvapi::nvapi_QueryInterface(query.id()).ok()?;
  let mut value = 0;
  // SAFETY: `nvapi.h` declares both bus queries with this signature, and the
  // handle comes from an enumeration of the same library.
  let status = unsafe {
    let read: QueryFn = std::mem::transmute(entry);
    read(*gpu.handle(), &mut value)
  };
  nvapi::sys::status_result(status).ok().map(|()| value)
}

///
/// Get GPU memory usage from `PhysicalGpu`
///
pub fn get_gpu_dedicated_memory_usage_from_physical_gpu(
  gpu: &nvapi::PhysicalGpu,
) -> Option<u32> {
  let memory = match gpu.memory_info() {
    Ok(usage) => usage,
    Err(e) => {
      log_error!("usages_failed", "get_gpu_memory", Some(e.to_string()));
      return None;
    }
  };

  compute_dedicated_memory_used_kb(
    memory.dedicated.0,
    memory.dedicated_available_current.0,
  )
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn gpu_clocks_convert_khz_and_keep_a_missing_domain_unavailable() {
    use nvapi::{ClockDomain, Kilohertz};

    let clocks = gpu_clocks(&BTreeMap::from([
      (ClockDomain::Graphics, Kilohertz(2_617_500)),
      (ClockDomain::Memory, Kilohertz(405_000)),
      (ClockDomain::Video, Kilohertz(1_200_000)),
    ]));
    assert_eq!(clocks.core_mhz, Some(2618));
    assert_eq!(clocks.memory_mhz, Some(405));

    let core_only = gpu_clocks(&BTreeMap::from([(
      ClockDomain::Graphics,
      Kilohertz(555_000),
    )]));
    assert_eq!(core_only.core_mhz, Some(555));
    assert_eq!(core_only.memory_mhz, None);
  }

  #[test]
  fn test_first_sensor_reading_returns_none_when_empty() {
    assert_eq!(first_sensor_reading::<i32>(&[], |v| *v), None);
    assert_eq!(first_sensor_reading(&[42, 55], |v| *v), Some(42));
  }

  #[test]
  fn test_compute_dedicated_memory_used_kb_returns_none_on_underflow() {
    assert_eq!(compute_dedicated_memory_used_kb(8192, 2048), Some(6144));
    assert_eq!(compute_dedicated_memory_used_kb(4096, 4096), Some(0));
    assert_eq!(compute_dedicated_memory_used_kb(4096, 8192), None);
  }

  #[test]
  fn test_rounded_kibibytes_display() {
    let kibibytes = RoundedKibibytes {
      kibibytes: Kibibytes(500),
      precision: 2,
    };
    assert_eq!(kibibytes.to_string(), "500 KB");

    let kibibytes = RoundedKibibytes {
      kibibytes: Kibibytes(2048),
      precision: 2,
    };
    assert_eq!(kibibytes.to_string(), "2.00 MB");

    let kibibytes = RoundedKibibytes {
      kibibytes: Kibibytes(2 * 1024 * 1024),
      precision: 2,
    };
    assert_eq!(kibibytes.to_string(), "2.00 GB");
  }
}
