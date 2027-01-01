//! The last minute of readings, shared by every live view.

use std::{
  collections::{HashSet, VecDeque},
  sync::Arc,
  time::{Duration, Instant, SystemTime},
};

use chrono::{DateTime, Local};
use gpui::{Context, EventEmitter, Task};
use hardviz_core::models::{
  GpuClockLimits, GpuMetric, MetricsSnapshot, PowerDraw,
  hardware::{
    DimmTemperature, GraphicInfo, MemoryInfo, MotherboardInfo, NetworkInfo, ProcessInfo,
    StorageInfo,
  },
};
use tokio::sync::broadcast::{Receiver, error::RecvError};

use super::process_icons::ProcessIcons;
use crate::{
  backend::{
    Backend, Cpu, Fetch, FoundIcons, MemoryBytes, Platform, Processes, StorageHealth,
  },
  saved::view_state::ViewState,
  ui::app_icon::sized_picture,
};

/// Samples across a live chart, one per second.
pub const WINDOW: usize = 60;
/// Samples kept: those across the chart, and those still outside its edges while
/// it moves.
pub const KEPT: usize = WINDOW + 3;
/// From this time between two samples the charts show a gap. A sample is often a
/// little late, which is none.
const GAP: Duration = Duration::from_secs(3);
/// Samples an adapter may miss before its readings are dropped.
const GPU_MISSED_LIMIT: u8 = 3;
const READ_INTERVAL: Duration = Duration::from_secs(3);
/// Twice the size in the list, so that an icon is sharp at 200 % and even at 100 %.
const PROCESS_ICON_PIXELS: u32 = 32;
/// For what changes seldom: the temperature of a drive, the speed of a link.
const SLOW_READ_INTERVAL: Duration = Duration::from_secs(10);

/// The last [`KEPT`] samples of one reading, newest last. `None` marks a
/// second without a reading.
#[derive(Debug, Clone, Default)]
pub struct Ring(VecDeque<Option<f32>>);

impl Ring {
  fn push(&mut self, value: Option<f32>) {
    if self.0.len() == KEPT {
      self.0.pop_front();
    }
    self.0.push_back(value);
  }

  pub fn has_reading(&self) -> bool {
    self.0.iter().any(Option::is_some)
  }

  pub fn latest(&self) -> Option<f32> {
    self.0.back().copied().flatten()
  }

  /// Always the same length, so the newest sample has the same place from the
  /// first second.
  pub fn points(&self) -> Vec<Option<f32>> {
    std::iter::repeat_n(None, KEPT - self.0.len())
      .chain(self.0.iter().copied())
      .collect()
  }
}

/// Samples missing between two of them, which are one second apart. Uses the clock
/// time, because on some systems `Instant` stands still while the PC sleeps.
///
/// `waiting` samples have arrived but are not applied yet, after the window was
/// busy for a while. They fill that time, so they are not missing.
fn missing_samples(previous: SystemTime, now: SystemTime, waiting: usize) -> usize {
  let passed = now.duration_since(previous).unwrap_or_default();
  let missing = (passed.as_secs() as usize).saturating_sub(1 + waiting);
  // One sample can be late instead of missing, also behind those that wait.
  if missing < GAP.as_secs() as usize - 1 {
    return 0;
  }
  missing.min(KEPT)
}

/// Moves the live charts to the left at a constant speed, one sample per second.
///
/// The right edge shows the reading of [`Self::DELAY`] seconds ago. The curve
/// into a sample depends on the one after it, so drawing it earlier would bend a
/// line that is already on screen.
#[derive(Debug, Clone, Copy)]
pub struct Slide {
  /// Samples the newest one was outside the right edge at `since`.
  ahead: f32,
  since: Instant,
}

impl Slide {
  pub const DELAY: usize = 2;
  /// Where a sample waits until the next one arrives.
  const REST: f32 = 1.;
  /// Beyond this the chart would run out of samples on the left.
  const LIMIT: f32 = 2.5;

  fn new(now: Instant) -> Self {
    Self {
      ahead: Self::REST,
      since: now,
    }
  }

  /// A sample arrived. One that is a little late or early changes how far the
  /// chart has to go, not its speed.
  fn advance(&mut self, now: Instant) {
    self.ahead = (self.ahead(now) + 1.).min(Self::LIMIT);
    self.since = now;
  }

  /// Samples the newest one is outside the right edge.
  pub fn ahead(&self, now: Instant) -> f32 {
    let moved = now.saturating_duration_since(self.since).as_secs_f32();
    (self.ahead - moved).max(Self::REST)
  }
}

pub struct Gpu {
  pub latest: GpuMetric,
  pub usage: Ring,
  /// In MHz, as the memory clock.
  pub core_clock: Ring,
  pub memory_clock: Ring,
  missed: u8,
}

impl Gpu {
  fn new(metric: &GpuMetric) -> Self {
    let mut gpu = Self {
      latest: metric.clone(),
      usage: Ring::default(),
      core_clock: Ring::default(),
      memory_clock: Ring::default(),
      missed: 0,
    };
    gpu.push(Some(metric));
    gpu
  }

  fn rings(&mut self) -> [&mut Ring; 3] {
    [
      &mut self.usage,
      &mut self.core_clock,
      &mut self.memory_clock,
    ]
  }

  /// `None` when the sample says nothing about this adapter.
  fn push(&mut self, metric: Option<&GpuMetric>) {
    let Some(metric) = metric else {
      self.missed += 1;
      self.rings().into_iter().for_each(|ring| ring.push(None));
      return;
    };
    let megahertz = |clock: Option<u32>| clock.map(|clock| clock as f32);
    self.usage.push(metric.gpu_usage);
    self.core_clock.push(megahertz(metric.gpu_clocks.core_mhz));
    self
      .memory_clock
      .push(megahertz(metric.gpu_clocks.memory_mhz));
    self.latest = metric.clone();
    self.missed = 0;
  }

  /// `true` while the adapter reports something. Until it is dropped, an adapter
  /// that went silent keeps its last values and says so.
  pub fn is_live(&self) -> bool {
    self.missed == 0 && has_reading(&self.latest)
  }
}

/// An adapter can be listed by its driver and report nothing else.
fn has_reading(gpu: &GpuMetric) -> bool {
  gpu.gpu_usage.is_some()
    || gpu.gpu_temperature.is_some()
    || gpu.gpu_cooler_level.is_some()
    || gpu.gpu_dedicated_memory_usage_kb.is_some()
    || gpu.gpu_clocks.core_mhz.is_some()
    || gpu.gpu_clocks.memory_mhz.is_some()
    // That nothing limits the clocks is an answer too.
    || matches!(gpu.gpu_clock_limits, GpuClockLimits::Reported(_))
}

/// Watts of the parts that have reported any. A part that falls silent stays, so
/// that its line ends instead of vanishing.
#[derive(Default)]
pub struct Power {
  pub cpu: Option<Ring>,
  pub gpu: Option<Ring>,
  pub ane: Option<Ring>,
  pub package: Option<Ring>,
}

impl Power {
  pub fn is_known(&self) -> bool {
    self.cpu.is_some()
      || self.gpu.is_some()
      || self.ane.is_some()
      || self.package.is_some()
  }

  fn rings(&mut self) -> [Option<&mut Ring>; 4] {
    [
      self.cpu.as_mut(),
      self.gpu.as_mut(),
      self.ane.as_mut(),
      self.package.as_mut(),
    ]
  }

  fn push(&mut self, draw: &PowerDraw) {
    for (ring, watts) in [
      (&mut self.cpu, draw.cpu_watts),
      (&mut self.gpu, draw.gpu_watts),
      (&mut self.ane, draw.ane_watts),
      (&mut self.package, draw.package_watts),
    ] {
      if ring.is_some() || watts.is_some() {
        ring.get_or_insert_default().push(watts);
      }
    }
  }
}

/// A one-off read: running, done, or failed. Failure is a state of its own so
/// it never looks like an endless load or an empty answer.
#[derive(Default)]
pub enum Loadable<T> {
  #[default]
  Loading,
  Ready(T),
  Failed,
}

impl<T> Loadable<T> {
  pub fn ready(&self) -> Option<&T> {
    match self {
      Self::Ready(value) => Some(value),
      Self::Loading | Self::Failed => None,
    }
  }

  pub fn is_failed(&self) -> bool {
    matches!(self, Self::Failed)
  }

  pub fn settle(&mut self, result: Result<T, String>, what: &str) {
    *self = match result {
      Ok(value) => Self::Ready(value),
      Err(error) => {
        tracing::warn!(%error, what, "read failed");
        Self::Failed
      }
    };
  }
}

pub struct Live {
  pub latest: Option<Arc<MetricsSnapshot>>,
  pub cpu: Ring,
  pub memory: Ring,
  /// One per logical processor.
  pub cores: Vec<Ring>,
  pub power: Power,
  pub gpus: Vec<Gpu>,
  pub slide: Slide,
  selected_gpu: Option<String>,
  pub processes: Loadable<Vec<ProcessInfo>>,
  pub process_icons: ProcessIcons,
  reading_icons: Option<Task<()>>,
  pub memory_bytes: Option<MemoryBytes>,
  reads: Option<Reads>,
  read_poll: Option<Task<()>>,
  _snapshots: Task<()>,
}

/// What the live screen reads besides the samples. Per-process GPU usage costs a
/// walk over every process, so the list is read only while someone can see it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reads {
  /// The memory in use.
  Memory,
  /// The same and every process.
  Processes,
}

/// A new process list arrived, successfully or not, or icons for the current one.
pub struct ProcessesRead;

impl EventEmitter<ProcessesRead> for Live {}

impl Live {
  pub fn new(
    mut receiver: Receiver<Arc<MetricsSnapshot>>,
    cx: &mut Context<Self>,
  ) -> Self {
    let snapshots = cx.spawn(async move |this, cx| {
      let mut previous = SystemTime::now();
      loop {
        match receiver.recv().await {
          Ok(snapshot) => {
            let waiting = receiver.len();
            let applied = this.update(cx, |live, cx| {
              let now = SystemTime::now();
              live.skip(missing_samples(previous, now, waiting));
              previous = now;
              live.apply(snapshot);
              live.slide.advance(Instant::now());
              cx.notify();
            });
            if applied.is_err() {
              break;
            }
          }
          Err(RecvError::Lagged(_)) => {}
          Err(RecvError::Closed) => break,
        }
      }
    });
    Self {
      _snapshots: snapshots,
      selected_gpu: ViewState::get(cx).selected_gpu.clone(),
      ..Self::empty()
    }
  }

  fn empty() -> Self {
    Self {
      latest: None,
      cpu: Ring::default(),
      memory: Ring::default(),
      cores: Vec::new(),
      power: Power::default(),
      gpus: Vec::new(),
      slide: Slide::new(Instant::now()),
      selected_gpu: None,
      processes: Loadable::Loading,
      process_icons: ProcessIcons::default(),
      reading_icons: None,
      memory_bytes: None,
      reads: None,
      read_poll: None,
      _snapshots: Task::ready(()),
    }
  }

  /// Leaves room for samples that never came, for example while the PC slept.
  /// Without it, readings from before would look seconds old.
  fn skip(&mut self, samples: usize) {
    let rings = [&mut self.cpu, &mut self.memory]
      .into_iter()
      .chain(&mut self.cores)
      .chain(self.power.rings().into_iter().flatten())
      .chain(self.gpus.iter_mut().flat_map(Gpu::rings));
    for ring in rings {
      (0..samples).for_each(|_| ring.push(None));
    }
  }

  fn apply(&mut self, snapshot: Arc<MetricsSnapshot>) {
    self.cpu.push(Some(snapshot.cpu_usage));
    self.memory.push(Some(snapshot.memory_usage));
    let cores = &snapshot.processors_usage;
    self.cores.resize_with(cores.len(), Ring::default);
    for (ring, usage) in self.cores.iter_mut().zip(cores) {
      ring.push(Some(*usage));
    }
    self.power.push(&snapshot.power_draw);
    for gpu in &mut self.gpus {
      let mut metrics = snapshot.gpus.iter();
      gpu.push(metrics.find(|metric| metric.gpu_id == gpu.latest.gpu_id));
    }
    self.gpus.retain(|gpu| gpu.missed < GPU_MISSED_LIMIT);
    for metric in &snapshot.gpus {
      if self.gpus.iter().all(|g| g.latest.gpu_id != metric.gpu_id) {
        self.gpus.push(Gpu::new(metric));
      }
    }
    self.latest = Some(snapshot);
  }

  /// Shows a reading that the generated ones do not have, and takes no other.
  #[cfg(test)]
  pub fn stay_at(
    &mut self,
    change: impl FnOnce(&mut MetricsSnapshot),
    cx: &mut Context<Self>,
  ) {
    self._snapshots = Task::ready(());
    let mut snapshot = (**self.latest.as_ref().unwrap()).clone();
    change(&mut snapshot);
    self.latest = Some(Arc::new(snapshot));
    cx.notify();
  }

  /// The chosen adapter, else the first one that reports usage or anything else.
  pub fn gpu(&self) -> Option<&Gpu> {
    let chosen = self
      .selected_gpu
      .as_ref()
      .and_then(|id| self.gpus.iter().find(|gpu| gpu.latest.gpu_id == *id));
    chosen
      .or_else(|| self.gpus.iter().find(|g| g.latest.gpu_usage.is_some()))
      .or_else(|| self.gpus.iter().find(|g| has_reading(&g.latest)))
      .or_else(|| self.gpus.first())
  }

  /// Tells cards of the same name apart. `None` when the name is enough.
  pub fn gpu_number(&self, index: usize) -> Option<usize> {
    let name = &self.gpus.get(index)?.latest.gpu_name;
    let mut same = self
      .gpus
      .iter()
      .enumerate()
      .filter(|(_, gpu)| gpu.latest.gpu_name == *name)
      .map(|(index, _)| index);
    let number = same.clone().position(|other| other == index)? + 1;
    (same.nth(1).is_some()).then_some(number)
  }

  /// Each GPU that reports its usage, by name, and the interface it comes from.
  pub fn usage_sources(&self) -> Vec<(String, Option<String>)> {
    let gpus = self.gpus.iter().map(|gpu| &gpu.latest);
    gpus
      .map(|gpu| {
        let source = gpu.gpu_usage.map(|_| gpu.gpu_source.clone());
        (gpu.gpu_name.clone(), source)
      })
      .collect()
  }

  pub fn select_gpu(&mut self, id: String, cx: &mut Context<Self>) {
    self.selected_gpu = Some(id.clone());
    ViewState::update(cx, |state| state.selected_gpu = Some(id));
    cx.notify();
  }

  /// `None` while nobody can see the live screen.
  pub fn set_reads(&mut self, reads: Option<Reads>, cx: &mut Context<Self>) {
    if self.reads == reads {
      return;
    }
    self.reads = reads;
    self.read_poll = reads.map(|reads| {
      cx.spawn(async move |this, cx| {
        loop {
          let backend = cx.update(|cx| Backend::get(cx));
          let applied = match reads {
            Reads::Memory => {
              let result = backend.memory_bytes().settle().await;
              this.update(cx, |live, cx| live.apply_memory(result, cx))
            }
            Reads::Processes => {
              let result = backend.processes().settle().await;
              this.update(cx, |live, cx| live.apply_processes(result, cx))
            }
          };
          if applied.is_err() {
            break;
          }
          cx.background_executor().timer(READ_INTERVAL).await;
        }
      })
    });
  }

  fn apply_memory(
    &mut self,
    result: Result<MemoryBytes, String>,
    cx: &mut Context<Self>,
  ) {
    match result {
      Ok(bytes) => self.memory_bytes = Some(bytes),
      Err(error) => tracing::warn!(%error, "the memory in use could not be read"),
    }
    cx.notify();
  }

  /// Reads the icons that `processes` lacks. What starts while it reads is found with
  /// the next list.
  fn read_icons(&mut self, processes: &[ProcessInfo], cx: &mut Context<Self>) {
    let asked = self.process_icons.follow(processes);
    if asked.is_empty() || self.reading_icons.is_some() {
      return;
    }
    let known = self.process_icons.known();
    let fetch = Backend::get(cx).process_icons(asked.clone(), known, PROCESS_ICON_PIXELS);
    let renderer = cx.svg_renderer();
    self.reading_icons = Some(cx.spawn(async move |this, cx| {
      // Only a panic gets here. The same file would panic with every list, so these
      // processes keep the general icon instead of being asked for again.
      let found = fetch.settle().await.unwrap_or_else(|error| {
        tracing::warn!(%error, "process icons read failed");
        FoundIcons::default()
      });
      let pictures = cx.background_executor().spawn(async move {
        let pictures = found.icons.into_iter().filter_map(|(file, icon)| {
          Some((file, sized_picture(icon, PROCESS_ICON_PIXELS, &renderer)?))
        });
        pictures.collect()
      });
      let pictures = pictures.await;
      let _ = this.update(cx, |this, cx| {
        this.process_icons.add(asked, found.files, pictures);
        this.reading_icons = None;
        cx.emit(ProcessesRead);
      });
    }));
  }

  fn apply_processes(
    &mut self,
    result: Result<Processes, String>,
    cx: &mut Context<Self>,
  ) {
    match result {
      Ok(processes) => {
        self.read_icons(&processes.list, cx);
        self.processes = Loadable::Ready(processes.list);
        self.memory_bytes = processes.memory.or(self.memory_bytes);
      }
      Err(error) => {
        tracing::warn!(%error, "process list read failed");
        self.processes = Loadable::Failed;
      }
    }
    cx.emit(ProcessesRead);
    cx.notify();
  }
}

/// What a search for drives came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DrivesFound {
  pub count: usize,
  pub at: DateTime<Local>,
}

/// Facts about the machine, most of which do not change while the app runs. Each
/// part arrives on its own, so one slow query does not hold back the rest.
pub struct Inventory {
  pub cpu: Loadable<Cpu>,
  pub memory: Loadable<MemoryInfo>,
  pub gpus: Loadable<Vec<GraphicInfo>>,
  pub storage: Loadable<Vec<StorageInfo>>,
  pub storage_health: Loadable<StorageHealth>,
  pub motherboard: Loadable<MotherboardInfo>,
  pub platform: Loadable<Platform>,
  pub network: Loadable<Vec<NetworkInfo>>,
  /// What the user asked for beside [`Self::memory`]: the temperature of a module
  /// when it was read. `None` before the first time.
  pub memory_details: Loadable<Option<DimmTemperature>>,
  /// The search for drives that the user asked for. `None` before the first one.
  pub drive_refresh: Loadable<Option<DrivesFound>>,
  storage_health_poll: Option<Task<()>>,
  network_poll: Option<Task<()>>,
  /// Parts being read. A part is never read twice at once, so an older answer
  /// cannot replace a newer one.
  pending: HashSet<&'static str>,
  /// Pending parts that changed after their read began, so they are read again.
  outdated: HashSet<&'static str>,
}

/// Core names a type it could not read "Unknown", which is no fact to show.
pub fn memory_type(memory: &MemoryInfo) -> Option<String> {
  let kind = &memory.memory_type;
  (!kind.is_empty() && !kind.eq_ignore_ascii_case("unknown")).then(|| kind.clone())
}

impl Inventory {
  pub fn empty() -> Self {
    Self {
      cpu: Loadable::Loading,
      memory: Loadable::Loading,
      gpus: Loadable::Loading,
      storage: Loadable::Loading,
      storage_health: Loadable::Loading,
      motherboard: Loadable::Loading,
      platform: Loadable::Loading,
      network: Loadable::Loading,
      memory_details: Loadable::Ready(None),
      drive_refresh: Loadable::Ready(None),
      storage_health_poll: None,
      network_poll: None,
      pending: HashSet::new(),
      outdated: HashSet::new(),
    }
  }

  pub fn new(cx: &mut Context<Self>) -> Self {
    let mut inventory = Self::empty();
    inventory.read(cx, Backend::cpu, "cpu", |i| &mut i.cpu);
    inventory.read(cx, Backend::memory, "memory", |i| &mut i.memory);
    inventory.read(cx, Backend::gpus, "gpus", |i| &mut i.gpus);
    inventory.read(cx, Backend::motherboard, "motherboard", |i| {
      &mut i.motherboard
    });
    inventory.read(cx, Backend::platform, "platform", |i| &mut i.platform);
    inventory.read_changing(cx);
    inventory
  }

  /// Drive temperatures are shown as current, so they are read again for as long
  /// as someone can see them.
  pub fn set_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
    if self.storage_health_poll.is_some() == visible {
      return;
    }
    if !visible {
      self.storage_health_poll = None;
      return;
    }
    self.refresh(cx);
    self.storage_health_poll = Some(repeat(Self::read_storage_health, cx));
  }

  /// The same for the network adapters.
  pub fn set_network_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
    if self.network_poll.is_some() == visible {
      return;
    }
    if visible {
      self.read_network(cx);
    }
    self.network_poll = visible.then(|| repeat(Self::read_network, cx));
  }

  /// Read again whatever can change or has failed.
  pub fn refresh(&mut self, cx: &mut Context<Self>) {
    if self.cpu.is_failed() {
      self.read(cx, Backend::cpu, "cpu", |i| &mut i.cpu);
    }
    if self.memory.is_failed() {
      self.read(cx, Backend::memory, "memory", |i| &mut i.memory);
    }
    if self.gpus.is_failed() {
      self.read(cx, Backend::gpus, "gpus", |i| &mut i.gpus);
    }
    if self.motherboard.is_failed() {
      self.read(cx, Backend::motherboard, "motherboard", |i| {
        &mut i.motherboard
      });
    }
    if self.platform.is_failed() {
      self.read(cx, Backend::platform, "platform", |i| &mut i.platform);
    }
    self.read_changing(cx);
  }

  fn read_changing(&mut self, cx: &mut Context<Self>) {
    self.read(cx, Backend::storage, "storage", |i| &mut i.storage);
    self.read_storage_health(cx);
    self.read_network(cx);
  }

  pub fn read_network(&mut self, cx: &mut Context<Self>) {
    self.read(cx, Backend::network, "network", |i| &mut i.network);
  }

  fn read_storage_health(&mut self, cx: &mut Context<Self>) {
    self.read(cx, Backend::storage_health, "storage health", |i| {
      &mut i.storage_health
    });
  }

  pub fn read_memory_details(&mut self, cx: &mut Context<Self>) {
    if matches!(self.memory_details, Loadable::Loading) {
      return;
    }
    self.memory_details = Loadable::Loading;
    let fetch = Backend::get(cx).memory_details();
    cx.spawn(async move |this, cx| {
      let result = fetch.settle().await;
      let _ = this.update(cx, |inventory, cx| {
        let temperature = result.map(|details| {
          inventory.memory = Loadable::Ready(details.memory);
          Some(details.dimm_temperature)
        });
        inventory
          .memory_details
          .settle(temperature, "memory details");
        cx.notify();
      });
    })
    .detach();
    cx.notify();
  }

  pub fn refresh_drives(&mut self, cx: &mut Context<Self>) {
    if matches!(self.drive_refresh, Loadable::Loading) {
      return;
    }
    self.drive_refresh = Loadable::Loading;
    let fetch = Backend::get(cx).refresh_drives();
    cx.spawn(async move |this, cx| {
      let result = fetch.settle().await;
      let _ = this.update(cx, |inventory, cx| {
        let at = crate::clock::local_now();
        let found = result.map(|count| Some(DrivesFound { count, at }));
        inventory.drive_refresh.settle(found, "drive refresh");
        inventory.outdated = inventory.pending.clone();
        // Also after a failure, which can have a new reason.
        inventory.read_changing(cx);
        cx.notify();
      });
    })
    .detach();
    cx.notify();
  }

  fn read<T: 'static>(
    &mut self,
    cx: &mut Context<Self>,
    start: fn(&Backend) -> Fetch<T>,
    what: &'static str,
    part: fn(&mut Self) -> &mut Loadable<T>,
  ) {
    if !self.pending.insert(what) {
      return;
    }
    let fetch = start(&Backend::get(cx));
    cx.spawn(async move |this, cx| {
      let result = fetch.settle().await;
      let _ = this.update(cx, |inventory, cx| {
        inventory.pending.remove(what);
        part(inventory).settle(result, what);
        if inventory.outdated.remove(what) {
          inventory.read(cx, start, what, part);
        }
        cx.notify();
      });
    })
    .detach();
  }

  /// Dedicated memory of `name` in GiB. Live and inventory reads identify
  /// adapters differently, so only a name that is unique can be matched.
  pub fn gpu_memory_gib(&self, name: &str) -> Option<f32> {
    let mut matches = self.gpus.ready()?.iter().filter(|gpu| gpu.name == name);
    let gpu = matches.next()?;
    if matches.next().is_some() {
      return None;
    }
    gibibytes(&gpu.memory_size_dedicated)
  }
}

fn repeat(
  read: fn(&mut Inventory, &mut Context<Inventory>),
  cx: &Context<Inventory>,
) -> Task<()> {
  cx.spawn(async move |this, cx| {
    loop {
      cx.background_executor().timer(SLOW_READ_INTERVAL).await;
      if this.update(cx, read).is_err() {
        break;
      }
    }
  })
}

/// Core reports the size as text, in MB or GB depending on the OS, or as "N/A".
pub fn gibibytes(size: &str) -> Option<f32> {
  let (value, unit) = size.split_once(' ')?;
  let value: f32 = value.parse().ok()?;
  let gibibytes = match unit {
    "GB" => value,
    "MB" => value / 1024.,
    _ => return None,
  };
  (gibibytes > 0.).then_some(gibibytes)
}

#[cfg(test)]
pub mod tests {
  use gpui::{TestAppContext, prelude::*};
  use hardviz_core::models::{
    GpuClocks, GpuPower, OptionalSensorProviderOutcomes, SensorSupport,
  };
  use tokio::runtime::Builder;

  use super::*;
  use crate::{backend::SharedBackend, views::tests::settle};

  #[gpui::test]
  fn only_what_failed_or_can_change_is_read_again(cx: &mut TestAppContext) {
    let runtime = Builder::new_current_thread().enable_time().build().unwrap();
    let (backend, _) = Backend::demo(runtime.handle().clone());
    cx.update(|cx| cx.set_global(SharedBackend(Arc::new(backend))));
    let inventory = cx.new(Inventory::new);
    let refresh = |cx: &mut TestAppContext| {
      inventory.update(cx, |inventory, cx| {
        inventory.refresh(cx);
        let mut pending = inventory.pending.iter().copied().collect::<Vec<_>>();
        pending.sort_unstable();
        pending
      })
    };
    settle(&runtime, cx);
    let changing = ["network", "storage", "storage health"];
    assert_eq!(refresh(cx), changing);

    settle(&runtime, cx);
    inventory.update(cx, |inventory, _| {
      inventory.cpu = Loadable::Failed;
      inventory.memory = Loadable::Failed;
      inventory.gpus = Loadable::Failed;
      inventory.motherboard = Loadable::Failed;
      inventory.platform = Loadable::Failed;
    });
    let failed = ["cpu", "gpus", "memory", "motherboard", "platform"];
    let mut expected = [&failed[..], &changing].concat();
    expected.sort_unstable();
    assert_eq!(refresh(cx), expected);
    settle(&runtime, cx);
    inventory.read_with(cx, |inventory, _| {
      assert!(inventory.pending.is_empty());
      assert!(inventory.cpu.ready().is_some() && inventory.platform.ready().is_some());
    });
  }

  #[gpui::test]
  fn the_icons_of_the_processes_are_read_once(cx: &mut TestAppContext) {
    let runtime = Builder::new_current_thread().enable_time().build().unwrap();
    let (backend, receiver) = Backend::demo(runtime.handle().clone());
    let backend = Arc::new(backend);
    cx.update(|cx| {
      cx.set_global(SharedBackend(Arc::clone(&backend)));
      ViewState::load(None, cx);
    });
    let live = cx.new(|cx| Live::new(receiver, cx));
    live.update(cx, |live, cx| live.set_reads(Some(Reads::Processes), cx));
    for _ in 0..3 {
      settle(&runtime, cx);
      cx.executor().advance_clock(READ_INTERVAL);
    }
    settle(&runtime, cx);
    live.read_with(cx, |live, _| {
      let has_icon = |name| {
        let mut all = live.processes.ready().unwrap().iter();
        let process = all.find(|process| process.name == name).unwrap();
        live.process_icons.of(process).is_some()
      };
      assert!(has_icon("browser.exe"));
      assert!(!has_icon("updater.exe"));
    });
    let reads = backend.reads.lock().unwrap();
    let count = |part| reads.iter().filter(|name| name.contains(part)).count();
    assert!(count("processes()") >= 3, "{reads:?}");
    assert_eq!(count("process_icons("), 1, "{reads:?}");
  }

  #[gpui::test]
  fn the_memory_of_a_gpu_is_known_only_by_a_unique_name(cx: &mut TestAppContext) {
    let runtime = Builder::new_current_thread().enable_time().build().unwrap();
    let (backend, _) = Backend::demo(runtime.handle().clone());
    cx.update(|cx| cx.set_global(SharedBackend(Arc::new(backend))));
    let inventory = cx.new(Inventory::new);
    settle(&runtime, cx);
    inventory.update(cx, |inventory, _| {
      let mut gpus = inventory.gpus.ready().unwrap()[..1].to_vec();
      gpus[0].name = "card".into();
      gpus[0].memory_size_dedicated = "8 GB".into();
      inventory.gpus = Loadable::Ready(gpus.clone());
      assert_eq!(inventory.gpu_memory_gib("card"), Some(8.));
      assert_eq!(inventory.gpu_memory_gib("other"), None);
      gpus.push(gpus[0].clone());
      inventory.gpus = Loadable::Ready(gpus);
      assert_eq!(inventory.gpu_memory_gib("card"), None);
    });
  }

  #[gpui::test]
  fn drives_are_read_again_only_while_someone_can_see_them(cx: &mut TestAppContext) {
    let runtime = Builder::new_current_thread().enable_time().build().unwrap();
    let (backend, _) = Backend::demo(runtime.handle().clone());
    cx.update(|cx| cx.set_global(SharedBackend(Arc::new(backend))));
    let inventory = cx.new(Inventory::new);
    settle(&runtime, cx);
    let reads_after = |interval, cx: &mut TestAppContext| {
      settle(&runtime, cx);
      cx.executor().advance_clock(interval);
      cx.run_until_parked();
      inventory.read_with(cx, |inventory, _| {
        inventory.pending.contains("storage health")
      })
    };
    assert!(!reads_after(SLOW_READ_INTERVAL, cx));
    inventory.update(cx, |inventory, cx| inventory.set_visible(true, cx));
    assert!(reads_after(SLOW_READ_INTERVAL, cx));
    assert!(reads_after(SLOW_READ_INTERVAL, cx));
    inventory.update(cx, |inventory, cx| inventory.set_visible(false, cx));
    assert!(!reads_after(SLOW_READ_INTERVAL, cx));
  }

  #[gpui::test]
  fn what_was_being_read_during_a_drive_refresh_is_read_again(cx: &mut TestAppContext) {
    let runtime = Builder::new_current_thread().enable_time().build().unwrap();
    let (backend, _) = Backend::demo(runtime.handle().clone());
    let backend = Arc::new(backend);
    cx.update(|cx| cx.set_global(SharedBackend(Arc::clone(&backend))));
    let inventory = cx.new(Inventory::new);
    settle(&runtime, cx);
    let volume_reads = || {
      let reads = backend.reads.lock().unwrap();
      let volumes = reads
        .iter()
        .filter(|name| name.contains("machine::storage()"));
      volumes.count()
    };
    let before = volume_reads();
    inventory.update(cx, |inventory, cx| {
      inventory.refresh_drives(cx);
      // Still pending when the refresh ends.
      inventory.pending.insert("storage");
    });
    settle(&runtime, cx);
    assert_eq!(volume_reads(), before);
    inventory.update(cx, |inventory, cx| {
      assert!(inventory.outdated.contains("storage"));
      inventory.pending.remove("storage");
      inventory.read(cx, Backend::storage, "storage", |i| &mut i.storage);
    });
    settle(&runtime, cx);
    assert_eq!(volume_reads(), before + 2);
    inventory.read_with(cx, |inventory, _| {
      assert!(inventory.pending.is_empty() && inventory.outdated.is_empty());
    });
  }

  #[test]
  fn an_unknown_memory_type_is_not_a_fact() {
    let kind = |name: &str| {
      memory_type(&MemoryInfo {
        size: "16 GB".into(),
        clock: 0,
        clock_unit: "MHz".into(),
        memory_count: 0,
        total_slots: 0,
        memory_type: name.into(),
        is_detailed: false,
      })
    };
    assert_eq!(kind("unknown"), None);
    assert_eq!(kind("Unknown"), None);
    assert_eq!(kind("DDR5").as_deref(), Some("DDR5"));
  }

  pub fn gpu(id: &str, usage: Option<f32>) -> GpuMetric {
    GpuMetric {
      gpu_id: id.into(),
      gpu_name: id.into(),
      gpu_usage: usage,
      gpu_temperature: None,
      gpu_source: "test".into(),
      gpu_dedicated_memory_usage_kb: None,
      gpu_cooler_level: None,
      gpu_clocks: GpuClocks::default(),
      gpu_clock_limits: GpuClockLimits::Unknown,
      gpu_power: GpuPower::Unknown,
    }
  }

  pub fn snapshot(gpus: Vec<GpuMetric>) -> Arc<MetricsSnapshot> {
    Arc::new(MetricsSnapshot {
      cpu_usage: 10.,
      memory_usage: 20.,
      processors_usage: Vec::new(),
      gpus,
      power_draw: PowerDraw::default(),
      cpu_power_support: SensorSupport::Unknown,
      cpu_fastest_core_clock_mhz: None,
      processes: Vec::new(),
      process_gpu_collected_seconds: 0.,
      cpu_temperature: None,
      cpu_package_thermal_status: None,
      sensor_temperatures: Vec::new(),
      motherboard_temperatures: Vec::new(),
      motherboard_fan_speeds: Vec::new(),
      motherboard_fan_support: SensorSupport::Unknown,
      super_io_identification: None,
      external_component_guidance_candidates: Vec::new(),
      optional_sensor_providers: OptionalSensorProviderOutcomes::default(),
    })
  }

  #[test]
  fn a_memory_size_is_read_in_either_unit() {
    assert_eq!(gibibytes("8192 MB"), Some(8.));
    assert_eq!(gibibytes("8.0 GB"), Some(8.));
    assert_eq!(gibibytes("0 MB"), None);
    assert_eq!(gibibytes("0 bytes"), None);
    assert_eq!(gibibytes("N/A"), None);
  }

  #[test]
  fn a_ring_is_right_aligned_and_keeps_the_last_minute() {
    let mut ring = Ring::default();
    ring.push(Some(1.));
    assert_eq!(ring.points().len(), KEPT);
    assert_eq!(ring.points()[KEPT - 1], Some(1.));
    assert_eq!(ring.points()[0], None);
    for value in 0..100 {
      ring.push(Some(value as f32));
    }
    assert_eq!(ring.points()[0], Some(100. - KEPT as f32));
    assert_eq!(ring.points()[KEPT - 1], Some(99.));
    assert_eq!(ring.latest(), Some(99.));
    ring.push(None);
    assert_eq!(ring.points()[KEPT - 1], None);
    assert_eq!(ring.latest(), None);
  }

  #[test]
  fn time_without_samples_becomes_a_gap() {
    let start = SystemTime::now();
    let after =
      |seconds| missing_samples(start, start + Duration::from_secs_f32(seconds), 0);
    assert_eq!([after(0.), after(1.), after(2.9)], [0, 0, 0]);
    assert_eq!(after(3.), 2);
    assert_eq!(after(5.2), 4);
    assert_eq!(after(36_000.), KEPT);
    // The clock was set back.
    assert_eq!(
      missing_samples(start + Duration::from_secs(60), start, 0),
      0
    );
    // The window was busy, and four more samples are waiting.
    assert_eq!(missing_samples(start, start + Duration::from_secs(5), 4), 0);
    assert_eq!(
      missing_samples(start, start + Duration::from_secs(60), 4),
      55
    );
    // It was busy for a little longer, and the last sample is late.
    let busy = start + Duration::from_millis(4_050);
    assert_eq!(missing_samples(start, busy, 2), 0);
    assert_eq!(missing_samples(start, busy, 1), 2);

    let mut live = Live::empty();
    live.apply(snapshot(vec![gpu("a", Some(50.))]));
    live.skip(4);
    live.apply(snapshot(vec![gpu("a", Some(60.))]));
    assert_eq!(live.gpus[0].core_clock.points().len(), KEPT);
    for ring in [&live.cpu, &live.memory, &live.gpus[0].usage] {
      let points = ring.points();
      assert!(points[KEPT - 1].is_some() && points[KEPT - 6].is_some());
      assert_eq!(points[KEPT - 5..KEPT - 1], [None; 4]);
    }
  }

  #[test]
  fn power_is_shown_once_a_part_reports_and_stays_when_it_falls_silent() {
    let mut power = Power::default();
    power.push(&PowerDraw::default());
    assert!(!power.is_known());
    power.push(&PowerDraw {
      cpu_watts: Some(40.),
      ..PowerDraw::default()
    });
    power.push(&PowerDraw::default());
    let points = power.cpu.as_ref().unwrap().points();
    assert_eq!(points[KEPT - 2..], [Some(40.), None]);
    assert!(power.gpu.is_none());

    let draws: [fn(&mut PowerDraw); 4] = [
      |draw| draw.cpu_watts = Some(0.),
      |draw| draw.gpu_watts = Some(0.),
      |draw| draw.ane_watts = Some(0.),
      |draw| draw.package_watts = Some(0.),
    ];
    for (index, set) in draws.iter().enumerate() {
      let mut draw = PowerDraw::default();
      set(&mut draw);
      let mut power = Power::default();
      power.push(&draw);
      assert!(power.is_known(), "part {index}");
    }
  }

  #[test]
  fn a_late_or_early_sample_does_not_make_the_chart_jump() {
    let start = Instant::now();
    let at = |seconds: f32| start + Duration::from_secs_f32(seconds);
    let mut slide = Slide::new(start);
    slide.advance(at(0.));
    let mut before = slide.ahead(at(0.));
    // Each arrival moves the newest sample by exactly one, whenever it comes.
    for arrival in [1., 2.03, 2.98, 4.] {
      let reached = slide.ahead(at(arrival));
      slide.advance(at(arrival));
      assert!((slide.ahead(at(arrival)) - reached - 1.).abs() < 0.001);
      assert!(reached < before);
      before = slide.ahead(at(arrival));
    }
  }

  #[test]
  fn a_chart_without_new_samples_stops_and_never_runs_out_on_the_left() {
    let start = Instant::now();
    let mut slide = Slide::new(start);
    slide.advance(start);
    assert_eq!(slide.ahead(start + Duration::from_secs(9)), Slide::REST);
    for _ in 0..5 {
      slide.advance(start);
    }
    // The oldest sample is still at or beyond the left edge.
    assert!(KEPT as f32 - 1. - slide.ahead(start) >= WINDOW as f32 - 1.);
  }

  #[test]
  fn a_silent_adapter_leaves_a_gap_and_is_dropped_after_three_samples() {
    let mut live = Live::empty();
    live.apply(snapshot(vec![gpu("a", Some(50.))]));
    assert!(live.gpu().unwrap().is_live());
    live.apply(snapshot(Vec::new()));
    let silent = live.gpu().unwrap();
    assert!(!silent.is_live());
    assert_eq!(silent.usage.points()[KEPT - 1], None);
    live.apply(snapshot(Vec::new()));
    live.apply(snapshot(Vec::new()));
    assert!(live.gpu().is_none());
  }

  #[test]
  fn each_clock_is_kept_and_a_missing_one_is_a_gap() {
    let clocks = |core_mhz, memory_mhz| {
      let mut metric = gpu("a", None);
      metric.gpu_clocks = GpuClocks {
        support: SensorSupport::Supported,
        core_mhz,
        memory_mhz,
      };
      snapshot(vec![metric])
    };
    let mut live = Live::empty();
    live.apply(clocks(Some(2_400), None));
    live.apply(clocks(None, None));
    live.apply(snapshot(Vec::new()));
    live.apply(clocks(Some(600), None));
    let gpu = live.gpu().unwrap();
    let core = gpu.core_clock.points();
    assert_eq!(core[KEPT - 4..], [Some(2_400.), None, None, Some(600.)]);
    assert!(gpu.core_clock.has_reading());
    assert!(!gpu.memory_clock.has_reading());
  }

  #[test]
  fn only_cards_of_the_same_name_are_numbered() {
    let mut live = Live::empty();
    live.apply(snapshot(vec![
      gpu("a", None),
      gpu("b", None),
      gpu("c", None),
    ]));
    live.gpus[0].latest.gpu_name = "twin".into();
    live.gpus[2].latest.gpu_name = "twin".into();
    let numbers = [0, 1, 2, 3].map(|index| live.gpu_number(index));
    assert_eq!(numbers, [Some(1), None, Some(2), None]);
  }

  #[test]
  fn only_a_gpu_with_usage_has_a_usage_source() {
    let mut live = Live::empty();
    live.apply(snapshot(vec![gpu("a", None), gpu("b", Some(1.))]));
    let sources = live.usage_sources();
    assert_eq!(sources[0], ("a".to_owned(), None));
    assert_eq!(sources[1], ("b".to_owned(), Some("test".to_owned())));
  }

  #[test]
  fn any_reading_makes_an_adapter_live() {
    let mut metric = gpu("a", None);
    assert!(!has_reading(&metric));
    metric.gpu_clock_limits = GpuClockLimits::Unsupported;
    assert!(!has_reading(&metric));
    metric.gpu_clock_limits = GpuClockLimits::Reported(Vec::new());
    assert!(has_reading(&metric));
    let set: [fn(&mut GpuMetric); 6] = [
      |gpu| gpu.gpu_usage = Some(0.),
      |gpu| gpu.gpu_temperature = Some(0.),
      |gpu| gpu.gpu_cooler_level = Some(0),
      |gpu| gpu.gpu_dedicated_memory_usage_kb = Some(0.),
      |gpu| gpu.gpu_clocks.core_mhz = Some(0),
      |gpu| gpu.gpu_clocks.memory_mhz = Some(0),
    ];
    for (index, set) in set.iter().enumerate() {
      let mut metric = gpu("a", None);
      set(&mut metric);
      assert!(has_reading(&metric), "reading {index}");
    }
  }

  #[test]
  fn the_first_adapter_with_a_reading_is_chosen_until_the_user_picks() {
    let mut live = Live::empty();
    live.apply(snapshot(vec![gpu("silent", None), gpu("busy", Some(5.))]));
    assert_eq!(live.gpu().unwrap().latest.gpu_id, "busy");
    live.selected_gpu = Some("silent".into());
    assert_eq!(live.gpu().unwrap().latest.gpu_id, "silent");
    assert!(!live.gpu().unwrap().is_live());
    // A picked adapter that went away does not leave the card empty.
    live.selected_gpu = Some("gone".into());
    assert_eq!(live.gpu().unwrap().latest.gpu_id, "busy");
  }
}
