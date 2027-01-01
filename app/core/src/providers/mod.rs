// Platform-neutral ACPI thermal-zone rules of the Windows thermal-zone
// provider, compiled on every host so their tests run everywhere.
pub mod acpi_thermal_zone;
#[cfg(feature = "full")]
mod cpu_clock;
#[cfg(feature = "full")]
pub mod environmental;
#[cfg(feature = "full")]
pub mod external_sensor_device;
// Platform-neutral rules of the Linux NZXT Kraken X42–X72 provider, compiled
// in every test build so they are checked on each host.
#[cfg(all(feature = "full", any(target_os = "linux", test)))]
pub(crate) mod nzxt_kraken2;
// Platform-neutral rules of the Windows NZXT Kraken 2023 Elite provider,
// compiled in every test build so they are checked on each host.
#[cfg(all(feature = "full", any(target_os = "windows", test)))]
pub(crate) mod nzxt_kraken_elite;
// The meaning of NVML clock event reasons, shared by the Windows and Linux
// providers and compiled in every test build.
#[cfg(all(
  feature = "full",
  any(target_os = "windows", target_os = "linux", test)
))]
pub(crate) mod nvml_clock_limits;
// How NVML's fan queries become one speed, shared in the same way.
#[cfg(all(
  feature = "full",
  any(target_os = "windows", target_os = "linux", test)
))]
pub(crate) mod nvml_fan;
// The unit and plausible range of NVML power, shared in the same way.
#[cfg(all(
  feature = "full",
  any(target_os = "windows", target_os = "linux", test)
))]
pub(crate) mod nvml_power;
#[cfg(feature = "full")]
pub mod smartctl;
#[cfg(feature = "full")]
pub mod switchbot_meter;
#[cfg(feature = "full")]
pub mod sysinfo_provider;

#[cfg(target_os = "windows")]
pub mod windows;

#[cfg(target_os = "windows")]
pub use windows::*;

#[cfg(all(feature = "full", target_os = "linux"))]
pub mod linux;

#[cfg(all(feature = "full", target_os = "linux"))]
pub use linux::*;

#[cfg(all(feature = "full", target_os = "macos"))]
pub mod macos;

#[cfg(all(feature = "full", target_os = "macos"))]
pub use macos::*;
