use crate::models;
use crate::{log_debug, log_error, log_warn};
use nvapi;
use nvapi::{Kibibytes, UtilizationDomain};
use std::fmt;
use tokio::task::JoinError;
use tokio::task::spawn_blocking;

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

    let gpus = nvapi::PhysicalGpu::enumerate()?;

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

    let gpus = nvapi::PhysicalGpu::enumerate()?;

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
      // sensors, so the Vec can be empty — fall back to 0 instead of panicking.
      let value = thermal_settings
        .first()
        .map(|t| t.current_temperature.0)
        .unwrap_or(0);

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

    let gpus = match nvapi::PhysicalGpu::enumerate() {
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

///
/// Get GPU usage from `PhysicalGpu`
///
pub fn get_gpu_usage_from_physical_gpu(gpu: &nvapi::PhysicalGpu) -> f32 {
  let usage = match gpu.usages() {
    Ok(usage) => usage,
    Err(e) => {
      log_error!("usages_failed", "get_gpu_usage", Some(e.to_string()));
      return 0.0;
    }
  };

  if let Some(gpu_usage) = usage.get(&UtilizationDomain::Graphics) {
    let usage_f32 = gpu_usage.0 as f32;
    return usage_f32;
  }

  0.0
}

///
/// Get GPU temperature from `PhysicalGpu`
///
pub fn get_gpu_temperature_from_physical_gpu(gpu: &nvapi::PhysicalGpu) -> i32 {
  let thermal_settings = gpu.thermal_settings(None).map_err(|e| {
    log_warn!(
      "thermal_settings_failed",
      "get_gpu_temperature",
      Some(&format!("{e:?}"))
    );
    0
  });

  if let Ok(thermal_settings) = thermal_settings {
    // GPUs with no thermal sensor return an empty Vec; avoid indexing panic.
    return thermal_settings
      .first()
      .map(|t| t.current_temperature.0)
      .unwrap_or(0);
  }

  0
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
/// Get GPU memory usage from `PhysicalGpu`
///
pub fn get_gpu_dedicated_memory_usage_from_physical_gpu(gpu: &nvapi::PhysicalGpu) -> u32 {
  let memory = match gpu.memory_info() {
    Ok(usage) => usage,
    Err(e) => {
      log_error!("usages_failed", "get_gpu_memory", Some(e.to_string()));
      return 0;
    }
  };

  // NVAPI may transiently report `available > dedicated`; saturating_sub
  // avoids an unsigned underflow panic (debug) / wraparound (release).
  memory
    .dedicated
    .0
    .saturating_sub(memory.dedicated_available_current.0)
}

#[cfg(test)]
mod tests {
  use super::*;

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
