use std::{
  sync::atomic::{AtomicBool, AtomicU32, Ordering},
  sync::{Mutex, OnceLock},
  time::Duration,
};

use crate::{
  log_debug, log_warn, models::PowerDraw, providers::io_kit::io_report::GpuUsageIOReport,
  utils::sync::lock_unpoisoned,
};

/// Store the `f32` as raw bits so it can be kept inside an `AtomicU32`.
static GPU_USAGE_BITS: OnceLock<AtomicU32> = OnceLock::new();
static POWER_DRAW: OnceLock<Mutex<PowerDraw>> = OnceLock::new();
static CPU_FASTEST_CORE_CLOCK_MHZ: Mutex<Option<u32>> = Mutex::new(None);

/// Indicates whether the sampler thread has been started.
static GPU_SAMPLER_STARTED: AtomicBool = AtomicBool::new(false);

fn store_gpu_usage(cache: &AtomicU32, usage: Option<f32>) {
  let bits = usage.unwrap_or(f32::NAN).to_bits();
  cache.store(bits, Ordering::Relaxed);
}

fn load_gpu_usage(cache: &AtomicU32) -> Option<f32> {
  let v = f32::from_bits(cache.load(Ordering::Relaxed));
  if v.is_nan() { None } else { Some(v) }
}

pub fn init_gpu_usage_sampler_thread() -> Result<(), String> {
  // Initialize the atomic value (`NaN` means "not sampled yet").
  let _ = GPU_USAGE_BITS.get_or_init(|| AtomicU32::new(f32::NAN.to_bits()));
  let _ = POWER_DRAW.get_or_init(|| Mutex::new(PowerDraw::default()));

  // Concurrent callers treat an already-started sampler as a no-op.
  if GPU_SAMPLER_STARTED
    .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
    .is_err()
  {
    return Ok(());
  }

  let spawn_result = std::thread::Builder::new()
    .name("gpu-usage-sampler".to_string())
    .spawn(|| {
      // Dedicated thread: keep `GpuUsageIOReport` confined here. Keep
      // `GPU_SAMPLER_STARTED` latched so an unsupported machine does not
      // respawn this thread every second.
      let mut sampler = match GpuUsageIOReport::new() {
        Ok(x) => x,
        Err(e) => {
          log_warn!(
            "failed to initialize macOS GPU IOReport sampler",
            "macos::gpu::init_gpu_usage_sampler_thread",
            Some(e.to_string())
          );
          return;
        }
      };

      loop {
        std::thread::sleep(Duration::from_millis(1000));

        let sample = match sampler.sample() {
          Ok(sample) => sample,
          Err(e) => {
            log_debug!(
              "gpu_ioreport_sample_failed",
              "macos::gpu::init_gpu_usage_sampler_thread",
              Some(e.to_string())
            );
            Default::default()
          }
        };
        // Missing or failed ticks must clear cached usage to None instead of
        // freezing the last percentage (DP-02).
        if let Some(cache) = GPU_USAGE_BITS.get() {
          store_gpu_usage(cache, sample.gpu_usage);
        }
        // Power is a per-tick reading: missing or invalid intervals must
        // publish None rather than repeating a stale wattage. The frontend
        // latches capability separately so these gaps do not reflow the UI.
        if let Some(power) = POWER_DRAW.get() {
          *lock_unpoisoned(power) = sample.power;
        }
        *lock_unpoisoned(&CPU_FASTEST_CORE_CLOCK_MHZ) = sample.cpu_fastest_core_clock_mhz;
      }
    });

  if let Err(e) = spawn_result {
    GPU_SAMPLER_STARTED.store(false, Ordering::Release);
    log_warn!(
      "failed to spawn gpu-usage-sampler thread",
      "macos::gpu::init_gpu_usage_sampler_thread",
      Some(e.to_string())
    );
    return Err(format!("failed to spawn gpu-usage-sampler thread: {e}"));
  }

  Ok(())
}

pub fn read_power_draw_cached() -> PowerDraw {
  POWER_DRAW
    .get()
    .map(|power| *lock_unpoisoned(power))
    .unwrap_or_default()
}

/// The clock of the fastest CPU core from the sampler's last tick. The sampler
/// reads it with the GPU because both come from one IOReport subscription.
pub fn read_cpu_fastest_core_clock_mhz_cached() -> Option<u32> {
  *lock_unpoisoned(&CPU_FASTEST_CORE_CLOCK_MHZ)
}

pub fn read_gpu_usage_cached() -> Option<f32> {
  load_gpu_usage(GPU_USAGE_BITS.get()?)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn store_and_load_gpu_usage_clears_previous_value_on_none() {
    let cache = AtomicU32::new(f32::NAN.to_bits());
    assert_eq!(load_gpu_usage(&cache), None);

    store_gpu_usage(&cache, Some(0.42));
    assert_eq!(load_gpu_usage(&cache), Some(0.42));

    store_gpu_usage(&cache, None);
    assert_eq!(load_gpu_usage(&cache), None);

    store_gpu_usage(&cache, Some(f32::NAN));
    assert_eq!(load_gpu_usage(&cache), None);
  }
}
