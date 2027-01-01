//! GPU power from NVML's `nvmlDeviceGetPowerUsage`, as
//! `docs/specs/sensors/gpu-nvidia-nvml.md` specifies it.

use crate::models::GpuPower;

/// No GPU draws this much, so a higher value is not a reading.
const MAX_PLAUSIBLE_MILLIWATTS: u32 = 2_000_000;

pub(crate) fn from_milliwatts(milliwatts: u32) -> GpuPower {
  if milliwatts > MAX_PLAUSIBLE_MILLIWATTS {
    return GpuPower::Unknown;
  }
  GpuPower::Watts((f64::from(milliwatts) / 1000.0) as f32)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn converts_to_watts_and_drops_an_implausible_value() {
    assert_eq!(from_milliwatts(0), GpuPower::Watts(0.0));
    assert_eq!(from_milliwatts(45_120), GpuPower::Watts(45.12));
    assert_eq!(from_milliwatts(2_000_000), GpuPower::Watts(2000.0));
    assert_eq!(from_milliwatts(2_000_001), GpuPower::Unknown);
    assert_eq!(from_milliwatts(u32::MAX), GpuPower::Unknown);
  }
}
