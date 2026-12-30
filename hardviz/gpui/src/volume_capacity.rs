//! How full each volume was over a period, and where its growth is heading.

use std::collections::HashMap;

use chrono::{DateTime, Days, Duration, Local, NaiveDate, NaiveDateTime, NaiveTime, Utc};
use hardviz_persistence::volume_capacity::{
  VOLUME_CAPACITY_SAMPLE_INTERVAL, VolumeCapacityHistory, VolumeCapacityRecordPoint,
  VolumeCapacitySamplePoint, VolumeCapacitySeries,
};
use serde::{Deserialize, Serialize};

use crate::trend;

/// More points than this are not told apart on a chart.
const MOST_POINTS: i64 = 1_000;

/// Saved under the names 1.x uses.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum CapacityPeriod {
  #[serde(rename = "24h")]
  Day,
  #[serde(rename = "7d")]
  Week,
  #[default]
  #[serde(rename = "30d")]
  Month,
  #[serde(rename = "90d")]
  Quarter,
  #[serde(rename = "1y")]
  Year,
  #[serde(rename = "all")]
  All,
}

impl CapacityPeriod {
  pub const ALL: [Self; 6] = [
    Self::Day,
    Self::Week,
    Self::Month,
    Self::Quarter,
    Self::Year,
    Self::All,
  ];

  /// `retention` is how many days the records are kept.
  pub fn days(self, retention: u32) -> u32 {
    match self {
      Self::Day => 1,
      Self::Week => 7,
      Self::Month => 30,
      Self::Quarter => 90,
      Self::Year => 365,
      Self::All => retention.max(1),
    }
  }

  /// `None` for the one that needs words.
  pub fn label(self) -> Option<&'static str> {
    match self {
      Self::Day => Some("24h"),
      Self::Week => Some("7d"),
      Self::Month => Some("30d"),
      Self::Quarter => Some("90d"),
      Self::Year => Some("1y"),
      Self::All => None,
    }
  }
}

/// When the points of a chart are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Times {
  Every {
    start: DateTime<Utc>,
    step: Duration,
  },
  Daily {
    since: NaiveDate,
  },
}

impl Times {
  /// In local time. A day is its midnight.
  pub fn at(self, index: usize) -> NaiveDateTime {
    match self {
      Self::Every { start, step } => (start + step * index as i32)
        .with_timezone(&Local)
        .naive_local(),
      Self::Daily { since } => (since + Days::new(index as u64)).and_time(NaiveTime::MIN),
    }
  }

  fn days_per_step(self) -> f64 {
    match self {
      Self::Every { step, .. } => step.num_seconds() as f64 / 86_400.,
      Self::Daily { .. } => 1.,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LastRecorded {
  At(NaiveDateTime),
  On(NaiveDate),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Volume {
  /// Several volumes can have been at one mount point, one after the other.
  pub id: String,
  pub mount_point: String,
  pub total: u64,
  /// The newest one in the period.
  pub used: Option<u64>,
  /// Only for a volume that is no longer there.
  pub last_recorded: Option<LastRecorded>,
  /// Bytes. `None` while the app did not run.
  pub recorded: Vec<Option<f64>>,
  /// Bytes, from the newest recorded point on. Empty without a trend.
  pub projected: Vec<Option<f64>>,
  /// The projection ends because the volume is full by then.
  pub fills_up: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct VolumeCapacity {
  pub times: Times,
  /// Points up to now. The rest is room for the projections.
  pub recorded: usize,
  /// Current volumes first.
  pub volumes: Vec<Volume>,
}

impl VolumeCapacity {
  /// The answer to a read of `days` days at `now`.
  pub fn new(history: VolumeCapacityHistory, days: u32, now: DateTime<Utc>) -> Self {
    match history {
      VolumeCapacityHistory::Samples {
        volumes,
        trend_records,
      } => {
        let interval = sample_interval();
        let period = Duration::days(days.into());
        let samples = period.num_seconds() / interval.num_seconds();
        let per_point = samples / (MOST_POINTS + 1) + 1;
        let step = interval * per_point as i32;
        let start = now - period;
        let recorded = (period.num_seconds() / step.num_seconds()) as usize + 1;
        Self::build(
          Times::Every { start, step },
          recorded,
          volumes,
          &trend_records,
          |samples| sampled(samples, start, step, recorded),
        )
      }
      VolumeCapacityHistory::Records {
        volumes,
        trend_records,
      } => {
        let today = now.with_timezone(&Local).date_naive();
        let first = |series: &VolumeCapacitySeries<VolumeCapacityRecordPoint>| {
          series.points.first()?.date()
        };
        let recorded =
          trend::days_to_show(days, volumes.iter().filter_map(first), today) as usize;
        let since = today - Days::new(recorded as u64 - 1);
        Self::build(
          Times::Daily { since },
          recorded,
          volumes,
          &trend_records,
          |records| daily(records, since, recorded),
        )
      }
    }
  }

  fn build<P: Point>(
    times: Times,
    recorded: usize,
    volumes: Vec<VolumeCapacitySeries<P>>,
    trend_records: &[VolumeCapacitySeries<VolumeCapacityRecordPoint>],
    place: impl Fn(&[P]) -> Vec<Option<f64>>,
  ) -> Self {
    let growth: HashMap<&str, f64> = trend_records
      .iter()
      .filter_map(|series| {
        let days: Vec<_> = series
          .points
          .iter()
          .filter_map(|record| Some((record.date()?, record.used() as f64)))
          .collect();
        Some((series.volume_id.as_str(), trend::growth_per_day(&days)?))
      })
      .collect();
    let ahead = (recorded as f64 * trend::HORIZON).ceil() as usize;
    let volumes = volumes
      .into_iter()
      .map(|series| {
        let points = place(&series.points);
        // The growth of a volume that is gone does not go on.
        let growth = growth
          .get(series.volume_id.as_str())
          .filter(|_| series.is_current)
          .map(|per_day| per_day * times.days_per_step());
        let (projected, fills_up) = growth
          .and_then(|growth| {
            project(&points, growth, series.total_bytes as f64, recorded + ahead)
          })
          .unwrap_or_default();
        let sampled_at = series.last_sampled_at.as_deref().and_then(local);
        let last_recorded = sampled_at
          .map(LastRecorded::At)
          .or_else(|| series.points.last()?.date().map(LastRecorded::On));
        Volume {
          id: series.volume_id,
          mount_point: series.mount_point,
          total: series.total_bytes,
          used: series.points.last().map(P::used),
          last_recorded: last_recorded.filter(|_| !series.is_current),
          recorded: points,
          projected,
          fills_up,
        }
      })
      .collect();
    Self {
      times,
      recorded,
      volumes,
    }
  }
}

fn sample_interval() -> Duration {
  Duration::seconds(VOLUME_CAPACITY_SAMPLE_INTERVAL.as_secs() as i64)
}

trait Point {
  fn used(&self) -> u64;
  /// `None` for a point that is not a whole day.
  fn date(&self) -> Option<NaiveDate>;
}

impl Point for VolumeCapacitySamplePoint {
  fn used(&self) -> u64 {
    self.used_bytes
  }

  fn date(&self) -> Option<NaiveDate> {
    None
  }
}

impl Point for VolumeCapacityRecordPoint {
  fn used(&self) -> u64 {
    self.end_used_bytes
  }

  fn date(&self) -> Option<NaiveDate> {
    self.date.parse().ok()
  }
}

fn instant(text: &str) -> Option<DateTime<Utc>> {
  Some(DateTime::parse_from_rfc3339(text).ok()?.to_utc())
}

fn local(text: &str) -> Option<NaiveDateTime> {
  Some(instant(text)?.with_timezone(&Local).naive_local())
}

/// Two samples with a missed one between them have a gap, not a line. A sample
/// that is only late must not leave one. A gap within one step, or between two
/// neighbouring ones, is narrower than the line and is not shown.
fn sampled(
  samples: &[VolumeCapacitySamplePoint],
  start: DateTime<Utc>,
  step: Duration,
  count: usize,
) -> Vec<Option<f64>> {
  let mut points = vec![None; count];
  let mut before: Option<(DateTime<Utc>, usize, f64)> = None;
  for sample in samples {
    let Some(time) = instant(&sample.sampled_at) else {
      continue;
    };
    let offset = (time - start).num_seconds().max(0) / step.num_seconds();
    let index = (offset as usize).min(count - 1);
    let used = sample.used_bytes as f64;
    if let Some((earlier, from, value)) = before
      && time - earlier <= sample_interval() * 2
      && let Some(between) = points.get_mut(from + 1..index)
    {
      let growth = (used - value) / (index - from) as f64;
      for (steps, point) in between.iter_mut().enumerate() {
        *point = Some(value + growth * (steps + 1) as f64);
      }
    }
    points[index] = Some(used);
    before = Some((time, index, used));
  }
  points
}

/// What was used at the end of each day.
fn daily(
  records: &[VolumeCapacityRecordPoint],
  since: NaiveDate,
  count: usize,
) -> Vec<Option<f64>> {
  let mut points = vec![None; count];
  for record in records {
    let day = record.date().map(|date| (date - since).num_days());
    let index = day.and_then(|day| usize::try_from(day).ok());
    if let Some(point) = index.and_then(|index| points.get_mut(index)) {
      *point = Some(record.used() as f64);
    }
  }
  points
}

/// The line from the newest point to the end of the chart, or to a full volume,
/// and whether it is the latter.
fn project(
  points: &[Option<f64>],
  growth: f64,
  total: f64,
  count: usize,
) -> Option<(Vec<Option<f64>>, bool)> {
  let from = points.iter().rposition(Option::is_some)?;
  let used = points[from].filter(|used| *used < total)?;
  let mut line = vec![None; count];
  for (steps, point) in line[from..].iter_mut().enumerate() {
    let value = used + growth * steps as f64;
    *point = Some(value.min(total));
    if value >= total {
      return Some((line, true));
    }
  }
  Some((line, false))
}

#[cfg(test)]
mod tests {
  use super::*;

  const GB: u64 = 1_000_000_000;

  fn now() -> DateTime<Utc> {
    "2026-12-30T12:00:00Z".parse().unwrap()
  }

  fn series<P>(points: Vec<P>) -> VolumeCapacitySeries<P> {
    VolumeCapacitySeries {
      volume_id: "a".into(),
      mount_point: "C:\\".into(),
      total_bytes: 100 * GB,
      is_current: true,
      last_sampled_at: None,
      points,
    }
  }

  fn samples(minutes_ago: &[i64]) -> Vec<VolumeCapacitySamplePoint> {
    minutes_ago
      .iter()
      .map(|minutes| VolumeCapacitySamplePoint {
        sampled_at: (now() - Duration::minutes(*minutes))
          .to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        used_bytes: 50 * GB,
      })
      .collect()
  }

  /// One record per day up to today, each 1 GB larger than the one before.
  fn records(days: u64) -> Vec<VolumeCapacityRecordPoint> {
    let today = now().with_timezone(&Local).date_naive();
    (0..days)
      .map(|day| VolumeCapacityRecordPoint {
        date: (today - Days::new(days - 1 - day)).to_string(),
        start_used_bytes: 0,
        end_used_bytes: (50 + day) * GB,
        min_used_bytes: 0,
        max_used_bytes: 0,
        sample_count: 1,
      })
      .collect()
  }

  fn over_a_day(minutes_ago: &[i64]) -> VolumeCapacity {
    let history = VolumeCapacityHistory::Samples {
      volumes: vec![series(samples(minutes_ago))],
      trend_records: Vec::new(),
    };
    VolumeCapacity::new(history, 1, now())
  }

  fn over_days(
    days: u32,
    volume: impl Fn(&mut VolumeCapacitySeries<VolumeCapacityRecordPoint>),
  ) -> VolumeCapacity {
    let mut series = series(records(20));
    volume(&mut series);
    let history = VolumeCapacityHistory::Records {
      volumes: vec![series.clone()],
      trend_records: vec![series],
    };
    VolumeCapacity::new(history, days, now())
  }

  #[test]
  fn a_missed_sample_is_a_gap_and_a_late_one_is_not() {
    let recorded = |minutes_ago: &[i64]| {
      let points = over_a_day(minutes_ago).volumes.remove(0).recorded;
      points[points.len() - 5..]
        .iter()
        .map(Option::is_some)
        .collect::<Vec<_>>()
    };
    // The second sample is 19 minutes after the first one, which skips a point.
    assert_eq!(recorded(&[31, 12, 0]), [true; 5]);
    assert_eq!(recorded(&[40, 0]), [true, false, false, false, true]);
  }

  #[test]
  fn a_long_period_of_samples_stays_within_the_chart() {
    for days in [1, 7, 30] {
      let history = VolumeCapacityHistory::Samples {
        volumes: Vec::new(),
        trend_records: Vec::new(),
      };
      let recorded = VolumeCapacity::new(history, days, now()).recorded;
      assert!((100..=1_001).contains(&recorded), "{days}: {recorded}");
    }
  }

  #[test]
  fn all_records_start_with_the_first_one() {
    let capacity = over_days(100_000, |_| {});
    assert_eq!(capacity.recorded, 365);
    assert_eq!(capacity.volumes[0].recorded.len(), 365);
  }

  #[test]
  fn growth_goes_on_past_today_until_the_chart_ends() {
    let capacity = over_days(90, |_| {});
    let volume = &capacity.volumes[0];
    assert_eq!(volume.recorded.len(), 90);
    assert_eq!(volume.recorded[69], None);
    assert_eq!(volume.recorded[70], Some(50e9));
    assert_eq!(volume.used, Some(69 * GB));
    assert_eq!(volume.projected.len(), 90 + 23);
    assert_eq!(volume.projected[88], None);
    assert_eq!(volume.projected[89], Some(69e9));
    let end = volume.projected.last().copied().flatten().unwrap();
    assert!((end - 92e9).abs() < 1e6, "{end}");
    assert!(!volume.fills_up);
    assert_eq!(volume.last_recorded, None);
  }

  #[test]
  fn a_projection_ends_where_the_volume_is_full() {
    let capacity = over_days(365, |_| {});
    let volume = &capacity.volumes[0];
    assert!(volume.fills_up);
    let end = volume.projected.iter().rposition(Option::is_some).unwrap();
    assert_eq!(volume.projected[end], Some(100e9));
    assert!(end < volume.projected.len() - 1);
  }

  #[test]
  fn a_volume_that_is_gone_says_when_and_has_no_projection() {
    let capacity = over_days(90, |volume| volume.is_current = false);
    let volume = &capacity.volumes[0];
    assert!(volume.projected.is_empty());
    let today = now().with_timezone(&Local).date_naive();
    assert_eq!(volume.last_recorded, Some(LastRecorded::On(today)));
  }

  #[test]
  fn a_full_volume_has_no_projection() {
    let capacity = over_days(90, |volume| volume.total_bytes = 60 * GB);
    assert!(capacity.volumes[0].projected.is_empty());
  }
}
