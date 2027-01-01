//! Reading the text of stored dates and instants.
//!
//! The writers store one spelling, but a database that 1.x converted can hold
//! every spelling its reader accepted. These are the same patterns, in the same
//! order.

use chrono::{DateTime, FixedOffset, NaiveDate, NaiveDateTime, Offset, TimeZone, Utc};

use super::NativeDatabaseError;
use crate::cooling_rollup::CpuLoadBand;

/// The patterns to try after RFC 3339. Order matters: the first pattern that
/// parses wins, and several of these overlap.
const DATETIME_FORMATS: &[&str] = &[
  "%F %T%.f",
  "%F %R",
  "%F %RZ",
  "%F %R%:z",
  "%F %T%.fZ",
  "%F %T%.f%:z",
  "%FT%R",
  "%FT%RZ",
  "%FT%R%:z",
  "%FT%T%.f",
  "%FT%T%.fZ",
  "%FT%T%.f%:z",
];

fn parse_datetime(value: &str) -> Option<DateTime<FixedOffset>> {
  if let Ok(datetime) = DateTime::parse_from_rfc3339(value) {
    return Some(datetime);
  }
  for format in DATETIME_FORMATS {
    if let Ok(datetime) = DateTime::parse_from_str(value, format) {
      return Some(datetime);
    }
    if let Ok(naive) = NaiveDateTime::parse_from_str(value, format) {
      return Some(Utc.fix().from_utc_datetime(&naive));
    }
  }
  None
}

/// The instant that `value` spells.
pub(super) fn datetime(
  table: &'static str,
  column: &'static str,
  value: &str,
) -> Result<DateTime<Utc>, NativeDatabaseError> {
  parse_datetime(value)
    .map(|datetime| Utc.from_utc_datetime(&datetime.naive_utc()))
    .ok_or_else(|| NativeDatabaseError::UndecodableStoredValue {
      table,
      column,
      kind: "an instant",
      value: value.to_owned(),
    })
}

/// The calendar day that `value` spells.
pub(super) fn date(
  table: &'static str,
  column: &'static str,
  value: &str,
) -> Result<NaiveDate, NativeDatabaseError> {
  NaiveDate::parse_from_str(value, "%F").map_err(|_| {
    NativeDatabaseError::UndecodableStoredValue {
      table,
      column,
      kind: "a calendar day",
      value: value.to_owned(),
    }
  })
}

/// The CPU-load band a stored `band` key names, refusing an unknown key.
pub(super) fn band(
  table: &'static str,
  value: &str,
) -> Result<CpuLoadBand, NativeDatabaseError> {
  CpuLoadBand::from_column_key(value).ok_or_else(|| {
    NativeDatabaseError::UndecodableStoredValue {
      table,
      column: "band",
      kind: "a CPU-load band",
      value: value.to_owned(),
    }
  })
}

/// A count column, which is only ever written from a `u32`.
pub(super) fn count(value: i64) -> u32 {
  value.max(0) as u32
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn reads_the_shapes_the_archives_carry_and_refuses_the_rest() {
    let at = |text: &str| datetime("T", "timestamp", text).unwrap();
    assert_eq!(
      at("2026-09-01T00:00:00+00:00"),
      "2026-09-01T00:00:00Z".parse::<DateTime<Utc>>().unwrap()
    );
    assert_eq!(at("2026-09-01T00:00:00Z"), at("2026-09-01 00:00:00"));
    assert_eq!(at("2026-09-01T09:00:00+09:00"), at("2026-09-01T00:00:00Z"));
    assert!(datetime("T", "timestamp", "not a timestamp").is_err());

    assert_eq!(
      date("T", "date", "2026-09-01").unwrap(),
      NaiveDate::from_ymd_opt(2026, 9, 1).unwrap()
    );
    // `%F` is lenient about zero padding, as the reader of 1.x was.
    assert_eq!(
      date("T", "date", "2026-9-1").unwrap(),
      NaiveDate::from_ymd_opt(2026, 9, 1).unwrap()
    );
    assert!(date("T", "date", "2026-09").is_err());
    assert!(date("T", "date", "not a day").is_err());
    assert_eq!(band("T", "mid").unwrap(), CpuLoadBand::Mid);
    assert!(band("T", "warm").is_err());
    assert_eq!(count(-3), 0);
  }

  #[test]
  fn reads_every_spelling_the_reader_of_1_x_accepted() {
    let midnight: DateTime<Utc> = "2026-09-01T00:00:00Z".parse().unwrap();
    for (text, after_midnight_us) in [
      ("2026-09-01T00:00:00+00:00", 0),
      ("2026-09-01T00:00:00Z", 0),
      ("2026-09-01 00:00:00", 0),
      ("2026-09-01 00:00", 0),
      ("2026-09-01T00:00", 0),
      ("2026-09-01T09:00:00+09:00", 0),
      ("2026-09-01T00:00:00.000500+00:00", 500),
      ("2026-09-01 00:00:00.123", 123_000),
    ] {
      assert_eq!(
        datetime("T", "timestamp", text).unwrap(),
        midnight + chrono::Duration::microseconds(after_midnight_us),
        "{text:?}"
      );
    }
    assert!(datetime("T", "timestamp", "").is_err());
  }
}
