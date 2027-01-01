//! Generated data in place of the application, for the tests and the trial
//! executable. It has every reading state at least once.

use chrono::{DateTime, TimeDelta, Utc};
use hardviz_mcp::query::{
  Capabilities, ClockLimitReason, Cpu, Current, CurrentQuery, Drive, DriveKind, Gpu,
  History, HistoryCapability, HistoryQuery, HistorySubject, Inventory, Memory, Metric,
  MetricCapability, MetricReading, Motherboard, Name, Platform, Point, QueryError,
  QueryService, Reading, Series, Subject, Support, Value,
};

pub struct Sample;

const GPU_NAME: &str = "Sample Graphics 9000";
const TAKEN_AT: DateTime<Utc> = DateTime::from_timestamp(1_798_761_600, 0).unwrap();
const OLDEST_RECORD: DateTime<Utc> = DateTime::from_timestamp(1_798_758_000, 0).unwrap();

fn support(metric: Metric) -> Support {
  match metric {
    Metric::AnePower => Support::Unsupported,
    Metric::CpuTemperature => Support::Unknown,
    _ => Support::Supported,
  }
}

fn reading(metric: Metric) -> Reading {
  match metric {
    Metric::CpuUsage => Reading::number(12.5),
    Metric::CpuTemperature => Reading::Unknown,
    Metric::CpuPower => Reading::number(48.0),
    Metric::MemoryUsage => Reading::number(41.0),
    // Zero is a value.
    Metric::GpuUsage => Reading::number(0.0),
    Metric::GpuTemperature => Reading::number(38.0),
    Metric::GpuPower => Reading::number(21.5),
    Metric::GpuMemoryDedicated => Reading::number(1_610_612_736.0),
    Metric::GpuClockCore => Reading::number(210.0),
    Metric::GpuClockMemory => Reading::number(405.0),
    Metric::GpuClockLimits => Reading::Available {
      value: Value::Reasons(vec![ClockLimitReason::Idle]),
    },
    Metric::GpuFanLevel => Reading::number(30.0),
    Metric::AnePower => Reading::Unsupported,
    Metric::PackagePower => Reading::Unavailable,
    Metric::MotherboardTemperature => Reading::number(34.0),
    Metric::MotherboardFan => Reading::number(820.0),
  }
}

fn subject(metric: Metric) -> Subject {
  match metric {
    Metric::GpuUsage
    | Metric::GpuTemperature
    | Metric::GpuPower
    | Metric::GpuMemoryDedicated
    | Metric::GpuClockCore
    | Metric::GpuClockMemory
    | Metric::GpuClockLimits
    | Metric::GpuFanLevel => Subject::Gpu {
      id: "gpu-1".into(),
      name: Name::new(GPU_NAME),
    },
    Metric::MotherboardTemperature | Metric::MotherboardFan => Subject::Sensor {
      source: Name::new("Sample Super I/O"),
      name: Name::new("System 1"),
    },
    _ => Subject::Machine,
  }
}

impl QueryService for Sample {
  async fn capabilities(&self) -> Result<Capabilities, QueryError> {
    Ok(Capabilities {
      app_version: "0.0.0-sample".into(),
      platform: Platform::Windows,
      time_zone: Some("Asia/Tokyo".into()),
      metrics: Metric::ALL
        .map(|metric| MetricCapability {
          // As on Windows, wherever the tests run.
          has_history: metric.has_history() && metric != Metric::GpuPower,
          ..MetricCapability::new(metric, support(metric))
        })
        .into(),
      history: HistoryCapability {
        available: true,
        recording: true,
        oldest_record: Some(OLDEST_RECORD),
        max_points: HistoryQuery::MAX_POINTS,
        max_series: HistoryQuery::MAX_SERIES as u32,
      },
    })
  }

  async fn inventory(&self) -> Result<Inventory, QueryError> {
    Ok(Inventory {
      cpu: Some(Cpu {
        name: Name::new("Sample Processor 5"),
        vendor: Some(Name::new("Sample")),
        core_count: Some(8),
      }),
      memory: Some(Memory {
        total_bytes: Some(34_359_738_368),
        memory_type: Some(Name::new("DDR5")),
        clock_megahertz: None,
        module_count: Some(2),
        slot_count: Some(4),
      }),
      gpus: Some(vec![Gpu {
        name: Name::new(GPU_NAME),
        vendor: Some(Name::new("Sample")),
        dedicated_memory_bytes: Some(12_884_901_888),
      }]),
      motherboard: Some(Motherboard {
        manufacturer: Some(Name::new("Sample")),
        product: Some(Name::new("Board X")),
        bios_version: None,
      }),
      drives: Some(vec![Drive {
        kind: DriveKind::Ssd,
        size_bytes: Some(1_000_204_886_016),
        free_bytes: Some(412_316_860_416),
      }]),
    })
  }

  async fn current(&self, query: CurrentQuery) -> Result<Current, QueryError> {
    let readings = Metric::ALL
      .into_iter()
      .filter(|metric| query.wants(*metric))
      .map(|metric| MetricReading::new(metric, subject(metric), reading(metric)))
      .collect();
    Ok(Current::new(TAKEN_AT, 400, readings))
  }

  /// Three points of the whole range. The second is a gap, and so is every one
  /// before the oldest record.
  async fn metric_history(&self, query: HistoryQuery) -> Result<History, QueryError> {
    let (start, end) = (query.start.to_utc(), query.end.to_utc());
    let minutes = ((end - start).num_minutes() / 3).max(1);
    let start_of = |place: i32| start + TimeDelta::minutes(minutes) * place;
    let is_recorded = |metric: &Metric| {
      support(*metric) == Support::Supported && start_of(2) >= OLDEST_RECORD
    };
    let (recorded, without): (Vec<_>, Vec<_>) =
      query.metrics.into_iter().partition(is_recorded);
    let point = |place: i32, average: Option<f64>| {
      let start = start_of(place);
      let average = average.filter(|_| start >= OLDEST_RECORD);
      Point {
        start,
        average,
        minimum: average.map(|value| value - 2.5),
        maximum: average.map(|value| value + 10.0),
        recorded_minutes: if average.is_some() { minutes as u32 } else { 0 },
      }
    };
    let series = recorded.into_iter().map(|metric| {
      let mut points = vec![point(0, Some(20.0)), point(1, None), point(2, Some(30.5))];
      let subject = match subject(metric) {
        Subject::Machine => HistorySubject::Machine,
        Subject::Gpu { name, .. } => HistorySubject::Gpu { name },
        Subject::Sensor { name, .. } => {
          for point in &mut points {
            (point.minimum, point.maximum) = (None, None);
          }
          HistorySubject::Fan { name }
        }
      };
      Series {
        metric,
        unit: metric.unit(),
        subject,
        points,
      }
    });
    Ok(History {
      start,
      end,
      minutes_per_point: minutes as u32,
      recording: true,
      oldest_record: Some(OLDEST_RECORD),
      starts_before_oldest_record: start < OLDEST_RECORD,
      series: series.collect(),
      metrics_without_records: without,
    })
  }
}
