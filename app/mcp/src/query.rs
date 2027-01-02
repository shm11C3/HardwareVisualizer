//! HardvizAPI: the queries the running application answers and their results.
//!
//! Doc comments on fields become descriptions in the JSON Schema an AI client
//! reads, so they are written for that reader.

mod cooling;
mod history;
mod processes;

use std::borrow::Cow;
use std::future::Future;

use chrono::{DateTime, Utc};
use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::{Deserialize, Serialize};

pub use cooling::{
  CoolingComparison, CoolingInsight, CoolingLimit, CoolingReading, CoolingResult,
  CoolingVerdict, CoolingWindow,
};
pub use history::{
  History, HistoryCapability, HistoryQuery, HistorySubject, Point, Series,
};
pub use processes::{
  ProcessUsage, ProcessUsageQuery, ProgramUsage, RecordedRange, RecordedUsage,
  UsageOrder, UsageSummary, UsageTime, WorkloadPeriod, WorkloadPeriods,
  WorkloadPeriodsQuery,
};

/// Answers the queries. The application implements it over Core's data; the
/// MCP server only calls it.
pub trait QueryService: Send + Sync + 'static {
  /// Comes before each query, with the name the AI client gives itself. Any
  /// program can claim any name, so it is only for showing.
  fn asked_by(&self, _client: Option<&Name>) {}

  fn capabilities(&self)
  -> impl Future<Output = Result<Capabilities, QueryError>> + Send;

  fn inventory(&self) -> impl Future<Output = Result<Inventory, QueryError>> + Send;

  fn current(
    &self,
    query: CurrentQuery,
  ) -> impl Future<Output = Result<Current, QueryError>> + Send;

  fn metric_history(
    &self,
    query: HistoryQuery,
  ) -> impl Future<Output = Result<History, QueryError>> + Send;

  fn process_usage(
    &self,
    query: ProcessUsageQuery,
  ) -> impl Future<Output = Result<ProcessUsage, QueryError>> + Send;

  fn workload_periods(
    &self,
    query: WorkloadPeriodsQuery,
  ) -> impl Future<Output = Result<WorkloadPeriods, QueryError>> + Send;

  fn cooling_insight(
    &self,
  ) -> impl Future<Output = Result<CoolingInsight, QueryError>> + Send;
}

/// Why a query has no answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "code", rename_all = "snake_case")]
pub enum QueryError {
  /// No endpoint: the application is not running or External Access is off.
  AppUnavailable,
  /// The two ends are different builds, usually because the application was
  /// updated while the MCP server kept running.
  IncompatibleVersion,
  /// The application is starting and has no snapshot yet.
  NotReady,
  InvalidQuery {
    detail: String,
  },
  /// The database is closed, converting or failed.
  HistoryUnavailable,
  /// Too many queries at once.
  Busy,
  Timeout,
  /// The cause is in the application's log, never in the answer.
  Internal,
}

impl QueryError {
  pub fn code(&self) -> &'static str {
    match self {
      Self::AppUnavailable => "app_unavailable",
      Self::IncompatibleVersion => "incompatible_version",
      Self::NotReady => "not_ready",
      Self::InvalidQuery { .. } => "invalid_query",
      Self::HistoryUnavailable => "history_unavailable",
      Self::Busy => "busy",
      Self::Timeout => "timeout",
      Self::Internal => "internal",
    }
  }

  /// A sentence the user can act on.
  pub fn message(&self) -> Cow<'static, str> {
    match self {
      Self::AppUnavailable => "HardwareVisualizer is not running, or MCP is turned off in its settings. Start HardwareVisualizer and turn on MCP. Close to Tray keeps it running after its window is closed.".into(),
      Self::IncompatibleVersion => "HardwareVisualizer was updated while this AI client was running. Restart the AI client.".into(),
      Self::NotReady => "HardwareVisualizer is still starting and has no readings yet. Try again in a few seconds.".into(),
      Self::InvalidQuery { detail } => format!("The query is not valid: {detail}").into(),
      Self::HistoryUnavailable => "HardwareVisualizer cannot read its recorded history now. This does not mean that nothing was recorded. The Insights screen of HardwareVisualizer shows more.".into(),
      Self::Busy => "HardwareVisualizer is answering too many queries. Try again in a few seconds.".into(),
      Self::Timeout => "HardwareVisualizer took too long to answer. Try again.".into(),
      Self::Internal => "HardwareVisualizer could not answer. Its log file has the details.".into(),
    }
  }
}

/// A name reported by hardware, a driver or another program: at most 128
/// characters and no control characters, however it was created.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "String")]
pub struct Name(String);

impl Name {
  const MAX_CHARS: usize = 128;

  pub fn new(raw: &str) -> Self {
    Self(
      raw
        .chars()
        .filter(|c| !c.is_control())
        .take(Self::MAX_CHARS)
        .collect(),
    )
  }

  pub fn as_str(&self) -> &str {
    &self.0
  }
}

impl From<String> for Name {
  fn from(raw: String) -> Self {
    Self::new(&raw)
  }
}

impl JsonSchema for Name {
  fn inline_schema() -> bool {
    true
  }

  fn schema_name() -> Cow<'static, str> {
    "Name".into()
  }

  fn json_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({ "type": "string", "maxLength": Self::MAX_CHARS })
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub enum Metric {
  #[serde(rename = "cpu.usage")]
  CpuUsage,
  #[serde(rename = "cpu.temperature")]
  CpuTemperature,
  #[serde(rename = "cpu.power")]
  CpuPower,
  #[serde(rename = "memory.usage")]
  MemoryUsage,
  #[serde(rename = "gpu.usage")]
  GpuUsage,
  #[serde(rename = "gpu.temperature")]
  GpuTemperature,
  #[serde(rename = "gpu.power")]
  GpuPower,
  #[serde(rename = "gpu.memory.dedicated")]
  GpuMemoryDedicated,
  #[serde(rename = "gpu.clock.core")]
  GpuClockCore,
  #[serde(rename = "gpu.clock.memory")]
  GpuClockMemory,
  #[serde(rename = "gpu.clock.limits")]
  GpuClockLimits,
  #[serde(rename = "gpu.fan.level")]
  GpuFanLevel,
  #[serde(rename = "ane.power")]
  AnePower,
  #[serde(rename = "package.power")]
  PackagePower,
  #[serde(rename = "motherboard.temperature")]
  MotherboardTemperature,
  #[serde(rename = "motherboard.fan")]
  MotherboardFan,
}

impl Metric {
  pub const ALL: [Self; 16] = [
    Self::CpuUsage,
    Self::CpuTemperature,
    Self::CpuPower,
    Self::MemoryUsage,
    Self::GpuUsage,
    Self::GpuTemperature,
    Self::GpuPower,
    Self::GpuMemoryDedicated,
    Self::GpuClockCore,
    Self::GpuClockMemory,
    Self::GpuClockLimits,
    Self::GpuFanLevel,
    Self::AnePower,
    Self::PackagePower,
    Self::MotherboardTemperature,
    Self::MotherboardFan,
  ];

  /// The unit and what a client has to know to read the value correctly.
  #[rustfmt::skip]
  fn definition(self) -> (Unit, &'static str) {
    match self {
      Self::CpuUsage => (Unit::Percent, "Use of all CPU cores together."),
      Self::CpuTemperature => (Unit::Celsius, "The CPU's main temperature. On Windows it can be up to 5 seconds older than the snapshot."),
      Self::CpuPower => (Unit::Watt, "Power of the CPU. On Windows it can be up to 5 seconds older than the snapshot."),
      Self::MemoryUsage => (Unit::Percent, "Physical memory in use."),
      Self::GpuUsage => (Unit::Percent, "Use of one GPU."),
      Self::GpuTemperature => (Unit::Celsius, "Temperature of one GPU."),
      Self::GpuPower => (Unit::Watt, "Power of one GPU and its board. On macOS it is the GPU power of the whole PC, and only there it is recorded."),
      Self::GpuMemoryDedicated => (Unit::Byte, "Dedicated memory in use on one GPU."),
      Self::GpuClockCore => (Unit::Megahertz, "Core clock of one GPU."),
      Self::GpuClockMemory => (Unit::Megahertz, "Memory clock of one GPU."),
      Self::GpuClockLimits => (Unit::ReasonList, "Why the driver holds the clocks of one GPU down now. An empty list means that nothing limits them."),
      Self::GpuFanLevel => (Unit::Percent, "Level of the fastest fan of one GPU, not a speed. 0 means that it stands still. It can go above 100."),
      Self::AnePower => (Unit::Watt, "Power of the Apple Neural Engine."),
      Self::PackagePower => (Unit::Watt, "Sum of the CPU, GPU and Apple Neural Engine power. It is not a CPU package sensor."),
      Self::MotherboardTemperature => (Unit::Celsius, "One motherboard temperature sensor. On Windows it can be up to 5 seconds older than the snapshot."),
      Self::MotherboardFan => (Unit::Rpm, "One motherboard fan connector. On Windows it can be up to 5 seconds older than the snapshot."),
    }
  }

  /// Whether its readings are recorded on this system.
  pub fn has_history(self) -> bool {
    match self {
      // Only the GPU power of the whole PC is recorded.
      Self::GpuPower => cfg!(target_os = "macos"),
      Self::GpuClockLimits | Self::GpuFanLevel | Self::MotherboardTemperature => false,
      _ => true,
    }
  }

  /// As clients write it.
  fn name(self) -> String {
    let name = serde_json::to_value(self).ok();
    let name = name.as_ref().and_then(|name| name.as_str());
    name.unwrap_or_default().to_owned()
  }

  pub fn unit(self) -> Unit {
    self.definition().0
  }

  pub fn description(self) -> &'static str {
    self.definition().1
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(inline)]
pub enum Unit {
  Percent,
  Celsius,
  Watt,
  Byte,
  Megahertz,
  Rpm,
  ReasonList,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Capabilities {
  /// Version of the running HardwareVisualizer.
  pub app_version: String,
  pub platform: Platform,
  /// IANA name of the PC's time zone, such as "Asia/Tokyo". Use it to work out
  /// local days. Null when it cannot be read.
  pub time_zone: Option<String>,
  pub metrics: Vec<MetricCapability>,
  pub history: HistoryCapability,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(inline)]
pub enum Platform {
  Windows,
  Macos,
  Linux,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MetricCapability {
  pub metric: Metric,
  pub unit: Unit,
  pub description: Cow<'static, str>,
  /// "unknown" means that HardwareVisualizer cannot tell whether this PC
  /// supports the metric. Do not report it as unsupported.
  pub support: Support,
  /// Whether get_metric_history knows this metric.
  pub has_history: bool,
}

impl MetricCapability {
  pub fn new(metric: Metric, support: Support) -> Self {
    Self {
      metric,
      unit: metric.unit(),
      description: metric.description().into(),
      support,
      has_history: metric.has_history(),
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(inline)]
pub enum Support {
  Supported,
  Unsupported,
  Unknown,
}

/// A null field was not reported by the PC. It does not mean zero or absent.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Inventory {
  pub cpu: Option<Cpu>,
  pub memory: Option<Memory>,
  /// Null when they could not be read, empty when there are none.
  pub gpus: Option<Vec<Gpu>>,
  pub motherboard: Option<Motherboard>,
  /// One entry for each mounted volume. Null when they could not be read.
  pub drives: Option<Vec<Drive>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct Cpu {
  pub name: Name,
  pub vendor: Option<Name>,
  pub core_count: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct Memory {
  pub total_bytes: Option<u64>,
  /// Such as "DDR5".
  pub memory_type: Option<Name>,
  pub clock_megahertz: Option<u32>,
  pub module_count: Option<u32>,
  pub slot_count: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct Gpu {
  /// The current readings of a GPU match this entry only if the name occurs
  /// once here and once there. GPUs with the same name cannot be told apart.
  pub name: Name,
  pub vendor: Option<Name>,
  pub dedicated_memory_bytes: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct Motherboard {
  pub manufacturer: Option<Name>,
  pub product: Option<Name>,
  pub bios_version: Option<Name>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct Drive {
  pub kind: DriveKind,
  /// Rounded to about 10 MB, as the free space.
  pub size_bytes: Option<u64>,
  pub free_bytes: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(inline)]
pub enum DriveKind {
  Ssd,
  Hdd,
  Unknown,
}

/// Unknown fields are refused: an ignored filter would return a wrong answer
/// that looks right.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CurrentQuery {
  /// The metrics to return. Leave it out to get all of them.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  #[schemars(length(min = 1))]
  pub metrics: Option<Vec<Metric>>,
}

impl CurrentQuery {
  /// The checks the type itself cannot express.
  pub fn validate(&self) -> Result<(), QueryError> {
    if self.metrics.as_ref().is_some_and(Vec::is_empty) {
      return Err(QueryError::InvalidQuery {
        detail: "`metrics` is empty. Name at least one metric, or leave it out to get all of them.".into(),
      });
    }
    Ok(())
  }

  pub fn wants(&self, metric: Metric) -> bool {
    self
      .metrics
      .as_ref()
      .is_none_or(|metrics| metrics.contains(&metric))
  }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Current {
  /// When the readings were taken, in UTC.
  pub taken_at: DateTime<Utc>,
  pub age_milliseconds: u64,
  /// True when the readings are older than 5 seconds, for example just after
  /// the PC woke up. They then do not describe the PC as it is now.
  pub stale: bool,
  pub readings: Vec<MetricReading>,
}

impl Current {
  const STALE_AFTER_MILLISECONDS: u64 = 5_000;

  pub fn new(
    taken_at: DateTime<Utc>,
    age_milliseconds: u64,
    readings: Vec<MetricReading>,
  ) -> Self {
    Self {
      taken_at,
      age_milliseconds,
      stale: age_milliseconds > Self::STALE_AFTER_MILLISECONDS,
      readings,
    }
  }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct MetricReading {
  pub metric: Metric,
  pub unit: Unit,
  /// What was measured.
  pub subject: Subject,
  pub reading: Reading,
}

impl MetricReading {
  pub fn new(metric: Metric, subject: Subject, reading: Reading) -> Self {
    Self {
      metric,
      unit: metric.unit(),
      subject,
      reading,
    }
  }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[schemars(inline)]
pub enum Subject {
  /// The whole PC.
  Machine,
  Gpu {
    /// Short id such as "gpu-1", valid until HardwareVisualizer restarts.
    id: String,
    name: Name,
  },
  /// A motherboard sensor, identified by its source and name together.
  Sensor { source: Name, name: Name },
}

/// Only `available` carries a value, so a missing reading cannot be read as
/// zero.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "state", rename_all = "snake_case")]
#[schemars(inline)]
pub enum Reading {
  Available {
    value: Value,
  },
  /// This PC supports the reading, but there is no value now.
  Unavailable,
  /// This PC cannot provide the reading.
  Unsupported,
  /// There is no value, and HardwareVisualizer cannot tell why. Do not report
  /// it as unsupported.
  Unknown,
}

impl Reading {
  pub fn number(value: f64) -> Self {
    Self::Available {
      value: Value::Number(value),
    }
  }
}

/// A number in the unit of the metric, or a list for `reason_list`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
#[schemars(inline)]
pub enum Value {
  Number(f64),
  Reasons(Vec<ClockLimitReason>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(inline)]
pub enum ClockLimitReason {
  PowerLimit,
  Thermal,
  /// The hardware cut the clocks itself for a reason other than temperature.
  HardwareSlowdown,
  /// The voltage or reliability limit of the GPU or its board.
  VoltageReliability,
  /// A clock the user, an application or the display setup asked for.
  ClockSetting,
  /// The clocks follow another GPU.
  SyncBoost,
  Idle,
  Other,
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_name_has_no_control_characters_and_is_at_most_128_characters() {
    assert_eq!(Name::new("Fan\n\u{1b}[31m 1").as_str(), "Fan[31m 1");
    assert_eq!(Name::new(&"あ".repeat(200)).as_str(), "あ".repeat(128));
  }

  #[test]
  fn a_name_read_from_json_follows_the_same_rule() {
    let name: Name = serde_json::from_str(r#""a\u0007b""#).unwrap();
    assert_eq!(name.as_str(), "ab");
  }

  #[test]
  fn all_lists_every_metric_once() {
    let names: std::collections::HashSet<_> = Metric::ALL.into_iter().collect();
    assert_eq!(names.len(), Metric::ALL.len());
    let schema = serde_json::to_value(schemars::schema_for!(Metric)).unwrap();
    assert_eq!(schema["enum"].as_array().unwrap().len(), Metric::ALL.len());
  }

  #[test]
  fn readings_become_stale_after_five_seconds() {
    let at = |age| Current::new(DateTime::UNIX_EPOCH, age, vec![]).stale;
    assert!(!at(5_000));
    assert!(at(5_001));
  }

  #[test]
  fn an_unknown_query_field_is_refused() {
    assert!(serde_json::from_str::<CurrentQuery>(r#"{"metric":["cpu.usage"]}"#).is_err());
  }

  #[test]
  fn a_missing_reading_carries_no_value() {
    let json = serde_json::to_value(Reading::Unknown).unwrap();
    assert_eq!(json, serde_json::json!({ "state": "unknown" }));
  }
}
