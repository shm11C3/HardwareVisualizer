use crate::enums::error::PlatformError;
use crate::models;
use crate::providers::external_sensor_device::ExternalSensorDeviceProvider;
use async_trait::async_trait;

/// Return type for [`GpuPlatform::get_gpu_usage`]: `(percentage, source_name)`.
pub type GpuUsageRaw = (f32, String);

/// Trait that defines platform-specific memory operations
#[async_trait]
pub trait MemoryPlatform: Send + Sync {
  /// Get basic memory information
  async fn get_memory_info(&self) -> Result<models::hardware::MemoryInfo, PlatformError>;

  /// Get detailed memory information (supported platforms only)
  async fn get_memory_info_detail(
    &self,
  ) -> Result<models::hardware::MemoryInfo, PlatformError>;

  /// Read detailed inventory and any DIMM temperature available on this request.
  async fn get_memory_details(
    &self,
  ) -> Result<models::hardware::MemoryDetails, PlatformError> {
    Ok(models::hardware::MemoryDetails {
      memory: self.get_memory_info_detail().await?,
      dimm_temperature: models::hardware::DimmTemperature::Unsupported,
    })
  }
}

/// Trait that defines platform-specific GPU operations
#[async_trait]
pub trait GpuPlatform: Send + Sync {
  /// Get GPU usage together with the data-source name
  async fn get_gpu_usage(&self) -> Result<GpuUsageRaw, PlatformError>;

  /// Get GPU temperatures, always in raw degrees Celsius.
  ///
  /// Presentation conversion (Celsius/Fahrenheit) is the App's
  /// responsibility — Core never reads the user's preferred unit so the
  /// trait stays decoupled from UI preferences.
  async fn get_gpu_temperature(
    &self,
  ) -> Result<Vec<models::hardware::NameValue>, PlatformError>;

  /// Get GPU information
  async fn get_gpu_info(
    &self,
  ) -> Result<Vec<models::hardware::GraphicInfo>, PlatformError>;

  /// Read the driver of every graphics card. A driver can be updated while the
  /// application runs, so this is read each time. Platforms that do not read it report
  /// none.
  async fn graphics_drivers(&self) -> Vec<models::hardware::GraphicsDriver> {
    Vec::new()
  }

  /// Get realtime GPU memory usage (best-effort)
  async fn get_gpu_memory_usage(
    &self,
  ) -> Result<Option<models::hardware::GpuMemoryUsage>, PlatformError>;

  /// Collect per-GPU realtime metrics for the monitoring pipeline.
  async fn sample_gpus(&self) -> Vec<models::GpuSample>;

  /// Read the latest platform-wide live power sample. May block, so make the
  /// call off the async runtime, as the collector does.
  fn sample_power_draw(&self) -> models::PowerDraw {
    models::PowerDraw::default()
  }

  /// Report whether this hardware has a supported CPU package-power path.
  fn cpu_power_support(&self) -> models::SensorSupport {
    models::SensorSupport::Unsupported
  }

  /// Report the latest attempt outcome of each optional native sensor
  /// provider. Platforms without such providers report none.
  fn optional_sensor_provider_outcomes(&self) -> models::OptionalSensorProviderOutcomes {
    models::OptionalSensorProviderOutcomes::default()
  }
}

/// Trait that defines platform-specific network operations
pub trait NetworkPlatform: Send + Sync {
  /// Get network information
  #[allow(dead_code)]
  fn get_network_info(
    &self,
  ) -> Result<Vec<crate::models::hardware::NetworkInfo>, PlatformError>;
}

/// Trait that defines platform-specific motherboard operations
#[async_trait]
pub trait MotherboardPlatform: Send + Sync {
  /// Get motherboard and BIOS information
  async fn get_motherboard_info(
    &self,
  ) -> Result<models::hardware::MotherboardInfo, PlatformError>;
}

/// Trait that defines platform-specific Super I/O chip-id diagnostics.
#[async_trait]
pub trait SuperIoPlatform: Send + Sync {
  /// Read raw Super I/O chip-id diagnostics.
  ///
  /// This is a read-only probe. Platforms without a Super I/O
  /// LpcIO path return a result with `platform_supported = false` rather
  /// than erroring, so the caller can branch on support uniformly.
  async fn get_super_io_chip_id_diagnostics(
    &self,
  ) -> models::hardware::SuperIoChipIdDiagnostics;
}

/// Trait that defines live CPU / motherboard sensor sampling operations.
#[async_trait]
pub trait SensorPlatform: Send + Sync {
  async fn sensor_service_status(&self) -> bool {
    false
  }

  /// The other program that denies this one the lock the motherboard sensors
  /// need. It may search every open handle of the PC, so call it off the async
  /// runtime and only while the readings are missing.
  fn motherboard_sensor_blocker(&self) -> Option<models::MotherboardSensorBlocker> {
    None
  }

  /// Request current physical-core readings in raw degrees Celsius. Unsupported
  /// platforms may return an empty set. Transport failures are errors.
  async fn cpu_core_temperatures(
    &self,
  ) -> Result<Vec<models::CpuCoreTemperature>, PlatformError> {
    Ok(Vec::new())
  }

  /// Request current CPU chiplet (CCD) readings in raw degrees Celsius.
  async fn cpu_ccd_temperatures(
    &self,
  ) -> Result<Vec<models::CpuCcdTemperature>, PlatformError> {
    Ok(Vec::new())
  }

  /// Sample the live clock of the fastest CPU core in MHz. `None` when this
  /// platform has no trustworthy live source or it did not answer. The
  /// collector is the only caller, because some sources average over the time
  /// since the previous call. May block, so make the call off the async
  /// runtime, as the collector does.
  fn sample_cpu_fastest_core_clock_mhz(&self) -> Option<u32> {
    None
  }

  /// Sample CPU and named temperature sensors, always in raw degrees Celsius.
  /// May block, so make the call off the async runtime, as the collector does.
  fn sample_temperatures(&self) -> models::TemperatureSample;

  /// Sample live motherboard temperature and fan readings. May block, so make
  /// the call off the async runtime, as the collector does.
  fn sample_motherboard_sensors(&self) -> models::MotherboardSensorCollection;

  /// This platform's External Sensor Device providers, handed once to the
  /// on-demand [`crate::collector::ExternalSensorDeviceCollector`] that owns
  /// them. Platforms without one return none, which the collector reports
  /// as Unsupported.
  fn external_sensor_device_providers(
    &self,
  ) -> Vec<Box<dyn ExternalSensorDeviceProvider>> {
    Vec::new()
  }
}

/// Trait that defines process elevation operations.
pub trait ProcessElevationPlatform: Send + Sync {
  /// Returns whether the current process is running with elevated privileges.
  fn is_process_elevated(&self) -> Result<bool, PlatformError>;

  /// Launch the current executable elevated with `args` and return without
  /// waiting for it. The caller owns the arguments, including any handoff
  /// between itself and the new process.
  fn relaunch_current_process_elevated(
    &self,
    args: &[String],
  ) -> Result<(), PlatformError>;

  /// Whether the current executable may be launched elevated from where it
  /// is installed. The elevated launches refuse to run unless this is
  /// [`ElevationAvailability::Available`].
  fn elevation_availability(&self) -> ElevationAvailability;

  /// The identity of the current process, for another process to wait on.
  fn current_process_identity(&self) -> Result<ProcessIdentity, PlatformError>;

  /// Block until the process `identity` names has exited. The wait is not
  /// bounded: the id cannot be reused while the wait holds the process open,
  /// so a verified process that never exits is a bug to report, not a reason
  /// to stop waiting. An id that no process holds, or that a process with a
  /// different creation time holds, counts as already exited.
  fn wait_for_process_exit(
    &self,
    identity: &ProcessIdentity,
  ) -> Result<ProcessExitWait, PlatformError>;

  /// Launch the current executable elevated with `args` and wait for exit.
  /// External Component Setup (ADR 0024) runs its elevated child this way.
  fn run_current_executable_elevated(
    &self,
    args: &[String],
  ) -> Result<ElevatedProcessRun, PlatformError>;
}

/// A process id together with the creation time of the process that held it
/// when the identity was taken, so a reused id cannot pass for that process.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProcessIdentity {
  pub pid: u32,
  /// Platform-specific creation timestamp; on Windows the `FILETIME` of
  /// `GetProcessTimes` as one integer.
  pub creation_time: u64,
}

/// How [`ProcessElevationPlatform::wait_for_process_exit`] ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProcessExitWait {
  /// The process was running and has now exited.
  Exited,
  /// No process with that identity was running any more.
  AlreadyExited,
}

/// Whether the current executable can be launched elevated (#2216).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ElevationAvailability {
  /// The executable sits in a folder unelevated processes cannot modify.
  Available,
  /// The executable sits in a folder unelevated processes could modify, so a
  /// swapped executable could be launched elevated; elevation is refused.
  UnprotectedLocation,
  /// The platform has no elevated launch.
  Unsupported,
}

/// Result of launching the current executable elevated and waiting for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ElevatedProcessRun {
  /// The user declined the elevation prompt; nothing ran.
  Declined,
  /// The elevated process ran to completion.
  Exited { exit_code: Option<i32> },
  /// The elevated process did not exit within the platform's time limit and
  /// was terminated; the platform confirmed it is gone. Its result is
  /// unknown.
  TimedOut,
  /// The elevated process did not exit within the platform's time limit and
  /// could not be confirmed dead: termination was refused (a
  /// medium-integrity handle to an elevated child may lack the right) or
  /// the process had not ended when the platform stopped waiting. It may
  /// still be running, so the caller must not treat the run as finished.
  StillRunning,
}

/// Trait that integrates all platform functionality
pub trait Platform:
  MemoryPlatform
  + GpuPlatform
  + NetworkPlatform
  + MotherboardPlatform
  + SuperIoPlatform
  + SensorPlatform
  + ProcessElevationPlatform
{
  /// The installed build of the operating system, precise enough to notice an update.
  /// Platforms that do not read it report none.
  fn os_build(&self) -> Option<String> {
    None
  }
}
