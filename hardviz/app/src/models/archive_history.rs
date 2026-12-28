use chrono::SecondsFormat;
use hardviz_persistence::database::archive_queries::{
  AmbientArchiveBucket as CoreAmbientArchiveBucket,
  AmbientArchiveSeries as CoreAmbientArchiveSeries,
  ArchiveBucketTimestamp as CoreArchiveBucketTimestamp,
  ArchiveSeriesPoint as CoreArchiveSeriesPoint, DataArchiveColumn,
  FanArchiveSeries as CoreFanArchiveSeries, GpuArchiveColumn,
  ProcessGpuStatRecord as CoreProcessGpuStatRecord,
  ProcessGpuStats as CoreProcessGpuStats, ProcessStatRecord as CoreProcessStatRecord,
};
use hardviz_persistence::database::dispatch::NativeOnly;
use hardviz_persistence::workload_period::{
  GpuSummary as CoreGpuSummary, MAX_GAP_MINUTES, MIN_HIGH_LOAD_MINUTES,
  MetricSummary as CoreMetricSummary, PROCESS_GPU_HEAVY_THRESHOLD_PERCENT,
  PROCESS_GPU_THRESHOLD_PERCENT, SystemSummary as CoreSystemSummary,
  WorkloadPeriod as CoreWorkloadPeriod, WorkloadPeriods as CoreWorkloadPeriods,
  process_cpu_heavy_threshold_percent, process_cpu_threshold_percent,
};
use serde::{Deserialize, Serialize};
use specta::Type;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum ArchiveDataStats {
  Avg,
  Max,
  Min,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum ArchiveBucketTimestamp {
  Start,
  End,
}

impl From<ArchiveBucketTimestamp> for CoreArchiveBucketTimestamp {
  fn from(value: ArchiveBucketTimestamp) -> Self {
    match value {
      ArchiveBucketTimestamp::Start => Self::Start,
      ArchiveBucketTimestamp::End => Self::End,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum DataArchiveHardwareType {
  Cpu,
  CpuTemperature,
  CpuPower,
  GpuPower,
  AnePower,
  PackagePower,
  Memory,
}

impl DataArchiveHardwareType {
  pub fn column(self, stats: ArchiveDataStats) -> DataArchiveColumn {
    match (self, stats) {
      (Self::Cpu, ArchiveDataStats::Avg) => DataArchiveColumn::CpuAvg,
      (Self::Cpu, ArchiveDataStats::Max) => DataArchiveColumn::CpuMax,
      (Self::Cpu, ArchiveDataStats::Min) => DataArchiveColumn::CpuMin,
      (Self::CpuTemperature, ArchiveDataStats::Avg) => {
        DataArchiveColumn::CpuTemperatureAvg
      }
      (Self::CpuTemperature, ArchiveDataStats::Max) => {
        DataArchiveColumn::CpuTemperatureMax
      }
      (Self::CpuTemperature, ArchiveDataStats::Min) => {
        DataArchiveColumn::CpuTemperatureMin
      }
      (Self::CpuPower, ArchiveDataStats::Avg) => DataArchiveColumn::CpuPowerAvg,
      (Self::CpuPower, ArchiveDataStats::Max) => DataArchiveColumn::CpuPowerMax,
      (Self::CpuPower, ArchiveDataStats::Min) => DataArchiveColumn::CpuPowerMin,
      (Self::GpuPower, ArchiveDataStats::Avg) => DataArchiveColumn::GpuPowerAvg,
      (Self::GpuPower, ArchiveDataStats::Max) => DataArchiveColumn::GpuPowerMax,
      (Self::GpuPower, ArchiveDataStats::Min) => DataArchiveColumn::GpuPowerMin,
      (Self::AnePower, ArchiveDataStats::Avg) => DataArchiveColumn::AnePowerAvg,
      (Self::AnePower, ArchiveDataStats::Max) => DataArchiveColumn::AnePowerMax,
      (Self::AnePower, ArchiveDataStats::Min) => DataArchiveColumn::AnePowerMin,
      (Self::PackagePower, ArchiveDataStats::Avg) => DataArchiveColumn::PackagePowerAvg,
      (Self::PackagePower, ArchiveDataStats::Max) => DataArchiveColumn::PackagePowerMax,
      (Self::PackagePower, ArchiveDataStats::Min) => DataArchiveColumn::PackagePowerMin,
      (Self::Memory, ArchiveDataStats::Avg) => DataArchiveColumn::RamAvg,
      (Self::Memory, ArchiveDataStats::Max) => DataArchiveColumn::RamMax,
      (Self::Memory, ArchiveDataStats::Min) => DataArchiveColumn::RamMin,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum GpuArchiveDataType {
  Usage,
  Temp,
  DedicatedMemory,
  CoreClock,
  MemoryClock,
}

impl GpuArchiveDataType {
  pub fn column(self, stats: ArchiveDataStats) -> GpuArchiveColumn {
    match (self, stats) {
      (Self::Usage, ArchiveDataStats::Avg) => GpuArchiveColumn::UsageAvg,
      (Self::Usage, ArchiveDataStats::Max) => GpuArchiveColumn::UsageMax,
      (Self::Usage, ArchiveDataStats::Min) => GpuArchiveColumn::UsageMin,
      (Self::Temp, ArchiveDataStats::Avg) => GpuArchiveColumn::TemperatureAvg,
      (Self::Temp, ArchiveDataStats::Max) => GpuArchiveColumn::TemperatureMax,
      (Self::Temp, ArchiveDataStats::Min) => GpuArchiveColumn::TemperatureMin,
      (Self::DedicatedMemory, ArchiveDataStats::Avg) => {
        GpuArchiveColumn::DedicatedMemoryAvg
      }
      (Self::DedicatedMemory, ArchiveDataStats::Max) => {
        GpuArchiveColumn::DedicatedMemoryMax
      }
      (Self::DedicatedMemory, ArchiveDataStats::Min) => {
        GpuArchiveColumn::DedicatedMemoryMin
      }
      (Self::CoreClock, ArchiveDataStats::Avg) => GpuArchiveColumn::CoreClockAvg,
      (Self::CoreClock, ArchiveDataStats::Max) => GpuArchiveColumn::CoreClockMax,
      (Self::CoreClock, ArchiveDataStats::Min) => GpuArchiveColumn::CoreClockMin,
      (Self::MemoryClock, ArchiveDataStats::Avg) => GpuArchiveColumn::MemoryClockAvg,
      (Self::MemoryClock, ArchiveDataStats::Max) => GpuArchiveColumn::MemoryClockMax,
      (Self::MemoryClock, ArchiveDataStats::Min) => GpuArchiveColumn::MemoryClockMin,
    }
  }
}

#[derive(Debug, Clone, PartialEq, Serialize, Type)]
pub struct ArchiveSeriesPoint {
  pub timestamp: i64,
  pub value: Option<f64>,
}

impl From<CoreArchiveSeriesPoint> for ArchiveSeriesPoint {
  fn from(point: CoreArchiveSeriesPoint) -> Self {
    Self {
      timestamp: point.timestamp,
      value: point.value,
    }
  }
}

/// One archived fan's bucketed RPM series (#2022). Row-per-fan on disk, so
/// how many series come back depends on the machine's configuration rather
/// than on a fixed set the caller names; an empty response is exactly how a
/// machine with no readable fan reports itself.
#[derive(Debug, Clone, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct FanArchiveSeries {
  /// The fan's stable channel-derived identifier, as archived.
  pub source: String,
  pub points: Vec<ArchiveSeriesPoint>,
}

impl From<CoreFanArchiveSeries> for FanArchiveSeries {
  fn from(series: CoreFanArchiveSeries) -> Self {
    Self {
      source: series.source,
      points: series.points.into_iter().map(Into::into).collect(),
    }
  }
}

/// One bucket of the Cooling Insight ambient lane (#2046). `ambientAvg`
/// null means no minute in the bucket carried an ambient row, and
/// `deltaAvg` null means none carried both an ambient row and a CPU
/// package temperature - neither is a measured zero, and the lane must
/// break there rather than interpolate.
//
// Kept to a single paragraph deliberately: tauri-specta renders a blank
// `///` line as `" * "` in `bindings.ts`, whose trailing space fails CI's
// `git diff --check`. The generated file must not be hand-edited, so the
// paragraph break has to go here.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AmbientArchiveBucket {
  pub timestamp: i64,
  pub ambient_avg: Option<f64>,
  pub delta_avg: Option<f64>,
}

impl From<CoreAmbientArchiveBucket> for AmbientArchiveBucket {
  fn from(bucket: CoreAmbientArchiveBucket) -> Self {
    Self {
      timestamp: bucket.timestamp,
      ambient_avg: bucket.ambient_avg,
      delta_avg: bucket.delta_avg,
    }
  }
}

/// The ambient lane of one Cooling Insight timeline range (#2046).
/// `AMBIENT_ARCHIVE` is row-per-source, so `sources` names the labels that
/// actually contributed to this window; an empty list is exactly how a
/// machine with no environmental sensor reports itself.
//
// Same single-paragraph constraint as [`AmbientArchiveBucket`].
#[derive(Debug, Clone, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AmbientArchiveSeries {
  pub sources: Vec<String>,
  pub buckets: Vec<AmbientArchiveBucket>,
}

impl From<CoreAmbientArchiveSeries> for AmbientArchiveSeries {
  fn from(series: CoreAmbientArchiveSeries) -> Self {
    Self {
      sources: series.sources,
      buckets: series.buckets.into_iter().map(Into::into).collect(),
    }
  }
}

#[derive(Debug, Clone, PartialEq, Serialize, Type)]
pub struct ProcessStatRecord {
  pub pid: i64,
  pub process_name: String,
  #[specta(type = super::FiniteNumber)]
  pub avg_cpu_usage: f64,
  #[specta(type = super::FiniteNumber)]
  pub avg_memory_usage: f64,
  pub total_execution_sec: i64,
  pub latest_timestamp: String,
}

impl From<CoreProcessStatRecord> for ProcessStatRecord {
  fn from(record: CoreProcessStatRecord) -> Self {
    Self {
      pid: record.pid,
      process_name: record.process_name,
      avg_cpu_usage: record.avg_cpu_usage,
      avg_memory_usage: record.avg_memory_usage,
      total_execution_sec: record.total_execution_sec,
      latest_timestamp: record.latest_timestamp,
    }
  }
}

/// One process's archived GPU usage over a period (#2720). `avg_gpu_usage` is weighted by the seconds the readings covered and is the sum across all GPUs and engines in percent, so it can exceed 100.
#[derive(Debug, Clone, PartialEq, Serialize, Type)]
pub struct ProcessGpuStatRecord {
  pub pid: i64,
  pub process_name: String,
  pub avg_gpu_usage: f64,
  pub covered_seconds: f64,
}

impl From<CoreProcessGpuStatRecord> for ProcessGpuStatRecord {
  fn from(record: CoreProcessGpuStatRecord) -> Self {
    Self {
      pid: record.pid,
      process_name: record.process_name,
      avg_gpu_usage: record.avg_gpu_usage,
      covered_seconds: record.covered_seconds,
    }
  }
}

/// Archived per-process GPU usage for a period. GPU history exists only on the native database (ADR 0030), so `needsNativeDatabase` is its own answer, distinct from an empty period and from a read failure; `recorded_since` is the earliest GPU record, or null before any exists.
#[derive(Debug, Clone, PartialEq, Serialize, Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ProcessGpuStats {
  Available {
    records: Vec<ProcessGpuStatRecord>,
    recorded_since: Option<String>,
  },
  NeedsNativeDatabase,
}

impl From<NativeOnly<CoreProcessGpuStats>> for ProcessGpuStats {
  fn from(stats: NativeOnly<CoreProcessGpuStats>) -> Self {
    match stats {
      NativeOnly::Available(stats) => Self::Available {
        records: stats.records.into_iter().map(Into::into).collect(),
        recorded_since: stats.recorded_since,
      },
      NativeOnly::NeedsNativeDatabase => Self::NeedsNativeDatabase,
    }
  }
}

/// The average and the peak of one reading over a Workload Period's archive minutes; either is null when no minute recorded the reading, which is never zero. `recorded_minutes` counts the minutes `avg` averages, the weight for combining several periods' averages.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Type)]
pub struct WorkloadMetricSummary {
  pub avg: Option<f64>,
  pub max: Option<f64>,
  pub recorded_minutes: u32,
}

impl From<CoreMetricSummary> for WorkloadMetricSummary {
  fn from(summary: CoreMetricSummary) -> Self {
    Self {
      avg: summary.avg,
      max: summary.max,
      recorded_minutes: summary.recorded_minutes,
    }
  }
}

/// Machine-wide readings over a Workload Period: usage and memory in percent, temperature in degrees Celsius, power in watts.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Type)]
pub struct WorkloadSystemSummary {
  pub cpu_usage: WorkloadMetricSummary,
  pub memory_usage: WorkloadMetricSummary,
  pub cpu_temperature: WorkloadMetricSummary,
  pub cpu_power: WorkloadMetricSummary,
  pub gpu_power: WorkloadMetricSummary,
  pub ane_power: WorkloadMetricSummary,
  pub package_power: WorkloadMetricSummary,
}

impl From<CoreSystemSummary> for WorkloadSystemSummary {
  fn from(summary: CoreSystemSummary) -> Self {
    Self {
      cpu_usage: summary.cpu_usage.into(),
      memory_usage: summary.memory_usage.into(),
      cpu_temperature: summary.cpu_temperature.into(),
      cpu_power: summary.cpu_power.into(),
      gpu_power: summary.gpu_power.into(),
      ane_power: summary.ane_power.into(),
      package_power: summary.package_power.into(),
    }
  }
}

/// One archived GPU subject over a Workload Period, by its archived name: usage in percent, temperature in degrees Celsius, dedicated memory as archived.
#[derive(Debug, Clone, PartialEq, Serialize, Type)]
pub struct WorkloadGpuSummary {
  pub gpu_name: String,
  pub usage: WorkloadMetricSummary,
  pub temperature: WorkloadMetricSummary,
  pub dedicated_memory: WorkloadMetricSummary,
}

impl From<CoreGpuSummary> for WorkloadGpuSummary {
  fn from(summary: CoreGpuSummary) -> Self {
    Self {
      gpu_name: summary.gpu_name,
      usage: summary.usage.into(),
      temperature: summary.temperature.into(),
      dedicated_memory: summary.dedicated_memory.into(),
    }
  }
}

/// One Workload Period (#3162): archived minutes in which the processes of one name kept the CPU or GPU busy, observed at minute resolution rather than a record of when a program ran. `start` and `end` are RFC 3339 instants; the process usages are summed over the archived processes of the name, so they can be lower than the real use; `gpu_usage_recorded` is false when per-process GPU usage was not recorded for the whole period.
#[derive(Debug, Clone, PartialEq, Serialize, Type)]
pub struct WorkloadPeriod {
  pub process_name: String,
  pub generic_runtime: bool,
  pub start: String,
  pub end: String,
  pub high_load_minutes: u32,
  pub process_cpu_usage: WorkloadMetricSummary,
  pub process_gpu_usage: WorkloadMetricSummary,
  pub gpu_usage_recorded: bool,
  pub overlapping_process_names: Vec<String>,
  pub system: WorkloadSystemSummary,
  pub gpus: Vec<WorkloadGpuSummary>,
}

impl From<CoreWorkloadPeriod> for WorkloadPeriod {
  fn from(period: CoreWorkloadPeriod) -> Self {
    Self {
      process_name: period.process_name,
      generic_runtime: period.generic_runtime,
      start: period.start.to_rfc3339_opts(SecondsFormat::Millis, true),
      end: period.end.to_rfc3339_opts(SecondsFormat::Millis, true),
      high_load_minutes: period.high_load_minutes,
      process_cpu_usage: period.process_cpu_usage.into(),
      process_gpu_usage: period.process_gpu_usage.into(),
      gpu_usage_recorded: period.gpu_usage_recorded,
      overlapping_process_names: period.overlapping_process_names,
      system: period.system.into(),
      gpus: period.gpus.into_iter().map(Into::into).collect(),
    }
  }
}

/// What makes a stretch of minutes a Workload Period, so the screen can state the rule it applied: a minute counts once the processes of one name together use `cpu_percent` of the whole CPU, about one of its `logical_processors`, or `gpu_percent` GPU, quiet gaps of up to `max_gap_minutes` are joined, and a period holds at least `min_high_load_minutes` such minutes, or one minute at `heavy_cpu_percent` or `heavy_gpu_percent`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Type)]
pub struct WorkloadPeriodRule {
  #[specta(type = super::FiniteNumber)]
  pub cpu_percent: f64,
  pub logical_processors: u32,
  pub gpu_percent: f64,
  #[specta(type = super::FiniteNumber)]
  pub heavy_cpu_percent: f64,
  #[specta(type = super::FiniteNumber)]
  pub heavy_gpu_percent: f64,
  pub max_gap_minutes: u32,
  pub min_high_load_minutes: u32,
}

impl WorkloadPeriodRule {
  fn for_processors(logical_processors: usize) -> Self {
    Self {
      cpu_percent: process_cpu_threshold_percent(logical_processors),
      logical_processors: u32::try_from(logical_processors).unwrap_or(u32::MAX),
      gpu_percent: PROCESS_GPU_THRESHOLD_PERCENT,
      heavy_cpu_percent: process_cpu_heavy_threshold_percent(logical_processors),
      heavy_gpu_percent: PROCESS_GPU_HEAVY_THRESHOLD_PERCENT,
      max_gap_minutes: MAX_GAP_MINUTES as u32,
      min_high_load_minutes: MIN_HIGH_LOAD_MINUTES,
    }
  }
}

/// The Workload Periods of a range, oldest first. They are derived from per-process GPU history, which exists only on the native database (ADR 0030), so `needsNativeDatabase` is its own answer, distinct from an empty range and from a read failure.
#[derive(Debug, Clone, PartialEq, Serialize, Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum WorkloadPeriods {
  Available {
    rule: WorkloadPeriodRule,
    periods: Vec<WorkloadPeriod>,
  },
  NeedsNativeDatabase,
}

impl From<NativeOnly<CoreWorkloadPeriods>> for WorkloadPeriods {
  fn from(periods: NativeOnly<CoreWorkloadPeriods>) -> Self {
    match periods {
      NativeOnly::Available(periods) => Self::Available {
        rule: WorkloadPeriodRule::for_processors(periods.logical_processors),
        periods: periods.periods.into_iter().map(Into::into).collect(),
      },
      NativeOnly::NeedsNativeDatabase => Self::NeedsNativeDatabase,
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn workload_periods_serialize_with_a_kind_tag_and_utc_instants() {
    let summary = CoreMetricSummary {
      avg: Some(40.0),
      max: Some(60.0),
      recorded_minutes: 10,
    };
    let periods = WorkloadPeriods::from(NativeOnly::Available(CoreWorkloadPeriods {
      logical_processors: 16,
      periods: vec![CoreWorkloadPeriod {
        process_name: "javaw.exe".into(),
        generic_runtime: true,
        start: "2026-12-01T19:59:00.250Z".parse().unwrap(),
        end: "2026-12-01T20:09:00.250Z".parse().unwrap(),
        high_load_minutes: 10,
        process_cpu_usage: summary,
        process_gpu_usage: CoreMetricSummary::default(),
        gpu_usage_recorded: false,
        overlapping_process_names: vec!["obs64.exe".into()],
        system: CoreSystemSummary {
          cpu_temperature: summary,
          ..CoreSystemSummary::default()
        },
        gpus: vec![CoreGpuSummary {
          gpu_name: "Test GPU".into(),
          usage: summary,
          temperature: summary,
          dedicated_memory: CoreMetricSummary::default(),
        }],
      }],
    }));

    let json = serde_json::to_value(&periods).unwrap();
    assert_eq!(json["kind"], "available");
    assert_eq!(json["rule"]["cpu_percent"], 5.625);
    assert_eq!(json["rule"]["logical_processors"], 16);
    assert_eq!(json["rule"]["gpu_percent"], PROCESS_GPU_THRESHOLD_PERCENT);
    assert_eq!(json["rule"]["heavy_cpu_percent"], 25.0);
    assert_eq!(json["rule"]["heavy_gpu_percent"], 50.0);
    let period = &json["periods"][0];
    assert_eq!(period["start"], "2026-12-01T19:59:00.250Z");
    assert_eq!(period["end"], "2026-12-01T20:09:00.250Z");
    assert_eq!(period["generic_runtime"], true);
    assert_eq!(
      period["process_gpu_usage"],
      serde_json::json!({"avg": null, "max": null, "recorded_minutes": 0})
    );
    assert_eq!(period["system"]["cpu_temperature"]["max"], 60.0);
    assert_eq!(period["system"]["cpu_temperature"]["recorded_minutes"], 10);
    assert_eq!(period["gpus"][0]["gpu_name"], "Test GPU");
    assert_eq!(
      serde_json::to_value(WorkloadPeriods::from(NativeOnly::NeedsNativeDatabase))
        .unwrap(),
      serde_json::json!({"kind": "needsNativeDatabase"})
    );
  }

  #[test]
  fn process_gpu_stats_keep_needs_native_database_apart_from_an_empty_period() {
    assert_eq!(
      ProcessGpuStats::from(NativeOnly::NeedsNativeDatabase),
      ProcessGpuStats::NeedsNativeDatabase
    );
    assert_eq!(
      ProcessGpuStats::from(NativeOnly::Available(CoreProcessGpuStats {
        records: vec![],
        recorded_since: None,
      })),
      ProcessGpuStats::Available {
        records: vec![],
        recorded_since: None,
      }
    );
  }

  #[test]
  fn process_gpu_stats_serialize_with_a_kind_tag() {
    let stats = ProcessGpuStats::from(NativeOnly::Available(CoreProcessGpuStats {
      records: vec![CoreProcessGpuStatRecord {
        pid: 7,
        process_name: "renderer".into(),
        avg_gpu_usage: 130.5,
        covered_seconds: 50.0,
      }],
      recorded_since: Some("2026-11-20T00:00:00+00:00".into()),
    }));
    assert_eq!(
      serde_json::to_value(&stats).unwrap(),
      serde_json::json!({
        "kind": "available",
        "records": [{"pid": 7, "process_name": "renderer", "avg_gpu_usage": 130.5, "covered_seconds": 50.0}],
        "recorded_since": "2026-11-20T00:00:00+00:00"
      })
    );
    assert_eq!(
      serde_json::to_value(ProcessGpuStats::NeedsNativeDatabase).unwrap(),
      serde_json::json!({"kind": "needsNativeDatabase"})
    );
  }

  #[test]
  fn cpu_temperature_stats_map_to_temperature_columns() {
    assert_eq!(
      DataArchiveHardwareType::CpuTemperature.column(ArchiveDataStats::Avg),
      DataArchiveColumn::CpuTemperatureAvg
    );
    assert_eq!(
      DataArchiveHardwareType::CpuTemperature.column(ArchiveDataStats::Max),
      DataArchiveColumn::CpuTemperatureMax
    );
    assert_eq!(
      DataArchiveHardwareType::CpuTemperature.column(ArchiveDataStats::Min),
      DataArchiveColumn::CpuTemperatureMin
    );
  }

  #[test]
  fn power_stats_map_to_component_columns() {
    let cases = [
      (
        DataArchiveHardwareType::CpuPower,
        DataArchiveColumn::CpuPowerAvg,
        DataArchiveColumn::CpuPowerMax,
        DataArchiveColumn::CpuPowerMin,
      ),
      (
        DataArchiveHardwareType::GpuPower,
        DataArchiveColumn::GpuPowerAvg,
        DataArchiveColumn::GpuPowerMax,
        DataArchiveColumn::GpuPowerMin,
      ),
      (
        DataArchiveHardwareType::AnePower,
        DataArchiveColumn::AnePowerAvg,
        DataArchiveColumn::AnePowerMax,
        DataArchiveColumn::AnePowerMin,
      ),
      (
        DataArchiveHardwareType::PackagePower,
        DataArchiveColumn::PackagePowerAvg,
        DataArchiveColumn::PackagePowerMax,
        DataArchiveColumn::PackagePowerMin,
      ),
    ];
    for (hardware_type, avg, max, min) in cases {
      assert_eq!(hardware_type.column(ArchiveDataStats::Avg), avg);
      assert_eq!(hardware_type.column(ArchiveDataStats::Max), max);
      assert_eq!(hardware_type.column(ArchiveDataStats::Min), min);
    }
  }
}
