//! Generated data in place of the application, for the tests and the trial
//! executable. It has every reading state at least once.

use chrono::{DateTime, Utc};
use hardviz_mcp::query::{
    Capabilities, ClockLimitReason, Cpu, Current, CurrentQuery, Drive, DriveKind, Gpu, Inventory,
    Memory, Metric, MetricCapability, MetricReading, Motherboard, Name, Platform, QueryError,
    QueryService, Reading, Subject, Support, Value,
};

pub struct Sample;

const GPU_NAME: &str = "Sample Graphics 9000";
const TAKEN_AT: DateTime<Utc> = DateTime::from_timestamp(1_798_761_600, 0).unwrap();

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
        Metric::GpuPower => Reading::Unavailable,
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
                .map(|metric| MetricCapability::new(metric, support(metric)))
                .into(),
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
            gpus: vec![Gpu {
                id: "gpu-1".into(),
                name: Name::new(GPU_NAME),
                vendor: Some(Name::new("Sample")),
                dedicated_memory_bytes: Some(12_884_901_888),
            }],
            motherboard: Some(Motherboard {
                manufacturer: Some(Name::new("Sample")),
                product: Some(Name::new("Board X")),
                bios_version: None,
            }),
            drives: vec![Drive {
                kind: DriveKind::Ssd,
                size_bytes: Some(1_000_204_886_016),
                free_bytes: Some(412_316_860_416),
            }],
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
}
