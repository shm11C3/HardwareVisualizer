//! Which stretch of recorded history is on screen, and the data for it.

use chrono::{DateTime, Duration, TimeZone, Utc};

/// The archive writes one row per minute, so nothing is finer than that.
const MINUTE_MS: i64 = 60_000;
/// Buckets aimed for when the user picks an arbitrary period.
const TARGET_BUCKETS: i64 = 120;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Period {
  Hour,
  ThreeHours,
  HalfDay,
  Day,
  Week,
  Month,
  Quarter,
  Year,
}

impl Period {
  pub const ALL: [Self; 8] = [
    Self::Hour,
    Self::ThreeHours,
    Self::HalfDay,
    Self::Day,
    Self::Week,
    Self::Month,
    Self::Quarter,
    Self::Year,
  ];

  /// Length and bucket width in minutes.
  fn minutes(self) -> (i64, i64) {
    match self {
      Self::Hour => (60, 1),
      Self::ThreeHours => (180, 1),
      Self::HalfDay => (720, 5),
      Self::Day => (1_440, 10),
      Self::Week => (10_080, 60),
      Self::Month => (43_200, 360),
      Self::Quarter => (129_600, 720),
      Self::Year => (525_600, 2_880),
    }
  }

  pub fn length(self) -> Duration {
    Duration::minutes(self.minutes().0)
  }

  pub fn days(self) -> i64 {
    self.length().num_days()
  }

  /// How often the latest period is read again.
  pub fn refresh(self) -> std::time::Duration {
    std::time::Duration::from_secs((self.minutes().1 * 60).clamp(60, 300) as u64)
  }

  pub fn label(self) -> &'static str {
    match self {
      Self::Hour => "1h",
      Self::ThreeHours => "3h",
      Self::HalfDay => "12h",
      Self::Day => "24h",
      Self::Week => "7d",
      Self::Month => "30d",
      Self::Quarter => "90d",
      Self::Year => "1y",
    }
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

  /// Step towards now. Reaching it returns to the moving period.
  pub fn newer(self, now: DateTime<Utc>, latest: Period) -> Self {
    let Self::Fixed { start, end } = self else {
      return self;
    };
    let step = (end - start) / 2;
    if end + step >= now {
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

  /// The period covered by the buckets between two chart positions, or `None`
  /// when the positions are the same: a click is not a zoom.
  pub fn zoom(self, from: usize, to: usize) -> Option<Selection> {
    if from == to {
      return None;
    }
    let buckets = self.buckets();
    let start = *buckets.get(from.min(to))?;
    let end = *buckets.get(from.max(to))? + self.bucket_ms;
    // Below ten rows a chart says nothing the tooltip did not.
    let end = end.max(start + 10 * MINUTE_MS);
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
}

impl Band {
  pub fn is_empty(&self) -> bool {
    self.average.iter().all(Option::is_none)
  }

  pub fn maximum(&self) -> Option<f32> {
    self
      .range
      .iter()
      .flatten()
      .map(|(_, max)| *max)
      .chain(self.average.iter().flatten().copied())
      .reduce(f32::max)
  }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct GpuHistory {
  pub usage: Band,
  pub temperature: Band,
  /// GiB.
  pub memory: Band,
}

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
  pub cpu: Band,
  pub memory: Band,
  pub cpu_temperature: Band,
  pub gpu: Option<GpuHistory>,
  pub processes: Vec<ProcessHistoryRow>,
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
      assert!((60..=200).contains(&buckets), "{period:?}: {buckets}");
    }
  }

  #[test]
  fn a_click_does_not_zoom_and_a_drag_works_in_both_directions() {
    let range = Selection::Latest(Period::Day).resolve(at(0));
    assert_eq!(range.zoom(5, 5), None);
    let forward = range.zoom(5, 20);
    assert!(forward.is_some());
    assert_eq!(forward, range.zoom(20, 5));
  }

  #[test]
  fn a_zoom_never_goes_below_the_recorded_resolution() {
    let range = Selection::Latest(Period::Hour).resolve(at(0));
    let zoomed = range.zoom(3, 4).unwrap().resolve(at(0));
    assert_eq!(zoomed.end - zoomed.start, Duration::minutes(10));
    assert_eq!(zoomed.bucket_ms, MINUTE_MS);
  }

  #[test]
  fn stepping_back_and_forward_returns_to_the_moving_period() {
    let latest = Selection::Latest(Period::Hour);
    let older = latest.older(at(0));
    assert!(matches!(older, Selection::Fixed { .. }));
    assert_eq!(older.newer(at(0), Period::Hour), latest);
    assert_eq!(latest.newer(at(0), Period::Hour), latest);
  }

  #[test]
  fn an_unrecorded_band_is_empty_and_has_no_maximum() {
    let band = Band {
      average: vec![None, None],
      range: vec![None, None],
    };
    assert!(band.is_empty());
    assert_eq!(band.maximum(), None);
  }
}
