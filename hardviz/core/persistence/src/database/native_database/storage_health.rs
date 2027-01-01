//! The Storage Health tables: the devices this machine has seen and one record
//! per device and day.
//!
//! - **The list is ordered by [`nocase_key`], not by DuckDB's `NOCASE`.** That
//!   collation folds case across Unicode, so a device whose name has a
//!   non-ASCII letter would move in the Storage Health list. The key folds only
//!   the ASCII letters, which is the order this list has always had.
//! - **An upsert that lands on `DO UPDATE` still takes an id.** An id is never
//!   given out twice, also not after the record it was taken for is discarded.

use duckdb::params;

use super::NativeDatabaseError;
use chrono::NaiveDate;

use super::archive_sql::{date_key, local_retention_cutoff};
use super::binding::sqlite_real_binding;
use super::runtime::{NativeCancellation, NativeDatabase, NativeTransactionContext};
use hardviz_core::models::hardware::{
  StorageDeviceRecord, StorageHealthDeviceHistory, StorageHealthRecord,
  StorageHealthRecordDraft, StorageHealthStatus, StorageWarningLevel,
};

const RECORDS_TABLE: &str = "storage_health_daily_records";

/// The columns every storage health read selects, in the order
/// [`StoredRow::decode`] reads them. `s` is `storage_health_daily_records` and
/// `d` the left-joined `storage_devices`.
const RECORD_COLUMNS: &str = "s.device_id,
  COALESCE(d.display_name, s.device_id) AS display_name,
  d.model,
  d.protocol,
  d.capacity_bytes,
  s.date,
  s.health_status,
  s.warning_level,
  s.warning_reasons,
  s.temperature_celsius,
  s.power_on_hours,
  s.percentage_used,
  s.available_spare_percent,
  s.reallocated_sector_count,
  s.current_pending_sector_count,
  s.offline_uncorrectable_count,
  s.media_errors,
  s.error_log_entries,
  s.unsafe_shutdown_count,
  s.host_writes_bytes,
  s.collected_at";

/// The device columns a history read adds after [`RECORD_COLUMNS`]. A record
/// whose device row was never written counts as active, as in
/// [`latest_records`].
const HISTORY_DEVICE_COLUMNS: &str =
  "COALESCE(d.is_active, 1) AS is_active, d.last_seen_at";

/// The rest of a history read, after its columns: every record dated on or
/// after the one bound date, grouped by device and oldest first, which is the
/// order [`group_by_device`] expects.
const HISTORY_FROM: &str = "FROM storage_health_daily_records s
  LEFT JOIN storage_devices d ON d.id = s.device_id
  WHERE s.date >= ?
  ORDER BY s.device_id, s.date";

/// An ordering key that folds the ASCII letters and compares the rest by byte.
///
/// Folding to lower case matters: to upper case, `_` would sort after every
/// letter instead of before.
fn nocase_key(expression: &str) -> String {
  format!(
    "translate({expression}, 'ABCDEFGHIJKLMNOPQRSTUVWXYZ', 'abcdefghijklmnopqrstuvwxyz')"
  )
}

/// Upsert the devices and then their daily records, in one transaction, so a
/// failed record leaves no device row behind either.
pub async fn insert_daily_records(
  database: &NativeDatabase,
  cancellation: NativeCancellation,
  devices: Vec<StorageDeviceRecord>,
  records: Vec<StorageHealthRecordDraft>,
) -> Result<(), NativeDatabaseError> {
  database
    .request_write(cancellation, move |context| {
      context.with_transaction(|transaction| insert_in(transaction, &devices, &records))
    })
    .await
}

/// [`insert_daily_records`] plus the active-device reconciliation, in a single
/// transaction.
///
/// With no active ids *and* nothing to
/// write there is no transaction to open, and an empty `active_device_ids`
/// beside real rows writes the rows without clearing any flag. Deactivating
/// every device because an enumeration came back empty is the "temporary
/// enumeration failure is uncertainty" rule, and it lives in the guard.
pub async fn refresh_daily_records(
  database: &NativeDatabase,
  cancellation: NativeCancellation,
  active_device_ids: Vec<String>,
  devices: Vec<StorageDeviceRecord>,
  records: Vec<StorageHealthRecordDraft>,
) -> Result<(), NativeDatabaseError> {
  if active_device_ids.is_empty() && (devices.is_empty() || records.is_empty()) {
    return Ok(());
  }
  database
    .request_write(cancellation, move |context| {
      context.with_transaction(|transaction| {
        insert_in(transaction, &devices, &records)?;
        update_active_devices_in(transaction, &active_device_ids)
      })
    })
    .await
}

/// Delete daily records older than the Retention Period, returning how many
/// went.
///
/// `storage_devices` is deliberately untouched: a disk
/// whose history has aged out is still a disk this machine has seen, and its
/// identity row is what a returning device is recognised by.
///
/// The cutoff is a local calendar day rendered `%Y-%m-%d`, the same shared
/// [`local_retention_cutoff`] the cooling projections delete against.
pub async fn delete_old_data(
  database: &NativeDatabase,
  cancellation: NativeCancellation,
  retention_days: u32,
) -> Result<u64, NativeDatabaseError> {
  let cutoff = local_retention_cutoff(retention_days);
  database
    .request_write(cancellation, move |context| {
      context.with_transaction(|transaction| {
        let deleted = transaction
          .connection()
          .execute(
            "DELETE FROM storage_health_daily_records WHERE date < ?",
            params![cutoff.as_str()],
          )
          .map_err(|error| {
            NativeDatabaseError::duckdb("delete expired storage health records", error)
          })?;
        Ok(deleted as u64)
      })
    })
    .await
}

/// The most recent health record per active device.
///
/// `COALESCE(d.is_active, 1) = 1` also shows a record whose device row has not
/// been written yet. The worst warning level comes first, then the name.
///
/// A device with two records sharing its maximum `date` cannot exist - the
/// `UNIQUE(device_id, date)` constraint that the upsert's conflict target
/// names forbids it - so the inner join returns exactly one row per device.
pub async fn latest_records(
  database: &NativeDatabase,
  cancellation: NativeCancellation,
) -> Result<Vec<StorageHealthRecord>, NativeDatabaseError> {
  let display_name = "COALESCE(d.display_name, s.device_id)";
  let sql = format!(
    "SELECT {RECORD_COLUMNS}
     FROM storage_health_daily_records s
     INNER JOIN (
       SELECT device_id, MAX(date) AS date
       FROM storage_health_daily_records
       GROUP BY device_id
     ) latest
       ON latest.device_id = s.device_id
       AND latest.date = s.date
     LEFT JOIN storage_devices d ON d.id = s.device_id
     WHERE COALESCE(d.is_active, 1) = 1
     ORDER BY
       CASE s.warning_level
         WHEN 'critical' THEN 0
         WHEN 'warning' THEN 1
         WHEN 'unknown' THEN 2
         ELSE 3
       END,
       {}",
    nocase_key(display_name)
  );
  database
    .request_read(cancellation, move |context| {
      context.check_cancelled()?;
      let mut statement = context.connection().prepare(&sql).map_err(|error| {
        NativeDatabaseError::duckdb("prepare the storage health query", error)
      })?;
      let rows = statement
        .query_map([], StoredRow::decode)
        .map_err(|error| {
          NativeDatabaseError::duckdb("run the storage health query", error)
        })?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| {
          NativeDatabaseError::duckdb("decode a storage health row", error)
        })?;
      Ok(rows.into_iter().map(StoredRow::into_record).collect())
    })
    .await
}

/// Every device's daily records dated `since` or later, active or not.
pub async fn records_since(
  database: &NativeDatabase,
  cancellation: NativeCancellation,
  since: NaiveDate,
) -> Result<Vec<StorageHealthDeviceHistory>, NativeDatabaseError> {
  let sql = format!("SELECT {RECORD_COLUMNS}, {HISTORY_DEVICE_COLUMNS} {HISTORY_FROM}");
  let since = date_key(since);
  database
    .request_read(cancellation, move |context| {
      context.check_cancelled()?;
      let mut statement = context.connection().prepare(&sql).map_err(|error| {
        NativeDatabaseError::duckdb("prepare the storage health history query", error)
      })?;
      let rows = statement
        .query_map(params![since.as_str()], |row| {
          Ok((
            StoredRow::decode(row)?,
            row.get::<_, i64>(RECORD_COLUMN_COUNT)? != 0,
            row.get::<_, Option<String>>(RECORD_COLUMN_COUNT + 1)?,
          ))
        })
        .map_err(|error| {
          NativeDatabaseError::duckdb("run the storage health history query", error)
        })?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| {
          NativeDatabaseError::duckdb("decode a storage health history row", error)
        })?;
      Ok(group_by_device(rows.into_iter().map(
        |(row, is_active, last_seen_at)| (row.into_record(), is_active, last_seen_at),
      )))
    })
    .await
}

/// One record as the columns carry it, before it is narrowed.
struct StoredRow {
  device_id: String,
  display_name: String,
  model: Option<String>,
  protocol: Option<String>,
  capacity_bytes: Option<i64>,
  date: String,
  health_status: String,
  warning_level: String,
  warning_reasons: Option<String>,
  temperature_celsius: Option<f64>,
  power_on_hours: Option<i64>,
  percentage_used: Option<f64>,
  available_spare_percent: Option<f64>,
  reallocated_sector_count: Option<i64>,
  current_pending_sector_count: Option<i64>,
  offline_uncorrectable_count: Option<i64>,
  media_errors: Option<i64>,
  error_log_entries: Option<i64>,
  unsafe_shutdown_count: Option<i64>,
  host_writes_bytes: Option<i64>,
  collected_at: String,
}

/// How many columns [`StoredRow::decode`] reads; columns a reader selects
/// after the record start at this index.
const RECORD_COLUMN_COUNT: usize = 21;

impl StoredRow {
  /// The [`RECORD_COLUMNS`].
  fn decode(row: &duckdb::Row<'_>) -> duckdb::Result<Self> {
    Ok(Self {
      device_id: row.get(0)?,
      display_name: row.get(1)?,
      model: row.get(2)?,
      protocol: row.get(3)?,
      capacity_bytes: row.get(4)?,
      date: row.get(5)?,
      health_status: row.get(6)?,
      warning_level: row.get(7)?,
      warning_reasons: row.get(8)?,
      temperature_celsius: row.get(9)?,
      power_on_hours: row.get(10)?,
      percentage_used: row.get(11)?,
      available_spare_percent: row.get(12)?,
      reallocated_sector_count: row.get(13)?,
      current_pending_sector_count: row.get(14)?,
      offline_uncorrectable_count: row.get(15)?,
      media_errors: row.get(16)?,
      error_log_entries: row.get(17)?,
      unsafe_shutdown_count: row.get(18)?,
      host_writes_bytes: row.get(19)?,
      collected_at: row.get(20)?,
    })
  }

  /// A negative or oversized count becomes `None` rather than a wrapped number,
  /// a double is narrowed back to the `f32` the collector produced, and
  /// `warning_reasons` that is not a JSON array of strings degrades to an empty
  /// list rather than failing the whole read.
  fn into_record(self) -> StorageHealthRecord {
    StorageHealthRecord {
      device_id: self.device_id,
      display_name: self.display_name,
      model: self.model,
      protocol: self.protocol,
      capacity_bytes: from_i64(self.capacity_bytes),
      date: self.date,
      health_status: parse_health_status(&self.health_status),
      warning_level: parse_warning_level(&self.warning_level),
      temperature_celsius: self.temperature_celsius.map(|value| value as f32),
      power_on_hours: from_i64(self.power_on_hours),
      percentage_used: self.percentage_used.map(|value| value as f32),
      available_spare_percent: self.available_spare_percent.map(|value| value as f32),
      reallocated_sector_count: from_i64(self.reallocated_sector_count),
      current_pending_sector_count: from_i64(self.current_pending_sector_count),
      offline_uncorrectable_count: from_i64(self.offline_uncorrectable_count),
      media_errors: from_i64(self.media_errors),
      error_log_entries: from_i64(self.error_log_entries),
      unsafe_shutdown_count: from_i64(self.unsafe_shutdown_count),
      host_writes_bytes: from_i64(self.host_writes_bytes),
      warning_reasons: self
        .warning_reasons
        .and_then(|value| serde_json::from_str::<Vec<String>>(&value).ok())
        .unwrap_or_default(),
      collected_at: self.collected_at,
    }
  }
}

/// Folds rows ordered by device and date into one history per device.
fn group_by_device(
  rows: impl IntoIterator<Item = (StorageHealthRecord, bool, Option<String>)>,
) -> Vec<StorageHealthDeviceHistory> {
  let mut histories: Vec<StorageHealthDeviceHistory> = Vec::new();
  for (record, is_active, last_seen_at) in rows {
    match histories.last_mut() {
      Some(history) if history.device_id == record.device_id => {
        history.records.push(record);
      }
      _ => histories.push(StorageHealthDeviceHistory {
        device_id: record.device_id.clone(),
        is_active,
        last_seen_at,
        records: vec![record],
      }),
    }
  }
  histories
}

/// A count too large for a signed 64-bit integer is stored as NULL.
fn to_i64(value: Option<u64>) -> Option<i64> {
  value.and_then(|v| i64::try_from(v).ok())
}

fn from_i64(value: Option<i64>) -> Option<u64> {
  value.and_then(|v| u64::try_from(v).ok())
}

fn parse_health_status(value: &str) -> StorageHealthStatus {
  match value {
    "good" => StorageHealthStatus::Good,
    "warning" => StorageHealthStatus::Warning,
    "critical" => StorageHealthStatus::Critical,
    _ => StorageHealthStatus::Unknown,
  }
}

fn parse_warning_level(value: &str) -> StorageWarningLevel {
  match value {
    "none" => StorageWarningLevel::None,
    "warning" => StorageWarningLevel::Warning,
    "critical" => StorageWarningLevel::Critical,
    _ => StorageWarningLevel::Unknown,
  }
}

/// The devices, then the records, inside a caller's transaction.
///
/// Device rows are only written as the identity half of a record, so a
/// collection that produced no records writes no devices either.
fn insert_in(
  transaction: &NativeTransactionContext<'_, '_>,
  devices: &[StorageDeviceRecord],
  records: &[StorageHealthRecordDraft],
) -> Result<(), NativeDatabaseError> {
  if devices.is_empty() || records.is_empty() {
    return Ok(());
  }
  let connection = transaction.connection();

  // `serial_hash` is the one column the conflict clause does not simply
  // overwrite: a collector running without the privileges that expose the
  // serial number reports `None`, and forgetting the hash the privileged run
  // established would break the device identity a returning disk is
  // recognised by. `first_seen_at` is likewise absent from the update set -
  // it is the first sighting, not the latest one.
  let mut device_statement = connection
    .prepare(
      "INSERT INTO storage_devices (
         id,
         display_name,
         model,
         serial_hash,
         protocol,
         capacity_bytes,
         first_seen_at,
         last_seen_at,
         is_active
       )
       VALUES (?, ?, ?, ?, ?, ?, ?, ?, 1)
       ON CONFLICT (id) DO UPDATE SET
         display_name = excluded.display_name,
         model = excluded.model,
         serial_hash = COALESCE(excluded.serial_hash, storage_devices.serial_hash),
         protocol = excluded.protocol,
         capacity_bytes = excluded.capacity_bytes,
         last_seen_at = excluded.last_seen_at,
         is_active = 1",
    )
    .map_err(|error| {
      NativeDatabaseError::duckdb("prepare the storage device upsert", error)
    })?;
  for device in devices {
    transaction.check_cancelled()?;
    device_statement
      .execute(params![
        device.id.as_str(),
        device.display_name.as_str(),
        device.model.as_deref(),
        device.serial_hash.as_deref(),
        device.protocol.as_deref(),
        to_i64(device.capacity_bytes),
        device.first_seen_at.as_str(),
        device.last_seen_at.as_str()
      ])
      .map_err(|error| NativeDatabaseError::duckdb("upsert a storage device", error))?;
  }

  let mut record_statement = connection
    .prepare(
      "INSERT INTO storage_health_daily_records (
         id,
         device_id,
         date,
         health_status,
         warning_level,
         warning_reasons,
         temperature_celsius,
         power_on_hours,
         percentage_used,
         available_spare_percent,
         reallocated_sector_count,
         current_pending_sector_count,
         offline_uncorrectable_count,
         media_errors,
         error_log_entries,
         unsafe_shutdown_count,
         host_writes_bytes,
         collected_at
       )
       VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
       ON CONFLICT (device_id, date) DO UPDATE SET
         health_status = excluded.health_status,
         warning_level = excluded.warning_level,
         warning_reasons = excluded.warning_reasons,
         temperature_celsius = excluded.temperature_celsius,
         power_on_hours = excluded.power_on_hours,
         percentage_used = excluded.percentage_used,
         available_spare_percent = excluded.available_spare_percent,
         reallocated_sector_count = excluded.reallocated_sector_count,
         current_pending_sector_count = excluded.current_pending_sector_count,
         offline_uncorrectable_count = excluded.offline_uncorrectable_count,
         media_errors = excluded.media_errors,
         error_log_entries = excluded.error_log_entries,
         unsafe_shutdown_count = excluded.unsafe_shutdown_count,
         host_writes_bytes = excluded.host_writes_bytes,
         collected_at = excluded.collected_at",
    )
    .map_err(|error| {
      NativeDatabaseError::duckdb("prepare the storage health record upsert", error)
    })?;
  for record in records {
    transaction.check_cancelled()?;
    let id = transaction.next_id(RECORDS_TABLE)?;
    let warning_reasons =
      serde_json::to_string(&record.warning_reasons).unwrap_or_else(|_| "[]".into());
    // A NaN is no reading, so it is stored as the gap an absent one leaves.
    let reading =
      |value: Option<f32>| value.and_then(|value| sqlite_real_binding(f64::from(value)));
    record_statement
      .execute(params![
        id,
        record.device_id.as_str(),
        record.date.as_str(),
        record.health_status.as_str(),
        record.warning_level.as_str(),
        warning_reasons.as_str(),
        reading(record.temperature_celsius),
        to_i64(record.power_on_hours),
        reading(record.percentage_used),
        reading(record.available_spare_percent),
        to_i64(record.reallocated_sector_count),
        to_i64(record.current_pending_sector_count),
        to_i64(record.offline_uncorrectable_count),
        to_i64(record.media_errors),
        to_i64(record.error_log_entries),
        to_i64(record.unsafe_shutdown_count),
        to_i64(record.host_writes_bytes),
        record.collected_at.as_str()
      ])
      .map_err(|error| {
        NativeDatabaseError::duckdb("upsert a storage health record", error)
      })?;
  }
  Ok(())
}

/// Clear every active flag and re-set the ones the caller enumerated.
///
/// Empty means "nothing was enumerated", which is uncertainty rather than
/// evidence that every disk went away, so it clears nothing.
fn update_active_devices_in(
  transaction: &NativeTransactionContext<'_, '_>,
  active_device_ids: &[String],
) -> Result<(), NativeDatabaseError> {
  if active_device_ids.is_empty() {
    return Ok(());
  }
  let connection = transaction.connection();
  connection
    .execute("UPDATE storage_devices SET is_active = 0", [])
    .map_err(|error| {
      NativeDatabaseError::duckdb("clear the storage device active flags", error)
    })?;
  let mut statement = connection
    .prepare("UPDATE storage_devices SET is_active = 1 WHERE id = ?")
    .map_err(|error| {
      NativeDatabaseError::duckdb("prepare the storage device activation", error)
    })?;
  for device_id in active_device_ids {
    transaction.check_cancelled()?;
    statement
      .execute(params![device_id.as_str()])
      .map_err(|error| NativeDatabaseError::duckdb("activate a storage device", error))?;
  }
  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::database::test_database::{RetentionEdges, TestDatabase, day};

  const SEEN: &str = "2026-05-10T00:00:00Z";

  fn device(id: &str) -> StorageDeviceRecord {
    StorageDeviceRecord {
      id: id.to_owned(),
      display_name: format!("Device {id}"),
      model: Some("Example SSD".to_owned()),
      serial_hash: Some(format!("serial-{id}")),
      protocol: Some("NVMe".to_owned()),
      capacity_bytes: Some(1_000_000),
      first_seen_at: SEEN.to_owned(),
      last_seen_at: SEEN.to_owned(),
    }
  }

  fn named(id: &str, display_name: &str) -> StorageDeviceRecord {
    StorageDeviceRecord {
      display_name: display_name.to_owned(),
      ..device(id)
    }
  }

  fn record(device_id: &str, date: &str) -> StorageHealthRecordDraft {
    StorageHealthRecordDraft {
      device_id: device_id.to_owned(),
      date: date.to_owned(),
      health_status: StorageHealthStatus::Good,
      warning_level: StorageWarningLevel::None,
      temperature_celsius: Some(38.0),
      power_on_hours: Some(120),
      percentage_used: None,
      available_spare_percent: None,
      reallocated_sector_count: None,
      current_pending_sector_count: None,
      offline_uncorrectable_count: None,
      media_errors: None,
      error_log_entries: None,
      unsafe_shutdown_count: None,
      host_writes_bytes: None,
      warning_reasons: Vec::new(),
      collected_at: SEEN.to_owned(),
    }
  }

  fn warned(
    device_id: &str,
    warning_level: StorageWarningLevel,
  ) -> StorageHealthRecordDraft {
    StorageHealthRecordDraft {
      warning_level,
      ..record(device_id, "2026-05-10")
    }
  }

  impl TestDatabase {
    async fn insert_health(
      &self,
      devices: Vec<StorageDeviceRecord>,
      records: Vec<StorageHealthRecordDraft>,
    ) {
      insert_daily_records(self, NativeCancellation::new(), devices, records)
        .await
        .unwrap();
    }

    async fn refresh(
      &self,
      active: &[&str],
      devices: Vec<StorageDeviceRecord>,
      records: Vec<StorageHealthRecordDraft>,
    ) {
      let active = active.iter().map(|id| (*id).to_owned()).collect();
      refresh_daily_records(self, NativeCancellation::new(), active, devices, records)
        .await
        .unwrap();
    }

    async fn latest(&self) -> Vec<StorageHealthRecord> {
      latest_records(self, NativeCancellation::new())
        .await
        .unwrap()
    }

    async fn latest_ids(&self) -> Vec<String> {
      let latest = self.latest().await;
      latest.into_iter().map(|record| record.device_id).collect()
    }

    async fn history(&self, since: &str) -> Vec<StorageHealthDeviceHistory> {
      records_since(self, NativeCancellation::new(), day(since))
        .await
        .unwrap()
    }
  }

  #[tokio::test]
  async fn a_database_without_records_answers_with_none() {
    let database = TestDatabase::open().await;

    assert_eq!(database.latest().await, Vec::new());
    assert_eq!(database.history("2026-05-10").await, Vec::new());
    let deleted = delete_old_data(&database, NativeCancellation::new(), 0).await;
    assert_eq!(deleted.unwrap(), 0);
  }

  #[tokio::test]
  async fn every_column_of_a_record_is_read_back() {
    let database = TestDatabase::open().await;
    let draft = StorageHealthRecordDraft {
      health_status: StorageHealthStatus::Warning,
      warning_level: StorageWarningLevel::Warning,
      temperature_celsius: Some(51.25),
      power_on_hours: Some(1),
      percentage_used: Some(11.5),
      available_spare_percent: Some(88.5),
      reallocated_sector_count: Some(2),
      current_pending_sector_count: Some(3),
      offline_uncorrectable_count: Some(4),
      media_errors: Some(5),
      error_log_entries: Some(6),
      unsafe_shutdown_count: Some(7),
      host_writes_bytes: Some(8),
      warning_reasons: vec!["Hot".to_owned(), "Worn".to_owned()],
      collected_at: "2026-05-10T09:00:00Z".to_owned(),
      ..record("disk", "2026-05-10")
    };

    database
      .insert_health(vec![device("disk")], vec![draft])
      .await;

    assert_eq!(
      database.latest().await,
      vec![StorageHealthRecord {
        device_id: "disk".to_owned(),
        display_name: "Device disk".to_owned(),
        model: Some("Example SSD".to_owned()),
        protocol: Some("NVMe".to_owned()),
        capacity_bytes: Some(1_000_000),
        date: "2026-05-10".to_owned(),
        health_status: StorageHealthStatus::Warning,
        warning_level: StorageWarningLevel::Warning,
        temperature_celsius: Some(51.25),
        power_on_hours: Some(1),
        percentage_used: Some(11.5),
        available_spare_percent: Some(88.5),
        reallocated_sector_count: Some(2),
        current_pending_sector_count: Some(3),
        offline_uncorrectable_count: Some(4),
        media_errors: Some(5),
        error_log_entries: Some(6),
        unsafe_shutdown_count: Some(7),
        host_writes_bytes: Some(8),
        warning_reasons: vec!["Hot".to_owned(), "Worn".to_owned()],
        collected_at: "2026-05-10T09:00:00Z".to_owned(),
      }]
    );
  }

  /// The first collection of a day can fail to read the health of a disk. A later
  /// one that can read it replaces the record.
  #[tokio::test]
  async fn a_later_collection_replaces_the_record_of_the_day() {
    let database = TestDatabase::open().await;
    let unread = StorageHealthRecordDraft {
      health_status: StorageHealthStatus::Unknown,
      warning_level: StorageWarningLevel::Unknown,
      temperature_celsius: None,
      ..record("disk", "2026-05-10")
    };

    database
      .insert_health(vec![device("disk")], vec![unread])
      .await;
    database
      .insert_health(vec![device("disk")], vec![record("disk", "2026-05-10")])
      .await;

    assert_eq!(database.count(RECORDS_TABLE).await, 1);
    let latest = database.latest().await;
    assert_eq!(latest[0].health_status, StorageHealthStatus::Good);
    assert_eq!(latest[0].temperature_celsius, Some(38.0));
  }

  /// A collector without the privileges to read the serial number must not erase
  /// the hash that a disk which returns is recognised by.
  #[tokio::test]
  async fn a_device_seen_again_keeps_its_first_sighting_and_serial() {
    let database = TestDatabase::open().await;
    database
      .insert_health(vec![device("disk")], vec![record("disk", "2026-05-10")])
      .await;

    let again = StorageDeviceRecord {
      serial_hash: None,
      first_seen_at: "2026-05-11T00:00:00Z".to_owned(),
      last_seen_at: "2026-05-11T00:00:00Z".to_owned(),
      ..named("disk", "Renamed")
    };
    database
      .insert_health(vec![again], vec![record("disk", "2026-05-11")])
      .await;

    let stored = database
      .rows(
        "SELECT display_name, serial_hash, first_seen_at, last_seen_at
         FROM storage_devices",
        |row| {
          Ok([
            row.get::<_, String>(0)?,
            row.get(1)?,
            row.get(2)?,
            row.get(3)?,
          ])
        },
      )
      .await;
    assert_eq!(
      stored,
      vec![["Renamed", "serial-disk", SEEN, "2026-05-11T00:00:00Z"].map(str::to_owned)]
    );
  }

  #[tokio::test]
  async fn a_replaced_record_still_takes_an_id() {
    let database = TestDatabase::open().await;
    for date in ["2026-05-10", "2026-05-10", "2026-05-11"] {
      database
        .insert_health(vec![device("disk")], vec![record("disk", date)])
        .await;
    }

    let ids = database
      .rows(
        format!("SELECT id FROM {RECORDS_TABLE} ORDER BY id"),
        |row| row.get::<_, i64>(0),
      )
      .await;
    assert_eq!(ids, vec![1, 3]);
  }

  #[tokio::test]
  async fn the_worst_warning_comes_first_and_then_the_name() {
    let database = TestDatabase::open().await;
    let ids = ["none", "unknown", "warning", "critical"];
    database
      .insert_health(
        ids.map(device).to_vec(),
        vec![
          warned("none", StorageWarningLevel::None),
          warned("unknown", StorageWarningLevel::Unknown),
          warned("warning", StorageWarningLevel::Warning),
          warned("critical", StorageWarningLevel::Critical),
        ],
      )
      .await;

    assert_eq!(
      database.latest_ids().await,
      ["critical", "warning", "unknown", "none"]
    );
  }

  /// DuckDB's own `NOCASE` answers `Ábc, ábc, Älpha, älpha` here.
  #[tokio::test]
  async fn names_are_ordered_by_folding_only_the_ascii_letters() {
    let database = TestDatabase::open().await;
    let names = ["älpha", "ábc", "Älpha", "Ábc", "beta", "Alpha", "_disk"];
    database
      .insert_health(
        names.map(|name| named(name, name)).to_vec(),
        names.map(|name| record(name, "2026-05-10")).to_vec(),
      )
      .await;

    assert_eq!(
      database.latest_ids().await,
      ["_disk", "Alpha", "beta", "Ábc", "Älpha", "ábc", "älpha"]
    );
  }

  #[tokio::test]
  async fn a_refresh_lists_only_the_devices_it_found() {
    let database = TestDatabase::open().await;
    database
      .insert_health(
        vec![device("a"), device("b")],
        vec![record("a", "2026-05-10"), record("b", "2026-05-10")],
      )
      .await;

    database.refresh(&["a"], Vec::new(), Vec::new()).await;
    assert_eq!(database.latest_ids().await, ["a"]);

    // The device that is gone stays gone, even beside a record for it.
    database
      .refresh(&["a"], vec![device("b")], vec![record("b", "2026-05-11")])
      .await;
    assert_eq!(database.latest_ids().await, ["a"]);

    database
      .refresh(
        &["a", "b"],
        vec![device("b")],
        vec![record("b", "2026-05-12")],
      )
      .await;
    assert_eq!(database.latest_ids().await, ["a", "b"]);
    assert_eq!(database.latest().await[1].date, "2026-05-12");
  }

  /// To find no device at all is a failure to look, not a machine without disks.
  #[tokio::test]
  async fn a_refresh_that_found_nothing_hides_no_device() {
    let database = TestDatabase::open().await;
    database
      .insert_health(vec![device("a")], vec![record("a", "2026-05-10")])
      .await;

    database.refresh(&[], Vec::new(), Vec::new()).await;
    database
      .refresh(&[], vec![device("b")], vec![record("b", "2026-05-10")])
      .await;

    assert_eq!(database.latest_ids().await, ["a", "b"]);
  }

  #[tokio::test]
  async fn a_device_without_a_record_is_not_written() {
    let database = TestDatabase::open().await;
    database.insert_health(vec![device("a")], Vec::new()).await;
    assert_eq!(database.count("storage_devices").await, 0);
  }

  #[tokio::test]
  async fn a_failed_record_leaves_nothing_of_its_collection() {
    let database = TestDatabase::open().await;

    let failed = insert_daily_records(
      &database,
      NativeCancellation::new(),
      vec![device("known")],
      vec![
        record("known", "2026-05-10"),
        // No device row carries this id, which the foreign key refuses.
        record("unknown", "2026-05-10"),
      ],
    )
    .await;

    assert!(failed.is_err());
    assert_eq!(database.count("storage_devices").await, 0);
    assert_eq!(database.count(RECORDS_TABLE).await, 0);
  }

  #[tokio::test]
  async fn a_nan_is_stored_as_the_gap_an_absent_reading_leaves() {
    let database = TestDatabase::open().await;
    let draft = StorageHealthRecordDraft {
      temperature_celsius: Some(f32::NAN),
      percentage_used: None,
      available_spare_percent: Some(f32::INFINITY),
      ..record("disk", "2026-05-10")
    };

    database
      .insert_health(vec![device("disk")], vec![draft])
      .await;

    let latest = database.latest().await;
    assert_eq!(latest[0].temperature_celsius, None);
    assert_eq!(latest[0].percentage_used, None);
    assert_eq!(latest[0].available_spare_percent, Some(f32::INFINITY));
  }

  #[tokio::test]
  async fn a_history_keeps_its_gaps_and_the_devices_that_are_gone() {
    let database = TestDatabase::open().await;
    database
      .insert_health(
        vec![device("a"), device("b")],
        vec![
          record("b", "2026-05-10"),
          record("a", "2026-05-12"),
          // The app did not run on 2026-05-11.
          record("a", "2026-05-10"),
          record("a", "2026-05-09"),
        ],
      )
      .await;
    database.refresh(&["a"], Vec::new(), Vec::new()).await;

    let histories = database.history("2026-05-10").await;

    let found: Vec<_> = histories
      .iter()
      .map(|history| {
        let dates: Vec<_> = history
          .records
          .iter()
          .map(|row| row.date.as_str())
          .collect();
        (history.device_id.as_str(), history.is_active, dates)
      })
      .collect();
    assert_eq!(
      found,
      vec![
        ("a", true, vec!["2026-05-10", "2026-05-12"]),
        ("b", false, vec!["2026-05-10"]),
      ]
    );
    assert_eq!(histories[0].last_seen_at.as_deref(), Some(SEEN));
  }

  #[tokio::test]
  async fn a_cleanup_keeps_the_days_of_the_retention_period_and_every_device() {
    let database = TestDatabase::open().await;
    let edges = RetentionEdges::of(30);
    let (expired, kept) = (date_key(edges.expired), date_key(edges.oldest_kept));
    database
      .insert_health(
        vec![device("gone"), device("kept")],
        vec![record("gone", &expired), record("kept", &kept)],
      )
      .await;

    let deleted = delete_old_data(&database, NativeCancellation::new(), 30).await;

    assert_eq!(deleted.unwrap(), 1);
    assert_eq!(database.latest_ids().await, ["kept"]);
    assert_eq!(database.count("storage_devices").await, 2);
  }
}
