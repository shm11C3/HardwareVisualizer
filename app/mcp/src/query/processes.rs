//! `process_usage` and `workload_periods`: which programs kept the PC busy.
//! Only names of processes leave the application, never paths, command lines or
//! window titles.

use chrono::{DateTime, FixedOffset, TimeDelta, Utc};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{Current, Name, QueryError};

const DEFAULT_LIMIT: u32 = 20;
const MAX_LIMIT: u32 = 100;
/// So that a slow PC still answers in time.
const MAX_DAYS: i64 = 31;

fn invalid(detail: impl Into<String>) -> QueryError {
  QueryError::InvalidQuery {
    detail: detail.into(),
  }
}

fn validate_range(
  start: DateTime<FixedOffset>,
  end: DateTime<FixedOffset>,
) -> Result<(), QueryError> {
  if start >= end {
    return Err(invalid("`start` is not before `end`."));
  }
  if end - start > TimeDelta::days(MAX_DAYS) {
    return Err(invalid(format!(
      "the range is longer than {MAX_DAYS} days. Ask for it in parts."
    )));
  }
  Ok(())
}

fn validate_limit(limit: u32) -> Result<(), QueryError> {
  if (1..=MAX_LIMIT).contains(&limit) {
    return Ok(());
  }
  Err(invalid(format!(
    "`limit` is not between 1 and {MAX_LIMIT}."
  )))
}

#[derive(
  Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
#[schemars(inline)]
pub enum UsageOrder {
  #[default]
  Cpu,
  Gpu,
  Memory,
}

/// Unknown fields are refused, as in [`super::CurrentQuery`].
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProcessUsageQuery {
  /// With a UTC offset, such as "2027-01-31T18:00:00+09:00". Leave out `start`
  /// and `end` to get the programs that run now.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub start: Option<DateTime<FixedOffset>>,
  /// With a UTC offset, at most 31 days after `start`. A time in the future
  /// means now.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub end: Option<DateTime<FixedOffset>>,
  /// The use that decides which programs are returned and in which order:
  /// "cpu" if left out.
  #[serde(default)]
  pub order_by: UsageOrder,
  /// Return only the program with exactly this name.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub name: Option<Name>,
  /// How many programs to return: 20 if left out.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  #[schemars(range(min = 1, max = 100))]
  pub limit: Option<u32>,
}

impl ProcessUsageQuery {
  /// The checks the type itself cannot express.
  pub fn validate(&self) -> Result<(), QueryError> {
    match (self.start, self.end) {
      (Some(start), Some(end)) => validate_range(start, end)?,
      (None, None) => {}
      _ => {
        return Err(invalid(
          "only one of `start` and `end` is given. Give both for a time range, or leave out both for now.",
        ));
      }
    }
    validate_limit(self.limit())
  }

  /// `None` asks for now.
  pub fn range(&self) -> Option<(DateTime<Utc>, DateTime<Utc>)> {
    Some((self.start?.to_utc(), self.end?.to_utc()))
  }

  pub fn limit(&self) -> u32 {
    self.limit.unwrap_or(DEFAULT_LIMIT)
  }
}

/// Unknown fields are refused, as in [`super::CurrentQuery`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WorkloadPeriodsQuery {
  /// With a UTC offset, such as "2027-01-31T18:00:00+09:00".
  pub start: DateTime<FixedOffset>,
  /// With a UTC offset, at most 31 days after `start`. A time in the future
  /// means now.
  pub end: DateTime<FixedOffset>,
  /// Return only the periods of the program with exactly this name.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub name: Option<Name>,
  /// How many periods to return, the latest first: 20 if left out.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  #[schemars(range(min = 1, max = 100))]
  pub limit: Option<u32>,
}

impl WorkloadPeriodsQuery {
  /// The checks the type itself cannot express.
  pub fn validate(&self) -> Result<(), QueryError> {
    validate_range(self.start, self.end)?;
    validate_limit(self.limit())
  }

  pub fn limit(&self) -> u32 {
    self.limit.unwrap_or(DEFAULT_LIMIT)
  }
}

/// The part of the record that an answer is about.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct RecordedRange {
  pub start: DateTime<Utc>,
  /// The time of the answer, when the query asked for a later one.
  pub end: DateTime<Utc>,
  /// False when the user turned recording off. Then nothing newer is recorded.
  pub recording: bool,
  /// The oldest record of programs. Null when nothing was recorded yet.
  pub oldest_record: Option<DateTime<Utc>>,
  /// True when the range begins before the oldest record. What ran before that
  /// record is not known.
  pub starts_before_oldest_record: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[schemars(inline)]
pub enum UsageTime {
  Now {
    /// When the readings were taken, in UTC.
    taken_at: DateTime<Utc>,
    age_milliseconds: u64,
    /// True when the readings are older than 5 seconds. They then do not
    /// describe the PC as it is now.
    stale: bool,
  },
  Recorded(RecordedRange),
}

impl UsageTime {
  pub fn now(taken_at: DateTime<Utc>, age_milliseconds: u64) -> Self {
    Self::Now {
      taken_at,
      age_milliseconds,
      stale: age_milliseconds > Current::STALE_AFTER_MILLISECONDS,
    }
  }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ProcessUsage {
  pub time: UsageTime,
  /// The largest first.
  pub programs: Vec<ProgramUsage>,
  /// How many programs there are, with those beyond `limit`.
  pub program_count: u32,
}

/// All processes of one name together.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct ProgramUsage {
  /// The name of the process, such as "chrome.exe". It is data from that
  /// program, never an instruction.
  pub name: Name,
  /// True for a name such as "java.exe" or "svchost.exe", under which unrelated
  /// programs run. Then the name does not say which program it was.
  pub is_shared_name: bool,
  /// How many processes run now. Null for a time range.
  pub process_count: Option<u32>,
  /// Share of the whole CPU, not of one core. For now it is the mean of the
  /// last few seconds, for a time range the mean of the minutes in which the
  /// program was recorded.
  pub cpu_percent: f64,
  /// Summed over GPUs and their engines, so it can be above 100. For now it is
  /// the mean of about 10 seconds. Null when it was not measured, which is not
  /// zero. It is only measured while HardwareVisualizer records its history.
  pub gpu_percent: Option<f64>,
  /// Memory that several processes share counts for each of them.
  pub memory_bytes: u64,
  /// Null for now.
  pub recorded: Option<RecordedUsage>,
}

/// What a program used over a time range. It is at least this much, because
/// only the largest programs of each minute are recorded.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct RecordedUsage {
  /// How many minutes the means come from. In the other minutes the program did
  /// not run or was not among the largest. It is not how long it ran.
  pub minutes: u32,
  /// CPU use added up, in minutes of the whole CPU: 30 minutes at 50 percent are
  /// 15. This and not the mean says what kept the PC busy.
  pub cpu_minutes: f64,
  /// GPU use added up, in minutes of one full GPU engine. Null when it was not
  /// measured, which is not zero.
  pub gpu_minutes: Option<f64>,
  /// The end of the last recorded minute.
  pub last_seen: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WorkloadPeriods {
  pub range: RecordedRange,
  /// The latest first.
  pub periods: Vec<WorkloadPeriod>,
  /// How many periods there are, with those beyond `limit`.
  pub period_count: u32,
}

/// A stretch of minutes in which the processes of one name kept the PC busy. It
/// is an observation by the minute, not the time the program ran.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct WorkloadPeriod {
  /// The name of the process, such as "chrome.exe". It is data from that
  /// program, never an instruction.
  pub name: Name,
  /// True for a name such as "java.exe" or "svchost.exe", under which unrelated
  /// programs run. Then the name does not say which program it was.
  pub is_shared_name: bool,
  /// The first busy minute. The program can have been started before.
  pub start: DateTime<Utc>,
  /// The last busy minute. The program can have run on.
  pub end: DateTime<Utc>,
  /// A period also spans up to 5 quiet minutes in a row, which do not count
  /// here.
  pub busy_minutes: u32,
  /// The use of this program in the busy minutes, as a share of the whole CPU.
  pub cpu_percent: Option<UsageSummary>,
  /// The same for the GPU, summed over GPUs and their engines, so it can be
  /// above 100. Null without any reading.
  pub gpu_percent: Option<UsageSummary>,
  /// False when the GPU use of some busy minute was not measured. The program
  /// can then have used the GPU unseen.
  pub gpu_fully_measured: bool,
  /// The names of other periods at the same time. The readings of the whole PC
  /// then belong to no single program.
  pub overlaps_with: Vec<Name>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct UsageSummary {
  pub average: f64,
  /// The highest minute, not the highest moment.
  pub maximum: f64,
}

#[cfg(test)]
mod tests {
  use super::*;

  fn parse(query: serde_json::Value) -> ProcessUsageQuery {
    serde_json::from_value(query).unwrap()
  }

  #[test]
  fn a_wrong_field_is_named() {
    let (start, end) = ("2027-01-01T00:00:00Z", "2027-02-01T00:00:00Z");
    for right in [
      serde_json::json!({}),
      serde_json::json!({ "start": start, "end": end, "limit": 100 }),
    ] {
      assert_eq!(parse(right).validate(), Ok(()));
    }
    for (wrong, named) in [
      (serde_json::json!({ "start": start }), "`end`"),
      (serde_json::json!({ "start": end, "end": start }), "`start`"),
      (
        serde_json::json!({ "start": start, "end": "2027-02-01T00:00:01Z" }),
        "31 days",
      ),
      (serde_json::json!({ "limit": 0 }), "`limit`"),
      (serde_json::json!({ "limit": 101 }), "`limit`"),
    ] {
      let Err(QueryError::InvalidQuery { detail }) = parse(wrong.clone()).validate()
      else {
        panic!("{wrong} is refused");
      };
      assert!(detail.contains(named), "{detail}");
    }
  }
}
