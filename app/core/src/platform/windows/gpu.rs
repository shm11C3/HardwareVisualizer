use crate::enums::error::PlatformError;
use crate::models::hardware::{GraphicInfo, GraphicsDriver};
use crate::models::{GpuClockLimits, GpuClocks, GpuPower, GpuSample};
use crate::providers;
use crate::providers::adl_provider::{AdlAdapterActivity, AdlAdapterMetric};
use crate::providers::directx::{AdapterDiscovery, InventoryAdapter};
use crate::providers::nvml_provider::NvmlReadings;
use crate::{log_error, log_warn};
use std::collections::HashMap;

pub async fn get_gpu_usage() -> Result<(f32, String), PlatformError> {
  use providers::pdh_provider::GpuEngineType;

  // 1. NVAPI (NVIDIA)
  if let Ok(usage) = providers::nvapi_provider::get_nvidia_gpu_usage().await {
    return Ok(((usage * 100.0).round(), "NVAPI".to_string()));
  }

  // 2. ADL (AMD) – dedicated API for AMD GPUs
  if providers::adl_provider::is_available().await {
    if let Ok(usage) = providers::adl_provider::get_amd_gpu_usage().await {
      return Ok((usage.round(), "ADL".to_string()));
    }
    log_warn!(
      "adl_fallback",
      "get_gpu_usage",
      Some("ADL usage query failed, falling back to PDH")
    );
  }

  // 3. Intel via PDH + DXGI LUID (cached)
  let intel_gpu = providers::directx::get_gpu_luid_info_cached()
    .await
    .iter()
    .find(|gpu| gpu.name.contains("Intel"));
  if let Some(gpu) = intel_gpu
    && let Ok(usage) = providers::pdh_provider::query_gpu_usage_by_luid_and_engine(
      gpu.luid_high,
      gpu.luid_low,
      GpuEngineType::Graphics3D,
    )
    .await
  {
    return Ok(((usage * 100.0).round(), "PDH (Intel)".to_string()));
  }

  // 4. PDH (generic fallback using Windows Performance Counters)
  match providers::pdh_provider::query_gpu_usage_by_device_and_engine(
    GpuEngineType::Graphics3D,
  )
  .await
  {
    Ok(usage) => Ok(((usage * 100.0).round(), "PDH".to_string())),
    Err(e) => Err(PlatformError::unavailable(format!(
      "Failed to get GPU usage from NVIDIA API, AMD ADL, and PDH: {e:?}"
    ))),
  }
}

/// Always returns raw degrees Celsius. Presentation conversion lives at
/// the App-side boundary.
pub async fn get_gpu_temperature()
-> Result<Vec<crate::models::hardware::NameValue>, PlatformError> {
  let mut all_temps: Vec<crate::models::hardware::NameValue> = Vec::new();

  // 1. NVAPI (NVIDIA)
  if let Ok(nvidia_temps) = providers::nvapi_provider::get_nvidia_gpu_temperature().await
  {
    for temp in &nvidia_temps {
      all_temps.push(crate::models::hardware::NameValue {
        name: temp.name.clone(),
        value: temp.value,
      });
    }
  }

  // 2. ADL (AMD)
  if let Ok(amd_temps) = providers::adl_provider::get_amd_gpu_temperatures().await {
    for temp in &amd_temps {
      all_temps.push(crate::models::hardware::NameValue {
        name: temp.name.clone(),
        value: temp.value,
      });
    }
  }

  if all_temps.is_empty() {
    Err(PlatformError::unavailable(
      "Failed to get GPU temperature from any provider",
    ))
  } else {
    Ok(all_temps)
  }
}

pub async fn get_gpu_info() -> Result<Vec<GraphicInfo>, PlatformError> {
  use providers::{directx, nvapi_provider};

  Ok(
    collect_gpu_inventory(
      directx::get_gpu_inventory().await,
      nvapi_provider::get_nvidia_gpu_info(),
    )
    .await,
  )
}

pub async fn graphics_drivers() -> Vec<GraphicsDriver> {
  use providers::setupdi_provider::enumerate_display_adapters;

  match tokio::task::spawn_blocking(enumerate_display_adapters).await {
    Ok(adapters) => adapters
      .into_iter()
      .map(|adapter| GraphicsDriver {
        adapter_name: adapter.description,
        version: adapter.driver_version,
      })
      .collect(),
    Err(error) => {
      log_error!("join_error", "graphics_drivers", Some(error.to_string()));
      Vec::new()
    }
  }
}

async fn collect_gpu_inventory(
  discovery: Result<AdapterDiscovery<InventoryAdapter>, String>,
  nvidia_inventory: impl Future<Output = Result<Vec<GraphicInfo>, String>>,
) -> Vec<GraphicInfo> {
  let AdapterDiscovery { adapters, error } =
    discovery.unwrap_or_else(|error| AdapterDiscovery {
      adapters: Vec::new(),
      error: Some(error),
    });
  if let Some(error) = error {
    log_error!("dxgi_error", "get_gpu_info", Some(error));
    // A missing adapter can make both a name and a legacy id look unique.
    if !adapters.is_empty() {
      return adapters
        .into_iter()
        .filter(|adapter| !adapter.is_indirect_alias)
        .map(|adapter| adapter.info)
        .collect();
    }
  }
  let has_dxgi_adapters = !adapters.is_empty();
  // Filtering software adapters can leave a successful DXGI query empty.
  let nvidia = if !has_dxgi_adapters
    || adapters
      .iter()
      .any(|adapter| adapter.vendor_id == NVIDIA_VENDOR_ID)
  {
    nvidia_inventory.await.unwrap_or_default()
  } else {
    Vec::new()
  };

  if has_dxgi_adapters {
    merge_gpu_inventory(adapters, &nvidia)
  } else {
    nvidia
      .into_iter()
      .filter(|info| !info.id.is_empty())
      .collect()
  }
}

fn merge_gpu_inventory(
  mut adapters: Vec<InventoryAdapter>,
  nvidia: &[GraphicInfo],
) -> Vec<GraphicInfo> {
  use std::collections::HashMap;

  let mut name_counts = HashMap::new();
  for adapter in &adapters {
    *name_counts.entry(adapter.info.name.clone()).or_insert(0) += 1;
  }

  for adapter in &mut adapters {
    if adapter.vendor_id != NVIDIA_VENDOR_ID
      || adapter.info.name.is_empty()
      || name_counts[&adapter.info.name] != 1
    {
      continue;
    }

    // DXGI LUIDs and NVAPI GPU ids are separate namespaces. Use the name
    // only when exactly one adapter on each side reports it (ADR 0016).
    let mut matches = nvidia.iter().filter(|gpu| gpu.name == adapter.info.name);
    if let (Some(gpu), None) = (matches.next(), matches.next()) {
      adapter.info.clock = gpu.clock;
      adapter.info.core_count.clone_from(&gpu.core_count);
      adapter.legacy_device_id = (!gpu.id.is_empty()).then(|| gpu.id.clone());
    }
  }

  let mut legacy_id_counts = HashMap::new();
  for id in adapters.iter().filter_map(|a| a.legacy_device_id.as_ref()) {
    *legacy_id_counts.entry(id.clone()).or_insert(0) += 1;
  }
  adapters
    .into_iter()
    // Keep the original name and legacy-id counts so hiding a display alias
    // cannot change the inventory id of its physical renderer.
    .filter(|adapter| !adapter.is_indirect_alias)
    .map(|mut adapter| {
      if let Some(id) = adapter.legacy_device_id
        && legacy_id_counts[&id] == 1
      {
        adapter.info.id = id;
      }
      adapter.info
    })
    .collect()
}

#[cfg(test)]
mod inventory_tests {
  use super::*;

  // Synthetic DXGI rows use LUIDs. NVAPI ids below are opaque decimal
  // values, as in the legacy inventory, and are distinct from both LUIDs
  // and the live stream's nvapi:<id> keys.
  fn adapter(low: u32, vendor_id: u32, name: &str) -> InventoryAdapter {
    InventoryAdapter {
      info: GraphicInfo {
        id: format!("dxgi:0:{low}"),
        name: name.into(),
        vendor_name: format!("0x{vendor_id:04X}"),
        clock: 0,
        memory_size: "4096 MB".into(),
        memory_size_dedicated: "8192 MB".into(),
        core_count: None,
      },
      vendor_id,
      is_indirect_alias: false,
      legacy_device_id: None,
    }
  }

  fn nvidia_info(id: &str, name: &str) -> GraphicInfo {
    GraphicInfo {
      id: id.into(),
      name: name.into(),
      vendor_name: "NVIDIA".into(),
      clock: 1_800_000,
      memory_size: "N/A".into(),
      memory_size_dedicated: "N/A".into(),
      core_count: Some("3072".into()),
    }
  }

  fn complete_inventory(
    adapters: Vec<InventoryAdapter>,
  ) -> AdapterDiscovery<InventoryAdapter> {
    AdapterDiscovery {
      adapters,
      error: None,
    }
  }

  #[tokio::test]
  async fn no_dxgi_hardware_rows_preserves_nvapi_inventory() {
    let name = "NVIDIA GeForce RTX 4060";
    for adapters in [
      Ok(complete_inventory(Vec::new())),
      Ok(AdapterDiscovery {
        adapters: Vec::new(),
        error: Some("DXGI enumeration interrupted".into()),
      }),
      Err("DXGI factory unavailable".into()),
    ] {
      let inventory = collect_gpu_inventory(adapters, async {
        Ok(vec![nvidia_info("272514048", name), nvidia_info("", "")])
      })
      .await;

      assert_eq!(inventory.len(), 1);
      assert_eq!(inventory[0].id, "272514048");
      assert_eq!(inventory[0].name, name);
      assert_eq!(inventory[0].core_count.as_deref(), Some("3072"));
    }
  }

  #[tokio::test]
  async fn healthy_non_nvidia_dxgi_inventory_skips_nvapi() {
    let adapters = vec![adapter(42, 0x17cb, "Qualcomm Adreno")];
    let inventory = collect_gpu_inventory(Ok(complete_inventory(adapters)), async {
      panic!("A nonempty inventory without NVIDIA hardware does not need NVAPI");
    })
    .await;

    assert_eq!(inventory.len(), 1);
    assert_eq!(inventory[0].id, "dxgi:0:42");
  }

  #[tokio::test]
  async fn empty_dxgi_inventory_with_nvapi_failure_stays_empty() {
    let inventory = collect_gpu_inventory(Ok(complete_inventory(Vec::new())), async {
      Err("NVAPI unavailable".into())
    })
    .await;

    assert!(inventory.is_empty());
  }

  #[tokio::test]
  async fn partial_dxgi_inventory_keeps_rows_without_guessing_unique_ids() {
    let mut amd = adapter(41, 0x1002, "AMD Radeon");
    amd.legacy_device_id = Some("29884".into());
    let discovery = AdapterDiscovery {
      adapters: vec![
        amd,
        adapter(42, NVIDIA_VENDOR_ID, "NVIDIA GeForce RTX 4060"),
      ],
      error: Some("One adapter description is unavailable".into()),
    };
    let inventory = collect_gpu_inventory(Ok(discovery), async {
      panic!("A partial DXGI inventory cannot prove a unique NVAPI name match");
    })
    .await;

    assert_eq!(inventory.len(), 2);
    assert_eq!(inventory[0].id, "dxgi:0:41");
    assert_eq!(inventory[1].id, "dxgi:0:42");
  }

  #[tokio::test]
  async fn hiding_an_indirect_display_preserves_the_renderers_inventory_id() {
    let name = "NVIDIA GeForce RTX 5080";
    for error in [
      None,
      Some("A different DXGI descriptor was unavailable".into()),
    ] {
      let mut alias = adapter(43, NVIDIA_VENDOR_ID, name);
      alias.is_indirect_alias = true;
      let discovery = AdapterDiscovery {
        adapters: vec![alias, adapter(42, NVIDIA_VENDOR_ID, name)],
        error,
      };
      let inventory = collect_gpu_inventory(Ok(discovery), async {
        Ok(vec![nvidia_info("256", name)])
      })
      .await;

      assert_eq!(inventory.len(), 1);
      assert_eq!(inventory[0].id, "dxgi:0:42");
    }
  }

  #[test]
  fn nvapi_absence_keeps_nvidia_and_unrecognized_hardware_in_inventory() {
    let inventory = merge_gpu_inventory(
      vec![
        adapter(41, NVIDIA_VENDOR_ID, "NVIDIA GeForce RTX 4060"),
        adapter(42, 0x17cb, "Qualcomm Adreno"),
      ],
      &[],
    );

    assert_eq!(inventory.len(), 2);
    assert_eq!(inventory[0].id, "dxgi:0:41");
    assert_eq!(inventory[0].memory_size_dedicated, "8192 MB");
    assert_eq!(inventory[0].clock, 0);
    assert_eq!(inventory[1].name, "Qualcomm Adreno");
    assert_eq!(inventory[1].id, "dxgi:0:42");
  }

  #[test]
  fn unique_nvapi_match_preserves_dxgi_memory_and_partial_vendor_fields() {
    let name = "NVIDIA GeForce RTX 4060";
    let mut vendor_info = nvidia_info("272514048", name);
    vendor_info.clock = 0;
    let inventory =
      merge_gpu_inventory(vec![adapter(41, NVIDIA_VENDOR_ID, name)], &[vendor_info]);

    assert_eq!(inventory.len(), 1);
    assert_eq!(inventory[0].id, "272514048");
    assert_eq!(inventory[0].memory_size_dedicated, "8192 MB");
    assert_eq!(inventory[0].clock, 0);
    assert_eq!(inventory[0].core_count.as_deref(), Some("3072"));
  }

  #[test]
  fn identical_adapters_on_either_side_decline_nvapi_enrichment() {
    let name = "NVIDIA GeForce RTX 4060";
    let vendor_info = nvidia_info("272514048", name);
    let two_dxgi = merge_gpu_inventory(
      vec![
        adapter(41, NVIDIA_VENDOR_ID, name),
        adapter(42, NVIDIA_VENDOR_ID, name),
      ],
      std::slice::from_ref(&vendor_info),
    );
    let two_nvapi = merge_gpu_inventory(
      vec![adapter(41, NVIDIA_VENDOR_ID, name)],
      &[vendor_info, nvidia_info("272580608", name)],
    );

    assert_eq!(two_dxgi.len(), 2);
    assert_eq!(two_dxgi[1].id, "dxgi:0:42");
    assert_eq!(two_nvapi.len(), 1);
    for gpu in two_dxgi.iter().chain(&two_nvapi) {
      assert!(gpu.id.starts_with("dxgi:"));
      assert_eq!(gpu.clock, 0);
      assert_eq!(gpu.core_count, None);
    }
  }

  #[test]
  fn legacy_model_id_is_kept_only_when_unique() {
    let mut amd = adapter(41, 0x1002, "AMD Radeon");
    amd.legacy_device_id = Some("29884".into());
    let unique = merge_gpu_inventory(vec![amd], &[]);
    assert_eq!(unique[0].id, "29884");

    let mut first = adapter(41, 0x1002, "AMD Radeon");
    let mut second = adapter(42, 0x1002, "AMD Radeon");
    first.legacy_device_id = Some("29884".into());
    second.legacy_device_id = first.legacy_device_id.clone();
    let duplicate = merge_gpu_inventory(vec![first, second], &[]);
    assert_eq!(duplicate[0].id, "dxgi:0:41");
    assert_eq!(duplicate[1].id, "dxgi:0:42");
  }
}

pub async fn sample_gpus() -> Vec<GpuSample> {
  use crate::providers::nvml_provider;

  let Some(nvidia_gpus) = sample_off_runtime(sample_nvapi_gpus).await else {
    return Vec::new();
  };
  let pci_addresses = nvidia_gpus
    .iter()
    .filter_map(|(_, pci_address)| pci_address.clone())
    .collect();
  let nvml_readings = nvml_provider::readings(pci_addresses).await;
  let mut gpu_metrics = join_nvml_readings(nvidia_gpus, nvml_readings);

  if crate::providers::adl_provider::is_available().await {
    sample_amd_gpus(&mut gpu_metrics).await;
  }

  sample_pdh_gpus(&mut gpu_metrics).await;

  gpu_metrics
}

/// Run a synchronous vendor read on the blocking pool. NVAPI calls are
/// synchronous driver calls, and run on a runtime worker they also held
/// up the tasks queued on that worker every tick (#1937). Returns `None`
/// only when the runtime is shutting down; a panic in `read` is raised
/// again here.
async fn sample_off_runtime<T: Send + 'static>(read: fn() -> T) -> Option<T> {
  match tokio::task::spawn_blocking(read).await {
    Ok(result) => Some(result),
    Err(error) if error.is_panic() => std::panic::resume_unwind(error.into_panic()),
    // Only a runtime shutting down cancels a blocking task.
    Err(_) => None,
  }
}

/// Give each NVAPI sample what NVML read at its PCI address.
fn join_nvml_readings(
  nvidia_gpus: Vec<(GpuSample, Option<String>)>,
  mut nvml_readings: HashMap<String, NvmlReadings>,
) -> Vec<GpuSample> {
  nvidia_gpus
    .into_iter()
    .map(|(mut sample, pci_address)| {
      if let Some(readings) =
        pci_address.and_then(|address| nvml_readings.remove(&address))
      {
        sample.clock_limits = readings.clock_limits;
        sample.power = readings.power;
        sample.cooler_level = readings.cooler_level;
      }
      sample
    })
    .collect()
}

/// One NVAPI sample per NVIDIA GPU, with the PCI address NVML knows the GPU
/// by. Blocks on driver calls.
fn sample_nvapi_gpus() -> Vec<(GpuSample, Option<String>)> {
  use crate::providers::nvapi_provider;

  nvapi_provider::enumerate_physical_gpus()
    .map(|gpus| {
      gpus
        .iter()
        .map(|gpu| {
          let name = gpu.full_name().unwrap_or_else(|_| "Unknown".to_string());
          let usage = nvapi_provider::get_gpu_usage_from_physical_gpu(gpu);
          let temperature =
            nvapi_provider::get_gpu_temperature_from_physical_gpu(gpu).map(|t| t as f32);
          let memory_usage =
            nvapi_provider::get_gpu_dedicated_memory_usage_from_physical_gpu(gpu)
              .map(|kb| kb as f32);
          let sample = GpuSample {
            gpu_id: format!("nvapi:{}", gpu.gpu_id().unwrap_or(0)),
            name,
            usage,
            temperature,
            dedicated_memory_kb: memory_usage,
            cooler_level: None,
            clocks: nvapi_provider::get_gpu_clocks_from_physical_gpu(gpu),
            clock_limits: GpuClockLimits::Unknown,
            power: GpuPower::Unknown,
            source: "NVAPI".to_string(),
          };
          (
            sample,
            nvapi_provider::get_pci_address_from_physical_gpu(gpu),
          )
        })
        .collect()
    })
    .unwrap_or_default()
}

/// Build a lookup table that maps PCI BDF to DXGI device description
/// (= the canonical GPU name used by `get_gpu_info` / `GraphicInfo`).
///
/// The table is computed once via SetupDi and cached for the lifetime of
/// the process. SetupDi calls are blocking Win32 APIs, so the first
/// invocation offloads them to the Tokio blocking thread pool.
async fn bdf_to_dxgi_name() -> &'static std::collections::HashMap<(i32, i32, i32), String>
{
  use crate::providers::setupdi_provider;

  static MAP: tokio::sync::OnceCell<std::collections::HashMap<(i32, i32, i32), String>> =
    tokio::sync::OnceCell::const_new();

  MAP
    .get_or_init(|| async {
      match tokio::task::spawn_blocking(|| {
        let adapters = setupdi_provider::enumerate_display_adapters();
        adapters
          .into_iter()
          .map(|a| ((a.bus, a.device, a.function), a.description))
          .collect()
      })
      .await
      {
        Ok(map) => map,
        Err(e) => {
          log_error!(
            &format!("SetupDi enumeration task failed: {e}"),
            "platform::windows::gpu::bdf_to_dxgi_name",
            None::<&str>
          );
          std::collections::HashMap::new()
        }
      }
    })
    .await
}

/// Resolve a GPU's canonical name using the Windows BDF to DXGI name map.
///
/// Returns the mapped DXGI name on hit, or the original adapter name on miss.
fn resolve_gpu_name_from_bdf_map(
  bdf_map: &std::collections::HashMap<(i32, i32, i32), String>,
  adapter_name: &str,
  bus: i32,
  device: i32,
  function: i32,
) -> String {
  bdf_map
    .get(&(bus, device, function))
    .cloned()
    .unwrap_or_else(|| adapter_name.to_string())
}

/// Collect AMD GPU usage, clocks and temperature via ADL.
/// VRAM usage is not available via ADL.
///
/// Activity (usage and clocks) and temperature are queried independently and joined by PCI BDF, so
/// an adapter appears once with whichever readings its queries produced. An
/// adapter whose usage query fails but whose temperature query succeeds keeps
/// an ADL-keyed sample with `usage: None`; `sample_pdh_gpus` may later fill
/// that missing usage in place.
async fn sample_amd_gpus(gpu_metrics: &mut Vec<GpuSample>) {
  use crate::providers::adl_provider;

  let activities = adl_provider::get_amd_gpu_activity_per_adapter()
    .await
    .unwrap_or_default();
  let temps = adl_provider::get_amd_gpu_temperatures_per_adapter()
    .await
    .unwrap_or_default();

  let adapters = join_adl_metrics_by_bdf(&activities, &temps);
  if adapters.is_empty() {
    return;
  }

  let bdf_map = bdf_to_dxgi_name().await;

  for adapter in adapters {
    let name = resolve_gpu_name_from_bdf_map(
      bdf_map,
      &adapter.adapter_name,
      adapter.bus,
      adapter.device,
      adapter.function,
    );
    gpu_metrics.push(GpuSample {
      gpu_id: adl_gpu_id(adapter.bus, adapter.device, adapter.function),
      name,
      usage: adapter.usage,
      temperature: adapter.temperature,
      dedicated_memory_kb: None,
      cooler_level: None,
      clocks: adapter.clocks,
      clock_limits: GpuClockLimits::Unsupported,
      power: GpuPower::Unsupported,
      source: "ADL".to_string(),
    });
  }
}

/// One AMD adapter's readings after joining ADL's per-metric answers by BDF.
struct AdlAdapterReadings {
  adapter_name: String,
  bus: i32,
  device: i32,
  function: i32,
  usage: Option<f32>,
  temperature: Option<f32>,
  clocks: GpuClocks,
}

/// Join ADL's per-adapter activity and temperature answers into one entry per
/// PCI address.
///
/// The two queries answer independently — an APU can refuse the usage query
/// while answering the temperature query — so the set of adapters ADL
/// measured is the union of both result sets, not the usage list alone.
/// Keying the emitted samples on the usage list dropped a temperature ADL
/// actually produced (#1991). Usage entries keep their query order; adapters
/// only the temperature query answered follow in theirs.
///
/// Clocks alone do not add an adapter: PDH samples it instead, and giving it
/// an ADL id would split the history archived under its `pdh:` id.
fn join_adl_metrics_by_bdf(
  activities: &[AdlAdapterActivity],
  temps: &[AdlAdapterMetric],
) -> Vec<AdlAdapterReadings> {
  let temp_map: std::collections::HashMap<(i32, i32, i32), f32> = temps
    .iter()
    .map(|m| ((m.bus, m.device, m.function), m.value))
    .collect();

  let mut joined: Vec<AdlAdapterReadings> = activities
    .iter()
    .filter(|m| m.usage.is_some())
    .map(|m| AdlAdapterReadings {
      adapter_name: m.adapter_name.clone(),
      bus: m.bus,
      device: m.device,
      function: m.function,
      usage: m.usage,
      temperature: temp_map.get(&(m.bus, m.device, m.function)).copied(),
      clocks: m.clocks,
    })
    .collect();

  let usage_bdfs: std::collections::HashSet<(i32, i32, i32)> = joined
    .iter()
    .map(|m| (m.bus, m.device, m.function))
    .collect();
  let clocks: HashMap<(i32, i32, i32), GpuClocks> = activities
    .iter()
    .map(|m| ((m.bus, m.device, m.function), m.clocks))
    .collect();

  joined.extend(
    temps
      .iter()
      .filter(|m| !usage_bdfs.contains(&(m.bus, m.device, m.function)))
      .map(|m| AdlAdapterReadings {
        adapter_name: m.adapter_name.clone(),
        bus: m.bus,
        device: m.device,
        function: m.function,
        usage: None,
        temperature: Some(m.value),
        clocks: clocks
          .get(&(m.bus, m.device, m.function))
          .copied()
          .unwrap_or_default(),
      }),
  );

  joined
}

/// Collect usage via PDH performance counters, in two roles: add a sample for
/// every adapter no vendor API spoke for, and fill in the missing usage of a
/// vendor sample whose own usage query failed.
///
/// The vendor APIs come first because they carry temperature, VRAM, and fan
/// readings PDH does not expose; PDH is what keeps an adapter they cannot read
/// from disappearing entirely. An adapter absent from the sample stream has no
/// name, no readings, and no entry in the GPU switcher, which is how an AMD APU
/// that ADL enumerates but cannot measure became invisible next to a working
/// discrete card.
///
/// The fill role exists because vendor coverage is per-adapter, not
/// per-metric: an ADL sample carrying only a temperature still covers its
/// adapter, so no `pdh:` sample is added for it — yet PDH may well be able to
/// read the usage ADL could not. The reading is borrowed into the vendor
/// sample in place; identity stays vendor-keyed (the `pci:` id), because a
/// second id for the same adapter is the duplication
/// `is_covered_by_vendor_api` exists to prevent. The `source` field follows
/// the reading, because downstream it labels the usage, not the identity.
async fn sample_pdh_gpus(gpu_metrics: &mut Vec<GpuSample>) {
  use crate::providers::pdh_provider::{self, GpuEngineType};

  let adapters = crate::providers::directx::get_gpu_luid_info_cached().await;
  if adapters.is_empty() {
    return;
  }

  // Decided up front because the decision borrows `gpu_metrics` while the
  // loop below writes to it. Nothing is lost by deciding early: a sample PDH
  // adds is this loop's own output, and can never be the vendor API's answer
  // for a later adapter. Fill indices stay valid because the loop only
  // appends.
  let assignments: Vec<_> = {
    let sampled: Vec<(&str, &str, Option<f32>)> = gpu_metrics
      .iter()
      .map(|sample| (sample.gpu_id.as_str(), sample.name.as_str(), sample.usage))
      .collect();
    adapters
      .iter()
      .filter_map(|gpu| {
        pdh_assignment_for_adapter(gpu.vendor_id, &gpu.name, gpu.bdf, &sampled)
          .map(|assignment| (gpu, assignment))
      })
      .collect()
  };

  for (gpu, assignment) in assignments {
    let usage = pdh_provider::query_gpu_usage_by_luid_and_engine(
      gpu.luid_high,
      gpu.luid_low,
      GpuEngineType::Graphics3D,
    )
    .await
    .ok()
    .map(|v| (v * 100.0).round());

    match assignment {
      PdhAssignment::FillUsage(index) => {
        fill_usage_from_pdh(&mut gpu_metrics[index], usage);
      }
      PdhAssignment::AddAdapter => gpu_metrics.push(GpuSample {
        gpu_id: pdh_gpu_id(
          gpu.device_instance_id.as_deref(),
          gpu.luid_high,
          gpu.luid_low,
        ),
        name: gpu.name.clone(),
        usage,
        temperature: None,
        dedicated_memory_kb: None,
        cooler_level: None,
        clocks: GpuClocks::UNSUPPORTED,
        clock_limits: GpuClockLimits::Unsupported,
        power: GpuPower::Unsupported,
        source: "PDH".to_string(),
      }),
    }
  }
}

/// What the PDH pass owes one DXGI adapter, decided against the samples the
/// vendor APIs already produced.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PdhAssignment {
  /// No vendor API spoke for the adapter: add a new `pdh:`-keyed sample.
  AddAdapter,
  /// The vendor sample at this index speaks for the adapter but is missing
  /// its usage: fill the reading in place, keeping the vendor id.
  FillUsage(usize),
}

/// Decide the PDH pass's role for one DXGI adapter, given the vendor samples
/// as `(id, name, usage)`. `None` means the adapter needs nothing from PDH:
/// its covering vendor sample already carries a usage reading, or the
/// coverage claim cannot be pinned to a single sample.
fn pdh_assignment_for_adapter(
  vendor_id: u32,
  name: &str,
  bdf: Option<(i32, i32, i32)>,
  sampled: &[(&str, &str, Option<f32>)],
) -> Option<PdhAssignment> {
  let ids_and_names: Vec<(&str, &str)> = sampled
    .iter()
    .map(|(id, sampled_name, _)| (*id, *sampled_name))
    .collect();
  if !is_covered_by_vendor_api(vendor_id, name, bdf, &ids_and_names) {
    return Some(PdhAssignment::AddAdapter);
  }

  covering_sample_index(name, bdf, sampled)
    .filter(|&index| sampled[index].2.is_none())
    .map(PdhAssignment::FillUsage)
}

/// Apply a PDH usage reading to the vendor sample that covers an adapter.
///
/// Only a successful read may overwrite: `None` is already the vendor
/// sample's honest answer. `source` follows the reading — the field labels
/// the usage downstream (`gpu_source` is surfaced as the usage source), so a
/// usage PDH produced must credit PDH even though the sample's id and
/// temperature stay vendor-owned.
fn fill_usage_from_pdh(sample: &mut GpuSample, usage: Option<f32>) {
  if let Some(value) = usage {
    sample.usage = Some(value);
    sample.source = "PDH".to_string();
  }
}

fn unique_sample_index<F>(
  sampled: &[(&str, &str, Option<f32>)],
  mut predicate: F,
) -> Option<usize>
where
  F: FnMut(&(&str, &str, Option<f32>)) -> bool,
{
  let mut matches = sampled
    .iter()
    .enumerate()
    .filter(|(_, sample)| predicate(sample))
    .map(|(index, _)| index);
  let first = matches.next()?;
  match matches.next() {
    None => Some(first),
    Some(_) => None,
  }
}

/// The vendor sample that speaks for this adapter, joined the way coverage
/// was decided: by PCI address when SetupDi supplied one, by name otherwise.
///
/// Unlike coverage, a fill is a write, so the join must be unambiguous:
///
/// - When `bdf` matches a `pci:` sample at that address, that sample is chosen.
/// - NVAPI ids carry neither a PCI address nor a LUID, so when `bdf` finds no
///   `pci:` sample, a unique-name match among `nvapi:` samples is still safe
///   for a single-card system.
/// - A name resolves a sample only while exactly one sample carries it. With
///   two same-name candidates — two identical cards — the reading could land
///   on the sibling's sample, and a misattributed reading is worse than a
///   missing one (ADR 0016 refuses ambiguous joins rather than guessing).
fn covering_sample_index(
  name: &str,
  bdf: Option<(i32, i32, i32)>,
  sampled: &[(&str, &str, Option<f32>)],
) -> Option<usize> {
  if let Some((bus, device, function)) = bdf {
    let pci_id = adl_gpu_id(bus, device, function);
    if let Some(index) = sampled.iter().position(|(id, _, _)| *id == pci_id) {
      return Some(index);
    }

    return unique_sample_index(sampled, |(id, sampled_name, _)| {
      id.starts_with("nvapi:") && *sampled_name == name
    });
  }

  unique_sample_index(sampled, |(_, sampled_name, _)| *sampled_name == name)
}

/// PCI vendor id NVIDIA adapters report through DXGI.
const NVIDIA_VENDOR_ID: u32 = 0x10DE;

/// Whether a vendor API already produced a sample for this DXGI adapter.
///
/// Sampling the same card twice is worse than sampling it through the weaker
/// source: the two ids live in the same namespace, so the switcher would offer
/// one physical GPU as two adapters, and the duplicated name would make the
/// inventory join ambiguous enough to drop the VRAM total.
///
/// ADL ids carry the adapter's PCI address, so an AMD adapter with one is
/// decided by that comparison alone — an APU that ADL enumerates but cannot
/// read still falls through to PDH, and a same-name sibling the vendor API did
/// read must not claim coverage for it. NVAPI ids carry neither address nor
/// LUID, so any NVAPI sample claims every NVIDIA adapter. The reported name is
/// consulted only when SetupDi cannot supply a PCI address, because it is then
/// the only join key the two sources share.
fn is_covered_by_vendor_api(
  vendor_id: u32,
  name: &str,
  bdf: Option<(i32, i32, i32)>,
  sampled: &[(&str, &str)],
) -> bool {
  if vendor_id == NVIDIA_VENDOR_ID
    && sampled.iter().any(|(id, _)| id.starts_with("nvapi:"))
  {
    return true;
  }

  if let Some((bus, device, function)) = bdf {
    let pci_id = adl_gpu_id(bus, device, function);
    return sampled.iter().any(|(id, _)| *id == pci_id);
  }

  sampled
    .iter()
    .any(|(_, sampled_name)| *sampled_name == name)
}

/// Build the live id for an adapter sampled through ADL.
///
/// ADL ids carry the adapter's PCI address (ADR 0016), which is also how a
/// PDH candidate recognises an adapter ADL already reported.
fn adl_gpu_id(bus: i32, device: i32, function: i32) -> String {
  format!("pci:{bus}:{device}:{function}")
}

/// Build the live id for an adapter sampled through PDH.
///
/// The DXGI LUID identifies the physical adapter independently of its display
/// name, which is not unique when Windows exposes two same-model adapters.
fn pdh_gpu_id(device_instance_id: Option<&str>, luid_high: i32, luid_low: u32) -> String {
  device_instance_id
    .map(|id| format!("pdh:instance:{id}"))
    .unwrap_or_else(|| format!("pdh:{luid_high}:{luid_low}"))
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::models::GpuClockLimitReason;

  const AMD_VENDOR_ID: u32 = 0x1002;

  static RELEASE_SLOW_READ: std::sync::Mutex<Option<std::sync::mpsc::Receiver<()>>> =
    std::sync::Mutex::new(None);

  /// Stands in for a slow NVAPI read: it returns once a task on the
  /// caller's runtime signals, or after 5 s if that task never runs.
  fn slow_vendor_read() -> Vec<GpuSample> {
    let release = RELEASE_SLOW_READ.lock().unwrap().take().unwrap();
    let released = release
      .recv_timeout(std::time::Duration::from_secs(5))
      .is_ok();
    vec![GpuSample {
      gpu_id: "nvapi:1".into(),
      name: "NVIDIA GeForce RTX 5080".into(),
      usage: released.then_some(10.0),
      temperature: None,
      dedicated_memory_kb: None,
      cooler_level: None,
      clocks: GpuClocks::default(),
      clock_limits: GpuClockLimits::default(),
      power: GpuPower::default(),
      source: "NVAPI".into(),
    }]
  }

  #[test]
  fn nvml_readings_go_to_the_gpu_at_the_same_pci_address() {
    let gpu = |gpu_id: &str, pci_address: Option<&str>| {
      let sample = GpuSample {
        gpu_id: gpu_id.into(),
        name: "NVIDIA GeForce RTX 4090".into(),
        usage: None,
        temperature: None,
        dedicated_memory_kb: None,
        cooler_level: None,
        clocks: GpuClocks::default(),
        clock_limits: GpuClockLimits::Unknown,
        power: GpuPower::Unknown,
        source: "NVAPI".into(),
      };
      (sample, pci_address.map(str::to_string))
    };
    let power_limit = NvmlReadings {
      clock_limits: GpuClockLimits::Reported(vec![GpuClockLimitReason::PowerLimit]),
      power: GpuPower::Watts(360.0),
      cooler_level: Some(55),
    };
    let idle = NvmlReadings {
      clock_limits: GpuClockLimits::Reported(vec![GpuClockLimitReason::Idle]),
      power: GpuPower::Watts(45.0),
      cooler_level: Some(0),
    };

    let samples = join_nvml_readings(
      vec![
        gpu("nvapi:1", Some("0000:01:00.0")),
        gpu("nvapi:2", Some("0000:41:00.0")),
        gpu("nvapi:3", Some("0000:61:00.0")),
        gpu("nvapi:4", None),
      ],
      HashMap::from([
        ("0000:41:00.0".to_string(), idle.clone()),
        ("0000:01:00.0".to_string(), power_limit.clone()),
      ]),
    );

    let readings: Vec<_> = samples
      .into_iter()
      .map(|sample| {
        let readings = NvmlReadings {
          clock_limits: sample.clock_limits,
          power: sample.power,
          cooler_level: sample.cooler_level,
        };
        (sample.gpu_id, readings)
      })
      .collect();
    assert_eq!(
      readings,
      [
        ("nvapi:1".to_string(), power_limit),
        ("nvapi:2".to_string(), idle),
        ("nvapi:3".to_string(), NvmlReadings::default()),
        ("nvapi:4".to_string(), NvmlReadings::default()),
      ]
    );
  }

  #[tokio::test(flavor = "current_thread")]
  async fn vendor_read_lets_other_tasks_run_while_it_blocks() {
    let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
    RELEASE_SLOW_READ.lock().unwrap().replace(release_rx);

    let (samples, ()) = tokio::join!(sample_off_runtime(slow_vendor_read), async {
      // A read that already gave up has dropped its receiver.
      let _ = release_tx.send(());
    });

    let samples = samples.expect("the runtime is running");
    assert_eq!(
      samples[0].usage,
      Some(10.0),
      "the runtime stayed blocked until the read gave up"
    );
  }

  #[tokio::test(flavor = "current_thread")]
  #[should_panic(expected = "vendor read panicked")]
  async fn vendor_read_panic_reaches_the_caller() {
    fn panicking_read() -> Vec<GpuSample> {
      panic!("vendor read panicked");
    }
    sample_off_runtime(panicking_read).await;
  }

  #[test]
  fn resolve_gpu_name_returns_dxgi_name_on_bdf_hit() {
    let mut map = std::collections::HashMap::new();
    map.insert((3, 0, 0), "AMD Radeon RX 7900 XTX".to_string());
    let result = resolve_gpu_name_from_bdf_map(&map, "Radeon RX 7900 XTX", 3, 0, 0);
    assert_eq!(result, "AMD Radeon RX 7900 XTX");
  }

  #[test]
  fn resolve_gpu_name_falls_back_on_miss() {
    let map = std::collections::HashMap::new();
    let result = resolve_gpu_name_from_bdf_map(&map, "Radeon RX 7900 XTX", 3, 0, 0);
    assert_eq!(result, "Radeon RX 7900 XTX");
  }

  #[test]
  fn resolve_gpu_name_distinguishes_by_bdf() {
    let mut map = std::collections::HashMap::new();
    map.insert((3, 0, 0), "GPU on bus 3".to_string());
    map.insert((6, 0, 0), "GPU on bus 6".to_string());

    assert_eq!(
      resolve_gpu_name_from_bdf_map(&map, "fallback", 3, 0, 0),
      "GPU on bus 3"
    );
    assert_eq!(
      resolve_gpu_name_from_bdf_map(&map, "fallback", 6, 0, 0),
      "GPU on bus 6"
    );
    assert_eq!(
      resolve_gpu_name_from_bdf_map(&map, "fallback", 9, 0, 0),
      "fallback"
    );
  }

  #[test]
  fn nvidia_adapter_is_covered_once_nvapi_reported_anything() {
    let sampled = [("nvapi:4294967295", "NVIDIA GeForce RTX 5080")];
    assert!(is_covered_by_vendor_api(
      NVIDIA_VENDOR_ID,
      "NVIDIA GeForce RTX 5080",
      Some((1, 0, 0)),
      &sampled
    ));
  }

  #[test]
  fn nvidia_adapter_falls_through_to_pdh_when_nvapi_reported_nothing() {
    assert!(!is_covered_by_vendor_api(
      NVIDIA_VENDOR_ID,
      "NVIDIA GeForce RTX 5080",
      Some((1, 0, 0)),
      &[]
    ));
  }

  #[test]
  fn amd_adapter_is_covered_by_the_adl_sample_at_its_pci_address() {
    let sampled = [("pci:3:0:0", "AMD Radeon RX 7900 XTX")];
    assert!(is_covered_by_vendor_api(
      AMD_VENDOR_ID,
      "AMD Radeon RX 7900 XTX",
      Some((3, 0, 0)),
      &sampled
    ));
  }

  #[test]
  fn amd_adapter_adl_could_not_read_still_falls_through_to_pdh() {
    // ADL reported the discrete card only; the APU's integrated Radeon is the
    // adapter that used to vanish from the switcher entirely.
    let sampled = [
      ("nvapi:1", "NVIDIA GeForce RTX 5080"),
      ("pci:3:0:0", "AMD Radeon RX 7900 XTX"),
    ];
    assert!(!is_covered_by_vendor_api(
      AMD_VENDOR_ID,
      "AMD Radeon(TM) Graphics",
      Some((101, 0, 0)),
      &sampled
    ));
  }

  #[test]
  fn same_name_sibling_does_not_cover_an_adapter_with_a_different_pci_address() {
    // Two identical cards; ADL read only the one on bus 3. The one on bus 6
    // must stay uncovered, or the name match would hide it from PDH — the
    // exact disappearance this module exists to prevent.
    let sampled = [("pci:3:0:0", "AMD Radeon RX 7900 XTX")];
    assert!(!is_covered_by_vendor_api(
      AMD_VENDOR_ID,
      "AMD Radeon RX 7900 XTX",
      Some((6, 0, 0)),
      &sampled
    ));
  }

  #[test]
  fn adapter_without_a_pci_address_is_covered_by_a_matching_name() {
    let sampled = [("pci:3:0:0", "AMD Radeon RX 7900 XTX")];
    assert!(is_covered_by_vendor_api(
      AMD_VENDOR_ID,
      "AMD Radeon RX 7900 XTX",
      None,
      &sampled
    ));
  }

  #[test]
  fn pdh_gpu_id_prefers_reboot_stable_device_identity() {
    assert_eq!(
      pdh_gpu_id(Some(r"PCI\VEN_8086&DEV_1234&1"), 1, 2),
      r"pdh:instance:PCI\VEN_8086&DEV_1234&1"
    );
  }

  #[test]
  fn pdh_gpu_id_falls_back_to_luid_when_device_identity_is_unavailable() {
    assert_eq!(pdh_gpu_id(None, 1, 2), "pdh:1:2");
    assert_ne!(pdh_gpu_id(None, 1, 2), pdh_gpu_id(None, 3, 4));
  }

  #[test]
  fn adl_gpu_id_is_the_pci_address() {
    assert_eq!(adl_gpu_id(3, 0, 0), "pci:3:0:0");
  }

  fn adl_metric(
    name: &str,
    bus: i32,
    device: i32,
    function: i32,
    value: f32,
  ) -> AdlAdapterMetric {
    AdlAdapterMetric {
      adapter_name: name.to_string(),
      bus,
      device,
      function,
      value,
    }
  }

  fn adl_activity(
    name: &str,
    bus: i32,
    usage: Option<f32>,
    clocks: GpuClocks,
  ) -> AdlAdapterActivity {
    AdlAdapterActivity {
      adapter_name: name.to_string(),
      bus,
      device: 0,
      function: 0,
      usage,
      clocks,
    }
  }

  #[test]
  fn adl_join_gives_each_adapter_the_clocks_at_its_address() {
    // Two identical cards and an APU that refuses the usage query.
    let clocks = |core, memory| GpuClocks::from_driver_mhz(Some(core), Some(memory));
    let activities = [
      adl_activity("AMD Radeon(TM) Graphics", 101, None, clocks(600, 2400)),
      adl_activity("AMD Radeon RX 7900 XTX", 3, Some(42.0), clocks(2482, 1249)),
      adl_activity("AMD Radeon RX 7900 XTX", 6, Some(1.0), clocks(25, 96)),
    ];
    let temps = [
      adl_metric("AMD Radeon RX 7900 XTX", 6, 0, 0, 38.0),
      adl_metric("AMD Radeon(TM) Graphics", 101, 0, 0, 55.0),
    ];

    let joined: Vec<_> = join_adl_metrics_by_bdf(&activities, &temps)
      .into_iter()
      .map(|m| (m.bus, m.clocks))
      .collect();

    assert_eq!(
      joined,
      [
        (3, clocks(2482, 1249)),
        (6, clocks(25, 96)),
        (101, clocks(600, 2400)),
      ]
    );
  }

  #[test]
  fn adl_join_leaves_an_adapter_with_only_clocks_to_pdh() {
    let clocks = GpuClocks::from_driver_mhz(Some(600), None);
    let activities = [adl_activity("AMD Radeon(TM) Graphics", 101, None, clocks)];

    assert!(join_adl_metrics_by_bdf(&activities, &[]).is_empty());
  }

  #[test]
  fn adl_join_keeps_a_temperature_only_adapter() {
    // The APU answered the temperature query and refused the usage query.
    // Its temperature used to be dropped with the whole adapter (#1991).
    let activities = [adl_activity(
      "AMD Radeon RX 7900 XTX",
      3,
      Some(42.0),
      GpuClocks::default(),
    )];
    let temps = [adl_metric("AMD Radeon(TM) Graphics", 101, 0, 0, 55.0)];

    let joined = join_adl_metrics_by_bdf(&activities, &temps);

    assert_eq!(joined.len(), 2);
    let apu = &joined[1];
    assert_eq!(apu.adapter_name, "AMD Radeon(TM) Graphics");
    assert_eq!((apu.bus, apu.device, apu.function), (101, 0, 0));
    assert_eq!(apu.usage, None);
    assert_eq!(apu.temperature, Some(55.0));
  }

  #[test]
  fn adl_join_keeps_a_usage_only_adapter_unchanged() {
    let activities = [adl_activity(
      "AMD Radeon RX 7900 XTX",
      3,
      Some(42.0),
      GpuClocks::default(),
    )];

    let joined = join_adl_metrics_by_bdf(&activities, &[]);

    assert_eq!(joined.len(), 1);
    assert_eq!(joined[0].adapter_name, "AMD Radeon RX 7900 XTX");
    assert_eq!(joined[0].usage, Some(42.0));
    assert_eq!(joined[0].temperature, None);
  }

  #[test]
  fn adl_join_pairs_usage_and_temperature_at_the_same_address() {
    let activities = [adl_activity(
      "AMD Radeon RX 7900 XTX",
      3,
      Some(42.0),
      GpuClocks::default(),
    )];
    let temps = [adl_metric("AMD Radeon RX 7900 XTX", 3, 0, 0, 68.0)];

    let joined = join_adl_metrics_by_bdf(&activities, &temps);

    assert_eq!(joined.len(), 1);
    assert_eq!(joined[0].usage, Some(42.0));
    assert_eq!(joined[0].temperature, Some(68.0));
  }

  #[test]
  fn covered_sample_missing_usage_is_the_pdh_fill_target() {
    // The temperature-only ADL sample: still vendor covered, so no `pdh:`
    // sample may be added for it — its missing usage is filled in place.
    let sampled = [
      ("pci:3:0:0", "AMD Radeon RX 7900 XTX", Some(42.0)),
      ("pci:101:0:0", "AMD Radeon(TM) Graphics", None),
    ];
    assert_eq!(
      pdh_assignment_for_adapter(
        AMD_VENDOR_ID,
        "AMD Radeon(TM) Graphics",
        Some((101, 0, 0)),
        &sampled
      ),
      Some(PdhAssignment::FillUsage(1))
    );
  }

  #[test]
  fn covered_sample_with_usage_needs_nothing_from_pdh() {
    let sampled = [
      ("pci:3:0:0", "AMD Radeon RX 7900 XTX", Some(42.0)),
      ("pci:101:0:0", "AMD Radeon(TM) Graphics", None),
    ];
    assert_eq!(
      pdh_assignment_for_adapter(
        AMD_VENDOR_ID,
        "AMD Radeon RX 7900 XTX",
        Some((3, 0, 0)),
        &sampled
      ),
      None
    );
  }

  #[test]
  fn uncovered_adapter_still_gets_a_new_pdh_sample() {
    let sampled = [("pci:3:0:0", "AMD Radeon RX 7900 XTX", None)];
    assert_eq!(
      pdh_assignment_for_adapter(
        AMD_VENDOR_ID,
        "AMD Radeon(TM) Graphics",
        Some((101, 0, 0)),
        &sampled
      ),
      Some(PdhAssignment::AddAdapter)
    );
  }

  #[test]
  fn nvapi_coverage_never_selects_a_fill_target() {
    // NVAPI ids carry neither PCI address nor LUID, so a missing usage could
    // not be attributed to this adapter rather than a sibling.
    let sampled = [("nvapi:1", "NVIDIA GeForce RTX 5080", Some(10.0))];
    assert_eq!(
      pdh_assignment_for_adapter(
        NVIDIA_VENDOR_ID,
        "NVIDIA GeForce RTX 5080",
        Some((1, 0, 0)),
        &sampled
      ),
      None
    );
  }

  #[test]
  fn nvapi_sample_missing_usage_with_unique_name_is_pdh_fill_target() {
    let sampled = [("nvapi:1", "NVIDIA GeForce RTX 5080", None)];
    assert_eq!(
      pdh_assignment_for_adapter(
        NVIDIA_VENDOR_ID,
        "NVIDIA GeForce RTX 5080",
        Some((1, 0, 0)),
        &sampled
      ),
      Some(PdhAssignment::FillUsage(0))
    );
  }

  #[test]
  fn ambiguous_nvapi_name_match_declines_the_fill() {
    let sampled = [
      ("nvapi:1", "NVIDIA GeForce RTX 5080", None),
      ("nvapi:2", "NVIDIA GeForce RTX 5080", None),
    ];
    assert_eq!(
      pdh_assignment_for_adapter(
        NVIDIA_VENDOR_ID,
        "NVIDIA GeForce RTX 5080",
        Some((1, 0, 0)),
        &sampled
      ),
      None
    );
  }

  #[test]
  fn unique_name_only_match_still_selects_the_fill_target() {
    let sampled = [("pci:3:0:0", "AMD Radeon RX 7900 XTX", None)];
    assert_eq!(
      pdh_assignment_for_adapter(AMD_VENDOR_ID, "AMD Radeon RX 7900 XTX", None, &sampled),
      Some(PdhAssignment::FillUsage(0))
    );
  }

  #[test]
  fn ambiguous_name_only_match_declines_the_fill() {
    // Two identical cards and no SetupDi PCI address: the name cannot say
    // which sample the reading belongs to. The adapter stays covered — no
    // `pdh:` sample is added — but nothing is filled either, because a
    // misattributed reading is worse than a missing one.
    let sampled = [
      ("pci:3:0:0", "AMD Radeon RX 7900 XTX", None),
      ("pci:6:0:0", "AMD Radeon RX 7900 XTX", None),
    ];
    assert_eq!(
      pdh_assignment_for_adapter(AMD_VENDOR_ID, "AMD Radeon RX 7900 XTX", None, &sampled),
      None
    );
  }

  fn temperature_only_adl_sample() -> GpuSample {
    GpuSample {
      gpu_id: "pci:101:0:0".to_string(),
      name: "AMD Radeon(TM) Graphics".to_string(),
      usage: None,
      temperature: Some(55.0),
      dedicated_memory_kb: None,
      cooler_level: None,
      clocks: GpuClocks::default(),
      clock_limits: GpuClockLimits::default(),
      power: GpuPower::default(),
      source: "ADL".to_string(),
    }
  }

  #[test]
  fn pdh_fill_updates_usage_and_its_provenance() {
    let mut sample = temperature_only_adl_sample();

    fill_usage_from_pdh(&mut sample, Some(12.0));

    assert_eq!(sample.usage, Some(12.0));
    assert_eq!(sample.source, "PDH");
    // Identity and the vendor's own reading stay untouched.
    assert_eq!(sample.gpu_id, "pci:101:0:0");
    assert_eq!(sample.temperature, Some(55.0));
  }

  #[test]
  fn failed_pdh_read_leaves_the_vendor_sample_untouched() {
    let mut sample = temperature_only_adl_sample();

    fill_usage_from_pdh(&mut sample, None);

    assert_eq!(sample, temperature_only_adl_sample());
  }
}
