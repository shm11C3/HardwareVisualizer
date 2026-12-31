///
/// AMD Display Library (ADL) provider
///
/// Dynamically loads `atiadlxx.dll` (shipped with AMD GPU drivers) and exposes
/// GPU temperature and usage sensors via the Overdrive 5 / OverdriveN / PMLog
/// API hierarchy.
///
///   OD5 → ODN (OD ≥ 7) → PMLog / OD8 (OD ≥ 8 or !supported)
///
use super::system_dll::load_system_dll;
use crate::models::hardware::NameValue;
use crate::models::{GpuClocks, SensorSupport};
use crate::utils::sync::lock_unpoisoned;
use crate::{log_debug, log_error};
use std::ffi::c_void;
use std::sync::{Mutex, MutexGuard, OnceLock};
use tokio::task::spawn_blocking;

// ---------------------------------------------------------------------------
// ADL constants
// ---------------------------------------------------------------------------
const ADL_OK: i32 = 0;
const ADL_TRUE: i32 = 1;
const ADL_MAX_PATH: usize = 256;

// ASIC family type bits
const ADL_ASIC_INTEGRATED: i32 = 1 << 1;
const ADL_ASIC_FUSION: i32 = 1 << 5;
const ADL_PMLOG_MAX_SENSORS: usize = 256;
#[allow(dead_code)]
const ADL_SENSOR_MAXTYPES: u32 = 46; // Sentinel in PMLog sensor array

/// Known AMD vendor IDs returned by ADL's `AdlAdapterInfo.vendor_id`.
///
/// - `0x1002`: Standard PCI Vendor ID for AMD/ATI (discrete GPUs).
/// - `0x03EA`: Reported by some AMD APU/iGPU drivers (e.g. Renoir, Lucienne,
///   Barcelo integrated Radeon Graphics) where ADL returns a subsystem-related
///   value instead of the PCI Vendor ID.
const AMD_VENDOR_IDS: [i32; 2] = [0x1002, 0x03EA];

// OverdriveN temperature types
const ODNT_EDGE: i32 = 1;
const ODNT_MEM: i32 = 2;
const ODNT_VRVDDC: i32 = 3;
const ODNT_VRMVDD: i32 = 4;
const ODNT_LIQUID: i32 = 5;
const ODNT_PLX: i32 = 6;
const ODNT_HOTSPOT: i32 = 7;

// PMLog sensor IDs (temperature)
const PMLOG_TEMPERATURE_EDGE: u32 = 8;
const PMLOG_TEMPERATURE_MEM: u32 = 9;
const PMLOG_TEMPERATURE_VRVDDC: u32 = 10;
const PMLOG_TEMPERATURE_VRMVDD: u32 = 11;
const PMLOG_TEMPERATURE_LIQUID: u32 = 12;
const PMLOG_TEMPERATURE_PLX: u32 = 13;
const PMLOG_TEMPERATURE_HOTSPOT: u32 = 27;
const PMLOG_TEMPERATURE_GFX: u32 = 28;
const PMLOG_TEMPERATURE_SOC: u32 = 29;

// PMLog sensor IDs (clocks, in MHz)
const PMLOG_CLK_GFXCLK: u32 = 1;
const PMLOG_CLK_MEMCLK: u32 = 2;

// PMLog sensor IDs (usage)
const PMLOG_INFO_ACTIVITY_GFX: u32 = 19;
#[allow(dead_code)]
const PMLOG_INFO_ACTIVITY_MEM: u32 = 20;

// ---------------------------------------------------------------------------
// ADL C structures (repr(C), matching the AMD SDK headers)
// ---------------------------------------------------------------------------
#[repr(C)]
#[derive(Clone)]
struct AdlAdapterInfo {
  size: i32,
  adapter_index: i32,
  udid: [u8; ADL_MAX_PATH],
  bus_number: i32,
  device_number: i32,
  function_number: i32,
  vendor_id: i32,
  adapter_name: [u8; ADL_MAX_PATH],
  display_name: [u8; ADL_MAX_PATH],
  present: i32,
  exist: i32,
  driver_path: [u8; ADL_MAX_PATH],
  driver_path_ext: [u8; ADL_MAX_PATH],
  pnp_string: [u8; ADL_MAX_PATH],
  os_display_index: i32,
}

impl Default for AdlAdapterInfo {
  fn default() -> Self {
    Self {
      size: std::mem::size_of::<AdlAdapterInfo>() as i32,
      adapter_index: 0,
      udid: [0u8; ADL_MAX_PATH],
      bus_number: 0,
      device_number: 0,
      function_number: 0,
      vendor_id: 0,
      adapter_name: [0u8; ADL_MAX_PATH],
      display_name: [0u8; ADL_MAX_PATH],
      present: 0,
      exist: 0,
      driver_path: [0u8; ADL_MAX_PATH],
      driver_path_ext: [0u8; ADL_MAX_PATH],
      pnp_string: [0u8; ADL_MAX_PATH],
      os_display_index: 0,
    }
  }
}

#[repr(C)]
#[derive(Clone, Default)]
struct AdlTemperature {
  size: i32,
  temperature: i32, // millidegrees Celsius
}

#[repr(C)]
#[derive(Clone, Default)]
struct AdlPmActivity {
  size: i32,
  engine_clock: i32, // 10 kHz
  memory_clock: i32, // 10 kHz
  vddc: i32,
  activity_percent: i32,
  current_performance_level: i32,
  current_bus_speed: i32,
  current_bus_lanes: i32,
  max_bus_lanes: i32,
  reserved: i32,
}

#[repr(C)]
#[derive(Clone, Default)]
struct AdlOdParameterRange {
  min: i32,
  max: i32,
  step: i32,
}

#[repr(C)]
#[derive(Clone, Default)]
struct AdlOdParameters {
  size: i32,
  number_of_performance_levels: i32,
  activity_reporting_supported: i32,
  discrete_performance_levels: i32,
  reserved: i32,
  engine_clock: AdlOdParameterRange,
  memory_clock: AdlOdParameterRange,
  vddc: AdlOdParameterRange,
}

#[repr(C)]
#[derive(Clone)]
#[allow(dead_code)]
struct AdlPmLogDataOutput {
  size: i32,
  logging_address: *mut AdlPmLogData,
}

#[repr(C)]
#[derive(Clone)]
#[allow(dead_code)]
struct AdlPmLogData {
  version: u32,
  active_sample_rate: u32,
  last_updated: u64,
  values: [u32; ADL_PMLOG_MAX_SENSORS * 2],
  reserved: [u32; 256],
}

impl Default for AdlPmLogData {
  fn default() -> Self {
    Self {
      version: 0,
      active_sample_rate: 0,
      last_updated: 0,
      values: [0u32; ADL_PMLOG_MAX_SENSORS * 2],
      reserved: [0u32; 256],
    }
  }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct AdlSingleSensorData {
  supported: i32,
  value: i32,
}

#[repr(C)]
#[derive(Clone)]
struct AdlPmLogDataOutput2 {
  size: i32,
  sensors: [AdlSingleSensorData; ADL_PMLOG_MAX_SENSORS],
}

impl Default for AdlPmLogDataOutput2 {
  fn default() -> Self {
    Self {
      size: 0,
      sensors: [AdlSingleSensorData::default(); ADL_PMLOG_MAX_SENSORS],
    }
  }
}

// ---------------------------------------------------------------------------
// C callback type for ADL memory allocation
// ---------------------------------------------------------------------------
type AdlMainMallocCallback = unsafe extern "C" fn(i32) -> *mut c_void;

unsafe extern "C" {
  fn malloc(size: usize) -> *mut c_void;
  #[cfg(test)]
  fn free(ptr: *mut c_void);
}

/// ADL requires a `malloc`-compatible callback (`ADL_MAIN_MALLOC_CALLBACK`).
/// Using CRT `malloc` guarantees Win64 16-byte alignment and ABI compatibility
/// if the driver or caller frees allocated buffers with `free`.
///
/// This function must not panic or unwind across the `extern "C"` boundary.
/// It returns a null pointer for non-positive sizes or on OOM.
unsafe extern "C" fn adl_malloc(size: i32) -> *mut c_void {
  if size <= 0 {
    return std::ptr::null_mut();
  }

  unsafe { malloc(size as usize) }
}

// ---------------------------------------------------------------------------
// ADL function pointer types
// ---------------------------------------------------------------------------
type FnAdl2MainControlCreate =
  unsafe extern "C" fn(AdlMainMallocCallback, i32, *mut *mut c_void) -> i32;
type FnAdl2MainControlDestroy = unsafe extern "C" fn(*mut c_void) -> i32;
type FnAdl2AdapterNumberOfAdapters = unsafe extern "C" fn(*mut c_void, *mut i32) -> i32;
type FnAdl2AdapterAdapterInfoGet =
  unsafe extern "C" fn(*mut c_void, *mut AdlAdapterInfo, i32) -> i32;
type FnAdl2AdapterActiveGet = unsafe extern "C" fn(*mut c_void, i32, *mut i32) -> i32;
type FnAdl2AdapterAsicFamilyTypeGet =
  unsafe extern "C" fn(*mut c_void, i32, *mut i32, *mut i32) -> i32;
type FnAdl2OverdriveCaps =
  unsafe extern "C" fn(*mut c_void, i32, *mut i32, *mut i32, *mut i32) -> i32;
type FnAdl2Overdrive5OdParametersGet =
  unsafe extern "C" fn(*mut c_void, i32, *mut AdlOdParameters) -> i32;
type FnAdl2Overdrive5TemperatureGet =
  unsafe extern "C" fn(*mut c_void, i32, i32, *mut AdlTemperature) -> i32;
type FnAdl2Overdrive5CurrentActivityGet =
  unsafe extern "C" fn(*mut c_void, i32, *mut AdlPmActivity) -> i32;
type FnAdl2OverdriveNTemperatureGet =
  unsafe extern "C" fn(*mut c_void, i32, i32, *mut i32) -> i32;
type FnAdl2NewQueryPmLogDataGet =
  unsafe extern "C" fn(*mut c_void, i32, *mut AdlPmLogDataOutput2) -> i32;

// ---------------------------------------------------------------------------
// Loaded ADL instance (lazy singleton)
// ---------------------------------------------------------------------------
struct AdlLibrary {
  // Keep the library alive so function pointers remain valid.
  _lib: libloading::Library,
  context: *mut c_void,

  // Resolved function pointers
  adl2_main_control_destroy: FnAdl2MainControlDestroy,
  adl2_adapter_number_of_adapters: FnAdl2AdapterNumberOfAdapters,
  adl2_adapter_adapter_info_get: FnAdl2AdapterAdapterInfoGet,
  adl2_adapter_active_get: FnAdl2AdapterActiveGet,
  adl2_adapter_asic_family_type_get: Option<FnAdl2AdapterAsicFamilyTypeGet>,
  adl2_overdrive_caps: Option<FnAdl2OverdriveCaps>,
  adl2_overdrive5_od_parameters_get: Option<FnAdl2Overdrive5OdParametersGet>,
  adl2_overdrive5_temperature_get: Option<FnAdl2Overdrive5TemperatureGet>,
  adl2_overdrive5_current_activity_get: Option<FnAdl2Overdrive5CurrentActivityGet>,
  adl2_overdriven_temperature_get: Option<FnAdl2OverdriveNTemperatureGet>,
  adl2_new_query_pm_log_data_get: Option<FnAdl2NewQueryPmLogDataGet>,
}

// SAFETY: `AdlLibrary` is wrapped in a `Mutex`, so every FFI call on `context`
// is strictly serialized even across `spawn_blocking` worker threads.
// Do NOT implement `Sync`: `context: *mut c_void` is not thread-safe.
unsafe impl Send for AdlLibrary {}

impl Drop for AdlLibrary {
  fn drop(&mut self) {
    unsafe {
      (self.adl2_main_control_destroy)(self.context);
    }
  }
}

static ADL_INSTANCE: OnceLock<Option<Mutex<AdlLibrary>>> = OnceLock::new();

const ADL_DLL_NAME: &str = "atiadlxx.dll";

/// Try to load the ADL library and initialise the context.
/// Returns `None` when the DLL is absent (no AMD driver installed).
fn try_load_adl() -> Option<AdlLibrary> {
  unsafe {
    let lib = match load_system_dll(ADL_DLL_NAME) {
      Ok(l) => l,
      Err(_) => {
        log_debug!(
          "dll_not_found",
          "adl_provider::try_load_adl",
          Some("atiadlxx.dll not found in System32 – AMD ADL not available")
        );
        return None;
      }
    };

    // Resolve mandatory symbols
    let adl2_main_control_create: FnAdl2MainControlCreate =
      *lib.get(b"ADL2_Main_Control_Create\0").ok()?;
    let adl2_main_control_destroy: FnAdl2MainControlDestroy =
      *lib.get(b"ADL2_Main_Control_Destroy\0").ok()?;
    let adl2_adapter_number_of_adapters: FnAdl2AdapterNumberOfAdapters =
      *lib.get(b"ADL2_Adapter_NumberOfAdapters_Get\0").ok()?;
    let adl2_adapter_adapter_info_get: FnAdl2AdapterAdapterInfoGet =
      *lib.get(b"ADL2_Adapter_AdapterInfo_Get\0").ok()?;
    let adl2_adapter_active_get: FnAdl2AdapterActiveGet =
      *lib.get(b"ADL2_Adapter_Active_Get\0").ok()?;

    // Create ADL context (enumerate all adapters, including inactive)
    let mut context: *mut c_void = std::ptr::null_mut();
    let rc =
      adl2_main_control_create(adl_malloc, 1 /* enumerate all */, &mut context);
    if rc != ADL_OK {
      log_error!(
        "init_failed",
        "adl_provider::try_load_adl",
        Some(format!("ADL2_Main_Control_Create returned {rc}"))
      );
      return None;
    }

    // Resolve optional symbols (may not be present in older drivers)
    let adl2_adapter_asic_family_type_get: Option<FnAdl2AdapterAsicFamilyTypeGet> = lib
      .get(b"ADL2_Adapter_ASICFamilyType_Get\0")
      .ok()
      .map(|s| *s);
    let adl2_overdrive_caps: Option<FnAdl2OverdriveCaps> =
      lib.get(b"ADL2_Overdrive_Caps\0").ok().map(|s| *s);
    let adl2_overdrive5_od_parameters_get: Option<FnAdl2Overdrive5OdParametersGet> = lib
      .get(b"ADL2_Overdrive5_ODParameters_Get\0")
      .ok()
      .map(|s| *s);
    let adl2_overdrive5_temperature_get: Option<FnAdl2Overdrive5TemperatureGet> = lib
      .get(b"ADL2_Overdrive5_Temperature_Get\0")
      .ok()
      .map(|s| *s);
    let adl2_overdrive5_current_activity_get: Option<FnAdl2Overdrive5CurrentActivityGet> =
      lib
        .get(b"ADL2_Overdrive5_CurrentActivity_Get\0")
        .ok()
        .map(|s| *s);
    let adl2_overdriven_temperature_get: Option<FnAdl2OverdriveNTemperatureGet> = lib
      .get(b"ADL2_OverdriveN_Temperature_Get\0")
      .ok()
      .map(|s| *s);
    let adl2_new_query_pm_log_data_get: Option<FnAdl2NewQueryPmLogDataGet> =
      lib.get(b"ADL2_New_QueryPMLogData_Get\0").ok().map(|s| *s);

    log_debug!(
      "loaded",
      "adl_provider::try_load_adl",
      Some("ADL library loaded successfully")
    );

    Some(AdlLibrary {
      _lib: lib,
      context,
      adl2_main_control_destroy,
      adl2_adapter_number_of_adapters,
      adl2_adapter_adapter_info_get,
      adl2_adapter_active_get,
      adl2_adapter_asic_family_type_get,
      adl2_overdrive_caps,
      adl2_overdrive5_od_parameters_get,
      adl2_overdrive5_temperature_get,
      adl2_overdrive5_current_activity_get,
      adl2_overdriven_temperature_get,
      adl2_new_query_pm_log_data_get,
    })
  }
}

fn lock_adl() -> Option<MutexGuard<'static, AdlLibrary>> {
  ADL_INSTANCE
    .get_or_init(|| try_load_adl().map(Mutex::new))
    .as_ref()
    .map(|mtx| lock_unpoisoned(mtx))
}

fn adapter_info_buffer_size(count: usize) -> Option<i32> {
  count
    .checked_mul(std::mem::size_of::<AdlAdapterInfo>())
    .and_then(|bytes| i32::try_from(bytes).ok())
}

// ---------------------------------------------------------------------------
// Per-adapter state computed during enumerate
// ---------------------------------------------------------------------------
struct AdapterState {
  adapter_index: i32,
  adapter_name: String,
  bus_number: i32,
  device_number: i32,
  function_number: i32,
  overdrive_level: i32, // 5, 6, 7, 8, or -1
  overdrive_supported: bool,
  /// Whether a desktop is mapped on the adapter.
  active: bool,
}

/// One entry of ADL's adapter list. ADL lists a GPU once per display output.
#[derive(Debug, PartialEq)]
struct ListedAdapter {
  index: i32,
  name: String,
  bdf: (i32, i32, i32),
  active: bool,
}

/// Choose the entry to read each GPU through: its first active one, else its
/// first.
///
/// "Active" says a desktop is mapped, not that the sensors answer: an
/// integrated GPU reports them while every display hangs off another GPU. A
/// discrete GPU without a desktop is left out, because polling could keep a
/// hybrid laptop's GPU from powering down.
fn choose_adapters(
  listed: Vec<ListedAdapter>,
  is_integrated: impl Fn(i32) -> bool,
) -> Vec<ListedAdapter> {
  let mut chosen: Vec<ListedAdapter> = Vec::new();
  for adapter in listed {
    match chosen.iter_mut().find(|other| other.bdf == adapter.bdf) {
      Some(other) if adapter.active && !other.active => *other = adapter,
      Some(_) => {}
      None => chosen.push(adapter),
    }
  }
  chosen.retain(|adapter| adapter.active || is_integrated(adapter.index));
  chosen
}

/// Whether the driver says the adapter is part of an APU.
fn is_integrated(adl: &AdlLibrary, adapter_index: i32) -> bool {
  let Some(func) = adl.adl2_adapter_asic_family_type_get else {
    return false;
  };
  let mut types: i32 = 0;
  let mut valid: i32 = 0;
  let rc = unsafe { func(adl.context, adapter_index, &mut types, &mut valid) };
  rc == ADL_OK && is_integrated_asic(types, valid)
}

/// `valid` marks the bits of `types` the driver filled in.
fn is_integrated_asic(types: i32, valid: i32) -> bool {
  types & valid & (ADL_ASIC_INTEGRATED | ADL_ASIC_FUSION) != 0
}

/// Enumerate the AMD adapters to read and determine their Overdrive
/// capabilities.
fn enumerate_adapters(adl: &AdlLibrary) -> Vec<AdapterState> {
  unsafe {
    let mut num_adapters: i32 = 0;
    if (adl.adl2_adapter_number_of_adapters)(adl.context, &mut num_adapters) != ADL_OK {
      return Vec::new();
    }
    if num_adapters <= 0 {
      return Vec::new();
    }

    let count = num_adapters as usize;
    let Some(buf_size) = adapter_info_buffer_size(count) else {
      return Vec::new();
    };
    let mut infos = vec![AdlAdapterInfo::default(); count];

    if (adl.adl2_adapter_adapter_info_get)(adl.context, infos.as_mut_ptr(), buf_size)
      != ADL_OK
    {
      return Vec::new();
    }

    let mut listed = Vec::new();

    for info in &infos {
      // Skip non-AMD adapters.
      // Check known AMD vendor IDs first, then fall back to adapter name
      // for drivers that report an unexpected vendor_id.
      let is_amd_vendor = AMD_VENDOR_IDS.contains(&info.vendor_id);
      let adapter_name_raw = String::from_utf8_lossy(&info.adapter_name)
        .trim_end_matches('\0')
        .to_string();
      let is_amd_name =
        adapter_name_raw.contains("AMD") || adapter_name_raw.contains("Radeon");

      if !is_amd_vendor && !is_amd_name {
        continue;
      }

      let mut active: i32 = 0;
      let rc =
        (adl.adl2_adapter_active_get)(adl.context, info.adapter_index, &mut active);
      listed.push(ListedAdapter {
        index: info.adapter_index,
        name: adapter_name_raw,
        bdf: (info.bus_number, info.device_number, info.function_number),
        active: rc == ADL_OK && active == ADL_TRUE,
      });
    }

    choose_adapters(listed, |index| is_integrated(adl, index))
      .into_iter()
      .map(|adapter| {
        let (overdrive_level, overdrive_supported) =
          determine_overdrive_level(adl, adapter.index);
        let (bus_number, device_number, function_number) = adapter.bdf;
        AdapterState {
          adapter_index: adapter.index,
          adapter_name: adapter.name,
          bus_number,
          device_number,
          function_number,
          overdrive_level,
          overdrive_supported,
          active: adapter.active,
        }
      })
      .collect()
  }
}

/// Determine the Overdrive API level for an adapter (mirrors AmdGpu.cs §3.1).
fn determine_overdrive_level(adl: &AdlLibrary, adapter_index: i32) -> (i32, bool) {
  unsafe {
    // Try ADL2_Overdrive_Caps first
    if let Some(caps_fn) = adl.adl2_overdrive_caps {
      let mut supported: i32 = 0;
      let mut enabled: i32 = 0;
      let mut version: i32 = 0;
      let rc = caps_fn(
        adl.context,
        adapter_index,
        &mut supported,
        &mut enabled,
        &mut version,
      );
      if rc == ADL_OK {
        return (version, supported == ADL_TRUE);
      }
    }

    // Fallback: try OD5 parameters
    if let Some(od5_fn) = adl.adl2_overdrive5_od_parameters_get {
      let mut params = AdlOdParameters {
        size: std::mem::size_of::<AdlOdParameters>() as i32,
        ..Default::default()
      };
      let rc = od5_fn(adl.context, adapter_index, &mut params);
      if rc == ADL_OK && params.activity_reporting_supported > 0 {
        return (5, true);
      }
    }

    (-1, false)
  }
}

// ---------------------------------------------------------------------------
// Temperature reading helpers
// ---------------------------------------------------------------------------

/// OD5 temperature (GPU Core only, millidegrees → degrees).
fn read_od5_temperature(adl: &AdlLibrary, adapter_index: i32) -> Option<i32> {
  let func = adl.adl2_overdrive5_temperature_get?;
  let mut temp = AdlTemperature {
    size: std::mem::size_of::<AdlTemperature>() as i32,
    ..Default::default()
  };
  let rc = unsafe { func(adl.context, adapter_index, 0, &mut temp) };
  if rc == ADL_OK {
    Some((temp.temperature as f32 * 0.001) as i32) // millidegrees → °C
  } else {
    None
  }
}

/// ODN temperature for a given sensor type.
fn read_odn_temperature(
  adl: &AdlLibrary,
  adapter_index: i32,
  temp_type: i32,
) -> Option<i32> {
  let func = adl.adl2_overdriven_temperature_get?;
  let mut temp_raw: i32 = 0;
  let rc = unsafe { func(adl.context, adapter_index, temp_type, &mut temp_raw) };
  if rc != ADL_OK {
    return None;
  }

  // EDGE returns millidegrees; others return degrees directly
  let (scale, min_temp, max_temp) = if temp_type == ODNT_EDGE {
    (0.001_f32, -256_000, 256_000)
  } else {
    (1.0_f32, -256, 256)
  };

  if temp_raw < min_temp || temp_raw > max_temp {
    return None; // Anomalous value guard (e.g. 54000°C)
  }

  Some((temp_raw as f32 * scale) as i32)
}

/// Query the full OD8 PMLog sensor snapshot once for an adapter.
fn query_pmlog_data(adl: &AdlLibrary, adapter_index: i32) -> Option<AdlPmLogDataOutput2> {
  let func = adl.adl2_new_query_pm_log_data_get?;
  let mut output = AdlPmLogDataOutput2 {
    size: std::mem::size_of::<AdlPmLogDataOutput2>() as i32,
    ..Default::default()
  };
  let rc = unsafe { func(adl.context, adapter_index, &mut output) };
  (rc == ADL_OK).then_some(output)
}

/// Extract a single supported sensor value from an already-fetched PMLog snapshot.
fn extract_pmlog_sensor(output: &AdlPmLogDataOutput2, sensor_id: u32) -> Option<i32> {
  let sensor = output.sensors.get(sensor_id as usize)?;
  (sensor.supported != 0).then_some(sensor.value)
}

/// The core temperature after a PMLog answer: its Edge reading, else the one an
/// earlier query produced, else the GFX reading an APU gives in place of Edge.
fn core_temperature_with_pmlog(
  earlier: Option<i32>,
  pmlog: Option<&AdlPmLogDataOutput2>,
) -> Option<i32> {
  let sensor =
    |sensor_id| pmlog.and_then(|output| extract_pmlog_sensor(output, sensor_id));
  sensor(PMLOG_TEMPERATURE_EDGE)
    .or(earlier)
    .or_else(|| sensor(PMLOG_TEMPERATURE_GFX))
}

// ---------------------------------------------------------------------------
// Usage and clock reading helpers
// ---------------------------------------------------------------------------

fn clamp_usage_percent(raw: i32) -> f32 {
  (raw as f32).clamp(0.0, 100.0)
}

/// OD5 activity: GPU core usage with the engine and memory clocks.
fn query_od5_activity(adl: &AdlLibrary, adapter_index: i32) -> Option<AdlPmActivity> {
  let func = adl.adl2_overdrive5_current_activity_get?;
  let mut activity = AdlPmActivity {
    size: std::mem::size_of::<AdlPmActivity>() as i32,
    ..Default::default()
  };
  let rc = unsafe { func(adl.context, adapter_index, &mut activity) };
  (rc == ADL_OK).then_some(activity)
}

/// One adapter's GPU core usage (%) and clocks. Both come from the same
/// driver answers, so the clocks cost no further driver call.
fn read_activity(adl: &AdlLibrary, adapter: &AdapterState) -> (Option<f32>, GpuClocks) {
  let idx = adapter.adapter_index;
  let od5 = adapter
    .overdrive_supported
    .then(|| query_od5_activity(adl, idx))
    .flatten();
  // PMLog also covers an APU whose OD5 query fails or is unsupported.
  let pmlog = (adapter.overdrive_level >= 8 || od5.is_none())
    .then(|| query_pmlog_data(adl, idx))
    .flatten();
  (
    usage_from_answers(od5.as_ref(), pmlog.as_ref()),
    clocks_from_answers(od5.as_ref(), pmlog.as_ref()),
  )
}

/// PMLog's usage wins over OD5's when both answered.
fn usage_from_answers(
  od5: Option<&AdlPmActivity>,
  pmlog: Option<&AdlPmLogDataOutput2>,
) -> Option<f32> {
  pmlog
    .and_then(|output| extract_pmlog_sensor(output, PMLOG_INFO_ACTIVITY_GFX))
    .or_else(|| od5.map(|activity| activity.activity_percent))
    .map(clamp_usage_percent)
}

/// Each clock from PMLog (MHz), or from OD5 (10 kHz) when PMLog has no
/// reading for it.
fn clocks_from_answers(
  od5: Option<&AdlPmActivity>,
  pmlog: Option<&AdlPmLogDataOutput2>,
) -> GpuClocks {
  let positive = |mhz: i32| u32::try_from(mhz).ok().filter(|&mhz| mhz > 0);
  let clock = |sensor_id: u32, od5_clock: fn(&AdlPmActivity) -> i32| {
    pmlog
      .and_then(|output| extract_pmlog_sensor(output, sensor_id))
      .and_then(positive)
      .or_else(|| od5.and_then(|activity| positive(od5_clock(activity) / 100)))
  };
  let clocks = GpuClocks::from_driver_mhz(
    clock(PMLOG_CLK_GFXCLK, |activity| activity.engine_clock),
    clock(PMLOG_CLK_MEMCLK, |activity| activity.memory_clock),
  );

  // The driver lists the sensors an adapter has, so an answer that lists
  // neither clock says the adapter reports none, not that a read failed.
  let lists_no_clock = pmlog.is_some_and(|output| {
    [PMLOG_CLK_GFXCLK, PMLOG_CLK_MEMCLK]
      .iter()
      .all(|&sensor_id| extract_pmlog_sensor(output, sensor_id).is_none())
  });
  if clocks.support == SensorSupport::Unknown && lists_no_clock {
    return GpuClocks::UNSUPPORTED;
  }
  clocks
}

// ---------------------------------------------------------------------------
// Public API
// ---------------------------------------------------------------------------

/// Collect temperatures from all active AMD GPU adapters.
///
/// Returns a list of `NameValue` where `name` is
/// `"<AdapterName> <SensorLabel>"` and `value` is in °C.
pub async fn get_amd_gpu_temperatures() -> Result<Vec<NameValue>, String> {
  spawn_blocking(|| {
    let adl_guard = lock_adl().ok_or("AMD ADL library not available")?;
    let adl = &*adl_guard;
    let adapters = enumerate_adapters(adl);

    if adapters.is_empty() {
      return Err("No active AMD GPU adapters found".to_string());
    }

    let mut temps: Vec<NameValue> = Vec::new();

    for adapter in &adapters {
      let idx = adapter.adapter_index;
      let name = &adapter.adapter_name;

      // ── Phase 1: OD5 baseline (GPU Core) ──
      let mut core_temp: Option<i32> = None;
      if adapter.overdrive_supported {
        core_temp = read_od5_temperature(adl, idx);
      }

      // ── Phase 2: ODN override (OD ≥ 7) ──
      struct SensorSpec {
        odn_type: i32,
        label: &'static str,
        reset: bool,
      }

      let odn_sensors = [
        SensorSpec {
          odn_type: ODNT_EDGE,
          label: "Core",
          reset: false,
        },
        SensorSpec {
          odn_type: ODNT_MEM,
          label: "Memory",
          reset: true,
        },
        SensorSpec {
          odn_type: ODNT_VRVDDC,
          label: "VR VDDC",
          reset: true,
        },
        SensorSpec {
          odn_type: ODNT_VRMVDD,
          label: "VR MVDD",
          reset: true,
        },
        SensorSpec {
          odn_type: ODNT_LIQUID,
          label: "Liquid",
          reset: true,
        },
        SensorSpec {
          odn_type: ODNT_PLX,
          label: "PLX",
          reset: true,
        },
        SensorSpec {
          odn_type: ODNT_HOTSPOT,
          label: "Hot Spot",
          reset: true,
        },
      ];

      // temp_values[i] corresponds to odn_sensors[i]
      let mut temp_values: Vec<Option<i32>> = vec![core_temp]; // start with Core
      for _ in 1..odn_sensors.len() {
        temp_values.push(None);
      }

      if adapter.overdrive_supported && adapter.overdrive_level >= 7 {
        for (i, spec) in odn_sensors.iter().enumerate() {
          if let Some(v) = read_odn_temperature(adl, idx, spec.odn_type) {
            temp_values[i] = Some(v);
          } else if spec.reset {
            temp_values[i] = None;
          }
          // reset=false → keep previous value
        }
      }

      // ── Phase 3: PMLog / OD8 supplement ──
      // Always try PMLog when the API is available.  This covers:
      //   - OD ≥ 8 discrete GPUs (original path)
      //   - APU/iGPUs that report OD5-supported but fail OD5 temp queries
      //   - Any adapter where earlier phases left gaps
      // PMLog values only *override* if a reading is returned;
      // they never clear a value already obtained from OD5/ODN.
      struct PmlogSensorSpec {
        pmlog_id: u32,
        odn_index: Option<usize>, // index into odn_sensors / temp_values
        reset: bool,
      }

      let pmlog_sensors = [
        PmlogSensorSpec {
          pmlog_id: PMLOG_TEMPERATURE_MEM,
          odn_index: Some(1),
          reset: false,
        },
        PmlogSensorSpec {
          pmlog_id: PMLOG_TEMPERATURE_VRVDDC,
          odn_index: Some(2),
          reset: false,
        },
        PmlogSensorSpec {
          pmlog_id: PMLOG_TEMPERATURE_VRMVDD,
          odn_index: Some(3),
          reset: false,
        },
        PmlogSensorSpec {
          pmlog_id: PMLOG_TEMPERATURE_LIQUID,
          odn_index: Some(4),
          reset: false,
        },
        PmlogSensorSpec {
          pmlog_id: PMLOG_TEMPERATURE_PLX,
          odn_index: Some(5),
          reset: false,
        },
        PmlogSensorSpec {
          pmlog_id: PMLOG_TEMPERATURE_HOTSPOT,
          odn_index: Some(6),
          reset: false,
        },
        PmlogSensorSpec {
          pmlog_id: PMLOG_TEMPERATURE_SOC,
          odn_index: None,
          reset: true,
        },
      ];

      // SoC temperature (PMLog-only, not in odn_sensors)
      let mut soc_temp: Option<i32> = None;

      // Determine whether PMLog should be attempted.
      // Always try when OD ≥ 8, overdrive unsupported, or earlier phases
      // left gaps (e.g. APU where OD5 temp returns rc=-100).
      let has_temp_gaps = temp_values.iter().all(|v| v.is_none());
      if adapter.overdrive_level >= 8 || !adapter.overdrive_supported || has_temp_gaps {
        let pmlog = query_pmlog_data(adl, idx);
        temp_values[0] = core_temperature_with_pmlog(temp_values[0], pmlog.as_ref());
        for spec in &pmlog_sensors {
          let value = pmlog
            .as_ref()
            .and_then(|output| extract_pmlog_sensor(output, spec.pmlog_id));
          match spec.odn_index {
            Some(odn_i) => {
              if let Some(v) = value {
                temp_values[odn_i] = Some(v);
              }
              // reset=false for all shared sensors → keep previous value
            }
            None => {
              // SoC
              if let Some(v) = value {
                soc_temp = Some(v);
              } else if spec.reset {
                soc_temp = None;
              }
            }
          }
        }
      }

      // ── Collect results ──
      for (i, spec) in odn_sensors.iter().enumerate() {
        if let Some(v) = temp_values[i] {
          temps.push(NameValue {
            name: format!("{name} {}", spec.label),
            value: v,
          });
        }
      }
      if let Some(v) = soc_temp {
        temps.push(NameValue {
          name: format!("{name} SoC"),
          value: v,
        });
      }
    }

    if temps.is_empty() {
      Err("AMD ADL: no temperature sensors returned".to_string())
    } else {
      Ok(temps)
    }
  })
  .await
  .map_err(|e| {
    log_error!(
      "join_error",
      "adl_provider::get_amd_gpu_temperatures",
      Some(e.to_string())
    );
    "AMD GPU temperature retrieval failed".to_string()
  })?
}

/// Get the average GPU core usage across all active AMD adapters. An idle
/// integrated GPU without a desktop would only pull the average down.
///
/// Fallback chain: OD5 Activity → OD8 PMLog usage → error.
pub async fn get_amd_gpu_usage() -> Result<f32, String> {
  spawn_blocking(|| {
    let adl_guard = lock_adl().ok_or("AMD ADL library not available")?;
    let adl = &*adl_guard;
    let adapters = enumerate_adapters(adl);

    if adapters.is_empty() {
      return Err("No active AMD GPU adapters found".to_string());
    }

    let mut total: f32 = 0.0;
    let mut count = 0u32;

    for adapter in adapters.iter().filter(|adapter| adapter.active) {
      if let (Some(u), _) = read_activity(adl, adapter) {
        total += u;
        count += 1;
      }
    }

    if count == 0 {
      Err("AMD ADL: no usage data collected".to_string())
    } else {
      Ok(total / count as f32)
    }
  })
  .await
  .map_err(|e| {
    log_error!(
      "join_error",
      "adl_provider::get_amd_gpu_usage",
      Some(e.to_string())
    );
    "AMD GPU usage retrieval failed".to_string()
  })?
}

/// Check whether the ADL library is available (AMD driver installed).
///
/// The first call loads the driver DLL and creates the ADL context, so it
/// runs on the blocking pool; later calls return the cached answer.
pub async fn is_available() -> bool {
  get_or_init_off_runtime(&ADL_INSTANCE, || try_load_adl().map(Mutex::new))
    .await
    .is_some_and(Option::is_some)
}

/// The value of `cell`, initialised by `init` on the blocking pool when it
/// is still empty. Returns `None` only when the runtime is shutting down
/// before `init` ran; a panic in `init` is raised again here.
async fn get_or_init_off_runtime<T: Send + Sync>(
  cell: &'static OnceLock<T>,
  init: fn() -> T,
) -> Option<&'static T> {
  if let Some(value) = cell.get() {
    return Some(value);
  }
  match spawn_blocking(move || cell.get_or_init(init)).await {
    Ok(value) => Some(value),
    Err(error) if error.is_panic() => std::panic::resume_unwind(error.into_panic()),
    // Only a runtime shutting down cancels a blocking task.
    Err(_) => None,
  }
}

/// Per-adapter metric with PCI BDF for cross-API GPU identification.
pub struct AdlAdapterMetric {
  pub adapter_name: String,
  pub bus: i32,
  pub device: i32,
  pub function: i32,
  pub value: f32,
}

/// One adapter's GPU core usage and clocks, with its PCI BDF.
pub struct AdlAdapterActivity {
  pub adapter_name: String,
  pub bus: i32,
  pub device: i32,
  pub function: i32,
  pub usage: Option<f32>,
  pub clocks: GpuClocks,
}

/// Get the GPU core usage and clocks of every AMD adapter read, including one
/// that answered neither.
pub async fn get_amd_gpu_activity_per_adapter() -> Result<Vec<AdlAdapterActivity>, String>
{
  spawn_blocking(|| {
    let adl_guard = lock_adl().ok_or("AMD ADL library not available")?;
    let adl = &*adl_guard;
    let adapters = enumerate_adapters(adl);

    if adapters.is_empty() {
      return Err("No active AMD GPU adapters found".to_string());
    }

    Ok(
      adapters
        .iter()
        .map(|adapter| {
          let (usage, clocks) = read_activity(adl, adapter);
          AdlAdapterActivity {
            adapter_name: adapter.adapter_name.clone(),
            bus: adapter.bus_number,
            device: adapter.device_number,
            function: adapter.function_number,
            usage,
            clocks,
          }
        })
        .collect(),
    )
  })
  .await
  .map_err(|e| {
    log_error!(
      "join_error",
      "adl_provider::get_amd_gpu_activity_per_adapter",
      Some(e.to_string())
    );
    "AMD GPU per-adapter activity retrieval failed".to_string()
  })?
}

/// Get per-adapter GPU core temperature for monitoring/archiving.
///
/// Returns [`AdlAdapterMetric`] (name + BDF + temperature_celsius) for each
/// active AMD adapter, using the best available temperature source (Core/Edge sensor).
pub async fn get_amd_gpu_temperatures_per_adapter()
-> Result<Vec<AdlAdapterMetric>, String> {
  spawn_blocking(|| {
    let adl_guard = lock_adl().ok_or("AMD ADL library not available")?;
    let adl = &*adl_guard;
    let adapters = enumerate_adapters(adl);

    if adapters.is_empty() {
      return Err("No active AMD GPU adapters found".to_string());
    }

    let mut results: Vec<AdlAdapterMetric> = Vec::new();

    for adapter in &adapters {
      let idx = adapter.adapter_index;
      let mut temp: Option<i32> = None;

      // Phase 1: OD5 baseline (Core temperature)
      if adapter.overdrive_supported {
        temp = read_od5_temperature(adl, idx);
      }

      // Phase 2: ODN override (OD ≥ 7) — Edge sensor
      if adapter.overdrive_supported
        && adapter.overdrive_level >= 7
        && let Some(v) = read_odn_temperature(adl, idx, ODNT_EDGE)
      {
        temp = Some(v);
      }

      // Phase 3: PMLog / OD8 supplement
      let has_gap = temp.is_none();
      if adapter.overdrive_level >= 8 || !adapter.overdrive_supported || has_gap {
        temp = core_temperature_with_pmlog(temp, query_pmlog_data(adl, idx).as_ref());
      }

      if let Some(t) = temp {
        results.push(AdlAdapterMetric {
          adapter_name: adapter.adapter_name.clone(),
          bus: adapter.bus_number,
          device: adapter.device_number,
          function: adapter.function_number,
          value: t as f32,
        });
      }
    }

    if results.is_empty() {
      Err("AMD ADL: no per-adapter temperature data collected".to_string())
    } else {
      Ok(results)
    }
  })
  .await
  .map_err(|e| {
    log_error!(
      "join_error",
      "adl_provider::get_amd_gpu_temperatures_per_adapter",
      Some(e.to_string())
    );
    "AMD GPU per-adapter temperature retrieval failed".to_string()
  })?
}

#[cfg(test)]
mod tests {
  use super::*;

  static RELEASE_SLOW_INIT: Mutex<Option<std::sync::mpsc::Receiver<()>>> =
    Mutex::new(None);

  /// Stands in for a slow first DLL load: it returns once a task on the
  /// caller's runtime signals, or after 5 s if that task never runs.
  fn slow_init() -> bool {
    let release = RELEASE_SLOW_INIT.lock().unwrap().take().unwrap();
    release
      .recv_timeout(std::time::Duration::from_secs(5))
      .is_ok()
  }

  #[tokio::test(flavor = "current_thread")]
  async fn first_initialisation_lets_other_tasks_run_while_it_loads() {
    static CELL: OnceLock<bool> = OnceLock::new();
    let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
    RELEASE_SLOW_INIT.lock().unwrap().replace(release_rx);

    let (released, ()) = tokio::join!(get_or_init_off_runtime(&CELL, slow_init), async {
      // An init that already gave up has dropped its receiver.
      let _ = release_tx.send(());
    });

    assert_eq!(
      released,
      Some(&true),
      "the runtime stayed blocked until the load gave up"
    );
    assert_eq!(get_or_init_off_runtime(&CELL, || false).await, Some(&true));
  }

  #[test]
  fn adl_malloc_rejects_non_positive_and_returns_aligned_pointer() {
    unsafe {
      assert!(adl_malloc(0).is_null());
      assert!(adl_malloc(-16).is_null());

      let ptr = adl_malloc(64);
      assert!(!ptr.is_null());
      #[cfg(target_pointer_width = "64")]
      assert_eq!(
        (ptr as usize) % 16,
        0,
        "Win64 CRT malloc must be 16-byte aligned"
      );
      free(ptr);
    }
  }

  #[test]
  fn adapter_info_buffer_size_rejects_overflow() {
    assert_eq!(
      adapter_info_buffer_size(2),
      Some((2 * std::mem::size_of::<AdlAdapterInfo>()) as i32)
    );
    assert_eq!(adapter_info_buffer_size(usize::MAX), None);
    assert_eq!(adapter_info_buffer_size(i32::MAX as usize), None);
  }

  fn listed(index: i32, bus: i32, active: bool) -> ListedAdapter {
    ListedAdapter {
      index,
      name: format!("GPU {bus}"),
      bdf: (bus, 0, 0),
      active,
    }
  }

  fn chosen_indices(listed: Vec<ListedAdapter>, integrated: &[i32]) -> Vec<i32> {
    choose_adapters(listed, |index| integrated.contains(&index))
      .iter()
      .map(|adapter| adapter.index)
      .collect()
  }

  #[test]
  fn an_integrated_gpu_without_a_desktop_is_read_once() {
    let outputs = vec![listed(0, 17, false), listed(1, 17, false)];
    assert_eq!(chosen_indices(outputs, &[0, 1]), [0]);
  }

  #[test]
  fn a_discrete_gpu_without_a_desktop_is_left_alone() {
    let gpus = vec![listed(0, 17, true), listed(1, 3, false)];
    assert_eq!(chosen_indices(gpus, &[0]), [0]);
  }

  #[test]
  fn a_gpu_is_read_through_its_active_entry_wherever_it_is_listed() {
    let outputs = vec![listed(0, 3, false), listed(1, 3, true), listed(2, 3, true)];
    assert_eq!(chosen_indices(outputs, &[]), [1]);
  }

  #[test]
  fn only_a_valid_asic_bit_marks_a_gpu_integrated() {
    assert!(is_integrated_asic(ADL_ASIC_INTEGRATED, ADL_ASIC_INTEGRATED));
    assert!(is_integrated_asic(ADL_ASIC_FUSION, ADL_ASIC_FUSION));
    assert!(!is_integrated_asic(ADL_ASIC_INTEGRATED, 0));
    assert!(!is_integrated_asic(1, 1));
  }

  fn pmlog_with(readings: &[(u32, i32)]) -> AdlPmLogDataOutput2 {
    let mut output = AdlPmLogDataOutput2::default();
    for &(sensor_id, value) in readings {
      output.sensors[sensor_id as usize] = AdlSingleSensorData {
        supported: 1,
        value,
      };
    }
    output
  }

  #[test]
  fn core_temperature_falls_back_to_the_gfx_sensor_an_apu_reports() {
    let apu = pmlog_with(&[(PMLOG_TEMPERATURE_GFX, 40), (PMLOG_TEMPERATURE_SOC, 46)]);
    assert_eq!(core_temperature_with_pmlog(None, Some(&apu)), Some(40));
    assert_eq!(core_temperature_with_pmlog(Some(55), Some(&apu)), Some(55));

    let discrete =
      pmlog_with(&[(PMLOG_TEMPERATURE_EDGE, 60), (PMLOG_TEMPERATURE_GFX, 40)]);
    assert_eq!(
      core_temperature_with_pmlog(Some(55), Some(&discrete)),
      Some(60)
    );
    assert_eq!(core_temperature_with_pmlog(Some(55), None), Some(55));
  }

  #[test]
  fn extract_pmlog_sensor_respects_supported_flag_and_bounds() {
    let mut output = AdlPmLogDataOutput2::default();
    output.sensors[PMLOG_TEMPERATURE_EDGE as usize] = AdlSingleSensorData {
      supported: 1,
      value: 67,
    };
    output.sensors[PMLOG_TEMPERATURE_HOTSPOT as usize] = AdlSingleSensorData {
      supported: 0,
      value: 99,
    };

    assert_eq!(
      extract_pmlog_sensor(&output, PMLOG_TEMPERATURE_EDGE),
      Some(67)
    );
    assert_eq!(
      extract_pmlog_sensor(&output, PMLOG_TEMPERATURE_HOTSPOT),
      None
    );
    assert_eq!(
      extract_pmlog_sensor(&output, ADL_PMLOG_MAX_SENSORS as u32),
      None
    );
  }

  /// A synthetic PMLog answer: the listed sensors are supported. The ids and
  /// units follow `ADLSensorType` in AMD's `adl_defines.h`.
  fn pmlog(sensors: &[(u32, i32)]) -> AdlPmLogDataOutput2 {
    let mut output = AdlPmLogDataOutput2::default();
    for &(id, value) in sensors {
      output.sensors[id as usize] = AdlSingleSensorData {
        supported: 1,
        value,
      };
    }
    output
  }

  fn od5(engine_clock: i32, memory_clock: i32, usage: i32) -> AdlPmActivity {
    AdlPmActivity {
      engine_clock,
      memory_clock,
      activity_percent: usage,
      ..Default::default()
    }
  }

  /// Clock and usage sensors read from the integrated Radeon of a Ryzen 7
  /// 7800X3D with DDR5-5600 memory (2800 MHz), driver 32.0.21045.35002.
  #[test]
  fn clocks_of_a_captured_integrated_radeon() {
    let answer = pmlog(&[
      (PMLOG_CLK_GFXCLK, 600),
      (PMLOG_CLK_MEMCLK, 2800),
      (PMLOG_INFO_ACTIVITY_GFX, 0),
    ]);

    assert_eq!(
      clocks_from_answers(None, Some(&answer)),
      GpuClocks::from_driver_mhz(Some(600), Some(2800))
    );
  }

  #[test]
  fn clocks_prefer_pmlog_and_fall_back_to_od5_per_domain() {
    let both = pmlog(&[(PMLOG_CLK_GFXCLK, 2482), (PMLOG_CLK_MEMCLK, 1249)]);
    let core_only = pmlog(&[(PMLOG_CLK_GFXCLK, 2482)]);
    // 10 kHz: 1366 MHz and 2000 MHz.
    let od5 = od5(136_600, 200_000, 50);

    for (od5, pmlog, expected) in [
      (Some(&od5), Some(&both), (Some(2482), Some(1249))),
      (Some(&od5), Some(&core_only), (Some(2482), Some(2000))),
      (Some(&od5), None, (Some(1366), Some(2000))),
      (None, Some(&core_only), (Some(2482), None)),
    ] {
      let clocks = clocks_from_answers(od5, pmlog);
      assert_eq!((clocks.core_mhz, clocks.memory_mhz), expected);
      assert_eq!(clocks.support, SensorSupport::Supported);
    }
  }

  #[test]
  fn clocks_are_unsupported_only_when_the_driver_lists_no_clock_sensor() {
    let usage_only = pmlog(&[(PMLOG_INFO_ACTIVITY_GFX, 12)]);
    let stopped = pmlog(&[(PMLOG_CLK_GFXCLK, 0)]);

    assert_eq!(
      clocks_from_answers(None, Some(&usage_only)),
      GpuClocks::UNSUPPORTED
    );
    assert_eq!(
      clocks_from_answers(None, Some(&stopped)),
      GpuClocks::default()
    );
    assert_eq!(clocks_from_answers(None, None), GpuClocks::default());
    assert_eq!(
      clocks_from_answers(Some(&od5(0, -1, 5)), None),
      GpuClocks::default()
    );
  }

  #[test]
  fn usage_prefers_pmlog_over_od5() {
    let od5 = od5(0, 0, 40);
    let with_usage = pmlog(&[(PMLOG_INFO_ACTIVITY_GFX, 135)]);
    let without_usage = pmlog(&[(PMLOG_CLK_GFXCLK, 800)]);

    assert_eq!(
      usage_from_answers(Some(&od5), Some(&with_usage)),
      Some(100.0)
    );
    assert_eq!(
      usage_from_answers(Some(&od5), Some(&without_usage)),
      Some(40.0)
    );
    assert_eq!(usage_from_answers(None, Some(&without_usage)), None);
  }

  #[test]
  fn clamp_usage_percent_bounds_both_ends() {
    assert_eq!(clamp_usage_percent(-15), 0.0);
    assert_eq!(clamp_usage_percent(0), 0.0);
    assert_eq!(clamp_usage_percent(42), 42.0);
    assert_eq!(clamp_usage_percent(135), 100.0);
  }
}
