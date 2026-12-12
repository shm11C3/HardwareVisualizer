use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// The sysfs mount [`pci_runtime_suspended`] reads. The other entries take
/// the sysfs root, so tests and captured trees can stand in for it.
const SYSFS: &str = "/sys";

/// `class/drm/card{N}/device` under the sysfs root `sys`: the card's link to
/// its PCI device directory.
fn card_device(sys: &Path, card_id: impl std::fmt::Display) -> PathBuf {
  sys.join(format!("class/drm/card{card_id}/device"))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GpuVendor {
  Nvidia,
  Amd,
  Intel,
  Unknown,
}
#[derive(Debug, Clone)]
pub struct CardInfo {
  pub id: u32,
  pub vendor_id: String,
}

/// Read the vendor id of `card0` to `card9` in `class/drm/` under the sysfs
/// root `sys`.
pub(crate) async fn get_card_ids_at(sys: &Path) -> Result<Vec<CardInfo>, String> {
  use tokio::task::JoinSet;

  let mut join_set = JoinSet::new();

  for card_id in 0..=9 {
    let vendor_path = card_device(sys, card_id).join("vendor");
    if vendor_path.exists() {
      join_set.spawn(async move {
        match tokio::fs::read_to_string(&vendor_path).await {
          Ok(content) => Ok(CardInfo {
            id: card_id,
            vendor_id: content.trim().to_string(),
          }),
          Err(e) => Err(format!("Failed to read vendor for card{card_id}: {e}")),
        }
      });
    }
  }

  let mut cards = Vec::new();
  while let Some(res) = join_set.join_next().await {
    match res {
      Ok(Ok(card)) => cards.push(card),
      Ok(Err(e)) => return Err(e),
      Err(e) => return Err(format!("Join error: {e}")),
    }
  }

  cards.sort_by_key(|c| c.id);
  Ok(cards)
}

pub(crate) async fn get_amd_gpu_usage_at(
  sys: &Path,
  card_id: u32,
) -> Result<f64, String> {
  let path = card_device(sys, card_id).join("gpu_busy_percent");
  let content = tokio::fs::read_to_string(&path)
    .await
    .map_err(|e| format!("Failed to read AMD gpu_busy_percent: {e}"))?;

  let percent = content
    .trim()
    .parse::<f32>()
    .map_err(|e| format!("Failed to parse gpu_busy_percent: {e}"))?;

  Ok((percent / 100.0).into())
}

fn parse_percent_field(line: &str, key: &str) -> Option<f64> {
  let rest = line.split_once(key)?.1;
  let value_str = rest.split_once(':')?.1;
  let value = value_str
    .trim()
    .trim_end_matches([',', '}'])
    .trim()
    .parse::<f64>()
    .ok()?;
  value.is_finite().then_some(value / 100.0)
}

/// Incremental line parser for `intel_gpu_top -J` stdout.
///
/// Accepts both nested engine objects emitted by current `igt-gpu-tools`
/// (`"Render/3D/0": { "busy": 12.5, ... }`, ignoring non-render engines such as
/// `Blitter` or `Video`) and legacy flat `"render busy": 42.5,` lines.
#[derive(Default)]
struct IntelGpuTopParser {
  render_engine_brace_depth: usize,
}

impl IntelGpuTopParser {
  fn feed_line(&mut self, line: &str) -> Option<f64> {
    let trimmed = line.trim();
    if let Some(usage) = parse_percent_field(trimmed, "\"render busy\"") {
      return Some(usage);
    }

    if self.render_engine_brace_depth == 0 {
      if trimmed.starts_with("\"Render/3D") && trimmed.contains('{') {
        let opens = trimmed.bytes().filter(|&b| b == b'{').count();
        let closes = trimmed.bytes().filter(|&b| b == b'}').count();
        self.render_engine_brace_depth = opens.saturating_sub(closes);
        if let Some(usage) = parse_percent_field(trimmed, "\"busy\"") {
          return Some(usage);
        }
      }
      return None;
    }

    let usage = parse_percent_field(trimmed, "\"busy\"");
    let opens = trimmed.bytes().filter(|&b| b == b'{').count();
    let closes = trimmed.bytes().filter(|&b| b == b'}').count();
    self.render_engine_brace_depth = self
      .render_engine_brace_depth
      .saturating_add(opens)
      .saturating_sub(closes);
    usage
  }
}

/// Return the latest render-engine busy ratio from a long-running
/// `intel_gpu_top`, starting it on the first request.
///
/// Starting `intel_gpu_top` for every collector tick and waiting (up to
/// 2.5 s) for its first sample held the GPU sample of each tick until that
/// process had produced one, once per Intel card. A single process
/// streaming one sample a second answers every request at once.
pub async fn get_intel_gpu_usage() -> Result<f64, String> {
  INTEL_GPU_TOP.reading(|| {
    Command::new("intel_gpu_top")
      .args(["-J", "-s", "1000"])
      .stdin(Stdio::null())
      .stdout(Stdio::piped())
      .stderr(Stdio::null())
      .spawn()
  })
}

/// A reading older than this is not reported. `intel_gpu_top` writes one
/// every second.
const INTEL_GPU_TOP_STALE_AFTER: Duration = Duration::from_secs(3);
/// `intel_gpu_top` is stopped once nothing has asked for a reading for this
/// long, such as when no Intel GPU is being sampled any more.
const INTEL_GPU_TOP_IDLE_TIMEOUT: Duration = Duration::from_secs(10);
/// `intel_gpu_top` is stopped, and treated as failed, when it has produced
/// no reading for this long since it started or since its last reading.
const INTEL_GPU_TOP_STALL_TIMEOUT: Duration = Duration::from_secs(5);
/// After `intel_gpu_top` fails to start, exits by itself or stalls (not
/// installed, no access to the perf counters), it is not started again for
/// this long.
const INTEL_GPU_TOP_RETRY_INTERVAL: Duration = Duration::from_secs(30);
/// How often the running process is checked against the timeouts.
const INTEL_GPU_TOP_SUPERVISE_INTERVAL: Duration = Duration::from_millis(250);

static INTEL_GPU_TOP: StreamingUsageMonitor =
  StreamingUsageMonitor::new(MonitorTimeouts {
    stale_after: INTEL_GPU_TOP_STALE_AFTER,
    idle: INTEL_GPU_TOP_IDLE_TIMEOUT,
    stall: INTEL_GPU_TOP_STALL_TIMEOUT,
    retry: INTEL_GPU_TOP_RETRY_INTERVAL,
    supervise: INTEL_GPU_TOP_SUPERVISE_INTERVAL,
  });

struct MonitorTimeouts {
  stale_after: Duration,
  idle: Duration,
  stall: Duration,
  retry: Duration,
  supervise: Duration,
}

struct StreamingUsageMonitor {
  state: Mutex<MonitorState>,
  timeouts: MonitorTimeouts,
}

struct MonitorState {
  running: bool,
  /// Incremented for each process, so a reader still draining the output
  /// of a stopped process cannot record into a later one's state.
  generation: u64,
  retry_after: Option<Instant>,
  last_request: Option<Instant>,
  latest: Option<(f64, Instant)>,
}

/// Why the supervisor stopped the process.
enum Stop {
  /// Nothing asked for a reading for [`MonitorTimeouts::idle`].
  Idle,
  /// The process exited, could not be polled, or stalled.
  Failed,
}

impl StreamingUsageMonitor {
  const fn new(timeouts: MonitorTimeouts) -> Self {
    Self {
      state: Mutex::new(MonitorState {
        running: false,
        generation: 0,
        retry_after: None,
        last_request: None,
        latest: None,
      }),
      timeouts,
    }
  }

  fn lock(&self) -> MutexGuard<'_, MonitorState> {
    self.state.lock().unwrap_or_else(PoisonError::into_inner)
  }

  fn reading(
    &'static self,
    spawn: impl FnOnce() -> std::io::Result<Child> + Send + 'static,
  ) -> Result<f64, String> {
    let now = Instant::now();
    let mut state = self.lock();
    state.last_request = Some(now);
    if !state.running && state.retry_after.is_none_or(|retry| now >= retry) {
      state.running = true;
      state.generation += 1;
      state.latest = None;
      let generation = state.generation;
      std::thread::Builder::new()
        .name("intel-gpu-top".into())
        .spawn(move || self.run(generation, spawn))
        .map_err(|e| {
          state.running = false;
          format!("Failed to start the intel_gpu_top reader: {e}")
        })?;
    }
    match state.latest {
      Some((usage, at)) if now.duration_since(at) <= self.timeouts.stale_after => {
        Ok(usage)
      }
      _ => Err("No current intel_gpu_top reading".to_string()),
    }
  }

  fn run(&'static self, generation: u64, spawn: impl FnOnce() -> std::io::Result<Child>) {
    let stop = match spawn() {
      Ok(mut child) => {
        // The reader blocks on the pipe, so it runs apart from the
        // timeouts; killing the process ends its output and the reader.
        let reader = child.stdout.take().map(|stdout| {
          std::thread::Builder::new()
            .name("intel-gpu-top-reader".into())
            .spawn(move || self.stream(generation, stdout))
        });
        let stop = match reader {
          Some(Ok(_)) => self.supervise(&mut child),
          _ => Stop::Failed,
        };
        let _ = child.kill();
        let _ = child.wait();
        stop
      }
      Err(_) => Stop::Failed,
    };
    let mut state = self.lock();
    state.running = false;
    state.latest = None;
    if matches!(stop, Stop::Failed) {
      state.retry_after = Some(Instant::now() + self.timeouts.retry);
    }
  }

  /// Wait until the process exits, nothing has asked for a reading for
  /// [`MonitorTimeouts::idle`], or no reading has arrived for
  /// [`MonitorTimeouts::stall`].
  fn supervise(&self, child: &mut Child) -> Stop {
    let started = Instant::now();
    loop {
      std::thread::sleep(self.timeouts.supervise);
      if !matches!(child.try_wait(), Ok(None)) {
        return Stop::Failed;
      }
      let now = Instant::now();
      let state = self.lock();
      if state
        .last_request
        .is_none_or(|request| now.duration_since(request) > self.timeouts.idle)
      {
        return Stop::Idle;
      }
      let last_reading = state.latest.map_or(started, |(_, at)| at);
      if now.duration_since(last_reading) > self.timeouts.stall {
        return Stop::Failed;
      }
    }
  }

  /// Record each reading until the output ends.
  fn stream(&self, generation: u64, stdout: impl std::io::Read) {
    let mut parser = IntelGpuTopParser::default();
    for line in BufReader::new(stdout).lines() {
      let Ok(line) = line else { return };
      let Some(usage) = parser.feed_line(&line) else {
        continue;
      };
      let mut state = self.lock();
      if state.generation != generation || !state.running {
        return;
      }
      state.latest = Some((usage, Instant::now()));
    }
  }
}

fn parse_drm_card_id(name: &str) -> Option<u8> {
  let suffix = name.strip_prefix("card")?;
  if suffix.is_empty() || !suffix.bytes().all(|b| b.is_ascii_digit()) {
    return None;
  }
  suffix.parse::<u8>().ok()
}

/// Enumerate all `card*` in `class/drm/` under the sysfs root `sys` and
/// return card IDs
pub(crate) fn get_all_card_ids_at(sys: &Path) -> Vec<u8> {
  let mut ids = vec![];

  if let Ok(entries) = fs::read_dir(sys.join("class/drm")) {
    for entry in entries.flatten() {
      if let Some(name) = entry.file_name().to_str()
        && let Some(id) = parse_drm_card_id(name)
      {
        ids.push(id);
      }
    }
  }

  ids.sort();
  ids
}

pub(crate) fn read_vram_total_bytes_at(sys: &Path, card_id: u8) -> Option<u64> {
  let path = card_device(sys, card_id).join("mem_info_vram_total");
  fs::read_to_string(path).ok()?.trim().parse::<u64>().ok()
}

pub(crate) fn detect_gpu_vendor_at(sys: &Path, card_id: u8) -> GpuVendor {
  match fs::read_to_string(card_device(sys, card_id).join("vendor")) {
    Ok(vendor_id) => match vendor_id.trim() {
      "0x10de" => GpuVendor::Nvidia, // NVIDIA
      "0x1002" => GpuVendor::Amd,    // AMD
      "0x8086" => GpuVendor::Intel,  // Intel
      _ => GpuVendor::Unknown,
    },
    Err(_) => GpuVendor::Unknown,
  }
}

/// Read a DRM card's full PCI address, including its domain, from its device link.
pub(crate) fn get_card_pci_address_at(sys: &Path, card_id: u8) -> Option<String> {
  let link = fs::read_link(card_device(sys, card_id)).ok()?;
  parse_pci_address_from_device_link(link.to_str()?).map(str::to_ascii_lowercase)
}

/// Query the OS runtime state for a validated full PCI address.
pub(crate) fn pci_runtime_suspended(address: &str) -> bool {
  pci_runtime_suspended_at(Path::new(SYSFS), address)
}

pub(crate) fn pci_runtime_suspended_at(sys: &Path, address: &str) -> bool {
  let status = sys
    .join("bus/pci/devices")
    .join(address)
    .join("power/runtime_status");
  fs::read_to_string(status).is_ok_and(|status| runtime_suspended(&status))
}

fn runtime_suspended(status: &str) -> bool {
  matches!(status.trim(), "suspended" | "suspending")
}

pub(crate) fn parse_pci_address_from_device_link(symlink_target: &str) -> Option<&str> {
  let segment = symlink_target.rsplit('/').next()?;
  let (domain, bdf) = segment.split_once(':')?;
  let (bus, devfn) = bdf.split_once(':')?;
  let (device, function) = devfn.split_once('.')?;
  if !(4..=8).contains(&domain.len())
    || bus.len() != 2
    || device.len() != 2
    || function.len() != 1
    || ![domain, bus, device, function]
      .iter()
      .all(|field| field.bytes().all(|byte| byte.is_ascii_hexdigit()))
    || u8::from_str_radix(device, 16).ok()? > 31
    || u8::from_str_radix(function, 16).ok()? > 7
  {
    return None;
  }

  Some(segment)
}

/// A temporary sysfs root with DRM cards bound to PCI devices.
///
/// Synthetic, not a dump from a real system. The layout follows the
/// kernel's sysfs ABI: `class/drm/card{N}` and `bus/pci/devices/{address}`
/// are relative links into `devices/pci{domain}:{bus}/...`
/// (Documentation/ABI/testing/sysfs-bus-pci), `card{N}/device` is a relative
/// link to the parent PCI function, connectors and render nodes sit beside
/// the cards in `class/drm`, and `power/runtime_status` follows
/// Documentation/ABI/testing/sysfs-devices-power.
#[cfg(test)]
pub(crate) mod test_sysfs {
  use std::fs;
  use std::os::unix::fs::symlink;
  use std::path::{Path, PathBuf};

  use tempfile::TempDir;

  pub(crate) const INTEL: &str = "0x8086";
  pub(crate) const AMD: &str = "0x1002";
  pub(crate) const NVIDIA: &str = "0x10de";
  /// ASPEED, the BMC display controller on many server boards.
  pub(crate) const ASPEED: &str = "0x1a03";

  pub(crate) struct SysfsTree {
    _directory: TempDir,
    pub(crate) sys: PathBuf,
  }

  impl SysfsTree {
    pub(crate) fn new() -> Self {
      let directory = TempDir::new().unwrap();
      let sys = directory.path().canonicalize().unwrap();
      fs::create_dir_all(sys.join("class/drm")).unwrap();
      fs::create_dir_all(sys.join("bus/pci/devices")).unwrap();
      fs::write(sys.join("class/drm/version"), "drm 1.1.0 20060810\n").unwrap();
      Self {
        _directory: directory,
        sys,
      }
    }

    /// Add the PCI function at `devices/{path}` with its vendor id and
    /// `power/runtime_status`, and link it from `bus/pci/devices`. The last
    /// element of `path` is its full address; the ones before are the root
    /// bus and any bridges above it.
    pub(crate) fn add_pci_function(
      &self,
      path: &[&str],
      vendor: &str,
      runtime_status: &str,
    ) -> PathBuf {
      let relative = Path::new("devices").join(path.iter().collect::<PathBuf>());
      let device = self.sys.join(&relative);
      fs::create_dir_all(device.join("power")).unwrap();
      write_attribute(&device, "vendor", vendor);
      write_attribute(&device, "power/runtime_status", runtime_status);
      let address = path.last().unwrap();
      symlink(
        Path::new("../../..").join(&relative),
        self.sys.join("bus/pci/devices").join(address),
      )
      .unwrap();
      device
    }

    /// Add DRM card `card_id` bound to the PCI function `device`, with a
    /// connector and a render node beside it in `class/drm`.
    pub(crate) fn add_card(&self, card_id: u8, device: &Path) {
      let card_name = format!("card{card_id}");
      let card = device.join("drm").join(&card_name);
      let connector = card.join(format!("{card_name}-DP-1"));
      let render = device
        .join("drm")
        .join(format!("renderD{}", 128 + u32::from(card_id)));
      fs::create_dir_all(&connector).unwrap();
      fs::create_dir_all(&render).unwrap();
      let address = device.file_name().unwrap();
      symlink(Path::new("../../..").join(address), card.join("device")).unwrap();
      for node in [&card, &connector, &render] {
        let relative = node.strip_prefix(&self.sys).unwrap();
        symlink(
          Path::new("../..").join(relative),
          self.sys.join("class/drm").join(node.file_name().unwrap()),
        )
        .unwrap();
      }
    }

    /// Bind the PCI function `device` to `driver`: the driver's link to the
    /// function and the function's `driver` link, both relative.
    pub(crate) fn bind_driver(&self, device: &Path, driver: &str) {
      let driver_directory = self.sys.join("bus/pci/drivers").join(driver);
      fs::create_dir_all(&driver_directory).unwrap();
      self.relative_symlink(device, &driver_directory.join(device.file_name().unwrap()));
      self.relative_symlink(&driver_directory, &device.join("driver"));
    }

    /// Link `link` to `target`, both under the root, through a relative path.
    fn relative_symlink(&self, target: &Path, link: &Path) {
      let link_directory = link.parent().unwrap().strip_prefix(&self.sys).unwrap();
      let up: PathBuf = link_directory.components().map(|_| "..").collect();
      symlink(up.join(target.strip_prefix(&self.sys).unwrap()), link).unwrap();
    }
  }

  pub(crate) fn write_attribute(device: &Path, name: &str, value: &str) {
    fs::write(device.join(name), format!("{value}\n")).unwrap();
  }
}

#[cfg(test)]
mod tests {
  use super::test_sysfs::*;
  use super::*;
  use std::sync::atomic::{AtomicUsize, Ordering};

  /// Intel iGPU, AMD dGPU behind a root port, NVIDIA dGPU in PCI domain
  /// 0001 and runtime-suspended, and an ASPEED BMC display, created out of
  /// card order.
  fn mixed_vendor_tree() -> SysfsTree {
    let tree = SysfsTree::new();
    let nvidia = tree.add_pci_function(
      &["pci0001:00", "0001:00:00.0", "0001:01:00.0"],
      NVIDIA,
      "suspended",
    );
    tree.add_card(2, &nvidia);
    let intel = tree.add_pci_function(&["pci0000:00", "0000:00:02.0"], INTEL, "active");
    tree.add_card(0, &intel);
    let amd = tree.add_pci_function(
      &["pci0000:00", "0000:00:01.1", "0000:03:00.0"],
      AMD,
      "active",
    );
    write_attribute(&amd, "gpu_busy_percent", "17");
    write_attribute(&amd, "mem_info_vram_total", "25753026560");
    tree.add_card(1, &amd);
    let aspeed = tree.add_pci_function(
      &["pci0000:00", "0000:00:1c.0", "0000:05:00.0", "0000:06:00.0"],
      ASPEED,
      "active",
    );
    tree.add_card(3, &aspeed);
    tree
  }

  #[test]
  fn every_card_is_listed_in_order_without_connectors_or_render_nodes() {
    let tree = mixed_vendor_tree();
    assert_eq!(get_all_card_ids_at(&tree.sys), [0, 1, 2, 3]);
    assert!(get_all_card_ids_at(&tree.sys.join("missing")).is_empty());
  }

  #[tokio::test]
  async fn card_ids_carry_each_cards_pci_vendor_id() {
    let tree = mixed_vendor_tree();
    let cards = get_card_ids_at(&tree.sys).await.unwrap();
    let cards: Vec<_> = cards
      .iter()
      .map(|card| (card.id, card.vendor_id.as_str()))
      .collect();
    assert_eq!(cards, [(0, INTEL), (1, AMD), (2, NVIDIA), (3, ASPEED)]);
    assert!(
      get_card_ids_at(&SysfsTree::new().sys)
        .await
        .unwrap()
        .is_empty()
    );
  }

  #[test]
  fn the_vendor_id_selects_the_gpu_vendor() {
    let tree = mixed_vendor_tree();
    let vendors: Vec<_> = (0..=4)
      .map(|card_id| detect_gpu_vendor_at(&tree.sys, card_id))
      .collect();
    assert_eq!(
      vendors,
      [
        GpuVendor::Intel,
        GpuVendor::Amd,
        GpuVendor::Nvidia,
        GpuVendor::Unknown,
        // card4 does not exist.
        GpuVendor::Unknown,
      ]
    );
  }

  #[test]
  fn each_card_resolves_its_full_pci_address_through_its_device_link() {
    let tree = mixed_vendor_tree();
    let addresses: Vec<_> = (0..=4)
      .map(|card_id| get_card_pci_address_at(&tree.sys, card_id))
      .collect();
    assert_eq!(
      addresses,
      [
        Some("0000:00:02.0".to_string()),
        Some("0000:03:00.0".to_string()),
        Some("0001:01:00.0".to_string()),
        Some("0000:06:00.0".to_string()),
        None,
      ]
    );
  }

  #[tokio::test]
  async fn amd_usage_and_vram_come_from_the_cards_amdgpu_attributes() {
    let tree = mixed_vendor_tree();
    let usage = get_amd_gpu_usage_at(&tree.sys, 1).await.unwrap();
    assert!((usage - 0.17).abs() < 1e-6, "{usage}");
    assert_eq!(read_vram_total_bytes_at(&tree.sys, 1), Some(25_753_026_560));
  }

  #[tokio::test]
  async fn a_card_without_amdgpu_attributes_has_no_usage_or_vram() {
    let tree = mixed_vendor_tree();
    let amd_without_attributes = tree.add_pci_function(
      &["pci0000:00", "0000:00:08.1", "0000:0a:00.0"],
      AMD,
      "active",
    );
    tree.add_card(4, &amd_without_attributes);
    // card9 does not exist.
    for card_id in [0u8, 2, 4, 9] {
      assert!(
        get_amd_gpu_usage_at(&tree.sys, u32::from(card_id))
          .await
          .is_err()
      );
      assert_eq!(read_vram_total_bytes_at(&tree.sys, card_id), None);
    }
  }

  #[test]
  fn only_a_suspended_pci_function_reports_runtime_suspension() {
    let tree = mixed_vendor_tree();
    assert!(pci_runtime_suspended_at(&tree.sys, "0001:01:00.0"));
    assert!(!pci_runtime_suspended_at(&tree.sys, "0000:00:02.0"));
    assert!(!pci_runtime_suspended_at(&tree.sys, "0000:03:00.0"));
    // No such function.
    assert!(!pci_runtime_suspended_at(&tree.sys, "0000:07:00.0"));
  }

  #[test]
  fn runtime_status_only_skips_confirmed_suspend_states() {
    for status in ["suspended\n", "suspending"] {
      assert!(runtime_suspended(status));
    }
    for status in ["active", "resuming", "unsupported", "error", ""] {
      assert!(!runtime_suspended(status));
    }
  }

  #[test]
  fn parse_bdf_standard_pci_address() {
    assert_eq!(
      parse_pci_address_from_device_link("../../0000:03:00.0"),
      Some("0000:03:00.0")
    );
  }

  #[test]
  fn parse_bdf_different_domain() {
    assert_eq!(
      parse_pci_address_from_device_link("../../0001:0a:00.0"),
      Some("0001:0a:00.0")
    );
  }

  #[test]
  fn parse_bdf_non_zero_function() {
    assert_eq!(
      parse_pci_address_from_device_link("../../0000:06:00.1"),
      Some("0000:06:00.1")
    );
  }

  #[test]
  fn parse_bdf_absolute_path() {
    assert_eq!(
      parse_pci_address_from_device_link(
        "/sys/devices/pci0000:00/0000:00:08.1/0000:0a:00.0"
      ),
      Some("0000:0a:00.0")
    );
  }

  #[test]
  fn parse_bdf_empty_string() {
    assert!(parse_pci_address_from_device_link("").is_none());
  }

  #[test]
  fn parse_bdf_invalid_format() {
    assert!(parse_pci_address_from_device_link("../../invalid").is_none());
  }

  #[test]
  fn vendor_lookup_keeps_domain_and_function_and_checks_slot_bounds() {
    assert_eq!(
      parse_pci_address_from_device_link("../../ffff:ff:1f.7"),
      Some("ffff:ff:1f.7")
    );
    assert_eq!(
      parse_pci_address_from_device_link("../../0001:03:00.1"),
      Some("0001:03:00.1")
    );
    for link in [
      "../../0000:01:20.0",
      "../../0000:01:00.8",
      "../../0000:gg:00.0",
      "../../01:00.0",
      "../../+000:01:00.0",
      "../../000000000:01:00.0",
      "../../0000:01:00.00",
      "../../0000:01:00.0:other",
    ] {
      assert_eq!(parse_pci_address_from_device_link(link), None, "{link}");
    }
  }

  #[test]
  fn parse_intel_gpu_top_extracts_render_busy_ratio() {
    let mut flat = IntelGpuTopParser::default();
    assert_eq!(flat.feed_line(r#"  "blitter busy": 10.0,"#), None);
    let ratio = flat
      .feed_line(r#"  "render busy": 42.5,"#)
      .expect("flat render busy line should parse");
    assert!((ratio - 0.425).abs() < 1e-9);

    let nested_json = r#"{
  "engines": {
    "Blitter/0": {
      "busy": 88.0,
      "sema": 0.0,
      "wait": 0.0,
      "unit": "%"
    },
    "Video/0": {
      "busy": 55.0,
      "unit": "%"
    },
    "Render/3D/0": {
      "busy": 12.5,
      "sema": 0.0,
      "wait": 0.0,
      "unit": "%"
    }
  }
}"#;
    let mut nested = IntelGpuTopParser::default();
    let parsed = nested_json.lines().find_map(|line| nested.feed_line(line));
    let nested_ratio = parsed.expect("nested Render/3D busy should parse");
    assert!((nested_ratio - 0.125).abs() < 1e-9);
  }

  fn fake_intel_gpu_top(script: &'static str) -> std::io::Result<Child> {
    Command::new("sh")
      .args(["-c", script])
      .stdin(Stdio::null())
      .stdout(Stdio::piped())
      .stderr(Stdio::null())
      .spawn()
  }

  const fn test_monitor() -> StreamingUsageMonitor {
    StreamingUsageMonitor::new(MonitorTimeouts {
      stale_after: Duration::from_secs(3),
      idle: Duration::from_millis(500),
      stall: Duration::from_millis(500),
      retry: Duration::from_secs(30),
      supervise: Duration::from_millis(20),
    })
  }

  fn wait_for(mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !done() {
      assert!(Instant::now() < deadline, "timed out");
      std::thread::sleep(Duration::from_millis(10));
    }
  }

  #[test]
  fn streaming_intel_gpu_top_answers_from_its_latest_sample_without_waiting() {
    static MONITOR: StreamingUsageMonitor = test_monitor();
    static SPAWNS: AtomicUsize = AtomicUsize::new(0);
    let spawn = || {
      SPAWNS.fetch_add(1, Ordering::SeqCst);
      fake_intel_gpu_top(r#"while :; do echo '"render busy": 42.5,'; sleep 0.1; done"#)
    };

    let started = Instant::now();
    assert!(MONITOR.reading(spawn).is_err(), "no sample yet");
    assert!(started.elapsed() < Duration::from_millis(500));

    wait_for(|| MONITOR.reading(spawn).is_ok());
    let ratio = MONITOR.reading(spawn).unwrap();
    assert!((ratio - 0.425).abs() < 1e-9);
    assert_eq!(
      SPAWNS.load(Ordering::SeqCst),
      1,
      "one process serves every request"
    );
  }

  #[test]
  fn a_silent_intel_gpu_top_is_stopped_and_not_restarted_at_once() {
    static MONITOR: StreamingUsageMonitor = test_monitor();
    static SPAWNS: AtomicUsize = AtomicUsize::new(0);
    let spawn = || {
      SPAWNS.fetch_add(1, Ordering::SeqCst);
      fake_intel_gpu_top("echo 'no reading here'; exec sleep 30")
    };

    assert!(MONITOR.reading(spawn).is_err());
    wait_for(|| {
      // Requests keep arriving, so only the stall timeout can stop it.
      let _ = MONITOR.reading(spawn);
      !MONITOR.lock().running
    });
    assert!(MONITOR.lock().retry_after.is_some());
    assert!(MONITOR.reading(spawn).is_err());
    assert_eq!(SPAWNS.load(Ordering::SeqCst), 1);
  }

  #[test]
  fn an_unrequested_intel_gpu_top_is_stopped_without_a_retry_delay() {
    static MONITOR: StreamingUsageMonitor = test_monitor();
    let spawn = || fake_intel_gpu_top("exec sleep 30");

    assert!(MONITOR.reading(spawn).is_err());
    wait_for(|| !MONITOR.lock().running);
    assert!(MONITOR.lock().retry_after.is_none());
  }

  #[test]
  fn a_failed_intel_gpu_top_is_not_restarted_on_every_request() {
    static MONITOR: StreamingUsageMonitor = test_monitor();
    static SPAWNS: AtomicUsize = AtomicUsize::new(0);
    let spawn = || {
      SPAWNS.fetch_add(1, Ordering::SeqCst);
      fake_intel_gpu_top("exit 1")
    };

    assert!(MONITOR.reading(spawn).is_err());
    wait_for(|| !MONITOR.lock().running);
    for _ in 0..3 {
      assert!(MONITOR.reading(spawn).is_err());
    }
    assert_eq!(SPAWNS.load(Ordering::SeqCst), 1);
  }

  #[test]
  fn parse_drm_card_id_matches_only_numeric_card_names() {
    assert_eq!(parse_drm_card_id("card0"), Some(0));
    assert_eq!(parse_drm_card_id("card12"), Some(12));
    assert_eq!(parse_drm_card_id("card0-DP-1"), None);
    assert_eq!(parse_drm_card_id("card"), None);
    assert_eq!(parse_drm_card_id("renderD128"), None);
  }
}
