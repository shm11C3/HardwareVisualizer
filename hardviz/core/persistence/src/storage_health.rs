//! Daily storage health record worker, which also samples volume capacity
//! (see [`crate::volume_capacity`]).

use std::sync::Arc;
use tokio::runtime::Handle;
use tokio::sync::watch;
use tokio::task::JoinHandle;
use tokio::time::{Duration, MissedTickBehavior, interval};

use crate::database::dispatch;
use crate::volume_capacity::{VolumeCapacitySchedule, record_volume_capacity};
use hardviz_core::models::SmartInfoCollectionOutcome;
use hardviz_core::models::hardware::{
  SmartDiskInfo, SmartHealthStatus, StorageDeviceRecord, StorageHealthRecordDraft,
  StorageHealthStatus, StorageWarningLevel,
};
use hardviz_core::settings::STORAGE_HEALTH_IDENTITY_HASH_KEY_BYTES;
use hardviz_core::storage_health::{
  StorageWarningReason, attr_value_f32, attr_value_u64, storage_device_id,
  storage_serial_hash, unread_drive_ids, worst_level,
};
use hardviz_core::{log_error, log_info};

const STORAGE_HEALTH_CHECK_INTERVAL_SECONDS: u64 = 60;
/// NVMe reports Data Units Written in thousands of 512-byte units.
const NVME_DATA_UNIT_BYTES: u64 = 512_000;

/// Hears what every check of the drives found, whether it could read them or not.
pub type StorageHealthCheckSink =
  Arc<dyn Fn(&SmartInfoCollectionOutcome) + Send + Sync + 'static>;

/// Checks run one after another. An older one could otherwise finish last and have
/// the sink replace what a newer one found.
static CHECK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

struct StorageHealthCollection {
  devices: Vec<StorageDeviceRecord>,
  records: Vec<StorageHealthRecordDraft>,
  /// See [`found_device_ids`].
  found_device_ids: Vec<String>,
}

pub struct StorageHealthController {
  handle: JoinHandle<()>,
  stop_tx: watch::Sender<bool>,
  retention_days: watch::Sender<u32>,
}

impl StorageHealthController {
  pub fn setup(
    runtime: Handle,
    retention_days: u32,
    identity_hash_key: [u8; STORAGE_HEALTH_IDENTITY_HASH_KEY_BYTES],
  ) -> Self {
    Self::setup_with_check_sink(runtime, retention_days, identity_hash_key, None)
  }

  pub fn setup_with_check_sink(
    runtime: Handle,
    retention_days: u32,
    identity_hash_key: [u8; STORAGE_HEALTH_IDENTITY_HASH_KEY_BYTES],
    check_sink: Option<StorageHealthCheckSink>,
  ) -> Self {
    let (stop_tx, mut stop_rx) = watch::channel(false);
    let (retention_days, kept_days) = watch::channel(retention_days);

    let handle = runtime.spawn(async move {
      let kept_days = || *kept_days.borrow();
      let today = local_date_string();
      run_daily_record_for_date(
        kept_days(),
        &today,
        &identity_hash_key,
        check_sink.as_ref(),
      )
      .await;
      let mut last_checked_date = Some(today);
      let mut capacity_schedule = VolumeCapacitySchedule::default();
      if capacity_schedule.take_due(tokio::time::Instant::now()) {
        run_volume_capacity_sample(kept_days(), &identity_hash_key).await;
      }

      let mut ticker =
        interval(Duration::from_secs(STORAGE_HEALTH_CHECK_INTERVAL_SECONDS));
      ticker.set_missed_tick_behavior(MissedTickBehavior::Skip);
      ticker.tick().await;

      loop {
        tokio::select! {
          biased;
          changed = stop_rx.changed() => {
            if changed.is_err() || *stop_rx.borrow() {
              log_info!(
                "storage health worker shutdown signal received",
                "persistence::storage_health",
                None::<&str>
              );
              break;
            }
          }
          _ = ticker.tick() => {
            let today = local_date_string();
            if last_checked_date.as_deref() != Some(today.as_str()) {
              run_daily_record_for_date(
                kept_days(),
                &today,
                &identity_hash_key,
                check_sink.as_ref(),
              ).await;
              last_checked_date = Some(today);
            }
            if capacity_schedule.take_due(tokio::time::Instant::now()) {
              run_volume_capacity_sample(kept_days(), &identity_hash_key).await;
            }
          }
        }
      }
    });

    Self {
      handle,
      stop_tx,
      retention_days,
    }
  }

  /// Keep records for `days` from now on if that is longer than so far. The
  /// worker deletes every day, so a longer period that waited for the next start
  /// would lose records the user just asked to keep. A shorter one does wait,
  /// which leaves time to correct a mistake.
  pub fn extend_retention(&self, days: u32) {
    self.retention_days.send_if_modified(|current| {
      let is_longer = days > *current;
      if is_longer {
        *current = days;
      }
      is_longer
    });
  }

  /// How long the worker keeps the records now.
  pub fn retention_days(&self) -> u32 {
    *self.retention_days.borrow()
  }

  pub async fn terminate(self) {
    let _ = self.stop_tx.send(true);
    let _ = self.handle.await;
  }
}

/// One volume capacity pass of the background worker. Capacity history shares
/// the Storage Health Retention Period for its daily records.
async fn run_volume_capacity_sample(
  retention_days: u32,
  identity_hash_key: &[u8; STORAGE_HEALTH_IDENTITY_HASH_KEY_BYTES],
) {
  if let Err(e) = record_volume_capacity(retention_days, identity_hash_key).await {
    log_error!(
      "Failed to record volume capacity",
      "persistence::storage_health::run_volume_capacity_sample",
      Some(e)
    );
  }
}

async fn run_daily_record_for_date(
  retention_days: u32,
  date: &str,
  identity_hash_key: &[u8; STORAGE_HEALTH_IDENTITY_HASH_KEY_BYTES],
  check_sink: Option<&StorageHealthCheckSink>,
) {
  let collection =
    match collect_storage_health_for_date(date, identity_hash_key, check_sink).await {
      Ok(collection) => collection,
      Err(e) => {
        log_error!(
          "Failed to collect storage health info",
          "persistence::storage_health::run_daily_record_for_date",
          Some(e)
        );
        return;
      }
    };

  if let Err(e) =
    store_storage_health_collection(retention_days, Vec::new(), collection).await
  {
    log_error!(
      "Failed to store storage health daily records",
      "persistence::storage_health::run_daily_record_for_date",
      Some(e)
    );
  }
}

/// Drives that are neither in `listed_device_ids` nor found by the check leave the
/// current ones (see [`present_device_ids`]).
///
/// The dispatch write itself takes out a
/// [`dispatch::acquire_write_permit`] (see [`store_storage_health_collection`])
/// rather than this function checking writability up front: the blocking
/// SMART collection above it can run for a while, and a check taken any
/// earlier (here, or at the caller's own entry) would leave that whole
/// collection as an unguarded window a conversion can start and reach
/// `Converting` within (#2271).
pub async fn refresh_storage_health_for_date(
  retention_days: u32,
  date: &str,
  identity_hash_key: &[u8; STORAGE_HEALTH_IDENTITY_HASH_KEY_BYTES],
  listed_device_ids: Vec<String>,
  check_sink: Option<&StorageHealthCheckSink>,
) -> Result<(), String> {
  let collection =
    collect_storage_health_for_date(date, identity_hash_key, check_sink).await?;
  let active_device_ids = present_device_ids(
    listed_device_ids,
    &collection.found_device_ids,
    cfg!(target_os = "windows"),
  );
  store_storage_health_collection(retention_days, active_device_ids, collection).await
}

pub fn local_storage_health_date_string() -> String {
  local_date_string()
}

async fn collect_storage_health_for_date(
  date: &str,
  identity_hash_key: &[u8; STORAGE_HEALTH_IDENTITY_HASH_KEY_BYTES],
  check_sink: Option<&StorageHealthCheckSink>,
) -> Result<StorageHealthCollection, String> {
  let _turn = CHECK.lock().await;
  let collected_at = chrono::Utc::now().to_rfc3339();
  let outcome = tokio::task::spawn_blocking(collect_platform_smart_info_with_guidance)
    .await
    .map_err(|e| format!("Failed to join storage health collection task: {e}"))?;

  if let Some(sink) = check_sink {
    sink(&outcome);
  }

  let found_device_ids = found_device_ids(&outcome, identity_hash_key);
  let disks = outcome.disks?;

  let (devices, records): (Vec<_>, Vec<_>) = disks
    .iter()
    .map(|disk| build_daily_record(disk, date, &collected_at, identity_hash_key))
    .unzip();

  if records.is_empty() {
    return Err("Storage Health collection returned no disks".to_string());
  }

  Ok(StorageHealthCollection {
    devices,
    records,
    found_device_ids,
  })
}

/// The drives that are there now. Empty when one that is there could be missing, so
/// that none leaves the current ones.
///
/// The list names a drive by the protocol of its own source, so a drive that the
/// check found counts too. Linux and macOS have no list (`has_list`). Where there is
/// one, an empty list means that listing the drives failed.
fn present_device_ids(
  mut listed: Vec<String>,
  found: &[String],
  has_list: bool,
) -> Vec<String> {
  if found.is_empty() || (has_list && listed.is_empty()) {
    return Vec::new();
  }
  listed.extend_from_slice(found);
  listed
}

/// Every drive that a check found, whether it could read it or not. Empty when it
/// read none, when it may have missed one, or when it cannot tell which drive an
/// unread one is.
fn found_device_ids(
  outcome: &SmartInfoCollectionOutcome,
  identity_hash_key: &[u8; STORAGE_HEALTH_IDENTITY_HASH_KEY_BYTES],
) -> Vec<String> {
  let Ok(disks) = &outcome.disks else {
    return Vec::new();
  };
  if outcome.is_partial {
    return Vec::new();
  }
  let read = disks
    .iter()
    .map(|disk| storage_device_id(disk, identity_hash_key));
  let mut ids = read.collect::<Vec<_>>();
  for drive in &outcome.unread_drives {
    let of_drive = unread_drive_ids(drive, identity_hash_key);
    if of_drive.is_empty() {
      return Vec::new();
    }
    ids.extend(of_drive);
  }
  ids
}

/// Holds one [`dispatch::acquire_write_permit`] across both writes below
/// (the record upsert and the retention delete), not just a check before
/// them: `refresh_storage_devices` is the one on-demand write outside the
/// background producers a conversion pauses/drains
/// (`native_conversion::pause_and_drain_producers`), so a permit that were
/// only checked - not held - would let the App's conversion lifecycle owner
/// close the gate and take its candidate snapshot while this write is still
/// in flight, exactly the race #2271 exists to close. The daily background
/// pass (`run_daily_record_for_date`) reaches this too; it is one of the
/// paused producers, so its own permit request never actually waits - the
/// gate is only ever closed after that producer has already stopped.
async fn store_storage_health_collection(
  retention_days: u32,
  active_device_ids: Vec<String>,
  collection: StorageHealthCollection,
) -> Result<(), String> {
  let Some(_permit) = dispatch::acquire_write_permit().await else {
    return Err(
      "the database is unavailable for writing right now (a conversion is in progress)"
        .to_string(),
    );
  };

  let active_device_ids =
    active_device_ids_with_collected_devices(active_device_ids, &collection.devices);
  let result = if active_device_ids.is_empty() {
    dispatch::storage_health::insert_daily_records(collection.devices, collection.records)
      .await
  } else {
    dispatch::storage_health::refresh_daily_records(
      &active_device_ids,
      collection.devices,
      collection.records,
    )
    .await
  };

  result.map_err(|e| format!("Failed to insert storage health daily records: {e}"))?;

  dispatch::storage_health::delete_old_data(retention_days)
    .await
    .map_err(|e| format!("Failed to delete old storage health records: {e}"))
}

fn active_device_ids_with_collected_devices(
  mut active_device_ids: Vec<String>,
  devices: &[StorageDeviceRecord],
) -> Vec<String> {
  if active_device_ids.is_empty() {
    return active_device_ids;
  }

  for device in devices {
    if !active_device_ids.iter().any(|id| id == &device.id) {
      active_device_ids.push(device.id.clone());
    }
  }

  active_device_ids
}

fn build_daily_record(
  disk: &SmartDiskInfo,
  date: &str,
  collected_at: &str,
  identity_hash_key: &[u8; STORAGE_HEALTH_IDENTITY_HASH_KEY_BYTES],
) -> (StorageDeviceRecord, StorageHealthRecordDraft) {
  let device_id = storage_device_id(disk, identity_hash_key);
  let display_name = disk
    .model_name
    .as_deref()
    .filter(|v| !v.trim().is_empty())
    .unwrap_or(&disk.device_name)
    .to_string();
  let serial_hash = storage_serial_hash(disk, identity_hash_key);

  let temperature_celsius = disk.temperature_celsius.map(|v| v as f32);
  let percentage_used = attr_value_f32(disk, None, "Percentage Used");
  let available_spare_percent = attr_value_f32(disk, None, "Available Spare");
  let reallocated_sector_count =
    attr_value_u64(disk, Some(5), "Reallocated Sector Count");
  let current_pending_sector_count =
    attr_value_u64(disk, Some(197), "Current Pending Sector Count");
  let offline_uncorrectable_count =
    attr_value_u64(disk, Some(198), "Offline Uncorrectable Sector Count");
  let media_errors = attr_value_u64(disk, None, "Media Errors");
  let error_log_entries = attr_value_u64(disk, None, "Error Information Log Entries");
  let unsafe_shutdown_count = attr_value_u64(disk, None, "Unsafe Shutdowns");
  let host_writes_bytes = attr_value_u64(disk, None, "Data Units Written")
    .and_then(|units| units.checked_mul(NVME_DATA_UNIT_BYTES));

  let (health_status, warning_level, warning_reasons) =
    classify_record_warnings(RecordSignals {
      smart_health_status: &disk.health_status,
      temperature_celsius,
      percentage_used,
      available_spare_percent,
      reallocated_sector_count,
      current_pending_sector_count,
      offline_uncorrectable_count,
      media_errors,
    });

  (
    StorageDeviceRecord {
      id: device_id.clone(),
      display_name,
      model: disk.model_name.clone(),
      serial_hash,
      protocol: disk.protocol.clone().or_else(|| disk.device_type.clone()),
      capacity_bytes: disk.capacity_bytes,
      first_seen_at: collected_at.to_string(),
      last_seen_at: collected_at.to_string(),
    },
    StorageHealthRecordDraft {
      device_id,
      date: date.to_string(),
      health_status,
      warning_level,
      temperature_celsius,
      power_on_hours: disk.power_on_hours,
      percentage_used,
      available_spare_percent,
      reallocated_sector_count,
      current_pending_sector_count,
      offline_uncorrectable_count,
      media_errors,
      error_log_entries,
      unsafe_shutdown_count,
      host_writes_bytes,
      warning_reasons,
      collected_at: collected_at.to_string(),
    },
  )
}

struct RecordSignals<'a> {
  smart_health_status: &'a SmartHealthStatus,
  temperature_celsius: Option<f32>,
  percentage_used: Option<f32>,
  available_spare_percent: Option<f32>,
  reallocated_sector_count: Option<u64>,
  current_pending_sector_count: Option<u64>,
  offline_uncorrectable_count: Option<u64>,
  media_errors: Option<u64>,
}

fn classify_record_warnings(
  signals: RecordSignals<'_>,
) -> (StorageHealthStatus, StorageWarningLevel, Vec<String>) {
  let base = match signals.smart_health_status {
    SmartHealthStatus::Unknown => StorageWarningLevel::Unknown,
    SmartHealthStatus::Passed | SmartHealthStatus::Failed => StorageWarningLevel::None,
  };
  let is_counted = |count: Option<u64>| count.unwrap_or(0) > 0;
  let has_failed = matches!(signals.smart_health_status, SmartHealthStatus::Failed);
  let reasons: Vec<_> = [
    has_failed.then_some(StorageWarningReason::SmartFailed),
    signals
      .temperature_celsius
      .and_then(StorageWarningReason::of_temperature),
    signals
      .percentage_used
      .and_then(StorageWarningReason::of_percentage_used),
    signals
      .available_spare_percent
      .and_then(StorageWarningReason::of_available_spare),
    is_counted(signals.reallocated_sector_count)
      .then_some(StorageWarningReason::ReallocatedSectors),
    is_counted(signals.current_pending_sector_count)
      .then_some(StorageWarningReason::PendingSectors),
    is_counted(signals.offline_uncorrectable_count)
      .then_some(StorageWarningReason::UncorrectableSectors),
    is_counted(signals.media_errors).then_some(StorageWarningReason::MediaErrors),
  ]
  .into_iter()
  .flatten()
  .collect();

  let level = worst_level(base, reasons.iter().copied());
  let texts = reasons.iter().map(ToString::to_string).collect();
  (level.clone().into(), level, texts)
}

fn local_date_string() -> String {
  chrono::Local::now()
    .date_naive()
    .format("%Y-%m-%d")
    .to_string()
}

#[cfg(target_os = "linux")]
fn collect_platform_smart_info_with_guidance() -> SmartInfoCollectionOutcome {
  hardviz_core::providers::linux::smart::get_smart_info_with_guidance()
}

#[cfg(target_os = "macos")]
fn collect_platform_smart_info_with_guidance() -> SmartInfoCollectionOutcome {
  hardviz_core::providers::macos::smart::get_smart_info_with_guidance()
}

#[cfg(target_os = "windows")]
fn collect_platform_smart_info_with_guidance() -> SmartInfoCollectionOutcome {
  hardviz_core::providers::windows::smart::get_smart_info_with_guidance()
}

#[cfg(test)]
mod tests {
  use super::*;
  use hardviz_core::models::UnreadDrive;
  use hardviz_core::models::hardware::SmartAttribute;

  const TEST_IDENTITY_HASH_KEY: [u8; STORAGE_HEALTH_IDENTITY_HASH_KEY_BYTES] = [0x42; 32];

  #[tokio::test]
  async fn a_running_worker_keeps_records_longer_but_never_shorter() {
    let (retention_days, kept_days) = watch::channel(365);
    let controller = StorageHealthController {
      handle: tokio::spawn(async {}),
      stop_tx: watch::channel(false).0,
      retention_days,
    };
    controller.extend_retention(183);
    assert_eq!(*kept_days.borrow(), 365);
    controller.extend_retention(1825);
    assert_eq!(*kept_days.borrow(), 1825);
  }

  fn disk(attributes: Vec<SmartAttribute>) -> SmartDiskInfo {
    SmartDiskInfo {
      device_name: "/dev/sda".to_string(),
      device_type: Some("sat".to_string()),
      protocol: Some("ATA".to_string()),
      model_name: Some("Example SSD".to_string()),
      serial_number: Some("SERIAL123".to_string()),
      firmware_version: None,
      capacity_bytes: Some(512_110_190_592),
      health_status: SmartHealthStatus::Passed,
      temperature_celsius: Some(40),
      power_on_hours: Some(100),
      power_cycle_count: Some(10),
      attributes,
    }
  }

  fn attr(id: Option<u32>, name: &str, raw: &str) -> SmartAttribute {
    SmartAttribute {
      id,
      name: name.to_string(),
      current: None,
      worst: None,
      threshold: None,
      raw_value: Some(raw.to_string()),
      when_failed: None,
    }
  }

  /// #2271: `store_storage_health_collection` holds a
  /// `dispatch::acquire_write_permit` across its writes rather than only
  /// checking writability beforehand - see its own doc for why a
  /// point-in-time check alone would not stop a conversion from closing
  /// the gate and taking its candidate snapshot while this write is still
  /// in flight. Refusing when no permit is granted needs no pool at all:
  /// the function returns before it ever reaches a dispatch call.
  #[cfg(feature = "duckdb-archive")]
  #[tokio::test]
  async fn store_storage_health_collection_refuses_the_write_while_converting() {
    let _guard = dispatch::test_support::lock_write_gate().await;
    dispatch::set_writable(false).await;

    let collection = StorageHealthCollection {
      devices: Vec::new(),
      records: Vec::new(),
      found_device_ids: Vec::new(),
    };
    let error = store_storage_health_collection(1, Vec::new(), collection)
      .await
      .expect_err("the write must be refused while the gate reports Converting");

    assert!(error.contains("unavailable for writing"), "{error}");

    dispatch::set_writable(true).await;
  }

  #[test]
  fn the_found_drives_are_known_only_when_each_can_be_told_from_the_others() {
    let ids = |outcome: &SmartInfoCollectionOutcome| {
      found_device_ids(outcome, &TEST_IDENTITY_HASH_KEY)
    };
    let read = storage_device_id(&disk(Vec::new()), &TEST_IDENTITY_HASH_KEY);
    let unread = UnreadDrive {
      name: "/dev/nvme0".to_string(),
      protocol: Some("NVMe".to_string()),
      serial_number: Some("UNREAD456".to_string()),
    };
    let mut outcome = SmartInfoCollectionOutcome {
      disks: Ok(vec![disk(Vec::new())]),
      guidance_candidates: Vec::new(),
      unread_drives: Vec::new(),
      is_partial: true,
    };
    assert!(ids(&outcome).is_empty());
    outcome.is_partial = false;
    assert_eq!(ids(&outcome), vec![read.clone()]);

    let of_unread = unread_drive_ids(&unread, &TEST_IDENTITY_HASH_KEY);
    outcome.unread_drives.push(unread);
    assert_eq!(ids(&outcome), [vec![read], of_unread].concat());

    outcome.unread_drives.push(UnreadDrive::named("/dev/sdb"));
    assert!(ids(&outcome).is_empty());

    outcome.unread_drives.clear();
    outcome.disks = Err("Permission denied".to_string());
    assert!(ids(&outcome).is_empty());
  }

  #[test]
  fn a_drive_leaves_only_when_the_ones_that_are_there_are_known() {
    let ids =
      |names: &[&str]| -> Vec<String> { names.iter().map(ToString::to_string).collect() };
    let present = |listed: &[&str], found: &[&str], has_list| {
      present_device_ids(ids(listed), &ids(found), has_list)
    };
    // An unread drive is in the list by another protocol than in its records.
    let both = ids(&["ide:1", "nvme:2", "nvme:2", "sata:1"]);
    assert_eq!(
      present(&["ide:1", "nvme:2"], &["nvme:2", "sata:1"], true),
      both
    );
    assert_eq!(present(&[], &["nvme:2"], false), ids(&["nvme:2"]));
    assert!(present(&[], &["nvme:2"], true).is_empty());
    assert!(present(&["ide:1"], &[], true).is_empty());
  }

  #[test]
  fn active_refresh_ids_include_collected_device_ids() {
    let active_device_ids = active_device_ids_with_collected_devices(
      vec!["live-disk".to_string()],
      &[StorageDeviceRecord {
        id: "daily-disk".to_string(),
        display_name: "Daily Disk".to_string(),
        model: Some("Example SSD".to_string()),
        serial_hash: Some("serial-daily-disk".to_string()),
        protocol: Some("NVMe".to_string()),
        capacity_bytes: Some(1_000_000),
        first_seen_at: "2026-05-10T00:00:00Z".to_string(),
        last_seen_at: "2026-05-10T00:00:00Z".to_string(),
      }],
    );

    assert_eq!(
      active_device_ids,
      vec!["live-disk".to_string(), "daily-disk".to_string()]
    );
  }

  #[test]
  fn empty_active_refresh_ids_preserve_non_authoritative_insert_path() {
    let active_device_ids = active_device_ids_with_collected_devices(
      Vec::new(),
      &[StorageDeviceRecord {
        id: "daily-disk".to_string(),
        display_name: "Daily Disk".to_string(),
        model: Some("Example SSD".to_string()),
        serial_hash: Some("serial-daily-disk".to_string()),
        protocol: Some("NVMe".to_string()),
        capacity_bytes: Some(1_000_000),
        first_seen_at: "2026-05-10T00:00:00Z".to_string(),
        last_seen_at: "2026-05-10T00:00:00Z".to_string(),
      }],
    );

    assert!(active_device_ids.is_empty());
  }

  #[test]
  fn builds_record_fields_from_smart_attributes() {
    let input = disk(vec![
      attr(Some(5), "Reallocated Sector Count", "3"),
      attr(Some(197), "Current Pending Sector Count", "0"),
      attr(Some(198), "Offline Uncorrectable Sector Count", "0"),
    ]);

    let (device, record) = build_daily_record(
      &input,
      "2026-05-10",
      "2026-05-10T00:00:00Z",
      &TEST_IDENTITY_HASH_KEY,
    );

    assert!(device.id.starts_with("storage:"));
    assert_eq!(
      device.serial_hash,
      storage_serial_hash(&input, &TEST_IDENTITY_HASH_KEY)
    );
    assert!(device.serial_hash.is_some());
    assert_eq!(record.device_id, device.id);
    assert_eq!(record.date, "2026-05-10");
    assert_eq!(record.health_status, StorageHealthStatus::Warning);
    assert_eq!(record.warning_level, StorageWarningLevel::Warning);
    assert_eq!(record.reallocated_sector_count, Some(3));
  }

  #[test]
  fn records_nvme_host_writes_in_bytes() {
    let (_, record) = build_daily_record(
      &disk(vec![attr(None, "Data Units Written", "140000")]),
      "2026-05-10",
      "2026-05-10T00:00:00Z",
      &TEST_IDENTITY_HASH_KEY,
    );
    let (_, without) = build_daily_record(
      &disk(Vec::new()),
      "2026-05-10",
      "2026-05-10T00:00:00Z",
      &TEST_IDENTITY_HASH_KEY,
    );

    assert_eq!(record.host_writes_bytes, Some(71_680_000_000));
    assert_eq!(without.host_writes_bytes, None);
  }

  #[test]
  fn classifies_critical_nvme_signals() {
    let (_, record) = build_daily_record(
      &disk(vec![
        attr(None, "Percentage Used", "101"),
        attr(None, "Available Spare", "5"),
        attr(None, "Media Errors", "1"),
      ]),
      "2026-05-10",
      "2026-05-10T00:00:00Z",
      &TEST_IDENTITY_HASH_KEY,
    );

    assert_eq!(record.health_status, StorageHealthStatus::Critical);
    assert_eq!(record.warning_level, StorageWarningLevel::Critical);
    assert_eq!(record.percentage_used, Some(101.0));
    assert_eq!(record.available_spare_percent, Some(5.0));
    assert_eq!(record.media_errors, Some(1));
    assert_eq!(
      record.warning_reasons,
      [
        "NVMe percentage used is critical (101%)",
        "Available spare is critical (5%)",
        "NVMe media errors are present",
      ]
    );
  }
}
