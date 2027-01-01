//! `metric_history`: what the archive recorded, one row per minute at most.

use chrono::{DateTime, FixedOffset, Utc};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{Metric, Name, QueryError, Unit};

/// What a client has to know before it asks for the history.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct HistoryCapability {
  /// False when the history cannot be read, for example because its file is
  /// damaged. HardwareVisualizer shows the reason.
  pub available: bool,
  /// False when the user turned recording off. What was recorded before stays.
  pub recording: bool,
  /// Null when nothing was recorded yet, or the history cannot be read.
  pub oldest_record: Option<DateTime<Utc>>,
  pub max_points: u32,
  pub max_series: u32,
}

/// Unknown fields are refused, as in [`super::CurrentQuery`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HistoryQuery {
  /// Only metrics whose `has_history` in get_capabilities is true. A metric has
  /// one series for each GPU or fan, and one answer has at most 8 series.
  #[schemars(length(min = 1, max = 8))]
  pub metrics: Vec<Metric>,
  /// With a UTC offset, such as "2027-01-31T18:00:00+09:00".
  pub start: DateTime<FixedOffset>,
  /// With a UTC offset. A time in the future means now.
  pub end: DateTime<FixedOffset>,
  /// How many points each series should have: 120 if left out. There are fewer
  /// when a point would be shorter than one minute, and there can be one more.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  #[schemars(range(min = 1, max = 1000))]
  pub points: Option<u32>,
  /// Return only the GPUs and fans with exactly this name, and leave out the
  /// metrics that are only recorded for others. Metrics of the whole PC are not
  /// affected.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub device: Option<Name>,
}

impl HistoryQuery {
  pub const DEFAULT_POINTS: u32 = 120;
  pub const MAX_POINTS: u32 = 1_000;
  pub const MAX_SERIES: usize = 8;

  /// The checks the type itself cannot express.
  pub fn validate(&self) -> Result<(), QueryError> {
    let invalid = |detail: String| Err(QueryError::InvalidQuery { detail });
    if self.metrics.is_empty() {
      return invalid("`metrics` is empty. Name at least one metric.".into());
    }
    if self.metrics.len() > Self::MAX_SERIES {
      let most = Self::MAX_SERIES;
      return invalid(format!("`metrics` has more than {most} metrics."));
    }
    for (place, metric) in self.metrics.iter().enumerate() {
      if !metric.has_history() {
        let name = metric.name();
        return invalid(format!("`metrics` has {name}, which is not recorded."));
      }
      if self.metrics[..place].contains(metric) {
        let name = metric.name();
        return invalid(format!("`metrics` has {name} twice."));
      }
    }
    if self.start >= self.end {
      return invalid("`start` is not before `end`.".into());
    }
    if !(1..=Self::MAX_POINTS).contains(&self.points()) {
      let most = Self::MAX_POINTS;
      return invalid(format!("`points` is not between 1 and {most}."));
    }
    Ok(())
  }

  pub fn points(&self) -> u32 {
    self.points.unwrap_or(Self::DEFAULT_POINTS)
  }

  /// Whether the GPU or fan `name` is asked for.
  pub fn wants_device(&self, name: &Name) -> bool {
    self.device.as_ref().is_none_or(|device| device == name)
  }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct History {
  pub start: DateTime<Utc>,
  /// The time of the answer, when the query asked for a later one.
  pub end: DateTime<Utc>,
  /// How much time one point covers. At least 1, because nothing finer is
  /// recorded.
  pub minutes_per_point: u32,
  /// False when the user turned recording off. Then nothing newer is recorded.
  pub recording: bool,
  /// Null when nothing was recorded yet.
  pub oldest_record: Option<DateTime<Utc>>,
  /// True when the range begins before the oldest record. What the PC did
  /// before that record is not known.
  pub starts_before_oldest_record: bool,
  pub series: Vec<Series>,
  /// The requested metrics without any record in this range. It does not say
  /// that the PC cannot report them.
  pub metrics_without_records: Vec<Metric>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct Series {
  pub metric: Metric,
  pub unit: Unit,
  /// What was measured.
  pub subject: HistorySubject,
  /// Without gaps in time. Where nothing was recorded, `recorded_minutes` is 0
  /// and the values are null.
  pub points: Vec<Point>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[schemars(inline)]
pub enum HistorySubject {
  /// The whole PC.
  Machine,
  /// The history knows GPUs only by their name. If the PC has several with this
  /// name, their readings are combined and cannot be told apart.
  Gpu {
    name: Name,
  },
  Fan {
    name: Name,
  },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct Point {
  /// When the time of this point begins, in UTC. For the first point it can be
  /// before the start of the range, but only records within the range count.
  pub start: DateTime<Utc>,
  /// The mean of the recorded minutes.
  pub average: Option<f64>,
  /// Lowest reading. Always null for fans, which have only averages.
  pub minimum: Option<f64>,
  /// Highest reading. Always null for fans, which have only averages.
  pub maximum: Option<f64>,
  /// How many minutes the values come from. Compare it with
  /// `minutes_per_point` before drawing conclusions from a point.
  pub recorded_minutes: u32,
}

#[cfg(test)]
mod tests {
  use super::*;

  fn query() -> HistoryQuery {
    HistoryQuery {
      metrics: vec![Metric::CpuUsage],
      start: "2027-01-31T18:00:00+09:00".parse().unwrap(),
      end: "2027-01-31T10:00:00Z".parse().unwrap(),
      points: None,
      device: None,
    }
  }

  #[test]
  fn a_wrong_field_is_named() {
    assert_eq!(query().validate(), Ok(()));
    let wrong = [
      (
        HistoryQuery {
          metrics: vec![],
          ..query()
        },
        "`metrics`",
      ),
      (
        HistoryQuery {
          metrics: vec![Metric::GpuFanLevel],
          ..query()
        },
        "gpu.fan.level",
      ),
      (
        HistoryQuery {
          metrics: vec![Metric::CpuUsage; 2],
          ..query()
        },
        "cpu.usage twice",
      ),
      (
        HistoryQuery {
          metrics: Metric::ALL[..9].into(),
          ..query()
        },
        "more than 8",
      ),
      (
        HistoryQuery {
          start: query().end,
          ..query()
        },
        "`start`",
      ),
      (
        HistoryQuery {
          points: Some(0),
          ..query()
        },
        "`points`",
      ),
      (
        HistoryQuery {
          points: Some(1_001),
          ..query()
        },
        "`points`",
      ),
    ];
    for (query, named) in wrong {
      let Err(QueryError::InvalidQuery { detail }) = query.validate() else {
        panic!("{query:?} is refused");
      };
      assert!(detail.contains(named), "{detail}");
    }
  }

  /// Elsewhere it is the power of each GPU, which is not recorded.
  #[test]
  fn the_gpu_power_has_a_history_only_on_macos() {
    let query = HistoryQuery {
      metrics: vec![Metric::GpuPower],
      ..query()
    };
    assert_eq!(query.validate().is_ok(), cfg!(target_os = "macos"));
  }

  #[test]
  fn a_time_without_an_offset_is_refused() {
    let parse = |start: &str| {
      serde_json::from_value::<HistoryQuery>(serde_json::json!({
        "metrics": ["cpu.usage"],
        "start": start,
        "end": "2027-01-31T10:00:00Z",
      }))
    };
    assert!(parse("2027-01-31T09:00:00+09:00").is_ok());
    assert!(parse("2027-01-31T09:00:00").is_err());
  }
}
