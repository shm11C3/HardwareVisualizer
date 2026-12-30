//! Which stretch of recorded history is on screen, and the data for it.

use chrono::{DateTime, Duration, TimeZone, Utc};
use serde::{Deserialize, Serialize};

/// The archive writes one row per minute, so nothing is finer than that.
const MINUTE_MS: i64 = 60_000;
/// Buckets aimed for when the user picks an arbitrary period.
const TARGET_BUCKETS: i64 = 120;

/// Saved as its length in minutes, as 1.x does.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(into = "i64", try_from = "i64")]
pub enum Period {
  TenMinutes,
  HalfHour,
  #[default]
  Hour,
  ThreeHours,
  SixHours,
  HalfDay,
  Day,
  Week,
  TwoWeeks,
  Month,
  Quarter,
  Year,
}

impl Period {
  pub const ALL: [Self; 12] = [
    Self::TenMinutes,
    Self::HalfHour,
    Self::Hour,
    Self::ThreeHours,
    Self::SixHours,
    Self::HalfDay,
    Self::Day,
    Self::Week,
    Self::TwoWeeks,
    Self::Month,
    Self::Quarter,
    Self::Year,
  ];

  /// Length and bucket width in minutes.
  fn minutes(self) -> (i64, i64) {
    match self {
      Self::TenMinutes => (10, 1),
      Self::HalfHour => (30, 1),
      Self::Hour => (60, 1),
      Self::ThreeHours => (180, 1),
      Self::SixHours => (360, 2),
      Self::HalfDay => (720, 5),
      Self::Day => (1_440, 10),
      Self::Week => (10_080, 60),
      Self::TwoWeeks => (20_160, 180),
      Self::Month => (43_200, 360),
      Self::Quarter => (129_600, 720),
      Self::Year => (525_600, 2_880),
    }
  }

  pub fn length(self) -> Duration {
    Duration::minutes(self.minutes().0)
  }

  /// How often the latest period is read again.
  pub fn refresh(self) -> std::time::Duration {
    std::time::Duration::from_secs((self.minutes().1 * 60).clamp(60, 300) as u64)
  }

  pub fn label(self) -> &'static str {
    match self {
      Self::TenMinutes => "10m",
      Self::HalfHour => "30m",
      Self::Hour => "1h",
      Self::ThreeHours => "3h",
      Self::SixHours => "6h",
      Self::HalfDay => "12h",
      Self::Day => "24h",
      Self::Week => "7d",
      Self::TwoWeeks => "14d",
      Self::Month => "30d",
      Self::Quarter => "90d",
      Self::Year => "1y",
    }
  }
}

impl From<Period> for i64 {
  fn from(period: Period) -> Self {
    period.minutes().0
  }
}

impl TryFrom<i64> for Period {
  type Error = String;

  fn try_from(minutes: i64) -> Result<Self, Self::Error> {
    Self::ALL
      .into_iter()
      .find(|period| period.minutes().0 == minutes)
      .ok_or_else(|| format!("no period has {minutes} minutes"))
  }
}

/// The period on screen: either the latest stretch, which keeps moving, or a
/// fixed one the user stepped or zoomed to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Selection {
  Latest(Period),
  Fixed {
    start: DateTime<Utc>,
    end: DateTime<Utc>,
  },
}

/// A period resolved against the clock, with the bucket width to read it at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Range {
  pub start: DateTime<Utc>,
  pub end: DateTime<Utc>,
  pub bucket_ms: i64,
}

impl Selection {
  pub fn resolve(self, now: DateTime<Utc>) -> Range {
    match self {
      // The row for the current minute may not be written yet, which only leaves
      // the last bucket empty. Ending earlier would hide a row that exists.
      Self::Latest(period) => Range {
        start: now - period.length(),
        end: now,
        bucket_ms: period.minutes().1 * MINUTE_MS,
      },
      Self::Fixed { start, end } => {
        let span = (end - start).num_milliseconds();
        let minutes = (span / TARGET_BUCKETS).max(MINUTE_MS) as u64;
        Range {
          start,
          end,
          bucket_ms: minutes.div_ceil(MINUTE_MS as u64) as i64 * MINUTE_MS,
        }
      }
    }
  }

  pub fn older(self, now: DateTime<Utc>) -> Self {
    let Range { start, end, .. } = self.resolve(now);
    let step = (end - start) / 2;
    Self::Fixed {
      start: start - step,
      end: end - step,
    }
  }

  /// Step towards now. Reaching it returns to the moving period, and so does ending
  /// up just before it: some time has passed since the step back.
  pub fn newer(self, now: DateTime<Utc>, latest: Period) -> Self {
    let Self::Fixed { start, end } = self else {
      return self;
    };
    let step = (end - start) / 2;
    if end + step + step / 2 >= now {
      Self::Latest(latest)
    } else {
      Self::Fixed {
        start: start + step,
        end: end + step,
      }
    }
  }
}

impl Range {
  /// Every bucket start in the range, on the same epoch grid the archive uses.
  pub fn buckets(self) -> Vec<i64> {
    let first = self.start.timestamp_millis().div_euclid(self.bucket_ms);
    let last = self.end.timestamp_millis().div_euclid(self.bucket_ms);
    (first..=last).map(|index| index * self.bucket_ms).collect()
  }

  /// When the bucket at a chart position starts.
  pub fn bucket_start(self, position: usize) -> i64 {
    let first = self.start.timestamp_millis().div_euclid(self.bucket_ms);
    (first + position as i64) * self.bucket_ms
  }

  /// The chart position of a time, or the nearest one when it is off the chart.
  pub fn position(self, milliseconds: i64) -> usize {
    let index = |time: i64| time.div_euclid(self.bucket_ms);
    let first = index(self.start.timestamp_millis());
    let last = index(self.end.timestamp_millis());
    (index(milliseconds).clamp(first, last) - first) as usize
  }

  /// The period from one bucket to another, both given by their start, or `None`
  /// when they are the same: a click is not a zoom.
  pub fn zoom(self, from: i64, to: i64) -> Option<Selection> {
    if from == to {
      return None;
    }
    let start = from.min(to);
    // Below ten rows a chart says nothing the tooltip did not.
    let shortest = 10 * MINUTE_MS;
    // The last bucket can reach past now, where nothing is recorded.
    let end = (from.max(to) + self.bucket_ms)
      .max(start + shortest)
      .min(self.end.timestamp_millis());
    let start = start.min(end - shortest);
    Some(Selection::Fixed {
      start: Utc.timestamp_millis_opt(start).single()?,
      end: Utc.timestamp_millis_opt(end).single()?,
    })
  }
}

/// Average, minimum and maximum of one metric. `None` where nothing was
/// recorded, which is drawn as a gap.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Band {
  pub average: Vec<Option<f32>>,
  pub range: Vec<Option<(f32, f32)>>,
  /// Recorded minutes in each bucket.
  pub minutes: Vec<i64>,
}

/// One metric over the whole period.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Summary {
  /// Every recorded minute counts the same.
  pub average: f32,
  pub minimum: f32,
  pub maximum: f32,
  /// From 0 to 1.
  pub recorded: f32,
}

impl Band {
  pub fn is_empty(&self) -> bool {
    self.average.iter().all(Option::is_none)
  }

  pub fn maximum(&self) -> Option<f32> {
    self.values().reduce(f32::max)
  }

  fn values(&self) -> impl Iterator<Item = f32> {
    let ends = self
      .range
      .iter()
      .flatten()
      .flat_map(|(min, max)| [*min, *max]);
    ends.chain(self.average.iter().flatten().copied())
  }

  pub fn summary(&self, range: Range, now: DateTime<Utc>) -> Option<Summary> {
    let known = || self.average.iter().zip(&self.minutes);
    let minutes: i64 = known()
      .filter(|(value, _)| value.is_some())
      .map(|(_, m)| m)
      .sum();
    let total: f64 = known()
      .filter_map(|(value, minutes)| Some(f64::from((*value)?) * *minutes as f64))
      .sum();
    // The row of the minute that is still running is not written yet. The range
    // was read up to a refresh ago.
    let running = i64::from(now - range.end < Duration::minutes(2));
    let period = ((range.end - range.start).num_minutes() - running).max(1);
    (minutes > 0).then_some(Summary {
      average: (total / minutes as f64) as f32,
      minimum: self.values().reduce(f32::min)?,
      maximum: self.maximum()?,
      recorded: (minutes as f32 / period as f32).min(1.),
    })
  }
}

#[derive(Debug, Clone, PartialEq)]
pub struct GpuHistory {
  pub usage: Read<Band>,
  pub temperature: Read<Band>,
  /// GiB.
  pub memory: Read<Band>,
  /// MHz.
  pub core_clock: Read<Band>,
  /// MHz.
  pub memory_clock: Read<Band>,
}

/// Watts.
#[derive(Debug, Clone, PartialEq)]
pub struct PowerHistory {
  pub cpu: Read<Band>,
  pub gpu: Read<Band>,
  pub ane: Read<Band>,
  pub package: Read<Band>,
}

/// One chart that cannot be read does not take the others with it.
pub type Read<T> = Result<T, String>;

#[derive(Debug, Clone, PartialEq)]
pub struct ProcessHistoryRow {
  pub pid: i64,
  pub name: String,
  pub cpu: f32,
  /// `None` when no GPU usage was recorded for the process.
  pub gpu: Option<f32>,
  pub memory_mib: f32,
  pub seconds: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct History {
  pub range: Range,
  pub buckets: Vec<i64>,
  pub cpu: Read<Band>,
  pub memory: Read<Band>,
  pub cpu_temperature: Read<Band>,
  pub power: PowerHistory,
  pub gpu: Option<GpuHistory>,
  pub processes: Read<Vec<ProcessHistoryRow>>,
}

impl History {
  /// Why each part that could not be read is missing.
  pub fn errors(&self) -> impl Iterator<Item = &String> {
    let power = &self.power;
    let mut bands = vec![&self.cpu, &self.memory, &self.cpu_temperature];
    bands.extend([&power.cpu, &power.gpu, &power.ane, &power.package]);
    if let Some(gpu) = &self.gpu {
      bands.extend([&gpu.usage, &gpu.temperature, &gpu.memory]);
      bands.extend([&gpu.core_clock, &gpu.memory_clock]);
    }
    let bands = bands.into_iter().filter_map(|band| band.as_ref().err());
    bands.chain(self.processes.as_ref().err())
  }
}

#[derive(Debug, Clone, PartialEq)]
pub struct CoolingDay {
  pub date: chrono::NaiveDate,
  pub average: Option<f32>,
  pub range: Option<(f32, f32)>,
  pub idle: Option<f32>,
}

#[cfg(test)]
mod tests {
  use super::*;

  fn at(minute: i64) -> DateTime<Utc> {
    Utc.timestamp_opt(1_800_000_000 + minute * 60, 0).unwrap()
  }

  #[test]
  fn every_period_stays_readable_and_within_the_archive_limit() {
    for period in Period::ALL {
      let buckets = Selection::Latest(period).resolve(at(0)).buckets().len();
      assert!((10..=200).contains(&buckets), "{period:?}: {buckets}");
    }
  }

  #[test]
  fn a_fixed_period_has_about_as_many_buckets_whatever_its_length() {
    let width = |minutes: i64| {
      let (start, end) = (at(-minutes), at(0));
      Selection::Fixed { start, end }.resolve(at(0)).bucket_ms / MINUTE_MS
    };
    assert_eq!([width(30), width(120), width(121)], [1, 1, 2]);
    assert_eq!(width(14_400), 120);
  }

  #[test]
  fn a_period_is_read_again_as_often_as_a_bucket_ends_within_limits() {
    let refresh = |period: Period| period.refresh().as_secs();
    assert_eq!(refresh(Period::Hour), 60);
    assert_eq!(refresh(Period::SixHours), 120);
    assert_eq!(refresh(Period::Year), 300);
  }

  #[test]
  fn a_click_does_not_zoom_and_a_drag_works_in_both_directions() {
    let range = Selection::Latest(Period::Day).resolve(at(0));
    let (from, to) = (range.bucket_start(5), range.bucket_start(20));
    assert_eq!(range.zoom(from, from), None);
    let forward = range.zoom(from, to);
    assert!(forward.is_some());
    assert_eq!(forward, range.zoom(to, from));
  }

  #[test]
  fn a_bucket_keeps_its_time_when_the_period_moves_on() {
    let before = Selection::Latest(Period::Hour).resolve(at(0));
    let after = Selection::Latest(Period::Hour).resolve(at(1));
    let pressed = before.bucket_start(10);
    assert_eq!(pressed, before.buckets()[10]);
    assert_eq!(before.position(pressed), 10);
    assert_eq!(after.position(pressed), 9);
    // One that has left the chart is drawn at its edge.
    assert_eq!(after.position(before.bucket_start(0)), 0);
  }

  #[test]
  fn a_zoom_never_goes_below_the_recorded_resolution() {
    let range = Selection::Latest(Period::Hour).resolve(at(0));
    let zoomed = range
      .zoom(range.bucket_start(3), range.bucket_start(4))
      .unwrap()
      .resolve(at(0));
    assert_eq!(zoomed.end - zoomed.start, Duration::minutes(10));
    assert_eq!(zoomed.bucket_ms, MINUTE_MS);
  }

  #[test]
  fn a_zoom_at_the_newest_end_does_not_reach_into_the_future() {
    let newest = |period, buckets| {
      let range = Selection::Latest(period).resolve(at(0));
      let last = range.buckets().len() - 1;
      let from = range.bucket_start(last - buckets);
      let zoomed = range.zoom(from, range.bucket_start(last)).unwrap();
      zoomed.resolve(at(0))
    };
    assert_eq!(newest(Period::Year, 3).end, at(0));
    // One that is too short grows into the past.
    let shortest = newest(Period::Hour, 1);
    assert_eq!((shortest.start, shortest.end), (at(-10), at(0)));
  }

  #[test]
  fn a_summary_counts_every_recorded_minute_the_same() {
    let range = Range {
      start: at(-120),
      end: at(0),
      bucket_ms: 30 * MINUTE_MS,
    };
    let band = Band {
      average: vec![Some(10.), None, Some(40.)],
      range: vec![Some((5., 15.)), None, None],
      minutes: vec![30, 0, 10],
    };
    let expected = Summary {
      average: 17.5,
      minimum: 5.,
      maximum: 40.,
      recorded: 40. / 119.,
    };
    assert_eq!(band.summary(range, range.end), Some(expected));
    assert_eq!(Band::default().summary(range, range.end), None);
    // Every minute of a past period can have a row.
    let later = range.end + Duration::hours(1);
    let recorded = band.summary(range, later).unwrap().recorded;
    assert!(recorded < expected.recorded);
  }

  #[test]
  fn a_period_is_saved_in_minutes() {
    for period in Period::ALL {
      let saved = serde_json::to_value(period).unwrap();
      assert_eq!(saved, period.length().num_minutes());
      assert_eq!(serde_json::from_value::<Period>(saved).unwrap(), period);
    }
    assert!(serde_json::from_value::<Period>(61.into()).is_err());
  }

  #[test]
  fn stepping_back_and_forward_returns_to_the_moving_period() {
    let latest = Selection::Latest(Period::Hour);
    let older = latest.older(at(0));
    assert!(matches!(older, Selection::Fixed { .. }));
    assert_eq!(older.newer(at(0), Period::Hour), latest);
    // Reading the chart took a few minutes.
    assert_eq!(older.newer(at(5), Period::Hour), latest);
    let twice = older.older(at(0));
    assert_eq!(twice.newer(at(5), Period::Hour), older);
    assert_eq!(latest.newer(at(0), Period::Hour), latest);
  }

  #[test]
  fn an_unrecorded_band_is_empty_and_has_no_maximum() {
    let band = Band {
      average: vec![None, None],
      range: vec![None, None],
      minutes: vec![0, 0],
    };
    assert!(band.is_empty());
    assert_eq!(band.maximum(), None);
  }
}
