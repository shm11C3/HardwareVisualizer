//! Cooling per-band power and fan daily rollup (#2543, slice 3).
//!
//! Folds one completed local day into the CPU package power and each fan's
//! speed per CPU-load band, so the before/after comparison around a Hardware
//! Change can say whether a change moved power or fan speed at the same load.
//! The co-variate rollup (#2068) already holds per-band power and fan
//! readings, but only beside an ambient source, so a machine without an
//! ambient sensor has none. This projection is source-independent.
//!
//! It runs inside the existing single-pass catch-up in
//! [`crate::cooling_rollup`], from the same two reads the daily and fan
//! rollups fold: the day's archive minutes and its fan readings.
//!
//! **Pair first, aggregate second.** A minute's band is its own CPU usage
//! reading. A minute without one is filed under no band and contributes
//! nothing. Power counts only minutes that carry both a band and a power
//! reading. A fan reading counts only beside the archive minute it was
//! stamped in, and a fan that reported several times in a minute contributes
//! that minute's mean, the same pairing the co-variate rollup uses.
//!
//! **Absent, never zero.** A band with no powered minute has no power row,
//! and a fan that never reported during a band's minutes has no row for that
//! band. Rows store a sample-minute count beside the mean, so the means of
//! several days combine into the mean over every minute in them, the same
//! weighting the per-band temperature uses.
//!
//! Native-only (ADR 0030): while SQLite is authoritative nothing is written.

use std::collections::BTreeMap;

use chrono::NaiveDate;

use crate::cooling_covariate_rollup::{fan_readings_by_minute, minute_key};
use crate::cooling_fan_rollup::FanArchiveMinuteSample;
use crate::cooling_rollup::{ArchiveMinuteSample, CpuLoadBand};

/// One `cooling_band_power_daily_summary` row: the mean CPU package power
/// over one band's powered minutes on one completed local day.
/// `power_minutes` is always at least 1.
#[derive(Debug, Clone, PartialEq)]
pub struct BandPowerDailySummary {
  pub date: NaiveDate,
  pub band: CpuLoadBand,
  /// Mean of the minutes' `cpu_power_avg`, in watts.
  pub power_avg: f32,
  pub power_minutes: u32,
}

/// One `cooling_band_fan_daily_summary` row: one fan's mean speed over the
/// minutes of one band it reported during, on one completed local day.
/// `rpm_minutes` is always at least 1.
#[derive(Debug, Clone, PartialEq)]
pub struct BandFanDailySummary {
  pub date: NaiveDate,
  pub band: CpuLoadBand,
  /// The fan's stable channel-derived identifier, as archived.
  pub fan_source: String,
  pub rpm_avg: f32,
  pub rpm_minutes: u32,
}

/// One completed day's rows of both shapes, ordered by band (then fan) so
/// the write order is deterministic.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct BandPowerFanDaySummary {
  pub power: Vec<BandPowerDailySummary>,
  pub fans: Vec<BandFanDailySummary>,
}

/// Fold one local day's archive minutes and fan readings into per-band power
/// and fan rows.
pub fn summarize_band_power_fan_day(
  date: NaiveDate,
  minutes: &[ArchiveMinuteSample],
  fans: &[FanArchiveMinuteSample],
) -> BandPowerFanDaySummary {
  let fan_readings = fan_readings_by_minute(fans);
  let mut power: BTreeMap<CpuLoadBand, Mean> = BTreeMap::new();
  let mut fan_speeds: BTreeMap<(CpuLoadBand, &str), Mean> = BTreeMap::new();

  for minute in minutes {
    let Some(cpu_usage_avg) = minute.cpu_usage_avg else {
      continue;
    };
    let band = CpuLoadBand::classify(cpu_usage_avg);
    if let Some(watts) = minute.cpu_power_avg {
      power.entry(band).or_default().push(f64::from(watts));
    }
    if let Some(readings) = fan_readings.get(&minute_key(minute.timestamp)) {
      for (fan_source, rpm) in readings {
        fan_speeds.entry((band, fan_source)).or_default().push(*rpm);
      }
    }
  }

  BandPowerFanDaySummary {
    power: power
      .into_iter()
      .map(|(band, mean)| BandPowerDailySummary {
        date,
        band,
        power_avg: mean.value(),
        power_minutes: mean.count,
      })
      .collect(),
    fans: fan_speeds
      .into_iter()
      .map(|((band, fan_source), mean)| BandFanDailySummary {
        date,
        band,
        fan_source: fan_source.to_owned(),
        rpm_avg: mean.value(),
        rpm_minutes: mean.count,
      })
      .collect(),
  }
}

/// A running mean over whole minutes.
#[derive(Default)]
struct Mean {
  sum: f64,
  count: u32,
}

impl Mean {
  fn push(&mut self, value: f64) {
    self.sum += value;
    self.count += 1;
  }

  /// Only read for a mean that saw a minute: a row exists only then.
  fn value(&self) -> f32 {
    (self.sum / f64::from(self.count)) as f32
  }
}

#[cfg(test)]
mod tests {
  use chrono::{DateTime, Duration, Utc};

  use super::*;

  fn day() -> NaiveDate {
    "2026-10-24".parse().unwrap()
  }

  /// The archive minute `index` minutes after 00:00 UTC on `day()`.
  fn at(index: i64) -> DateTime<Utc> {
    "2026-10-24T00:00:00Z".parse::<DateTime<Utc>>().unwrap() + Duration::minutes(index)
  }

  fn minute(index: i64, usage: Option<f32>, power: Option<f32>) -> ArchiveMinuteSample {
    ArchiveMinuteSample {
      timestamp: at(index),
      cpu_usage_avg: usage,
      cpu_temperature_avg: Some(50.0),
      cpu_temperature_max: Some(51.0),
      cpu_temperature_min: Some(49.0),
      cpu_power_avg: power,
      cpu_power_max: power.map(|watts| watts + 1.0),
      cpu_power_min: power.map(|watts| watts - 1.0),
    }
  }

  /// A fan reading `seconds` into archive minute `index`.
  fn fan(index: i64, seconds: i64, source: &str, rpm: u32) -> FanArchiveMinuteSample {
    FanArchiveMinuteSample {
      timestamp: at(index) + Duration::seconds(seconds),
      source: source.to_owned(),
      rpm,
    }
  }

  #[test]
  fn power_is_averaged_per_band_over_minutes_that_carry_both_readings() {
    let minutes = [
      minute(0, Some(5.0), Some(10.0)),
      minute(1, Some(5.0), Some(14.0)),
      // Powered but no usage reading: filed under no band.
      minute(2, None, Some(99.0)),
      // In the high band but without power: no power row for it.
      minute(3, Some(90.0), None),
      minute(4, Some(45.0), Some(40.0)),
    ];

    let summary = summarize_band_power_fan_day(day(), &minutes, &[]);

    assert_eq!(
      summary.power,
      vec![
        BandPowerDailySummary {
          date: day(),
          band: CpuLoadBand::Idle,
          power_avg: 12.0,
          power_minutes: 2,
        },
        BandPowerDailySummary {
          date: day(),
          band: CpuLoadBand::Mid,
          power_avg: 40.0,
          power_minutes: 1,
        },
      ]
    );
    assert!(summary.fans.is_empty());
  }

  #[test]
  fn a_fan_reading_counts_in_the_band_of_the_minute_it_was_stamped_in() {
    let minutes = [
      minute(0, Some(5.0), None),
      minute(1, Some(5.0), None),
      minute(2, Some(80.0), None),
      // No usage reading: its fan readings go nowhere.
      minute(3, None, None),
    ];
    let fans = [
      // Two readings inside one minute contribute their mean.
      fan(0, 10, "cpu_fan", 800),
      fan(0, 40, "cpu_fan", 1000),
      fan(1, 5, "cpu_fan", 1000),
      fan(2, 5, "cpu_fan", 1800),
      fan(2, 5, "case_fan", 700),
      fan(3, 5, "case_fan", 9999),
      // A reading with no archive minute beside it.
      fan(30, 5, "cpu_fan", 9999),
    ];

    let summary = summarize_band_power_fan_day(day(), &minutes, &fans);

    assert!(summary.power.is_empty());
    assert_eq!(
      summary.fans,
      vec![
        BandFanDailySummary {
          date: day(),
          band: CpuLoadBand::Idle,
          fan_source: "cpu_fan".to_owned(),
          rpm_avg: 950.0,
          rpm_minutes: 2,
        },
        BandFanDailySummary {
          date: day(),
          band: CpuLoadBand::High,
          fan_source: "case_fan".to_owned(),
          rpm_avg: 700.0,
          rpm_minutes: 1,
        },
        BandFanDailySummary {
          date: day(),
          band: CpuLoadBand::High,
          fan_source: "cpu_fan".to_owned(),
          rpm_avg: 1800.0,
          rpm_minutes: 1,
        },
      ]
    );
  }

  #[test]
  fn a_day_with_no_band_to_file_anything_under_has_no_rows() {
    let summary = summarize_band_power_fan_day(
      day(),
      &[minute(0, None, Some(20.0))],
      &[fan(0, 5, "cpu_fan", 900)],
    );

    assert_eq!(summary, BandPowerFanDaySummary::default());
  }
}
