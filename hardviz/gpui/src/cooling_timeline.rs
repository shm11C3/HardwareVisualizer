//! What was recorded about the temperature of the CPU, on one grid of times.

use chrono::{DateTime, Days, Local, NaiveDate, NaiveDateTime, NaiveTime};
use hardviz_persistence::cooling_rollup::DailyCoolingSummary;
use serde::{Deserialize, Serialize};

use crate::history::{Band, Period};

const MINUTES_PER_DAY: f32 = 1_440.;

/// Saved under the names 1.x uses, which are the labels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(into = "String", try_from = "String")]
pub struct CoolingPeriod(Period);

impl CoolingPeriod {
  pub const ALL: [Self; 5] = [
    Self(Period::Day),
    Self(Period::Week),
    Self(Period::Month),
    Self(Period::Quarter),
    Self(Period::Year),
  ];

  pub fn period(self) -> Period {
    self.0
  }

  /// How many daily summaries to show, or `None` where the archive of minutes is
  /// read. It reaches 30 days back unless the user keeps it longer.
  pub fn days(self) -> Option<u32> {
    match self.0 {
      Period::Quarter => Some(90),
      Period::Year => Some(365),
      _ => None,
    }
  }
}

/// Whether cooling became worse shows over months, not over hours.
impl Default for CoolingPeriod {
  fn default() -> Self {
    Self(Period::Quarter)
  }
}

impl From<CoolingPeriod> for String {
  fn from(period: CoolingPeriod) -> Self {
    period.0.label().to_owned()
  }
}

impl TryFrom<String> for CoolingPeriod {
  type Error = String;

  fn try_from(label: String) -> Result<Self, Self::Error> {
    Self::ALL
      .into_iter()
      .find(|period| period.0.label() == label)
      .ok_or_else(|| format!("no cooling period is called {label:?}"))
  }
}

/// Every list has one entry for each of `times`, which is `None` where nothing
/// was recorded.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Timeline {
  /// When each column starts, in local time.
  pub times: Vec<NaiveDateTime>,
  pub temperature: Band,
  /// Only daily summaries have what follows.
  pub idle: Vec<Option<f32>>,
  /// Percentage of the day.
  pub coverage: Vec<Option<f32>>,
}

pub fn has_value(values: &[Option<f32>]) -> bool {
  values.iter().any(Option::is_some)
}

impl Timeline {
  pub fn is_empty(&self) -> bool {
    !has_value(&self.coverage) && self.temperature.is_empty()
  }

  pub fn is_daily(&self) -> bool {
    !self.coverage.is_empty()
  }

  pub fn has_reading(&self, index: usize) -> bool {
    let is_present =
      |values: &[Option<f32>]| values.get(index).is_some_and(Option::is_some);
    is_present(&self.coverage) || is_present(&self.temperature.average)
  }

  /// The first column of a day.
  pub fn position(&self, date: NaiveDate) -> Option<usize> {
    self.times.iter().position(|time| time.date() == date)
  }

  /// The days up to and with `last`, also those without a summary.
  pub fn daily(summaries: &[DailyCoolingSummary], count: u32, last: NaiveDate) -> Self {
    let dates: Vec<_> = (0..u64::from(count))
      .rev()
      .filter_map(|back| last.checked_sub_days(Days::new(back)))
      .collect();
    let days: Vec<_> = dates
      .iter()
      .map(|date| summaries.iter().find(|day| day.date == *date))
      .collect();
    let read = |value: fn(&DailyCoolingSummary) -> Option<f32>| {
      days.iter().map(|day| value((*day)?)).collect::<Vec<_>>()
    };
    Self {
      times: dates
        .iter()
        .map(|date| date.and_time(NaiveTime::MIN))
        .collect(),
      temperature: Band {
        average: read(average_temperature),
        range: days.iter().map(|day| temperature_range((*day)?)).collect(),
        ..Band::default()
      },
      idle: read(|day| day.idle.avg),
      coverage: read(|day| {
        Some((day.coverage_minutes as f32 / MINUTES_PER_DAY * 100.).min(100.))
      }),
    }
  }
}

/// Weighted by the minutes of each load band.
fn average_temperature(day: &DailyCoolingSummary) -> Option<f32> {
  let mut total = 0.;
  let mut minutes = 0.;
  for band in [&day.idle, &day.low, &day.mid, &day.high] {
    if let Some(average) = band.avg {
      total += average * band.sample_minutes as f32;
      minutes += band.sample_minutes as f32;
    }
  }
  (minutes > 0.).then_some(total / minutes)
}

fn temperature_range(day: &DailyCoolingSummary) -> Option<(f32, f32)> {
  let bands = [&day.idle, &day.low, &day.mid, &day.high];
  let minimum = bands.iter().filter_map(|band| band.min).reduce(f32::min);
  let maximum = bands.iter().filter_map(|band| band.max).reduce(f32::max);
  minimum.zip(maximum)
}

/// The local start of a bucket of the archive.
pub fn local_time(milliseconds: i64) -> NaiveDateTime {
  DateTime::from_timestamp_millis(milliseconds)
    .unwrap_or_default()
    .with_timezone(&Local)
    .naive_local()
}

#[cfg(test)]
mod tests {
  use hardviz_persistence::cooling_rollup::{BandSummary, PowerSummary};

  use super::*;

  fn band(average: f32, minutes: u32) -> BandSummary {
    BandSummary {
      avg: Some(average),
      max: Some(average + 5.),
      min: Some(average - 5.),
      sample_minutes: minutes,
    }
  }

  #[test]
  fn a_day_without_a_summary_is_a_gap_in_every_row() {
    let date = |text: &str| text.parse::<NaiveDate>().unwrap();
    let day = |date| DailyCoolingSummary {
      date,
      coverage_minutes: 720,
      idle: band(40., 300),
      low: BandSummary::default(),
      mid: BandSummary::default(),
      high: band(80., 100),
      power: PowerSummary::default(),
    };
    let days = [day(date("2026-12-27")), day(date("2026-12-29"))];
    let timeline = Timeline::daily(&days, 3, date("2026-12-29"));

    assert_eq!(timeline.temperature.average, [Some(50.), None, Some(50.)]);
    let range = Some((35., 85.));
    assert_eq!(timeline.temperature.range, [range, None, range]);
    assert_eq!(timeline.idle, [Some(40.), None, Some(40.)]);
    assert_eq!(timeline.coverage, [Some(50.), None, Some(50.)]);
    assert_eq!(timeline.position(date("2026-12-28")), Some(1));
    assert_eq!(timeline.position(date("2026-12-30")), None);
    assert!(!timeline.is_empty());
    let empty = Timeline::daily(&[], 3, date("2026-12-29"));
    assert!(empty.is_empty() && empty.is_daily());
  }

  #[test]
  fn the_period_of_1_x_is_used() {
    let read = |text: &str| serde_json::from_str::<CoolingPeriod>(text);
    assert_eq!(read("\"24h\"").unwrap().period(), Period::Day);
    assert_eq!(read("\"1y\"").unwrap().days(), Some(365));
    assert!(read("\"1h\"").is_err());
    let saved = serde_json::to_string(&CoolingPeriod::default()).unwrap();
    assert_eq!(saved, "\"90d\"");
  }
}
