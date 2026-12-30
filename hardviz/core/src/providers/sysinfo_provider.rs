use crate::enums;
use crate::models;
use crate::utils;
use crate::utils::formatter::SizeUnit;

use std::ffi::OsStr;
use std::path::Path;
use std::sync::MutexGuard;
use sysinfo::{DiskRefreshKind, Disks, System};

///
/// ## Get CPU information
///
pub fn get_cpu_info(
  mut system: MutexGuard<'_, System>,
) -> Result<models::hardware::CpuInfo, String> {
  // The periodic collector refreshes CPU usage only. Refresh frequency at the
  // command boundary so visible clock data stays current without adding this
  // platform-dependent cost to every sampling tick.
  system.refresh_cpu_frequency();
  let cpus = system.cpus();

  if cpus.is_empty() {
    return Err("CPU information not available".to_string());
  }

  // Collect CPU information
  let cpu_info = models::hardware::CpuInfo {
    name: format_cpu_name(cpus[0].brand()),
    vendor: format_vendor_name(cpus[0].vendor_id()),
    core_count: sysinfo::System::physical_core_count().unwrap_or(0) as u32,
    clock: cpus[0].frequency() as u32,
    clock_unit: "MHz".to_string(),
    cpu_name: cpus[0].name().to_string(),
  };

  Ok(cpu_info)
}

/// Many CPUs pad the brand string to its fixed length of 48 bytes with spaces.
fn format_cpu_name(brand: &str) -> String {
  brand.trim().to_string()
}

///
/// ## Format vendor name
///
/// Maps a CPUID vendor identification string to the short vendor name.
///
fn format_vendor_name(vendor_id: &str) -> String {
  match vendor_id {
    "GenuineIntel" => "Intel".to_string(),
    "AuthenticAMD" => "AMD".to_string(),
    _ => vendor_id.to_string(),
  }
}

pub fn get_storage_info() -> Result<Vec<models::hardware::StorageInfo>, String> {
  let mut storage_info: Vec<models::hardware::StorageInfo> = Vec::new();

  let disks = Disks::new_with_refreshed_list()
    .map_err(|error| format!("Failed to initialize storage information: {error}"))?;

  for disk in &disks {
    let size = utils::formatter::format_size_with_unit(
      disk.total_space(),
      2,
      Some(SizeUnit::GBytes),
    );
    let free = utils::formatter::format_size_with_unit(
      disk.available_space(),
      2,
      Some(SizeUnit::GBytes),
    );
    let storage = models::hardware::StorageInfo {
      name: disk.mount_point().to_string_lossy().into_owned(),
      size: size.value,
      size_unit: size.unit,
      free: free.value,
      free_unit: free.unit,
      storage_type: enums::hardware::DiskKind::from(disk.kind()),
      file_system: disk.file_system().to_string_lossy().into_owned(),
    };

    storage_info.push(storage);
  }

  Ok(storage_info)
}

/// Reads the total and used bytes of every fixed local volume.
///
/// Removable and network volumes are left out. `sysinfo` already leaves out
/// network volumes on Windows and macOS and some kernel network filesystems
/// on Linux; [`NETWORK_FILE_SYSTEMS`] covers the Linux ones it still lists.
/// Only the filesystem statistics are refreshed,
/// so the read needs no SMART access and stays cheap enough for a background
/// worker.
pub fn read_fixed_volume_capacities()
-> Result<Vec<models::hardware::VolumeCapacity>, String> {
  let disks =
    Disks::new_with_refreshed_list_specifics(DiskRefreshKind::nothing().with_storage())
      .map_err(|error| format!("Failed to read volume capacity: {error}"))?;

  Ok(
    disks
      .iter()
      .filter_map(|disk| {
        fixed_volume_capacity(VolumeReading {
          mount_point: disk.mount_point(),
          file_system: disk.file_system(),
          total_bytes: disk.total_space(),
          available_bytes: disk.available_space(),
          is_removable: disk.is_removable(),
        })
      })
      .collect(),
  )
}

/// Linux network filesystems `sysinfo` still lists: the ones mounted through
/// FUSE and the kernel ones outside its own list (`cifs`, `nfs`, `nfs4`,
/// `autofs`). A sample of one would describe another machine's disk.
const NETWORK_FILE_SYSTEMS: &[&str] = &[
  "fuse.sshfs",
  "fuse.rclone",
  "fuse.s3fs",
  "fuse.gcsfuse",
  "fuse.glusterfs",
  "glusterfs",
  "ceph",
  "davfs",
  "smb3",
  "smbfs",
];

/// One volume as `sysinfo` lists it, before the fixed-volume filter.
struct VolumeReading<'a> {
  mount_point: &'a Path,
  file_system: &'a OsStr,
  total_bytes: u64,
  available_bytes: u64,
  is_removable: bool,
}

/// The volume's capacity, or `None` for a removable or network volume or one
/// that reports no size. Used space is what is not available to the user, the
/// same reading the dashboard's free space shows.
fn fixed_volume_capacity(
  reading: VolumeReading<'_>,
) -> Option<models::hardware::VolumeCapacity> {
  if reading.is_removable
    || reading.total_bytes == 0
    || NETWORK_FILE_SYSTEMS
      .iter()
      .any(|network| reading.file_system == OsStr::new(network))
  {
    return None;
  }

  Some(models::hardware::VolumeCapacity {
    mount_point: reading.mount_point.to_string_lossy().into_owned(),
    file_system: reading.file_system.to_string_lossy().into_owned(),
    total_bytes: reading.total_bytes,
    used_bytes: reading.total_bytes.saturating_sub(reading.available_bytes),
  })
}

/// Reads OS-reported link rates for every interface sysinfo can see.
///
/// Link speed is optional: if sysinfo cannot list interfaces the result is
/// empty and rates stay unset.
pub fn read_interface_link_rates() -> Vec<crate::platform::link_speed::InterfaceLinkRate>
{
  let Ok(networks) = sysinfo::Networks::new_with_refreshed_list() else {
    return Vec::new();
  };
  networks
    .iter()
    .map(
      |(name, data)| crate::platform::link_speed::InterfaceLinkRate {
        name: name.to_string_lossy().into_owned(),
        mac: Some(data.mac_address().to_string()),
        receive_bps: data.receive_link_speed(),
        transmit_bps: data.transmit_link_speed(),
      },
    )
    .collect()
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn test_format_vendor_name() {
    assert_eq!(format_vendor_name("GenuineIntel"), "Intel");
    assert_eq!(format_vendor_name("AuthenticAMD"), "AMD");
    assert_eq!(format_vendor_name("UnknownVendor"), "UnknownVendor");
  }

  #[test]
  fn a_padded_cpu_name_loses_its_spaces() {
    assert_eq!(
      format_cpu_name("AMD Ryzen 7 7800X3D 8-Core Processor           "),
      "AMD Ryzen 7 7800X3D 8-Core Processor"
    );
  }

  fn capacity(
    total_bytes: u64,
    available_bytes: u64,
    is_removable: bool,
  ) -> Option<models::hardware::VolumeCapacity> {
    fixed_volume_capacity(VolumeReading {
      mount_point: Path::new("C:\\"),
      file_system: OsStr::new("NTFS"),
      total_bytes,
      available_bytes,
      is_removable,
    })
  }

  #[test]
  fn fixed_volume_reports_used_bytes_as_total_minus_available() {
    assert_eq!(
      capacity(1_000_204_886_016, 400_000_000_000, false),
      Some(models::hardware::VolumeCapacity {
        mount_point: "C:\\".to_string(),
        file_system: "NTFS".to_string(),
        total_bytes: 1_000_204_886_016,
        used_bytes: 600_204_886_016,
      })
    );
  }

  #[test]
  fn removable_volume_is_left_out() {
    assert_eq!(capacity(64_000_000_000, 1_000, true), None);
  }

  fn reading_on(file_system: &str) -> Option<models::hardware::VolumeCapacity> {
    fixed_volume_capacity(VolumeReading {
      mount_point: Path::new("/mnt/data"),
      file_system: OsStr::new(file_system),
      total_bytes: 1_000,
      available_bytes: 100,
      is_removable: false,
    })
  }

  #[test]
  fn network_volume_mounted_through_fuse_is_left_out() {
    assert_eq!(reading_on("fuse.sshfs"), None);
  }

  #[test]
  fn local_volume_mounted_through_fuse_is_kept() {
    assert!(reading_on("fuseblk").is_some());
  }

  #[test]
  fn volume_without_a_size_is_left_out() {
    assert_eq!(capacity(0, 0, false), None);
  }

  #[test]
  fn available_space_past_the_total_reads_as_nothing_used() {
    assert_eq!(
      capacity(100, 150, false).map(|volume| volume.used_bytes),
      Some(0)
    );
  }
}
