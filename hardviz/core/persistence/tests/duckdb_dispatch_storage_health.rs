//! The Storage Health family through the dispatch boundary (#2134).
//! `duckdb_storage_health.rs` has the rules of the family itself.
//!
//! Identities are producer-shaped (`storage_device_id`), for the reason
//! `duckdb_storage_health.rs`'s module doc gives: a fixture with an invented
//! id shape would certify routing against an id namespace production never
//! writes.

mod selected_database;

use hardviz_core::models::hardware::{
  SmartDiskInfo, SmartHealthStatus, StorageDeviceRecord, StorageHealthRecordDraft,
  StorageHealthStatus, StorageWarningLevel,
};
use hardviz_core::settings::STORAGE_HEALTH_IDENTITY_HASH_KEY_BYTES;
use hardviz_core::storage_health::storage_device_id;
use hardviz_persistence::database::dispatch;
use selected_database::SelectedDatabase;

const IDENTITY_HASH_KEY: [u8; STORAGE_HEALTH_IDENTITY_HASH_KEY_BYTES] = [0x11; 32];

fn disk(device_name: &str) -> SmartDiskInfo {
  SmartDiskInfo {
    device_name: device_name.to_owned(),
    device_type: Some("nvme".to_owned()),
    protocol: Some("NVMe".to_owned()),
    model_name: Some("Dispatch Test SSD".to_owned()),
    serial_number: Some(format!("SERIAL-{device_name}")),
    firmware_version: None,
    capacity_bytes: Some(1_000_000_000),
    health_status: SmartHealthStatus::Passed,
    temperature_celsius: Some(35),
    power_on_hours: Some(10),
    power_cycle_count: Some(1),
    attributes: Vec::new(),
  }
}

fn device(id: &str) -> StorageDeviceRecord {
  StorageDeviceRecord {
    id: id.to_owned(),
    display_name: "Dispatch Test SSD".to_owned(),
    model: Some("Dispatch Test SSD".to_owned()),
    serial_hash: None,
    protocol: Some("NVMe".to_owned()),
    capacity_bytes: Some(1_000_000_000),
    first_seen_at: "2026-05-10T00:00:00Z".to_owned(),
    last_seen_at: "2026-05-10T00:00:00Z".to_owned(),
  }
}

fn record(device_id: &str, date: &str) -> StorageHealthRecordDraft {
  StorageHealthRecordDraft {
    device_id: device_id.to_owned(),
    date: date.to_owned(),
    health_status: StorageHealthStatus::Good,
    warning_level: StorageWarningLevel::None,
    temperature_celsius: Some(35.0),
    power_on_hours: Some(10),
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
    collected_at: "2026-05-10T00:00:00Z".to_owned(),
  }
}

#[tokio::test]
async fn dispatch_routes_storage_health_to_the_native_database() {
  let _database = SelectedDatabase::open().await;

  let device_id = storage_device_id(&disk("disk-a"), &IDENTITY_HASH_KEY);

  dispatch::storage_health::insert_daily_records(
    vec![device(&device_id)],
    vec![record(&device_id, "2026-05-10")],
  )
  .await
  .unwrap();

  let recorded = dispatch::storage_health::latest_records().await.unwrap();
  let seeded: Vec<_> = recorded
    .iter()
    .filter(|record| record.device_id == device_id)
    .collect();
  assert_eq!(seeded.len(), 1);
  assert_eq!(seeded[0].date, "2026-05-10");

  dispatch::storage_health::refresh_daily_records(
    std::slice::from_ref(&device_id),
    vec![device(&device_id)],
    vec![record(&device_id, "2026-05-11")],
  )
  .await
  .unwrap();

  let after_refresh = dispatch::storage_health::latest_records().await.unwrap();
  let latest_for_device = after_refresh
    .iter()
    .find(|record| record.device_id == device_id)
    .expect("the device must still be listed");
  assert_eq!(latest_for_device.date, "2026-05-11");

  // The history read is routed too.
  let since = chrono::NaiveDate::from_ymd_opt(2026, 5, 10).unwrap();
  let history = dispatch::storage_health::records_since(since)
    .await
    .unwrap();
  let device_history = history
    .iter()
    .find(|history| history.device_id == device_id)
    .expect("the device must have a history");
  let dates: Vec<&str> = device_history
    .records
    .iter()
    .map(|record| record.date.as_str())
    .collect();
  assert_eq!(dates, vec!["2026-05-10", "2026-05-11"]);

  // Retention through the boundary also reaches the native database: deleting
  // everything (a huge retention window's complement - 0 days back) removes
  // the row dispatch just wrote, proving `delete_old_data` is routed too.
  dispatch::storage_health::delete_old_data(0).await.unwrap();
  let after_delete = dispatch::storage_health::latest_records().await.unwrap();
  assert!(
    !after_delete
      .iter()
      .any(|record| record.device_id == device_id),
    "retention through the boundary must reach the native database"
  );
}
