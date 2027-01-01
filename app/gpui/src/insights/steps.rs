//! How far one action takes the period of the history charts, and how fast a held
//! button goes on.
//!
//! 1.x moved by one point of the chart with a press of an arrow, and by one more every
//! 100 ms while it was held. A point was 2.1% of a day, and between 0.14% and 10% of
//! the other periods. It had no way to zoom and did not use the wheel.

use std::time::Duration;

/// The share of the period that one press of "Older" or "Newer" passes.
pub const MOVE: f64 = 0.02;
/// The share that one notch of a mouse wheel passes.
pub const NOTCH_MOVE: f64 = 0.02;
/// How far the chart follows two fingers on a touchpad. At 1 it stays under them.
pub const TOUCHPAD_MOVE: f64 = 1.;
/// How much shorter the period becomes with one press of "+". "−" undoes it.
pub const ZOOM: f64 = 0.05;
/// The same for one notch of a mouse wheel.
pub const NOTCH_ZOOM: f64 = 0.05;
/// The same for 60 pixels on a touchpad, which reports many small ways.
pub const TOUCHPAD_ZOOM: f64 = 0.21;
/// A period shorter than this changes by as much time as one of this length. A share of
/// ten minutes would hardly be seen. A touchpad has no such limit.
pub const SHORT: Duration = Duration::from_secs(30 * 60);
/// A button that is held this long goes on until it is released.
pub const HOLD: Duration = Duration::from_millis(300);
/// The pause between two steps of a held button.
pub const PAUSE: Duration = Duration::from_millis(100);

/// How many times as long the period becomes when it gets shorter by `zoom`, `times`
/// times. Negative times make it longer.
pub fn factor(zoom: f64, times: f64) -> f64 {
  (1. - zoom).powf(times)
}

/// The share of a period of this length that takes as much time as `share` does of one
/// that is not [`SHORT`].
pub fn share_of(share: f64, length_ms: i64) -> f64 {
  share * (SHORT.as_millis() as f64 / length_ms as f64).max(1.)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_short_period_changes_by_as_much_time_as_half_an_hour() {
    let minutes = |length: i64| share_of(0.1, length * 60_000) * length as f64;
    for (length, expected) in [(10, 3.), (20, 3.), (30, 3.), (60, 6.)] {
      assert!((minutes(length) - expected).abs() < 1e-9, "{length}");
    }
  }

  #[test]
  fn zooming_out_undoes_zooming_in() {
    assert!((factor(0.05, 1.) - 0.95).abs() < 1e-9);
    assert!((factor(0.05, 2.) * factor(0.05, -2.) - 1.).abs() < 1e-9);
  }
}
