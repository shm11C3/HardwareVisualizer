//! The one CPU clock the live metrics carry, shared by the clock source of
//! each platform.

/// The fastest of the per-core clocks, rounded to whole MHz.
///
/// The average is not used: idle cores report a stand-in value on Linux, and
/// on a CPU with different kinds of cores it is a clock no core may have. A
/// core whose source answers 0 has no reading, so it never becomes a clock.
pub(super) fn fastest_core_mhz(cores: impl IntoIterator<Item = f64>) -> Option<u32> {
  cores
    .into_iter()
    .filter(|mhz| mhz.is_finite())
    .map(|mhz| mhz.round() as u32)
    .filter(|&mhz| mhz > 0)
    .max()
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn the_fastest_core_is_reported_in_whole_mhz() {
    assert_eq!(fastest_core_mhz([3_600.0, 4_859.6, 800.0]), Some(4_860));
  }

  #[test]
  fn a_core_without_a_reading_is_left_out() {
    assert_eq!(
      fastest_core_mhz([0.0, f64::NAN, f64::INFINITY, 1_400.0]),
      Some(1_400)
    );
    assert_eq!(fastest_core_mhz([0.0, -1.0, 0.2]), None);
    assert_eq!(fastest_core_mhz([]), None);
  }
}
