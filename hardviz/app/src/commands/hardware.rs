use crate::commands::settings;
use crate::enums::error::BackendError;
use crate::models;
use crate::models::archive_history::{
  AmbientArchiveSeries, ArchiveBucketTimestamp, ArchiveDataStats, ArchiveSeriesPoint,
  DataArchiveHardwareType, FanArchiveSeries, GpuArchiveDataType, ProcessGpuStats,
  ProcessStatRecord, WorkloadPeriods,
};
use crate::models::hardware::{NetworkInfo, ProcessInfo, SysInfo};
use crate::services::external_component_guidance_service::ExternalComponentGuidanceState;
use crate::services::hardware_compatibility_service::{self, ReportEvidenceCache};
use chrono::{DateTime, SecondsFormat, Utc};
use hardviz_core::collector::{HistoryStore, ProcessGpuCollector, live_process_list};
use hardviz_core::utils::sync::lock_unpoisoned;
use hardviz_persistence::HARDWARE_ARCHIVE_INTERVAL_SECONDS;
use std::sync::Arc;
use tauri::{Manager, command};

///
/// ## Get process list
///
/// With `include_gpu`, adds per-process GPU usage, which is collected only
/// while a GPU consumer polls. Without it the collector is not touched and
/// `gpu_usage` is `None`. The GPU refresh is slow, so the work runs off the
/// main thread.
#[command]
#[specta::specta]
pub async fn get_process_list(
  app: tauri::AppHandle,
  include_gpu: bool,
) -> Result<Vec<ProcessInfo>, String> {
  tauri::async_runtime::spawn_blocking(move || {
    // Managed state is resolved inside the worker so the blocking work does
    // not borrow command-scoped `State`.
    let history = app.state::<Arc<HistoryStore>>();
    let processes = if include_gpu {
      let gpu = app.state::<Arc<ProcessGpuCollector>>();
      live_process_list(&history, &gpu)
    } else {
      history.process_list()
    };
    processes.into_iter().map(ProcessInfo::from).collect()
  })
  .await
  .map_err(|e| {
    // Only a panicking worker lands here. Report it as a failure so the
    // table shows its load-failed state instead of an empty list.
    crate::log_error!(
      "Process list worker failed",
      "commands::hardware::get_process_list",
      Some(e.to_string())
    );
    "Failed to collect the process list".to_string()
  })
}

///
/// ## Get CPU usage (%)
///
/// - param state: shared `HistoryStore` from the Core collector.
/// - return: `i32` overall CPU usage (%)
///
#[command]
#[specta::specta]
pub fn get_cpu_usage(state: tauri::State<'_, Arc<HistoryStore>>) -> i32 {
  state.current_cpu_usage_overall()
}

#[command]
#[specta::specta]
pub async fn get_cpu_detail_temperatures(
  state: tauri::State<'_, settings::AppState>,
) -> Result<models::hardware::CpuDetailTemperatures, String> {
  let temperature_unit = lock_unpoisoned(&state.settings).temperature_unit.clone();

  crate::services::hardware_service::fetch_cpu_detail_temperatures(temperature_unit)
    .await
    .map_err(|error| error.to_string())
}

#[command]
#[specta::specta]
pub fn get_processors_usage(state: tauri::State<'_, Arc<HistoryStore>>) -> Vec<f32> {
  state.current_cpu_usage_per_processor()
}

///
/// ## Get system information
///
#[command]
#[specta::specta]
pub async fn get_hardware_info(
  state: tauri::State<'_, Arc<HistoryStore>>,
  report_evidence: tauri::State<'_, ReportEvidenceCache>,
) -> Result<SysInfo, String> {
  use crate::services::hardware_service;

  let inventory = hardware_service::collect_hardware_info(state.inner()).await?;
  report_evidence.record_inventory(&inventory);
  Ok(inventory)
}

#[command]
#[specta::specta]
pub async fn get_hardware_compatibility_report(
  app: tauri::AppHandle,
  report_evidence: tauri::State<'_, ReportEvidenceCache>,
  workers: tauri::State<'_, crate::workers::WorkersState>,
  guidance: tauri::State<'_, Arc<ExternalComponentGuidanceState>>,
) -> Result<String, String> {
  hardware_compatibility_service::build(
    &app.package_info().version.to_string(),
    &report_evidence,
    &workers,
    &guidance,
  )
}

#[command]
#[specta::specta]
pub async fn save_hardware_compatibility_report(
  window: tauri::WebviewWindow,
  report: String,
) -> Result<(), String> {
  hardware_compatibility_service::save(window, report).await
}

/// Load detailed memory information and any temperature attributed to a DIMM.
#[command]
#[specta::specta]
pub async fn get_memory_info_detail(
  state: tauri::State<'_, settings::AppState>,
) -> Result<models::hardware::MemoryDetails, String> {
  let temperature_unit = lock_unpoisoned(&state.settings).temperature_unit.clone();
  crate::services::memory_service::fetch_memory_detail(temperature_unit)
    .await
    .map_err(|error| error.to_string())
}

///
/// ## Get memory usage (%)
///
/// - param state: shared `HistoryStore`.
/// - return: `i32` Memory usage (%)
///
#[command]
#[specta::specta]
pub fn get_memory_usage(state: tauri::State<'_, Arc<HistoryStore>>) -> i32 {
  state.current_memory_usage_percent()
}

///
/// ## Get GPU usage (%)
///
/// Returns the GPU usage percentage together with the data-source
/// identifier (e.g. "NVAPI", "ADL", "PDH", "DRM (AMD)", "IOKit").
///
#[command]
#[specta::specta]
pub async fn get_gpu_usage() -> Result<models::hardware::GpuUsageResult, String> {
  use crate::services::gpu_service;

  gpu_service::fetch_gpu_usage()
    .await
    .map_err(|e| e.to_string())
}

///
/// ## Get GPU temperature
///
#[command]
#[specta::specta]
pub async fn get_gpu_temperature(
  state: tauri::State<'_, settings::AppState>,
) -> Result<Vec<models::hardware::NameValue>, String> {
  use crate::services::gpu_service;

  let temperature_unit = {
    let config = lock_unpoisoned(&state.settings);
    config.temperature_unit.clone()
  };

  gpu_service::fetch_gpu_temperature(temperature_unit)
    .await
    .map_err(|e| e.to_string())
}

///
/// ## Get realtime GPU memory usage (best-effort)
///
/// **Platform support**: Currently implemented only on macOS. On other
/// platforms, or where the underlying APIs are not available, this will
/// return `Ok(None)` instead of failing.
///
#[command]
#[specta::specta]
pub async fn get_gpu_memory_usage()
-> Result<Option<models::hardware::GpuMemoryUsage>, String> {
  use crate::services::gpu_service;

  gpu_service::fetch_gpu_memory_usage()
    .await
    .map_err(|e| e.to_string())
}

///
/// ## Get CPU usage history
///
/// - param state: shared `HistoryStore`.
/// - param seconds: `u32` Number of seconds to retrieve
///
#[command]
#[specta::specta]
pub fn get_cpu_usage_history(
  state: tauri::State<'_, Arc<HistoryStore>>,
  seconds: u32,
) -> Vec<f32> {
  state.cpu_history(seconds)
}

///
/// ## Get memory usage history
///
/// - param state: shared `HistoryStore`.
/// - param seconds: `u32` Number of seconds to retrieve
///
#[command]
#[specta::specta]
pub fn get_memory_usage_history(
  state: tauri::State<'_, Arc<HistoryStore>>,
  seconds: u32,
) -> Vec<f32> {
  state.memory_history(seconds)
}

///
/// ## Get GPU usage history
///
/// - param state: shared `HistoryStore`.
/// - param gpu_id: `String` GPU identifier (e.g. "nvapi:0")
/// - param seconds: `u32` Number of seconds to retrieve
///
#[command]
#[specta::specta]
pub fn get_gpu_usage_history(
  state: tauri::State<'_, Arc<HistoryStore>>,
  gpu_id: String,
  seconds: u32,
) -> Vec<f32> {
  state.gpu_history(&gpu_id, seconds)
}

///
/// ## Get network information
///
#[command]
#[specta::specta]
pub async fn get_network_info() -> Result<Vec<NetworkInfo>, BackendError> {
  use crate::services::network_service;

  // Network enumeration blocks on OS APIs (WMI + `GetIfTable2` on Windows,
  // interface/route queries on Linux and macOS), so it runs on Tokio's
  // blocking pool rather than the main UI thread.
  run_network_info_blocking(network_service::fetch_network_info).await
}

async fn run_network_info_blocking<F>(fetch: F) -> Result<Vec<NetworkInfo>, BackendError>
where
  F: FnOnce() -> Result<Vec<NetworkInfo>, BackendError> + Send + 'static,
{
  tokio::task::spawn_blocking(fetch).await.map_err(|e| {
    crate::log_error!(
      "Network info worker failed",
      "commands::hardware::get_network_info",
      Some(e.to_string())
    );
    BackendError::UnexpectedError
  })?
}

///
/// ## Get Super I/O chip-id diagnostics through PawnIO LpcIO
///
/// This diagnostic only reads raw chip-id registers (`0x20` / `0x21`) after
/// the documented Nuvoton and ITE configuration-mode enter sequences. It does
/// not read temperatures, fan counters, voltages, or any hardware-monitor data.
///
#[command]
#[specta::specta]
pub async fn get_super_io_chip_id_diagnostics()
-> Result<models::hardware::SuperIoChipIdDiagnostics, String> {
  use crate::services::hardware_service;

  Ok(
    hardware_service::get_super_io_chip_id_diagnostics()
      .await
      .into(),
  )
}

///
/// ## Get latest Storage Health records for the dashboard
///
#[command]
#[specta::specta]
pub async fn get_storage_health_latest_records(
  app: tauri::AppHandle,
  report_evidence: tauri::State<'_, ReportEvidenceCache>,
) -> Result<Vec<models::hardware::StorageHealthRecord>, String> {
  use crate::app::database_availability::ensure_database_available;
  use crate::services::hardware_service;

  ensure_database_available(&app)?;

  hardware_service::get_storage_health_latest_records()
    .await
    .map(|records| {
      report_evidence.record_storage(!records.is_empty());
      records.into_iter().map(Into::into).collect()
    })
    .map_err(|e| format!("Failed to fetch latest storage health records: {e}"))
}

/// Storage Insight's daily Storage Health Records for the last `period_days`
/// local dates including today, one history per device, inactive devices included.
#[command]
#[specta::specta]
pub async fn get_storage_health_history(
  app: tauri::AppHandle,
  period_days: u32,
) -> Result<Vec<models::hardware::StorageHealthDeviceHistory>, String> {
  use crate::app::database_availability::ensure_database_available;
  use crate::services::hardware_service;

  ensure_database_available(&app)?;

  hardware_service::get_storage_health_history(period_days)
    .await
    .map(|histories| histories.into_iter().map(Into::into).collect())
    .map_err(|e| format!("Failed to fetch storage health history: {e}"))
}

/// Storage Insight's volume capacity history for the last `period_days`: samples up to 30 days, daily records beyond. Native-only (ADR 0030), so the answer may be `needsNativeDatabase`.
#[command]
#[specta::specta]
pub async fn get_volume_capacity_history(
  app: tauri::AppHandle,
  period_days: u32,
) -> Result<crate::models::volume_capacity::VolumeCapacityHistory, String> {
  use crate::app::database_availability::ensure_database_available;
  use crate::services::hardware_service;

  ensure_database_available(&app)?;

  hardware_service::get_volume_capacity_history(period_days)
    .await
    .map(Into::into)
    .map_err(|e| format!("Failed to fetch volume capacity history: {e}"))
}

///
/// ## Get Live Storage Health signals (on demand, never persisted — ADR 0006)
///
/// Reads the startup-cached device list with one `DeviceIoControl` query
/// per device; repeated calls within the core-side minimum interval
/// return the last reading. Returns an empty list when
/// `storageHealth.enabled` is off or on platforms without the cheap
/// native read path (displays fall back to the daily records).
///
#[command]
#[specta::specta]
pub async fn get_live_storage_health(
  state: tauri::State<'_, settings::AppState>,
  workers: tauri::State<'_, crate::workers::WorkersState>,
) -> Result<Vec<models::hardware::LiveStorageHealth>, String> {
  use crate::services::hardware_service;

  let enabled = lock_unpoisoned(&state.core_settings).storage_health.enabled;
  if !enabled {
    return Ok(Vec::new());
  }

  let collector = lock_unpoisoned(&workers.live_storage_health).clone();
  hardware_service::get_live_storage_health(collector)
    .await
    .map(|signals| signals.into_iter().map(Into::into).collect())
}

/// Live External Sensor Device readings with temperatures in the user's unit. Calls within one second of the previous read return that read, and nothing is persisted.
#[command]
#[specta::specta]
pub async fn get_external_sensor_devices(
  state: tauri::State<'_, settings::AppState>,
  workers: tauri::State<'_, crate::workers::WorkersState>,
  report_evidence: tauri::State<'_, ReportEvidenceCache>,
) -> Result<models::external_sensor_device::ExternalSensorDeviceCollection, String> {
  use crate::services::external_sensor_device_service;

  let temperature_unit = lock_unpoisoned(&state.settings).temperature_unit.clone();
  let collector = lock_unpoisoned(&workers.external_sensor_devices).clone();

  external_sensor_device_service::get_external_sensor_devices(
    collector,
    temperature_unit,
    &report_evidence,
  )
  .await
}

///
/// ## Re-detect Storage Devices
///
/// Re-detects connected storage devices, refreshes the Live Storage
/// Health cache, collects current Storage Health signals, updates
/// today's Storage Health Records, and returns the latest active records
/// for the dashboard.
///
#[command]
#[specta::specta]
pub async fn refresh_storage_devices(
  app: tauri::AppHandle,
  state: tauri::State<'_, settings::AppState>,
  workers: tauri::State<'_, crate::workers::WorkersState>,
  guidance_state: tauri::State<'_, Arc<ExternalComponentGuidanceState>>,
  report_evidence: tauri::State<'_, ReportEvidenceCache>,
) -> Result<Vec<models::hardware::StorageHealthRecord>, String> {
  use crate::app::database_availability::ensure_database_writable;
  use crate::services::hardware_service;

  // This is the one on-demand write outside the background producers
  // `native_conversion::pause_and_drain_producers` already stops
  // (`StorageHealthController`'s own daily pass): it writes through
  // `refresh_storage_health_for_date` (dispatch-routed) directly, on the
  // caller's own request, so a conversion's producer pause cannot see or
  // wait for it. Refused only while a conversion is actively reconciling or
  // the lifecycle is `ActionRequired` - a native-authoritative boot is fine,
  // dispatch answers this write from the native database. This is a fast,
  // preliminary check only: the actual write is a blocking device
  // enumeration and a SMART collection away, so what makes the write itself
  // safe is `persistence::storage_health::store_storage_health_collection`
  // holding a `dispatch::acquire_write_permit` across it (#2271) - see that
  // function's doc.
  ensure_database_writable(&app)?;

  let (retention_days, identity_hash_key) = {
    let settings = lock_unpoisoned(&state.core_settings);
    if !settings.storage_health.enabled {
      return Ok(Vec::new());
    }
    let identity_hash_key = settings.storage_health_identity.hash_key_bytes()?;
    (settings.storage_health.retention_days, identity_hash_key)
  };

  let collector = lock_unpoisoned(&workers.live_storage_health).clone();
  let guidance_state = Arc::clone(guidance_state.inner());
  let guidance_sink: hardviz_persistence::ExternalComponentGuidanceSink =
    Arc::new(move |candidates| {
      guidance_state.record_candidates(candidates);
    });

  hardware_service::refresh_storage_devices(
    retention_days,
    identity_hash_key,
    collector,
    Some(guidance_sink),
  )
  .await
  .map(|records| {
    report_evidence.record_storage(!records.is_empty());
    records.into_iter().map(Into::into).collect()
  })
}

///
/// ## Get an aggregated CPU/RAM archive series
///
#[command]
#[specta::specta]
pub async fn get_data_archive_series(
  app: tauri::AppHandle,
  hardware_type: DataArchiveHardwareType,
  data_stats: ArchiveDataStats,
  start: String,
  end: String,
  bucket_width_ms: i64,
  bucket_timestamp: ArchiveBucketTimestamp,
) -> Result<Vec<ArchiveSeriesPoint>, String> {
  use crate::app::database_availability::ensure_database_available;
  use crate::services::archive_history_service;

  ensure_database_available(&app)?;
  let start = parse_datetime(&start)?;
  let end = parse_datetime(&end)?;
  validate_bucket_width_ms(bucket_width_ms)?;

  archive_history_service::fetch_data_archive_series(
    hardware_type.column(data_stats),
    &start,
    &end,
    bucket_width_ms,
    bucket_timestamp.into(),
  )
  .await
  .map(|series| series.into_iter().map(Into::into).collect())
}

///
/// ## Get an aggregated GPU archive series
///
#[command]
#[specta::specta]
#[allow(clippy::too_many_arguments)]
pub async fn get_gpu_archive_series(
  app: tauri::AppHandle,
  data_type: GpuArchiveDataType,
  data_stats: ArchiveDataStats,
  gpu_name: String,
  start: String,
  end: String,
  bucket_width_ms: i64,
  bucket_timestamp: ArchiveBucketTimestamp,
) -> Result<Vec<ArchiveSeriesPoint>, String> {
  use crate::app::database_availability::ensure_database_available;
  use crate::services::archive_history_service;

  ensure_database_available(&app)?;
  let start = parse_datetime(&start)?;
  let end = parse_datetime(&end)?;
  validate_bucket_width_ms(bucket_width_ms)?;

  archive_history_service::fetch_gpu_archive_series(
    data_type.column(data_stats),
    &gpu_name,
    &start,
    &end,
    bucket_width_ms,
    bucket_timestamp.into(),
  )
  .await
  .map(|series| series.into_iter().map(Into::into).collect())
}

///
/// ## Get every archived fan's bucketed RPM series
///
// Answers with the fans the archive actually holds rather than a set the
// caller names: `FAN_ARCHIVE` is row-per-fan because the fan count is
// configuration-dependent. An empty response is how a machine with no
// readable fan reports itself. Kept out of the doc comment because
// tauri-specta renders a blank `///` line as a trailing-space `" * "` in
// the generated `bindings.ts`, which fails CI's `git diff --check`.
#[command]
#[specta::specta]
pub async fn get_fan_archive_series(
  app: tauri::AppHandle,
  start: String,
  end: String,
  bucket_width_ms: i64,
  bucket_timestamp: ArchiveBucketTimestamp,
) -> Result<Vec<FanArchiveSeries>, String> {
  use crate::app::database_availability::ensure_database_available;
  use crate::services::archive_history_service;

  ensure_database_available(&app)?;
  let start = parse_datetime(&start)?;
  let end = parse_datetime(&end)?;
  validate_bucket_width_ms(bucket_width_ms)?;

  archive_history_service::fetch_fan_archive_series(
    &start,
    &end,
    bucket_width_ms,
    bucket_timestamp.into(),
  )
  .await
  .map(|series| series.into_iter().map(Into::into).collect())
}

///
/// ## Get the bucketed ambient temperature and paired thermal delta series
///
// The ΔT comes back already paired: Core joins each archived minute's CPU
// package temperature to that minute's ambient value before it averages,
// so a bucket's `deltaAvg` is the mean of real per-minute differences.
// Recomputing it as (bucket CPU average - bucket ambient average) is a
// different number whenever the two archives cover different minutes, and
// is not permitted - see `docs/architecture/backend.md`. Kept out of the
// doc comment because tauri-specta renders a blank `///` line as a
// trailing-space `" * "` in the generated `bindings.ts`, which fails CI's
// `git diff --check`.
#[command]
#[specta::specta]
pub async fn get_ambient_archive_series(
  app: tauri::AppHandle,
  start: String,
  end: String,
  bucket_width_ms: i64,
  bucket_timestamp: ArchiveBucketTimestamp,
) -> Result<AmbientArchiveSeries, String> {
  use crate::app::database_availability::ensure_database_available;
  use crate::services::archive_history_service;

  ensure_database_available(&app)?;
  let start = parse_datetime(&start)?;
  let end = parse_datetime(&end)?;
  validate_bucket_width_ms(bucket_width_ms)?;

  archive_history_service::fetch_ambient_archive_series(
    &start,
    &end,
    bucket_width_ms,
    bucket_timestamp.into(),
  )
  .await
  .map(Into::into)
}

///
/// ## Get archived process stats for a period ending at `end_at`
///
#[command]
#[specta::specta]
pub async fn get_process_stats(
  app: tauri::AppHandle,
  period: u32,
  end_at: String,
) -> Result<Vec<ProcessStatRecord>, String> {
  use crate::app::database_availability::ensure_database_available;
  use crate::services::archive_history_service;

  ensure_database_available(&app)?;
  let (start, end) = process_stats_window(period, &end_at)?;

  archive_history_service::fetch_process_stats(&start, &end)
    .await
    .map(|records| records.into_iter().map(Into::into).collect())
}

// The same window as `get_process_stats`. GPU history exists only on the
// native database (ADR 0030), so the answer may be `needsNativeDatabase`.
///
/// ## Get archived per-process GPU usage for a period ending at `end_at`
///
#[command]
#[specta::specta]
pub async fn get_process_gpu_stats(
  app: tauri::AppHandle,
  period: u32,
  end_at: String,
) -> Result<ProcessGpuStats, String> {
  use crate::app::database_availability::ensure_database_available;
  use crate::services::archive_history_service;

  ensure_database_available(&app)?;
  let (start, end) = process_stats_window(period, &end_at)?;

  archive_history_service::fetch_process_gpu_stats(&start, &end)
    .await
    .map(Into::into)
}

/// The archived range Process Insight reads: `period` minutes ending one
/// archive interval before `end_at`, the newest minute that is complete.
fn process_stats_window(period: u32, end_at: &str) -> Result<(String, String), String> {
  let end_at = parse_datetime(end_at)?;
  let adjusted_end_at =
    end_at - chrono::Duration::seconds(HARDWARE_ARCHIVE_INTERVAL_SECONDS as i64);
  let start_time = adjusted_end_at - chrono::Duration::minutes(period as i64);
  Ok((
    format_datetime(start_time),
    format_datetime(adjusted_end_at),
  ))
}

///
/// ## Get archived process stats between two timestamps
///
#[command]
#[specta::specta]
pub async fn get_process_stats_in_period(
  app: tauri::AppHandle,
  start: String,
  end: String,
) -> Result<Vec<ProcessStatRecord>, String> {
  use crate::app::database_availability::ensure_database_available;
  use crate::services::archive_history_service;

  ensure_database_available(&app)?;
  let start = normalize_datetime_string(&start)?;
  let end = normalize_datetime_string(&end)?;

  archive_history_service::fetch_process_stats_in_period(&start, &end)
    .await
    .map(|records| records.into_iter().map(Into::into).collect())
}

// Derived from per-process GPU history, which exists only on the native
// database (ADR 0030), so the answer may be `needsNativeDatabase`.
///
/// ## Get the Workload Periods between two timestamps
///
#[command]
#[specta::specta]
pub async fn get_workload_periods(
  app: tauri::AppHandle,
  start: String,
  end: String,
) -> Result<WorkloadPeriods, String> {
  use crate::app::database_availability::ensure_database_available;
  use crate::services::archive_history_service;

  ensure_database_available(&app)?;
  let start = normalize_datetime_string(&start)?;
  let end = normalize_datetime_string(&end)?;

  archive_history_service::fetch_workload_periods(&start, &end)
    .await
    .map(Into::into)
}

///
/// ## Get the icons of archived processes by name, as PNG data URLs
///
#[command]
#[specta::specta]
pub async fn get_process_icons(
  app: tauri::AppHandle,
  names: Vec<String>,
) -> Result<std::collections::HashMap<String, String>, String> {
  use crate::app::database_availability::ensure_database_available;
  use crate::services::process_icon_service;

  ensure_database_available(&app)?;
  process_icon_service::fetch_process_icons(names).await
}

///
/// ## Get GPU names that have archive records
///
#[command]
#[specta::specta]
pub async fn get_gpu_archive_names(app: tauri::AppHandle) -> Result<Vec<String>, String> {
  use crate::app::database_availability::ensure_database_available;
  use crate::services::archive_history_service;

  ensure_database_available(&app)?;
  archive_history_service::fetch_gpu_archive_names().await
}

fn parse_datetime(input: &str) -> Result<DateTime<Utc>, String> {
  DateTime::parse_from_rfc3339(input)
    .map(|dt| dt.with_timezone(&Utc))
    .map_err(|e| format!("Invalid datetime '{input}': {e}"))
}

fn validate_bucket_width_ms(bucket_width_ms: i64) -> Result<(), String> {
  if bucket_width_ms <= 0 {
    return Err("bucket_width_ms must be positive".to_string());
  }

  Ok(())
}

fn format_datetime(datetime: DateTime<Utc>) -> String {
  datetime.to_rfc3339_opts(SecondsFormat::Millis, true)
}

fn normalize_datetime_string(input: &str) -> Result<String, String> {
  parse_datetime(input).map(format_datetime)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn process_stats_window_ends_one_archive_interval_before_end_at() {
    let (start, end) = process_stats_window(60, "2026-11-20T10:01:00Z").unwrap();
    assert_eq!(
      (start.as_str(), end.as_str()),
      ("2026-11-20T09:00:00.000Z", "2026-11-20T10:00:00.000Z")
    );
  }

  #[test]
  fn normalize_datetime_string_formats_offset_datetime_as_utc_millis() {
    assert_eq!(
      normalize_datetime_string("2026-06-08T10:30:15.123+09:00").unwrap(),
      "2026-06-08T01:30:15.123Z"
    );
  }

  #[test]
  fn format_datetime_uses_millisecond_precision() {
    let datetime = parse_datetime("2026-06-08T01:30:15Z").unwrap();

    assert_eq!(format_datetime(datetime), "2026-06-08T01:30:15.000Z");
  }

  #[test]
  fn datetime_helpers_report_invalid_input() {
    let input = "not-a-date";

    assert!(parse_datetime(input).unwrap_err().contains(input));
    assert!(
      normalize_datetime_string(input)
        .unwrap_err()
        .contains(input)
    );
  }

  #[test]
  fn bucket_width_validation_rejects_non_positive_values() {
    assert_eq!(
      validate_bucket_width_ms(0).unwrap_err(),
      "bucket_width_ms must be positive"
    );
    assert!(validate_bucket_width_ms(1).is_ok());
  }

  #[tokio::test]
  async fn network_info_runs_on_blocking_worker_thread() {
    let caller_thread = std::thread::current().id();
    let (tx, rx) = std::sync::mpsc::channel();

    let result = run_network_info_blocking(move || {
      tx.send(std::thread::current().id()).unwrap();
      Ok(Vec::new())
    })
    .await;

    assert_eq!(result, Ok(Vec::new()));
    assert_ne!(rx.recv().unwrap(), caller_thread);
  }

  #[tokio::test]
  async fn network_info_maps_worker_panic_to_unexpected_error() {
    let result =
      run_network_info_blocking(|| -> Result<Vec<NetworkInfo>, BackendError> {
        panic!("simulated worker failure");
      })
      .await;

    assert_eq!(result, Err(BackendError::UnexpectedError));
  }
}
