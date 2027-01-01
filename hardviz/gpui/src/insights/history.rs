//! Which stretch of recorded history is on screen, and the data for it.

use chrono::{DateTime, Duration, NaiveDate, TimeZone, Utc};
use gpui::App;
use hardviz_persistence::cooling_rollup::local_day_utc_bounds;
use serde::{Deserialize, Serialize};

use super::steps;
use crate::text::i18n::message;

/// The archive writes one row per minute, so nothing is finer than that.
const MINUTE_MS: i64 = 60_000;
/// Buckets aimed for when the user picks an arbitrary period.
const TARGET_BUCKETS: i64 = 120;
/// Below ten rows a chart says nothing the tooltip did not.
const SHORTEST_MS: i64 = 10 * MINUTE_MS;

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

  /// How it is called on the screen.
  pub fn name(self, cx: &App) -> String {
    match self {
      Self::TenMinutes => message::duration_minutes(cx, 10),
      Self::HalfHour => message::duration_minutes(cx, 30),
      Self::Hour => message::period_hours(cx, 1),
      Self::ThreeHours => message::period_hours(cx, 3),
      Self::SixHours => message::period_hours(cx, 6),
      Self::HalfDay => message::period_hours(cx, 12),
      Self::Day => message::period_hours(cx, 24),
      Self::Week => message::period_days(cx, 7),
      Self::TwoWeeks => message::period_days(cx, 14),
      Self::Month => message::period_days(cx, 30),
      Self::Quarter => message::period_days(cx, 90),
      Self::Year => message::period_years(cx, 1),
    }
  }

  /// The name that the settings of 1.x use.
  pub fn key(self) -> &'static str {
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

/// Why a period cannot be shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RangeError {
  /// Also when it ends before it starts.
  TooShort,
  /// The end is later than now, and there is too little before now.
  StartsTooLate,
  InFuture,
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
        // A step away from the latest period must not change how finely it is drawn.
        let mut periods = Period::ALL.into_iter();
        if let Some(period) = periods.find(|period| period.length() == end - start) {
          return Range {
            start,
            end,
            bucket_ms: period.minutes().1 * MINUTE_MS,
          };
        }
        let minutes = (span / TARGET_BUCKETS).max(MINUTE_MS) as u64;
        Range {
          start,
          end,
          bucket_ms: minutes.div_ceil(MINUTE_MS as u64) as i64 * MINUTE_MS,
        }
      }
    }
  }

  /// The period from `start` to `end`, up to now at most.
  pub fn between(
    start: DateTime<Utc>,
    end: DateTime<Utc>,
    now: DateTime<Utc>,
  ) -> Result<Self, RangeError> {
    if start >= now {
      return Err(RangeError::InFuture);
    }
    if (end - start).num_milliseconds() < SHORTEST_MS {
      return Err(RangeError::TooShort);
    }
    if (now - start).num_milliseconds() < SHORTEST_MS {
      return Err(RangeError::StartsTooLate);
    }
    let end = end.min(now);
    Ok(Self::Fixed { start, end })
  }

  /// `factor` times as long, with the time `anchor` at the same place on the
  /// chart as far as the present allows.
  pub fn scaled(self, now: DateTime<Utc>, anchor: i64, factor: f64) -> Self {
    let range = self.resolve(now);
    let start = range.start.timestamp_millis();
    let length = range.end.timestamp_millis() - start;
    // A longer period that the user entered may stay, but not grow.
    let longest = length.max(Period::Year.length().num_milliseconds());
    let scaled = (length + (length as f64 * steps::share_of(factor - 1., length)) as i64)
      .clamp(SHORTEST_MS, longest);
    if scaled == length {
      return self;
    }
    let before = (anchor - start).clamp(0, length) as f64 / length as f64;
    let start = start + ((length - scaled) as f64 * before) as i64;
    Self::ending_by(now, start, scaled).unwrap_or(self)
  }

  /// Moved by `share` of its length, up to now at most.
  pub fn moved(self, now: DateTime<Utc>, share: f64) -> Self {
    let range = self.resolve(now);
    let start = range.start.timestamp_millis();
    let length = range.end.timestamp_millis() - start;
    let step = (length as f64 * share) as i64;
    if step == 0 || (step > 0 && range.end >= now) {
      return self;
    }
    Self::ending_by(now, start + step, length).unwrap_or(self)
  }

  /// One small step back in time or towards now, in whole buckets, so that the chart
  /// moves evenly. Reaching now returns to the moving period when this one is as long,
  /// and so does ending up just before it: some time has passed since the step back.
  pub fn stepped(self, now: DateTime<Utc>, towards_now: bool, latest: Period) -> Self {
    let Range {
      start,
      end,
      bucket_ms,
    } = self.resolve(now);
    let length = end.timestamp_millis() - start.timestamp_millis();
    let buckets = (length as f64 * steps::share_of(steps::MOVE, length)
      / bucket_ms as f64)
      .round()
      .max(1.);
    let step = buckets as i64 * bucket_ms;
    let start = start.timestamp_millis();
    if !towards_now {
      return Self::ending_by(now, start - step, length).unwrap_or(self);
    }
    if matches!(self, Self::Latest(_)) {
      return self;
    }
    let is_near = start + length + step + step / 2 >= now.timestamp_millis();
    if is_near && length == latest.length().num_milliseconds() {
      return Self::Latest(latest);
    }
    Self::ending_by(now, start + step, length).unwrap_or(self)
  }

  fn ending_by(now: DateTime<Utc>, start: i64, length: i64) -> Option<Self> {
    let end = (start + length).min(now.timestamp_millis());
    Some(Self::Fixed {
      start: Utc.timestamp_millis_opt(end - length).single()?,
      end: Utc.timestamp_millis_opt(end).single()?,
    })
  }
}

impl Range {
  /// One local day in steps of five minutes, up to now at most.
  pub fn day(date: NaiveDate, now: DateTime<Utc>) -> Self {
    let (start, next) = local_day_utc_bounds(date);
    Self {
      start,
      end: (next - Duration::milliseconds(1)).min(now),
      bucket_ms: 5 * MINUTE_MS,
    }
  }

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

  /// The time at a share of the chart's width.
  pub fn time_at(self, share: f32) -> i64 {
    let last = self.last_position();
    self.bucket_start(0)
      + (f64::from(share) * (last as i64 * self.bucket_ms) as f64) as i64
  }

  /// The chart position of a time, or the nearest one when it is off the chart.
  pub fn position(self, milliseconds: i64) -> usize {
    let index = |time: i64| time.div_euclid(self.bucket_ms);
    let first = index(self.start.timestamp_millis());
    let last = index(self.end.timestamp_millis());
    (index(milliseconds).clamp(first, last) - first) as usize
  }

  /// How far across the chart a position is, from 0 to 1.
  pub fn share_of(self, position: usize) -> f32 {
    position as f32 / self.last_position().max(1) as f32
  }

  /// The chart position nearest to a share of the chart's width.
  pub fn position_at(self, share: f32) -> usize {
    (share * self.last_position() as f32).round() as usize
  }

  fn last_position(self) -> usize {
    self.position(self.end.timestamp_millis())
  }

  /// The period from one bucket to another, both given by their start, or `None`
  /// when they are the same: a click is not a zoom.
  pub fn zoom(self, from: i64, to: i64) -> Option<Selection> {
    if from == to {
      return None;
    }
    let start = from.min(to);
    // The last bucket can reach past now, where nothing is recorded.
    let end = (from.max(to) + self.bucket_ms)
      .max(start + SHORTEST_MS)
      .min(self.end.timestamp_millis());
    let start = start.min(end - SHORTEST_MS);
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

  pub fn summary(&self, range: Range, read_at: DateTime<Utc>) -> Option<Summary> {
    let known = || self.average.iter().zip(&self.minutes);
    let minutes: i64 = known()
      .filter(|(value, _)| value.is_some())
      .map(|(_, m)| m)
      .sum();
    let total: f64 = known()
      .filter_map(|(value, minutes)| Some(f64::from((*value)?) * *minutes as f64))
      .sum();
    // The row of the minute that was still running was not written yet.
    let running = i64::from(read_at - range.end < Duration::minutes(2));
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
pub struct History {
  pub range: Range,
  pub read_at: DateTime<Utc>,
  pub buckets: Vec<i64>,
  pub cpu: Read<Band>,
  pub memory: Read<Band>,
  pub cpu_temperature: Read<Band>,
  pub power: PowerHistory,
  pub gpu: Option<GpuHistory>,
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
    bands.into_iter().filter_map(|band| band.as_ref().err())
  }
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
  fn a_step_moves_a_period_by_a_few_buckets() {
    let hour = Period::Hour;
    let fixed = |minutes: i64, ago: i64| Selection::Fixed {
      start: at(-ago - minutes),
      end: at(-ago),
    };
    for (period, step) in [
      (Period::TenMinutes, 1),
      (Period::Hour, 1),
      (Period::ThreeHours, 4),
      (Period::Day, 30),
      (Period::Month, 720),
    ] {
      let latest = Selection::Latest(period);
      let stepped = latest.stepped(at(0), false, period);
      assert_eq!(stepped, fixed(period.length().num_minutes(), step));
      let buckets = [latest, stepped].map(|selection| selection.resolve(at(0)).bucket_ms);
      assert_eq!(buckets[0], buckets[1]);
    }
    assert_eq!(fixed(60, 4).stepped(at(0), true, hour), fixed(60, 3));
    // A period that the user zoomed to keeps its length.
    let now = at(0) + Duration::nanoseconds(1_500);
    assert_eq!(fixed(20, 1).stepped(now, true, hour), fixed(20, 0));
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
  fn another_period_has_a_position_at_the_same_place_of_the_chart() {
    let range = |minutes: i64| {
      let (start, end) = (at(-minutes), at(0));
      Selection::Fixed { start, end }.resolve(at(0))
    };
    // 61 and 11 buckets of a minute.
    let (hour, short) = (range(60), range(10));
    let in_short = |position| short.position_at(hour.share_of(position));
    assert_eq!([0, 2, 3, 30, 60].map(in_short), [0, 0, 1, 5, 10]);
    for range in [hour, short, Selection::Latest(Period::Year).resolve(at(0))] {
      for position in 0..range.buckets().len() {
        assert_eq!(range.position_at(range.share_of(position)), position);
      }
    }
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
  fn a_zoom_keeps_the_time_under_the_pointer() {
    let ends = |selection: Selection| {
      let range = selection.resolve(at(0));
      (range.start, range.end)
    };
    let hours = Selection::Fixed {
      start: at(-400),
      end: at(-200),
    };
    let anchor = at(-250).timestamp_millis();
    let near = hours.scaled(at(0), anchor, 0.5);
    assert_eq!(ends(near), (at(-325), at(-225)));
    assert_eq!(ends(near.scaled(at(0), anchor, 2.)), (at(-400), at(-200)));
    // Now is the last moment there is, so the period grows into the past.
    assert_eq!(ends(hours.scaled(at(0), anchor, 8.)), (at(-1600), at(0)));
    let shortest = hours.scaled(at(0), anchor, 0.001);
    let (start, end) = ends(shortest);
    assert_eq!(end - start, Duration::minutes(10));
    assert_eq!(shortest.scaled(at(0), anchor, 0.5), shortest);
    let year = Selection::Latest(Period::Year);
    assert_eq!(year.scaled(at(0), anchor, 2.), year);
  }

  #[test]
  fn a_move_keeps_the_length_and_stops_now() {
    let hour = Selection::Latest(Period::Hour);
    assert_eq!(hour.moved(at(0), 0.5), hour);
    let earlier = hour.moved(at(0), -0.5);
    let fixed = |start, end| Selection::Fixed {
      start: at(start),
      end: at(end),
    };
    assert_eq!(earlier, fixed(-90, -30));
    assert_eq!(earlier.moved(at(0), 5.), fixed(-60, 0));
  }

  #[test]
  fn an_entered_period_ends_now_at_the_latest() {
    let between = |start, end| Selection::between(at(start), at(end), at(0));
    let expected = Selection::Fixed {
      start: at(-60),
      end: at(0),
    };
    assert_eq!(between(-60, 60), Ok(expected));
    assert_eq!(between(-60, -55), Err(RangeError::TooShort));
    assert_eq!(between(-60, -90), Err(RangeError::TooShort));
    assert_eq!(between(-5, 60), Err(RangeError::StartsTooLate));
    assert_eq!(between(5, 90), Err(RangeError::InFuture));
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
    let older = latest.stepped(at(0), false, Period::Hour);
    assert!(matches!(older, Selection::Fixed { .. }));
    let newer =
      |selection: Selection, now| selection.stepped(at(now), true, Period::Hour);
    assert_eq!(newer(older, 0), latest);
    let twice = older.stepped(at(0), false, Period::Hour);
    assert_eq!(newer(twice, 5), older);
    assert_eq!(newer(latest, 0), latest);
    // Reading the chart took a few minutes.
    let day = Selection::Latest(Period::Day);
    let older = day.stepped(at(0), false, Period::Day);
    assert_eq!(older.stepped(at(5), true, Period::Day), day);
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
