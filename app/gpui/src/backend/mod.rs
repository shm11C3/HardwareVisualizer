//! Where the screens get their data: this machine, or generated demo data.
//!
//! Core needs a tokio runtime and GPUI has its own executor. Every read here is
//! spawned on the runtime and returns a [`Fetch`] the UI awaits, so no screen
//! touches tokio or blocks the UI thread.

mod analytics;
mod database;
pub mod demo;
mod external_access;
mod machine;
mod old_copy;
mod sensors;

pub use analytics::Analytics;
pub use database::{HistoryProblem, RestoreEnd, SetAside, is_unconverted};
#[cfg(test)]
pub use demo::sensors as demo_sensors;
pub use external_access::{ExternalAccess, LastQuery, Status as AccessStatus};
pub use old_copy::OldCopy;
pub use sensors::{Sensors, SetupEnd};

use std::{
  collections::{HashMap, HashSet},
  path::{Path, PathBuf},
  sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc,
  },
};

use chrono::{DateTime, NaiveDate, NaiveDateTime, Utc};
use gpui::{App, Global};
use hardviz_core::{
  event_bus::EventBus,
  models::{
    CpuCcdTemperature, CpuCoreTemperature, ExternalComponentReasonKind,
    ExternalSensorDeviceCollection, MetricsSnapshot, MotherboardSensorBlocker,
    hardware::{
      CpuInfo, GraphicInfo, LiveStorageHealth, MemoryDetails, MemoryInfo,
      MotherboardInfo, NetworkInfo, ProcessInfo, StorageHealthRecord, StorageInfo,
    },
  },
  platform::process_executable::{AppIcon, IconPixels, ProcessKey},
  providers::switchbot_meter::DiscoveredSensor,
};
use hardviz_persistence::{
  archive_export::ArchiveExportKind,
  backup::{BackupContents, BackupLabel, KeptHistory},
  cooling_band_comparison::CoolingBandComparison,
  cooling_covariate_comparison::CoolingCovariateComparison,
  cooling_verdict::CoolingVerdict,
  detected_hardware::DetectedChange,
  hardware_change::HardwareChangeRejection,
  hardware_change_comparison::HardwareChangeComparison,
  period_temperature::PeriodTemperatures,
  process_usage::{AppProcessUsage, AppUsage},
  workload_period::WorkloadPeriods,
};
use hardviz_product_analytics::{ProductEvent, settings::ProductAnalyticsDecision};
use tokio::{
  runtime::Handle,
  sync::{broadcast::Receiver, mpsc::UnboundedSender},
  task::{AbortHandle, JoinError, JoinHandle},
};

use crate::{
  insights::{
    cooling_timeline::{CoolingPeriod, Timeline},
    hardware_changes::{Edit, HardwareChanges},
    history::{History, Range},
    storage_history::StorageHistory,
    volume_capacity::VolumeCapacity,
  },
  monitoring::report::Evidence,
  saved::settings::{Settings, Values},
  update::{
    self, Package,
    release::{self, Release},
  },
};

/// Why a file cannot be restored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UnusableBackup {
  /// This version of the app made it.
  Newer(String),
  Unreadable,
}

/// A read running on the runtime.
pub struct Fetch<T> {
  task: JoinHandle<Result<T, String>>,
  stops_when_dropped: bool,
}

impl<T> Fetch<T> {
  fn new(task: JoinHandle<Result<T, String>>) -> Self {
    Self {
      task,
      stops_when_dropped: false,
    }
  }

  /// For a long read of the database, which would keep later reads waiting. Never
  /// for a write.
  fn stop_when_dropped(mut self) -> Self {
    self.stops_when_dropped = true;
    self
  }

  /// To stop it and still learn whether it had finished: [`Self::settle`] then
  /// returns either what came of it or an error.
  pub fn abort_handle(&self) -> AbortHandle {
    self.task.abort_handle()
  }

  pub async fn settle(mut self) -> Result<T, String> {
    (&mut self.task)
      .await
      .unwrap_or_else(|error: JoinError| Err(error.to_string()))
  }
}

impl<T> Drop for Fetch<T> {
  fn drop(&mut self) {
    if self.stops_when_dropped {
      self.task.abort();
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MemoryBytes {
  pub used: u64,
  pub total: u64,
}

#[derive(Debug, Clone)]
pub struct Processes {
  pub list: Vec<ProcessInfo>,
  pub memory: Option<MemoryBytes>,
}

/// What was found of the icons of some processes.
#[derive(Debug, Default)]
pub struct FoundIcons {
  /// What stands for the app of a process.
  pub files: HashMap<ProcessKey, PathBuf>,
  /// By file, without those that were known before.
  pub icons: HashMap<PathBuf, AppIcon>,
}

#[derive(Debug, Clone)]
pub struct Cpu {
  pub info: CpuInfo,
  pub threads: usize,
}

impl Cpu {
  /// The base clock in MHz. Only Windows reports one. Elsewhere the clock that is
  /// read once is that of one core at the start of the app.
  pub fn base_clock(&self) -> Option<u32> {
    (cfg!(windows) && self.info.clock > 0).then_some(self.info.clock)
  }
}

/// Both are empty on a CPU that does not report them.
#[derive(Debug, Clone, Default)]
pub struct CpuTemperatures {
  pub cores: Vec<CpuCoreTemperature>,
  pub ccds: Vec<CpuCcdTemperature>,
}

impl CpuTemperatures {
  pub fn has_reading(&self) -> bool {
    let mut cores = self.cores.iter();
    cores.any(|core| core.temperature_celsius.is_some())
      || self
        .ccds
        .iter()
        .any(|ccd| ccd.temperature_celsius.is_some())
  }

  /// Keeps the list of what is measured.
  pub fn forget_readings(&mut self) {
    for core in &mut self.cores {
      core.temperature_celsius = None;
    }
    for ccd in &mut self.ccds {
      ccd.temperature_celsius = None;
    }
  }
}

#[derive(Debug, Clone)]
pub struct Platform {
  pub name: String,
  pub version: String,
  pub architecture: String,
}

#[derive(Debug, Clone)]
pub struct AppHistory {
  pub apps: Vec<AppUsage>,
  /// `None` when no GPU use has been recorded yet.
  pub gpu_since: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone)]
pub struct Cooling {
  pub verdict: CoolingVerdict,
  /// Days were recorded, but none with a CPU temperature.
  pub has_no_temperature: bool,
  pub bands: CoolingBandComparison,
  /// What else changed while idle.
  pub covariates: CoolingCovariateComparison,
  /// What each of the changes did.
  pub comparisons: Vec<HardwareChangeComparison>,
  /// How hot the CPU normally is with each configuration.
  pub temperatures: PeriodTemperatures,
  pub changes: HardwareChanges,
  /// Replaced parts that the user has not recorded.
  pub detected: Vec<DetectedChange>,
}

#[derive(Debug, Clone, Default)]
pub struct StorageHealth {
  pub records: Vec<StorageHealthRecord>,
  pub live: Vec<LiveStorageHealth>,
  pub check: StorageCheck,
}

/// What the last check of the drives says about those without a record.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum StorageCheck {
  /// Turned off in the settings file, or that file could not be used.
  #[default]
  Off,
  /// The first one since the app started has not finished.
  Running,
  Done {
    /// Why smartctl was needed but did not answer.
    smartctl: Option<ExternalComponentReasonKind>,
    /// The ids of the drives that were read.
    read: Vec<String>,
    unread: Vec<Unread>,
  },
}

/// A drive that no source could read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unread {
  pub name: String,
  /// The ones it can have in its records from other days. Empty when the system
  /// does not tell enough about the drive.
  pub device_ids: Vec<String>,
}

impl StorageCheck {
  /// How many drives the check found, with those that it could not read.
  pub fn drives_found(&self) -> usize {
    match self {
      Self::Done { read, unread, .. } => read.len() + unread.len(),
      Self::Off | Self::Running => 0,
    }
  }

  /// No drive could be read, and there is something to say about it.
  pub fn explains_nothing_read(&self) -> bool {
    match self {
      Self::Done {
        smartctl,
        read,
        unread,
      } => read.is_empty() && (smartctl.is_some() || !unread.is_empty()),
      Self::Off | Self::Running => false,
    }
  }
}

pub enum Source {
  Machine(Box<machine::Machine>),
  Demo(Arc<DemoState>),
}

/// What the user did with the generated data since the start.
#[derive(Default)]
pub struct DemoState {
  /// PawnIO was "installed".
  has_pawnio: AtomicBool,
  has_dismissed_change: AtomicBool,
}

pub struct Backend {
  runtime: Handle,
  source: Source,
  analytics: Analytics,
  external_access: ExternalAccess,
  /// What was read, for tests of when it is.
  #[cfg(test)]
  pub reads: std::sync::Mutex<Vec<&'static str>>,
  /// What was saved. The generated data does not change by it.
  #[cfg(test)]
  pub edits: std::sync::Mutex<Vec<Edit>>,
  /// What the next read of the history waits for, for tests of a late answer.
  #[cfg(test)]
  pub history_gate: std::sync::Mutex<Option<tokio::sync::oneshot::Receiver<()>>>,
  #[cfg(test)]
  pub staged: std::sync::Mutex<Staged>,
}

/// What tests put in place of the generated data.
#[cfg(test)]
#[derive(Default)]
pub struct Staged {
  /// Why every read and every change fails.
  pub error: Option<&'static str>,
  pub cooling: Option<Cooling>,
  pub cpu_temperatures: Option<CpuTemperatures>,
  pub old_copy: Option<Option<OldCopy>>,
}

#[derive(Clone)]
pub struct SharedBackend(pub Arc<Backend>);

impl Global for SharedBackend {}

/// Run `read` on the runtime against this machine, or `demo` when the app was
/// started with generated data.
macro_rules! fetch {
  ($self:ident, |$machine:ident| $read:expr, $demo:expr) => {{
    #[cfg(test)]
    {
      $self.reads.lock().unwrap().push(stringify!($read));
      if let Some(error) = $self.staged.lock().unwrap().error {
        return Fetch::new($self.runtime.spawn(async { Err(error.to_owned()) }));
      }
    }
    match &$self.source {
      Source::Machine($machine) => Fetch::new($self.runtime.spawn($read)),
      Source::Demo(_) => Fetch::new($self.runtime.spawn(async move { Ok($demo) })),
    }
  }};
}

/// Generates data, unless a test put something in its place.
macro_rules! generated {
  ($self:ident, $field:ident, $demo:expr) => {{
    #[cfg(not(test))]
    let generate = $demo;
    #[cfg(test)]
    let generate = {
      let staged = $self.staged.lock().unwrap().$field.clone();
      move || staged.unwrap_or_else($demo)
    };
    generate
  }};
}

impl Backend {
  pub fn demo(runtime: Handle) -> (Self, Receiver<Arc<MetricsSnapshot>>) {
    // Room for the minute of history the generator publishes at once.
    let bus = EventBus::with_capacity(128);
    let receiver = bus.subscribe();
    runtime.spawn(demo::publish(bus));
    let backend = Self {
      runtime,
      source: Source::Demo(Arc::default()),
      analytics: Analytics::demo(),
      external_access: ExternalAccess::demo(),
      #[cfg(test)]
      reads: Default::default(),
      #[cfg(test)]
      edits: Default::default(),
      #[cfg(test)]
      history_gate: Default::default(),
      #[cfg(test)]
      staged: Default::default(),
    };
    (backend, receiver)
  }

  /// Start reading this machine and recording into `directory`. `label` is for the
  /// backup that is kept when the history has to be upgraded first. `owns_identifier`
  /// is for [`ExternalAccess::start`].
  pub fn machine(
    runtime: Handle,
    directory: &Path,
    settings: &mut Settings,
    label: BackupLabel,
    owns_identifier: bool,
  ) -> (Self, Receiver<Arc<MetricsSnapshot>>) {
    let bus = EventBus::new();
    let receiver = bus.subscribe();
    let machine =
      machine::Machine::start(runtime.clone(), bus.clone(), directory, settings, label);
    let analytics = Analytics::start(
      settings.file(),
      settings.values(),
      machine.history_store(),
      machine.has_archive(),
      &bus,
      &runtime,
    );
    let external_access = ExternalAccess::start(
      owns_identifier,
      machine.has_archive(),
      settings.values(),
      machine.history_store(),
      bus,
      &runtime,
    );
    let backend = Self {
      runtime,
      source: Source::Machine(Box::new(machine)),
      analytics,
      external_access,
      #[cfg(test)]
      reads: Default::default(),
      #[cfg(test)]
      edits: Default::default(),
      #[cfg(test)]
      history_gate: Default::default(),
      #[cfg(test)]
      staged: Default::default(),
    };
    (backend, receiver)
  }

  pub fn get(cx: &App) -> Arc<Self> {
    cx.global::<SharedBackend>().0.clone()
  }

  pub fn is_demo(&self) -> bool {
    matches!(self.source, Source::Demo(_))
  }

  /// `false` when the history database could not be opened.
  pub fn has_archive(&self) -> bool {
    match &self.source {
      Source::Machine(machine) => machine.has_archive(),
      Source::Demo(_) => true,
    }
  }

  /// `None` when there is a history.
  pub fn history_problem(&self) -> Option<HistoryProblem> {
    match &self.source {
      Source::Machine(machine) => machine.history_problem().cloned(),
      Source::Demo(_) => None,
    }
  }

  /// Makes room for an empty history. Only while there is a problem with it, and
  /// after the user agreed.
  pub fn set_history_aside(&self) -> Fetch<SetAside> {
    fetch!(self, |machine| machine.set_history_aside(), SetAside::Moved)
  }

  /// Record what the settings ask for, from now on.
  pub fn follow(&self, values: &Values) {
    if let Source::Machine(machine) = &self.source {
      machine.follow(&values.core);
    }
    self.analytics.follow(values);
    self.external_access.follow(values);
  }

  pub fn external_access(&self) -> &ExternalAccess {
    &self.external_access
  }

  pub fn analytics(&self) -> &Analytics {
    &self.analytics
  }

  pub fn decide_on_analytics(&self, decision: ProductAnalyticsDecision) -> Fetch<()> {
    Fetch::new(self.analytics.decide(decision, &self.runtime))
  }

  /// Asks GitHub, see [`crate::update::release::newer`].
  pub fn newer_release(&self, package: &'static str) -> Fetch<Option<Release>> {
    fetch!(self, |_machine| release::newer(package), None)
  }

  /// Sends each new percentage.
  pub fn download_update(
    &self,
    release: Release,
    progress: UnboundedSender<u8>,
  ) -> Fetch<Vec<u8>> {
    fetch!(self, |_machine| release.download(progress), {
      drop((release, progress));
      Vec::new()
    })
    .stop_when_dropped()
  }

  pub fn install_update(&self, package: Package, content: Vec<u8>) -> Fetch<()> {
    let install = move || update::install(package, &content);
    fetch!(
      self,
      |_machine| async {
        let end = tokio::task::spawn_blocking(install).await;
        end.unwrap_or_else(|error| Err(error.to_string()))
      },
      drop(install)
    )
  }

  /// Counts one use, if the user agreed to that.
  pub fn record(&self, event: ProductEvent) {
    self.analytics.service.record(event);
  }

  /// The room temperature sensors in range.
  pub fn room_sensors(&self) -> Vec<DiscoveredSensor> {
    match &self.source {
      Source::Machine(machine) => machine.room_sensors(),
      Source::Demo(_) => demo::room_sensors(),
    }
  }

  /// What the compatibility report knows beside the readings.
  pub fn report_evidence(&self) -> Evidence {
    match &self.source {
      Source::Machine(machine) => machine.report_evidence(),
      Source::Demo(_) => Evidence::default(),
    }
  }

  /// Generated data stays as it is.
  pub fn edit_hardware_changes(
    &self,
    edit: Edit,
  ) -> Fetch<Result<(), HardwareChangeRejection>> {
    #[cfg(test)]
    self.edits.lock().unwrap().push(edit.clone());
    fetch!(self, |machine| machine.edit_hardware_changes(edit), Ok(()))
  }

  /// Stops suggesting a change, because it was recorded or was none.
  pub fn dismiss_detected_change(&self, moment: NaiveDateTime) -> Fetch<()> {
    if let Source::Demo(state) = &self.source {
      state.has_dismissed_change.store(true, Ordering::Relaxed);
    }
    fetch!(self, |machine| machine.dismiss_detected_change(moment), ())
  }

  /// Writes the history and `label` to `destination`, while recording continues.
  pub fn back_up(&self, label: BackupLabel, destination: PathBuf) -> Fetch<()> {
    fetch!(self, |machine| machine.back_up(label, destination), {
      let _ = (label, destination);
    })
  }

  pub fn read_backup(
    &self,
    backup: PathBuf,
  ) -> Fetch<Result<BackupContents, UnusableBackup>> {
    fetch!(self, |machine| machine.read_backup(backup), {
      let _ = backup;
      Ok(demo::backup_contents())
    })
  }

  /// Replaces the history, also one that could not be opened, so only after the user
  /// agreed. `current` labels the history that is kept, if it can be labelled.
  /// `restored` also gets the label of the backup, for a caller that cannot await.
  pub fn restore_backup(
    &self,
    backup: PathBuf,
    current: BackupLabel,
    restored: mpsc::Sender<BackupLabel>,
  ) -> Fetch<RestoreEnd> {
    let machine = match &self.source {
      Source::Machine(machine) => Some(machine.restore_backup(backup, current.clone())),
      Source::Demo(_) => None,
    };
    Fetch::new(self.runtime.spawn(async move {
      let end = match machine {
        Some(restoring) => restoring.await?,
        None => RestoreEnd::Restored(current),
      };
      if let RestoreEnd::Restored(label) = &end {
        let _ = restored.send(label.clone());
      }
      Ok(end)
    }))
  }

  /// What a restore or an update replaced, the newest one first.
  pub fn kept_histories(&self) -> Fetch<Vec<KeptHistory>> {
    fetch!(
      self,
      |machine| machine.kept_histories(),
      demo::kept_histories()
    )
  }

  /// Deletes it for good, so only after the user agreed.
  pub fn remove_kept_history(&self, path: PathBuf) -> Fetch<()> {
    fetch!(
      self,
      |machine| machine.remove_kept_history(path),
      drop(path)
    )
  }

  /// The database that 1.x set aside when it converted the history.
  pub fn old_copy(&self) -> Fetch<Option<OldCopy>> {
    let generate = generated!(self, old_copy, || None);
    fetch!(self, |machine| machine.old_copy(), generate())
  }

  /// Deletes it for good, so only after the user agreed.
  pub fn remove_old_copy(&self) -> Fetch<()> {
    fetch!(self, |machine| machine.remove_old_copy(), ())
  }

  /// The sensor service and PawnIO.
  pub fn sensors(&self) -> Fetch<Sensors> {
    let is_installed = self.is_demo_installed();
    fetch!(
      self,
      |_machine| sensors::read(),
      demo::sensors(is_installed)
    )
  }

  fn is_demo_installed(&self) -> bool {
    matches!(&self.source, Source::Demo(done) if done.has_pawnio.load(Ordering::Relaxed))
  }

  /// Windows asks the user first. Only after the user agreed to an installation.
  pub fn set_up_pawnio(&self) -> Fetch<SetupEnd> {
    let done = match &self.source {
      Source::Machine(_) => Arc::default(),
      Source::Demo(done) => Arc::clone(done),
    };
    fetch!(self, |_machine| sensors::set_up(), {
      demo::set_up_pawnio().await;
      done.has_pawnio.store(true, Ordering::Relaxed);
      SetupEnd::Installed
    })
  }

  /// Stop the workers in order and close the database. Blocks, so call it after
  /// the UI has gone.
  pub fn shutdown(&self) {
    self.runtime.block_on(self.external_access.stop());
    self.runtime.block_on(self.analytics.stop());
    if let Source::Machine(machine) = &self.source {
      machine.shutdown(&self.runtime);
    }
  }

  pub fn processes(&self) -> Fetch<Processes> {
    fetch!(self, |machine| machine.processes(), demo::processes())
  }

  /// The memory in use, without the cost of listing the processes.
  pub fn memory_bytes(&self) -> Fetch<MemoryBytes> {
    fetch!(self, |machine| machine.memory_bytes(), demo::memory_bytes())
  }

  pub fn cpu(&self) -> Fetch<Cpu> {
    fetch!(
      self,
      |machine| machine::cpu(machine.history_store()),
      demo::cpu()
    )
  }

  pub fn cpu_temperatures(&self) -> Fetch<CpuTemperatures> {
    let generate = generated!(self, cpu_temperatures, demo::cpu_temperatures);
    fetch!(self, |_machine| machine::cpu_temperatures(), generate())
  }

  pub fn cooling_devices(&self) -> Fetch<ExternalSensorDeviceCollection> {
    fetch!(
      self,
      |machine| machine.cooling_devices(),
      demo::cooling_devices()
    )
  }

  pub fn motherboard_sensor_blocker(&self) -> Fetch<Option<MotherboardSensorBlocker>> {
    fetch!(
      self,
      |_machine| machine::motherboard_sensor_blocker(),
      demo::motherboard_sensor_blocker()
    )
  }

  pub fn memory(&self) -> Fetch<MemoryInfo> {
    fetch!(self, |_machine| machine::memory(), demo::memory())
  }

  /// Linux asks for an administrator's password, so only when the user wants it.
  pub fn memory_details(&self) -> Fetch<MemoryDetails> {
    fetch!(
      self,
      |_machine| machine::memory_details(),
      demo::memory_details()
    )
  }

  pub fn gpus(&self) -> Fetch<Vec<GraphicInfo>> {
    fetch!(self, |_machine| machine::gpus(), demo::gpus())
  }

  pub fn storage(&self) -> Fetch<Vec<StorageInfo>> {
    fetch!(self, |_machine| machine::storage(), demo::storage())
  }

  pub fn motherboard(&self) -> Fetch<MotherboardInfo> {
    fetch!(self, |_machine| machine::motherboard(), demo::motherboard())
  }

  pub fn network(&self) -> Fetch<Vec<NetworkInfo>> {
    fetch!(self, |_machine| machine::network(), demo::network())
  }

  pub fn platform(&self) -> Fetch<Platform> {
    fetch!(self, |_machine| machine::platform(), demo::platform())
  }

  pub fn storage_health(&self) -> Fetch<StorageHealth> {
    fetch!(
      self,
      |machine| machine.storage_health(),
      demo::storage_health()
    )
  }

  /// Looks for the drives again and renews the record of today. The answer is how
  /// many there are.
  pub fn refresh_drives(&self) -> Fetch<usize> {
    fetch!(
      self,
      |machine| machine.refresh_drives(),
      demo::storage_health().check.drives_found()
    )
  }

  pub fn gpu_names(&self) -> Fetch<Vec<String>> {
    fetch!(self, |machine| machine.gpu_names(), demo::gpu_names())
  }

  pub fn history(&self, range: Range, gpu: Option<String>) -> Fetch<History> {
    #[cfg(test)]
    let gate = self.history_gate.lock().unwrap().take();
    fetch!(self, |machine| machine.history(range, gpu), {
      #[cfg(test)]
      if let Some(gate) = gate {
        let _ = gate.await;
      }
      demo::history(range, gpu.as_deref())
    })
    .stop_when_dropped()
  }

  /// Writes the recorded minutes of `range` to `file` and returns how many rows it
  /// has. The file appears only once it is complete, so this may be stopped.
  pub fn export_csv(
    &self,
    kind: ArchiveExportKind,
    range: Range,
    file: PathBuf,
  ) -> Fetch<u64> {
    fetch!(self, |machine| machine.export_csv(kind, range, file), {
      let _ = file;
      demo::exported_rows(kind, range)
    })
    .stop_when_dropped()
  }

  pub fn apps(&self, range: Range) -> Fetch<AppHistory> {
    fetch!(self, |machine| machine.apps(range), demo::apps(range)).stop_when_dropped()
  }

  /// The processes of one app, the largest use first.
  pub fn app_processes(&self, name: String, range: Range) -> Fetch<Vec<AppProcessUsage>> {
    fetch!(
      self,
      |machine| machine.app_processes(name, range),
      demo::app_processes(&name, range)
    )
    .stop_when_dropped()
  }

  /// When an app kept the CPU or GPU busy.
  pub fn workload_periods(
    &self,
    start: DateTime<Utc>,
    end: DateTime<Utc>,
  ) -> Fetch<WorkloadPeriods> {
    fetch!(
      self,
      |machine| machine.workload_periods(start, end),
      demo::workload_periods(start, end)
    )
    .stop_when_dropped()
  }

  /// The icons of the apps that have one. The generated apps have none.
  pub fn app_icons(&self, names: Vec<String>) -> Fetch<HashMap<String, IconPixels>> {
    fetch!(self, |machine| machine.app_icons(names), HashMap::new())
  }

  /// The icons of running processes for a square of `size` pixels, without reading
  /// those of the files in `known` again.
  pub fn process_icons(
    &self,
    processes: Vec<ProcessKey>,
    known: HashSet<PathBuf>,
    size: u32,
  ) -> Fetch<FoundIcons> {
    fetch!(
      self,
      |_machine| machine::process_icons(processes, known, size),
      demo::process_icons(&processes)
    )
  }

  /// The Storage Health Records of every drive over the last `days` days.
  pub fn storage_history(&self, days: u32) -> Fetch<StorageHistory> {
    fetch!(
      self,
      |machine| machine.storage_history(days),
      demo::storage_history(days)
    )
    .stop_when_dropped()
  }

  /// How full the volumes were over the last `days` days.
  pub fn volume_capacity(&self, days: u32) -> Fetch<VolumeCapacity> {
    fetch!(
      self,
      |machine| machine.volume_capacity(days),
      demo::volume_capacity(days)
    )
    .stop_when_dropped()
  }

  pub fn cooling(&self) -> Fetch<Cooling> {
    let has_suggestion = !matches!(
      &self.source,
      Source::Demo(state) if state.has_dismissed_change.load(Ordering::Relaxed)
    );
    let generate = generated!(self, cooling, demo::cooling);
    fetch!(self, |machine| machine.cooling(), {
      let mut cooling = generate();
      cooling.detected.retain(|_| has_suggestion);
      cooling
    })
  }

  pub fn cooling_timeline(&self, period: CoolingPeriod) -> Fetch<Timeline> {
    fetch!(
      self,
      |machine| machine.cooling_timeline(period),
      demo::cooling_timeline(period)
    )
  }

  /// One day in small steps, to find the time of a change in it.
  pub fn cooling_day(&self, date: NaiveDate) -> Fetch<Timeline> {
    fetch!(
      self,
      |machine| machine.cooling_day(date),
      demo::cooling_day(date)
    )
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use tokio::{sync::oneshot, task::yield_now};

  #[test]
  fn forgotten_temperatures_are_still_listed_but_no_reading() {
    let core = |temperature_celsius| CpuCoreTemperature {
      processor_group: 0,
      logical_processor: 0,
      temperature_celsius,
    };
    let ccd = |temperature_celsius| CpuCcdTemperature {
      package_index: 0,
      ccd_slot: 1,
      temperature_celsius,
    };
    assert!(!CpuTemperatures::default().has_reading());
    // Some CPUs report only one of the two.
    for mut temperatures in [
      CpuTemperatures {
        cores: vec![core(None), core(Some(50.))],
        ccds: vec![ccd(None)],
      },
      CpuTemperatures {
        cores: vec![core(None), core(None)],
        ccds: vec![ccd(Some(50.))],
      },
    ] {
      assert!(temperatures.has_reading());
      temperatures.forget_readings();
      assert!(!temperatures.has_reading());
      assert_eq!([temperatures.cores.len(), temperatures.ccds.len()], [2, 1]);
    }
  }

  /// Whether a read that waits is still there after its `Fetch` was dropped.
  async fn survives(prepare: fn(Fetch<()>) -> Fetch<()>) -> bool {
    let (sender, receiver) = oneshot::channel::<()>();
    let task = tokio::spawn(async move {
      let _ = receiver.await;
      Ok(())
    });
    drop(prepare(Fetch::new(task)));
    for _ in 0..8 {
      yield_now().await;
    }
    !sender.is_closed()
  }

  #[tokio::test]
  async fn only_a_read_that_may_stop_ends_with_its_fetch() {
    assert!(survives(|fetch| fetch).await);
    assert!(!survives(Fetch::stop_when_dropped).await);
  }
}
