//! What the bits of NVML's clock event reasons mean, for the Windows and Linux
//! NVML providers. The values are the `nvmlClocksEventReason*` and
//! `nvmlClocksThrottleReason*` constants of NVIDIA's `nvml.h` (13.5.79).

use crate::models::{GpuClockLimitReason, GpuClockLimits};

const HW_SLOWDOWN: u64 = 0x8;
const HW_THERMAL_SLOWDOWN: u64 = 0x40;

const REASONS: &[(u64, GpuClockLimitReason)] = &[
  // Software power cap.
  (0x4, GpuClockLimitReason::PowerLimit),
  // Software thermal slowdown, hardware thermal slowdown.
  (0x20 | HW_THERMAL_SLOWDOWN, GpuClockLimitReason::Thermal),
  // Hardware slowdown, external power brake.
  (HW_SLOWDOWN | 0x80, GpuClockLimitReason::HardwareSlowdown),
  // Board voltage limit, reliability limit.
  (0x200 | 0x400, GpuClockLimitReason::VoltageReliability),
  // Application clocks, display clock setting.
  (0x2 | 0x100, GpuClockLimitReason::ClockSetting),
  (0x10, GpuClockLimitReason::SyncBoost),
  (0x1, GpuClockLimitReason::Idle),
];

pub(crate) fn from_event_reasons(mut bits: u64) -> GpuClockLimits {
  // The driver also sets the general slowdown bit for a thermal slowdown.
  if bits & HW_THERMAL_SLOWDOWN != 0 {
    bits &= !HW_SLOWDOWN;
  }
  let mut reasons: Vec<_> = REASONS
    .iter()
    .filter(|(mask, _)| bits & mask != 0)
    .map(|&(_, reason)| reason)
    .collect();
  let known = REASONS.iter().fold(0, |known, (mask, _)| known | mask);
  if bits & !known != 0 {
    reasons.push(GpuClockLimitReason::Other);
  }
  GpuClockLimits::Reported(reasons)
}

#[cfg(test)]
mod tests {
  use super::*;
  use GpuClockLimitReason::*;

  #[test]
  fn each_documented_bit_has_its_product_reason() {
    for (bit, reason) in [
      (0x1, Idle),
      (0x2, ClockSetting),
      (0x4, PowerLimit),
      (0x8, HardwareSlowdown),
      (0x10, SyncBoost),
      (0x20, Thermal),
      (0x40, Thermal),
      (0x80, HardwareSlowdown),
      (0x100, ClockSetting),
      (0x200, VoltageReliability),
      (0x400, VoltageReliability),
    ] {
      assert_eq!(
        from_event_reasons(bit),
        GpuClockLimits::Reported(vec![reason]),
        "bit {bit:#x}"
      );
    }
  }

  #[test]
  fn no_bits_is_a_reading_without_a_limit() {
    assert_eq!(from_event_reasons(0), GpuClockLimits::Reported(vec![]));
  }

  #[test]
  fn simultaneous_reasons_are_listed_once_each() {
    assert_eq!(
      from_event_reasons(0x4 | 0x20 | 0x40 | 0x400),
      GpuClockLimits::Reported(vec![PowerLimit, Thermal, VoltageReliability])
    );
  }

  #[test]
  fn a_thermal_slowdown_is_not_also_a_general_slowdown() {
    assert_eq!(
      from_event_reasons(0x8 | 0x40),
      GpuClockLimits::Reported(vec![Thermal])
    );
    assert_eq!(
      from_event_reasons(0x8 | 0x40 | 0x80),
      GpuClockLimits::Reported(vec![Thermal, HardwareSlowdown])
    );
  }

  #[test]
  fn unknown_bits_are_kept_as_other() {
    assert_eq!(
      from_event_reasons(0x800 | (1 << 63)),
      GpuClockLimits::Reported(vec![Other])
    );
    assert_eq!(
      from_event_reasons(0x4 | 0x800),
      GpuClockLimits::Reported(vec![PowerLimit, Other])
    );
  }
}
