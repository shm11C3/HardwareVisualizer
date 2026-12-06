//! Volume capacity sampling for Storage Insight (#2948).
//!
//! The Storage Health worker samples every fixed local volume once per
//! [`VOLUME_CAPACITY_SAMPLE_INTERVAL`], and Storage Device Refresh samples
//! once more on demand. Each pass writes one Volume Capacity Sample per volume
//! through the native-only dispatch family, which also keeps the daily
//! records current, and then expires old rows.
//!
//! The read is a filesystem statistics call with no SMART access, so it also
//! runs while the window is hidden: the history is its background value.
//! While SQLite answers there is nowhere to store a sample, so nothing is
//! read.

use chrono::{DateTime, Local, NaiveDate, Utc};
use tokio::time::{Duration, Instant};

use crate::archive_data::VolumeCapacitySampleRow;
use crate::database::dispatch;
use hardviz_core::infrastructure::providers::sysinfo_provider::read_fixed_volume_capacities;
use hardviz_core::models::hardware::VolumeCapacity;
use hardviz_core::settings::STORAGE_HEALTH_IDENTITY_HASH_KEY_BYTES;
use hardviz_core::storage_health::volume_id;

/// How long a Volume Capacity Sample is kept. Longer periods read the daily
/// records instead.
pub const SAMPLE_RETENTION_DAYS: u32 = 30;

/// How often the Storage Health worker samples volume capacity.
pub const VOLUME_CAPACITY_SAMPLE_INTERVAL: Duration = Duration::from_secs(10 * 60);

/// When the background worker last sampled, so it samples once per
/// [`VOLUME_CAPACITY_SAMPLE_INTERVAL`] on a ticker that wakes more often.
#[derive(Debug, Default)]
pub(crate) struct VolumeCapacitySchedule {
  last_sampled: Option<Instant>,
}

impl VolumeCapacitySchedule {
  /// Whether a sample is due at `now`. A due answer counts as sampling, so
  /// the next one is due a full interval later whether or not the write
  /// succeeds: a failing read is not retried every tick.
  pub(crate) fn take_due(&mut self, now: Instant) -> bool {
    let due = self
      .last_sampled
      .is_none_or(|last| now.duration_since(last) >= VOLUME_CAPACITY_SAMPLE_INTERVAL);
    if due {
      self.last_sampled = Some(now);
    }
    due
  }
}

/// One Volume Capacity Sample as Storage Insight reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VolumeCapacitySamplePoint {
  /// UTC, to the second, with a `Z` suffix.
  pub sampled_at: String,
  pub used_bytes: u64,
}

/// One Volume Capacity Record as Storage Insight reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VolumeCapacityRecordPoint {
  /// The local date, `YYYY-MM-DD`.
  pub date: String,
  pub start_used_bytes: u64,
  pub end_used_bytes: u64,
  pub min_used_bytes: u64,
  pub max_used_bytes: u64,
  pub sample_count: u64,
}

/// One volume's capacity history over a period, oldest point first. A volume
/// that is no longer mounted keeps its history; `is_current` is whether it
/// was in the newest sampling pass, and `last_sampled_at` is its own newest
/// sample, or `None` once every sample of it has expired.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VolumeCapacitySeries<P> {
  pub volume_id: String,
  /// The mount point of the volume's newest point in the period.
  pub mount_point: String,
  pub total_bytes: u64,
  pub is_current: bool,
  pub last_sampled_at: Option<String>,
  pub points: Vec<P>,
}

/// How many local dates, today included, the projected used-space line is
/// fitted to. Every capacity history carries the daily records of these dates,
/// whatever its period, so the projection reads the same window on every
/// period.
pub const TREND_RECORD_DAYS: u32 = 30;

/// The first local date of the trend window that ends on `today`.
pub fn trend_records_since(today: NaiveDate) -> NaiveDate {
  today
    .checked_sub_days(chrono::Days::new(u64::from(TREND_RECORD_DAYS - 1)))
    .unwrap_or(NaiveDate::MIN)
}

/// Storage Insight's capacity history: samples for periods up to
/// [`SAMPLE_RETENTION_DAYS`], daily records for longer ones, and on both the
/// daily records of the trend window ([`TREND_RECORD_DAYS`]). Volumes come
/// current ones first, then by mount point.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VolumeCapacityHistory {
  Samples {
    volumes: Vec<VolumeCapacitySeries<VolumeCapacitySamplePoint>>,
    trend_records: Vec<VolumeCapacitySeries<VolumeCapacityRecordPoint>>,
  },
  Records {
    volumes: Vec<VolumeCapacitySeries<VolumeCapacityRecordPoint>>,
    trend_records: Vec<VolumeCapacitySeries<VolumeCapacityRecordPoint>>,
  },
}

/// Where a Storage Insight capacity read starts: an instant on the samples,
/// or a local date on the daily records.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VolumeCapacityHistoryRange {
  SamplesSince(DateTime<Utc>),
  RecordsSince(NaiveDate),
}

impl VolumeCapacityHistoryRange {
  /// A period of up to [`SAMPLE_RETENTION_DAYS`] reads the samples of the
  /// last `period_days` × 24 hours, so a one-day period is the last 24 hours.
  /// A longer period reads the daily records of its local dates, today
  /// included, the same dates Storage Health history reads.
  pub fn for_period(period_days: u32, now: DateTime<Utc>, today: NaiveDate) -> Self {
    if period_days <= SAMPLE_RETENTION_DAYS {
      Self::SamplesSince(now - chrono::Duration::days(i64::from(period_days.max(1))))
    } else {
      Self::RecordsSince(
        today
          .checked_sub_days(chrono::Days::new(u64::from(period_days - 1)))
          .unwrap_or(NaiveDate::MIN),
      )
    }
  }
}

/// Sample every fixed local volume and store the samples, expiring daily
/// records older than `record_retention_days`.
pub async fn record_volume_capacity(
  record_retention_days: u32,
  identity_hash_key: &[u8; STORAGE_HEALTH_IDENTITY_HASH_KEY_BYTES],
) -> Result<(), String> {
  if !dispatch::volume_capacity::available()
    .await
    .map_err(|e| format!("Failed to resolve the volume capacity database: {e}"))?
  {
    return Ok(());
  }

  let volumes = tokio::task::spawn_blocking(read_fixed_volume_capacities)
    .await
    .map_err(|e| format!("Failed to join the volume capacity read: {e}"))??;
  let sampled_at = Utc::now();
  let rows = sample_rows(volumes, identity_hash_key);

  let Some(_permit) = dispatch::acquire_write_permit().await else {
    return Err(
      "the database is unavailable for writing right now (a conversion is in progress)"
        .to_string(),
    );
  };
  dispatch::volume_capacity::record_samples(rows, sampled_at, local_date(sampled_at))
    .await
    .map_err(|e| format!("Failed to store volume capacity samples: {e}"))?;
  dispatch::volume_capacity::delete_old_data(record_retention_days)
    .await
    .map_err(|e| format!("Failed to delete old volume capacity history: {e}"))
}

fn sample_rows(
  volumes: Vec<VolumeCapacity>,
  identity_hash_key: &[u8; STORAGE_HEALTH_IDENTITY_HASH_KEY_BYTES],
) -> Vec<VolumeCapacitySampleRow> {
  volumes
    .into_iter()
    .map(|volume| VolumeCapacitySampleRow {
      volume_id: volume_id(&volume, identity_hash_key),
      total_bytes: volume.total_bytes,
      used_bytes: volume.used_bytes,
      mount_point: volume.mount_point,
    })
    .collect()
}

/// The local date of `instant`, the date its sample counts toward.
fn local_date(instant: DateTime<Utc>) -> NaiveDate {
  instant.with_timezone(&Local).date_naive()
}

#[cfg(test)]
mod tests {
  use super::*;

  const TEST_IDENTITY_HASH_KEY: [u8; STORAGE_HEALTH_IDENTITY_HASH_KEY_BYTES] = [0x42; 32];

  #[test]
  fn periods_up_to_the_sample_retention_read_samples_of_whole_days() {
    let now: DateTime<Utc> = "2026-12-05T12:00:00Z".parse().unwrap();
    let today: NaiveDate = "2026-12-05".parse().unwrap();

    assert_eq!(
      VolumeCapacityHistoryRange::for_period(1, now, today),
      VolumeCapacityHistoryRange::SamplesSince("2026-12-04T12:00:00Z".parse().unwrap())
    );
    assert_eq!(
      VolumeCapacityHistoryRange::for_period(SAMPLE_RETENTION_DAYS, now, today),
      VolumeCapacityHistoryRange::SamplesSince("2026-11-05T12:00:00Z".parse().unwrap())
    );
  }

  #[test]
  fn longer_periods_read_records_counting_today_as_the_first_day() {
    let now: DateTime<Utc> = "2026-12-05T12:00:00Z".parse().unwrap();
    let today: NaiveDate = "2026-12-05".parse().unwrap();

    assert_eq!(
      VolumeCapacityHistoryRange::for_period(90, now, today),
      VolumeCapacityHistoryRange::RecordsSince("2026-09-07".parse().unwrap())
    );
    assert_eq!(
      VolumeCapacityHistoryRange::for_period(u32::MAX, now, today),
      VolumeCapacityHistoryRange::RecordsSince(NaiveDate::MIN)
    );
  }

  #[test]
  fn the_trend_window_is_the_thirty_local_dates_ending_today() {
    assert_eq!(
      trend_records_since("2026-12-05".parse().unwrap()),
      "2026-11-06".parse::<NaiveDate>().unwrap()
    );
    assert_eq!(trend_records_since(NaiveDate::MIN), NaiveDate::MIN);
  }

  #[test]
  fn the_first_tick_samples_and_the_next_waits_a_full_interval() {
    let start = Instant::now();
    let mut schedule = VolumeCapacitySchedule::default();

    assert!(schedule.take_due(start));
    assert!(!schedule.take_due(start + Duration::from_secs(60)));
    assert!(!schedule.take_due(start + Duration::from_secs(599)));
    assert!(schedule.take_due(start + VOLUME_CAPACITY_SAMPLE_INTERVAL));
    assert!(!schedule.take_due(start + Duration::from_secs(660)));
  }

  #[test]
  fn a_late_tick_restarts_the_interval_from_itself() {
    let start = Instant::now();
    let mut schedule = VolumeCapacitySchedule::default();
    assert!(schedule.take_due(start));

    // The machine slept through several intervals: one sample, not a burst.
    let late = start + Duration::from_secs(3_600);
    assert!(schedule.take_due(late));
    assert!(!schedule.take_due(late + Duration::from_secs(60)));
  }

  #[test]
  fn each_volume_becomes_a_row_keyed_by_its_volume_id() {
    let volume = VolumeCapacity {
      mount_point: "C:\\".to_string(),
      file_system: "NTFS".to_string(),
      total_bytes: 1_000_204_886_016,
      used_bytes: 600_204_886_016,
    };

    assert_eq!(
      sample_rows(vec![volume.clone()], &TEST_IDENTITY_HASH_KEY),
      vec![VolumeCapacitySampleRow {
        volume_id: volume_id(&volume, &TEST_IDENTITY_HASH_KEY),
        mount_point: "C:\\".to_string(),
        total_bytes: 1_000_204_886_016,
        used_bytes: 600_204_886_016,
      }]
    );
  }

  /// Nothing in this crate's unit tests selects a native database, so SQLite
  /// answers and the pass stops before reading any volume or writing.
  #[tokio::test]
  async fn while_sqlite_answers_nothing_is_read_or_written() {
    record_volume_capacity(1_095, &TEST_IDENTITY_HASH_KEY)
      .await
      .unwrap();
  }
}
