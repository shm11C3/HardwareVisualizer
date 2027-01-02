use crate::log_debug;
use crate::models::hardware::{MemoryInfo, MotherboardInfo, NetworkInfo};
use crate::utils;
use crate::utils::formatter;
use crate::utils::sync::lock_unpoisoned;

use serde::Deserialize;
use serde::de::DeserializeOwned;
use std::net::IpAddr;
use std::sync::Mutex;
use std::sync::mpsc::{Receiver, RecvTimeoutError, TryRecvError, channel};
use std::thread;
use std::time::Duration;
use wmi::WMIConnection;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Win32PhysicalMemory {
  capacity: u64,
  /// What the module is rated for.
  speed: u32,
  /// What the firmware set it to, which an overclocking profile changes. 0 when unknown.
  configured_clock_speed: Option<u32>,
  memory_type: Option<u16>,
  smbios_memory_type: Option<u16>,
}

impl Win32PhysicalMemory {
  fn clock(&self) -> u32 {
    self
      .configured_clock_speed
      .filter(|&clock| clock > 0)
      .unwrap_or(self.speed)
  }
}

/// The two `Win32_PhysicalMemory` properties a sensor safety gate reads. Both
/// stay optional so an absent or null value reaches the gate as such.
#[derive(Debug, Deserialize)]
pub(crate) struct Win32PhysicalMemoryType {
  #[serde(rename = "Capacity")]
  pub(crate) capacity: Option<u64>,
  #[serde(rename = "SMBIOSMemoryType")]
  pub(crate) smbios_memory_type: Option<u32>,
}

const DEFAULT_NAMESPACE: &str = "ROOT\\CIMV2";

type QueryResult<T> = Result<Vec<T>, String>;

/// At most one WMI worker per query site. `raw_query` waits without a
/// deadline and cannot be cancelled, so a worker that outlives its caller's
/// wait is kept. The next call waits on that worker instead of starting
/// another, and a new worker starts only after the previous one has
/// returned its result.
struct SingleFlightQuery<T> {
  pending: Mutex<Option<Receiver<QueryResult<T>>>>,
}

impl<T> SingleFlightQuery<T> {
  const fn new() -> Self {
    Self {
      pending: Mutex::new(None),
    }
  }

  /// Wait at most `timeout` for the outstanding worker, or for a worker that
  /// `start` launches when none is outstanding. A timeout keeps the worker
  /// for the next call and is reported as a failed query.
  fn run(
    &self,
    start: impl FnOnce() -> Receiver<QueryResult<T>>,
    timeout: Duration,
  ) -> QueryResult<T> {
    let mut pending = lock_unpoisoned(&self.pending);
    let receiver = pending.take().unwrap_or_else(start);
    match receiver.recv_timeout(timeout) {
      Ok(result) => result,
      Err(RecvTimeoutError::Timeout) => {
        *pending = Some(receiver);
        Err(format!("WMI query did not complete within {timeout:?}"))
      }
      Err(RecvTimeoutError::Disconnected) => {
        Err("WMI query worker ended without a result".to_string())
      }
    }
  }

  /// Like [`Self::run`], for values that change while the app runs: an answer
  /// that arrived while no caller was waiting may be old by now, so it is
  /// dropped. An answer that arrives during this wait is returned even when an
  /// earlier call started the worker; dropping it too would leave a WMI that
  /// always needs longer than `timeout` without any answer.
  fn run_current(
    &self,
    start: impl FnOnce() -> Receiver<QueryResult<T>>,
    timeout: Duration,
  ) -> QueryResult<T> {
    {
      let mut pending = lock_unpoisoned(&self.pending);
      if pending
        .as_ref()
        .is_some_and(|late| !matches!(late.try_recv(), Err(TryRecvError::Empty)))
      {
        *pending = None;
      }
    }
    self.run(start, timeout)
  }
}

/// How long a hardware inventory query waits for WMI. Without a limit, one
/// hung query kept the whole inventory from loading (#1937). The value is a
/// generous choice, not a measured one: giving up early hides hardware that a
/// slow machine would still have reported.
const INVENTORY_QUERY_TIMEOUT: Duration = Duration::from_secs(30);

static PHYSICAL_MEMORY_TYPE_QUERY: SingleFlightQuery<Win32PhysicalMemoryType> =
  SingleFlightQuery::new();

/// Query `Capacity` and `SMBIOSMemoryType` of every instance, waiting at most
/// `timeout`. A query that does not finish in time is reported as failed,
/// and at most one such query runs at a time in the process.
pub(crate) fn query_physical_memory_types(
  timeout: Duration,
) -> Result<Vec<Win32PhysicalMemoryType>, String> {
  PHYSICAL_MEMORY_TYPE_QUERY.run(
    || {
      spawn_wmi_query(
        "SELECT Capacity, SMBIOSMemoryType FROM Win32_PhysicalMemory".into(),
      )
    },
    timeout,
  )
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Win32PhysicalMemoryArray {
  memory_devices: Option<u32>,
}

///
/// ## Get memory information
///
pub async fn query_memory_info() -> Result<MemoryInfo, String> {
  memory_info_off_runtime(query_memory_tables).await
}

/// The memory module and memory array rows `query_memory_info` reads.
type MemoryTables = (Vec<Win32PhysicalMemory>, Vec<Win32PhysicalMemoryArray>);

static MEMORY_MODULE_QUERY: SingleFlightQuery<Win32PhysicalMemory> =
  SingleFlightQuery::new();
static MEMORY_ARRAY_QUERY: SingleFlightQuery<Win32PhysicalMemoryArray> =
  SingleFlightQuery::new();

/// Run both WMI queries. Each waits for its worker thread's result.
fn query_memory_tables() -> Result<MemoryTables, String> {
  let physical_memory = MEMORY_MODULE_QUERY.run(
    || {
      spawn_wmi_query(
        "SELECT Capacity, Speed, ConfiguredClockSpeed, MemoryType, SMBIOSMemoryType FROM Win32_PhysicalMemory"
          .into(),
      )
    },
    INVENTORY_QUERY_TIMEOUT,
  )?;
  let physical_memory_array = MEMORY_ARRAY_QUERY.run(
    || spawn_wmi_query("SELECT MemoryDevices FROM Win32_PhysicalMemoryArray".into()),
    INVENTORY_QUERY_TIMEOUT,
  )?;
  Ok((physical_memory, physical_memory_array))
}

/// Read the memory tables on the blocking pool and summarise them. The
/// module query used to wait for its WMI thread on a runtime worker, which
/// held up the tasks queued on that worker until WMI answered (#1937). A
/// panic in `query` is raised again here.
async fn memory_info_off_runtime(
  query: fn() -> Result<MemoryTables, String>,
) -> Result<MemoryInfo, String> {
  let (physical_memory, physical_memory_array) =
    match tokio::task::spawn_blocking(query).await {
      Ok(tables) => tables?,
      Err(error) if error.is_panic() => std::panic::resume_unwind(error.into_panic()),
      // Only a runtime shutting down cancels a blocking task.
      Err(_) => return Err("The runtime shut down before WMI answered".to_string()),
    };

  log_debug!(
    &format!("mem info: {physical_memory:?}"),
    "get_memory_info",
    None::<&str>
  );

  // Win32_PhysicalMemory can come back empty (e.g. soldered RAM that WMI does
  // not enumerate, or a transient WMI service failure). Return an error instead
  // of indexing `[0]` and panicking.
  let first_module = physical_memory
    .first()
    .ok_or_else(|| "Win32_PhysicalMemory returned no entries".to_string())?;

  let memory_info = MemoryInfo {
    size: formatter::format_size(physical_memory.iter().map(|mem| mem.capacity).sum(), 1),
    clock: first_module.clock(),
    clock_unit: "MHz".to_string(),
    memory_count: physical_memory.len() as u32,
    total_slots: physical_memory_array
      .first()
      .and_then(|array| array.memory_devices)
      .unwrap_or(0),
    memory_type: describe_memory_type_with_fallback(
      first_module.memory_type,
      first_module.smbios_memory_type,
    ),
    is_detailed: true,
  };

  Ok(memory_info)
}

#[derive(Deserialize, Debug)]
#[serde(rename_all = "PascalCase")]
struct NetworkAdapterConfiguration {
  description: Option<String>,
  #[serde(rename = "MACAddress")]
  mac_address: Option<String>,
  #[serde(rename = "IPAddress")]
  ip_address: Option<Vec<String>>,
  #[serde(rename = "IPSubnet")]
  ip_subnet: Option<Vec<String>>,
  #[serde(rename = "DefaultIPGateway")]
  default_ip_gateway: Option<Vec<String>>,
}

static NETWORK_ADAPTER_QUERY: SingleFlightQuery<NetworkAdapterConfiguration> =
  SingleFlightQuery::new();

pub fn query_network_info() -> Result<Vec<NetworkInfo>, String> {
  let results = NETWORK_ADAPTER_QUERY.run_current(
    || {
      spawn_wmi_query(
        "SELECT Description, MACAddress, IPAddress, IPSubnet, DefaultIPGateway FROM Win32_NetworkAdapterConfiguration WHERE IPEnabled = TRUE".into(),
      )
    },
    INVENTORY_QUERY_TIMEOUT,
  )?;

  log_debug!(
    &format!("Network adapter configuration data: {results:?}"),
    "query_network_info",
    None::<&str>
  );

  let network_info: Result<Vec<NetworkInfo>, String> = results
    .into_iter()
    .map(|adapter| -> Result<NetworkInfo, String> {
      // Separate IPv4 and IPv6
      let (ipv4, ipv6): (Vec<_>, Vec<_>) = adapter
        .ip_address
        .unwrap_or_default()
        .into_iter()
        .filter_map(|ip| ip.parse::<IpAddr>().ok())
        .partition(|ip| matches!(ip, IpAddr::V4(_))); // Separate IPv4 and IPv6

      // Split IPv6 addresses
      let (link_local_ipv6, normal_ipv6): (Vec<_>, Vec<_>) =
        ipv6.into_iter().partition(|ip| match ip {
          IpAddr::V6(v6) if utils::ip::is_unicast_link_local(v6) => true, // Link-local
          _ => false,
        });

      // Get IPv4 subnet
      let ipv4_subnet: Vec<String> = adapter
        .ip_subnet
        .unwrap_or_default()
        .into_iter()
        .filter(|subnet| subnet.contains('.')) // Verify IPv4 format
        .collect();

      // Split default gateways into IPv4 and IPv6
      let (default_ipv4_gateway, default_ipv6_gateway): (Vec<_>, Vec<_>) = adapter
        .default_ip_gateway
        .unwrap_or_default()
        .into_iter()
        .filter_map(|ip| ip.parse::<IpAddr>().ok())
        .partition(|ip| matches!(ip, IpAddr::V4(_)));

      Ok(NetworkInfo {
        description: Some(adapter.description.unwrap_or_default()),
        mac_address: Some(adapter.mac_address.unwrap_or_default()),
        ipv4: ipv4.into_iter().map(|ip| ip.to_string()).collect(),
        ipv6: normal_ipv6.into_iter().map(|ip| ip.to_string()).collect(),
        link_local_ipv6: link_local_ipv6
          .into_iter()
          .map(|ip| ip.to_string())
          .collect(),
        ip_subnet: ipv4_subnet,
        default_ipv4_gateway: default_ipv4_gateway
          .into_iter()
          .map(|ip| ip.to_string())
          .collect(),
        default_ipv6_gateway: default_ipv6_gateway
          .into_iter()
          .map(|ip| ip.to_string())
          .collect(),
        receive_link_speed_bps: None,
        transmit_link_speed_bps: None,
      })
    })
    .collect();

  network_info
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct Win32BaseBoard {
  manufacturer: Option<String>,
  product: Option<String>,
  version: Option<String>,
  serial_number: Option<String>,
}

impl Win32BaseBoard {
  pub(crate) fn matches_manufacturer_product(
    &self,
    manufacturer: &str,
    product: &str,
  ) -> bool {
    self.manufacturer.as_deref().map(str::trim) == Some(manufacturer)
      && self.product.as_deref().map(str::trim) == Some(product)
  }
}

/// Preserve the complete query result for sensor profiles that require a
/// single unambiguous baseboard. The sampler polls the receiver without waiting.
pub(crate) fn start_baseboard_identity_query()
-> Receiver<Result<Vec<Win32BaseBoard>, String>> {
  spawn_wmi_query("SELECT Manufacturer, Product, Version FROM Win32_BaseBoard".into())
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Win32OperatingSystem {
  build_number: Option<String>,
  product_type: Option<u32>,
}

/// Called by the disposable core worker so WMI shares that pass's deadline and in-flight limit.
pub(crate) fn query_windows_11_client() -> Result<bool, String> {
  let systems = query_wmi(
    DEFAULT_NAMESPACE,
    "SELECT BuildNumber, ProductType FROM Win32_OperatingSystem",
  )?;
  Ok(is_windows_11_client(&systems))
}

fn is_windows_11_client(systems: &[Win32OperatingSystem]) -> bool {
  let [system] = systems else {
    return false;
  };
  system.product_type == Some(1)
    && system.build_number.as_deref().is_some_and(|build| {
      build.bytes().all(|byte| byte.is_ascii_digit())
        && build.parse::<u32>().is_ok_and(|number| number >= 22000)
    })
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Win32Bios {
  manufacturer: Option<String>,
  #[serde(rename = "SMBIOSBIOSVersion")]
  smbios_bios_version: Option<String>,
  release_date: Option<String>,
}

static BASEBOARD_QUERY: SingleFlightQuery<Win32BaseBoard> = SingleFlightQuery::new();
static BIOS_QUERY: SingleFlightQuery<Win32Bios> = SingleFlightQuery::new();

///
/// ## Get motherboard and BIOS information
///
pub fn query_motherboard_info() -> Result<MotherboardInfo, String> {
  let baseboards = BASEBOARD_QUERY.run(
    || {
      spawn_wmi_query(
        "SELECT Manufacturer, Product, Version, SerialNumber FROM Win32_BaseBoard".into(),
      )
    },
    INVENTORY_QUERY_TIMEOUT,
  )?;

  let bios_list = BIOS_QUERY.run(
    || {
      spawn_wmi_query(
        "SELECT Manufacturer, SMBIOSBIOSVersion, ReleaseDate FROM Win32_BIOS".into(),
      )
    },
    INVENTORY_QUERY_TIMEOUT,
  )?;

  let board = baseboards
    .into_iter()
    .next()
    .ok_or("No baseboard info found")?;
  let bios = bios_list.into_iter().next().ok_or("No BIOS info found")?;

  let bios_release_date = bios
    .release_date
    .as_deref()
    .and_then(format_wmi_datetime)
    .unwrap_or_default();

  Ok(MotherboardInfo {
    manufacturer: board.manufacturer.unwrap_or_default(),
    product: board.product.unwrap_or_default(),
    version: board.version.unwrap_or_default(),
    serial_number: board.serial_number.unwrap_or_default(),
    bios_vendor: bios.manufacturer.unwrap_or_default(),
    bios_version: bios.smbios_bios_version.unwrap_or_default(),
    bios_release_date,
  })
}

/// Format WMI datetime string (e.g. "20230101000000.000000+000") to "YYYY-MM-DD"
fn format_wmi_datetime(s: &str) -> Option<String> {
  Some(format!(
    "{}-{}-{}",
    s.get(0..4)?,
    s.get(4..6)?,
    s.get(6..8)?
  ))
}

/// Run `query` in `namespace` and wait for its answer, however long WMI takes.
/// The storage queries use it: giving up on a disk list makes them fall back
/// to devices without a serial number, which would be recorded under another
/// Storage Health device id.
#[cfg(feature = "full")]
pub(super) fn wmi_query_in_namespace<T>(
  namespace: &'static str,
  query: &'static str,
) -> QueryResult<T>
where
  T: DeserializeOwned + Send + 'static,
{
  spawn_wmi_query_in_namespace(namespace, query.to_string())
    .recv()
    .map_err(|_| "Failed to receive WMI query result".to_string())?
}

fn spawn_wmi_query<T>(query: String) -> Receiver<QueryResult<T>>
where
  T: DeserializeOwned + Send + 'static,
{
  spawn_wmi_query_in_namespace(DEFAULT_NAMESPACE, query)
}

fn spawn_wmi_query_in_namespace<T>(
  namespace: &'static str,
  query: String,
) -> Receiver<QueryResult<T>>
where
  T: DeserializeOwned + Send + 'static,
{
  let (tx, rx) = channel();

  // Spawn separate thread to execute WMI query
  thread::spawn(move || {
    // The optional identity consumer may shut down before WMI returns.
    let _ = tx.send(query_wmi(namespace, &query));
  });

  rx
}

fn query_wmi<T: DeserializeOwned>(namespace: &str, query: &str) -> QueryResult<T> {
  let connection = WMIConnection::with_namespace_path(namespace)
    .map_err(|e| format!("Failed to create WMI connection for {namespace}: {e:?}"))?;
  connection
    .raw_query(query)
    .map_err(|e| format!("Failed to execute WMI query in {namespace}: {e:?}"))
}

///
/// ## Return memory type as string for MemoryType value
///
fn describe_memory_type(memory_type: Option<u16>) -> String {
  log_debug!(
    &format!("mem type: {memory_type:?}"),
    "get_memory_type_description",
    None::<&str>
  );

  match memory_type {
    Some(0) => "Unknown or Unsupported".to_string(),
    Some(1) => "Other".to_string(),
    Some(2) => "DRAM".to_string(),
    Some(3) => "Synchronous DRAM".to_string(),
    Some(4) => "Cache DRAM".to_string(),
    Some(5) => "EDO".to_string(),
    Some(6) => "EDRAM".to_string(),
    Some(7) => "VRAM".to_string(),
    Some(8) => "SRAM".to_string(),
    Some(9) => "RAM".to_string(),
    Some(10) => "ROM".to_string(),
    Some(11) => "Flash".to_string(),
    Some(12) => "EEPROM".to_string(),
    Some(13) => "FEPROM".to_string(),
    Some(14) => "EPROM".to_string(),
    Some(15) => "CDRAM".to_string(),
    Some(16) => "3DRAM".to_string(),
    Some(17) => "SDRAM".to_string(),
    Some(18) => "SGRAM".to_string(),
    Some(19) => "RDRAM".to_string(),
    Some(20) => "DDR".to_string(),
    Some(21) => "DDR2".to_string(),
    Some(22) => "DDR2 FB-DIMM".to_string(),
    Some(24) => "DDR3".to_string(),
    Some(25) => "FBD2".to_string(),
    Some(26) => "DDR4".to_string(),
    Some(mt) => format!("Other or Unknown Memory Type ({mt})"),
    None => "Unknown".to_string(),
  }
}

///
/// ## Get memory type from MemoryType or SMBIOSMemoryType
///
fn describe_memory_type_with_fallback(
  memory_type: Option<u16>,
  smbios_memory_type: Option<u16>,
) -> String {
  match memory_type {
    Some(0) => match smbios_memory_type {
      Some(20) => "DDR".to_string(),
      Some(21) => "DDR2".to_string(),
      Some(24) => "DDR3".to_string(),
      Some(26) => "DDR4".to_string(),
      Some(34) => "DDR5".to_string(),
      Some(mt) => format!("Other SMBIOS Memory Type ({mt})"),
      None => "Unknown".to_string(),
    },
    Some(mt) => describe_memory_type(Some(mt)),
    None => "Unknown".to_string(),
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  static RELEASE_SLOW_QUERY: Mutex<Option<Receiver<()>>> = Mutex::new(None);

  /// Stands in for a slow WMI answer: it returns once a task on the
  /// caller's runtime signals, or fails after 5 s if that task never runs.
  fn slow_memory_tables() -> Result<MemoryTables, String> {
    let release = RELEASE_SLOW_QUERY.lock().unwrap().take().unwrap();
    release
      .recv_timeout(Duration::from_secs(5))
      .map_err(|_| "the runtime stayed blocked until the query gave up".to_string())?;
    let module = Win32PhysicalMemory {
      capacity: 16 * 1024 * 1024 * 1024,
      speed: 6000,
      configured_clock_speed: None,
      memory_type: Some(0),
      smbios_memory_type: Some(34),
    };
    let array = Win32PhysicalMemoryArray {
      memory_devices: Some(4),
    };
    Ok((vec![module], vec![array]))
  }

  #[tokio::test(flavor = "current_thread")]
  async fn memory_query_lets_other_tasks_run_while_wmi_answers() {
    let (release_tx, release_rx) = channel::<()>();
    RELEASE_SLOW_QUERY.lock().unwrap().replace(release_rx);

    let (info, ()) = tokio::join!(memory_info_off_runtime(slow_memory_tables), async {
      // A query that already gave up has dropped its receiver.
      let _ = release_tx.send(());
    });

    let info = info.unwrap();
    assert_eq!((info.memory_count, info.total_slots), (1, 4));
  }

  // Synthetic modules, by the meaning Microsoft documents for the two properties.
  #[test]
  fn memory_clock_is_the_configured_one_when_known() {
    let clock = |configured_clock_speed| {
      let module = Win32PhysicalMemory {
        capacity: 16 * 1024 * 1024 * 1024,
        speed: 6000,
        configured_clock_speed,
        memory_type: Some(0),
        smbios_memory_type: Some(34),
      };
      module.clock()
    };
    assert_eq!(clock(Some(4800)), 4800);
    assert_eq!(clock(Some(0)), 6000);
    assert_eq!(clock(None), 6000);
  }

  #[tokio::test(flavor = "current_thread")]
  #[should_panic(expected = "WMI query panicked")]
  async fn memory_query_panic_reaches_the_caller() {
    fn panicking_query() -> Result<MemoryTables, String> {
      panic!("WMI query panicked");
    }
    let _ = memory_info_off_runtime(panicking_query).await;
  }

  // ── format_wmi_datetime ──

  #[test]
  fn format_wmi_datetime_typical() {
    let result = format_wmi_datetime("20230101000000.000000+000");
    assert_eq!(result, Some("2023-01-01".to_string()));
  }

  #[test]
  fn format_wmi_datetime_exact_8_chars() {
    let result = format_wmi_datetime("20240315");
    assert_eq!(result, Some("2024-03-15".to_string()));
  }

  #[test]
  fn format_wmi_datetime_too_short() {
    let result = format_wmi_datetime("2023");
    assert!(result.is_none());
  }

  #[test]
  fn format_wmi_datetime_multi_byte_across_a_field_boundary() {
    assert!(format_wmi_datetime("202\u{e9}0101").is_none());
  }

  #[test]
  fn format_wmi_datetime_empty() {
    let result = format_wmi_datetime("");
    assert!(result.is_none());
  }

  // ── describe_memory_type ──

  #[test]
  fn describe_memory_type_ddr4() {
    assert_eq!(describe_memory_type(Some(26)), "DDR4");
  }

  #[test]
  fn describe_memory_type_ddr3() {
    assert_eq!(describe_memory_type(Some(24)), "DDR3");
  }

  #[test]
  fn describe_memory_type_ddr2() {
    assert_eq!(describe_memory_type(Some(21)), "DDR2");
  }

  #[test]
  fn describe_memory_type_ddr() {
    assert_eq!(describe_memory_type(Some(20)), "DDR");
  }

  #[test]
  fn describe_memory_type_sdram() {
    assert_eq!(describe_memory_type(Some(17)), "SDRAM");
  }

  #[test]
  fn describe_memory_type_unknown_zero() {
    assert_eq!(describe_memory_type(Some(0)), "Unknown or Unsupported");
  }

  #[test]
  fn describe_memory_type_none() {
    assert_eq!(describe_memory_type(None), "Unknown");
  }

  #[test]
  fn describe_memory_type_unrecognized_value() {
    assert_eq!(
      describe_memory_type(Some(99)),
      "Other or Unknown Memory Type (99)"
    );
  }

  // ── describe_memory_type_with_fallback ──

  #[test]
  fn fallback_memory_type_none_returns_unknown() {
    assert_eq!(describe_memory_type_with_fallback(None, None), "Unknown");
  }

  #[test]
  fn fallback_memory_type_zero_with_smbios_ddr5() {
    assert_eq!(
      describe_memory_type_with_fallback(Some(0), Some(34)),
      "DDR5"
    );
  }

  #[test]
  fn fallback_memory_type_zero_with_smbios_ddr4() {
    assert_eq!(
      describe_memory_type_with_fallback(Some(0), Some(26)),
      "DDR4"
    );
  }

  #[test]
  fn fallback_memory_type_zero_with_smbios_ddr3() {
    assert_eq!(
      describe_memory_type_with_fallback(Some(0), Some(24)),
      "DDR3"
    );
  }

  #[test]
  fn fallback_memory_type_zero_with_smbios_ddr2() {
    assert_eq!(
      describe_memory_type_with_fallback(Some(0), Some(21)),
      "DDR2"
    );
  }

  #[test]
  fn fallback_memory_type_zero_with_smbios_ddr() {
    assert_eq!(describe_memory_type_with_fallback(Some(0), Some(20)), "DDR");
  }

  #[test]
  fn fallback_memory_type_zero_with_unknown_smbios() {
    assert_eq!(
      describe_memory_type_with_fallback(Some(0), Some(50)),
      "Other SMBIOS Memory Type (50)"
    );
  }

  #[test]
  fn fallback_memory_type_zero_with_no_smbios() {
    assert_eq!(describe_memory_type_with_fallback(Some(0), None), "Unknown");
  }

  #[test]
  fn fallback_memory_type_nonzero_uses_primary() {
    // When memory_type is non-zero, it should use describe_memory_type directly
    assert_eq!(
      describe_memory_type_with_fallback(Some(26), Some(34)),
      "DDR4"
    );
  }

  #[test]
  fn fallback_memory_type_nonzero_ignores_smbios() {
    // memory_type=24 (DDR3) should be used, not smbios_memory_type=34 (DDR5)
    assert_eq!(
      describe_memory_type_with_fallback(Some(24), Some(34)),
      "DDR3"
    );
  }
}

#[cfg(test)]
mod single_flight_query_tests {
  use super::*;

  const WAIT: Duration = Duration::from_millis(20);

  #[test]
  fn a_worker_that_outlives_the_wait_is_reused_instead_of_starting_another() {
    let query = SingleFlightQuery::<u32>::new();
    let (sender, receiver) = channel();
    let mut receiver = Some(receiver);

    let first = query.run(|| receiver.take().expect("started once"), WAIT);
    assert!(first.is_err(), "a timed-out wait is a failed query");

    // The still-running worker answers; the next call must read it without
    // starting a second worker.
    sender.send(Ok(vec![24])).unwrap();
    let second = query.run(|| panic!("a second worker was started"), WAIT);
    assert_eq!(second, Ok(vec![24]));
  }

  #[test]
  fn a_late_answer_is_not_returned_as_a_current_value() {
    let query = SingleFlightQuery::<u32>::new();
    let (late_sender, receiver) = channel();
    let mut receiver = Some(receiver);
    assert!(
      query
        .run_current(|| receiver.take().unwrap(), WAIT)
        .is_err()
    );

    late_sender.send(Ok(vec![1])).unwrap();
    let (sender, receiver) = channel();
    sender.send(Ok(vec![2])).unwrap();
    assert_eq!(query.run_current(|| receiver, WAIT), Ok(vec![2]));
  }

  #[test]
  fn a_current_value_query_waits_for_a_worker_that_is_still_running() {
    let query = SingleFlightQuery::<u32>::new();
    let (_sender, receiver) = channel();
    let mut receiver = Some(receiver);
    assert!(
      query
        .run_current(|| receiver.take().unwrap(), WAIT)
        .is_err()
    );

    let second = query.run_current(|| panic!("a second worker was started"), WAIT);
    assert!(second.is_err());
  }

  #[test]
  fn a_new_worker_starts_only_after_the_previous_one_returned() {
    let query = SingleFlightQuery::<u32>::new();
    let mut started = 0;

    for _ in 0..2 {
      let result = query.run(
        || {
          started += 1;
          let (sender, receiver) = channel();
          sender.send(Ok(vec![started])).unwrap();
          receiver
        },
        WAIT,
      );
      assert!(result.is_ok());
    }
    assert_eq!(started, 2);
  }

  #[test]
  fn a_worker_that_ends_without_a_result_is_a_failed_query_and_not_kept() {
    let query = SingleFlightQuery::<u32>::new();
    let (sender, receiver) = channel::<QueryResult<u32>>();
    drop(sender);
    let mut receiver = Some(receiver);

    assert!(query.run(|| receiver.take().unwrap(), WAIT).is_err());
    let (sender, receiver) = channel();
    sender.send(Ok(vec![1])).unwrap();
    assert_eq!(query.run(|| receiver, WAIT), Ok(vec![1]));
  }
}

#[cfg(test)]
mod windows_11_client_tests {
  use super::*;

  #[test]
  fn qualifies_only_a_single_workstation_with_an_exact_decimal_windows_11_build() {
    let row = |build: Option<&str>, product_type| Win32OperatingSystem {
      build_number: build.map(str::to_owned),
      product_type,
    };
    assert!(!is_windows_11_client(&[]));
    assert!(!is_windows_11_client(&[
      row(Some("22000"), Some(1)),
      row(Some("26100"), Some(1))
    ]));
    for (build, product_type, expected) in [
      (None, Some(1), false),
      (Some("22000"), None, false),
      (Some("21999"), Some(1), false),
      (Some("22000"), Some(1), true),
      (Some("26100"), Some(1), true),
      (Some("26100"), Some(3), false),
      (Some("26100"), Some(2), false),
      (Some("+22000"), Some(1), false),
      (Some(" 22000"), Some(1), false),
      (Some("22000.1"), Some(1), false),
      (Some("4294967296"), Some(1), false),
    ] {
      assert_eq!(is_windows_11_client(&[row(build, product_type)]), expected);
    }
  }
}
