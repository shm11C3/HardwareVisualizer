use hardviz_persistence::database::dispatch::NativeOnly;
use hardviz_persistence::volume_capacity::{
  VOLUME_CAPACITY_SAMPLE_INTERVAL, VolumeCapacityHistory as CoreVolumeCapacityHistory,
  VolumeCapacityRecordPoint as CoreVolumeCapacityRecordPoint,
  VolumeCapacitySamplePoint as CoreVolumeCapacitySamplePoint,
  VolumeCapacitySeries as CoreVolumeCapacitySeries,
};
use serde::Serialize;
use specta::Type;

/// One Volume Capacity Sample: the used bytes at `sampledAt`, a UTC instant to the second.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct VolumeCapacitySample {
  pub sampled_at: String,
  #[specta(type = f64)]
  pub used_bytes: u64,
}

/// One Volume Capacity Record: the used bytes at the start and end of one local date, its minimum and maximum, and the number of samples behind them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct VolumeCapacityRecord {
  pub date: String,
  #[specta(type = f64)]
  pub start_used_bytes: u64,
  #[specta(type = f64)]
  pub end_used_bytes: u64,
  #[specta(type = f64)]
  pub min_used_bytes: u64,
  #[specta(type = f64)]
  pub max_used_bytes: u64,
  #[specta(type = f64)]
  pub sample_count: u64,
}

/// One volume's samples over the period, oldest first. `isCurrent` is whether the volume was in the newest sampling pass; a volume that is no longer mounted keeps its history, and `lastSampledAt` is its newest sample, or null once all of them have expired.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct VolumeCapacitySampleSeries {
  pub volume_id: String,
  pub mount_point: String,
  #[specta(type = f64)]
  pub total_bytes: u64,
  pub is_current: bool,
  pub last_sampled_at: Option<String>,
  pub samples: Vec<VolumeCapacitySample>,
}

/// One volume's daily records over the period, oldest first, with the same volume fields as `VolumeCapacitySampleSeries`. A date the app did not run has no record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct VolumeCapacityRecordSeries {
  pub volume_id: String,
  pub mount_point: String,
  #[specta(type = f64)]
  pub total_bytes: u64,
  pub is_current: bool,
  pub last_sampled_at: Option<String>,
  pub records: Vec<VolumeCapacityRecord>,
}

/// Storage Insight's volume capacity history for a period: samples for periods up to 30 days, with the interval the app samples on so a chart can tell a missed pass, and daily records for longer ones. Both carry `trendRecords`, the daily records of the 30 local dates ending today, which the projected used-space line is fitted to whatever the period. Capacity history exists only on the native database (ADR 0030), so `needsNativeDatabase` is its own answer, distinct from a period without data and from a read failure.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum VolumeCapacityHistory {
  #[serde(rename_all = "camelCase")]
  Samples {
    #[specta(type = f64)]
    sample_interval_seconds: u64,
    volumes: Vec<VolumeCapacitySampleSeries>,
    trend_records: Vec<VolumeCapacityRecordSeries>,
  },
  #[serde(rename_all = "camelCase")]
  Records {
    volumes: Vec<VolumeCapacityRecordSeries>,
    trend_records: Vec<VolumeCapacityRecordSeries>,
  },
  NeedsNativeDatabase,
}

impl From<NativeOnly<CoreVolumeCapacityHistory>> for VolumeCapacityHistory {
  fn from(history: NativeOnly<CoreVolumeCapacityHistory>) -> Self {
    match history {
      NativeOnly::Available(CoreVolumeCapacityHistory::Samples {
        volumes,
        trend_records,
      }) => Self::Samples {
        sample_interval_seconds: VOLUME_CAPACITY_SAMPLE_INTERVAL.as_secs(),
        volumes: volumes.into_iter().map(sample_series).collect(),
        trend_records: trend_records.into_iter().map(record_series).collect(),
      },
      NativeOnly::Available(CoreVolumeCapacityHistory::Records {
        volumes,
        trend_records,
      }) => Self::Records {
        volumes: volumes.into_iter().map(record_series).collect(),
        trend_records: trend_records.into_iter().map(record_series).collect(),
      },
      NativeOnly::NeedsNativeDatabase => Self::NeedsNativeDatabase,
    }
  }
}

fn sample_series(
  series: CoreVolumeCapacitySeries<CoreVolumeCapacitySamplePoint>,
) -> VolumeCapacitySampleSeries {
  VolumeCapacitySampleSeries {
    volume_id: series.volume_id,
    mount_point: series.mount_point,
    total_bytes: series.total_bytes,
    is_current: series.is_current,
    last_sampled_at: series.last_sampled_at,
    samples: series
      .points
      .into_iter()
      .map(|point| VolumeCapacitySample {
        sampled_at: point.sampled_at,
        used_bytes: point.used_bytes,
      })
      .collect(),
  }
}

fn record_series(
  series: CoreVolumeCapacitySeries<CoreVolumeCapacityRecordPoint>,
) -> VolumeCapacityRecordSeries {
  VolumeCapacityRecordSeries {
    volume_id: series.volume_id,
    mount_point: series.mount_point,
    total_bytes: series.total_bytes,
    is_current: series.is_current,
    last_sampled_at: series.last_sampled_at,
    records: series
      .points
      .into_iter()
      .map(|point| VolumeCapacityRecord {
        date: point.date,
        start_used_bytes: point.start_used_bytes,
        end_used_bytes: point.end_used_bytes,
        min_used_bytes: point.min_used_bytes,
        max_used_bytes: point.max_used_bytes,
        sample_count: point.sample_count,
      })
      .collect(),
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn series<P>(points: Vec<P>) -> CoreVolumeCapacitySeries<P> {
    CoreVolumeCapacitySeries {
      volume_id: "volume:hmac-sha256:v1:00".to_owned(),
      mount_point: "C:\\".to_owned(),
      total_bytes: 1_000_204_886_016,
      is_current: true,
      last_sampled_at: Some("2026-12-05T00:20:00Z".to_owned()),
      points,
    }
  }

  #[test]
  fn needs_native_database_is_its_own_kind() {
    assert_eq!(
      serde_json::to_value(VolumeCapacityHistory::from(NativeOnly::NeedsNativeDatabase))
        .unwrap(),
      serde_json::json!({"kind": "needsNativeDatabase"})
    );
  }

  fn record(date: &str, end_used_bytes: u64) -> CoreVolumeCapacityRecordPoint {
    CoreVolumeCapacityRecordPoint {
      date: date.to_owned(),
      start_used_bytes: 400,
      end_used_bytes,
      min_used_bytes: 300,
      max_used_bytes: 700,
      sample_count: 4,
    }
  }

  #[test]
  fn samples_serialize_with_camel_case_fields_and_byte_counts_as_numbers() {
    let history = VolumeCapacityHistory::from(NativeOnly::Available(
      CoreVolumeCapacityHistory::Samples {
        volumes: vec![series(vec![CoreVolumeCapacitySamplePoint {
          sampled_at: "2026-12-05T00:20:00Z".to_owned(),
          used_bytes: 600_204_886_016,
        }])],
        trend_records: vec![series(vec![record("2026-12-05", 500)])],
      },
    ));

    assert_eq!(
      serde_json::to_value(history).unwrap(),
      serde_json::json!({
        "kind": "samples",
        "sampleIntervalSeconds": 600,
        "volumes": [{
          "volumeId": "volume:hmac-sha256:v1:00",
          "mountPoint": "C:\\",
          "totalBytes": 1_000_204_886_016_u64,
          "isCurrent": true,
          "lastSampledAt": "2026-12-05T00:20:00Z",
          "samples": [{"sampledAt": "2026-12-05T00:20:00Z", "usedBytes": 600_204_886_016_u64}],
        }],
        "trendRecords": [{
          "volumeId": "volume:hmac-sha256:v1:00",
          "mountPoint": "C:\\",
          "totalBytes": 1_000_204_886_016_u64,
          "isCurrent": true,
          "lastSampledAt": "2026-12-05T00:20:00Z",
          "records": [{
            "date": "2026-12-05",
            "startUsedBytes": 400,
            "endUsedBytes": 500,
            "minUsedBytes": 300,
            "maxUsedBytes": 700,
            "sampleCount": 4,
          }],
        }],
      })
    );
  }

  #[test]
  fn records_keep_every_daily_statistic() {
    let history = VolumeCapacityHistory::from(NativeOnly::Available(
      CoreVolumeCapacityHistory::Records {
        volumes: vec![series(vec![record("2026-12-05", 500)])],
        trend_records: vec![series(vec![record("2026-12-05", 500)])],
      },
    ));

    let VolumeCapacityHistory::Records {
      volumes,
      trend_records,
    } = history
    else {
      panic!("records stay records");
    };
    assert_eq!(
      volumes[0].records,
      vec![VolumeCapacityRecord {
        date: "2026-12-05".to_owned(),
        start_used_bytes: 400,
        end_used_bytes: 500,
        min_used_bytes: 300,
        max_used_bytes: 700,
        sample_count: 4,
      }]
    );
    assert_eq!(trend_records, volumes);
  }
}
