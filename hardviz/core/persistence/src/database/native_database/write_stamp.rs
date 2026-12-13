//! What a native archive writer stores for one write cycle's instant.
//!
//! Two things have to be right, and neither may be guessed:
//!
//! - The **stored bytes** are whatever sqlx would have written for the same
//!   `DateTime<Utc>`, because every timestamp comparison in these families is a
//!   byte-wise text comparison ([`sqlite_timestamp_text`]).
//! - The **derived key** is whatever finalization's SQLite expression
//!   (`CAST(strftime('%s', t) AS INTEGER) * 1000 + CAST(substr(strftime('%f', t), 4, 3) AS INTEGER)`)
//!   computes for those bytes.
//!
//! Away from a half-millisecond tie (`.xxx500`) and the final half-millisecond
//! of a second (`.999500`..`.999999`, where SQLite's `strftime('%s')` and
//! `strftime('%f')` can disagree), the answer is unambiguously
//! `timestamp.timestamp() * 1_000 + ((nanos + 500_000) / 1_000_000)` in pure
//! Rust, avoiding any SQLite or Tokio runtime spin-up on the hot archive write
//! path (DP-04). On the rare tie/rollover boundary (<0.1% of timestamps), we
//! consult a single lazily-cached [`super::epoch::EpochMilliseconds`] oracle
//! so binary64 tie-breaking stays bit-exact with finalization across SQLite
//! versions without per-tick thread or runtime churn.

use std::sync::{Mutex, OnceLock};

use chrono::{DateTime, Utc};

use super::NativeDatabaseError;
use super::epoch::EpochMilliseconds;
use super::process_stats::sqlite_timestamp_text;

/// Half-open band around `.xxx500` (in sub-millisecond nanoseconds) where
/// SQLite's binary64 `strftime('%f')` tie-breaking depends on `vxprintf`
/// precision.
const TIE_BAND_LOW_NS: u32 = 499_000;
const TIE_BAND_HIGH_NS: u32 = 501_000;
/// Threshold (in nanoseconds) above which rounding to the nearest millisecond
/// can carry into the next second (causing `strftime('%s')` and `strftime('%f')`
/// to diverge on second `59`).
const ROLLOVER_THRESHOLD_NS: u32 = 999_499_000;

static BOUNDARY_ORACLE: OnceLock<Mutex<Option<EpochMilliseconds>>> = OnceLock::new();

/// Pure-Rust epoch-millisecond computation for timestamps that are guaranteed
/// free of half-millisecond ties and second-rollover ambiguity.
///
/// Returns `None` on the narrow tie/rollover band so the caller delegates to
/// the exact SQLite oracle.
fn pure_rust_epoch_milliseconds(timestamp: &DateTime<Utc>) -> Option<i64> {
  let nanos = timestamp.timestamp_subsec_nanos();
  if nanos >= ROLLOVER_THRESHOLD_NS {
    return None;
  }
  let sub_ms_nanos = nanos % 1_000_000;
  if (TIE_BAND_LOW_NS..=TIE_BAND_HIGH_NS).contains(&sub_ms_nanos) {
    return None;
  }
  let rounded_ms = i64::from((nanos + 500_000) / 1_000_000);
  timestamp
    .timestamp()
    .checked_mul(1_000)?
    .checked_add(rounded_ms)
}

fn oracle_epoch_milliseconds(text: &str) -> Result<i64, NativeDatabaseError> {
  let mutex = BOUNDARY_ORACLE.get_or_init(|| Mutex::new(None));
  let mut guard = mutex
    .lock()
    .unwrap_or_else(|poisoned| poisoned.into_inner());
  if guard.is_none() {
    *guard = Some(EpochMilliseconds::open()?);
  }
  let oracle = guard.as_mut().expect("oracle initialized above");
  oracle
    .convert(std::slice::from_ref(&Some(text.to_owned())))?
    .into_iter()
    .next()
    .flatten()
    .ok_or_else(|| NativeDatabaseError::UnstampableWrite {
      timestamp: text.to_owned(),
    })
}

/// One write cycle's timestamp as the stored text and the derived epoch key
/// finalization would have computed from it.
pub(super) fn stamp_for_write(
  timestamp: &DateTime<Utc>,
) -> Result<(String, i64), NativeDatabaseError> {
  let text = sqlite_timestamp_text(timestamp);
  let epoch_milliseconds = match pure_rust_epoch_milliseconds(timestamp) {
    Some(ms) => ms,
    None => oracle_epoch_milliseconds(&text)?,
  };
  Ok((text, epoch_milliseconds))
}

/// Compute the write stamp without spawning a blocking SQLite oracle on the
/// common path; only the rare tie/rollover boundary uses `spawn_blocking`
/// against the cached oracle.
pub(super) async fn write_stamp(
  timestamp: DateTime<Utc>,
) -> Result<(String, i64), NativeDatabaseError> {
  if let Some(epoch_milliseconds) = pure_rust_epoch_milliseconds(&timestamp) {
    return Ok((sqlite_timestamp_text(&timestamp), epoch_milliseconds));
  }
  tokio::task::spawn_blocking(move || stamp_for_write(&timestamp))
    .await
    .map_err(|error| NativeDatabaseError::Worker {
      message: error.to_string(),
    })?
}

#[cfg(test)]
mod tests {
  use super::*;

  #[tokio::test]
  async fn rounds_a_half_millisecond_stamp_the_way_sqlite_does() {
    // `timestamp_millis()` truncates both of these to ...000; SQLite rounds
    // the second one up. The key must follow SQLite.
    let below: DateTime<Utc> = "2026-09-01T00:00:00.000499Z".parse().unwrap();
    let tie: DateTime<Utc> = "2026-09-01T00:00:00.000500Z".parse().unwrap();
    assert_eq!(below.timestamp_millis(), tie.timestamp_millis());

    let below = write_stamp(below).await.unwrap();
    let tie = write_stamp(tie).await.unwrap();

    assert_eq!(below.0, "2026-09-01T00:00:00.000499+00:00");
    assert_eq!(tie.0, "2026-09-01T00:00:00.000500+00:00");
    assert_eq!(below.1, 1_788_220_800_000);
    assert_eq!(tie.1, 1_788_220_800_001);
  }

  /// Includes the pre-epoch instant where a hand-written formula disagrees
  /// with SQLite. The hand-written rounding gives `0`; the bundled SQLite
  /// 3.54.1 answers `strftime('%s') = -1` and `strftime('%f') = 59.999`, so
  /// the key is `-1`. SQLite 3.46.0 answered `%s = 0` here (key `999`), which
  /// is why this row pins the bundled engine's answer rather than a formula.
  #[test]
  fn the_key_is_the_sqlite_adapters_answer_for_the_text_being_stored() {
    for (seconds, nanoseconds, expected_text, expected_key) in [
      (0_i64, 0_u32, "1970-01-01T00:00:00+00:00", 0_i64),
      (-1, 999_500_000, "1969-12-31T23:59:59.999500+00:00", -1),
      (
        1_788_220_800,
        499_999,
        "2026-09-01T00:00:00.000499999+00:00",
        1_788_220_800_000,
      ),
    ] {
      let instant = DateTime::from_timestamp(seconds, nanoseconds).unwrap();
      assert_eq!(
        stamp_for_write(&instant).unwrap(),
        (expected_text.to_owned(), expected_key),
      );
    }
  }

  #[tokio::test]
  async fn keeps_a_pre_epoch_stamp_negative() {
    let (text, epoch_milliseconds) =
      write_stamp("1969-12-31T23:59:59.500Z".parse().unwrap())
        .await
        .unwrap();
    assert_eq!(text, "1969-12-31T23:59:59.500+00:00");
    assert_eq!(epoch_milliseconds, -500);
  }

  #[test]
  fn matches_sqlite_oracle_across_rounding_and_epoch_boundaries() {
    use super::super::epoch::EpochMilliseconds;

    let mut samples: Vec<DateTime<Utc>> = Vec::new();
    for base_sec in [-86_401_i64, -60, -1, 0, 1, 59, 1_788_220_800, 1_788_220_859] {
      for nanos in [
        0_u32,
        1,
        499_999,
        500_000,
        500_001,
        1_500_000,
        2_500_000,
        125_000_000,
        500_000_000,
        999_499_999,
        999_500_000,
        999_999_999,
      ] {
        samples.push(DateTime::from_timestamp(base_sec, nanos).unwrap());
      }
    }
    // Sweep every second-of-minute (0..60) at half-ms boundaries.
    for sec in 0_i64..60 {
      for nanos in [499_000_u32, 500_000, 1_500_000, 999_499_000, 999_500_000] {
        samples.push(DateTime::from_timestamp(1_788_220_800 + sec, nanos).unwrap());
      }
    }

    let texts: Vec<Option<String>> = samples
      .iter()
      .map(|ts| Some(sqlite_timestamp_text(ts)))
      .collect();
    let mut oracle = EpochMilliseconds::open().unwrap();
    let expected = oracle.convert(&texts).unwrap();

    for (ts, oracle_ms) in samples.iter().zip(expected) {
      let (text, rust_ms) = stamp_for_write(ts).unwrap();
      assert_eq!(
        Some(rust_ms),
        oracle_ms,
        "mismatch for {ts} ({text}): rust={rust_ms}, sqlite={oracle_ms:?}"
      );
    }
  }
}
