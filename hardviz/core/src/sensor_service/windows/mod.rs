mod capture;
#[cfg_attr(not(feature = "full"), allow(dead_code))]
mod client;
mod core_temperatures;
mod host;
mod providers;
pub(crate) mod security;
mod server;

#[cfg(feature = "full")]
pub(crate) use client::collect;
pub use client::{
  FrameCapture, SampleError, ThreadCapture, cpu_ccd_temperatures, cpu_core_temperatures,
  diagnostics, motherboard, motherboard_result, power, status, temperature,
  temperature_result,
};
pub use host::run;

const MAX_CLIENTS: usize = 16;

// The build-time names let a test build run beside the installed service.
pub const SERVICE_NAME: &str = match option_env!("HARDVIZ_TEST_SERVICE_NAME") {
  Some(name) => name,
  None => "HardwareVisualizerSensors",
};
pub const PIPE_NAME: &str = match option_env!("HARDVIZ_TEST_PIPE_NAME") {
  Some(name) => name,
  None => r"\\.\pipe\HardwareVisualizer.Sensors.v2",
};

fn uptime_ms() -> u64 {
  // A machine-wide clock shared by both processes, including suspend time.
  unsafe { windows::Win32::System::SystemInformation::GetTickCount64() }
}

/// Read-only validation invoked from the MSI embedded executable before installing the service.
pub fn validate_install_directory(path: &std::path::Path) -> Result<(), String> {
  security::validate_install_directory(path)
}
