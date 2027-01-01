//! The shapes the archive series answer with, and the grid of their buckets.

use chrono::{DateTime, SecondsFormat, Utc};
use std::fmt;

const MAX_ARCHIVE_SERIES_POINTS: i64 = 10_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ArchiveAggregation {
  Avg,
  Max,
  Min,
}

impl ArchiveAggregation {
  pub(crate) fn sql(self) -> &'static str {
    match self {
      Self::Avg => "AVG",
      Self::Max => "MAX",
      Self::Min => "MIN",
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArchiveBucketTimestamp {
  Start,
  End,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ArchiveSeriesPoint {
  pub timestamp: i64,
  pub value: Option<f64>,
  /// The readings behind the value.
  pub value_count: i64,
  /// The recorded minutes behind the value. Fewer than the readings when GPUs of
  /// the same name were recorded side by side: the archive has only their name.
  pub minute_count: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArchiveSeriesError {
  InvalidTimeRange,
  InvalidBucketWidth,
  TooManyPoints { requested: i64, maximum: i64 },
}

impl fmt::Display for ArchiveSeriesError {
  fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::InvalidTimeRange => {
        write!(formatter, "archive series start must not exceed end")
      }
      Self::InvalidBucketWidth => {
        write!(formatter, "archive series bucket width must be positive")
      }
      Self::TooManyPoints { requested, maximum } => write!(
        formatter,
        "archive series would contain {requested} points; maximum is {maximum}"
      ),
    }
  }
}

impl std::error::Error for ArchiveSeriesError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DataArchiveColumn {
  CpuAvg,
  CpuMax,
  CpuMin,
  CpuTemperatureAvg,
  CpuTemperatureMax,
  CpuTemperatureMin,
  CpuPowerAvg,
  CpuPowerMax,
  CpuPowerMin,
  GpuPowerAvg,
  GpuPowerMax,
  GpuPowerMin,
  AnePowerAvg,
  AnePowerMax,
  AnePowerMin,
  PackagePowerAvg,
  PackagePowerMax,
  PackagePowerMin,
  RamAvg,
  RamMax,
  RamMin,
}

impl DataArchiveColumn {
  pub(crate) fn sql(self) -> &'static str {
    match self {
      Self::CpuAvg => "cpu_avg",
      Self::CpuMax => "cpu_max",
      Self::CpuMin => "cpu_min",
      Self::CpuTemperatureAvg => "cpu_temperature_avg",
      Self::CpuTemperatureMax => "cpu_temperature_max",
      Self::CpuTemperatureMin => "cpu_temperature_min",
      Self::CpuPowerAvg => "cpu_power_avg",
      Self::CpuPowerMax => "cpu_power_max",
      Self::CpuPowerMin => "cpu_power_min",
      Self::GpuPowerAvg => "gpu_power_avg",
      Self::GpuPowerMax => "gpu_power_max",
      Self::GpuPowerMin => "gpu_power_min",
      Self::AnePowerAvg => "ane_power_avg",
      Self::AnePowerMax => "ane_power_max",
      Self::AnePowerMin => "ane_power_min",
      Self::PackagePowerAvg => "package_power_avg",
      Self::PackagePowerMax => "package_power_max",
      Self::PackagePowerMin => "package_power_min",
      Self::RamAvg => "ram_avg",
      Self::RamMax => "ram_max",
      Self::RamMin => "ram_min",
    }
  }

  pub(crate) fn aggregation(self) -> ArchiveAggregation {
    match self {
      Self::CpuAvg
      | Self::CpuTemperatureAvg
      | Self::CpuPowerAvg
      | Self::GpuPowerAvg
      | Self::AnePowerAvg
      | Self::PackagePowerAvg
      | Self::RamAvg => ArchiveAggregation::Avg,
      Self::CpuMax
      | Self::CpuTemperatureMax
      | Self::CpuPowerMax
      | Self::GpuPowerMax
      | Self::AnePowerMax
      | Self::PackagePowerMax
      | Self::RamMax => ArchiveAggregation::Max,
      Self::CpuMin
      | Self::CpuTemperatureMin
      | Self::CpuPowerMin
      | Self::GpuPowerMin
      | Self::AnePowerMin
      | Self::PackagePowerMin
      | Self::RamMin => ArchiveAggregation::Min,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GpuArchiveColumn {
  UsageAvg,
  UsageMax,
  UsageMin,
  TemperatureAvg,
  TemperatureMax,
  TemperatureMin,
  DedicatedMemoryAvg,
  DedicatedMemoryMax,
  DedicatedMemoryMin,
  CoreClockAvg,
  CoreClockMax,
  CoreClockMin,
  MemoryClockAvg,
  MemoryClockMax,
  MemoryClockMin,
}

impl GpuArchiveColumn {
  pub(crate) fn sql(self) -> &'static str {
    match self {
      Self::UsageAvg => "usage_avg",
      Self::UsageMax => "usage_max",
      Self::UsageMin => "usage_min",
      Self::TemperatureAvg => "temperature_avg",
      Self::TemperatureMax => "temperature_max",
      Self::TemperatureMin => "temperature_min",
      Self::DedicatedMemoryAvg => "dedicated_memory_avg",
      Self::DedicatedMemoryMax => "dedicated_memory_max",
      Self::DedicatedMemoryMin => "dedicated_memory_min",
      Self::CoreClockAvg => "core_clock_avg",
      Self::CoreClockMax => "core_clock_max",
      Self::CoreClockMin => "core_clock_min",
      Self::MemoryClockAvg => "memory_clock_avg",
      Self::MemoryClockMax => "memory_clock_max",
      Self::MemoryClockMin => "memory_clock_min",
    }
  }

  pub(crate) fn aggregation(self) -> ArchiveAggregation {
    match self {
      Self::UsageAvg
      | Self::TemperatureAvg
      | Self::DedicatedMemoryAvg
      | Self::CoreClockAvg
      | Self::MemoryClockAvg => ArchiveAggregation::Avg,
      Self::UsageMax
      | Self::TemperatureMax
      | Self::DedicatedMemoryMax
      | Self::CoreClockMax
      | Self::MemoryClockMax => ArchiveAggregation::Max,
      Self::UsageMin
      | Self::TemperatureMin
      | Self::DedicatedMemoryMin
      | Self::CoreClockMin
      | Self::MemoryClockMin => ArchiveAggregation::Min,
    }
  }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct AggregatedArchiveBucket {
  pub(crate) timestamp: i64,
  pub(crate) value: Option<f64>,
  pub(crate) value_count: i64,
  pub(crate) minute_count: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProcessStatRecord {
  pub pid: i64,
  pub process_name: String,
  pub avg_cpu_usage: f64,
  pub avg_memory_usage: f64,
  pub total_execution_sec: i64,
  pub latest_timestamp: String,
}

/// One Process's GPU usage over a range, from `PROCESS_GPU_STATS` (ADR 0030). Grouped by the recorded
/// `(pid, process_name)` tuple, the same Process identity as
/// [`ProcessStatRecord`].
#[derive(Debug, Clone, PartialEq)]
pub struct ProcessGpuStatRecord {
  pub pid: i64,
  pub process_name: String,
  /// Time-weighted by coverage: `SUM(gpu_usage * covered_seconds) /
  /// SUM(covered_seconds)`, in percent summed across GPUs and engines.
  pub avg_gpu_usage: f64,
  /// Seconds of the range the GPU readings covered.
  pub covered_seconds: f64,
}

/// A range's [`ProcessGpuStatRecord`]s and when GPU usage began to be
/// recorded at all, so a view can tell "no GPU use in this range" from "not
/// recorded yet then".
#[derive(Debug, Clone, PartialEq)]
pub struct ProcessGpuStats {
  pub records: Vec<ProcessGpuStatRecord>,
  /// The earliest stored timestamp text in the whole table, or `None` while
  /// it holds no row.
  pub recorded_since: Option<String>,
}

/// One fan's bucketed RPM series over the requested range (#2022).
///
/// A separate result type from a bare `Vec<ArchiveSeriesPoint>` because
/// `FAN_ARCHIVE` is row-per-fan: how many series a machine has is
/// configuration-dependent, so the query answers with the sources it
/// actually found rather than with a fixed set the caller names.
#[derive(Debug, Clone, PartialEq)]
pub struct FanArchiveSeries {
  pub source: String,
  pub points: Vec<ArchiveSeriesPoint>,
}

/// One bucket of the Cooling Insight ambient lane (#2046).
#[derive(Debug, Clone, PartialEq)]
pub struct AmbientArchiveBucket {
  pub timestamp: i64,
  /// Mean of the bucket's per-minute ambient values, each itself the mean
  /// across that minute's sources. `None` when no minute in the bucket
  /// carried an ambient row - never a measured 0 degC.
  pub ambient_avg: Option<f64>,
  /// Mean of the per-minute thermal deltas (CPU package temperature minus
  /// that minute's ambient value), over the minutes carrying *both*
  /// readings. `None` when the bucket has no paired minute - a present
  /// `ambient_avg` beside a `None` here is how a stretch of ambient-only
  /// history reports itself.
  pub delta_avg: Option<f64>,
}

/// The ambient lane of one Cooling Insight timeline range (#2046).
///
/// A struct rather than a bare `Vec<AmbientArchiveBucket>` for the same
/// reason [`FanArchiveSeries`] is one: `AMBIENT_ARCHIVE` is row-per-source,
/// so which labels contributed is configuration-dependent and only known
/// once the rows come back. The lane names them so the tooltip can say
/// whose air it is showing.
#[derive(Debug, Clone, PartialEq)]
pub struct AmbientArchiveSeries {
  /// The distinct Sensor Source Labels that contributed to this window,
  /// sorted. Empty when the window holds no ambient row at all - exactly
  /// what the lane's capability gate reads.
  pub sources: Vec<String>,
  pub buckets: Vec<AmbientArchiveBucket>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct AggregatedAmbientBucket {
  pub(crate) timestamp: i64,
  pub(crate) ambient_avg: Option<f64>,
  pub(crate) delta_avg: Option<f64>,
  pub(crate) minute_count: i64,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct ArchiveSeriesBounds {
  first: i64,
  last: i64,
  end: i64,
  width: i64,
  bucket_timestamp: ArchiveBucketTimestamp,
  point_count: i64,
}

impl ArchiveSeriesBounds {
  pub(crate) fn new(
    start: &DateTime<Utc>,
    end: &DateTime<Utc>,
    width: i64,
    bucket_timestamp: ArchiveBucketTimestamp,
  ) -> Result<Self, ArchiveSeriesError> {
    if width <= 0 {
      return Err(ArchiveSeriesError::InvalidBucketWidth);
    }

    let start = start.timestamp_millis();
    let end = end.timestamp_millis();
    if start > end {
      return Err(ArchiveSeriesError::InvalidTimeRange);
    }

    let overflow_error = || ArchiveSeriesError::TooManyPoints {
      requested: MAX_ARCHIVE_SERIES_POINTS + 1,
      maximum: MAX_ARCHIVE_SERIES_POINTS,
    };
    let (first, last) = match bucket_timestamp {
      ArchiveBucketTimestamp::Start => (
        floor_to_bucket(start, width).ok_or_else(overflow_error)?,
        floor_to_bucket(end, width).ok_or_else(overflow_error)?,
      ),
      ArchiveBucketTimestamp::End => (
        ceil_to_bucket(start, width).ok_or_else(overflow_error)?,
        ceil_to_bucket(end, width).ok_or_else(overflow_error)?,
      ),
    };
    let point_count = last
      .checked_sub(first)
      .and_then(|span| span.checked_div(width))
      .and_then(|count| count.checked_add(1))
      .ok_or_else(overflow_error)?;
    if point_count > MAX_ARCHIVE_SERIES_POINTS {
      return Err(ArchiveSeriesError::TooManyPoints {
        requested: point_count,
        maximum: MAX_ARCHIVE_SERIES_POINTS,
      });
    }

    Ok(Self {
      first,
      last,
      end,
      width,
      bucket_timestamp,
      point_count,
    })
  }
}

fn floor_to_bucket(timestamp: i64, width: i64) -> Option<i64> {
  timestamp.div_euclid(width).checked_mul(width)
}

fn ceil_to_bucket(timestamp: i64, width: i64) -> Option<i64> {
  let floor = floor_to_bucket(timestamp, width)?;
  if floor == timestamp {
    Some(floor)
  } else {
    floor.checked_add(width)
  }
}

/// The exact bound spelling every range query binds. The range rule is a byte
/// comparison, so the spelling is part of it.
pub(crate) fn format_datetime(datetime: &DateTime<Utc>) -> String {
  datetime.to_rfc3339_opts(SecondsFormat::Millis, true)
}

pub(crate) fn fill_archive_series(
  rows: Vec<AggregatedArchiveBucket>,
  bounds: ArchiveSeriesBounds,
) -> Vec<ArchiveSeriesPoint> {
  let mut rows = rows.into_iter().peekable();
  let mut series = Vec::with_capacity(bounds.point_count as usize);
  let mut timestamp = bounds.first;

  while timestamp <= bounds.last {
    while rows.peek().is_some_and(|row| row.timestamp < timestamp) {
      rows.next();
    }

    let row = if rows.peek().is_some_and(|row| row.timestamp == timestamp) {
      rows.next()
    } else {
      None
    };
    let should_include = match bounds.bucket_timestamp {
      ArchiveBucketTimestamp::Start => true,
      ArchiveBucketTimestamp::End => {
        timestamp <= bounds.end || row.as_ref().is_some_and(|row| row.value_count > 0)
      }
    };

    if should_include {
      series.push(ArchiveSeriesPoint {
        timestamp,
        value_count: row.as_ref().map_or(0, |row| row.value_count),
        minute_count: row.as_ref().map_or(0, |row| row.minute_count),
        value: row.and_then(|row| row.value),
      });
    }

    if timestamp == bounds.last {
      break;
    }
    timestamp = timestamp.saturating_add(bounds.width);
  }

  series
}

/// [`fill_archive_series`] for the ambient lane (#2046).
///
/// A separate walk rather than a generic one because the bucket carries
/// two correlated readings instead of a single value, but the gap
/// convention is deliberately identical: a bucket nobody recorded comes
/// back absent on both readings, so the lane breaks where the other lanes
/// break instead of drawing a line through air nobody measured.
pub(crate) fn fill_ambient_archive_series(
  rows: Vec<AggregatedAmbientBucket>,
  bounds: ArchiveSeriesBounds,
) -> Vec<AmbientArchiveBucket> {
  let mut rows = rows.into_iter().peekable();
  let mut series = Vec::with_capacity(bounds.point_count as usize);
  let mut timestamp = bounds.first;

  while timestamp <= bounds.last {
    while rows.peek().is_some_and(|row| row.timestamp < timestamp) {
      rows.next();
    }

    let row = if rows.peek().is_some_and(|row| row.timestamp == timestamp) {
      rows.next()
    } else {
      None
    };
    let should_include = match bounds.bucket_timestamp {
      ArchiveBucketTimestamp::Start => true,
      ArchiveBucketTimestamp::End => {
        timestamp <= bounds.end || row.as_ref().is_some_and(|row| row.minute_count > 0)
      }
    };

    if should_include {
      series.push(AmbientArchiveBucket {
        timestamp,
        ambient_avg: row.as_ref().and_then(|row| row.ambient_avg),
        delta_avg: row.and_then(|row| row.delta_avg),
      });
    }

    if timestamp == bounds.last {
      break;
    }
    timestamp = timestamp.saturating_add(bounds.width);
  }

  series
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::database::test_database::utc;

  #[test]
  fn a_range_with_too_many_points_is_refused() {
    let month = (utc("2026-06-01T00:00:00Z"), utc("2026-07-01T00:00:00Z"));
    let extreme = (DateTime::<Utc>::MIN_UTC, DateTime::<Utc>::MAX_UTC);
    for (start, end) in [month, extreme] {
      for bucket_timestamp in [ArchiveBucketTimestamp::Start, ArchiveBucketTimestamp::End]
      {
        let refused = ArchiveSeriesBounds::new(&start, &end, 1, bucket_timestamp);
        assert!(matches!(
          refused,
          Err(ArchiveSeriesError::TooManyPoints { .. })
        ));
      }
    }
  }
}
