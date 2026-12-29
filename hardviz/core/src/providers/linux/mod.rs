pub(crate) mod asus_ec_hwmon;
#[cfg(test)]
pub(crate) mod captured;
pub(crate) mod corsair_psu_hwmon;
pub(crate) mod cpufreq_sysfs;
pub(crate) mod dimm_temperature;
pub mod dmidecode;
pub mod drm_sys;
pub(crate) mod gigabyte_wmi_hwmon;
pub mod hwmon;
pub mod lspci;
pub(crate) mod nct6687_hwmon;
pub mod net_sys;
pub(crate) mod nvml_provider;
pub(crate) mod nzxt_kraken2_hwmon;
pub mod pci_sysfs;
pub mod procfs;
pub mod smart;
mod sysfs;
