use crate::enums::settings::TemperatureUnit;
use crate::models::hardware::{
  CpuCcdTemperatureReading, CpuCoreTemperatureReading, CpuDetailTemperatures, SysInfo,
};
use crate::services::motherboard_service;
use crate::{log_error, log_warn};
use hardviz_core::collector::HistoryStore;
use hardviz_core::enums::error::PlatformError;
use hardviz_core::infrastructure::providers::sysinfo_provider;
use hardviz_core::models::{CpuCcdTemperature, CpuCoreTemperature};
use hardviz_core::platform::factory::PlatformFactory;
use hardviz_core::utils::sync::lock_unpoisoned;
use std::sync::Arc;

///
/// Collect hardware information in aggregate
///
/// - Get CPU / GPU / Memory / Storage / Motherboard respectively
/// - Continue with None (or empty) for individual failures
/// - Return Err if all of CPU / GPU / Memory cannot be obtained
///
pub async fn collect_hardware_info(store: &Arc<HistoryStore>) -> Result<SysInfo, String> {
  let platform =
    PlatformFactory::shared().map_err(|e| format!("Failed to create platform: {e}"))?;

  // Execute CPU / GPU / Memory / Storage / Motherboard in parallel
  let (cpu_res, gpus_res, memory_res, storage_res, motherboard_res) = tokio::join!(
    fetch_cpu_info(store),
    platform.get_gpu_info(),
    platform.get_memory_info(),
    read_off_runtime(sysinfo_provider::get_storage_info),
    motherboard_service::fetch_motherboard_info(),
  );

  // CPU follows the same "log and continue" rule as the GPU / memory /
  // motherboard branches below so the remaining hardware stays visible.
  let cpu = match cpu_res {
    Ok(v) => Some(v.into()),
    Err(e) => {
      log_error!("cpu_info_failed", "collect_hardware_info", Some(e));
      None
    }
  };

  let gpus = match gpus_res {
    Ok(v) => Some(v.into_iter().map(Into::into).collect()),
    Err(e) => {
      log_error!(
        "gpu_info_failed",
        "collect_hardware_info",
        Some(e.to_string())
      );
      None
    }
  };

  let memory = match memory_res {
    Ok(v) => Some(v.into()),
    Err(e) => {
      log_error!(
        "memory_info_failed",
        "collect_hardware_info",
        Some(e.to_string())
      );
      None
    }
  };
  // Storage info follows the same "log and continue" rule as the GPU
  // and memory branches above; the doc-comment on this function
  // promises partial results.
  let storage: Vec<crate::models::hardware::StorageInfo> = match storage_res {
    Ok(v) => v.into_iter().map(Into::into).collect(),
    Err(e) => {
      log_error!("storage_info_failed", "collect_hardware_info", Some(e));
      Vec::new()
    }
  };

  let motherboard = match motherboard_res {
    Ok(v) => Some(v),
    Err(e) => {
      log_error!(
        "motherboard_info_failed",
        "collect_hardware_info",
        Some(e.to_string())
      );
      None
    }
  };

  if cpu.is_none() && gpus.is_none() && memory.is_none() {
    return Err("Failed to get any hardware info".to_string());
  }

  Ok(SysInfo {
    cpu,
    memory,
    gpus,
    storage,
    motherboard,
  })
}

/// Read the CPU identity from the `System` the collector refreshes. The
/// collector holds its lock for a whole process refresh, which can take
/// seconds on a loaded machine (#1937).
pub async fn fetch_cpu_info(
  store: &Arc<HistoryStore>,
) -> Result<hardviz_core::models::hardware::CpuInfo, String> {
  let store = Arc::clone(store);
  read_off_runtime(move || {
    let system = store
      .system()
      .map_err(|error| format!("Failed to initialize system information: {error}"))?;
    sysinfo_provider::get_cpu_info(lock_unpoisoned(system))
  })
  .await
}

/// Run a blocking hardware read on the blocking pool. A panicking read is
/// reported as a failed one, so the other hardware stays visible.
async fn read_off_runtime<T: Send + 'static>(
  read: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
  tokio::task::spawn_blocking(read)
    .await
    .map_err(|error| format!("Failed to join hardware read: {error}"))?
}

pub async fn fetch_cpu_detail_temperatures(
  temperature_unit: TemperatureUnit,
) -> Result<CpuDetailTemperatures, PlatformError> {
  let platform = PlatformFactory::shared()?;
  let (cores, ccds) = tokio::join!(
    platform.cpu_core_temperatures(),
    platform.cpu_ccd_temperatures(),
  );
  Ok(format_cpu_detail_temperatures(
    cores?,
    ccds?,
    temperature_unit,
  ))
}

fn format_cpu_detail_temperatures(
  cores: Vec<CpuCoreTemperature>,
  ccds: Vec<CpuCcdTemperature>,
  temperature_unit: TemperatureUnit,
) -> CpuDetailTemperatures {
  let convert = |temperature: Option<f32>| {
    temperature.map(|celsius| match temperature_unit {
      TemperatureUnit::Celsius => celsius,
      TemperatureUnit::Fahrenheit => celsius * 9.0 / 5.0 + 32.0,
    })
  };
  let cores = cores
    .into_iter()
    .map(|reading| CpuCoreTemperatureReading {
      processor_group: reading.processor_group,
      logical_processor: reading.logical_processor,
      temperature: convert(reading.temperature_celsius),
    })
    .collect();
  let ccds = ccds
    .into_iter()
    .map(|reading| CpuCcdTemperatureReading {
      package_index: reading.package_index,
      ccd_slot: reading.ccd_slot,
      temperature: convert(reading.temperature_celsius),
    })
    .collect();

  CpuDetailTemperatures {
    temperature_unit,
    cores,
    ccds,
  }
}

pub async fn get_storage_health_latest_records() -> Result<
  Vec<hardviz_core::models::hardware::StorageHealthRecord>,
  hardviz_persistence::database::dispatch::DispatchError,
> {
  hardviz_persistence::database::dispatch::storage_health::latest_records().await
}

/// The local dates of a `period_days` history: today and the days before it.
/// A period reaching past the earliest representable date reads from that date.
fn storage_health_history_since(
  today: chrono::NaiveDate,
  period_days: u32,
) -> chrono::NaiveDate {
  today
    .checked_sub_days(chrono::Days::new(u64::from(period_days.saturating_sub(1))))
    .unwrap_or(chrono::NaiveDate::MIN)
}

pub async fn get_storage_health_history(
  period_days: u32,
) -> Result<
  Vec<hardviz_core::models::hardware::StorageHealthDeviceHistory>,
  hardviz_persistence::database::dispatch::DispatchError,
> {
  let since =
    storage_health_history_since(chrono::Local::now().date_naive(), period_days);
  hardviz_persistence::database::dispatch::storage_health::records_since(since).await
}

pub async fn get_volume_capacity_history(
  period_days: u32,
) -> Result<
  hardviz_persistence::database::dispatch::NativeOnly<
    hardviz_persistence::volume_capacity::VolumeCapacityHistory,
  >,
  hardviz_persistence::database::dispatch::DispatchError,
> {
  let today = chrono::Local::now().date_naive();
  let range =
    hardviz_persistence::volume_capacity::VolumeCapacityHistoryRange::for_period(
      period_days,
      chrono::Utc::now(),
      today,
    );
  let trend_since = hardviz_persistence::volume_capacity::trend_records_since(today);
  hardviz_persistence::database::dispatch::volume_capacity::history(range, trend_since)
    .await
}

pub async fn get_super_io_chip_id_diagnostics()
-> hardviz_core::models::hardware::SuperIoChipIdDiagnostics {
  match PlatformFactory::shared() {
    Ok(platform) => platform.get_super_io_chip_id_diagnostics().await,
    Err(error) => hardviz_core::models::hardware::SuperIoChipIdDiagnostics {
      platform_supported: cfg!(target_os = "windows"),
      pawnio: None,
      slots: Vec::new(),
      error: Some(format!("Failed to create platform: {error}")),
    },
  }
}

///
/// Read Live Storage Health signals from the startup-cached device list
/// (ADR 0006). Nothing is persisted.
///
/// Returns an empty list when the collector is unavailable (Storage
/// Health disabled at startup or an invalid identity key). The read is
/// blocking — one `DeviceIoControl` query per cached device — so it runs
/// on the blocking pool.
///
pub async fn get_live_storage_health(
  collector: Option<std::sync::Arc<hardviz_core::collector::LiveStorageHealthCollector>>,
) -> Result<Vec<hardviz_core::models::hardware::LiveStorageHealth>, String> {
  let Some(collector) = collector else {
    return Ok(Vec::new());
  };

  tokio::task::spawn_blocking(move || collector.read_live())
    .await
    .map_err(|e| format!("Failed to join live storage health read: {e}"))
}

/// #2271: `ensure_database_writable` at this command's own entry
/// (`commands::hardware::refresh_storage_devices`) only refuses the common,
/// already-known-bad case fast, before paying for the (blocking, I/O-bound)
/// device enumeration below - it is not what makes the write itself safe. A
/// conversion can start and reach `Converting` during that enumeration, or
/// during the SMART collection `refresh_storage_health_for_date` runs
/// before its own write; the actual correctness guarantee is
/// `persistence::storage_health::store_storage_health_collection` holding a
/// `dispatch::acquire_write_permit` across the write itself, the same
/// mechanism the cooling baseline pins use. The volume capacity sample written
/// afterwards holds its own permit the same way
/// (`persistence::volume_capacity::record_volume_capacity`).
pub async fn refresh_storage_devices(
  retention_days: u32,
  identity_hash_key: [u8; hardviz_core::settings::STORAGE_HEALTH_IDENTITY_HASH_KEY_BYTES],
  collector: Option<std::sync::Arc<hardviz_core::collector::LiveStorageHealthCollector>>,
  guidance_sink: Option<hardviz_persistence::ExternalComponentGuidanceSink>,
) -> Result<Vec<hardviz_core::models::hardware::StorageHealthRecord>, String> {
  let Some(collector) = collector else {
    return Err("Storage device re-detection is unavailable".to_string());
  };

  let active_device_ids = match tokio::task::spawn_blocking(move || {
    collector.refresh_devices()
  })
  .await
  {
    Ok(Ok(device_ids)) => device_ids,
    Ok(Err(e)) => {
      log_warn!(
        "Storage device re-detection enumeration failed; continuing without deactivation",
        "services::hardware_service::refresh_storage_devices",
        Some(e)
      );
      Vec::new()
    }
    Err(e) => {
      log_warn!(
        "Storage device re-detection enumeration task failed; continuing without deactivation",
        "services::hardware_service::refresh_storage_devices",
        Some(e.to_string())
      );
      Vec::new()
    }
  };

  hardviz_persistence::refresh_storage_health_for_date(
    retention_days,
    &hardviz_persistence::local_storage_health_date_string(),
    &identity_hash_key,
    active_device_ids,
    guidance_sink.as_ref(),
  )
  .await?;

  // A refresh also samples volume capacity. Capacity history is not what the
  // refresh returns, so a failed sample is logged rather than failing the
  // refreshed device list.
  if let Err(e) =
    hardviz_persistence::record_volume_capacity(retention_days, &identity_hash_key).await
  {
    log_warn!(
      "Volume capacity sample during storage device refresh failed",
      "services::hardware_service::refresh_storage_devices",
      Some(e)
    );
  }

  hardviz_persistence::database::dispatch::storage_health::latest_records()
    .await
    .map_err(|e| format!("Failed to fetch refreshed storage health records: {e}"))
}

#[cfg(test)]
mod tests {
  use super::*;
  use hardviz_core::collector::LiveStorageHealthCollector;
  use std::time::Duration;

  #[tokio::test(flavor = "current_thread")]
  async fn cpu_info_lets_other_tasks_run_while_it_waits_for_the_collector() {
    let store = Arc::new(HistoryStore::new());
    let (locked_tx, locked_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
    // Stands in for the collector refresh: it keeps the lock until a task on
    // this single-threaded runtime releases it.
    let holder = {
      let store = Arc::clone(&store);
      std::thread::spawn(move || {
        let _system = lock_unpoisoned(store.system().unwrap());
        locked_tx.send(()).unwrap();
        release_rx.recv_timeout(Duration::from_secs(5)).is_ok()
      })
    };
    locked_rx.recv().unwrap();

    let (cpu, ()) = tokio::join!(fetch_cpu_info(&store), async {
      // A holder that already gave up has dropped its receiver.
      let _ = release_tx.send(());
    });

    assert!(
      holder.join().unwrap(),
      "the runtime stayed blocked until the holder gave up"
    );
    cpu.expect("CPU information must be available in tests");
  }

  #[tokio::test]
  async fn panicking_hardware_read_is_reported_as_failed() {
    let result = read_off_runtime(|| -> Result<(), String> { panic!("boom") }).await;

    assert!(result.unwrap_err().contains("boom"));
  }

  #[test]
  fn cpu_core_temperature_wire_values_preserve_ids_and_missing_readings() {
    let readings = vec![
      CpuCoreTemperature {
        processor_group: 0,
        logical_processor: 0,
        temperature_celsius: Some(40.0),
      },
      CpuCoreTemperature {
        processor_group: 0,
        logical_processor: 2,
        temperature_celsius: None,
      },
    ];

    let formatted =
      format_cpu_detail_temperatures(readings, Vec::new(), TemperatureUnit::Fahrenheit);

    assert_eq!(
      serde_json::to_value(formatted).unwrap(),
      serde_json::json!({
        "temperatureUnit": "F",
        "ccds": [],
        "cores": [
          {"processorGroup": 0, "logicalProcessor": 0, "temperature": 104.0},
          {"processorGroup": 0, "logicalProcessor": 2, "temperature": null}
        ]
      }),
    );
  }

  #[test]
  fn cpu_ccd_temperature_wire_values_preserve_slots_and_missing_readings() {
    let readings = vec![
      CpuCcdTemperature {
        package_index: 0,
        ccd_slot: 1,
        temperature_celsius: None,
      },
      CpuCcdTemperature {
        package_index: 0,
        ccd_slot: 2,
        temperature_celsius: Some(40.0),
      },
    ];

    let formatted =
      format_cpu_detail_temperatures(Vec::new(), readings, TemperatureUnit::Fahrenheit);
    assert_eq!(
      serde_json::to_value(formatted).unwrap(),
      serde_json::json!({
        "temperatureUnit": "F",
        "cores": [],
        "ccds": [
          {"packageIndex": 0, "ccdSlot": 1, "temperature": null},
          {"packageIndex": 0, "ccdSlot": 2, "temperature": 104.0}
        ]
      }),
    );
  }

  #[tokio::test]
  async fn live_storage_health_returns_empty_when_collector_is_absent() {
    let signals = get_live_storage_health(None).await.expect("must not fail");

    assert!(signals.is_empty());
  }

  #[tokio::test]
  async fn live_storage_health_returns_empty_before_enumeration() {
    // An un-enumerated collector has an empty device cache, so the read
    // returns empty without touching any device on every platform.
    let collector = Arc::new(LiveStorageHealthCollector::new([0x42; 32]));

    let signals = get_live_storage_health(Some(collector))
      .await
      .expect("must not fail");

    assert!(signals.is_empty());
  }

  #[tokio::test]
  async fn refresh_storage_devices_errors_when_collector_is_absent() {
    let error = refresh_storage_devices(1, [0x42; 32], None, None)
      .await
      .expect_err("missing collector should be reported");

    assert!(error.contains("unavailable"));
  }

  #[cfg(not(target_os = "windows"))]
  #[tokio::test]
  async fn super_io_chip_id_diagnostics_reports_unsupported_platform() {
    let diagnostics = get_super_io_chip_id_diagnostics().await;

    assert!(!diagnostics.platform_supported);
    assert!(diagnostics.pawnio.is_none());
    assert!(diagnostics.slots.is_empty());
    assert!(diagnostics.error.unwrap().contains("Windows only"));
  }

  #[test]
  fn storage_health_history_since_counts_today_as_the_first_day() {
    let today = chrono::NaiveDate::from_ymd_opt(2026, 12, 4).unwrap();
    let day = |m, d| chrono::NaiveDate::from_ymd_opt(2026, m, d).unwrap();

    assert_eq!(storage_health_history_since(today, 30), day(11, 5));
    assert_eq!(storage_health_history_since(today, 1), today);
    assert_eq!(storage_health_history_since(today, 0), today);
  }

  #[test]
  fn storage_health_history_since_reads_from_the_earliest_date_for_a_period_past_it() {
    let today = chrono::NaiveDate::from_ymd_opt(2026, 12, 4).unwrap();

    assert_eq!(
      storage_health_history_since(today, u32::MAX),
      chrono::NaiveDate::MIN
    );
  }
}
