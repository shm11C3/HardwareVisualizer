//! What was recorded about the temperature of the CPU and about what moves it,
//! on one grid of times.

use chrono::{DateTime, Days, Local, NaiveDate, NaiveDateTime, NaiveTime, TimeDelta};
use hardviz_persistence::{
  cooling_fan_trend::FanTrendSeries, cooling_rollup::DailyCoolingSummary,
};
use serde::{Deserialize, Serialize};

use crate::insights::history::{Band, Period};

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
    period.0.key().to_owned()
  }
}

impl TryFrom<String> for CoolingPeriod {
  type Error = String;

  fn try_from(label: String) -> Result<Self, Self::Error> {
    Self::ALL
      .into_iter()
      .find(|period| period.0.key() == label)
      .ok_or_else(|| format!("no cooling period is called {label:?}"))
  }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Fan {
  pub name: String,
  pub rpm: Vec<Option<f32>>,
}

/// Every list has one entry for each of `times`, which is `None` where nothing
/// was recorded.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Timeline {
  /// When each column starts, in local time.
  pub times: Vec<NaiveDateTime>,
  /// How long a column is. The local times do not tell where the clock is changed.
  pub width: TimeDelta,
  pub temperature: Band,
  pub load: Load,
  /// Watts.
  pub power: Band,
  pub fans: Vec<Fan>,
  pub room: Vec<Option<f32>>,
  /// The mean difference of the minutes that have both temperatures. It is not
  /// the difference of the two averages.
  pub above_room: Vec<Option<f32>>,
  /// Only daily summaries have what follows.
  pub idle: Vec<Option<f32>>,
  /// Percentage of the day.
  pub coverage: Vec<Option<f32>>,
}

/// The daily summaries keep how long the CPU was how busy, but no average.
#[derive(Debug, Clone, PartialEq)]
pub enum Load {
  /// Percent.
  Usage(Vec<Option<f32>>),
  /// Percentage of the minutes with a CPU temperature that were idle, low, mid
  /// and high. The summaries count no other minutes by load.
  Shares(Vec<Option<[f32; 4]>>),
}

impl Default for Load {
  fn default() -> Self {
    Self::Usage(Vec::new())
  }
}

impl Load {
  fn is_empty(&self) -> bool {
    match self {
      Self::Usage(values) => !has_value(values),
      Self::Shares(values) => values.iter().all(Option::is_none),
    }
  }
}

pub fn has_value(values: &[Option<f32>]) -> bool {
  values.iter().any(Option::is_some)
}

impl Timeline {
  /// Nothing recorded at all, so nothing can be said about the sensors either.
  pub fn is_empty(&self) -> bool {
    !has_value(&self.coverage)
      && self.temperature.is_empty()
      && self.load.is_empty()
      && self.power.is_empty()
      && !self.fans.iter().any(|fan| has_value(&fan.rpm))
      && !has_value(&self.room)
  }

  pub fn is_daily(&self) -> bool {
    !self.coverage.is_empty()
  }

  pub fn has_reading(&self, index: usize) -> bool {
    let is_present =
      |values: &[Option<f32>]| values.get(index).is_some_and(Option::is_some);
    let has_load = match &self.load {
      Load::Usage(values) => is_present(values),
      Load::Shares(values) => values.get(index).is_some_and(Option::is_some),
    };
    has_load
      || is_present(&self.coverage)
      || is_present(&self.temperature.average)
      || is_present(&self.power.average)
      || is_present(&self.room)
      || self.fans.iter().any(|fan| is_present(&fan.rpm))
  }

  /// The column that a time falls into, or the first one of the day where the
  /// time is not known or a column is a day.
  pub fn position(&self, date: NaiveDate, time: Option<NaiveTime>) -> Option<usize> {
    let Some(time) = time.filter(|_| !self.is_daily()) else {
      return self.times.iter().position(|column| column.date() == date);
    };
    let moment = date.and_time(time);
    let index = self.times.iter().rposition(|column| *column <= moment)?;
    let is_last = index + 1 == self.times.len();
    let start = self.times[index];
    if is_last && moment - start >= self.width {
      return None;
    }
    // Two columns start at the same time where the clock was put back.
    self.times.iter().position(|column| *column == start)
  }

  /// The days up to and with `last`, also those without a summary.
  pub fn daily(
    summaries: &[DailyCoolingSummary],
    fans: &[FanTrendSeries],
    count: u32,
    last: NaiveDate,
  ) -> Self {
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
      width: TimeDelta::days(1),
      temperature: Band {
        average: read(average_temperature),
        range: days.iter().map(|day| temperature_range((*day)?)).collect(),
        ..Band::default()
      },
      load: Load::Shares(days.iter().map(|day| load_shares((*day)?)).collect()),
      power: Band {
        average: read(|day| day.power.avg),
        range: days
          .iter()
          .map(|day| day.and_then(|day| day.power.min.zip(day.power.max)))
          .collect(),
        ..Band::default()
      },
      fans: fans
        .iter()
        .map(|fan| {
          let rpm = |date| fan.days.iter().find(|day| day.date == date);
          Fan {
            name: fan.source.clone(),
            rpm: dates.iter().map(|date| Some(rpm(*date)?.rpm_avg)).collect(),
          }
        })
        .collect(),
      room: Vec::new(),
      above_room: Vec::new(),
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

fn load_shares(day: &DailyCoolingSummary) -> Option<[f32; 4]> {
  let minutes =
    [&day.idle, &day.low, &day.mid, &day.high].map(|band| band.sample_minutes as f32);
  let total: f32 = minutes.iter().sum();
  (total > 0.).then(|| minutes.map(|minutes| minutes / total * 100.))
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
  use hardviz_persistence::{
    cooling_fan_rollup::FanDailySummary,
    cooling_rollup::{BandSummary, PowerSummary},
  };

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
    let fan = FanTrendSeries {
      source: "Fan 1".into(),
      days: vec![FanDailySummary {
        date: date("2026-12-29"),
        source: "Fan 1".into(),
        rpm_avg: 900.,
        rpm_max: 1_000,
        rpm_min: 800,
        sample_minutes: 720,
      }],
    };
    let timeline = Timeline::daily(&days, &[fan], 3, date("2026-12-29"));

    assert_eq!(timeline.temperature.average, [Some(50.), None, Some(50.)]);
    let range = Some((35., 85.));
    assert_eq!(timeline.temperature.range, [range, None, range]);
    assert_eq!(timeline.idle, [Some(40.), None, Some(40.)]);
    let shares = Some([75., 0., 0., 25.]);
    assert_eq!(timeline.load, Load::Shares(vec![shares, None, shares]));
    assert!(timeline.power.is_empty());
    assert_eq!(timeline.fans[0].rpm, [None, None, Some(900.)]);
    assert_eq!(timeline.coverage, [Some(50.), None, Some(50.)]);
    assert_eq!(timeline.position(date("2026-12-28"), None), Some(1));
    assert_eq!(timeline.position(date("2026-12-30"), None), None);
    assert!(!timeline.is_empty());
    assert!(Timeline::daily(&[], &[], 3, date("2026-12-29")).is_empty());

    // The fans are read for a window that can start a day before this one.
    let old = FanTrendSeries {
      source: "Fan 1".into(),
      days: vec![FanDailySummary {
        date: date("2026-12-26"),
        source: "Fan 1".into(),
        rpm_avg: 900.,
        rpm_max: 1_000,
        rpm_min: 800,
        sample_minutes: 720,
      }],
    };
    let timeline = Timeline::daily(&[], &[old], 3, date("2026-12-29"));
    assert_eq!(timeline.fans.len(), 1);
    assert!(timeline.is_empty());
  }

  #[test]
  fn a_time_is_placed_in_the_column_it_falls_into() {
    let time = |text: &str| text.parse::<NaiveDateTime>().unwrap();
    let mut timeline = Timeline {
      times: vec![
        time("2026-12-28T23:30:00"),
        time("2026-12-29T00:30:00"),
        time("2026-12-29T01:30:00"),
      ],
      width: TimeDelta::hours(1),
      ..Timeline::default()
    };
    let place = |timeline: &Timeline, text| {
      timeline.position(time(text).date(), Some(time(text).time()))
    };
    assert_eq!(place(&timeline, "2026-12-29T00:10:00"), Some(0));
    assert_eq!(place(&timeline, "2026-12-29T01:29:00"), Some(1));
    assert_eq!(place(&timeline, "2026-12-29T02:29:00"), Some(2));
    assert_eq!(place(&timeline, "2026-12-29T02:30:00"), None);
    assert_eq!(place(&timeline, "2026-12-28T23:29:00"), None);
    let day = time("2026-12-29T00:00:00").date();
    assert_eq!(timeline.position(day, None), Some(1));

    // The first columns do not tell the width where the clock was put back or forward.
    timeline.times = ["01:00", "01:00", "02:00"]
      .map(|start| time(&format!("2026-11-01T{start}:00")))
      .to_vec();
    // A time that came twice is the first one, as where the day is divided.
    assert_eq!(place(&timeline, "2026-11-01T01:30:00"), Some(0));
    assert_eq!(place(&timeline, "2026-11-01T02:30:00"), Some(2));
    timeline.times[0] = time("2026-10-31T23:00:00");
    assert_eq!(place(&timeline, "2026-11-01T03:30:00"), None);

    // A column of a daily timeline is the whole day.
    timeline.times = vec![time("2026-12-28T00:00:00"), time("2026-12-29T00:00:00")];
    timeline.coverage = vec![Some(50.); 2];
    assert_eq!(place(&timeline, "2026-12-28T23:59:00"), Some(0));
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
