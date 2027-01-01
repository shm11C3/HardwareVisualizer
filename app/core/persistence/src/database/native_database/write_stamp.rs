//! What an archive writer stores for one write cycle's instant: the text and the
//! key that range queries compare.

use chrono::{DateTime, Utc};

use super::process_stats::timestamp_text;

/// The stored text of `timestamp` and its epoch milliseconds.
///
/// The key is rounded to the nearest millisecond, but never into the next
/// second. 1.x computed it from the text with SQLite's `strftime`, which does
/// the same, so the rows of both follow one rule.
pub(super) fn write_stamp(timestamp: &DateTime<Utc>) -> (String, i64) {
  let nanos = timestamp.timestamp_subsec_nanos();
  let milliseconds = i64::from(((nanos + 500_000) / 1_000_000).min(999));
  (
    timestamp_text(timestamp),
    timestamp.timestamp() * 1_000 + milliseconds,
  )
}

#[cfg(test)]
mod tests {
  use super::*;

  /// SQLite 3.54.1 gives the same keys for these texts.
  #[test]
  fn the_key_is_the_nearest_millisecond_within_the_second() {
    for (seconds, nanoseconds, expected_text, expected_key) in [
      (0_i64, 0_u32, "1970-01-01T00:00:00+00:00", 0_i64),
      (
        1_788_220_800,
        499_999,
        "2026-09-01T00:00:00.000499999+00:00",
        1_788_220_800_000,
      ),
      (
        1_788_220_800,
        500_000,
        "2026-09-01T00:00:00.000500+00:00",
        1_788_220_800_001,
      ),
      (
        1_788_220_800,
        999_999_999,
        "2026-09-01T00:00:00.999999999+00:00",
        1_788_220_800_999,
      ),
      (-1, 500_000_000, "1969-12-31T23:59:59.500+00:00", -500),
      (-1, 999_500_000, "1969-12-31T23:59:59.999500+00:00", -1),
    ] {
      let instant = DateTime::from_timestamp(seconds, nanoseconds).unwrap();
      assert_eq!(
        write_stamp(&instant),
        (expected_text.to_owned(), expected_key)
      );
    }
  }
}
