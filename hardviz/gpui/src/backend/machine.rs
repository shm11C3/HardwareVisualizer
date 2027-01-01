//! This machine: Core's collector, the archive workers, and one-off reads.

use std::{
  collections::{HashMap, HashSet},
  path::{Path, PathBuf},
  sync::{Arc, Mutex},
  time::Duration,
};

use chrono::{DateTime, NaiveDate, NaiveDateTime, Utc};
use hardviz_core::{
  collector::{
    ExternalSensorDeviceCollector, HistoryStore, LiveStorageHealthCollector,
    ProcessGpuCollector, SystemMonitorController, live_process_list,
  },
  event_bus::EventBus,
  models::{
    ExternalSensorDeviceCollection, MotherboardSensorBlocker,
    hardware::{
      GraphicInfo, MemoryDetails, MemoryInfo, MotherboardInfo, NetworkInfo, StorageInfo,
    },
  },
  platform::{
    factory::PlatformFactory,
    process_executable::{IconPixels, ProcessKey, app_files, app_icons, executable_icon},
    traits::Platform as CorePlatform,
  },
  providers::{
    environmental::EnvironmentalSensorRegistry,
    switchbot_meter::{DiscoveredSensor, SwitchBotMeterProvider},
    sysinfo_provider,
  },
  settings::{CoreSettings, STORAGE_HEALTH_IDENTITY_HASH_KEY_BYTES},
  storage_health::{storage_device_id, unread_drive_ids},
  utils::sync::lock_unpoisoned,
};
use hardviz_persistence::{
  CoolingRollupController, StorageHealthCheckSink, StorageHealthController,
  archive::ArchiveController,
  archive_export::ArchiveExportKind,
  backup::{self, BackupContents, BackupError, BackupLabel, KeptHistory},
  cleanup_old_data,
  database::{db, dispatch},
  detected_hardware::{self, ReportedPart},
  hardware_change::{HardwareChangePart, HardwareChangeRejection},
  local_storage_health_date_string,
  process_usage::AppProcessUsage,
  record_volume_capacity, refresh_storage_health_for_date,
  workload_period::WorkloadPeriods,
};
use tokio::{runtime::Handle, sync::watch, task::JoinHandle};

use super::{
  AppHistory, Cooling, Cpu, CpuTemperatures, FoundIcons, MemoryBytes, Platform,
  Processes, StorageCheck, StorageHealth, Unread, UnusableBackup,
  database::{self, HistoryProblem, RestoreEnd, SetAside},
  old_copy::{self, OldCopy},
};
use crate::{
  insights::{
    cooling_timeline::{CoolingPeriod, Timeline},
    hardware_changes::Edit,
    history::{History, Range},
    storage_history::StorageHistory,
    volume_capacity::VolumeCapacity,
  },
  monitoring::report::{DeviceEvidence, Evidence},
  saved::settings::Settings,
};

const MONITOR_STOP_TIMEOUT: Duration = Duration::from_secs(3);

#[derive(Default)]
struct Workers {
  monitor: Option<SystemMonitorController>,
  /// Room temperature, over Bluetooth.
  room_scan: Option<Switched>,
  recorder: Option<Switched>,
  cooling: Option<CoolingRollupController>,
  storage: Option<StorageHealthController>,
  cleanup: Option<JoinHandle<()>>,
  /// Compares the parts of this PC with those of the last start.
  detection: Option<JoinHandle<()>>,
}

/// A worker that runs while it is switched on.
struct Switched {
  is_on: watch::Sender<bool>,
  task: JoinHandle<()>,
}

impl Switched {
  fn new<Worker: Send + 'static, Stopped: Future<Output = ()> + Send>(
    runtime: &Handle,
    start: impl Fn() -> Worker + Send + 'static,
    stop: impl Fn(Worker) -> Stopped + Send + 'static,
  ) -> Self {
    let (is_on, mut changes) = watch::channel(false);
    let task = runtime.spawn(async move {
      while changes.wait_for(|is_on| *is_on).await.is_ok() {
        let worker = start();
        let _ = changes.wait_for(|is_on| !*is_on).await;
        // The next one must not start before this one has let go of what it uses.
        stop(worker).await;
      }
    });
    Self { is_on, task }
  }

  async fn terminate(self) {
    self.is_on.send_replace(false);
    drop(self.is_on);
    let _ = self.task.await;
  }
}

struct Drives {
  live: LiveStorageHealthCollector,
  identity_key: [u8; STORAGE_HEALTH_IDENTITY_HASH_KEY_BYTES],
}

/// Keeps in `last` what each check of the drives found.
fn check_sink(
  last: &Arc<Mutex<StorageCheck>>,
  key: [u8; STORAGE_HEALTH_IDENTITY_HASH_KEY_BYTES],
) -> StorageHealthCheckSink {
  let last = Arc::clone(last);
  Arc::new(move |outcome| {
    let mut guidance = outcome.guidance_candidates.iter();
    let read = outcome.disks.iter().flatten();
    let unread = outcome.unread_drives.iter().map(|drive| Unread {
      name: drive.name.clone(),
      device_ids: unread_drive_ids(drive, &key),
    });
    *lock_unpoisoned(&last) = StorageCheck::Done {
      smartctl: guidance.next().map(|candidate| candidate.reason_kind),
      read: read.map(|disk| storage_device_id(disk, &key)).collect(),
      unread: unread.collect(),
    };
  })
}

pub struct Machine {
  directory: PathBuf,
  history: Arc<HistoryStore>,
  process_gpu: Arc<ProcessGpuCollector>,
  /// `None` when drive health is off.
  drives: Option<Arc<Drives>>,
  cooling_devices: Arc<ExternalSensorDeviceCollector>,
  /// Reads nothing until a meter is chosen and the scan runs.
  room_sensor: Arc<SwitchBotMeterProvider>,
  drive_check: Arc<Mutex<StorageCheck>>,
  seen_devices: Arc<Mutex<DeviceEvidence>>,
  /// Why the history could not be opened.
  history_problem: Option<HistoryProblem>,
  workers: Mutex<Workers>,
}

impl Machine {
  pub fn start(
    runtime: Handle,
    bus: EventBus,
    directory: &Path,
    settings: &mut Settings,
    label: BackupLabel,
  ) -> Self {
    let history = Arc::new(HistoryStore::new());
    let process_gpu = Arc::new(ProcessGpuCollector::new());
    let room_sensor = Arc::new(SwitchBotMeterProvider::unbound());
    let mut workers = Workers::default();

    let opened = runtime.block_on(database::open(directory, label));
    let history_problem = opened.err().map(|error| {
      tracing::error!(%error, "history is unavailable");
      database::explain(directory, error)
    });
    let has_archive = history_problem.is_none();
    let storage_key = settings.storage_identity_key();
    let core = &settings.values().core;
    let storage_key = storage_key.filter(|_| core.storage_health.enabled);
    let drive_check = Arc::new(Mutex::new(if storage_key.is_some() {
      StorageCheck::Running
    } else {
      StorageCheck::Off
    }));

    if has_archive {
      let mut registry = EnvironmentalSensorRegistry::new();
      registry.register(Arc::clone(&room_sensor) as _);
      let registry = Arc::new(registry);
      let (bus, handle, process_gpu) =
        (bus.clone(), runtime.clone(), Arc::clone(&process_gpu));
      workers.recorder = Some(Switched::new(
        &runtime,
        move || {
          ArchiveController::setup_with_environmental_sensors(
            &bus,
            handle.clone(),
            Arc::clone(&registry),
            Some(Arc::clone(&process_gpu)),
          )
        },
        ArchiveController::terminate,
      ));
      workers.room_scan = room_scan(&runtime, &room_sensor);
      let (cooling, first_rollup) = CoolingRollupController::setup(runtime.clone());
      workers.cooling = Some(cooling);
      let (started, parts) = (
        crate::clock::local_now().naive_local(),
        reported_parts(Arc::clone(&history)),
      );
      workers.detection = Some(runtime.spawn(async move {
        if let Err(error) = detected_hardware::observe(parts.await, started).await {
          tracing::warn!(%error, "the parts of this PC were not compared");
        }
      }));
      workers.cleanup = settings.delete_after().map(|days| {
        runtime.spawn(async move {
          // Days that were not rolled up yet must be read before they are deleted.
          if first_rollup.await == Ok(true) {
            cleanup_old_data(days).await;
          }
        })
      });
      workers.storage = storage_key.map(|key| {
        StorageHealthController::setup_with_check_sink(
          runtime.clone(),
          core.storage_health.retention_days,
          key,
          Some(check_sink(&drive_check, key)),
        )
      });
    }

    let drives = storage_key.map(|identity_key| {
      let drives = Arc::new(Drives {
        live: LiveStorageHealthCollector::new(identity_key),
        identity_key,
      });
      let listed = Arc::clone(&drives);
      runtime.spawn_blocking(move || listed.live.enumerate_devices());
      drives
    });

    workers.monitor = Some(SystemMonitorController::setup(
      Arc::clone(&history),
      Arc::clone(&process_gpu),
      bus,
      runtime,
    ));

    let machine = Self {
      directory: directory.to_owned(),
      history,
      process_gpu,
      drives,
      cooling_devices: Arc::new(ExternalSensorDeviceCollector::new(
        core_platform().map_or_else(
          |_| Vec::new(),
          |platform| platform.external_sensor_device_providers(),
        ),
      )),
      room_sensor,
      drive_check,
      seen_devices: Arc::default(),
      history_problem,
      workers: Mutex::new(workers),
    };
    machine.follow(core);
    machine
  }

  pub fn has_archive(&self) -> bool {
    self.history_problem.is_none()
  }

  pub fn history_problem(&self) -> Option<&HistoryProblem> {
    self.history_problem.as_ref()
  }

  pub fn set_history_aside(
    &self,
  ) -> impl Future<Output = Result<SetAside, String>> + use<> {
    let directory = self.directory.clone();
    async move { database::set_aside(&directory).await }
  }

  pub fn follow(&self, settings: &CoreSettings) {
    let sensors = &settings.environmental_sensors;
    let device = sensors.chosen_device();
    // Choosing the same meter again would drop its last reading.
    if self.room_sensor.bound_device().as_deref() != device {
      self.room_sensor.rebind(device.map(str::to_owned));
    }
    let records = settings.hardware_archive.enabled;
    let workers = lock_unpoisoned(&self.workers);
    if let Some(recorder) = &workers.recorder {
      recorder.is_on.send_replace(records);
    }
    if let Some(storage) = &workers.storage {
      storage.extend_retention(settings.storage_health.retention_days);
    }
    if let Some(scan) = &workers.room_scan {
      scan
        .is_on
        .send_replace(records && sensors.switchbot_meter_enabled);
    }
  }

  pub fn room_sensors(&self) -> Vec<DiscoveredSensor> {
    self.room_sensor.discovered_sensors(crate::clock::now())
  }

  pub fn report_evidence(&self) -> Evidence {
    #[cfg(windows)]
    let has_thermal_zones =
      !hardviz_core::providers::windows::thermal_zone::read_thermal_zones_cached()
        .is_empty();
    #[cfg(not(windows))]
    let has_thermal_zones = false;
    let smartctl = match &*lock_unpoisoned(&self.drive_check) {
      StorageCheck::Done { smartctl, .. } => *smartctl,
      StorageCheck::Off | StorageCheck::Running => None,
    };
    Evidence {
      has_thermal_zones,
      smartctl,
      has_room_sensor: !self.room_sensors().is_empty(),
      devices: *lock_unpoisoned(&self.seen_devices),
    }
  }

  /// Same order as the shipped app: the source first, the writers next, the
  /// database last.
  pub fn shutdown(&self, runtime: &Handle) {
    let workers = std::mem::take(&mut *lock_unpoisoned(&self.workers));
    let has_archive = self.has_archive();
    runtime.block_on(async move {
      if let Some(monitor) = workers.monitor {
        let _ = tokio::time::timeout(MONITOR_STOP_TIMEOUT, monitor.terminate()).await;
      }
      if let Some(scan) = workers.room_scan {
        scan.terminate().await;
      }
      if let Some(recorder) = workers.recorder {
        recorder.terminate().await;
      }
      if let Some(cooling) = workers.cooling {
        cooling.terminate().await;
      }
      if let Some(storage) = workers.storage {
        storage.terminate().await;
      }
      if let Some(detection) = workers.detection {
        // The next start compares again.
        detection.abort();
        let _ = detection.await;
      }
      if let Some(cleanup) = workers.cleanup {
        let _ = cleanup.await;
      }
      if has_archive {
        db::close_pool().await;
        if let Err(error) = dispatch::shutdown().await {
          tracing::error!(%error, "the history database did not close cleanly");
        }
      }
    });
  }

  pub fn processes(&self) -> impl Future<Output = Result<Processes, String>> + use<> {
    let (history, process_gpu) =
      (Arc::clone(&self.history), Arc::clone(&self.process_gpu));
    blocking(move || {
      let list = live_process_list(&history, &process_gpu);
      let memory = memory_bytes(&history).ok();
      Ok(Processes { list, memory })
    })
  }

  pub fn history_store(&self) -> Arc<HistoryStore> {
    Arc::clone(&self.history)
  }

  /// As the collector last read it, which it does every second.
  pub fn memory_bytes(
    &self,
  ) -> impl Future<Output = Result<MemoryBytes, String>> + use<> {
    let history = Arc::clone(&self.history);
    blocking(move || memory_bytes(&history))
  }

  pub fn cooling_devices(
    &self,
  ) -> impl Future<Output = Result<ExternalSensorDeviceCollection, String>> + use<> {
    let collector = Arc::clone(&self.cooling_devices);
    let seen = Arc::clone(&self.seen_devices);
    blocking(move || {
      let collection = collector.read();
      lock_unpoisoned(&seen).record(&collection);
      Ok(collection)
    })
  }

  pub fn storage_health(
    &self,
  ) -> impl Future<Output = Result<StorageHealth, String>> + use<> {
    let drives = self.drives.clone();
    let check = Arc::clone(&self.drive_check);
    let archive = self.require_archive();
    async move {
      archive?;
      let live = match drives {
        Some(drives) => blocking(move || Ok(drives.live.read_live())).await?,
        None => Vec::new(),
      };
      let records = dispatch::storage_health::latest_records()
        .await
        .map_err(|e| e.to_string())?;
      let check = lock_unpoisoned(&check).clone();
      Ok(StorageHealth {
        records,
        live,
        check,
      })
    }
  }

  /// A drive that is gone leaves the list only when the others were found: a
  /// search that failed says nothing about it.
  pub fn refresh_drives(&self) -> impl Future<Output = Result<usize, String>> + use<> {
    let drives = self.drives.clone();
    let workers = lock_unpoisoned(&self.workers);
    let days = workers
      .storage
      .as_ref()
      .map(|worker| worker.retention_days());
    let check = Arc::clone(&self.drive_check);
    let archive = self.require_archive();
    async move {
      archive?;
      let (Some(drives), Some(days)) = (drives, days) else {
        return Err("drive health is off".into());
      };
      let key = drives.identity_key;
      let sink = check_sink(&check, key);
      let found = blocking(move || drives.live.refresh_devices()).await;
      let found = found.unwrap_or_else(|error| {
        tracing::warn!(%error, "drives could not be listed");
        Vec::new()
      });
      let today = local_storage_health_date_string();
      let health =
        refresh_storage_health_for_date(days, &today, &key, found, Some(&sink)).await;
      if let Err(error) = record_volume_capacity(days, &key).await {
        tracing::warn!(%error, "volume capacity could not be recorded");
      }
      let check = lock_unpoisoned(&check);
      match health {
        // The search worked, and the screen says why it has no values.
        Err(_) if check.explains_nothing_read() => Ok(check.drives_found()),
        health => health.map(|()| check.drives_found()),
      }
    }
  }

  pub fn gpu_names(&self) -> impl Future<Output = Result<Vec<String>, String>> + use<> {
    let archive = self.require_archive();
    async move {
      archive?;
      dispatch::gpu_archive::select_gpu_names()
        .await
        .map_err(|e| e.to_string())
    }
  }

  pub fn history(
    &self,
    range: Range,
    gpu: Option<String>,
  ) -> impl Future<Output = Result<History, String>> + use<> {
    let archive = self.require_archive();
    async move {
      archive?;
      Ok(database::history(range, gpu).await)
    }
  }

  pub fn export_csv(
    &self,
    kind: ArchiveExportKind,
    range: Range,
    file: PathBuf,
  ) -> impl Future<Output = Result<u64, String>> + use<> {
    let archive = self.require_archive();
    async move {
      archive?;
      database::export_csv(kind, range, &file).await
    }
  }

  pub fn storage_history(
    &self,
    days: u32,
  ) -> impl Future<Output = Result<StorageHistory, String>> + use<> {
    let archive = self.require_archive();
    async move {
      archive?;
      database::storage_history(days).await
    }
  }

  pub fn volume_capacity(
    &self,
    days: u32,
  ) -> impl Future<Output = Result<VolumeCapacity, String>> + use<> {
    let archive = self.require_archive();
    async move {
      archive?;
      database::volume_capacity(days).await
    }
  }

  pub fn apps(
    &self,
    range: Range,
  ) -> impl Future<Output = Result<AppHistory, String>> + use<> {
    let archive = self.require_archive();
    async move {
      archive?;
      database::apps(range).await
    }
  }

  pub fn app_processes(
    &self,
    name: String,
    range: Range,
  ) -> impl Future<Output = Result<Vec<AppProcessUsage>, String>> + use<> {
    let archive = self.require_archive();
    async move {
      archive?;
      database::app_processes(&name, range).await
    }
  }

  pub fn workload_periods(
    &self,
    start: DateTime<Utc>,
    end: DateTime<Utc>,
  ) -> impl Future<Output = Result<WorkloadPeriods, String>> + use<> {
    let archive = self.require_archive();
    let history = Arc::clone(&self.history);
    async move {
      archive?;
      // A sample may hold the lock for seconds under load.
      let threads = blocking(move || Ok(history.logical_processor_count())).await?;
      database::workload_periods(start, end, threads).await
    }
  }

  pub fn app_icons(
    &self,
    names: Vec<String>,
  ) -> impl Future<Output = Result<HashMap<String, IconPixels>, String>> + use<> {
    let archive = self.require_archive();
    async move {
      archive?;
      let mut executables = database::executables().await?;
      executables.retain(|executable| names.contains(&executable.process_name));
      // This reads the files.
      blocking(move || {
        let icons = executables.into_iter().filter_map(|executable| {
          let icon = executable_icon(Path::new(&executable.path))?;
          Some((executable.process_name, icon))
        });
        Ok(icons.collect())
      })
      .await
    }
  }

  pub fn cooling(&self) -> impl Future<Output = Result<Cooling, String>> + use<> {
    let archive = self.require_archive();
    async move {
      archive?;
      database::cooling().await
    }
  }

  pub fn cooling_timeline(
    &self,
    period: CoolingPeriod,
  ) -> impl Future<Output = Result<Timeline, String>> + use<> {
    let archive = self.require_archive();
    async move {
      archive?;
      database::cooling_timeline(period).await
    }
  }

  pub fn cooling_day(
    &self,
    date: NaiveDate,
  ) -> impl Future<Output = Result<Timeline, String>> + use<> {
    let archive = self.require_archive();
    async move {
      archive?;
      database::cooling_day(date).await
    }
  }

  pub fn edit_hardware_changes(
    &self,
    edit: Edit,
  ) -> impl Future<Output = Result<Result<(), HardwareChangeRejection>, String>> + use<>
  {
    let archive = self.require_archive();
    async move {
      archive?;
      database::edit_hardware_changes(edit).await
    }
  }

  pub fn dismiss_detected_change(
    &self,
    moment: NaiveDateTime,
  ) -> impl Future<Output = Result<(), String>> + use<> {
    let archive = self.require_archive();
    async move {
      archive?;
      database::dismiss_detected_change(moment).await
    }
  }

  pub fn back_up(
    &self,
    label: BackupLabel,
    destination: PathBuf,
  ) -> impl Future<Output = Result<(), String>> + use<> {
    let archive = self.require_archive();
    async move {
      archive?;
      let made = backup::create_backup(label, &destination).await;
      database::native(made.map_err(|e| e.to_string())?)
    }
  }

  pub fn read_backup(
    &self,
    file: PathBuf,
  ) -> impl Future<Output = Result<Result<BackupContents, UnusableBackup>, String>> + use<>
  {
    async move {
      Ok(backup::read_backup(&file).await.map_err(|error| {
        tracing::warn!(%error, "a file that cannot be restored");
        match error {
          BackupError::NewerVersion { app_version } => UnusableBackup::Newer(app_version),
          _ => UnusableBackup::Unreadable,
        }
      }))
    }
  }

  pub fn restore_backup(
    &self,
    file: PathBuf,
    current: BackupLabel,
  ) -> impl Future<Output = Result<RestoreEnd, String>> + use<> {
    let has_archive = self.has_archive();
    let directory = self.directory.clone();
    async move {
      if !has_archive {
        return database::restore_unopenable(&directory, &file).await;
      }
      let restored = backup::restore_backup(&file, current).await;
      let restored = database::native(restored.map_err(|e| e.to_string())?)?;
      tracing::info!(previous = %restored.previous.display(), "restored a backup");
      Ok(RestoreEnd::Restored(restored.contents.label))
    }
  }

  pub fn kept_histories(
    &self,
  ) -> impl Future<Output = Result<Vec<KeptHistory>, String>> + use<> {
    let paths = database::paths(&self.directory);
    blocking(move || backup::kept_histories(&paths).map_err(|e| e.to_string()))
  }

  /// While the current history cannot be used, an earlier one is a way back.
  pub fn remove_kept_history(
    &self,
    path: PathBuf,
  ) -> impl Future<Output = Result<(), String>> + use<> {
    let archive = self.require_archive();
    let paths = database::paths(&self.directory);
    async move {
      archive?;
      dispatch::checkpoint().await.map_err(|e| e.to_string())?;
      blocking(move || {
        backup::remove_kept_history(&paths, &path).map_err(|e| e.to_string())
      })
      .await
    }
  }

  pub fn old_copy(
    &self,
  ) -> impl Future<Output = Result<Option<OldCopy>, String>> + use<> {
    let directory = self.directory.clone();
    let is_open = self.has_archive();
    blocking(move || old_copy::find(&directory, is_open).map_err(|e| e.to_string()))
  }

  pub fn remove_old_copy(&self) -> impl Future<Output = Result<(), String>> + use<> {
    let archive = self.require_archive();
    let directory = self.directory.clone();
    async move {
      archive?;
      // Fails when the history that the copy backs up cannot be reached.
      dispatch::checkpoint().await.map_err(|e| e.to_string())?;
      blocking(move || old_copy::remove(&directory).map_err(|e| e.to_string())).await
    }
  }

  /// Reads against a database that was never opened would panic in Core.
  fn require_archive(&self) -> Result<(), String> {
    if self.has_archive() {
      Ok(())
    } else {
      Err("the history database is not open".into())
    }
  }
}

#[cfg(windows)]
fn room_scan(runtime: &Handle, sensor: &Arc<SwitchBotMeterProvider>) -> Option<Switched> {
  use hardviz_core::providers::switchbot_meter::SwitchBotScanController;

  let (handle, sensor) = (runtime.clone(), Arc::clone(sensor));
  Some(Switched::new(
    runtime,
    move || SwitchBotScanController::setup(handle.clone(), Arc::clone(&sensor)),
    SwitchBotScanController::terminate,
  ))
}

/// Core cannot listen on Bluetooth on the other systems yet.
#[cfg(not(windows))]
fn room_scan(_: &Handle, _: &Arc<SwitchBotMeterProvider>) -> Option<Switched> {
  None
}

pub async fn blocking<T: Send + 'static>(
  read: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
  tokio::task::spawn_blocking(read)
    .await
    .map_err(|e| e.to_string())?
}

pub async fn process_icons(
  processes: Vec<ProcessKey>,
  known: HashSet<PathBuf>,
  size: u32,
) -> Result<FoundIcons, String> {
  blocking(move || {
    let files = app_files(&processes);
    let new: HashSet<PathBuf> = files.values().cloned().collect();
    let icons = app_icons(new.difference(&known).cloned().collect(), size);
    Ok(FoundIcons { files, icons })
  })
  .await
}

fn core_platform() -> Result<Arc<dyn CorePlatform>, String> {
  PlatformFactory::shared().map_err(|e| e.to_string())
}

pub async fn cpu(history: Arc<HistoryStore>) -> Result<Cpu, String> {
  blocking(move || {
    let threads = history.logical_processor_count();
    let system = history.system().map_err(|e| e.to_string())?;
    let info = sysinfo_provider::get_cpu_info(lock_unpoisoned(system))?;
    Ok(Cpu { info, threads })
  })
  .await
}

/// The parts of this PC that say what they are. One that does not answer is left
/// out, because that is no sign of another part.
async fn reported_parts(history: Arc<HistoryStore>) -> Vec<ReportedPart> {
  let (cpu, board) = tokio::join!(cpu(history), motherboard());
  let cpu = cpu.map(|cpu| cpu.info.name);
  let board = board.map(|board| {
    if board.product.trim().is_empty() {
      return String::new();
    }
    format!("{} {}", board.manufacturer.trim(), board.product.trim())
  });
  [
    (HardwareChangePart::Cpu, cpu),
    (HardwareChangePart::Motherboard, board),
  ]
  .into_iter()
  .filter_map(|(part, name)| {
    let name = name
      .inspect_err(|error| tracing::debug!(%error, ?part, "a part has no name"))
      .ok()?;
    let name = name.trim().to_owned();
    (!name.is_empty()).then_some(ReportedPart { part, name })
  })
  .collect()
}

pub async fn cpu_temperatures() -> Result<CpuTemperatures, String> {
  let platform = core_platform()?;
  let (cores, ccds) = tokio::join!(
    platform.cpu_core_temperatures(),
    platform.cpu_ccd_temperatures(),
  );
  Ok(CpuTemperatures {
    cores: cores.map_err(|e| e.to_string())?,
    ccds: ccds.map_err(|e| e.to_string())?,
  })
}

fn memory_bytes(history: &HistoryStore) -> Result<MemoryBytes, String> {
  let system = lock_unpoisoned(history.system().map_err(|e| e.to_string())?);
  Ok(MemoryBytes {
    used: system.used_memory(),
    total: system.total_memory(),
  })
}

pub async fn memory() -> Result<MemoryInfo, String> {
  core_platform()?
    .get_memory_info()
    .await
    .map_err(|e| e.to_string())
}

pub async fn memory_details() -> Result<MemoryDetails, String> {
  core_platform()?
    .get_memory_details()
    .await
    .map_err(|e| e.to_string())
}

pub async fn gpus() -> Result<Vec<GraphicInfo>, String> {
  core_platform()?
    .get_gpu_info()
    .await
    .map_err(|e| e.to_string())
}

pub async fn storage() -> Result<Vec<StorageInfo>, String> {
  let mut volumes = blocking(sysinfo_provider::get_storage_info).await?;
  volumes.sort_by(|a, b| a.name.cmp(&b.name));
  Ok(volumes)
}

pub async fn motherboard() -> Result<MotherboardInfo, String> {
  core_platform()?
    .get_motherboard_info()
    .await
    .map_err(|e| e.to_string())
}

pub async fn motherboard_sensor_blocker()
-> Result<Option<MotherboardSensorBlocker>, String> {
  let platform = core_platform()?;
  blocking(move || Ok(platform.motherboard_sensor_blocker())).await
}

pub async fn network() -> Result<Vec<NetworkInfo>, String> {
  let platform = core_platform()?;
  blocking(move || platform.get_network_info().map_err(|e| e.to_string())).await
}

pub async fn platform() -> Result<Platform, String> {
  blocking(|| {
    use sysinfo::System;
    Ok(Platform {
      name: System::long_os_version()
        .or_else(|_| System::name())
        .map_err(|e| e.to_string())?,
      version: System::os_version().unwrap_or_default(),
      architecture: System::cpu_arch(),
    })
  })
  .await
}
