//! GPU fan speed from NVML, as `docs/specs/sensors/gpu-nvidia-nvml.md`
//! specifies it. The Windows and Linux providers each bring their own calls.

/// Why one NVML fan query gave no speed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum FanReadError {
  /// The library or the GPU does not have this query.
  Unsupported,
  Failed,
}

/// The highest speed of a card's fans in percent, which can exceed 100. 0 is a
/// stopped fan. It is absent when one fan does not answer, because that fan
/// could be the fastest.
///
/// `unindexed` is the older query for the card's fan, for a driver or a GPU
/// without the fan count or the query by index.
pub(crate) fn highest_speed(
  count: Result<u32, FanReadError>,
  indexed: impl FnMut(u32) -> Result<u32, FanReadError>,
  unindexed: impl FnOnce() -> Result<u32, FanReadError>,
) -> Option<u32> {
  // NVML gives a percentage of the fan's rated maximum, which a card can exceed.
  const MAX_PLAUSIBLE_PERCENT: u32 = 200;
  let speeds = count.and_then(|count| (0..count).map(indexed).collect::<Result<_, _>>());
  let speeds: Vec<u32> = match speeds {
    Err(FanReadError::Unsupported) => vec![unindexed().ok()?],
    speeds => speeds.ok()?,
  };
  speeds
    .into_iter()
    .max()
    .filter(|&percent| percent <= MAX_PLAUSIBLE_PERCENT)
}

#[cfg(test)]
mod tests {
  use super::FanReadError::{Failed, Unsupported};
  use super::*;

  #[test]
  fn a_card_shows_its_fastest_fan_and_a_stopped_fan_reads_zero() {
    let unindexed = || panic!("the indexed query was available");
    let speeds = [30, 130];
    assert_eq!(
      highest_speed(Ok(2), |fan| Ok(speeds[fan as usize]), unindexed),
      Some(130)
    );
    assert_eq!(highest_speed(Ok(2), |_| Ok(0), unindexed), Some(0));
    assert_eq!(highest_speed(Ok(1), |_| Ok(200), unindexed), Some(200));
    assert_eq!(highest_speed(Ok(1), |_| Ok(201), unindexed), None);
    assert_eq!(highest_speed(Ok(0), |_| Ok(50), unindexed), None);
  }

  #[test]
  fn a_failed_read_is_unavailable_and_not_retried_without_an_index() {
    let unindexed = || panic!("the indexed query was available");
    let one_fails = |fan| if fan == 0 { Ok(40) } else { Err(Failed) };
    assert_eq!(highest_speed(Ok(2), one_fails, unindexed), None);
    assert_eq!(highest_speed(Err(Failed), |_| Ok(40), unindexed), None);
  }

  #[test]
  fn a_driver_without_the_count_or_the_index_reads_one_fan() {
    assert_eq!(
      highest_speed(Err(Unsupported), |_| Ok(1), || Ok(55)),
      Some(55)
    );
    assert_eq!(
      highest_speed(Ok(2), |_| Err(Unsupported), || Ok(0)),
      Some(0)
    );
    assert_eq!(
      highest_speed(Err(Unsupported), |_| Ok(1), || Err(Unsupported)),
      None
    );
  }
}
