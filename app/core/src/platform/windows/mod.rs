#[cfg(feature = "full")]
use crate::enums::error::PlatformError;
#[cfg(feature = "full")]
use crate::models::hardware::{
  GpuMemoryUsage, GraphicInfo, GraphicsDriver, MemoryInfo, MotherboardInfo, NetworkInfo,
  SuperIoChipIdDiagnostics,
};
#[cfg(feature = "full")]
use crate::platform::traits::{
  ElevatedProcessRun, ElevationAvailability, GpuPlatform, GpuUsageRaw, MemoryPlatform,
  MotherboardPlatform, NetworkPlatform, Platform, ProcessElevationPlatform,
  ProcessExitWait, ProcessIdentity, SensorPlatform, SuperIoPlatform,
};
#[cfg(feature = "full")]
use async_trait::async_trait;

#[cfg(feature = "full")]
pub mod gpu;
#[cfg(feature = "full")]
pub mod memory;
#[cfg(feature = "full")]
pub mod motherboard;
#[cfg(feature = "full")]
mod motherboard_sensor_blocker;
#[cfg(feature = "full")]
pub mod network;
#[cfg(feature = "full")]
pub mod process_elevation;
#[cfg(feature = "full")]
pub(crate) mod process_executable;
pub(crate) mod protected_path;
pub mod sensors;

#[cfg(feature = "full")]
pub struct WindowsPlatform;

#[cfg(feature = "full")]
impl WindowsPlatform {
  pub fn new() -> Result<Self, PlatformError> {
    Ok(Self)
  }
}

#[cfg(feature = "full")]
#[async_trait]
impl MemoryPlatform for WindowsPlatform {
  async fn get_memory_info(&self) -> Result<MemoryInfo, PlatformError> {
    memory::get_memory_info().await
  }

  async fn get_memory_info_detail(&self) -> Result<MemoryInfo, PlatformError> {
    memory::get_memory_info_detail().await
  }
}

#[cfg(feature = "full")]
#[async_trait]
impl GpuPlatform for WindowsPlatform {
  async fn get_gpu_usage(&self) -> Result<GpuUsageRaw, PlatformError> {
    gpu::get_gpu_usage().await
  }

  async fn get_gpu_temperature(
    &self,
  ) -> Result<Vec<crate::models::hardware::NameValue>, PlatformError> {
    gpu::get_gpu_temperature().await
  }

  async fn get_gpu_info(&self) -> Result<Vec<GraphicInfo>, PlatformError> {
    gpu::get_gpu_info().await
  }

  async fn graphics_drivers(&self) -> Vec<GraphicsDriver> {
    gpu::graphics_drivers().await
  }

  async fn get_gpu_memory_usage(&self) -> Result<Option<GpuMemoryUsage>, PlatformError> {
    Ok(None)
  }

  async fn sample_gpus(&self) -> Vec<crate::models::GpuSample> {
    gpu::sample_gpus().await
  }

  fn sample_power_draw(&self) -> crate::models::PowerDraw {
    sensors::sample_power_draw()
  }

  fn cpu_power_support(&self) -> crate::models::SensorSupport {
    sensors::cpu_power_support()
  }

  fn optional_sensor_provider_outcomes(
    &self,
  ) -> crate::models::OptionalSensorProviderOutcomes {
    sensors::optional_sensor_provider_outcomes()
  }
}

#[cfg(feature = "full")]
impl NetworkPlatform for WindowsPlatform {
  fn get_network_info(&self) -> Result<Vec<NetworkInfo>, PlatformError> {
    network::get_network_info()
  }
}

#[cfg(feature = "full")]
#[async_trait]
impl MotherboardPlatform for WindowsPlatform {
  async fn get_motherboard_info(&self) -> Result<MotherboardInfo, PlatformError> {
    motherboard::get_motherboard_info().await
  }
}

#[cfg(feature = "full")]
#[async_trait]
impl SuperIoPlatform for WindowsPlatform {
  async fn get_super_io_chip_id_diagnostics(&self) -> SuperIoChipIdDiagnostics {
    crate::sensor_service::windows::diagnostics().await
  }
}

#[cfg(feature = "full")]
#[async_trait]
impl SensorPlatform for WindowsPlatform {
  fn sample_cpu_fastest_core_clock_mhz(&self) -> Option<u32> {
    crate::providers::pdh_provider::sample_fastest_core_clock_mhz()
  }

  async fn sensor_service_status(&self) -> bool {
    crate::sensor_service::windows::status().await
  }

  async fn cpu_core_temperatures(
    &self,
  ) -> Result<Vec<crate::models::CpuCoreTemperature>, PlatformError> {
    crate::sensor_service::windows::cpu_core_temperatures().await
  }

  async fn cpu_ccd_temperatures(
    &self,
  ) -> Result<Vec<crate::models::CpuCcdTemperature>, PlatformError> {
    crate::sensor_service::windows::cpu_ccd_temperatures().await
  }

  fn sample_temperatures(&self) -> crate::models::TemperatureSample {
    sensors::sample_temperatures()
  }

  fn sample_motherboard_sensors(&self) -> crate::models::MotherboardSensorCollection {
    sensors::sample_motherboard_sensors()
  }

  fn motherboard_sensor_blocker(
    &self,
  ) -> Option<crate::models::MotherboardSensorBlocker> {
    motherboard_sensor_blocker::find()
  }

  fn external_sensor_device_providers(
    &self,
  ) -> Vec<Box<dyn crate::providers::external_sensor_device::ExternalSensorDeviceProvider>>
  {
    use crate::providers::nzxt_kraken_elite_hid::NzxtKrakenEliteHidProvider;
    vec![Box::new(NzxtKrakenEliteHidProvider::new())]
  }
}

#[cfg(feature = "full")]
impl ProcessElevationPlatform for WindowsPlatform {
  fn is_process_elevated(&self) -> Result<bool, PlatformError> {
    process_elevation::is_process_elevated()
  }

  fn relaunch_current_process_elevated(
    &self,
    args: &[String],
  ) -> Result<(), PlatformError> {
    process_elevation::relaunch_current_process_elevated(args)
  }

  fn elevation_availability(&self) -> ElevationAvailability {
    process_elevation::elevation_availability()
  }

  fn current_process_identity(&self) -> Result<ProcessIdentity, PlatformError> {
    process_elevation::current_process_identity()
  }

  fn wait_for_process_exit(
    &self,
    identity: &ProcessIdentity,
  ) -> Result<ProcessExitWait, PlatformError> {
    process_elevation::wait_for_process_exit(identity)
  }

  fn run_current_executable_elevated(
    &self,
    args: &[String],
  ) -> Result<ElevatedProcessRun, PlatformError> {
    process_elevation::run_current_executable_elevated(args)
  }
}

#[cfg(feature = "full")]
impl Platform for WindowsPlatform {
  fn os_build(&self) -> Option<String> {
    crate::providers::windows::os_build::os_build()
  }
}
