use nvml_wrapper::{
  Device, Nvml,
  enum_wrappers::device::{Clock, TemperatureSensor},
  error::{Bits, NvmlError, nvml_try},
};
use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::Duration;
use tokio::sync::{Semaphore, mpsc, oneshot};
use tokio::time::{Instant, timeout_at};

use super::drm_sys;
use crate::models::{GpuClockLimits, GpuClocks, GpuPower};
use crate::providers::{nvml_clock_limits, nvml_power};
use crate::utils::sync::lock_unpoisoned;

const PCI_SYSFS: &str = "/sys/bus/pci";
// Leave the rest of the one-second collector cycle time for other providers.
const NVML_WAIT_BUDGET: Duration = Duration::from_millis(500);
// One stalled GPU leaves a worker for healthy GPUs without starting a native
// thread for every device if the driver itself stops responding.
const DEVICE_WORKER_LIMIT: usize = 2;
static DEVICE_WORKERS: DeviceWorkers = DeviceWorkers::new();

/// List display functions already bound to the NVIDIA driver, including
/// compute GPUs whose NVIDIA DRM module is absent, from `pci`, which is
/// `/sys/bus/pci` on a running system.
pub(crate) fn pci_display_addresses_at(pci: &Path) -> Vec<String> {
  let Ok(entries) = fs::read_dir(pci.join("drivers/nvidia")) else {
    return Vec::new();
  };
  let mut addresses: Vec<_> = entries
    .flatten()
    .filter_map(|entry| {
      let name = entry.file_name();
      let address = drm_sys::parse_pci_address_from_device_link(name.to_str()?)?;
      let device = pci.join("devices").join(address);
      let vendor = fs::read_to_string(device.join("vendor")).ok()?;
      let class = fs::read_to_string(device.join("class")).ok()?;
      let class = class.trim().strip_prefix("0x")?;
      let is_display = class.len() == 6
        && class.starts_with("03")
        && class.bytes().all(|byte| byte.is_ascii_hexdigit());
      (vendor.trim() == "0x10de" && is_display).then(|| address.to_ascii_lowercase())
    })
    .collect();
  addresses.sort_unstable();
  addresses
}

fn pci_adapter_ready(pci: &Path, address: &str) -> bool {
  let device = pci.join("devices").join(address);
  fs::read_link(device.join("driver")).is_ok_and(|driver| {
    driver.file_name().and_then(|name| name.to_str()) == Some("nvidia")
  }) && fs::read_to_string(device.join("power/runtime_status"))
    .is_ok_and(|status| status.trim() == "active")
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct NvidiaReadings {
  pub(crate) usage: Option<f32>,
  pub(crate) temperature: Option<f32>,
  pub(crate) dedicated_memory_kb: Option<f32>,
  pub(crate) clocks: GpuClocks,
  pub(crate) clock_limits: GpuClockLimits,
  pub(crate) power: GpuPower,
  /// The highest fan speed in percent, which can exceed 100. 0 is a stopped fan.
  pub(crate) cooler_level: Option<u32>,
}

impl NvidiaReadings {
  fn from_nvml(
    usage_percent: Option<u32>,
    temperature_c: Option<u32>,
    memory_bytes: Option<(u64, u64)>,
    clocks: GpuClocks,
    clock_limits: GpuClockLimits,
    power: GpuPower,
    cooler_level: Option<u32>,
  ) -> Option<Self> {
    let readings = Self {
      usage: usage_percent
        .filter(|&value| value <= 100)
        .map(|value| value as f32),
      temperature: temperature_c
        .filter(|&value| value != u32::MAX)
        .map(|value| value as f32),
      dedicated_memory_kb: memory_bytes
        .filter(|&(used, total)| total > 0 && used <= total)
        .map(|(used, _)| used as f32 / 1024.0),
      clocks,
      clock_limits,
      power,
      cooler_level,
    };
    (readings != Self::default()).then_some(readings)
  }
}

/// The NVML library is not installed, as with the nouveau driver, so there is
/// no path to any NVML reading. Every other failure can pass and is retried.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct NvmlNotInstalled;

/// Look up only the positively identified NVIDIA functions requested by the collector.
pub(crate) async fn sample(
  pci_addresses: Vec<String>,
  pci_only_addresses: &[String],
) -> Result<HashMap<String, NvidiaReadings>, NvmlNotInstalled> {
  let pci = Path::new(PCI_SYSFS);
  let pci_only_addresses: Vec<_> = pci_only_addresses
    .iter()
    .filter(|address| pci_adapter_ready(pci, address))
    .cloned()
    .collect();
  if pci_addresses.is_empty() && pci_only_addresses.is_empty() {
    return Ok(HashMap::new());
  }

  // In the opt-in MPS view, multiple locality domains can share a physical
  // PCI address. NVML returns the first domain's handle and memory readings.
  let mps_enumeration = std::env::var("NVML_MPS_DEVICE_ENUMERATION").ok();
  if !physical_nvml_view(mps_enumeration.as_deref()) {
    return Ok(HashMap::new());
  }
  let deadline = Instant::now() + NVML_WAIT_BUDGET;
  let Some(nvml) = initialized_nvml(deadline).await? else {
    return Ok(HashMap::new());
  };
  let mut addresses = pci_addresses;
  addresses.extend(pci_only_addresses.iter().cloned());
  let readings = DEVICE_WORKERS
    .sample(addresses, deadline, move |address| {
      read_if_active(
        address,
        |address| {
          if pci_only_addresses
            .iter()
            .any(|pci_only| pci_only == address)
          {
            !pci_adapter_ready(pci, address)
          } else {
            drm_sys::pci_runtime_suspended(address)
          }
        },
        |address| {
          let device = nvml.device_by_pci_bus_id(address).ok()?;
          NvidiaReadings::from_nvml(
            device.utilization_rates().ok().map(|value| value.gpu),
            device.temperature(TemperatureSensor::Gpu).ok(),
            read_memory(&device),
            GpuClocks::from_driver_mhz(
              device.clock_info(Clock::Graphics).ok(),
              device.clock_info(Clock::Memory).ok(),
            ),
            read_clock_limits(&device),
            power_from_nvml(device.power_usage()),
            read_cooler_level(&device),
          )
        },
      )
    })
    .await;
  Ok(readings)
}

/// The shared NVML session, or `None` while it is not ready yet.
async fn initialized_nvml(
  deadline: Instant,
) -> Result<Option<&'static Nvml>, NvmlNotInstalled> {
  static NVML: OnceLock<Nvml> = OnceLock::new();
  static INITIALIZING: Semaphore = Semaphore::const_new(1);
  if let Some(nvml) = NVML.get() {
    return Ok(Some(nvml));
  }
  let Ok(permit) = INITIALIZING.try_acquire() else {
    return Ok(None);
  };
  if let Some(nvml) = NVML.get() {
    return Ok(Some(nvml));
  }
  let (sender, receiver) = oneshot::channel();
  let spawned = thread::Builder::new()
    .name("nvml-init".into())
    .spawn(move || {
      // Keep a late success for later cycles and let a failed init retry.
      let nvml =
        ready_nvml(Nvml::init()).map(|nvml| nvml.map(|nvml| NVML.get_or_init(|| nvml)));
      drop(permit);
      let _ = sender.send(nvml);
    });
  if spawned.is_err() {
    return Ok(None);
  }
  match timeout_at(deadline, receiver).await {
    Ok(Ok(nvml)) => nvml,
    // Still initializing, or the thread ended without an answer.
    Ok(Err(_)) | Err(_) => Ok(None),
  }
}

/// Tell a missing NVML library apart from an initialization that can still
/// succeed on a later cycle.
fn ready_nvml(init: Result<Nvml, NvmlError>) -> Result<Option<Nvml>, NvmlNotInstalled> {
  match init {
    Ok(nvml) => Ok(Some(nvml)),
    // The wrapper reports this only when it cannot open the library.
    Err(NvmlError::LibloadingError(_)) => Err(NvmlNotInstalled),
    Err(_) => Ok(None),
  }
}

fn physical_nvml_view(mps_enumeration: Option<&str>) -> bool {
  mps_enumeration != Some("1")
}

struct DeviceWorkers {
  slots: Semaphore,
  active: Mutex<Vec<String>>,
}

impl DeviceWorkers {
  const fn new() -> Self {
    Self {
      slots: Semaphore::const_new(DEVICE_WORKER_LIMIT),
      active: Mutex::new(Vec::new()),
    }
  }

  fn claim<'a>(&'a self, address: &'a str) -> Option<ActiveDevice<'a>> {
    let mut active = lock_unpoisoned(&self.active);
    if active.iter().any(|candidate| candidate == address) {
      return None;
    }
    active.push(address.to_owned());
    Some(ActiveDevice {
      address,
      devices: &self.active,
    })
  }

  async fn sample(
    &'static self,
    mut addresses: Vec<String>,
    deadline: Instant,
    read: impl Fn(&str) -> Option<NvidiaReadings> + Send + Sync + 'static,
  ) -> HashMap<String, NvidiaReadings> {
    {
      let active = lock_unpoisoned(&self.active);
      addresses.retain(|address| !active.contains(address));
    }
    let worker_count = addresses.len().min(DEVICE_WORKER_LIMIT);
    let addresses = Arc::new(Mutex::new(addresses.into_iter()));
    let read = Arc::new(read);
    let (sender, mut receiver) = mpsc::unbounded_channel();
    for _ in 0..worker_count {
      let Ok(permit) = self.slots.try_acquire() else {
        break;
      };
      let addresses = Arc::clone(&addresses);
      let read = Arc::clone(&read);
      let sender = sender.clone();
      // Neither timeout nor caller cancellation releases a slot or a device
      // claim while native code is running. Tokio shutdown can still proceed.
      let _ = thread::Builder::new()
        .name("nvml-sample".into())
        .spawn(move || {
          let _permit = permit;
          while !sender.is_closed() && Instant::now() < deadline {
            let address = lock_unpoisoned(&addresses).next();
            let Some(address) = address else { break };
            let readings = {
              let Some(_device) = self.claim(&address) else {
                continue;
              };
              read(&address)
            };
            if let Some(readings) = readings {
              let _ = sender.send((address, readings));
            }
          }
        });
    }
    drop(sender);

    let mut samples = HashMap::new();
    while let Ok(Some((address, readings))) = timeout_at(deadline, receiver.recv()).await
    {
      samples.insert(address, readings);
    }
    samples
  }
}

struct ActiveDevice<'a> {
  address: &'a str,
  devices: &'a Mutex<Vec<String>>,
}

impl Drop for ActiveDevice<'_> {
  fn drop(&mut self) {
    lock_unpoisoned(self.devices).retain(|address| address != self.address);
  }
}

fn read_if_active(
  address: &str,
  is_suspended: impl FnOnce(&str) -> bool,
  read: impl FnOnce(&str) -> Option<NvidiaReadings>,
) -> Option<NvidiaReadings> {
  // Initialization and earlier lookups can outlast the DRM snapshot.
  if is_suspended(address) {
    return None;
  }
  read(address)
}

fn read_clock_limits(device: &Device<'_>) -> GpuClockLimits {
  // The strict query hands back the raw bits when it meets an unknown one; the
  // other query would drop it.
  clock_limits_from_nvml(
    device
      .current_throttle_reasons_strict()
      .map(|reasons| reasons.bits()),
  )
}

fn clock_limits_from_nvml(reasons: Result<u64, NvmlError>) -> GpuClockLimits {
  match reasons {
    Ok(bits) | Err(NvmlError::IncorrectBits(Bits::U64(bits))) => {
      nvml_clock_limits::from_event_reasons(bits)
    }
    Err(NvmlError::NotSupported | NvmlError::FailedToLoadSymbol(_)) => {
      GpuClockLimits::Unsupported
    }
    Err(_) => GpuClockLimits::Unknown,
  }
}

/// The library or the GPU has no such reading, so asking again cannot help.
fn is_unsupported(error: &NvmlError) -> bool {
  matches!(
    error,
    NvmlError::NotSupported
      | NvmlError::FunctionNotFound
      | NvmlError::FailedToLoadSymbol(_)
  )
}

fn power_from_nvml(milliwatts: Result<u32, NvmlError>) -> GpuPower {
  match milliwatts {
    Ok(milliwatts) => nvml_power::from_milliwatts(milliwatts),
    Err(error) if is_unsupported(&error) => GpuPower::Unsupported,
    Err(_) => GpuPower::Unknown,
  }
}

fn read_cooler_level(device: &Device<'_>) -> Option<u32> {
  highest_fan_speed(
    device.num_fans(),
    |fan| device.fan_speed(fan),
    || {
      let read = device.nvml().lib().nvmlDeviceGetFanSpeed.as_ref().ok()?;
      let mut speed = 0;
      // SAFETY: The handle belongs to this NVML instance and the query writes
      // one unsigned integer.
      unsafe { nvml_try(read(device.handle(), &mut speed)).ok()? };
      Some(speed)
    },
  )
}

/// The highest speed of a card's fans in percent. It is absent when one fan
/// does not answer, because that fan could be the fastest.
fn highest_fan_speed(
  count: Result<u32, NvmlError>,
  indexed: impl FnMut(u32) -> Result<u32, NvmlError>,
  unindexed: impl FnOnce() -> Option<u32>,
) -> Option<u32> {
  // NVML gives a percentage of the fan's rated maximum, which a card can exceed.
  const MAX_PLAUSIBLE_PERCENT: u32 = 200;
  let speeds = count.and_then(|count| (0..count).map(indexed).collect::<Result<_, _>>());
  let speeds: Vec<u32> = match speeds {
    Ok(speeds) => speeds,
    Err(error) if is_unsupported(&error) => vec![unindexed()?],
    Err(_) => return None,
  };
  speeds
    .into_iter()
    .max()
    .filter(|&percent| percent <= MAX_PLAUSIBLE_PERCENT)
}

fn read_memory(device: &Device<'_>) -> Option<(u64, u64)> {
  memory_with_legacy_fallback(
    device
      .memory_info()
      .map(|memory| (memory.used, memory.total)),
    || {
      let read = device.nvml().lib().nvmlDeviceGetMemoryInfo.as_ref().ok()?;
      let mut memory = std::mem::MaybeUninit::zeroed();
      // SAFETY: The handle belongs to this NVML instance and the generated
      // binding accepts the zeroed v1 integer-only memory record.
      let memory = unsafe {
        nvml_try(read(device.handle(), memory.as_mut_ptr())).ok()?;
        memory.assume_init()
      };
      Some((memory.used, memory.total))
    },
  )
}

fn memory_with_legacy_fallback(
  modern: Result<(u64, u64), NvmlError>,
  legacy: impl FnOnce() -> Option<(u64, u64)>,
) -> Option<(u64, u64)> {
  match modern {
    Ok(memory) => Some(memory),
    // Drivers before R510 only export the v1 entry point. An error from
    // an available v2 query still describes that device's availability.
    Err(NvmlError::FailedToLoadSymbol(_)) => legacy(),
    Err(_) => None,
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::os::unix::fs::symlink;

  fn bound_pci_fixture(
    pci: &Path,
    address: &str,
    vendor: &str,
    class: &str,
  ) -> std::path::PathBuf {
    let driver = pci.join("drivers/nvidia");
    let device = pci.join("devices").join(address);
    fs::create_dir_all(&driver).unwrap();
    fs::create_dir_all(device.join("power")).unwrap();
    fs::write(device.join("vendor"), vendor).unwrap();
    fs::write(device.join("class"), class).unwrap();
    symlink(&driver, device.join("driver")).unwrap();
    symlink(&device, driver.join(address)).unwrap();
    device
  }

  #[test]
  fn discovers_only_bound_nvidia_display_functions_with_full_addresses() {
    let directory = tempfile::tempdir().unwrap();
    let pci = directory.path();
    assert!(pci_display_addresses_at(pci).is_empty());

    bound_pci_fixture(pci, "0001:01:00.0", "0x10de\n", "0x030200\n");
    bound_pci_fixture(pci, "0000:01:00.0", "0x10de\n", "0x030000\n");
    bound_pci_fixture(pci, "0000:01:00.1", "0x10de\n", "0x040300\n");
    bound_pci_fixture(pci, "0000:02:00.0", "0x1002\n", "0x030000\n");
    bound_pci_fixture(pci, "0000:03:00.0", "0x10de\n", "0x0300XX\n");
    bound_pci_fixture(pci, "04:00.0", "0x10de\n", "0x030000\n");
    let unbound = bound_pci_fixture(pci, "0000:05:00.0", "0x10de\n", "0x030000\n");
    fs::remove_file(pci.join("drivers/nvidia/0000:05:00.0")).unwrap();
    fs::remove_file(unbound.join("driver")).unwrap();

    assert_eq!(
      pci_display_addresses_at(pci),
      ["0000:01:00.0", "0001:01:00.0"]
    );
  }

  #[test]
  fn pci_only_lookup_rechecks_binding_and_positive_activity() {
    let directory = tempfile::tempdir().unwrap();
    let pci = directory.path();
    let address = "0000:01:00.0";
    let device = bound_pci_fixture(pci, address, "0x10de\n", "0x030200\n");
    let status = device.join("power/runtime_status");
    assert!(!pci_adapter_ready(pci, address));
    for runtime in [
      "suspended",
      "suspending",
      "resuming",
      "unsupported",
      "error",
    ] {
      fs::write(&status, runtime).unwrap();
      assert!(!pci_adapter_ready(pci, address));
    }
    fs::write(&status, "active\n").unwrap();
    assert!(pci_adapter_ready(pci, address));
    fs::remove_file(device.join("driver")).unwrap();
    symlink(pci.join("drivers/nouveau"), device.join("driver")).unwrap();
    assert!(!pci_adapter_ready(pci, address));
  }

  #[test]
  fn refuses_pci_attribution_in_the_opt_in_mps_view() {
    assert!(!physical_nvml_view(Some("1")));
    for physical_view in [None, Some(""), Some("0")] {
      assert!(physical_nvml_view(physical_view));
    }
  }

  #[tokio::test]
  async fn a_stalled_first_device_does_not_hide_siblings_or_accumulate_retries() {
    static WORKERS: DeviceWorkers = DeviceWorkers::new();
    let (release, blocked) = std::sync::mpsc::channel();
    let blocked = Mutex::new(blocked);
    let first = "0000:01:00.0";
    let second = "0000:02:00.0";
    let third = "0000:03:00.0";
    let budget = Duration::from_millis(250);
    let addresses = || [first, second, third].map(str::to_owned).to_vec();

    let samples = WORKERS
      .sample(addresses(), Instant::now() + budget, move |address| {
        if address == first {
          let _ = blocked.lock().unwrap().recv();
        }
        NvidiaReadings::from_nvml(
          Some(17),
          None,
          None,
          GpuClocks::default(),
          GpuClockLimits::Unknown,
          GpuPower::Unknown,
          None,
        )
      })
      .await;

    assert_eq!(samples.len(), 2);
    assert_eq!(samples[second].usage, Some(17.0));
    assert_eq!(samples[third].usage, Some(17.0));
    assert!(!samples.contains_key(first));
    assert_eq!(WORKERS.slots.available_permits(), 1);

    let next = WORKERS
      .sample(addresses(), Instant::now() + budget, |_| {
        NvidiaReadings::from_nvml(
          Some(18),
          None,
          None,
          GpuClocks::default(),
          GpuClockLimits::Unknown,
          GpuPower::Unknown,
          None,
        )
      })
      .await;
    assert_eq!(next.len(), 2);
    assert_eq!(next[second].usage, Some(18.0));
    assert!(!next.contains_key(first));

    release.send(()).unwrap();
    let permit = tokio::time::timeout(
      Duration::from_secs(2),
      WORKERS.slots.acquire_many(DEVICE_WORKER_LIMIT as u32),
    )
    .await
    .unwrap()
    .unwrap();
    drop(permit);
    let samples = WORKERS
      .sample(addresses(), Instant::now() + budget, |_| {
        NvidiaReadings::from_nvml(
          Some(19),
          None,
          None,
          GpuClocks::default(),
          GpuClockLimits::Unknown,
          GpuPower::Unknown,
          None,
        )
      })
      .await;
    assert_eq!(samples.len(), 3);
    assert_eq!(samples[first].usage, Some(19.0));
  }

  #[tokio::test]
  async fn a_driver_stall_cannot_start_more_than_two_workers() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    static WORKERS: DeviceWorkers = DeviceWorkers::new();
    static STARTED: AtomicUsize = AtomicUsize::new(0);
    let (release, blocked) = std::sync::mpsc::channel::<()>();
    let blocked = Mutex::new(blocked);
    let addresses = || {
      ["0000:01:00.0", "0000:02:00.0", "0000:03:00.0"]
        .map(str::to_owned)
        .to_vec()
    };
    let budget = Duration::from_millis(250);

    let samples = WORKERS
      .sample(addresses(), Instant::now() + budget, move |_| {
        STARTED.fetch_add(1, Ordering::Relaxed);
        let _ = blocked.lock().unwrap().recv();
        None
      })
      .await;
    assert!(samples.is_empty());
    assert_eq!(STARTED.load(Ordering::Relaxed), DEVICE_WORKER_LIMIT);

    let samples = WORKERS
      .sample(addresses(), Instant::now() + budget, |_| {
        STARTED.fetch_add(1, Ordering::Relaxed);
        NvidiaReadings::from_nvml(
          Some(1),
          None,
          None,
          GpuClocks::default(),
          GpuClockLimits::Unknown,
          GpuPower::Unknown,
          None,
        )
      })
      .await;
    assert!(samples.is_empty());
    assert_eq!(STARTED.load(Ordering::Relaxed), DEVICE_WORKER_LIMIT);
    drop(release);
  }

  #[test]
  fn only_a_missing_library_means_nvml_is_not_installed() {
    let missing = Nvml::builder()
      .lib_path("libhardviz-no-such-nvml.so.1".as_ref())
      .init();
    assert!(matches!(ready_nvml(missing), Err(NvmlNotInstalled)));

    for transient in [NvmlError::DriverNotLoaded, NvmlError::Unknown] {
      assert!(matches!(ready_nvml(Err(transient)), Ok(None)));
    }
  }

  #[test]
  fn clock_limits_keep_unknown_bits_and_separate_unsupported_from_failed() {
    use crate::models::GpuClockLimitReason::{Other, PowerLimit};

    assert_eq!(
      clock_limits_from_nvml(Ok(0x4)),
      GpuClockLimits::Reported(vec![PowerLimit])
    );
    assert_eq!(
      clock_limits_from_nvml(Err(NvmlError::IncorrectBits(Bits::U64(0x4 | 0x800)))),
      GpuClockLimits::Reported(vec![PowerLimit, Other])
    );
    assert_eq!(
      clock_limits_from_nvml(Err(NvmlError::NotSupported)),
      GpuClockLimits::Unsupported
    );
    assert_eq!(
      clock_limits_from_nvml(Err(NvmlError::GpuLost)),
      GpuClockLimits::Unknown
    );
  }

  #[test]
  fn power_separates_unsupported_from_failed_and_from_zero() {
    assert_eq!(power_from_nvml(Ok(45_000)), GpuPower::Watts(45.0));
    assert_eq!(power_from_nvml(Ok(0)), GpuPower::Watts(0.0));
    for error in [
      NvmlError::NotSupported,
      NvmlError::FunctionNotFound,
      NvmlError::FailedToLoadSymbol("synthetic missing symbol".into()),
    ] {
      assert_eq!(power_from_nvml(Err(error)), GpuPower::Unsupported);
    }
    assert_eq!(power_from_nvml(Err(NvmlError::GpuLost)), GpuPower::Unknown);
  }

  #[test]
  fn a_card_shows_its_fastest_fan_and_a_stopped_fan_reads_zero() {
    let unindexed = || panic!("the indexed query was available");
    let speeds = [30, 130];
    assert_eq!(
      highest_fan_speed(Ok(2), |fan| Ok(speeds[fan as usize]), unindexed),
      Some(130)
    );
    assert_eq!(highest_fan_speed(Ok(2), |_| Ok(0), unindexed), Some(0));
    assert_eq!(highest_fan_speed(Ok(1), |_| Ok(200), unindexed), Some(200));
    assert_eq!(highest_fan_speed(Ok(1), |_| Ok(201), unindexed), None);
    assert_eq!(highest_fan_speed(Ok(0), |_| Ok(50), unindexed), None);
  }

  #[test]
  fn a_failed_fan_read_is_unavailable_and_not_retried_without_an_index() {
    let unindexed = || panic!("the indexed query was available");
    let one_fails = |fan| {
      if fan == 0 {
        Ok(40)
      } else {
        Err(NvmlError::Unknown)
      }
    };
    assert_eq!(highest_fan_speed(Ok(2), one_fails, unindexed), None);
    assert_eq!(
      highest_fan_speed(Err(NvmlError::GpuLost), |_| Ok(40), unindexed),
      None
    );
  }

  #[test]
  fn a_driver_without_the_indexed_fan_query_reads_one_fan() {
    let missing = || NvmlError::FailedToLoadSymbol("synthetic missing symbol".into());
    assert_eq!(
      highest_fan_speed(Err(missing()), |_| Ok(1), || Some(55)),
      Some(55)
    );
    assert_eq!(
      highest_fan_speed(Ok(2), |_| Err(NvmlError::NotSupported), || Some(0)),
      Some(0)
    );
    assert_eq!(highest_fan_speed(Err(missing()), |_| Ok(1), || None), None);
  }

  #[test]
  fn keeps_partial_readings_and_distinguishes_idle_from_unavailable() {
    assert_eq!(
      NvidiaReadings::from_nvml(
        Some(0),
        None,
        Some((4096, 8192)),
        GpuClocks::default(),
        GpuClockLimits::Unknown,
        GpuPower::Unknown,
        None
      ),
      Some(NvidiaReadings {
        usage: Some(0.0),
        temperature: None,
        dedicated_memory_kb: Some(4.0),
        clocks: GpuClocks::default(),
        clock_limits: GpuClockLimits::Unknown,
        ..NvidiaReadings::default()
      })
    );
    assert_eq!(
      NvidiaReadings::from_nvml(
        None,
        Some(68),
        Some((0, 8192)),
        GpuClocks::default(),
        GpuClockLimits::Unknown,
        GpuPower::Unknown,
        None
      ),
      Some(NvidiaReadings {
        usage: None,
        temperature: Some(68.0),
        dedicated_memory_kb: Some(0.0),
        clocks: GpuClocks::default(),
        clock_limits: GpuClockLimits::Unknown,
        ..NvidiaReadings::default()
      })
    );
    assert_eq!(
      NvidiaReadings::from_nvml(
        None,
        None,
        None,
        GpuClocks::default(),
        GpuClockLimits::Unknown,
        GpuPower::Unknown,
        None
      ),
      None
    );

    let clocks = GpuClocks::from_driver_mhz(Some(210), Some(405));
    assert_eq!(
      NvidiaReadings::from_nvml(
        None,
        None,
        None,
        clocks,
        GpuClockLimits::Unknown,
        GpuPower::Unknown,
        None
      ),
      Some(NvidiaReadings {
        clocks,
        ..NvidiaReadings::default()
      })
    );
  }

  #[test]
  fn rejects_out_of_range_and_unavailable_values_independently() {
    assert_eq!(
      NvidiaReadings::from_nvml(
        Some(101),
        Some(u32::MAX),
        Some((9, 8)),
        GpuClocks::default(),
        GpuClockLimits::Unknown,
        GpuPower::Unknown,
        None
      ),
      None
    );
    assert_eq!(
      NvidiaReadings::from_nvml(
        Some(100),
        Some(0),
        Some((0, 0)),
        GpuClocks::default(),
        GpuClockLimits::Unknown,
        GpuPower::Unknown,
        None
      ),
      Some(NvidiaReadings {
        usage: Some(100.0),
        temperature: Some(0.0),
        dedicated_memory_kb: None,
        clocks: GpuClocks::default(),
        clock_limits: GpuClockLimits::Unknown,
        ..NvidiaReadings::default()
      })
    );
  }

  #[tokio::test]
  async fn one_failed_device_preserves_sibling_results_by_full_pci_address() {
    static WORKERS: DeviceWorkers = DeviceWorkers::new();
    // Synthetic devices with the same slot on separate PCI domains and a
    // nonzero PCI function. NVML lookup takes the complete DRM address.
    let samples = WORKERS
      .sample(
        ["0001:01:00.0", "0000:01:00.0", "0000:01:00.1"]
          .map(str::to_string)
          .to_vec(),
        Instant::now() + Duration::from_secs(2),
        |address| match address {
          "0000:01:00.0" => NvidiaReadings::from_nvml(
            Some(12),
            Some(51),
            None,
            GpuClocks::default(),
            GpuClockLimits::Unknown,
            GpuPower::Unknown,
            None,
          ),
          "0000:01:00.1" => NvidiaReadings::from_nvml(
            None,
            Some(62),
            None,
            GpuClocks::default(),
            GpuClockLimits::Unknown,
            GpuPower::Unknown,
            None,
          ),
          "0001:01:00.0" => None,
          _ => unreachable!(),
        },
      )
      .await;

    assert_eq!(samples.len(), 2);
    assert_eq!(samples["0000:01:00.0"].usage, Some(12.0));
    assert_eq!(samples["0000:01:00.1"].temperature, Some(62.0));
    assert!(!samples.contains_key("0001:01:00.0"));
  }

  #[test]
  fn skips_a_card_that_suspended_after_selection() {
    let suspended = read_if_active(
      "0000:01:00.0",
      |_| true,
      |_| panic!("unexpected lookup after suspend"),
    );
    assert!(suspended.is_none());
    let active = read_if_active(
      "0000:02:00.0",
      |_| false,
      |address| {
        assert_eq!(address, "0000:02:00.0");
        NvidiaReadings::from_nvml(
          Some(12),
          None,
          None,
          GpuClocks::default(),
          GpuClockLimits::Unknown,
          GpuPower::Unknown,
          None,
        )
      },
    );
    assert_eq!(active.unwrap().usage, Some(12.0));
  }

  #[test]
  fn uses_legacy_memory_only_if_the_modern_symbol_is_missing() {
    let legacy = || Some((4096, 8192));
    let missing = || Err(NvmlError::FailedToLoadSymbol("synthetic missing v2".into()));
    let unexpected_fallback = || panic!("v2 was available");

    assert_eq!(
      memory_with_legacy_fallback(Ok((0, 8192)), unexpected_fallback),
      Some((0, 8192))
    );
    assert_eq!(memory_with_legacy_fallback(missing(), legacy), legacy());
    assert_eq!(memory_with_legacy_fallback(missing(), || None), None);
    for error in [
      NvmlError::NotSupported,
      NvmlError::NoPermission,
      NvmlError::GpuLost,
    ] {
      assert_eq!(
        memory_with_legacy_fallback(Err(error), unexpected_fallback),
        None
      );
    }
  }
}
