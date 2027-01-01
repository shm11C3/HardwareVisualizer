use std::collections::HashMap;
use std::future::Future;
use std::path::{Path, PathBuf};

use crate::enums::error::PlatformError;
use crate::models::{self, GpuClockLimits, GpuClocks, GpuPower};
use crate::providers::drm_sys::{self, GpuVendor};
use crate::providers::nvml_provider::{self, NvidiaReadings, NvmlNotInstalled};
use crate::providers::{hwmon, lspci};

/// The sysfs mount the public entries read. Each passes it to an `_at`
/// function that takes the sysfs root, so tests and captured trees can
/// stand in for it.
const SYSFS: &str = "/sys";

/// The GPU sources other than sysfs: `lspci`, `intel_gpu_top` and NVML.
/// The public entries use [`SystemGpuTools`]; tests stand in recorded output.
trait GpuTools: Clone + Send + Sync + 'static {
  /// Run `lspci -vmm -D` and return its output.
  fn lspci_output(&self) -> Option<String>;
  /// The `lspci -vmm -D` output, reused across samples.
  fn cached_lspci_output(&self) -> impl Future<Output = Option<&str>> + Send;
  /// The render-engine busy ratio from `intel_gpu_top`.
  fn intel_gpu_usage(&self) -> impl Future<Output = Result<f64, String>> + Send;
  /// NVML readings by PCI address, as [`nvml_provider::sample`] returns them.
  fn nvidia_readings(
    &self,
    pci_addresses: Vec<String>,
    pci_only_addresses: &[String],
  ) -> impl Future<Output = Result<HashMap<String, NvidiaReadings>, NvmlNotInstalled>> + Send;
}

#[derive(Clone, Copy)]
struct SystemGpuTools;

impl GpuTools for SystemGpuTools {
  fn lspci_output(&self) -> Option<String> {
    lspci::get_lspci_vmm_output()
  }

  async fn cached_lspci_output(&self) -> Option<&str> {
    lspci_output_cached().await
  }

  async fn intel_gpu_usage(&self) -> Result<f64, String> {
    drm_sys::get_intel_gpu_usage().await
  }

  async fn nvidia_readings(
    &self,
    pci_addresses: Vec<String>,
    pci_only_addresses: &[String],
  ) -> Result<HashMap<String, NvidiaReadings>, NvmlNotInstalled> {
    nvml_provider::sample(pci_addresses, pci_only_addresses).await
  }
}

/// Run a synchronous read on the blocking pool. A sysfs attribute read
/// waits for the driver's handler (amdgpu answers a hwmon temperature read
/// from its power-management firmware), and `lspci` is a child process the
/// caller waits for. Run on a runtime worker, they also held up the tasks
/// queued on that worker (#1937). Returns `None` only when the runtime is
/// shutting down; a panic in `read` is raised again here.
async fn off_runtime<T: Send + 'static>(
  read: impl FnOnce() -> T + Send + 'static,
) -> Option<T> {
  match tokio::task::spawn_blocking(read).await {
    Ok(value) => Some(value),
    Err(error) if error.is_panic() => std::panic::resume_unwind(error.into_panic()),
    // Only a runtime shutting down cancels a blocking task.
    Err(_) => None,
  }
}

/// The error a read reports when the runtime shut down before it ran.
fn runtime_shut_down() -> PlatformError {
  PlatformError::unavailable("The runtime shut down before the GPU read ran")
}

pub async fn get_gpu_usage() -> Result<(f32, String), PlatformError> {
  get_gpu_usage_at(Path::new(SYSFS), &SystemGpuTools).await
}

async fn get_gpu_usage_at(
  sys: &Path,
  tools: &impl GpuTools,
) -> Result<(f32, String), PlatformError> {
  let cards = drm_sys::get_card_ids_at(sys)
    .await
    .map_err(PlatformError::fault)?;

  for card in cards {
    // TODO Also handle Vendor ID detection in the provider
    match card.vendor_id.as_str() {
      "0x1002" => {
        if let Ok(usage) = drm_sys::get_amd_gpu_usage_at(sys, card.id).await {
          return Ok(((usage * 100.0) as f32, "DRM (AMD)".to_string()));
        }
      }
      "0x8086" => {
        if let Ok(usage) = tools.intel_gpu_usage().await {
          return Ok(((usage * 100.0) as f32, "DRM (Intel)".to_string()));
        }
      }
      _ => {}
    }
  }

  Err(PlatformError::unavailable(
    "Failed to get GPU usage on Linux (non-NVIDIA fallback)",
  ))
}

/// Build the GPU inventory from DRM and NVIDIA display functions without DRM.
///
/// ADR 0016 defines the System Specifications sheet as an inventory of
/// every detected adapter. A device still gets a named row when readings
/// are unavailable.
pub async fn get_gpu_info() -> Result<Vec<models::hardware::GraphicInfo>, PlatformError> {
  get_gpu_info_at(Path::new(SYSFS), &SystemGpuTools).await
}

async fn get_gpu_info_at(
  sys: &Path,
  tools: &impl GpuTools,
) -> Result<Vec<models::hardware::GraphicInfo>, PlatformError> {
  use tokio::task::JoinSet;

  let (cards, pci_only) = {
    let sys = sys.to_path_buf();
    off_runtime(move || {
      let cards = drm_cards(&sys);
      let pci_only = pci_only_nvidia_addresses(
        &cards,
        nvml_provider::pci_display_addresses_at(&sys.join("bus/pci")),
      );
      (cards, pci_only)
    })
    .await
    .ok_or_else(runtime_shut_down)?
  };
  let mut join_set = JoinSet::new();

  // Each card waits for its own `lspci` run and sysfs reads.
  for card in cards {
    let sys = sys.to_path_buf();
    let tools = tools.clone();
    join_set.spawn_blocking(move || {
      let info = match card.vendor {
        GpuVendor::Amd => get_amd_graphic_info(&sys, &card, &tools),
        GpuVendor::Intel => get_intel_graphic_info(card.id),
        // A named row with unsupported values, not a missing row.
        GpuVendor::Nvidia | GpuVendor::Unknown => get_generic_graphic_info(&card, &tools),
      };
      (card.id, info) // Attach card_id for sorting
    });
  }

  let mut infos: Vec<(u8, models::hardware::GraphicInfo)> = Vec::new();
  while let Some(res) = join_set.join_next().await {
    match res {
      Ok(entry) => infos.push(entry),
      Err(error) if error.is_panic() => std::panic::resume_unwind(error.into_panic()),
      // Only a runtime shutting down cancels a blocking task.
      Err(_) => return Err(runtime_shut_down()),
    }
  }

  // Sort by original card_id in ascending order
  infos.sort_by_key(|(id, _)| *id);
  disambiguate_duplicate_names(infos.iter_mut().map(|(id, info)| (*id, &mut info.name)));

  let mut inventory: Vec<_> = infos.into_iter().map(|(_, info)| info).collect();
  inventory.extend(
    pci_only
      .iter()
      .map(|address| models::hardware::GraphicInfo {
        id: format!("pci-device:{address}"),
        name: pci_only_nvidia_name(address),
        vendor_name: "NVIDIA".into(),
        clock: 0,
        memory_size: "N/A".into(),
        memory_size_dedicated: "N/A".into(),
        core_count: None,
      }),
  );
  Ok(inventory)
}

/// The model `lspci` reports for the display function at `address`. Runs
/// `lspci` for every call.
fn lspci_model(
  tools: &impl GpuTools,
  address: &str,
  with_vendor: bool,
) -> Option<String> {
  lspci::parse_gpu_model_by_bdf(&tools.lspci_output()?, address, with_vendor)
}

fn get_amd_graphic_info(
  sys: &Path,
  card: &DrmCard,
  tools: &impl GpuTools,
) -> models::hardware::GraphicInfo {
  let card_id = card.id;
  let lspci_model = card
    .pci_address
    .as_deref()
    .and_then(|address| lspci_model(tools, address, false));
  let identity = resolve_card_identity(GpuVendor::Amd, card_id, lspci_model.as_deref());

  let memory_total = drm_sys::read_vram_total_bytes_at(sys, card_id).unwrap_or(0);

  models::hardware::GraphicInfo {
    id: format!("card{card_id}"),
    name: identity.name,
    vendor_name: identity.vendor_label.into(),
    // `amdgpu_pm_info` is in debugfs, readable only by root, and its
    // `<n> MHz (SCLK)` line was never matched; 0 marks it unsupported.
    clock: 0,
    memory_size: crate::utils::formatter::format_size(memory_total, 1),
    memory_size_dedicated: crate::utils::formatter::format_size(memory_total, 1),
    core_count: None,
  }
}

fn get_intel_graphic_info(card_id: u8) -> models::hardware::GraphicInfo {
  models::hardware::GraphicInfo {
    id: format!("card{card_id}"),
    name: "Intel Integrated Graphics".into(),
    vendor_name: "Intel".into(),
    clock: 0, // Difficult to obtain. Set to 0 as unsupported
    memory_size: "N/A".into(),
    memory_size_dedicated: "N/A".into(),
    core_count: None,
  }
}

/// Inventory entry for a generic DRM card, named through `lspci` like the AMD path, with
/// clock and memory reported as unsupported rather than invented.
fn get_generic_graphic_info(
  card: &DrmCard,
  tools: &impl GpuTools,
) -> models::hardware::GraphicInfo {
  let card_id = card.id;
  let lspci_model = card
    .pci_address
    .as_deref()
    .and_then(|address| lspci_model(tools, address, lspci_names_vendor(card.vendor)));
  let identity = resolve_card_identity(card.vendor, card_id, lspci_model.as_deref());

  models::hardware::GraphicInfo {
    id: format!("card{card_id}"),
    name: identity.name,
    vendor_name: identity.vendor_label.into(),
    clock: 0, // Not readable without a vendor provider. Set to 0 as unsupported
    memory_size: "N/A".into(),
    memory_size_dedicated: "N/A".into(),
    core_count: None,
  }
}

/// Always returns raw degrees Celsius. Presentation conversion lives at
/// the App-side boundary.
pub async fn get_gpu_temperature()
-> Result<Vec<models::hardware::NameValue>, PlatformError> {
  gpu_temperature_off_runtime(PathBuf::from(SYSFS)).await
}

async fn gpu_temperature_off_runtime(
  sys: PathBuf,
) -> Result<Vec<models::hardware::NameValue>, PlatformError> {
  off_runtime(move || get_gpu_temperature_at(&sys))
    .await
    .unwrap_or_else(|| Err(runtime_shut_down()))
}

fn get_gpu_temperature_at(
  sys: &Path,
) -> Result<Vec<models::hardware::NameValue>, PlatformError> {
  let drm_class = sys.join("class/drm");
  let cards = drm_sys::get_all_card_ids_at(sys);
  let mut all_temps: Vec<models::hardware::NameValue> = Vec::new();

  for card_id in cards {
    // Only read hwmon for AMD GPUs (vendor 0x1002)
    if drm_sys::detect_gpu_vendor_at(sys, card_id) != GpuVendor::Amd {
      continue;
    }

    if let Ok(temps) = hwmon::read_hwmon_temperatures_at(&drm_class, card_id) {
      for temp in temps {
        all_temps.push(models::hardware::NameValue {
          name: temp.name,
          value: temp.value,
        });
      }
    }
  }

  if all_temps.is_empty() {
    Err(PlatformError::unavailable(
      "No GPU temperature sensors found on Linux",
    ))
  } else {
    Ok(all_temps)
  }
}

/// Collect GPU metrics for DRM cards and PCI-only NVIDIA display functions.
pub async fn sample_gpus() -> Vec<models::GpuSample> {
  sample_gpus_at(Path::new(SYSFS), &SystemGpuTools).await
}

/// The sysfs reads one sample makes, taken together on the blocking pool.
struct SampleSysfs {
  cards: Vec<DrmCard>,
  nvml_addresses: Vec<String>,
  pci_only: Vec<String>,
  /// The headline hwmon temperature of each AMD card.
  amd_temperatures: HashMap<u8, f32>,
  amd_clocks: HashMap<u8, GpuClocks>,
}

fn read_sample_sysfs(sys: &Path) -> SampleSysfs {
  let drm_class = sys.join("class/drm");
  let cards = drm_cards(sys);
  let nvml_addresses = nvml_pci_addresses(&cards, |address| {
    drm_sys::pci_runtime_suspended_at(sys, address)
  });
  let pci_only = pci_only_nvidia_addresses(
    &cards,
    nvml_provider::pci_display_addresses_at(&sys.join("bus/pci")),
  );
  let amd_temperatures = cards
    .iter()
    .filter(|card| card.vendor == GpuVendor::Amd)
    .filter_map(|card| {
      let temps = hwmon::read_hwmon_temperatures_at(&drm_class, card.id).ok()?;
      Some((card.id, select_headline_hwmon_temperature(&temps)?))
    })
    .collect();
  let amd_clocks = cards
    .iter()
    .filter(|card| card.vendor == GpuVendor::Amd)
    .map(|card| (card.id, hwmon::read_amdgpu_clocks_at(&drm_class, card.id)))
    .collect();
  SampleSysfs {
    cards,
    nvml_addresses,
    pci_only,
    amd_temperatures,
    amd_clocks,
  }
}

async fn sample_gpus_at(sys: &Path, tools: &impl GpuTools) -> Vec<models::GpuSample> {
  let mut metrics: Vec<(u8, models::GpuSample)> = Vec::new();
  let Some(SampleSysfs {
    cards,
    nvml_addresses,
    pci_only,
    amd_temperatures,
    amd_clocks,
  }) = ({
    let sys = sys.to_path_buf();
    off_runtime(move || read_sample_sysfs(&sys)).await
  })
  else {
    return Vec::new();
  };

  // Keep lspci on the existing DRM paths. PCI-only inventory is based on
  // cached kernel attributes and does not need a PCI configuration scan.
  let lspci_output = if cards.iter().any(|card| card.vendor != GpuVendor::Intel) {
    tools.cached_lspci_output().await
  } else {
    None
  };
  // What an NVIDIA GPU that NVML did not read says about itself.
  let (mut nvidia_samples, unread) =
    match tools.nvidia_readings(nvml_addresses, &pci_only).await {
      Ok(samples) => (samples, NvidiaReadings::default()),
      Err(NvmlNotInstalled) => (
        HashMap::new(),
        NvidiaReadings {
          clock_limits: GpuClockLimits::Unsupported,
          power: GpuPower::Unsupported,
          ..NvidiaReadings::default()
        },
      ),
    };

  for card in &cards {
    let card_id = card.id;
    let vendor = card.vendor;
    let pci_address = unique_pci_address(card, &cards);
    let lspci_model = pci_address.and_then(|address| {
      lspci_output.and_then(|out| {
        lspci::parse_gpu_model_by_bdf(out, address, lspci_names_vendor(vendor))
      })
    });
    let identity = resolve_card_identity(vendor, card_id, lspci_model.as_deref());
    let mut source = identity.live_source;
    let mut dedicated_memory_kb = None;
    let mut cooler_level = None;
    let mut power = match vendor {
      GpuVendor::Nvidia => unread.power,
      GpuVendor::Amd | GpuVendor::Intel | GpuVendor::Unknown => GpuPower::Unsupported,
    };
    let (mut clocks, mut clock_limits) = match vendor {
      GpuVendor::Nvidia => (unread.clocks, unread.clock_limits.clone()),
      GpuVendor::Amd => (
        amd_clocks.get(&card_id).copied().unwrap_or_default(),
        GpuClockLimits::Unsupported,
      ),
      GpuVendor::Intel | GpuVendor::Unknown => {
        (GpuClocks::UNSUPPORTED, GpuClockLimits::Unsupported)
      }
    };

    let (usage, temperature) = match vendor {
      GpuVendor::Amd => {
        let usage = drm_sys::get_amd_gpu_usage_at(sys, u32::from(card_id))
          .await
          .map(|u| (u * 100.0) as f32)
          .ok();
        (usage, amd_temperatures.get(&card_id).copied())
      }
      GpuVendor::Intel => {
        let usage = tools
          .intel_gpu_usage()
          .await
          .map(|u| (u * 100.0) as f32)
          .ok();
        (usage, None)
      }
      GpuVendor::Nvidia => {
        if let Some(readings) =
          pci_address.and_then(|address| nvidia_samples.remove(address))
        {
          source = "NVML";
          dedicated_memory_kb = readings.dedicated_memory_kb;
          clocks = readings.clocks;
          clock_limits = readings.clock_limits;
          power = readings.power;
          cooler_level = readings.cooler_level;
          (readings.usage, readings.temperature)
        } else {
          (None, None)
        }
      }
      GpuVendor::Unknown => (None, None),
    };

    metrics.push((
      card_id,
      models::GpuSample {
        gpu_id: linux_gpu_id(card_id, pci_address),
        name: identity.name,
        usage,
        temperature,
        dedicated_memory_kb,
        cooler_level,
        clocks,
        clock_limits,
        power,
        source: source.to_string(),
      },
    ));
  }
  disambiguate_duplicate_names(
    metrics
      .iter_mut()
      .map(|(card_id, sample)| (*card_id, &mut sample.name)),
  );
  let mut metrics: Vec<_> = metrics.into_iter().map(|(_, sample)| sample).collect();
  metrics.extend(pci_only.into_iter().map(|address| {
    let readings = nvidia_samples.remove(&address);
    pci_only_nvidia_sample(&address, readings, unread.clone())
  }));

  metrics
}

/// Select the headline GPU temperature deterministically from hwmon sensors:
/// prefer `Edge`, then `Junction`, then the first deterministically sorted
/// sensor (`tempN` index order).
fn select_headline_hwmon_temperature(
  temps: &[models::hardware::NameValue],
) -> Option<f32> {
  let pick_suffix = |suffix: &str| {
    temps
      .iter()
      .find(|entry| {
        entry
          .name
          .rsplit_once(' ')
          .is_some_and(|(_, label)| label.eq_ignore_ascii_case(suffix))
      })
      .map(|entry| entry.value as f32)
  };

  pick_suffix("edge")
    .or_else(|| pick_suffix("junction"))
    .or_else(|| temps.first().map(|entry| entry.value as f32))
}

struct DrmCard {
  id: u8,
  vendor: GpuVendor,
  pci_address: Option<String>,
}

fn drm_cards(sys: &Path) -> Vec<DrmCard> {
  drm_sys::get_all_card_ids_at(sys)
    .into_iter()
    .map(|id| DrmCard {
      id,
      vendor: drm_sys::detect_gpu_vendor_at(sys, id),
      pci_address: drm_sys::get_card_pci_address_at(sys, id),
    })
    .collect()
}

// An exact duplicate PCI address cannot identify a single DRM adapter.
fn unique_pci_address<'a>(card: &'a DrmCard, cards: &[DrmCard]) -> Option<&'a str> {
  let address = card.pci_address.as_deref()?;
  (!cards.iter().any(|sibling| {
    sibling.id != card.id && sibling.pci_address.as_deref() == Some(address)
  }))
  .then_some(address)
}

fn linux_gpu_id(card_id: u8, address: Option<&str>) -> String {
  address.map_or_else(|| format!("drm:card{card_id}"), pci_gpu_id)
}

fn pci_gpu_id(address: &str) -> String {
  format!("pci:{address}")
}

/// The PCI address a live GPU id was made from by [`pci_gpu_id`].
pub(super) fn pci_address_of_gpu_id(gpu_id: &str) -> Option<&str> {
  gpu_id.strip_prefix("pci:")
}

/// Whether a live GPU's name is the placeholder this module gives a card
/// whose model `lspci` did not name, which another sample can replace with
/// the model once `lspci` answers. The placeholders are rebuilt with the
/// functions that produce them, so the two cannot drift apart. The name is
/// all the archive worker receives: carrying a typed name source in
/// `GpuMetric` would change the snapshot of every platform for one Linux
/// migration (#3060).
pub(super) fn is_placeholder_name(gpu_id: &str, name: &str) -> bool {
  if pci_address_of_gpu_id(gpu_id)
    .is_some_and(|address| name == pci_only_nvidia_name(address))
  {
    return true;
  }
  let Some(card_id) = name
    .strip_suffix(')')
    .and_then(|name| name.rsplit_once("(card"))
    .and_then(|(_, card_id)| card_id.parse::<u8>().ok())
  else {
    return false;
  };
  [
    GpuVendor::Amd,
    GpuVendor::Intel,
    GpuVendor::Nvidia,
    GpuVendor::Unknown,
  ]
  .into_iter()
  .any(|vendor| resolve_card_identity(vendor, card_id, None).name == name)
}

fn pci_only_nvidia_addresses(
  cards: &[DrmCard],
  pci_addresses: Vec<String>,
) -> Vec<String> {
  if cards
    .iter()
    .any(|card| card.vendor == GpuVendor::Nvidia && card.pci_address.is_none())
  {
    // The PCI-only functions cannot be distinguished from this DRM row.
    return Vec::new();
  }
  // A DRM row owns its address even if another DRM row makes it ambiguous.
  pci_addresses
    .into_iter()
    .filter(|address| {
      !cards
        .iter()
        .any(|card| card.pci_address.as_ref() == Some(address))
    })
    .collect()
}

fn pci_only_nvidia_name(address: &str) -> String {
  format!("NVIDIA GPU ({address})")
}

fn pci_only_nvidia_sample(
  address: &str,
  readings: Option<NvidiaReadings>,
  unread: NvidiaReadings,
) -> models::GpuSample {
  let source = if readings.is_some() { "NVML" } else { "PCI" };
  let readings = readings.unwrap_or(unread);
  models::GpuSample {
    gpu_id: pci_gpu_id(address),
    name: pci_only_nvidia_name(address),
    usage: readings.usage,
    temperature: readings.temperature,
    dedicated_memory_kb: readings.dedicated_memory_kb,
    cooler_level: readings.cooler_level,
    clocks: readings.clocks,
    clock_limits: readings.clock_limits,
    power: readings.power,
    source: source.into(),
  }
}

/// Select unambiguous NVIDIA DRM cards without querying a suspended device.
fn nvml_pci_addresses(
  cards: &[DrmCard],
  is_suspended: impl Fn(&str) -> bool,
) -> Vec<String> {
  cards
    .iter()
    .filter(|card| card.vendor == GpuVendor::Nvidia)
    .filter_map(|card| unique_pci_address(card, cards))
    // A device handle lookup can wake a GPU from runtime suspension.
    .filter(|address| !is_suspended(address))
    .map(str::to_owned)
    .collect()
}

/// The `lspci -vmm -D` output, fetched once and cached for the process
/// lifetime.
///
/// `sample_gpus` runs at the monitor cadence, and forking `lspci` every
/// second to re-read a static adapter name would make the monitor its own
/// workload. Only a successful run is cached; a failure returns `None` for
/// that tick and the next tick retries, which costs no more than the
/// uncached behavior did. A card hot-plugged after the first success reads
/// a stale listing and falls back to its vendor placeholder name.
#[cfg(target_os = "linux")]
async fn lspci_output_cached() -> Option<&'static str> {
  static OUTPUT: tokio::sync::OnceCell<String> = tokio::sync::OnceCell::const_new();

  OUTPUT
    .get_or_try_init(|| async {
      tokio::task::spawn_blocking(lspci::get_lspci_vmm_output)
        .await
        .ok()
        .flatten()
        .ok_or(())
    })
    .await
    .ok()
    .map(String::as_str)
}

/// Append ` (card{id})` to every DRM card name that more than one card
/// shares, such as two cards of the same model. The frontend joins the
/// inventory to live adapters by name and rejects an ambiguous name, so
/// the inventory and the live samples apply the same rule.
#[cfg(any(target_os = "linux", test))]
fn disambiguate_duplicate_names<'a>(
  cards: impl IntoIterator<Item = (u8, &'a mut String)>,
) {
  let mut cards: Vec<_> = cards.into_iter().collect();
  let mut counts = std::collections::HashMap::<String, usize>::new();
  for (_, name) in &cards {
    *counts.entry(name.to_string()).or_default() += 1;
  }
  for (card_id, name) in &mut cards {
    if counts.get(name.as_str()).is_some_and(|&count| count > 1) {
      name.push_str(&format!(" (card{card_id})"));
    }
  }
}

/// Whether the `lspci` name must carry the vendor: only for a vendor this
/// module cannot name itself.
#[cfg(any(target_os = "linux", test))]
fn lspci_names_vendor(vendor: GpuVendor) -> bool {
  vendor == GpuVendor::Unknown
}

/// How one DRM card presents itself, resolved from the vendor alone so a
/// card is named even when no provider can read values for it.
#[cfg(any(target_os = "linux", test))]
struct CardIdentity {
  /// Display name: the vendor and the `lspci` model for the card's PCI slot
  /// when available, otherwise a vendor placeholder carrying the card index.
  name: String,
  /// Vendor label for the inventory (`GraphicInfo.vendor_name`).
  vendor_label: &'static str,
  /// `GpuSample.source` label for the live stream.
  live_source: &'static str,
}

/// Decide how one DRM card is presented, from its vendor and the optional
/// `lspci` model for its PCI slot.
///
/// The match is exhaustive on purpose: adding a `GpuVendor` variant must
/// be a compile error here instead of a silently dropped card. Ending the
/// vendor match with a wildcard `continue`/`None` is exactly the bug that
/// hid NVIDIA and unknown-vendor cards from the switcher and the
/// inventory.
#[cfg(any(target_os = "linux", test))]
fn resolve_card_identity(
  vendor: GpuVendor,
  card_id: u8,
  lspci_model: Option<&str>,
) -> CardIdentity {
  match vendor {
    GpuVendor::Amd => CardIdentity {
      name: lspci_model.map_or_else(
        || format!("AMD GPU (card{card_id})"),
        |model| format!("AMD {model}"),
      ),
      vendor_label: "AMD",
      live_source: "DRM (AMD)",
    },
    GpuVendor::Intel => CardIdentity {
      // Intel keeps its fixed live name rather than the lspci model: the
      // lspci prefetch is skipped on Intel-only machines, so an
      // lspci-based name would change with which other vendors happen to
      // be installed.
      name: format!("Intel GPU (card{card_id})"),
      vendor_label: "Intel",
      live_source: "DRM (Intel)",
    },
    GpuVendor::Nvidia => CardIdentity {
      name: lspci_model.map_or_else(
        || format!("NVIDIA GPU (card{card_id})"),
        |model| format!("NVIDIA {model}"),
      ),
      vendor_label: "NVIDIA",
      live_source: "DRM",
    },
    GpuVendor::Unknown => CardIdentity {
      // The lspci name already carries the vendor (`lspci_names_vendor`).
      name: lspci_model
        .map(str::to_string)
        .unwrap_or_else(|| format!("GPU (card{card_id})")),
      vendor_label: "Unknown",
      live_source: "DRM",
    },
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::models::GpuClockLimitReason;
  use crate::providers::drm_sys::GpuVendor;
  use crate::providers::drm_sys::test_sysfs::*;
  use std::path::PathBuf;
  use std::sync::{Arc, Mutex};

  // ── entries on a sysfs tree and recorded tool output ──

  /// `lspci -vmm -D` records for the display functions of [`mixed_gpu_tree`].
  /// Synthetic: the layout follows the pciutils lspci(8) machine-readable
  /// format, and the names are written for these tests.
  const LSPCI: &str = "\
Slot:\t0000:00:02.0
Class:\tVGA compatible controller
Vendor:\tIntel Corporation
Device:\tRaptor Lake-S GT1 [UHD Graphics 770]

Slot:\t0000:02:00.0
Class:\tVGA compatible controller
Vendor:\tNVIDIA Corporation
Device:\tGA106 [GeForce RTX 3060]

Slot:\t0000:03:00.0
Class:\tVGA compatible controller
Vendor:\tAdvanced Micro Devices, Inc. [AMD/ATI]
Device:\tNavi 31 [Radeon RX 7900 XTX]

Slot:\t0000:06:00.0
Class:\tVGA compatible controller
Vendor:\tASPEED Technology, Inc.
Device:\tASPEED Graphics Family

Slot:\t0000:41:00.0
Class:\t3D controller
Vendor:\tNVIDIA Corporation
Device:\tGA100 [A100 PCIe 40GB]

Slot:\t0001:01:00.0
Class:\tVGA compatible controller
Vendor:\tNVIDIA Corporation
Device:\tAD107 [GeForce RTX 4060]
";

  /// The DRM and PCI-only addresses one NVML request named.
  type NvidiaRequest = (Vec<String>, Vec<String>);

  /// Recorded `lspci`, `intel_gpu_top` and NVML results.
  #[derive(Clone)]
  struct RecordedTools {
    lspci: Option<&'static str>,
    intel_usage: Option<f64>,
    nvidia: fn(&str) -> Option<NvidiaReadings>,
    nvml_installed: bool,
    nvidia_requests: Arc<Mutex<Vec<NvidiaRequest>>>,
  }

  impl RecordedTools {
    fn new() -> Self {
      Self {
        lspci: Some(LSPCI),
        intel_usage: Some(0.25),
        nvidia: |address| match address {
          "0000:02:00.0" => Some(NvidiaReadings {
            usage: Some(40.0),
            temperature: Some(55.0),
            dedicated_memory_kb: Some(1024.0),
            clocks: GpuClocks::from_driver_mhz(Some(1777), Some(7300)),
            clock_limits: GpuClockLimits::Reported(vec![GpuClockLimitReason::PowerLimit]),
            power: GpuPower::Watts(170.0),
            cooler_level: Some(0),
          }),
          "0000:41:00.0" => Some(NvidiaReadings {
            temperature: Some(50.0),
            clocks: GpuClocks::from_driver_mhz(Some(1230), None),
            clock_limits: GpuClockLimits::Reported(vec![]),
            power: GpuPower::Watts(45.0),
            ..NvidiaReadings::default()
          }),
          // Answers for a suspended card too; the entry must not ask.
          "0001:01:00.0" => Some(NvidiaReadings {
            usage: Some(99.0),
            ..NvidiaReadings::default()
          }),
          _ => None,
        },
        nvml_installed: true,
        nvidia_requests: Arc::default(),
      }
    }
  }

  impl GpuTools for RecordedTools {
    fn lspci_output(&self) -> Option<String> {
      self.lspci.map(str::to_string)
    }

    async fn cached_lspci_output(&self) -> Option<&str> {
      self.lspci
    }

    async fn intel_gpu_usage(&self) -> Result<f64, String> {
      self
        .intel_usage
        .ok_or_else(|| "No current intel_gpu_top reading".to_string())
    }

    async fn nvidia_readings(
      &self,
      pci_addresses: Vec<String>,
      pci_only_addresses: &[String],
    ) -> Result<HashMap<String, NvidiaReadings>, NvmlNotInstalled> {
      self
        .nvidia_requests
        .lock()
        .unwrap()
        .push((pci_addresses.clone(), pci_only_addresses.to_vec()));
      if !self.nvml_installed {
        return Err(NvmlNotInstalled);
      }
      Ok(
        pci_addresses
          .iter()
          .chain(pci_only_addresses)
          .filter_map(|address| Some((address.clone(), (self.nvidia)(address)?)))
          .collect(),
      )
    }
  }

  /// An `amdgpu` hwmon directory under `device` with `tempN_input` in
  /// millidegrees and `tempN_label`, as the kernel's amdgpu hwmon interface
  /// names them.
  fn add_amdgpu_hwmon(device: &Path, temperatures: &[(&str, i32)]) {
    let hwmon = device.join("hwmon/hwmon4");
    std::fs::create_dir_all(&hwmon).unwrap();
    write_attribute(&hwmon, "name", "amdgpu");
    for (index, (label, celsius)) in temperatures.iter().enumerate() {
      let channel = index + 1;
      write_attribute(&hwmon, &format!("temp{channel}_label"), label);
      write_attribute(
        &hwmon,
        &format!("temp{channel}_input"),
        &(celsius * 1000).to_string(),
      );
    }
  }

  fn add_display_function(
    tree: &SysfsTree,
    path: &[&str],
    vendor: &str,
    class: &str,
    runtime_status: &str,
  ) -> PathBuf {
    let device = tree.add_pci_function(path, vendor, runtime_status);
    write_attribute(&device, "class", class);
    device
  }

  /// card0 Intel iGPU; card1 AMD dGPU with usage, VRAM and hwmon
  /// temperatures; card2 NVIDIA in PCI domain 0001, runtime-suspended;
  /// card3 ASPEED BMC display; card4 active NVIDIA; and an NVIDIA compute
  /// function bound to the driver without a DRM card.
  fn mixed_gpu_tree() -> SysfsTree {
    let tree = SysfsTree::new();
    let intel = add_display_function(
      &tree,
      &["pci0000:00", "0000:00:02.0"],
      INTEL,
      "0x030000",
      "active",
    );
    tree.add_card(0, &intel);

    let amd = add_display_function(
      &tree,
      &["pci0000:00", "0000:00:01.1", "0000:03:00.0"],
      AMD,
      "0x030000",
      "active",
    );
    write_attribute(&amd, "gpu_busy_percent", "17");
    write_attribute(&amd, "mem_info_vram_total", "25753026560");
    add_amdgpu_hwmon(&amd, &[("edge", 62), ("junction", 81), ("mem", 74)]);
    write_attribute(&amd.join("hwmon/hwmon4"), "freq1_input", "2482000000");
    write_attribute(&amd.join("hwmon/hwmon4"), "freq2_input", "1249000000");
    tree.add_card(1, &amd);

    let suspended_nvidia = add_display_function(
      &tree,
      &["pci0001:00", "0001:00:00.0", "0001:01:00.0"],
      NVIDIA,
      "0x030000",
      "suspended",
    );
    tree.bind_driver(&suspended_nvidia, "nvidia");
    tree.add_card(2, &suspended_nvidia);

    let aspeed = add_display_function(
      &tree,
      &["pci0000:00", "0000:00:1c.0", "0000:05:00.0", "0000:06:00.0"],
      ASPEED,
      "0x030000",
      "active",
    );
    tree.add_card(3, &aspeed);

    let nvidia = add_display_function(
      &tree,
      &["pci0000:00", "0000:00:01.0", "0000:02:00.0"],
      NVIDIA,
      "0x030000",
      "active",
    );
    tree.bind_driver(&nvidia, "nvidia");
    tree.add_card(4, &nvidia);

    let compute = add_display_function(
      &tree,
      &["pci0000:40", "0000:40:01.1", "0000:41:00.0"],
      NVIDIA,
      "0x030200",
      "active",
    );
    tree.bind_driver(&compute, "nvidia");
    tree
  }

  fn sample(
    gpu_id: &str,
    name: &str,
    usage: Option<f32>,
    temperature: Option<f32>,
    dedicated_memory_kb: Option<f32>,
    source: &str,
  ) -> models::GpuSample {
    models::GpuSample {
      gpu_id: gpu_id.into(),
      name: name.into(),
      usage,
      temperature,
      dedicated_memory_kb,
      cooler_level: None,
      clocks: GpuClocks::UNSUPPORTED,
      clock_limits: GpuClockLimits::Unsupported,
      power: GpuPower::Unsupported,
      source: source.into(),
    }
  }

  #[tokio::test]
  async fn sample_gpus_reads_every_card_and_skips_nvml_for_a_suspended_one() {
    let tree = mixed_gpu_tree();
    let tools = RecordedTools::new();

    let samples = sample_gpus_at(&tree.sys, &tools).await;

    assert_eq!(
      samples,
      [
        sample(
          "pci:0000:00:02.0",
          "Intel GPU (card0)",
          Some(25.0),
          None,
          None,
          "DRM (Intel)"
        ),
        models::GpuSample {
          clocks: GpuClocks::from_driver_mhz(Some(2482), Some(1249)),
          ..sample(
            "pci:0000:03:00.0",
            "AMD Radeon RX 7900 XTX",
            Some(17.0),
            Some(62.0),
            None,
            "DRM (AMD)"
          )
        },
        // Suspended, so its readings are unknown rather than unsupported.
        models::GpuSample {
          clocks: GpuClocks::default(),
          clock_limits: GpuClockLimits::default(),
          power: GpuPower::Unknown,
          ..sample(
            "pci:0001:01:00.0",
            "NVIDIA GeForce RTX 4060",
            None,
            None,
            None,
            "DRM"
          )
        },
        sample(
          "pci:0000:06:00.0",
          "ASPEED Technology, Inc. ASPEED Graphics Family",
          None,
          None,
          None,
          "DRM"
        ),
        models::GpuSample {
          clocks: GpuClocks::from_driver_mhz(Some(1777), Some(7300)),
          clock_limits: GpuClockLimits::Reported(vec![GpuClockLimitReason::PowerLimit]),
          power: GpuPower::Watts(170.0),
          cooler_level: Some(0),
          ..sample(
            "pci:0000:02:00.0",
            "NVIDIA GeForce RTX 3060",
            Some(40.0),
            Some(55.0),
            Some(1024.0),
            "NVML"
          )
        },
        models::GpuSample {
          clocks: GpuClocks::from_driver_mhz(Some(1230), None),
          clock_limits: GpuClockLimits::Reported(vec![]),
          power: GpuPower::Watts(45.0),
          ..sample(
            "pci:0000:41:00.0",
            "NVIDIA GPU (0000:41:00.0)",
            None,
            Some(50.0),
            None,
            "NVML"
          )
        },
      ]
    );
    assert_eq!(
      *tools.nvidia_requests.lock().unwrap(),
      [(
        vec!["0000:02:00.0".to_string()],
        vec!["0000:41:00.0".to_string()]
      )]
    );
  }

  #[tokio::test]
  async fn without_lspci_or_readings_every_card_keeps_a_placeholder_row() {
    let tree = mixed_gpu_tree();
    let tools = RecordedTools {
      lspci: None,
      intel_usage: None,
      nvidia: |_| None,
      ..RecordedTools::new()
    };

    let samples = sample_gpus_at(&tree.sys, &tools).await;

    let rows: Vec<_> = samples
      .iter()
      .map(|sample| (sample.name.as_str(), sample.usage, sample.source.as_str()))
      .collect();
    assert_eq!(
      rows,
      [
        ("Intel GPU (card0)", None, "DRM (Intel)"),
        ("AMD GPU (card1)", Some(17.0), "DRM (AMD)"),
        ("NVIDIA GPU (card2)", None, "DRM"),
        ("GPU (card3)", None, "DRM"),
        ("NVIDIA GPU (card4)", None, "DRM"),
        ("NVIDIA GPU (0000:41:00.0)", None, "PCI"),
      ]
    );
  }

  #[tokio::test]
  async fn nvml_readings_are_unsupported_only_when_nvml_is_not_installed() {
    let tree = mixed_gpu_tree();
    for (nvml_installed, limits, power) in [
      (true, GpuClockLimits::Unknown, GpuPower::Unknown),
      (false, GpuClockLimits::Unsupported, GpuPower::Unsupported),
    ] {
      let tools = RecordedTools {
        nvidia: |_| None,
        nvml_installed,
        ..RecordedTools::new()
      };

      let samples = sample_gpus_at(&tree.sys, &tools).await;

      let nvidia: Vec<_> = samples
        .iter()
        .filter(|sample| sample.name.contains("NVIDIA"))
        .map(|sample| (&sample.clock_limits, sample.power, sample.source.as_str()))
        .collect();
      assert_eq!(
        nvidia,
        [
          (&limits, power, "DRM"),
          (&limits, power, "DRM"),
          (&limits, power, "PCI")
        ]
      );
    }
  }

  #[tokio::test]
  async fn gpu_info_lists_every_card_and_the_pci_only_nvidia_function() {
    let tree = mixed_gpu_tree();

    let inventory = get_gpu_info_at(&tree.sys, &RecordedTools::new())
      .await
      .unwrap();

    let info = |id: &str, name: &str, vendor_name: &str, memory: &str| {
      models::hardware::GraphicInfo {
        id: id.into(),
        name: name.into(),
        vendor_name: vendor_name.into(),
        clock: 0,
        memory_size: memory.into(),
        memory_size_dedicated: memory.into(),
        core_count: None,
      }
    };
    assert_eq!(
      inventory,
      [
        info("card0", "Intel Integrated Graphics", "Intel", "N/A"),
        info("card1", "AMD Radeon RX 7900 XTX", "AMD", "24.0 GB"),
        info("card2", "NVIDIA GeForce RTX 4060", "NVIDIA", "N/A"),
        info(
          "card3",
          "ASPEED Technology, Inc. ASPEED Graphics Family",
          "Unknown",
          "N/A"
        ),
        info("card4", "NVIDIA GeForce RTX 3060", "NVIDIA", "N/A"),
        info(
          "pci-device:0000:41:00.0",
          "NVIDIA GPU (0000:41:00.0)",
          "NVIDIA",
          "N/A"
        ),
      ]
    );
  }

  #[test]
  fn gpu_temperature_reads_hwmon_of_amd_cards_only() {
    let tree = mixed_gpu_tree();
    let nvidia = tree
      .sys
      .join("devices/pci0000:00/0000:00:01.0/0000:02:00.0");
    add_amdgpu_hwmon(&nvidia, &[("edge", 45)]);

    let temperatures: Vec<_> = get_gpu_temperature_at(&tree.sys)
      .unwrap()
      .into_iter()
      .map(|temperature| (temperature.name, temperature.value))
      .collect();
    assert_eq!(
      temperatures,
      [
        ("card1 Edge".to_string(), 62),
        ("card1 Junction".to_string(), 81),
        ("card1 Mem".to_string(), 74),
      ]
    );

    let without_amd = SysfsTree::new();
    let intel =
      without_amd.add_pci_function(&["pci0000:00", "0000:00:02.0"], INTEL, "active");
    without_amd.add_card(0, &intel);
    assert!(get_gpu_temperature_at(&without_amd.sys).is_err());
  }

  // ── reads that block stay off the async runtime (#1937) ──

  /// How long a stand-in blocking read waits for a task on the caller's
  /// runtime before it gives up.
  const RUNTIME_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

  /// Replace `card1`'s edge temperature with a FIFO, so reading it blocks
  /// until a writer opens it. Once the reader is waiting, a helper thread
  /// reports `started` and writes 70 °C only if a task on the caller's
  /// runtime answers on the returned sender within [`RUNTIME_WAIT`];
  /// otherwise it closes without writing.
  fn block_card1_edge_temperature(
    tree: &SysfsTree,
  ) -> (
    tokio::sync::mpsc::UnboundedReceiver<()>,
    std::sync::mpsc::Sender<()>,
  ) {
    let input = tree
      .sys
      .join("devices/pci0000:00/0000:00:01.1/0000:03:00.0/hwmon/hwmon4/temp1_input");
    std::fs::remove_file(&input).unwrap();
    let made = std::process::Command::new("mkfifo")
      .arg(&input)
      .status()
      .unwrap();
    assert!(made.success(), "mkfifo failed");

    let (started_tx, started_rx) = tokio::sync::mpsc::unbounded_channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
      // Opening the write end waits for the reader.
      let mut fifo = std::fs::OpenOptions::new()
        .write(true)
        .open(&input)
        .unwrap();
      let _ = started_tx.send(());
      if release_rx.recv_timeout(RUNTIME_WAIT).is_ok() {
        use std::io::Write;
        fifo.write_all(b"70000\n").unwrap();
      }
    });
    (started_rx, release_tx)
  }

  /// Answer the helper of [`block_card1_edge_temperature`] from the runtime.
  async fn release_when_started(
    mut started: tokio::sync::mpsc::UnboundedReceiver<()>,
    release: std::sync::mpsc::Sender<()>,
  ) {
    started.recv().await;
    let _ = release.send(());
  }

  #[tokio::test(flavor = "current_thread")]
  async fn sample_gpus_lets_other_tasks_run_while_sysfs_blocks() {
    let tree = mixed_gpu_tree();
    let (started, release) = block_card1_edge_temperature(&tree);
    let tools = RecordedTools::new();

    let (samples, ()) = tokio::join!(
      sample_gpus_at(&tree.sys, &tools),
      release_when_started(started, release)
    );

    let amd = samples
      .iter()
      .find(|sample| sample.gpu_id == "pci:0000:03:00.0")
      .unwrap();
    assert_eq!(
      amd.temperature,
      Some(70.0),
      "the runtime stayed blocked until the sysfs read gave up"
    );
  }

  #[tokio::test(flavor = "current_thread")]
  async fn gpu_temperature_lets_other_tasks_run_while_sysfs_blocks() {
    let tree = mixed_gpu_tree();
    let (started, release) = block_card1_edge_temperature(&tree);

    let (temperatures, ()) = tokio::join!(
      gpu_temperature_off_runtime(tree.sys.clone()),
      release_when_started(started, release)
    );

    let edge = temperatures
      .unwrap()
      .into_iter()
      .find(|temperature| temperature.name == "card1 Edge")
      .map(|temperature| temperature.value);
    assert_eq!(
      edge,
      Some(70),
      "the runtime stayed blocked until the sysfs read gave up"
    );
  }

  /// [`RecordedTools`] whose `lspci` run reports `started` and then waits
  /// until a task on the caller's runtime opens the gate, or gives up with
  /// no output after [`RUNTIME_WAIT`].
  #[derive(Clone)]
  struct GatedLspciTools {
    recorded: RecordedTools,
    started: tokio::sync::mpsc::UnboundedSender<()>,
    gate: Arc<(Mutex<bool>, std::sync::Condvar)>,
  }

  impl GpuTools for GatedLspciTools {
    fn lspci_output(&self) -> Option<String> {
      let _ = self.started.send(());
      let (opened, signal) = &*self.gate;
      let (opened, _) = signal
        .wait_timeout_while(opened.lock().unwrap(), RUNTIME_WAIT, |opened| !*opened)
        .unwrap();
      (*opened).then(|| LSPCI.to_string())
    }

    async fn cached_lspci_output(&self) -> Option<&str> {
      self.recorded.cached_lspci_output().await
    }

    async fn intel_gpu_usage(&self) -> Result<f64, String> {
      self.recorded.intel_gpu_usage().await
    }

    async fn nvidia_readings(
      &self,
      pci_addresses: Vec<String>,
      pci_only_addresses: &[String],
    ) -> Result<HashMap<String, NvidiaReadings>, NvmlNotInstalled> {
      self
        .recorded
        .nvidia_readings(pci_addresses, pci_only_addresses)
        .await
    }
  }

  #[tokio::test(flavor = "current_thread")]
  async fn gpu_info_lets_other_tasks_run_while_lspci_runs() {
    let tree = mixed_gpu_tree();
    let (started_tx, mut started_rx) = tokio::sync::mpsc::unbounded_channel();
    let gate = Arc::new((Mutex::new(false), std::sync::Condvar::new()));
    let tools = GatedLspciTools {
      recorded: RecordedTools::new(),
      started: started_tx,
      gate: Arc::clone(&gate),
    };

    let (inventory, ()) = tokio::join!(get_gpu_info_at(&tree.sys, &tools), async {
      started_rx.recv().await;
      *gate.0.lock().unwrap() = true;
      gate.1.notify_all();
    });

    let amd = inventory
      .unwrap()
      .into_iter()
      .find(|info| info.id == "card1")
      .unwrap();
    assert_eq!(
      amd.name, "AMD Radeon RX 7900 XTX",
      "the runtime stayed blocked until lspci gave up"
    );
  }

  #[tokio::test]
  async fn gpu_usage_takes_the_first_card_with_a_reading() {
    let tree = mixed_gpu_tree();
    let tools = RecordedTools::new();
    assert_eq!(
      get_gpu_usage_at(&tree.sys, &tools).await.unwrap(),
      (25.0, "DRM (Intel)".to_string())
    );

    let without_intel_gpu_top = RecordedTools {
      intel_usage: None,
      ..tools
    };
    assert_eq!(
      get_gpu_usage_at(&tree.sys, &without_intel_gpu_top)
        .await
        .unwrap(),
      (17.0, "DRM (AMD)".to_string())
    );

    std::fs::remove_file(
      tree
        .sys
        .join("devices/pci0000:00/0000:00:01.1/0000:03:00.0/gpu_busy_percent"),
    )
    .unwrap();
    assert!(
      get_gpu_usage_at(&tree.sys, &without_intel_gpu_top)
        .await
        .is_err()
    );
  }

  // ── resolve_card_identity ──

  const AMD_LSPCI_MODEL: &str = "Radeon RX 7900 XTX";
  const NVIDIA_LSPCI_MODEL: &str = "GeForce RTX 4060";

  #[test]
  fn full_pci_identity_preserves_nvidia_domains_and_declines_duplicate_addresses() {
    let card = |id, vendor, address: Option<&str>| DrmCard {
      id,
      vendor,
      pci_address: address.map(str::to_string),
    };
    let cards = [
      card(0, GpuVendor::Nvidia, Some("0000:01:00.0")),
      card(1, GpuVendor::Nvidia, Some("0003:04:00.1")),
      card(2, GpuVendor::Nvidia, Some("0001:01:00.0")),
      card(3, GpuVendor::Nvidia, None),
      card(4, GpuVendor::Intel, Some("0000:00:02.0")),
      card(5, GpuVendor::Nvidia, Some("0000:02:00.0")),
      card(6, GpuVendor::Nvidia, Some("0000:03:00.0")),
      card(7, GpuVendor::Nvidia, Some("0000:05:00.0")),
      card(8, GpuVendor::Amd, Some("0000:05:00.0")),
    ];

    assert_eq!(
      nvml_pci_addresses(&cards, |address| address == "0000:03:00.0"),
      [
        "0000:01:00.0",
        "0003:04:00.1",
        "0001:01:00.0",
        "0000:02:00.0"
      ]
    );
    let live_id = |index: usize| {
      let card = &cards[index];
      linux_gpu_id(card.id, unique_pci_address(card, &cards))
    };
    assert_eq!(live_id(0), "pci:0000:01:00.0");
    assert_eq!(live_id(2), "pci:0001:01:00.0");
    assert_eq!(live_id(3), "drm:card3");
    assert_eq!(live_id(6), "pci:0000:03:00.0");
    assert_eq!(live_id(7), "drm:card7");
    assert_eq!(live_id(8), "drm:card8");
    assert_eq!(
      linux_gpu_id(cards[2].id, unique_pci_address(&cards[2], &cards[1..])),
      live_id(2)
    );
  }

  #[test]
  fn pci_only_nvidia_preserves_full_identity_and_partial_or_missing_readings() {
    use crate::providers::nvml_provider::NvidiaReadings;

    let card = |id, address: &str| DrmCard {
      id,
      vendor: GpuVendor::Nvidia,
      pci_address: Some(address.into()),
    };
    let cards = [
      card(0, "0000:01:00.0"),
      card(1, "0000:01:00.0"),
      card(2, "0000:03:00.0"),
    ];
    let discovered = ["0000:01:00.0", "0001:01:00.0", "0002:01:00.0"];
    let pci_only =
      pci_only_nvidia_addresses(&cards, discovered.map(str::to_owned).to_vec());
    assert_eq!(pci_only, ["0001:01:00.0", "0002:01:00.0"]);

    let unavailable =
      pci_only_nvidia_sample(&pci_only[0], None, NvidiaReadings::default());
    assert_eq!(unavailable.gpu_id, "pci:0001:01:00.0");
    assert_eq!(unavailable.name, "NVIDIA GPU (0001:01:00.0)");
    assert_eq!(unavailable.source, "PCI");
    assert_eq!(unavailable.usage, None);
    assert_eq!(unavailable.temperature, None);
    assert_eq!(unavailable.dedicated_memory_kb, None);

    let partial = pci_only_nvidia_sample(
      &pci_only[1],
      Some(NvidiaReadings {
        temperature: Some(42.0),
        ..NvidiaReadings::default()
      }),
      NvidiaReadings::default(),
    );
    assert_eq!(partial.gpu_id, linux_gpu_id(7, Some("0002:01:00.0")));
    assert_eq!(partial.source, "NVML");
    assert_eq!(partial.usage, None);
    assert_eq!(partial.temperature, Some(42.0));
    assert_eq!(partial.dedicated_memory_kb, None);

    let nvidia_without_address = DrmCard {
      id: 4,
      vendor: GpuVendor::Nvidia,
      pci_address: None,
    };
    assert!(pci_only_nvidia_addresses(&[nvidia_without_address], pci_only).is_empty());
  }

  #[test]
  fn placeholder_names_are_told_from_model_names() {
    for vendor in [
      GpuVendor::Amd,
      GpuVendor::Intel,
      GpuVendor::Nvidia,
      GpuVendor::Unknown,
    ] {
      let placeholder = resolve_card_identity(vendor, 1, None).name;
      assert!(
        is_placeholder_name("pci:0000:03:00.0", &placeholder),
        "{placeholder}"
      );
    }
    assert!(is_placeholder_name(
      "pci:0000:01:00.0",
      &pci_only_nvidia_name("0000:01:00.0")
    ));

    let model = resolve_card_identity(GpuVendor::Amd, 1, Some(AMD_LSPCI_MODEL)).name;
    assert!(!is_placeholder_name("pci:0000:03:00.0", &model));
    // A model name that carries the suffix of a repeated model.
    assert!(!is_placeholder_name(
      "pci:0000:03:00.0",
      &format!("{model} (card1)")
    ));
  }

  #[test]
  fn cards_of_the_same_model_get_distinct_names() {
    let mut names = [
      "AMD Radeon RX 7900 XTX".to_string(),
      "NVIDIA GeForce RTX 4060".to_string(),
      "AMD Radeon RX 7900 XTX".to_string(),
    ];
    let ids = [0, 1, 2];
    disambiguate_duplicate_names(ids.into_iter().zip(names.iter_mut()));
    assert_eq!(
      names,
      [
        "AMD Radeon RX 7900 XTX (card0)",
        "NVIDIA GeForce RTX 4060",
        "AMD Radeon RX 7900 XTX (card2)",
      ]
    );
  }

  #[test]
  fn amd_card_is_named_from_lspci() {
    let identity = resolve_card_identity(GpuVendor::Amd, 0, Some(AMD_LSPCI_MODEL));
    assert_eq!(identity.name, "AMD Radeon RX 7900 XTX");
    assert_eq!(identity.vendor_label, "AMD");
    assert_eq!(identity.live_source, "DRM (AMD)");
  }

  #[test]
  fn nvidia_card_is_named_from_lspci() {
    let identity = resolve_card_identity(GpuVendor::Nvidia, 0, Some(NVIDIA_LSPCI_MODEL));
    assert_eq!(identity.name, "NVIDIA GeForce RTX 4060");
    assert_eq!(identity.vendor_label, "NVIDIA");
    assert_eq!(identity.live_source, "DRM");
  }

  #[test]
  fn nvidia_card_without_lspci_falls_back_to_a_placeholder_name() {
    let identity = resolve_card_identity(GpuVendor::Nvidia, 1, None);
    assert_eq!(identity.name, "NVIDIA GPU (card1)");
  }

  #[test]
  fn unknown_vendor_card_without_lspci_falls_back_to_a_placeholder_name() {
    let identity = resolve_card_identity(GpuVendor::Unknown, 2, None);
    assert_eq!(identity.name, "GPU (card2)");
    assert_eq!(identity.vendor_label, "Unknown");
    assert_eq!(identity.live_source, "DRM");
  }

  #[test]
  fn intel_card_keeps_its_fixed_live_name() {
    let identity = resolve_card_identity(GpuVendor::Intel, 0, Some(AMD_LSPCI_MODEL));
    assert_eq!(identity.name, "Intel GPU (card0)");
    assert_eq!(identity.live_source, "DRM (Intel)");
  }

  #[test]
  fn every_vendor_resolves_to_an_emitted_identity() {
    // The regression this module carried: a wildcard vendor arm dropped
    // the card instead of emitting it. Every vendor must resolve to a
    // named identity, with or without an lspci model.
    for vendor in [
      GpuVendor::Nvidia,
      GpuVendor::Amd,
      GpuVendor::Intel,
      GpuVendor::Unknown,
    ] {
      for lspci_model in [None, Some(NVIDIA_LSPCI_MODEL)] {
        let identity = resolve_card_identity(vendor, 3, lspci_model);
        assert!(!identity.name.is_empty(), "{vendor:?} must be named");
        assert!(!identity.vendor_label.is_empty());
        assert!(identity.live_source.starts_with("DRM"));
      }
    }
  }

  #[test]
  fn select_headline_hwmon_temperature_prefers_edge_then_junction_regardless_of_order() {
    let readings = vec![
      models::hardware::NameValue {
        name: "card0 Mem".to_string(),
        value: 74,
      },
      models::hardware::NameValue {
        name: "card0 Junction".to_string(),
        value: 81,
      },
      models::hardware::NameValue {
        name: "card0 Edge".to_string(),
        value: 62,
      },
    ];
    assert_eq!(select_headline_hwmon_temperature(&readings), Some(62.0));

    let without_edge = vec![
      models::hardware::NameValue {
        name: "card0 Mem".to_string(),
        value: 74,
      },
      models::hardware::NameValue {
        name: "card0 Junction".to_string(),
        value: 81,
      },
    ];
    assert_eq!(select_headline_hwmon_temperature(&without_edge), Some(81.0));

    let fallback_only = vec![models::hardware::NameValue {
      name: "card0 temp1".to_string(),
      value: 55,
    }];
    assert_eq!(
      select_headline_hwmon_temperature(&fallback_only),
      Some(55.0)
    );
    assert_eq!(select_headline_hwmon_temperature(&[]), None);
  }

  // ── a captured machine ──

  /// The Dell Inspiron 5405 capture: a Renoir APU whose only DRM card is
  /// `card1`, with one `edge` sensor in its amdgpu hwmon.
  #[tokio::test]
  async fn a_captured_renoir_apu_is_read_as_card1() {
    use crate::providers::linux::captured::{Capture, DELL_INSPIRON_5405};

    let capture = Capture::load(DELL_INSPIRON_5405);
    let sys = capture.sys();
    let lspci: &'static str = capture.stdout(&["lspci", "-vmm", "-D"]).unwrap().leak();
    let tools = RecordedTools {
      lspci: Some(lspci),
      intel_usage: None,
      nvidia: |_| None,
      nvml_installed: true,
      nvidia_requests: Arc::default(),
    };
    let name = "AMD Radeon Vega Series / Radeon Vega Mobile Series";

    assert_eq!(
      get_gpu_info_at(&sys, &tools).await.unwrap(),
      [models::hardware::GraphicInfo {
        id: "card1".into(),
        name: name.into(),
        vendor_name: "AMD".into(),
        clock: 0,
        memory_size: "512.0 MB".into(),
        memory_size_dedicated: "512.0 MB".into(),
        core_count: None,
      }]
    );
    assert_eq!(
      sample_gpus_at(&sys, &tools).await,
      [models::GpuSample {
        // An APU has no `freq2_input`; the memory clock is the active
        // `pp_dpm_mclk` level.
        clocks: GpuClocks::from_driver_mhz(Some(400), Some(1200)),
        ..sample(
          "pci:0000:03:00.0",
          name,
          Some(0.0),
          Some(38.0),
          None,
          "DRM (AMD)"
        )
      }]
    );
    assert_eq!(
      get_gpu_temperature_at(&sys).unwrap(),
      [models::hardware::NameValue {
        name: "card1 Edge".into(),
        value: 38,
      }]
    );
  }
}
