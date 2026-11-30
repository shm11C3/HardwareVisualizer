pub mod environmental;
pub mod external_sensor_device;
// Platform-neutral rules of the Linux NZXT Kraken X42–X72 provider, compiled
// in every test build so they are checked on each host.
#[cfg(any(target_os = "linux", test))]
pub(crate) mod nzxt_kraken2;
pub mod smartctl;
pub mod switchbot_meter;
pub mod sysinfo_provider;

#[cfg(target_os = "windows")]
pub mod windows;

#[cfg(target_os = "windows")]
pub use windows::*;

#[cfg(target_os = "linux")]
pub mod linux;

#[cfg(target_os = "linux")]
pub use linux::*;

#[cfg(target_os = "macos")]
pub mod macos;

#[cfg(target_os = "macos")]
pub use macos::*;
