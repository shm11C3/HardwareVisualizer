//! Hardware-archive worker.
//!
//! The worker subscribes to [`hardviz_core::event_bus::EventBus`] and maintains
//! its own rolling buffers of per-second samples. Every
//! [`HARDWARE_ARCHIVE_INTERVAL_SECONDS`] it computes avg/min/max stats
//! and writes them through [`crate::database`].
//!
//! Persistence intentionally does **not** share the collector's
//! `HistoryStore` `Arc<Mutex<...>>` bag: the only path from collector to
//! persistence is the broadcast channel, which means a slow DB write
//! cannot back-pressure sensor polling.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;

use tokio::runtime::Handle;
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::watch;
use tokio::task::JoinHandle;
use tokio::time::{Duration, MissedTickBehavior, interval};

use crate::archive_data::{
  AmbientData, FanArchiveRow, GpuData, HardwareArchiveRow, HardwareData,
  ProcessExecutable, ProcessGpuStatData, ProcessStatData,
};
use hardviz_core::collector::ProcessGpuCollector;
use hardviz_core::event_bus::EventBus;
use hardviz_core::models::{
  FanSpeedStatus, GpuClocks, GpuMetric, MetricsSnapshot, MotherboardFanSpeed,
  ProcessGpuUsageSpan, ProcessSample,
};
use hardviz_core::providers::environmental::EnvironmentalSensorRegistry;
use hardviz_core::{log_info, log_warn};

/// Interval between archive writes. Matches the 60-sample history
/// buffer the collector keeps, so each archive row summarizes one
/// minute of samples.
pub const HARDWARE_ARCHIVE_INTERVAL_SECONDS: u64 = 60;

/// How many apps (the processes of one name) each ranking archives per minute.
const PROCESS_RECORD_LIMIT: usize = 5;
/// Archiving stops at this share of an app's use, because its many remaining
/// processes would add rows but almost no use.
const APP_USAGE_COVERAGE: f64 = 0.95;
/// Bounds the CPU or GPU rows of one app. Only a parallel build comes near it:
/// it starts hundreds of short processes a minute, each a tiny share of the CPU,
/// and a low limit would hide it from the Workload Periods, which sum these
/// rows.
const APP_PROCESS_LIMIT: usize = 1000;
/// Memory gets a lower bound: every process holds some, so covering most of it
/// would archive nearly the whole app each minute.
const APP_MEMORY_PROCESS_LIMIT: usize = 5;
const PROCESS_HISTORY_BUFFER: usize = 60;

/// No PC keeps a process running for ten years. A start time that could not be
/// read is 0, which makes the running time count from 1970.
const MAX_PLAUSIBLE_RUN_TIME_SECS: u64 = 60 * 60 * 24 * 365 * 10;

#[derive(Debug, Clone, Copy)]
enum ProcessRankingMetric {
  Cpu,
  Memory,
  /// GPU-heavy processes can use little CPU, so they need their own ranking
  /// to be archived at all (#2720).
  Gpu,
}

impl ProcessRankingMetric {
  const ALL: [Self; 3] = [Self::Cpu, Self::Memory, Self::Gpu];

  /// What one process adds to its app's sum. GPU usage is weighted by its
  /// covered seconds, the way a Workload Period sums a name's GPU usage.
  fn usage(self, candidate: &ProcessCandidate) -> f64 {
    match self {
      Self::Cpu => f64::from(candidate.stat.cpu_usage),
      Self::Memory => f64::from(candidate.minute_memory_kb),
      Self::Gpu => candidate
        .gpu
        .map_or(0.0, |gpu| gpu.average * gpu.covered_seconds),
    }
  }

  fn process_limit(self) -> usize {
    match self {
      Self::Cpu | Self::Gpu => APP_PROCESS_LIMIT,
      Self::Memory => APP_MEMORY_PROCESS_LIMIT,
    }
  }
}

/// Background controller for the archive worker. Returned by
/// [`ArchiveController::setup`]; call [`ArchiveController::terminate`]
/// to drain the task on shutdown.
pub struct ArchiveController {
  handle: JoinHandle<()>,
  stop_tx: watch::Sender<bool>,
}

impl ArchiveController {
  /// Spawn the archive worker on `runtime`. The worker subscribes to
  /// `bus` immediately so no snapshots are missed between setup and the
  /// first tick.
  pub fn setup(bus: &EventBus, runtime: Handle) -> Self {
    Self::setup_with_environmental_sensors(bus, runtime, Arc::default(), None)
  }

  /// [`ArchiveController::setup`] with ambient sources attached (#2043).
  ///
  /// The registry rides the same one-minute tick as the hardware row, so
  /// an ambient reading and the CPU temperature it explains land on the
  /// same minute. An empty registry behaves exactly like [`Self::setup`].
  ///
  /// With `process_gpu`, the worker demands per-process GPU usage while the
  /// native database can store it (#2720, ADR 0030). It re-checks on every
  /// write cycle, so a conversion that selects the native database starts
  /// the demand, and it withdraws the demand when it stops.
  pub fn setup_with_environmental_sensors(
    bus: &EventBus,
    runtime: Handle,
    environmental_sensors: Arc<EnvironmentalSensorRegistry>,
    process_gpu: Option<Arc<ProcessGpuCollector>>,
  ) -> Self {
    let (stop_tx, mut stop_rx) = watch::channel(false);
    let mut rx = bus.subscribe();

    let handle = runtime.spawn(async move {
      let mut tracker = ArchiveTracker::with_environmental_sensors(environmental_sensors);
      let mut ticker =
        interval(Duration::from_secs(HARDWARE_ARCHIVE_INTERVAL_SECONDS));
      ticker.set_missed_tick_behavior(MissedTickBehavior::Skip);
      // The first tick fires immediately; consume it so the first archive
      // write is delayed by a full interval and has data to summarize.
      ticker.tick().await;
      sync_process_gpu_demand(process_gpu.as_deref()).await;

      loop {
        // `biased;` makes `tokio::select!` poll branches top-to-bottom
        // deterministically. Order matters: shutdown stays at the top
        // so a stop signal is never delayed; the periodic archive
        // ticker comes next so a continuously-ready snapshot stream
        // (e.g. when the collector temporarily out-paces us, or after
        // a `Lagged` recovery) cannot starve the 60-second write;
        // `rx.recv()` is last and may shed a snapshot in favor of an
        // overdue write - which is fine because the tracker only ever
        // computes aggregates over its 60-sample rings.
        tokio::select! {
          biased;
          changed = stop_rx.changed() => {
            if changed.is_err() || *stop_rx.borrow() {
              log_info!(
                "archive worker shutdown signal received",
                "persistence::archive",
                None::<&str>
              );
              break;
            }
          }
          _ = ticker.tick() => {
            let start = std::time::Instant::now();
            tracker.write_archive().await;
            sync_process_gpu_demand(process_gpu.as_deref()).await;
            let elapsed = start.elapsed();
            if elapsed > Duration::from_secs(HARDWARE_ARCHIVE_INTERVAL_SECONDS) {
              log_warn!(
                &format!("overrun {:?} (> {}s)", elapsed, HARDWARE_ARCHIVE_INTERVAL_SECONDS),
                "persistence::archive",
                None::<&str>
              );
            }
          }
          received = rx.recv() => match received {
            Ok(snapshot) => tracker.ingest(snapshot),
            Err(RecvError::Lagged(skipped)) => {
              log_warn!(
                &format!("archive worker lagged, dropped {skipped} snapshot(s)"),
                "persistence::archive",
                None::<&str>
              );
            }
            Err(RecvError::Closed) => break,
          },
        }
      }

      // Phase 5 (#1408): write a final summary on shutdown so samples
      // accumulated since the last 60s tick are not lost when the user
      // explicitly quits. `is_dirty()` skips the flush when nothing has
      // been ingested since the previous write - common when shutdown
      // lands within a fraction of a second after a scheduled tick.
      if tracker.is_dirty() {
        tracker.write_archive().await;
      }
      if let Some(process_gpu) = &process_gpu {
        process_gpu.set_background_demand(false);
      }
    });

    Self { handle, stop_tx }
  }

  pub async fn terminate(self) {
    let _ = self.stop_tx.send(true);
    let _ = self.handle.await;
  }
}

/// Demands per-process GPU usage exactly while the native database can store
/// it. Collecting it costs a full process walk every
/// [`hardviz_core::collector::process_gpu::BACKGROUND_REFRESH_INTERVAL`], so a
/// SQLite archive, which has nowhere to keep it, never pays for it (DP-04).
async fn sync_process_gpu_demand(process_gpu: Option<&ProcessGpuCollector>) {
  let Some(process_gpu) = process_gpu else {
    return;
  };
  let storable = match crate::database::dispatch::process_gpu_stats::available().await {
    Ok(storable) => storable,
    Err(e) => {
      log_warn!(
        "Process GPU storage availability unknown; not collecting",
        "persistence::archive::sync_process_gpu_demand",
        Some(e.to_string())
      );
      false
    }
  };
  process_gpu.set_background_demand(storable);
}

/// Move the archive rows of GPUs recorded under their legacy Linux name
/// (the whole `lspci` line, up to v1.13.1) to the name the same GPU has
/// now, so Insights shows one subject per GPU (#3060).
/// [`hardviz_core::platform::linux::gpu_archive_name`] decides which names
/// move; a failure leaves the rows for the next boot. Returns `false` when
/// a move was deferred, so the next cycle asks again.
#[cfg(target_os = "linux")]
async fn move_legacy_gpu_names(
  pci_devices: &std::path::Path,
  live: &[(String, String)],
) -> bool {
  use crate::database::dispatch::gpu_archive;
  use hardviz_core::log_error;
  use hardviz_core::platform::linux::gpu_archive_name::legacy_name_renames;

  let archived = match gpu_archive::select_gpu_names().await {
    Ok(archived) => archived,
    Err(e) => {
      log_error!(
        "Failed to read the archived GPU names",
        "persistence::archive::move_legacy_gpu_names",
        Some(e.to_string())
      );
      return true;
    }
  };
  let outcome = legacy_name_renames(
    pci_devices,
    &archived,
    live
      .iter()
      .map(|(gpu_id, name)| (gpu_id.as_str(), name.as_str())),
  );
  for rename in outcome.renames {
    match gpu_archive::rename_gpu_name(&rename.from, &rename.to).await {
      Ok(moved) => log_info!(
        &format!("moved {moved} legacy GPU archive row(s) to {:?}", rename.to),
        "persistence::archive::move_legacy_gpu_names",
        None::<&str>
      ),
      Err(e) => log_error!(
        "Failed to move legacy GPU archive rows",
        "persistence::archive::move_legacy_gpu_names",
        Some(e.to_string())
      ),
    }
  }
  !outcome.deferred
}

/// Delete archive rows older than `retention_days`. Errors are logged
/// per-table so a partial failure (e.g. a table missing on an old
/// schema) doesn't suppress cleanup of the remaining tables.
///
/// This is a **one-shot** operation: it deletes everything older than
/// the cutoff at the moment of the call and then returns. App calls it
/// once at startup when `hardware_archive.scheduled_data_deletion` is
/// enabled - that matches the pre-Phase-4 behavior of the previous
/// `batch_delete_old_data` wrapper. The cleanup trigger is still
/// "next process boot", not a recurring schedule.
///
/// Also runs the cooling daily rollup's own retention cleanup at this
/// same `scheduled_data_deletion`-gated startup site. It intentionally
/// does **not** use `retention_days` (that is `hardwareArchive.retentionDays`,
/// user-configurable and defaulting to 30 days): the whole point of the
/// daily rollup is to outlive the one-minute archive rows it is derived
/// from, so it keeps its own fixed, independent retention window - see
/// `crate::cooling_rollup::COOLING_DAILY_SUMMARY_RETENTION_DAYS`.
pub async fn cleanup_old_data(retention_days: u32) {
  use crate::database::dispatch;
  use hardviz_core::log_error;

  delete_old_minutes(retention_days).await;

  if let Err(e) = dispatch::gpu_archive::delete_old_data(retention_days).await {
    log_error!(
      "Failed to delete old GPU hardware archive data",
      "persistence::archive::cleanup_old_data",
      Some(e.to_string())
    );
  }

  if let Err(e) = dispatch::process_stats::delete_old_data(retention_days).await {
    log_error!(
      "Failed to delete old process stats data",
      "persistence::archive::cleanup_old_data",
      Some(e.to_string())
    );
  }

  if let Err(e) = dispatch::process_gpu_stats::delete_old_data(retention_days).await {
    log_error!(
      "Failed to delete old process GPU stats data",
      "persistence::archive::cleanup_old_data",
      Some(e.to_string())
    );
  }

  // After `PROCESS_STATS` above: a path goes with the last record of its name.
  if let Err(e) = dispatch::process_executables::delete_unarchived().await {
    log_error!(
      "Failed to delete unarchived process executables",
      "persistence::archive::cleanup_old_data",
      Some(e.to_string())
    );
  }

  crate::cooling_rollup::cleanup_old_data().await;

  // Last: one explicit checkpoint after this boot's whole daily expiry pass
  // (every family above, plus the cooling rollup's own cleanup) - a no-op on
  // SQLite, and reaches the native database only through the boundary's own
  // live owner (#2135; see `dispatch::checkpoint`'s own documentation for
  // the measured cost/benefit this schedule is built on).
  if let Err(e) = dispatch::checkpoint().await {
    log_error!(
      "Failed to checkpoint the native database after the daily expiry pass",
      "persistence::archive::cleanup_old_data",
      Some(e.to_string())
    );
  }
}

/// Delete the minutes the cooling rollups are folded from, except those of the
/// days on which the hardware changed (see [`crate::change_day`]).
async fn delete_old_minutes(retention_days: u32) {
  use crate::database::dispatch;
  use hardviz_core::log_error;

  let dates = match crate::baseline_period::load_change_dates().await {
    Ok(dates) => dates,
    Err(e) => {
      log_error!(
        "Failed to read the Hardware Changes; keeping the old archive data",
        "persistence::archive::delete_old_minutes",
        Some(e.to_string())
      );
      return;
    }
  };
  let kept = crate::change_day::minutes_to_keep(&dates);
  let deleted = [
    (
      "hardware",
      dispatch::data_archive::delete_old_data(retention_days, &kept).await,
    ),
    (
      "fan",
      dispatch::fan_archive::delete_old_data(retention_days, &kept).await,
    ),
    (
      "ambient",
      dispatch::ambient_archive::delete_old_data(retention_days, &kept).await,
    ),
  ];
  for (name, result) in deleted {
    if let Err(e) = result {
      log_error!(
        format!("Failed to delete old {name} archive data"),
        "persistence::archive::delete_old_minutes",
        Some(e.to_string())
      );
    }
  }
}

// ── Internal: per-snapshot accumulator ────────────────────────────────

/// How long a vanished process is kept around before it's evicted from
/// [`ArchiveTracker::processes`]. Sized to the archive interval so a
/// short-lived process that exits within the active window still
/// appears in the next archive row, then drops on the following tick.
const PROCESS_GRACE_TICKS: u64 = HARDWARE_ARCHIVE_INTERVAL_SECONDS;

/// Cached process info accumulated from EventBus payloads. `name` and
/// `run_time_secs` come from the most recent snapshot; the CPU and
/// memory rings are 60-sample windows used to compute averages on the
/// archive tick. `last_seen_tick` lets the tracker keep a process
/// around for one full archive window after it disappears so a
/// short-lived offender that exits late in the window is still archived.
#[derive(Default)]
struct ProcessAccumulator {
  name: String,
  run_time_secs: u64,
  /// One entry per snapshot since the process appeared, 0 for a snapshot it
  /// was missing from, so its CPU use can be averaged over the whole minute.
  cpu_history: VecDeque<f32>,
  /// One entry per snapshot like `cpu_history`, `None` for a snapshot the
  /// process was missing from.
  memory_kb_history: VecDeque<Option<f32>>,
  /// GPU usage accumulated since the previous write cycle. Empty unless a
  /// background GPU demand is on (#2720).
  gpu_usage: ProcessGpuUsageSpan,
  last_seen_tick: u64,
}

/// What one GPU reported in one second.
#[derive(Clone, Copy, Default)]
struct GpuReadings {
  usage: Option<f32>,
  temperature: Option<i32>,
  dedicated_memory_kb: Option<i32>,
  clocks: GpuClocks,
}

impl GpuReadings {
  fn has_any(&self) -> bool {
    self.usage.is_some()
      || self.temperature.is_some()
      || self.dedicated_memory_kb.is_some()
      || self.clocks.core_mhz.is_some()
      || self.clocks.memory_mhz.is_some()
  }
}

impl From<&GpuMetric> for GpuReadings {
  fn from(gpu: &GpuMetric) -> Self {
    Self {
      usage: gpu.gpu_usage,
      temperature: gpu.gpu_temperature.map(|celsius| celsius as i32),
      dedicated_memory_kb: gpu.gpu_dedicated_memory_usage_kb.map(|kb| kb as i32),
      clocks: gpu.gpu_clocks,
    }
  }
}

#[derive(Default)]
struct ArchiveTracker {
  cpu_history: VecDeque<f32>,
  cpu_temperature_history: VecDeque<Option<f32>>,
  cpu_power_history: VecDeque<Option<f32>>,
  gpu_power_history: VecDeque<Option<f32>>,
  ane_power_history: VecDeque<Option<f32>>,
  package_power_history: VecDeque<Option<f32>>,
  memory_history: VecDeque<f32>,
  /// One rolling window of per-second readings per GPU. A second without a
  /// reading is kept as one, so a GPU that stops reporting, such as a
  /// suspended one, does not have its last readings archived every minute.
  gpu_histories: HashMap<String, VecDeque<GpuReadings>>,
  gpu_name_map: HashMap<String, String>,
  /// One rolling window of per-second fan readings per fan, keyed by the
  /// fan's stable channel-derived name (#2022). `None` marks a second the
  /// fan reported nothing archivable, which is what lets a fan that stops
  /// being reported age out of its own window instead of having its last
  /// reading re-archived every minute.
  fan_rpm_histories: HashMap<String, VecDeque<Option<u32>>>,
  processes: HashMap<u32, ProcessAccumulator>,
  /// Seconds since the previous write cycle in which per-process GPU usage was
  /// collected (#3169). Within them an archived process without a GPU row used
  /// no GPU; a cycle with none leaves its GPU use unknown.
  process_gpu_collected_seconds: f64,
  /// Monotonic counter incremented on every `ingest` call. Used to age
  /// out vanished processes via [`PROCESS_GRACE_TICKS`].
  tick_counter: u64,
  /// Number of CPU cores observed in the most recent snapshot. Used to
  /// normalize sysinfo's per-core CPU values to a 0-100 percentage.
  cores: f32,
  /// Set on every `ingest`; cleared by `write_archive`. Drives the
  /// shutdown-time final flush so we skip the write when nothing has
  /// been ingested since the previous tick (e.g. shutdown lands within
  /// a fraction of a second after a scheduled write).
  dirty: bool,
  /// Ambient sources polled on the archive tick. Empty on installs with
  /// no environmental sensor, which then write no ambient rows at all.
  environmental_sensors: Arc<EnvironmentalSensorRegistry>,
  #[cfg(target_os = "linux")]
  legacy_gpu_names: LegacyGpuNames,
}

/// Moving the archive's legacy Linux GPU names to the live names (#3060).
/// Once per process, on the first write cycle that has live GPUs, unless a
/// GPU is still under its placeholder name; then again on the next cycle.
/// A GPU absent at this boot is handled at a later one.
#[cfg(target_os = "linux")]
struct LegacyGpuNames {
  moved: bool,
  /// `/sys/bus/pci/devices`, or a fixture tree in tests.
  pci_devices: std::path::PathBuf,
  /// `(gpu_id, name)` of the GPUs in the latest snapshot, kept while the
  /// move is due. `gpu_name_map` is not enough: it keeps a GPU after it
  /// leaves the snapshots, so a card that took its PCI address could have
  /// its history moved to the departed card's name.
  live: Vec<(String, String)>,
}

#[cfg(target_os = "linux")]
impl Default for LegacyGpuNames {
  fn default() -> Self {
    Self {
      moved: false,
      pci_devices: hardviz_core::platform::linux::gpu_archive_name::PCI_DEVICES.into(),
      live: Vec::new(),
    }
  }
}

impl ArchiveTracker {
  fn new() -> Self {
    Self::default()
  }

  fn with_environmental_sensors(
    environmental_sensors: Arc<EnvironmentalSensorRegistry>,
  ) -> Self {
    Self {
      environmental_sensors,
      ..Self::new()
    }
  }

  fn is_dirty(&self) -> bool {
    self.dirty
  }

  fn ingest(&mut self, snapshot: impl std::borrow::Borrow<MetricsSnapshot>) {
    let snapshot = snapshot.borrow();
    self.dirty = true;
    self.tick_counter = self.tick_counter.saturating_add(1);
    push_capped(&mut self.cpu_history, snapshot.cpu_usage);
    push_capped_optional(&mut self.cpu_temperature_history, snapshot.cpu_temperature);
    push_capped_optional(&mut self.cpu_power_history, snapshot.power_draw.cpu_watts);
    push_capped_optional(&mut self.gpu_power_history, snapshot.power_draw.gpu_watts);
    push_capped_optional(&mut self.ane_power_history, snapshot.power_draw.ane_watts);
    push_capped_optional(
      &mut self.package_power_history,
      snapshot.power_draw.package_watts,
    );
    push_capped(&mut self.memory_history, snapshot.memory_usage);

    if !snapshot.processors_usage.is_empty() {
      self.cores = snapshot.processors_usage.len() as f32;
    }

    #[cfg(target_os = "linux")]
    if !self.legacy_gpu_names.moved {
      self.legacy_gpu_names.live = snapshot
        .gpus
        .iter()
        .map(|gpu| (gpu.gpu_id.clone(), gpu.gpu_name.clone()))
        .collect();
    }

    for gpu in &snapshot.gpus {
      match self.gpu_name_map.get_mut(&gpu.gpu_id) {
        Some(existing) if *existing == gpu.gpu_name => {}
        Some(existing) => existing.clone_from(&gpu.gpu_name),
        None => {
          self
            .gpu_name_map
            .insert(gpu.gpu_id.clone(), gpu.gpu_name.clone());
        }
      }
    }

    self.ingest_gpus(&snapshot.gpus);
    self.ingest_fan_speeds(&snapshot.motherboard_fan_speeds);
    self.update_process_accumulators(&snapshot.processes);
    self.process_gpu_collected_seconds += snapshot.process_gpu_collected_seconds;
  }

  fn ingest_gpus(&mut self, gpus: &[GpuMetric]) {
    let mut readings: HashMap<&str, GpuReadings> = gpus
      .iter()
      .map(|gpu| (gpu.gpu_id.as_str(), gpu.into()))
      .collect();
    // A GPU missing from the snapshot has no reading this second either.
    for (gpu_id, history) in self.gpu_histories.iter_mut() {
      push_capped(
        history,
        readings.remove(gpu_id.as_str()).unwrap_or_default(),
      );
    }
    for (gpu_id, reading) in readings {
      self
        .gpu_histories
        .insert(gpu_id.to_owned(), VecDeque::from([reading]));
    }
    self
      .gpu_histories
      .retain(|_, history| history.iter().any(GpuReadings::has_any));
  }

  /// Fold one snapshot's live fan readings into the per-fan rolling
  /// windows, preserving the three distinct fan-reading meanings (#2022):
  /// an Inactive Fan Reading (0 RPM) is stored as the real observation it
  /// is, an Invalid Fan Reading contributes nothing, and a missing reading
  /// stays absent. None of them collapse into each other.
  fn ingest_fan_speeds(&mut self, fan_speeds: &[MotherboardFanSpeed]) {
    let mut reported: HashSet<&str> = HashSet::with_capacity(fan_speeds.len());

    for fan in fan_speeds {
      let rpm = archivable_fan_rpm(fan);
      reported.insert(fan.name.as_str());
      if let Some(history) = self.fan_rpm_histories.get_mut(&fan.name) {
        push_capped_optional_u32(history, rpm);
      } else {
        let mut history = VecDeque::new();
        push_capped_optional_u32(&mut history, rpm);
        self.fan_rpm_histories.insert(fan.name.clone(), history);
      }
    }

    // A fan the provider stopped reporting still ages through its own
    // window, so its last reading cannot be re-archived minute after
    // minute once the sensor is gone.
    for (name, history) in self.fan_rpm_histories.iter_mut() {
      if !reported.contains(name.as_str()) {
        push_capped_optional_u32(history, None);
      }
    }

    // Once a window holds nothing but absences the fan has contributed
    // nothing for a full interval; drop it so the map cannot grow without
    // bound across provider or hardware changes.
    self
      .fan_rpm_histories
      .retain(|_, history| history.iter().any(Option::is_some));
  }

  fn update_process_accumulators(&mut self, samples: &[ProcessSample]) {
    let now = self.tick_counter;

    // Age out accumulators that haven't been refreshed within the
    // grace window. Evicting on every snapshot (the previous behavior)
    // dropped processes that exited just before the archive tick - a
    // short-lived offender that burned CPU for most of the minute and
    // then exited would never appear in the archive row. Keeping
    // entries for [`PROCESS_GRACE_TICKS`] solves that without letting
    // the map grow unbounded.
    self
      .processes
      .retain(|_pid, acc| now.saturating_sub(acc.last_seen_tick) <= PROCESS_GRACE_TICKS);

    for sample in samples {
      let entry = self.processes.entry(sample.pid).or_default();
      // Detect PID reuse via name change rather than absence length.
      // Brief gaps (broadcast lag, a transient sysinfo miss) shouldn't
      // throw away rolling history, but a recycled PID running a
      // *different* binary should not inherit the prior process's
      // samples. Comparing against the cached name catches the latter
      // without penalising the former.
      //
      // Trade-off: a recycled PID running the same binary name is
      // indistinguishable from the original here and will continue
      // accumulating into the existing rings. That's a rare and
      // benign case - the values stay representative of a process
      // with that name on that PID slot.
      let pid_reused =
        entry.last_seen_tick != 0 && !entry.name.is_empty() && entry.name != sample.name;
      if pid_reused {
        entry.cpu_history.clear();
        entry.memory_kb_history.clear();
        entry.gpu_usage = ProcessGpuUsageSpan::default();
      }
      if entry.name != sample.name {
        entry.name.clone_from(&sample.name);
      }
      entry.run_time_secs = sample.run_time_secs;
      entry.last_seen_tick = now;
      push_capped(&mut entry.cpu_history, sample.cpu_usage);
      push_capped(&mut entry.memory_kb_history, Some(sample.memory_kb));
      if let Some(gpu_usage) = sample.gpu_usage {
        entry.gpu_usage.merge(gpu_usage);
      }
    }

    for acc in self.processes.values_mut() {
      if acc.last_seen_tick != now {
        push_capped(&mut acc.cpu_history, 0.0);
        push_capped(&mut acc.memory_kb_history, None);
      }
    }
  }

  async fn write_archive(&mut self) {
    use crate::database::dispatch as database;
    use hardviz_core::log_error;

    self.dirty = false;

    // Taken once at the top of the write cycle and threaded into every
    // insert below, so a cycle that straddles a minute boundary cannot
    // scatter its rows across two minutes. Two things break when it does.
    //
    // Measurements folded from the same snapshots land in adjacent
    // buckets, breaking the alignment the synchronized timeline lanes
    // depend on (#2050). And the ambient pairing join (#2045) is defined
    // on exactly that minute, so a hardware row and the ambient row
    // explaining it stop pairing at all - selectively, and in the worst
    // possible places: a slow cycle is a busy one, so the minutes most
    // worth explaining were the likeliest to lose their ambient reading.
    let tick_timestamp = chrono::Utc::now();

    let cpu = StatsCalculator::compute_stats(self.cpu_history.iter().copied());
    let cpu_temperature = StatsCalculator::compute_stats(
      self.cpu_temperature_history.iter().copied().flatten(),
    );
    let memory = StatsCalculator::compute_stats(self.memory_history.iter().copied());
    let cpu_power =
      StatsCalculator::compute_stats(self.cpu_power_history.iter().copied().flatten());
    let gpu_power =
      StatsCalculator::compute_stats(self.gpu_power_history.iter().copied().flatten());
    let ane_power =
      StatsCalculator::compute_stats(self.ane_power_history.iter().copied().flatten());
    let package_power = StatsCalculator::compute_stats(
      self.package_power_history.iter().copied().flatten(),
    );

    let row = HardwareArchiveRow {
      cpu,
      memory,
      cpu_temperature,
      cpu_power,
      gpu_power,
      ane_power,
      package_power,
    };
    if let Err(e) = database::data_archive::insert(row, tick_timestamp).await {
      log_error!(
        "Failed to insert hardware archive data",
        "persistence::archive::write_archive",
        Some(e.to_string())
      );
    }

    #[cfg(target_os = "linux")]
    if !self.legacy_gpu_names.moved && !self.legacy_gpu_names.live.is_empty() {
      self.legacy_gpu_names.moved = move_legacy_gpu_names(
        &self.legacy_gpu_names.pci_devices,
        &self.legacy_gpu_names.live,
      )
      .await;
      if self.legacy_gpu_names.moved {
        self.legacy_gpu_names.live = Vec::new();
      }
    }

    for gpu in self.collect_gpu_data() {
      if let Err(e) = database::gpu_archive::insert(gpu, tick_timestamp).await {
        log_error!(
          "Failed to insert GPU hardware archive data",
          "persistence::archive::write_archive",
          Some(e.to_string())
        );
      }
    }

    // Written on the same tick as the row above so a fan reading and the
    // temperature it belongs with share one minute boundary.
    let fans = self.collect_fan_data();
    if !fans.is_empty()
      && let Err(e) = database::fan_archive::insert(fans, tick_timestamp).await
    {
      log_error!(
        "Failed to insert fan archive data",
        "persistence::archive::write_archive",
        Some(e.to_string())
      );
    }

    let process_rows = self.collect_process_rows();
    self.clear_process_gpu_usage();
    let executables = process_executables(
      &process_rows.stats,
      hardviz_core::platform::process_executable::executable_path,
    );
    write_process_rows(
      process_rows,
      |stats| database::process_stats::insert(stats, tick_timestamp),
      |gpu, collected_seconds| {
        database::process_gpu_stats::insert(gpu, collected_seconds, tick_timestamp)
      },
    )
    .await;
    if let Err(e) = database::process_executables::record(executables).await {
      log_error!(
        "Failed to record process executables",
        "persistence::archive::write_archive",
        Some(e.to_string())
      );
    }

    // Ambient rows are keyed to the tick, not to each sensor's own
    // observation time, so they join the hardware row for this minute.
    let ambient = self.collect_ambient_data(tick_timestamp);
    if !ambient.is_empty()
      && let Err(e) = database::ambient_archive::insert(ambient, tick_timestamp).await
    {
      log_error!(
        "Failed to insert ambient archive data",
        "persistence::archive::write_archive",
        Some(e.to_string())
      );
    }
  }

  /// The ambient rows for the minute ending at `now` - one per source
  /// with a fresh reading, and none for a source that has gone quiet.
  fn collect_ambient_data(&self, now: chrono::DateTime<chrono::Utc>) -> Vec<AmbientData> {
    self
      .environmental_sensors
      .fresh_readings(now)
      .into_iter()
      .map(|reading| AmbientData {
        source: reading.source,
        temperature: reading.temperature_celsius,
        humidity: reading.humidity_percent,
      })
      .collect()
  }

  fn collect_gpu_data(&self) -> Vec<GpuData> {
    // The archive API selects GPU data by display name. Keep one row per
    // name and interval so distinct live ids cannot interleave into one chart
    // when two adapters share the same name. Group the raw histories before
    // calculating aggregates so an adapter with fewer samples does not have
    // the same weight as an adapter with a full history.
    let mut ids_by_name: HashMap<String, Vec<&String>> = HashMap::new();
    for gpu_id in self.gpu_histories.keys() {
      let gpu_name = self
        .gpu_name_map
        .get(gpu_id)
        .cloned()
        .unwrap_or_else(|| gpu_id.clone());
      ids_by_name.entry(gpu_name).or_default().push(gpu_id);
    }

    ids_by_name
      .into_iter()
      .map(|(gpu_name, ids)| {
        let readings = || {
          ids
            .iter()
            .filter_map(|gpu_id| self.gpu_histories.get(*gpu_id))
            .flatten()
        };
        let (usage_avg, usage_max, usage_min) = StatsCalculator::compute_f32_aggregates(
          readings().filter_map(|reading| reading.usage),
        );
        let (temp_avg, temp_max, temp_min) = StatsCalculator::compute_i32_aggregates(
          readings().filter_map(|reading| reading.temperature),
        );
        let (mem_avg_f32, mem_max, mem_min) = StatsCalculator::compute_i32_aggregates(
          readings().filter_map(|reading| reading.dedicated_memory_kb),
        );
        let clock_aggregates = |clock: fn(&GpuClocks) -> Option<u32>| {
          let (avg, max, min) = StatsCalculator::compute_i32_aggregates(
            readings().filter_map(|reading| i32::try_from(clock(&reading.clocks)?).ok()),
          );
          (avg.map(|mhz| mhz.round() as i32), max, min)
        };
        let (core_clock_avg, core_clock_max, core_clock_min) =
          clock_aggregates(|clocks| clocks.core_mhz);
        let (memory_clock_avg, memory_clock_max, memory_clock_min) =
          clock_aggregates(|clocks| clocks.memory_mhz);
        GpuData {
          gpu_id: (ids.len() == 1).then(|| ids[0].clone()),
          gpu_name,
          usage_avg,
          usage_max,
          usage_min,
          temperature_avg: temp_avg,
          temperature_max: temp_max,
          temperature_min: temp_min,
          dedicated_memory_avg: mem_avg_f32.map(|v| v as i32),
          dedicated_memory_max: mem_max,
          dedicated_memory_min: mem_min,
          core_clock_avg,
          core_clock_max,
          core_clock_min,
          memory_clock_avg,
          memory_clock_max,
          memory_clock_min,
        }
      })
      .collect()
  }

  /// One row per fan that contributed at least one archivable reading this
  /// interval. A fan whose window holds only absences produces no row at
  /// all rather than a zero-filled one (DP-02).
  fn collect_fan_data(&self) -> Vec<FanArchiveRow> {
    self
      .fan_rpm_histories
      .iter()
      .filter_map(|(source, history)| {
        let readings: Vec<u32> = history.iter().copied().flatten().collect();
        if readings.is_empty() {
          return None;
        }
        // Sum in u64: a full window of readings cannot overflow, but the
        // accumulator should not depend on that being audited again.
        let sum: u64 = readings.iter().map(|&rpm| rpm as u64).sum();
        Some(FanArchiveRow {
          source: source.clone(),
          rpm: (sum / readings.len() as u64) as u32,
        })
      })
      .collect()
  }

  /// The processes this write cycle archives, and the GPU usage of those
  /// that had GPU readings this minute (#2720).
  fn collect_process_rows(&self) -> ProcessArchiveRows {
    let core_divisor = self.cores.max(1.0);
    // How many snapshots the process CPU rings cover: both have the same cap,
    // and hold fewer right after startup.
    let snapshots = self.cpu_history.len() as f32;
    let candidates: Vec<ProcessCandidate> = self
      .processes
      .iter()
      .filter_map(|(pid, acc)| {
        let memory_kb = || acc.memory_kb_history.iter().copied().flatten();
        if acc.cpu_history.is_empty() || memory_kb().next().is_none() {
          return None;
        }
        // Over the whole minute, not only the snapshots the process was in:
        // otherwise the short-lived processes of a build add up to more CPU
        // than the machine has.
        let cpu_avg = acc.cpu_history.iter().sum::<f32>() / snapshots;
        let memory_kb_sum = memory_kb().sum::<f32>();
        let mem_avg = memory_kb_sum / memory_kb().count() as f32;
        let gpu = acc
          .gpu_usage
          .average_percent()
          .map(|average| ProcessGpuMinute {
            average,
            covered_seconds: acc.gpu_usage.covered_seconds,
          });
        if cpu_avg == 0.0 && mem_avg == 0.0 && gpu.is_none_or(|gpu| gpu.average <= 0.0) {
          return None;
        }
        Some(ProcessCandidate {
          stat: ProcessStatData {
            pid: *pid as i32,
            process_name: acc.name.clone(),
            cpu_usage: cpu_avg / core_divisor,
            memory_usage: mem_avg.round() as i32,
            execution_sec: archived_execution_sec(acc.run_time_secs),
          },
          minute_memory_kb: memory_kb_sum / snapshots,
          gpu,
        })
      })
      .collect();

    let selected = select_top_app_processes(&candidates);
    let gpu = selected
      .iter()
      .filter_map(|candidate| {
        candidate.gpu.map(|gpu| ProcessGpuStatData {
          pid: candidate.stat.pid,
          process_name: candidate.stat.process_name.clone(),
          gpu_usage: gpu.average,
          covered_seconds: gpu.covered_seconds,
        })
      })
      .collect();
    ProcessArchiveRows {
      stats: selected
        .into_iter()
        .map(|candidate| candidate.stat.clone())
        .collect(),
      gpu,
      gpu_collected_seconds: self.process_gpu_collected_seconds,
    }
  }

  /// Starts the next minute's GPU usage from nothing. Usage is a per-minute
  /// figure, unlike the rolling CPU and memory windows.
  fn clear_process_gpu_usage(&mut self) {
    self.process_gpu_collected_seconds = 0.0;
    for acc in self.processes.values_mut() {
      acc.gpu_usage = ProcessGpuUsageSpan::default();
    }
  }
}

/// The executable of each archived process name, one per name: the first in
/// ranking order that `path_of` can still find. A process that exited within the
/// minute has none, and the path an earlier minute recorded stays.
fn process_executables(
  stats: &[ProcessStatData],
  path_of: impl Fn(u32, &str) -> Option<String>,
) -> Vec<ProcessExecutable> {
  let mut executables: Vec<ProcessExecutable> = Vec::new();
  for stat in stats {
    if executables
      .iter()
      .any(|known| known.process_name == stat.process_name)
    {
      continue;
    }
    if let Some(path) = path_of(stat.pid as u32, &stat.process_name) {
      executables.push(ProcessExecutable {
        process_name: stat.process_name.clone(),
        path,
      });
    }
  }
  executables
}

/// Writes one cycle's process rows, then their GPU rows and collection
/// coverage.
///
/// A GPU row is the companion of the `PROCESS_STATS` row written for the
/// same process in the same cycle, so GPU rows are written only after those
/// committed. A failed process insert rolls back, and writing its GPU rows
/// anyway would leave them without a companion. On SQLite the GPU insert is
/// a no-op.
async fn write_process_rows<S, SF, G, GF, E>(
  rows: ProcessArchiveRows,
  insert_stats: S,
  insert_gpu: G,
) where
  S: FnOnce(Vec<ProcessStatData>) -> SF,
  SF: std::future::Future<Output = Result<(), E>>,
  G: FnOnce(Vec<ProcessGpuStatData>, f64) -> GF,
  GF: std::future::Future<Output = Result<(), E>>,
  E: std::fmt::Display,
{
  use hardviz_core::log_error;

  // Coverage is a fact about the minute, not about its archived processes,
  // so a minute in which no process passed the archive filter still records
  // it. Its GPU rows are a subset of the selected processes, so it has none.
  if !rows.stats.is_empty()
    && let Err(e) = insert_stats(rows.stats).await
  {
    log_error!(
      "Failed to insert process stats data",
      "persistence::archive::write_archive",
      Some(e.to_string())
    );
    return;
  }
  if (!rows.gpu.is_empty() || rows.gpu_collected_seconds > 0.0)
    && let Err(e) = insert_gpu(rows.gpu, rows.gpu_collected_seconds).await
  {
    log_error!(
      "Failed to insert process GPU stats data",
      "persistence::archive::write_archive",
      Some(e.to_string())
    );
  }
}

/// One write cycle's process rows: [`ProcessStatData`] for every selected
/// process, and [`ProcessGpuStatData`] for those with GPU readings.
#[derive(Debug, Default, PartialEq)]
struct ProcessArchiveRows {
  stats: Vec<ProcessStatData>,
  gpu: Vec<ProcessGpuStatData>,
  /// How long per-process GPU usage was collected this cycle (#3169).
  gpu_collected_seconds: f64,
}

/// A process's GPU usage over one archive minute: the time-weighted average
/// of the readings and how many seconds they covered.
#[derive(Debug, Clone, Copy, PartialEq)]
struct ProcessGpuMinute {
  average: f64,
  covered_seconds: f64,
}

#[derive(Debug, Clone, PartialEq)]
struct ProcessCandidate {
  stat: ProcessStatData,
  /// Memory averaged over the whole minute, for ranking only. The stored
  /// average covers the time the process ran, and would count processes that
  /// ran one after another as if they had run together.
  minute_memory_kb: f32,
  /// `None` when no GPU reading covered the process this minute; never a
  /// stand-in for 0.
  gpu: Option<ProcessGpuMinute>,
}

/// The RPM one live fan reading contributes to the archive, or `None` when
/// it contributes nothing (#2022).
///
/// [`FanSpeedStatus::Invalid`] is excluded because the reported value is
/// outside the accepted reading shape - archiving it would persist a number
/// the live display already refuses to show. A `None` `rpm` is simply
/// absent. Everything else, including an Inactive Fan Reading of 0 RPM, is
/// a real observation and archived as such.
fn archivable_fan_rpm(fan: &MotherboardFanSpeed) -> Option<u32> {
  match fan.status {
    FanSpeedStatus::Invalid => None,
    FanSpeedStatus::Active | FanSpeedStatus::Inactive => fan.rpm,
  }
}

/// The running time to archive, or 0 (unknown) when it is clearly wrong. The
/// column takes no empty value, and a wrong time must not hide the process.
fn archived_execution_sec(run_time_secs: u64) -> i32 {
  if run_time_secs <= MAX_PLAUSIBLE_RUN_TIME_SECS {
    run_time_secs as i32
  } else {
    0
  }
}

/// The processes to archive: for each metric, the largest processes of the
/// apps that used the most of it (#3312). Processes of one name are one app, as
/// in a Workload Period.
fn select_top_app_processes(candidates: &[ProcessCandidate]) -> Vec<&ProcessCandidate> {
  let mut apps: HashMap<&str, Vec<&ProcessCandidate>> = HashMap::new();
  for candidate in candidates {
    apps
      .entry(&candidate.stat.process_name)
      .or_default()
      .push(candidate);
  }

  let mut selected = Vec::new();
  let mut seen = HashSet::new();
  for metric in ProcessRankingMetric::ALL {
    let mut ranked: Vec<(f64, &Vec<&ProcessCandidate>)> = apps
      .values()
      .map(|processes| {
        let total = processes.iter().map(|process| metric.usage(process)).sum();
        (total, processes)
      })
      .filter(|(total, _)| *total > 0.0)
      .collect();
    ranked.sort_by(|a, b| b.0.total_cmp(&a.0));
    for (total, processes) in ranked.into_iter().take(PROCESS_RECORD_LIMIT) {
      for process in largest_processes(processes, metric, total) {
        if seen.insert(process.stat.pid) {
          selected.push(process);
        }
      }
    }
  }
  selected
}

/// The largest processes of one app, until they hold [`APP_USAGE_COVERAGE`] of
/// its `total` or reach the metric's limit.
fn largest_processes<'a>(
  processes: &[&'a ProcessCandidate],
  metric: ProcessRankingMetric,
  total: f64,
) -> Vec<&'a ProcessCandidate> {
  let mut sorted = processes.to_vec();
  sorted.sort_by(|a, b| metric.usage(b).total_cmp(&metric.usage(a)));
  let mut covered = 0.0;
  sorted
    .into_iter()
    .take(metric.process_limit())
    .take_while(|process| {
      let needed = covered < total * APP_USAGE_COVERAGE;
      covered += metric.usage(process);
      needed
    })
    .collect()
}

fn push_capped<T>(buf: &mut VecDeque<T>, value: T) {
  if buf.len() >= PROCESS_HISTORY_BUFFER {
    buf.pop_front();
  }
  buf.push_back(value);
}

fn push_capped_optional(buf: &mut VecDeque<Option<f32>>, value: Option<f32>) {
  if buf.len() >= PROCESS_HISTORY_BUFFER {
    buf.pop_front();
  }
  buf.push_back(value);
}

fn push_capped_optional_u32(buf: &mut VecDeque<Option<u32>>, value: Option<u32>) {
  if buf.len() >= PROCESS_HISTORY_BUFFER {
    buf.pop_front();
  }
  buf.push_back(value);
}

// ── Stats helpers ─────────────────────────────────────────────────────

struct StatsCalculator;

impl StatsCalculator {
  fn compute_stats(values: impl IntoIterator<Item = f32>) -> HardwareData {
    let values: Vec<f32> = values.into_iter().collect();
    if values.is_empty() {
      return HardwareData {
        avg: None,
        max: None,
        min: None,
      };
    }
    let avg = Some(values.iter().sum::<f32>() / values.len() as f32);
    let max = values.iter().copied().max_by(f32::total_cmp);
    let min = values.iter().copied().min_by(f32::total_cmp);
    HardwareData { avg, max, min }
  }

  fn compute_f32_aggregates(
    values: impl IntoIterator<Item = f32>,
  ) -> (Option<f32>, Option<f32>, Option<f32>) {
    let values: Vec<f32> = values.into_iter().collect();
    if values.is_empty() {
      return (None, None, None);
    }
    let avg = Some(values.iter().sum::<f32>() / values.len() as f32);
    let max = values.iter().copied().max_by(f32::total_cmp);
    let min = values.iter().copied().min_by(f32::total_cmp);
    (avg, max, min)
  }

  fn compute_i32_aggregates(
    values: impl IntoIterator<Item = i32>,
  ) -> (Option<f32>, Option<i32>, Option<i32>) {
    let values: Vec<i32> = values.into_iter().collect();
    if values.is_empty() {
      return (None, None, None);
    }
    // Sum in i64: dedicated GPU memory is reported in KB, so 60 samples
    // from a high-VRAM card (e.g. 80 GB is about 84,000,000 KB) easily exceed
    // i32::MAX. An i32 accumulator panics in debug and silently wraps
    // in release.
    let sum: i64 = values.iter().map(|&v| v as i64).sum();
    let avg = Some(sum as f32 / values.len() as f32);
    let max = values.iter().copied().max();
    let min = values.iter().copied().min();
    (avg, max, min)
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use hardviz_core::models::{GpuClockLimits, GpuPower};

  pub(super) fn make_snapshot(
    cpu: f32,
    memory: f32,
    processors: usize,
  ) -> MetricsSnapshot {
    MetricsSnapshot {
      cpu_usage: cpu,
      memory_usage: memory,
      processors_usage: vec![0.0; processors],
      gpus: vec![],
      processes: vec![],
      process_gpu_collected_seconds: 0.0,
      cpu_temperature: None,
      cpu_package_thermal_status: None,
      sensor_temperatures: vec![],
      motherboard_temperatures: vec![],
      motherboard_fan_speeds: vec![],
      power_draw: Default::default(),
      cpu_power_support: Default::default(),
      cpu_fastest_core_clock_mhz: None,
      motherboard_fan_support: Default::default(),
      super_io_identification: None,
      external_component_guidance_candidates: vec![],
      optional_sensor_providers: Default::default(),
    }
  }

  fn make_process_stat(pid: i32, cpu: f32, mem: i32, exec: i32) -> ProcessStatData {
    ProcessStatData {
      pid,
      process_name: format!("p{pid}"),
      cpu_usage: cpu,
      memory_usage: mem,
      execution_sec: exec,
    }
  }

  fn gpu_span(average: f64, covered_seconds: f64) -> ProcessGpuUsageSpan {
    ProcessGpuUsageSpan {
      usage_percent_seconds: average * covered_seconds,
      covered_seconds,
    }
  }

  fn process_sample(
    pid: u32,
    cpu: f32,
    gpu: Option<ProcessGpuUsageSpan>,
  ) -> ProcessSample {
    ProcessSample {
      pid,
      name: format!("p{pid}"),
      cpu_usage: cpu,
      memory_kb: 1024.0,
      run_time_secs: 60,
      gpu_usage: gpu,
    }
  }

  fn snapshot_with(processes: Vec<ProcessSample>) -> MetricsSnapshot {
    MetricsSnapshot {
      processes,
      ..make_snapshot(0.0, 0.0, 1)
    }
  }

  // ── process GPU usage (#2720) ──

  fn one_process_with_gpu() -> ProcessArchiveRows {
    ProcessArchiveRows {
      stats: vec![make_process_stat(1, 1.0, 1, 60)],
      gpu: vec![ProcessGpuStatData {
        pid: 1,
        process_name: "p1".into(),
        gpu_usage: 50.0,
        covered_seconds: 60.0,
      }],
      gpu_collected_seconds: 60.0,
    }
  }

  #[tokio::test]
  async fn gpu_rows_are_not_written_when_their_process_rows_fail() {
    let gpu_written = std::cell::Cell::new(false);
    write_process_rows(
      one_process_with_gpu(),
      |_| async { Err("process insert rolled back") },
      |_, _| async {
        gpu_written.set(true);
        Ok(())
      },
    )
    .await;
    assert!(!gpu_written.get(), "a GPU row would have no companion");

    write_process_rows(
      one_process_with_gpu(),
      |_| async { Ok::<(), &str>(()) },
      |_, _| async {
        gpu_written.set(true);
        Ok(())
      },
    )
    .await;
    assert!(gpu_written.get());
  }

  #[tokio::test]
  async fn coverage_is_written_for_a_minute_whose_processes_had_no_gpu_reading() {
    let written = std::cell::RefCell::new(None);
    write_process_rows(
      ProcessArchiveRows {
        stats: vec![make_process_stat(1, 1.0, 1, 60)],
        gpu: Vec::new(),
        gpu_collected_seconds: 60.0,
      },
      |_| async { Ok::<(), &str>(()) },
      |rows, collected_seconds| {
        *written.borrow_mut() = Some((rows.len(), collected_seconds));
        async { Ok(()) }
      },
    )
    .await;
    assert_eq!(
      *written.borrow(),
      Some((0, 60.0)),
      "the archived process used no GPU in a covered minute"
    );

    *written.borrow_mut() = None;
    write_process_rows(
      ProcessArchiveRows {
        stats: vec![make_process_stat(1, 1.0, 1, 60)],
        gpu: Vec::new(),
        gpu_collected_seconds: 0.0,
      },
      |_| async { Ok::<(), &str>(()) },
      |rows, collected_seconds| {
        *written.borrow_mut() = Some((rows.len(), collected_seconds));
        async { Ok(()) }
      },
    )
    .await;
    assert_eq!(
      *written.borrow(),
      None,
      "nothing says the minute was covered"
    );

    let stats_written = std::cell::Cell::new(false);
    write_process_rows(
      ProcessArchiveRows {
        stats: Vec::new(),
        gpu: Vec::new(),
        gpu_collected_seconds: 60.0,
      },
      |_| {
        stats_written.set(true);
        async { Ok::<(), &str>(()) }
      },
      |rows, collected_seconds| {
        *written.borrow_mut() = Some((rows.len(), collected_seconds));
        async { Ok(()) }
      },
    )
    .await;
    assert!(!stats_written.get(), "no process passed the archive filter");
    assert_eq!(
      *written.borrow(),
      Some((0, 60.0)),
      "the minute is covered even with no archived process"
    );
  }

  #[test]
  fn collected_seconds_add_up_over_a_minute_and_start_again_after_it() {
    let mut t = ArchiveTracker::new();
    for collected_seconds in [10.0, 0.0, 10.0] {
      t.ingest(MetricsSnapshot {
        process_gpu_collected_seconds: collected_seconds,
        ..snapshot_with(vec![process_sample(7, 1.0, None)])
      });
    }
    assert_eq!(t.collect_process_rows().gpu_collected_seconds, 20.0);

    t.clear_process_gpu_usage();
    assert_eq!(t.collect_process_rows().gpu_collected_seconds, 0.0);
  }

  #[test]
  fn a_gpu_heavy_process_with_little_cpu_is_archived_with_its_gpu_row() {
    let mut t = ArchiveTracker::new();
    // Fifteen busier processes fill the CPU and memory rankings; only the GPU
    // ranking can select the renderer.
    let mut processes: Vec<_> = (1..=15)
      .map(|pid| ProcessSample {
        memory_kb: 10_000.0 * pid as f32,
        ..process_sample(pid, 50.0 + pid as f32, Some(gpu_span(0.0, 30.0)))
      })
      .collect();
    processes.push(process_sample(99, 0.1, Some(gpu_span(80.0, 30.0))));
    t.ingest(snapshot_with(processes));

    let rows = t.collect_process_rows();

    assert!(rows.stats.iter().any(|stat| stat.pid == 99));
    let renderer = rows.gpu.iter().find(|row| row.pid == 99).unwrap();
    assert_eq!(renderer.gpu_usage, 80.0);
    assert_eq!(renderer.covered_seconds, 30.0);
    assert!(
      rows.gpu.iter().any(|row| row.gpu_usage == 0.0),
      "a 0 reading of an archived process is kept as 0"
    );
  }

  #[test]
  fn without_gpu_readings_only_cpu_and_memory_select_and_no_gpu_rows_exist() {
    // CPU selects 26-30 and memory 1-5. The oldest processes, 11-15, lead
    // neither, and running time selects nobody.
    let samples: Vec<_> = (1..=30)
      .map(|pid| ProcessSample {
        memory_kb: (31 - pid) as f32 * 1024.0,
        run_time_secs: if (11..=15).contains(&pid) { 6000 } else { 60 },
        ..process_sample(pid, pid as f32, None)
      })
      .collect();
    let mut t = ArchiveTracker::new();
    t.ingest(snapshot_with(samples));

    let rows = t.collect_process_rows();

    assert!(rows.gpu.is_empty());
    let mut pids: Vec<_> = rows.stats.iter().map(|stat| stat.pid).collect();
    pids.sort_unstable();
    let expected: Vec<i32> = (1..=5).chain(26..=30).collect();
    assert_eq!(
      pids, expected,
      "the GPU ranking adds nobody without readings"
    );
  }

  #[test]
  fn gpu_usage_is_a_per_minute_figure_and_resets_on_pid_reuse() {
    let mut t = ArchiveTracker::new();
    t.ingest(snapshot_with(vec![process_sample(
      7,
      1.0,
      Some(gpu_span(60.0, 10.0)),
    )]));
    t.ingest(snapshot_with(vec![process_sample(
      7,
      1.0,
      Some(gpu_span(30.0, 20.0)),
    )]));
    assert_eq!(
      t.collect_process_rows().gpu[0].gpu_usage,
      40.0,
      "time-weighted"
    );

    t.clear_process_gpu_usage();
    assert!(
      t.collect_process_rows().gpu.is_empty(),
      "the next minute starts empty"
    );

    t.ingest(snapshot_with(vec![process_sample(
      7,
      1.0,
      Some(gpu_span(90.0, 10.0)),
    )]));
    t.ingest(snapshot_with(vec![ProcessSample {
      name: "recycled".into(),
      ..process_sample(7, 1.0, None)
    }]));
    assert!(
      t.collect_process_rows().gpu.is_empty(),
      "a recycled PID does not inherit GPU usage"
    );
  }

  // ── StatsCalculator ──

  #[test]
  fn compute_stats_empty_slice_returns_all_none() {
    let result = StatsCalculator::compute_stats(std::iter::empty::<f32>());
    assert!(result.avg.is_none());
    assert!(result.max.is_none());
    assert!(result.min.is_none());
  }

  #[test]
  fn compute_stats_typical() {
    let result = StatsCalculator::compute_stats([10.0_f32, 20.0, 30.0]);
    assert_eq!(result.avg, Some(20.0));
    assert_eq!(result.max, Some(30.0));
    assert_eq!(result.min, Some(10.0));
  }

  #[test]
  fn compute_f32_aggregates_typical() {
    assert_eq!(
      StatsCalculator::compute_f32_aggregates([1.0_f32, 2.0, 3.0, 4.0, 5.0]),
      (Some(3.0), Some(5.0), Some(1.0))
    );
  }

  #[test]
  fn compute_i32_aggregates_typical() {
    assert_eq!(
      StatsCalculator::compute_i32_aggregates([10, 20, 30]),
      (Some(20.0), Some(30), Some(10))
    );
  }

  // ── fan speed archiving (#2022) ──

  fn fan(name: &str, rpm: Option<u32>, status: FanSpeedStatus) -> MotherboardFanSpeed {
    MotherboardFanSpeed {
      name: name.to_string(),
      rpm,
      status,
      source: "NCT6799D / Super I/O".to_string(),
    }
  }

  fn fan_rows(tracker: &ArchiveTracker) -> Vec<FanArchiveRow> {
    let mut rows = tracker.collect_fan_data();
    rows.sort_by(|a, b| a.source.cmp(&b.source));
    rows
  }

  #[test]
  fn an_active_fan_reading_is_archived_per_fan() {
    let mut tracker = ArchiveTracker::new();
    let mut snapshot = make_snapshot(10.0, 50.0, 4);
    snapshot.motherboard_fan_speeds = vec![
      fan("Fan 1", Some(900), FanSpeedStatus::Active),
      fan("Fan 2", Some(1500), FanSpeedStatus::Active),
    ];
    tracker.ingest(snapshot);

    assert_eq!(
      fan_rows(&tracker),
      vec![
        FanArchiveRow {
          source: "Fan 1".to_string(),
          rpm: 900,
        },
        FanArchiveRow {
          source: "Fan 2".to_string(),
          rpm: 1500,
        },
      ]
    );
  }

  #[test]
  fn an_inactive_fan_reading_is_archived_as_a_real_zero() {
    // 0 RPM is an Inactive Fan Reading - a real observation that the fan is
    // not reporting rotation, not a missing one. Dropping it would make a
    // stopped fan indistinguishable from an unreadable one.
    let mut tracker = ArchiveTracker::new();
    let mut snapshot = make_snapshot(10.0, 50.0, 4);
    snapshot.motherboard_fan_speeds =
      vec![fan("Fan 3", Some(0), FanSpeedStatus::Inactive)];
    tracker.ingest(snapshot);

    assert_eq!(
      fan_rows(&tracker),
      vec![FanArchiveRow {
        source: "Fan 3".to_string(),
        rpm: 0,
      }]
    );
  }

  #[test]
  fn an_invalid_fan_reading_is_excluded_rather_than_archived() {
    let mut tracker = ArchiveTracker::new();
    let mut snapshot = make_snapshot(10.0, 50.0, 4);
    snapshot.motherboard_fan_speeds =
      vec![fan("Fan 4", Some(65535), FanSpeedStatus::Invalid)];
    tracker.ingest(snapshot);

    assert_eq!(fan_rows(&tracker), Vec::new());
  }

  #[test]
  fn an_absent_fan_reading_writes_no_row() {
    let mut tracker = ArchiveTracker::new();
    let mut snapshot = make_snapshot(10.0, 50.0, 4);
    snapshot.motherboard_fan_speeds = vec![fan("Fan 5", None, FanSpeedStatus::Active)];
    tracker.ingest(snapshot);

    assert_eq!(fan_rows(&tracker), Vec::new());
  }

  #[test]
  fn a_fan_row_averages_the_minutes_archivable_readings() {
    // The excluded Invalid sample must not drag the average toward zero:
    // it contributes nothing at all, exactly like an absent reading.
    let mut tracker = ArchiveTracker::new();
    for (rpm, status) in [
      (Some(1000), FanSpeedStatus::Active),
      (Some(0), FanSpeedStatus::Inactive),
      (Some(65535), FanSpeedStatus::Invalid),
    ] {
      let mut snapshot = make_snapshot(10.0, 50.0, 4);
      snapshot.motherboard_fan_speeds = vec![fan("Fan 1", rpm, status)];
      tracker.ingest(snapshot);
    }

    assert_eq!(
      fan_rows(&tracker),
      vec![FanArchiveRow {
        source: "Fan 1".to_string(),
        rpm: 500,
      }]
    );
  }

  #[test]
  fn a_machine_with_no_fan_readings_archives_no_fan_rows() {
    let mut tracker = ArchiveTracker::new();
    tracker.ingest(make_snapshot(10.0, 50.0, 4));

    assert_eq!(fan_rows(&tracker), Vec::new());
  }

  #[test]
  fn a_fan_that_stops_reporting_expires_from_the_rolling_window() {
    let mut tracker = ArchiveTracker::new();
    let mut snapshot = make_snapshot(10.0, 50.0, 4);
    snapshot.motherboard_fan_speeds =
      vec![fan("Fan 1", Some(900), FanSpeedStatus::Active)];
    tracker.ingest(snapshot);

    for _ in 0..PROCESS_HISTORY_BUFFER {
      tracker.ingest(make_snapshot(10.0, 50.0, 4));
    }

    assert_eq!(
      fan_rows(&tracker),
      Vec::new(),
      "a fan absent for a whole window must stop producing rows, not repeat its last reading"
    );
  }

  // ── push_capped ──

  #[test]
  fn push_capped_evicts_oldest_at_buffer_limit() {
    let mut buf: VecDeque<f32> = (0..PROCESS_HISTORY_BUFFER).map(|i| i as f32).collect();
    push_capped(&mut buf, 999.0);
    assert_eq!(buf.len(), PROCESS_HISTORY_BUFFER);
    assert_eq!(*buf.front().unwrap(), 1.0);
    assert_eq!(*buf.back().unwrap(), 999.0);
  }

  // ── ArchiveTracker::ingest ──

  #[test]
  fn ingest_appends_cpu_and_memory() {
    let mut t = ArchiveTracker::new();
    t.ingest(make_snapshot(10.0, 50.0, 4));
    t.ingest(make_snapshot(20.0, 60.0, 4));
    assert_eq!(
      t.cpu_history.iter().copied().collect::<Vec<_>>(),
      vec![10.0, 20.0]
    );
    assert_eq!(
      t.memory_history.iter().copied().collect::<Vec<_>>(),
      vec![50.0, 60.0]
    );
    assert_eq!(t.cores, 4.0);
  }

  #[test]
  fn ingest_preserves_missing_cpu_temperature_samples() {
    let mut t = ArchiveTracker::new();
    let mut available = make_snapshot(10.0, 50.0, 4);
    available.cpu_temperature = Some(52.0);

    t.ingest(available);
    t.ingest(make_snapshot(20.0, 60.0, 4));

    assert_eq!(
      t.cpu_temperature_history
        .iter()
        .copied()
        .collect::<Vec<_>>(),
      vec![Some(52.0), None]
    );
    let stats =
      StatsCalculator::compute_stats(t.cpu_temperature_history.iter().copied().flatten());
    assert_eq!(stats.avg, Some(52.0));
    assert_eq!(stats.max, Some(52.0));
    assert_eq!(stats.min, Some(52.0));
  }

  #[test]
  fn ingest_expires_unavailable_cpu_temperature_from_rolling_window() {
    let mut t = ArchiveTracker::new();
    let mut available = make_snapshot(10.0, 50.0, 4);
    available.cpu_temperature = Some(52.0);
    t.ingest(available);

    for _ in 0..PROCESS_HISTORY_BUFFER {
      t.ingest(make_snapshot(10.0, 50.0, 4));
    }

    assert_eq!(t.cpu_temperature_history.len(), PROCESS_HISTORY_BUFFER);
    assert!(t.cpu_temperature_history.iter().all(Option::is_none));
  }

  #[test]
  fn ingest_preserves_missing_power_samples_as_none() {
    let mut tracker = ArchiveTracker::new();
    let mut available = make_snapshot(10.0, 50.0, 4);
    available.power_draw.cpu_watts = Some(8.0);
    available.power_draw.gpu_watts = Some(4.0);
    available.power_draw.ane_watts = Some(1.0);
    available.power_draw.package_watts = Some(13.0);

    tracker.ingest(available);
    tracker.ingest(make_snapshot(20.0, 60.0, 4));

    assert_eq!(tracker.cpu_power_history, [Some(8.0), None]);
    assert_eq!(tracker.gpu_power_history, [Some(4.0), None]);
    assert_eq!(tracker.ane_power_history, [Some(1.0), None]);
    assert_eq!(tracker.package_power_history, [Some(13.0), None]);
  }

  #[test]
  fn ingest_expires_stale_power_from_rolling_window() {
    let mut tracker = ArchiveTracker::new();
    let mut available = make_snapshot(10.0, 50.0, 4);
    available.power_draw.package_watts = Some(13.0);
    tracker.ingest(available);

    for _ in 0..PROCESS_HISTORY_BUFFER {
      tracker.ingest(make_snapshot(10.0, 50.0, 4));
    }

    assert_eq!(tracker.package_power_history.len(), PROCESS_HISTORY_BUFFER);
    assert!(tracker.package_power_history.iter().all(Option::is_none));
  }

  #[test]
  fn package_power_stats_use_per_tick_package_values() {
    let mut tracker = ArchiveTracker::new();
    for watts in [10.0, 30.0, 20.0] {
      let mut snapshot = make_snapshot(10.0, 50.0, 4);
      snapshot.power_draw.package_watts = Some(watts);
      tracker.ingest(snapshot);
    }

    let stats = StatsCalculator::compute_stats(
      tracker.package_power_history.iter().copied().flatten(),
    );
    assert_eq!(
      stats,
      HardwareData {
        avg: Some(20.0),
        max: Some(30.0),
        min: Some(10.0),
      }
    );
  }

  #[test]
  fn fresh_tracker_is_not_dirty() {
    let t = ArchiveTracker::new();
    assert!(
      !t.is_dirty(),
      "an unused tracker must not trigger a shutdown flush"
    );
  }

  #[test]
  fn ingest_marks_tracker_dirty() {
    let mut t = ArchiveTracker::new();
    t.ingest(make_snapshot(10.0, 50.0, 1));
    assert!(
      t.is_dirty(),
      "ingest must set the dirty flag so shutdown writes a final summary"
    );
  }

  #[test]
  fn ingest_caps_buffers_at_history_limit() {
    let mut t = ArchiveTracker::new();
    for i in 0..PROCESS_HISTORY_BUFFER + 5 {
      t.ingest(make_snapshot(i as f32, 0.0, 1));
    }
    assert_eq!(t.cpu_history.len(), PROCESS_HISTORY_BUFFER);
    assert_eq!(*t.cpu_history.front().unwrap(), 5.0);
  }

  #[test]
  fn ingest_records_gpu_name_and_metrics() {
    let mut t = ArchiveTracker::new();
    t.ingest(MetricsSnapshot {
      cpu_usage: 0.0,
      memory_usage: 0.0,
      processors_usage: vec![0.0],
      gpus: vec![GpuMetric {
        gpu_id: "gpu:0".into(),
        gpu_name: "RTX".into(),
        gpu_usage: Some(50.0),
        gpu_temperature: Some(70.0),
        gpu_source: "Test".into(),
        gpu_dedicated_memory_usage_kb: Some(2048.0),
        gpu_cooler_level: None,
        gpu_clocks: GpuClocks::default(),
        gpu_clock_limits: GpuClockLimits::default(),
        gpu_power: GpuPower::default(),
      }],
      processes: vec![],
      process_gpu_collected_seconds: 0.0,
      cpu_temperature: None,
      cpu_package_thermal_status: None,
      sensor_temperatures: vec![],
      motherboard_temperatures: vec![],
      motherboard_fan_speeds: vec![],
      power_draw: Default::default(),
      cpu_power_support: Default::default(),
      cpu_fastest_core_clock_mhz: None,
      motherboard_fan_support: Default::default(),
      super_io_identification: None,
      external_component_guidance_candidates: vec![],
      optional_sensor_providers: Default::default(),
    });
    assert_eq!(t.gpu_name_map.get("gpu:0").unwrap(), "RTX");
    let readings = &t.gpu_histories["gpu:0"];
    assert_eq!(readings.len(), 1);
    assert_eq!(readings[0].usage, Some(50.0));
    assert_eq!(readings[0].temperature, Some(70));
    assert_eq!(readings[0].dedicated_memory_kb, Some(2048));
  }

  fn snap_with_pid(pid: u32, name: &str) -> MetricsSnapshot {
    MetricsSnapshot {
      cpu_usage: 0.0,
      memory_usage: 0.0,
      processors_usage: vec![0.0],
      gpus: vec![],
      process_gpu_collected_seconds: 0.0,
      processes: vec![ProcessSample {
        pid,
        name: name.into(),
        cpu_usage: 10.0,
        memory_kb: 1024.0,
        run_time_secs: 60,
        gpu_usage: None,
      }],
      cpu_temperature: None,
      cpu_package_thermal_status: None,
      sensor_temperatures: vec![],
      motherboard_temperatures: vec![],
      motherboard_fan_speeds: vec![],
      power_draw: Default::default(),
      cpu_power_support: Default::default(),
      cpu_fastest_core_clock_mhz: None,
      motherboard_fan_support: Default::default(),
      super_io_identification: None,
      external_component_guidance_candidates: vec![],
      optional_sensor_providers: Default::default(),
    }
  }

  #[test]
  fn ingest_keeps_recently_vanished_processes_within_grace_window() {
    let mut t = ArchiveTracker::new();
    t.ingest(snap_with_pid(100, "short_lived"));
    // Drive a few snapshots without PID 100 (well under the grace window).
    for _ in 0..5 {
      t.ingest(snap_with_pid(200, "alive"));
    }
    assert!(
      t.processes.contains_key(&100),
      "PID 100 must persist long enough to be archived in the next tick"
    );
    assert!(t.processes.contains_key(&200));
  }

  #[test]
  fn ingest_evicts_processes_absent_past_grace_window() {
    let mut t = ArchiveTracker::new();
    t.ingest(snap_with_pid(100, "short_lived"));
    // Push past the grace window with snapshots that don't include PID 100.
    for _ in 0..PROCESS_GRACE_TICKS + 1 {
      t.ingest(snap_with_pid(200, "alive"));
    }
    assert!(!t.processes.contains_key(&100));
    assert!(t.processes.contains_key(&200));
  }

  #[test]
  fn ingest_resets_rings_on_pid_reuse_with_different_name() {
    let mut t = ArchiveTracker::new();
    t.ingest(snap_with_pid(42, "victim"));
    // Drive several ticks without PID 42 - it stays in the map (still
    // within grace) but we don't push to its rings.
    for _ in 0..3 {
      t.ingest(snap_with_pid(99, "filler"));
    }
    // PID 42 reappears running a different binary. PID reuse is
    // detected via the name change, so the prior rings must not blend
    // into the new process's samples.
    t.ingest(snap_with_pid(42, "fresh"));
    let acc = t.processes.get(&42).unwrap();
    assert_eq!(acc.cpu_history.len(), 1);
    assert_eq!(acc.memory_kb_history.len(), 1);
    assert_eq!(acc.name, "fresh");
  }

  #[test]
  fn ingest_preserves_rings_on_brief_snapshot_gap() {
    let mut t = ArchiveTracker::new();
    // Build up a few samples for PID 42.
    for _ in 0..4 {
      t.ingest(snap_with_pid(42, "victim"));
    }
    let len_before = t.processes.get(&42).unwrap().cpu_history.len();
    assert_eq!(len_before, 4);

    // Skip 3 ticks (transient sysinfo miss / broadcast lag, well under
    // the grace window). PID 42 reappears with the same name.
    for _ in 0..3 {
      t.ingest(snap_with_pid(99, "filler"));
    }
    t.ingest(snap_with_pid(42, "victim"));

    let acc = t.processes.get(&42).unwrap();
    // The brief gap must not wipe the rolling history. The three missed
    // snapshots count as no CPU use, and as no memory reading.
    assert_eq!(acc.cpu_history.len(), len_before + 4);
    assert_eq!(acc.memory_kb_history.len(), len_before + 4);
    assert_eq!(
      acc.memory_kb_history.iter().flatten().count(),
      len_before + 1
    );
  }

  // ── collect_process_rows / select_top_app_processes ──

  #[test]
  fn process_executables_keep_one_findable_path_per_name() {
    let named = |pid, name: &str| ProcessStatData {
      process_name: name.into(),
      ..make_process_stat(pid, 1.0, 1, 1)
    };
    let stats = [
      named(1, "exited"),
      named(2, "app"),
      named(3, "app"),
      named(4, "app"),
    ];

    let executables =
      process_executables(&stats, |pid, _| (pid > 2).then(|| format!("/bin/{pid}")));

    assert_eq!(
      executables,
      [ProcessExecutable {
        process_name: "app".into(),
        path: "/bin/3".into(),
      }]
    );
  }

  fn app_sample(pid: u32, name: &str, cpu: f32, memory_kb: f32) -> ProcessSample {
    ProcessSample {
      name: name.into(),
      memory_kb,
      ..process_sample(pid, cpu, None)
    }
  }

  /// Archives one minute whose snapshots all hold `processes`.
  fn steady_minute(processes: Vec<ProcessSample>) -> ProcessArchiveRows {
    let mut t = ArchiveTracker::new();
    let snapshot = snapshot_with(processes);
    for _ in 0..PROCESS_HISTORY_BUFFER {
      t.ingest(&snapshot);
    }
    t.collect_process_rows()
  }

  fn cpu_sum(rows: &ProcessArchiveRows, name: &str) -> f32 {
    rows
      .stats
      .iter()
      .filter(|stat| stat.process_name == name)
      .map(|stat| stat.cpu_usage)
      .sum()
  }

  #[test]
  fn many_small_processes_of_one_app_beat_one_medium_process() {
    // Five medium processes would fill a ranking per process.
    let mut processes: Vec<_> = (1..=5)
      .map(|pid| app_sample(pid, &format!("medium{pid}"), 5.0, 0.0))
      .collect();
    processes.extend((100..120).map(|pid| app_sample(pid, "browser", 1.0, 0.0)));

    let rows = steady_minute(processes);

    assert!(cpu_sum(&rows, "browser") >= 20.0 * 0.95);
    let mediums = rows
      .stats
      .iter()
      .filter(|stat| stat.process_name.starts_with("medium"))
      .count();
    assert_eq!(
      mediums,
      PROCESS_RECORD_LIMIT - 1,
      "the browser took one place"
    );
  }

  #[test]
  fn thirty_two_equal_processes_keep_most_of_their_sum() {
    let rows = steady_minute(
      (1..=32)
        .map(|pid| app_sample(pid, "cl", 3.0, 0.0))
        .collect(),
    );

    assert!(cpu_sum(&rows, "cl") >= 32.0 * 3.0 * 0.95);
  }

  #[test]
  fn an_app_of_countless_processes_stores_no_more_than_the_limit() {
    let rows = steady_minute(
      (1..=2 * APP_PROCESS_LIMIT as u32)
        .map(|pid| app_sample(pid, "cl", 1.0, 0.0))
        .collect(),
    );

    assert_eq!(rows.stats.len(), APP_PROCESS_LIMIT);
  }

  #[test]
  fn a_process_that_dominates_its_app_is_stored_alone() {
    let mut processes: Vec<_> = (2..=50)
      .map(|pid| app_sample(pid, "browser", 0.01, 0.0))
      .collect();
    processes.push(app_sample(1, "browser", 90.0, 0.0));

    let pids: Vec<_> = steady_minute(processes)
      .stats
      .iter()
      .map(|stat| stat.pid)
      .collect();

    assert_eq!(pids, [1]);
  }

  #[test]
  fn short_lived_processes_add_up_to_the_real_cpu_use() {
    // A build keeps both cores busy for 50 of 60 seconds, with two new
    // compilers each second.
    let mut t = ArchiveTracker::new();
    for second in 0..60 {
      let processes = if second < 50 {
        [2 * second, 2 * second + 1]
          .map(|index| app_sample(1000 + index, "rustc", 100.0, 1024.0))
          .to_vec()
      } else {
        Vec::new()
      };
      t.ingest(MetricsSnapshot {
        processes,
        ..make_snapshot(0.0, 0.0, 2)
      });
    }

    let real_use = 100.0 * 50.0 / 60.0;
    let archived = cpu_sum(&t.collect_process_rows(), "rustc");
    assert!(archived <= real_use);
    assert!(archived >= real_use * 0.95 - 0.01, "archived {archived}");
  }

  #[cfg(feature = "duckdb-archive")]
  #[test]
  fn a_short_build_of_many_short_compilers_is_a_workload_period() {
    use crate::workload_period::{GpuRecording, NameMinute, detect_periods};

    // Three minutes of 200 compilers each on 16 logical processors, every one
    // seen for five seconds. sysinfo has no CPU usage for a process it sees for
    // the first time.
    let mut t = ArchiveTracker::new();
    let mut minutes = Vec::new();
    for second in 0u32..180 {
      let processes = (second.saturating_sub(4)..=second)
        .filter(|start| start % 3 == 0)
        .flat_map(|start| {
          let cpu = if start == second { 0.0 } else { 100.0 };
          (0..10).map(move |n| app_sample(1000 + start * 10 + n, "cl.exe", cpu, 50_000.0))
        })
        .collect();
      t.ingest(MetricsSnapshot {
        processes,
        ..make_snapshot(0.0, 0.0, 16)
      });
      if second % 60 == 59 {
        let at = chrono::DateTime::from_timestamp(i64::from(second), 0).unwrap();
        minutes.push(NameMinute {
          process_name: "cl.exe".into(),
          stamp: at.to_rfc3339(),
          at,
          cpu_usage: f64::from(cpu_sum(&t.collect_process_rows(), "cl.exe")),
          gpu: None,
          gpu_collected: false,
        });
      }
    }

    let periods = detect_periods(minutes, GpuRecording::default(), 16);

    assert_eq!(periods.len(), 1);
    assert_eq!(periods[0].high_load_minutes, 3);
    // The compilers kept 13.3 of the 16 processors busy.
    let cpu_usage = periods[0].process_cpu_usage.avg.unwrap();
    assert!((75.0..=84.0).contains(&cpu_usage), "{cpu_usage}");
  }

  #[test]
  fn cpu_right_after_startup_is_averaged_over_the_snapshots_so_far() {
    let mut t = ArchiveTracker::new();
    for processes in [
      vec![app_sample(1, "app", 40.0, 1024.0)],
      vec![
        app_sample(1, "app", 40.0, 1024.0),
        app_sample(2, "late", 40.0, 1024.0),
      ],
    ] {
      t.ingest(snapshot_with(processes));
    }

    let rows = t.collect_process_rows();

    assert_eq!(cpu_sum(&rows, "app"), 40.0);
    assert_eq!(cpu_sum(&rows, "late"), 20.0);
  }

  #[test]
  fn a_process_stops_counting_cpu_after_it_ended() {
    let mut t = ArchiveTracker::new();
    let running = snapshot_with(vec![app_sample(1, "app", 60.0, 1024.0)]);
    for _ in 0..PROCESS_HISTORY_BUFFER {
      t.ingest(&running);
    }
    assert_eq!(cpu_sum(&t.collect_process_rows(), "app"), 60.0);

    // It ends one second into the next minute.
    t.ingest(&running);
    for _ in 1..PROCESS_HISTORY_BUFFER {
      t.ingest(snapshot_with(vec![]));
    }
    assert_eq!(cpu_sum(&t.collect_process_rows(), "app"), 1.0);
  }

  #[test]
  fn an_app_that_leads_only_by_memory_stores_five_rows() {
    let rows = steady_minute(
      (1..=91)
        .map(|pid| app_sample(pid, "svchost", 0.0, 1000.0 + pid as f32))
        .collect(),
    );

    let mut pids: Vec<_> = rows.stats.iter().map(|stat| stat.pid).collect();
    pids.sort_unstable();
    assert_eq!(pids, [87, 88, 89, 90, 91], "the five largest");
  }

  #[test]
  fn processes_that_ran_one_after_another_do_not_add_up_their_memory() {
    // Five apps hold 200 MB all minute. A sixth starts a new 50 MB process
    // every second, so it never holds more than 50 MB.
    let mut t = ArchiveTracker::new();
    for second in 0..PROCESS_HISTORY_BUFFER as u32 {
      let mut processes: Vec<_> = (1..=5)
        .map(|pid| app_sample(pid, &format!("steady{pid}"), 0.0, 200_000.0))
        .collect();
      processes.push(app_sample(100 + second, "helper", 0.0, 50_000.0));
      t.ingest(snapshot_with(processes));
    }

    let rows = t.collect_process_rows();
    let mut pids: Vec<_> = rows.stats.iter().map(|stat| stat.pid).collect();
    pids.sort_unstable();
    assert_eq!(pids, [1, 2, 3, 4, 5]);
  }

  #[test]
  fn a_process_that_ended_early_in_the_minute_ranks_by_its_share_of_it() {
    // Five apps hold 200 MB. A sixth held 1 GB for the whole minute before and
    // ends after 6 of 60 seconds, which is 100 MB over this minute.
    let steady: Vec<_> = (1..=5)
      .map(|pid| app_sample(pid, &format!("steady{pid}"), 0.0, 200_000.0))
      .collect();
    let mut with_ended = steady.clone();
    with_ended.push(app_sample(6, "ended", 0.0, 1_000_000.0));
    let mut t = ArchiveTracker::new();
    for _ in 0..PROCESS_HISTORY_BUFFER + 6 {
      t.ingest(snapshot_with(with_ended.clone()));
    }
    let row = |t: &ArchiveTracker| {
      let rows = t.collect_process_rows();
      rows.stats.into_iter().find(|stat| stat.pid == 6)
    };
    assert_eq!(row(&t).map(|stat| stat.memory_usage), Some(1_000_000));

    // The stored value stays the average while the process ran.
    t.ingest(snapshot_with(steady.clone()));
    assert_eq!(row(&t).map(|stat| stat.memory_usage), Some(1_000_000));

    for _ in 1..PROCESS_HISTORY_BUFFER - 6 {
      t.ingest(snapshot_with(steady.clone()));
    }
    assert_eq!(row(&t), None);
  }

  #[test]
  fn gpu_apps_are_ranked_by_usage_over_the_covered_time() {
    // Five apps used 30 % for a minute; one used 90 % for a second.
    let mut processes: Vec<_> = (1..=5)
      .map(|pid| ProcessSample {
        memory_kb: 0.0,
        ..process_sample(pid, 0.0, Some(gpu_span(30.0, 60.0)))
      })
      .collect();
    processes.push(ProcessSample {
      memory_kb: 0.0,
      ..process_sample(6, 0.0, Some(gpu_span(90.0, 1.0)))
    });
    let mut t = ArchiveTracker::new();
    t.ingest(snapshot_with(processes));

    let mut pids: Vec<_> = t
      .collect_process_rows()
      .gpu
      .iter()
      .map(|row| row.pid)
      .collect();
    pids.sort_unstable();
    assert_eq!(pids, [1, 2, 3, 4, 5]);
  }

  #[test]
  fn rows_are_unique_and_every_gpu_row_has_its_process_row() {
    // Three apps of forty processes that lead all three rankings, and one
    // app that has only GPU use.
    let mut processes: Vec<_> = (1..=120)
      .map(|pid| ProcessSample {
        name: format!("app{}", pid % 3),
        memory_kb: 1024.0 * pid as f32,
        ..process_sample(pid, 121.0 - pid as f32, Some(gpu_span(pid as f64, 60.0)))
      })
      .collect();
    processes.extend((200..240).map(|pid| ProcessSample {
      name: "encoder".into(),
      memory_kb: 0.0,
      ..process_sample(pid, 0.0, Some(gpu_span(50.0, 60.0)))
    }));
    let mut t = ArchiveTracker::new();
    t.ingest(snapshot_with(processes));

    let rows = t.collect_process_rows();

    let identities: HashSet<_> = rows
      .stats
      .iter()
      .map(|stat| (stat.pid, stat.process_name.as_str()))
      .collect();
    assert_eq!(identities.len(), rows.stats.len());
    assert!(rows.gpu.iter().any(|row| row.process_name == "encoder"));
    assert!(
      rows
        .gpu
        .iter()
        .all(|row| identities.contains(&(row.pid, row.process_name.as_str())))
    );
  }

  #[test]
  fn an_idle_old_process_is_not_selected() {
    let mut processes: Vec<_> =
      (1..=5).map(|pid| process_sample(pid, 10.0, None)).collect();
    processes.push(ProcessSample {
      memory_kb: 1.0,
      run_time_secs: 60 * 60 * 24 * 20,
      ..process_sample(6, 0.0, None)
    });

    let rows = steady_minute(processes);

    assert_eq!(rows.stats.len(), 5);
    assert!(rows.stats.iter().all(|stat| stat.pid != 6));
  }

  #[test]
  fn collect_process_stats_skips_zero_only_processes() {
    let mut t = ArchiveTracker::new();
    t.ingest(MetricsSnapshot {
      cpu_usage: 0.0,
      memory_usage: 0.0,
      processors_usage: vec![0.0],
      gpus: vec![],
      process_gpu_collected_seconds: 0.0,
      processes: vec![ProcessSample {
        pid: 1,
        name: "idle".into(),
        cpu_usage: 0.0,
        memory_kb: 0.0,
        run_time_secs: 60,
        gpu_usage: None,
      }],
      cpu_temperature: None,
      cpu_package_thermal_status: None,
      sensor_temperatures: vec![],
      motherboard_temperatures: vec![],
      motherboard_fan_speeds: vec![],
      power_draw: Default::default(),
      cpu_power_support: Default::default(),
      cpu_fastest_core_clock_mhz: None,
      motherboard_fan_support: Default::default(),
      super_io_identification: None,
      external_component_guidance_candidates: vec![],
      optional_sensor_providers: Default::default(),
    });
    assert!(t.collect_process_rows().stats.is_empty());
  }

  #[test]
  fn collect_process_stats_normalizes_cpu_by_cores() {
    let mut t = ArchiveTracker::new();
    t.ingest(MetricsSnapshot {
      cpu_usage: 0.0,
      memory_usage: 0.0,
      processors_usage: vec![0.0; 8],
      gpus: vec![],
      process_gpu_collected_seconds: 0.0,
      processes: vec![ProcessSample {
        pid: 1,
        name: "p".into(),
        cpu_usage: 80.0,
        memory_kb: 1024.0,
        run_time_secs: 60,
        gpu_usage: None,
      }],
      cpu_temperature: None,
      cpu_package_thermal_status: None,
      sensor_temperatures: vec![],
      motherboard_temperatures: vec![],
      motherboard_fan_speeds: vec![],
      power_draw: Default::default(),
      cpu_power_support: Default::default(),
      cpu_fastest_core_clock_mhz: None,
      motherboard_fan_support: Default::default(),
      super_io_identification: None,
      external_component_guidance_candidates: vec![],
      optional_sensor_providers: Default::default(),
    });
    let stats = t.collect_process_rows().stats;
    assert_eq!(stats.len(), 1);
    assert!((stats[0].cpu_usage - 10.0).abs() < f32::EPSILON);
  }

  #[test]
  fn an_unusable_run_time_keeps_the_process() {
    let sixty_days: u64 = 60 * 60 * 24 * 60;
    // sysinfo counts from 1970 when it could not read the start time.
    let since_1970: u64 = 1_800_000_000;
    let archived = |run_time_secs| {
      steady_minute(vec![ProcessSample {
        run_time_secs,
        ..process_sample(1, 50.0, None)
      }])
      .stats
      .iter()
      .map(|stat| stat.execution_sec)
      .collect::<Vec<_>>()
    };

    assert_eq!(archived(sixty_days), [sixty_days as i32]);
    assert_eq!(archived(since_1970), [0]);
    assert_eq!(archived(u64::MAX), [0]);
  }

  // ── collect_gpu_data ──

  #[test]
  fn collect_gpu_data_uses_name_from_map() {
    let mut t = ArchiveTracker::new();
    t.ingest(MetricsSnapshot {
      cpu_usage: 0.0,
      memory_usage: 0.0,
      processors_usage: vec![0.0],
      gpus: vec![GpuMetric {
        gpu_id: "gpu:0".into(),
        gpu_name: "RTX 4090".into(),
        gpu_usage: Some(50.0),
        gpu_temperature: Some(70.0),
        gpu_source: "Test".into(),
        gpu_dedicated_memory_usage_kb: Some(4096.0),
        gpu_cooler_level: None,
        gpu_clocks: GpuClocks::default(),
        gpu_clock_limits: GpuClockLimits::default(),
        gpu_power: GpuPower::default(),
      }],
      processes: vec![],
      process_gpu_collected_seconds: 0.0,
      cpu_temperature: None,
      cpu_package_thermal_status: None,
      sensor_temperatures: vec![],
      motherboard_temperatures: vec![],
      motherboard_fan_speeds: vec![],
      power_draw: Default::default(),
      cpu_power_support: Default::default(),
      cpu_fastest_core_clock_mhz: None,
      motherboard_fan_support: Default::default(),
      super_io_identification: None,
      external_component_guidance_candidates: vec![],
      optional_sensor_providers: Default::default(),
    });
    let gpus = t.collect_gpu_data();
    assert_eq!(gpus.len(), 1);
    assert_eq!(gpus[0].gpu_id.as_deref(), Some("gpu:0"));
    assert_eq!(gpus[0].gpu_name, "RTX 4090");
    assert_eq!(gpus[0].usage_avg, Some(50.0));
    assert_eq!(gpus[0].temperature_max, Some(70));
    assert_eq!(gpus[0].dedicated_memory_min, Some(4096));
  }

  #[test]
  fn collect_gpu_data_aggregates_raw_same_name_histories_for_archive() {
    let mut t = ArchiveTracker::new();
    t.ingest(MetricsSnapshot {
      cpu_usage: 0.0,
      memory_usage: 0.0,
      processors_usage: vec![0.0],
      gpus: vec![
        GpuMetric {
          gpu_id: "pdh:instance:adapter-a".into(),
          gpu_name: "Intel UHD Graphics".into(),
          gpu_usage: Some(10.0),
          gpu_temperature: Some(40.0),
          gpu_source: "PDH".into(),
          gpu_dedicated_memory_usage_kb: Some(100.0),
          gpu_cooler_level: None,
          gpu_clocks: GpuClocks::default(),
          gpu_clock_limits: GpuClockLimits::default(),
          gpu_power: GpuPower::default(),
        },
        GpuMetric {
          gpu_id: "pdh:instance:adapter-b".into(),
          gpu_name: "Intel UHD Graphics".into(),
          gpu_usage: Some(30.0),
          gpu_temperature: Some(60.0),
          gpu_source: "PDH".into(),
          gpu_dedicated_memory_usage_kb: Some(300.0),
          gpu_cooler_level: None,
          gpu_clocks: GpuClocks::default(),
          gpu_clock_limits: GpuClockLimits::default(),
          gpu_power: GpuPower::default(),
        },
      ],
      processes: vec![],
      process_gpu_collected_seconds: 0.0,
      cpu_temperature: None,
      cpu_package_thermal_status: None,
      sensor_temperatures: vec![],
      motherboard_temperatures: vec![],
      motherboard_fan_speeds: vec![],
      power_draw: Default::default(),
      cpu_power_support: Default::default(),
      cpu_fastest_core_clock_mhz: None,
      motherboard_fan_support: Default::default(),
      super_io_identification: None,
      external_component_guidance_candidates: vec![],
      optional_sensor_providers: Default::default(),
    });

    t.ingest(MetricsSnapshot {
      cpu_usage: 0.0,
      memory_usage: 0.0,
      processors_usage: vec![0.0],
      gpus: vec![GpuMetric {
        gpu_id: "pdh:instance:adapter-a".into(),
        gpu_name: "Intel UHD Graphics".into(),
        gpu_usage: Some(20.0),
        gpu_temperature: Some(50.0),
        gpu_source: "PDH".into(),
        gpu_dedicated_memory_usage_kb: Some(200.0),
        gpu_cooler_level: None,
        gpu_clocks: GpuClocks::default(),
        gpu_clock_limits: GpuClockLimits::default(),
        gpu_power: GpuPower::default(),
      }],
      processes: vec![],
      process_gpu_collected_seconds: 0.0,
      cpu_temperature: None,
      cpu_package_thermal_status: None,
      sensor_temperatures: vec![],
      motherboard_temperatures: vec![],
      motherboard_fan_speeds: vec![],
      power_draw: Default::default(),
      cpu_power_support: Default::default(),
      cpu_fastest_core_clock_mhz: None,
      motherboard_fan_support: Default::default(),
      super_io_identification: None,
      external_component_guidance_candidates: vec![],
      optional_sensor_providers: Default::default(),
    });

    let gpus = t.collect_gpu_data();
    assert_eq!(gpus.len(), 1);
    assert_eq!(gpus[0].gpu_id, None);
    assert_eq!(gpus[0].gpu_name, "Intel UHD Graphics");
    assert_eq!(gpus[0].usage_avg, Some(20.0));
    assert_eq!(gpus[0].usage_min, Some(10.0));
    assert_eq!(gpus[0].usage_max, Some(30.0));
    assert_eq!(gpus[0].temperature_avg, Some(50.0));
    assert_eq!(gpus[0].dedicated_memory_avg, Some(200));
  }

  fn clock_snapshot(gpus: &[(&str, &str, GpuClocks)]) -> MetricsSnapshot {
    let mut snapshot = make_snapshot(0.0, 0.0, 1);
    snapshot.gpus = gpus
      .iter()
      .map(|&(gpu_id, gpu_name, gpu_clocks)| GpuMetric {
        gpu_id: gpu_id.into(),
        gpu_name: gpu_name.into(),
        gpu_usage: None,
        gpu_temperature: None,
        gpu_source: "Test".into(),
        gpu_dedicated_memory_usage_kb: None,
        gpu_cooler_level: None,
        gpu_clocks,
        gpu_clock_limits: GpuClockLimits::default(),
        gpu_power: GpuPower::default(),
      })
      .collect();
    snapshot
  }

  #[test]
  fn gpu_clocks_are_aggregated_per_gpu_and_domain() {
    let mut t = ArchiveTracker::new();
    // The second GPU never reports a memory clock, and the third none.
    for (first, second) in [(300, 600), (2505, 601)] {
      t.ingest(clock_snapshot(&[
        (
          "nvapi:256",
          "RTX 5080",
          GpuClocks::from_driver_mhz(Some(first), Some(7001)),
        ),
        (
          "pci:17:0:0",
          "Radeon",
          GpuClocks::from_driver_mhz(Some(second), None),
        ),
        ("pdh:0:1", "Intel", GpuClocks::UNSUPPORTED),
      ]));
    }

    let mut gpus = t.collect_gpu_data();
    gpus.sort_by(|a, b| a.gpu_id.cmp(&b.gpu_id));
    let clocks: Vec<_> = gpus
      .iter()
      .map(|gpu| {
        (
          gpu.gpu_name.as_str(),
          [gpu.core_clock_avg, gpu.core_clock_max, gpu.core_clock_min],
          [
            gpu.memory_clock_avg,
            gpu.memory_clock_max,
            gpu.memory_clock_min,
          ],
        )
      })
      .collect();
    assert_eq!(
      clocks,
      [
        (
          "RTX 5080",
          [Some(1403), Some(2505), Some(300)],
          [Some(7001); 3]
        ),
        ("Radeon", [Some(601), Some(601), Some(600)], [None; 3]),
      ]
    );
  }

  #[test]
  fn a_gpu_that_stops_reporting_leaves_the_archive_after_one_window() {
    let id = "pci:0000:01:00.0";
    let silent = clock_snapshot(&[(id, "RTX", GpuClocks::default())]);
    let mut reporting = silent.clone();
    reporting.gpus[0].gpu_usage = Some(35.0);
    reporting.gpus[0].gpu_temperature = Some(60.0);
    reporting.gpus[0].gpu_dedicated_memory_usage_kb = Some(2048.0);
    reporting.gpus[0].gpu_clocks = GpuClocks::from_driver_mhz(Some(1800), Some(7000));

    for silent in [silent, clock_snapshot(&[])] {
      let mut t = ArchiveTracker::new();
      t.ingest(reporting.clone());
      for _ in 0..PROCESS_HISTORY_BUFFER - 1 {
        t.ingest(silent.clone());
      }
      let last = &t.collect_gpu_data()[0];
      assert_eq!(last.usage_avg, Some(35.0));
      assert_eq!(last.temperature_avg, Some(60.0));
      assert_eq!(last.dedicated_memory_avg, Some(2048));
      assert_eq!(last.core_clock_avg, Some(1800));

      t.ingest(silent);
      assert!(t.collect_gpu_data().is_empty());
    }
  }

  #[test]
  fn a_gpu_reading_that_stops_becomes_missing_while_the_others_go_on() {
    let mut t = ArchiveTracker::new();
    let mut snapshot = clock_snapshot(&[("nvapi:256", "RTX", GpuClocks::default())]);
    snapshot.gpus[0].gpu_usage = Some(35.0);
    snapshot.gpus[0].gpu_temperature = Some(60.0);
    t.ingest(snapshot.clone());
    snapshot.gpus[0].gpu_temperature = None;
    for _ in 0..PROCESS_HISTORY_BUFFER {
      t.ingest(snapshot.clone());
    }

    let gpu = &t.collect_gpu_data()[0];
    assert_eq!(gpu.usage_avg, Some(35.0));
    assert_eq!(gpu.temperature_avg, None);
    assert_eq!(gpu.temperature_max, None);
  }

  // ── collect_ambient_data ──

  mod ambient {
    use super::*;
    use chrono::{DateTime, Utc};
    use hardviz_core::providers::environmental::{
      AMBIENT_READING_MAX_AGE_SECONDS, EnvironmentalReading, EnvironmentalSensorProvider,
    };

    struct StubSensor {
      source: String,
      reading: Option<EnvironmentalReading>,
    }

    impl EnvironmentalSensorProvider for StubSensor {
      fn source(&self) -> String {
        self.source.clone()
      }

      fn latest_reading(&self) -> Option<EnvironmentalReading> {
        self.reading.clone()
      }
    }

    fn tick() -> DateTime<Utc> {
      DateTime::parse_from_rfc3339("2026-08-30T12:00:00Z")
        .unwrap()
        .with_timezone(&Utc)
    }

    fn sensor(
      source: &str,
      temperature: f32,
      humidity: Option<f32>,
      seconds_old: i64,
    ) -> Arc<StubSensor> {
      Arc::new(StubSensor {
        source: source.to_string(),
        reading: Some(EnvironmentalReading {
          temperature_celsius: temperature,
          humidity_percent: humidity,
          timestamp: tick() - chrono::Duration::seconds(seconds_old),
          source: source.to_string(),
        }),
      })
    }

    fn tracker(sensors: Vec<Arc<StubSensor>>) -> ArchiveTracker {
      let mut registry = EnvironmentalSensorRegistry::new();
      for sensor in sensors {
        registry.register(sensor);
      }
      ArchiveTracker::with_environmental_sensors(Arc::new(registry))
    }

    #[test]
    fn an_install_without_an_ambient_sensor_writes_no_ambient_rows() {
      let tracker = ArchiveTracker::new();
      assert!(tracker.collect_ambient_data(tick()).is_empty());
    }

    #[test]
    fn every_fresh_ambient_source_becomes_its_own_row_for_the_tick() {
      let tracker = tracker(vec![
        sensor("Living Room", 24.5, Some(48.0), 30),
        sensor("Desk", 26.0, None, 30),
      ]);

      assert_eq!(
        tracker.collect_ambient_data(tick()),
        vec![
          AmbientData {
            source: "Living Room".to_string(),
            temperature: 24.5,
            humidity: Some(48.0),
          },
          AmbientData {
            source: "Desk".to_string(),
            temperature: 26.0,
            humidity: None,
          },
        ]
      );
    }

    #[test]
    fn a_sensor_that_went_quiet_leaves_the_minute_without_an_ambient_row() {
      let tracker = tracker(vec![sensor(
        "Living Room",
        24.5,
        Some(48.0),
        AMBIENT_READING_MAX_AGE_SECONDS + 1,
      )]);

      assert!(
        tracker.collect_ambient_data(tick()).is_empty(),
        "a stale sensor must not keep writing its last value every minute"
      );
    }
  }

  #[test]
  fn collect_gpu_data_falls_back_to_id_when_name_missing() {
    // Direct construction skips the ingest path so we can simulate a
    // GPU id that has metrics but no recorded name.
    let mut t = ArchiveTracker::new();
    t.gpu_histories
      .entry("anon".to_string())
      .or_default()
      .push_back(GpuReadings {
        usage: Some(50.0),
        ..Default::default()
      });
    let gpus = t.collect_gpu_data();
    assert_eq!(gpus.len(), 1);
    assert_eq!(gpus[0].gpu_name, "anon");
  }
}

/// The archive worker's side of #3060, through `write_archive` against a
/// SQLite archive and a fixture `/sys/bus/pci/devices`. Which names move
/// is tested in `hardviz_core::platform::linux::gpu_archive_name`.
#[cfg(all(test, target_os = "linux"))]
mod legacy_gpu_name_tests {
  use super::*;
  use crate::database::{archive_queries, db, gpu_archive};
  use hardviz_core::models::{GpuClockLimits, GpuClocks, GpuMetric, GpuPower};

  // The v1.13.1 name and the v1.13.2 name of an AMD Renoir laptop's GPU,
  // with its live id and the ids sysfs reports for it.
  const LEGACY: &str = "03:00.0 VGA compatible controller [0300]: Advanced Micro Devices, Inc. [AMD/ATI] Renoir [Radeon Vega Series / Radeon Vega Mobile Series] [1002:1636] (rev c3)";
  const CURRENT: &str = "AMD Radeon Vega Series / Radeon Vega Mobile Series";
  const GPU_ID: &str = "pci:0000:03:00.0";

  struct Fixture {
    _database: tempfile::NamedTempFile,
    pci_devices: tempfile::TempDir,
  }

  /// A SQLite archive holding one row under the legacy name, and a sysfs
  /// tree with the GPU at 0000:03:00.0. Only `GPU_DATA_ARCHIVE` exists, so
  /// the cycle's other inserts fail and are logged, as they would be on a
  /// broken table.
  async fn fixture() -> Fixture {
    let database = tempfile::NamedTempFile::new().unwrap();
    assert!(db::init(database.path().to_path_buf()));
    sqlx::query(
      "CREATE TABLE GPU_DATA_ARCHIVE (id INTEGER PRIMARY KEY, gpu_name TEXT, \
       usage_avg INTEGER, usage_max INTEGER, usage_min INTEGER, \
       temperature_avg INTEGER, temperature_max INTEGER, temperature_min INTEGER, \
       timestamp DATETIME, dedicated_memory_avg INTEGER, \
       dedicated_memory_max INTEGER, dedicated_memory_min INTEGER, gpu_id TEXT, \
       core_clock_avg INTEGER, core_clock_max INTEGER, core_clock_min INTEGER, \
       memory_clock_avg INTEGER, memory_clock_max INTEGER, memory_clock_min INTEGER)",
    )
    .execute(&db::get_pool().await.unwrap())
    .await
    .unwrap();
    insert_legacy_row().await;

    let pci_devices = tempfile::tempdir().unwrap();
    let function = pci_devices.path().join("0000:03:00.0");
    std::fs::create_dir(&function).unwrap();
    std::fs::write(function.join("vendor"), "0x1002\n").unwrap();
    std::fs::write(function.join("device"), "0x1636\n").unwrap();

    Fixture {
      _database: database,
      pci_devices,
    }
  }

  async fn insert_legacy_row() {
    gpu_archive::insert(
      GpuData {
        gpu_id: Some("drm:card1".to_owned()),
        gpu_name: LEGACY.to_owned(),
        usage_avg: Some(12.0),
        usage_max: Some(30.0),
        usage_min: Some(1.0),
        temperature_avg: None,
        temperature_max: None,
        temperature_min: None,
        dedicated_memory_avg: None,
        dedicated_memory_max: None,
        dedicated_memory_min: None,
        core_clock_avg: None,
        core_clock_max: None,
        core_clock_min: None,
        memory_clock_avg: None,
        memory_clock_max: None,
        memory_clock_min: None,
      },
      chrono::Utc::now() - chrono::Duration::days(1),
    )
    .await
    .unwrap();
  }

  fn tracker(fixture: &Fixture) -> ArchiveTracker {
    ArchiveTracker {
      legacy_gpu_names: LegacyGpuNames {
        pci_devices: fixture.pci_devices.path().to_path_buf(),
        ..LegacyGpuNames::default()
      },
      ..ArchiveTracker::new()
    }
  }

  fn snapshot_with_the_gpu() -> MetricsSnapshot {
    snapshot_with_the_gpu_named(CURRENT)
  }

  fn snapshot_with_the_gpu_named(name: &str) -> MetricsSnapshot {
    MetricsSnapshot {
      gpus: vec![GpuMetric {
        gpu_id: GPU_ID.into(),
        gpu_name: name.into(),
        gpu_usage: Some(20.0),
        gpu_temperature: None,
        gpu_source: "DRM (AMD)".into(),
        gpu_dedicated_memory_usage_kb: None,
        gpu_cooler_level: None,
        gpu_clocks: GpuClocks::default(),
        gpu_clock_limits: GpuClockLimits::default(),
        gpu_power: GpuPower::default(),
      }],
      ..super::tests::make_snapshot(0.0, 0.0, 1)
    }
  }

  async fn archived_names() -> Vec<String> {
    archive_queries::select_gpu_names().await.unwrap()
  }

  #[tokio::test]
  async fn the_first_cycle_with_live_gpus_moves_the_legacy_rows_once() {
    let fixture = fixture().await;
    let mut tracker = tracker(&fixture);

    // No live GPU yet: nothing can be matched, and the move is still due.
    tracker.ingest(super::tests::make_snapshot(0.0, 0.0, 1));
    tracker.write_archive().await;
    assert_eq!(archived_names().await, [LEGACY]);

    // The GPU's row of this cycle lands under the current name, and the
    // legacy rows join it.
    tracker.ingest(snapshot_with_the_gpu());
    tracker.write_archive().await;
    assert_eq!(archived_names().await, [CURRENT]);

    // Later cycles of the same process do not look again.
    insert_legacy_row().await;
    tracker.ingest(snapshot_with_the_gpu());
    tracker.write_archive().await;
    assert_eq!(archived_names().await, [LEGACY, CURRENT]);
  }

  #[tokio::test]
  async fn a_gpu_under_its_placeholder_waits_for_its_model_name() {
    let fixture = fixture().await;
    let mut tracker = tracker(&fixture);

    // lspci has not named the model yet, so the card carries the
    // placeholder: moving the history there would split it from the model.
    tracker.ingest(snapshot_with_the_gpu_named("AMD GPU (card1)"));
    tracker.write_archive().await;
    assert_eq!(archived_names().await, [LEGACY, "AMD GPU (card1)"]);

    tracker.ingest(snapshot_with_the_gpu());
    tracker.write_archive().await;
    assert_eq!(
      archived_names().await,
      ["AMD GPU (card1)", CURRENT],
      "the legacy rows move once the model name is live"
    );
  }

  #[tokio::test]
  async fn a_gpu_that_left_the_snapshots_does_not_lend_its_name() {
    let fixture = fixture().await;
    let mut tracker = tracker(&fixture);

    // Another card was reported at 0000:03:00.0 and is gone. The card
    // there now matches the legacy name but has not been reported yet.
    tracker.ingest(snapshot_with_the_gpu_named("AMD Radeon RX 580"));
    tracker.ingest(super::tests::make_snapshot(0.0, 0.0, 1));
    tracker.write_archive().await;
    assert_eq!(archived_names().await, [LEGACY, "AMD Radeon RX 580"]);

    tracker.ingest(snapshot_with_the_gpu());
    tracker.write_archive().await;
    assert_eq!(archived_names().await, ["AMD Radeon RX 580", CURRENT]);
  }
}
