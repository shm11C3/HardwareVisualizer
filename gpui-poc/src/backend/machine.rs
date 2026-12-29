//! This machine: Core's collector, the archive workers, and one-off reads.

use std::{
  path::Path,
  sync::{Arc, Mutex},
  time::Duration,
};

use hardviz_core::{
  collector::{
    HistoryStore, LiveStorageHealthCollector, ProcessGpuCollector,
    SystemMonitorController, live_process_list,
  },
  event_bus::EventBus,
  models::hardware::{
    GraphicInfo, MemoryInfo, MotherboardInfo, NetworkInfo, StorageInfo,
  },
  platform::{factory::PlatformFactory, traits::Platform as CorePlatform},
  providers::sysinfo_provider,
  utils::sync::lock_unpoisoned,
};
use hardviz_persistence::{
  CoolingRollupController, StorageHealthController,
  archive::ArchiveController,
  cleanup_old_data,
  database::{db, dispatch},
};
use tokio::{runtime::Handle, task::JoinHandle};

use super::{Cooling, Cpu, MemoryBytes, Platform, Processes, StorageHealth, database};
use crate::{
  history::{History, Range},
  settings::Settings,
};

const STORAGE_HEALTH_RETENTION_DAYS: u32 = 1_095;
const MONITOR_STOP_TIMEOUT: Duration = Duration::from_secs(3);

#[derive(Default)]
struct Workers {
  monitor: Option<SystemMonitorController>,
  archive: Option<ArchiveController>,
  /// Archive workers that were switched off and may still be writing their last
  /// summary, which needs the database open.
  stopping: Vec<JoinHandle<()>>,
  cooling: Option<CoolingRollupController>,
  storage: Option<StorageHealthController>,
  cleanup: Option<JoinHandle<()>>,
}

pub struct Machine {
  history: Arc<HistoryStore>,
  process_gpu: Arc<ProcessGpuCollector>,
  live_storage: Option<Arc<LiveStorageHealthCollector>>,
  has_archive: bool,
  workers: Mutex<Workers>,
}

impl Machine {
  pub fn start(
    runtime: Handle,
    bus: EventBus,
    directory: &Path,
    settings: &mut Settings,
  ) -> Self {
    let history = Arc::new(HistoryStore::new());
    let process_gpu = Arc::new(ProcessGpuCollector::new());
    let mut workers = Workers::default();

    let has_archive = match runtime.block_on(database::open(directory)) {
      Ok(()) => true,
      Err(error) => {
        tracing::error!(%error, "history is unavailable");
        false
      }
    };
    let storage_key = settings.storage_identity_key();

    if has_archive {
      let (cooling, first_rollup) = CoolingRollupController::setup(runtime.clone());
      workers.cooling = Some(cooling);
      workers.cleanup = settings.retention_days().map(|days| {
        runtime.spawn(async move {
          // Days that were not rolled up yet must be read before they are deleted.
          if first_rollup.await == Ok(true) {
            cleanup_old_data(days).await;
          }
        })
      });
      workers.storage = storage_key.map(|key| {
        StorageHealthController::setup(
          runtime.clone(),
          STORAGE_HEALTH_RETENTION_DAYS,
          key,
        )
      });
    }

    let live_storage = storage_key.map(|key| {
      let collector = Arc::new(LiveStorageHealthCollector::new(key));
      let devices = Arc::clone(&collector);
      runtime.spawn_blocking(move || devices.enumerate_devices());
      collector
    });

    workers.monitor = Some(SystemMonitorController::setup(
      Arc::clone(&history),
      Arc::clone(&process_gpu),
      bus.clone(),
      runtime.clone(),
    ));

    let machine = Self {
      history,
      process_gpu,
      live_storage,
      has_archive,
      workers: Mutex::new(workers),
    };
    machine.set_recording(&runtime, &bus, settings.values().record_history);
    machine
  }

  pub fn has_archive(&self) -> bool {
    self.has_archive
  }

  pub fn set_recording(&self, runtime: &Handle, bus: &EventBus, enabled: bool) {
    let mut workers = lock_unpoisoned(&self.workers);
    if enabled && self.has_archive && workers.archive.is_none() {
      workers.archive = Some(ArchiveController::setup_with_environmental_sensors(
        bus,
        runtime.clone(),
        Arc::default(),
        Some(Arc::clone(&self.process_gpu)),
      ));
    } else if !enabled && let Some(archive) = workers.archive.take() {
      workers.stopping.retain(|task| !task.is_finished());
      workers.stopping.push(runtime.spawn(archive.terminate()));
    }
  }

  /// Same order as the shipped app: the source first, the writers next, the
  /// database last.
  pub fn shutdown(&self, runtime: &Handle) {
    let workers = std::mem::take(&mut *lock_unpoisoned(&self.workers));
    let has_archive = self.has_archive;
    runtime.block_on(async move {
      if let Some(monitor) = workers.monitor {
        let _ = tokio::time::timeout(MONITOR_STOP_TIMEOUT, monitor.terminate()).await;
      }
      if let Some(archive) = workers.archive {
        archive.terminate().await;
      }
      for stopping in workers.stopping {
        let _ = stopping.await;
      }
      if let Some(cooling) = workers.cooling {
        cooling.terminate().await;
      }
      if let Some(storage) = workers.storage {
        storage.terminate().await;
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
      let memory = history.system().ok().map(|system| {
        let system = lock_unpoisoned(system);
        MemoryBytes {
          used: system.used_memory(),
          total: system.total_memory(),
        }
      });
      Ok(Processes { list, memory })
    })
  }

  pub fn cpu(&self) -> impl Future<Output = Result<Cpu, String>> + use<> {
    let history = Arc::clone(&self.history);
    blocking(move || {
      let threads = history.logical_processor_count();
      let system = history.system().map_err(|e| e.to_string())?;
      let info = sysinfo_provider::get_cpu_info(lock_unpoisoned(system))?;
      Ok(Cpu { info, threads })
    })
  }

  pub fn storage_health(
    &self,
  ) -> impl Future<Output = Result<StorageHealth, String>> + use<> {
    let collector = self.live_storage.clone();
    let archive = self.require_archive();
    async move {
      archive?;
      let live = match collector {
        Some(collector) => blocking(move || Ok(collector.read_live())).await?,
        None => Vec::new(),
      };
      let records = dispatch::storage_health::latest_records()
        .await
        .map_err(|e| e.to_string())?;
      Ok(StorageHealth { records, live })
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
      database::history(range, gpu).await
    }
  }

  pub fn cooling(&self) -> impl Future<Output = Result<Cooling, String>> + use<> {
    let archive = self.require_archive();
    async move {
      archive?;
      database::cooling().await
    }
  }

  /// Reads against a database that was never opened would panic in Core.
  fn require_archive(&self) -> Result<(), String> {
    if self.has_archive {
      Ok(())
    } else {
      Err("the history database is not open".into())
    }
  }
}

async fn blocking<T: Send + 'static>(
  read: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
  tokio::task::spawn_blocking(read)
    .await
    .map_err(|e| e.to_string())?
}

fn core_platform() -> Result<Arc<dyn CorePlatform>, String> {
  PlatformFactory::shared().map_err(|e| e.to_string())
}

pub async fn memory() -> Result<MemoryInfo, String> {
  core_platform()?
    .get_memory_info()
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
