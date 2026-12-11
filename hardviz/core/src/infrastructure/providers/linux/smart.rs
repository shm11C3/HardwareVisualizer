use crate::infrastructure::providers::smartctl::{self, SmartctlDevice};
use crate::models::external_component_guidance::all_storage_health_signal_names;
use crate::models::hardware::SmartDiskInfo;
use crate::models::{ExternalComponentGuidanceCandidate, SmartInfoCollectionOutcome};
use std::fs;
use std::path::Path;
use std::process::Output;

pub fn get_smart_info() -> Result<Vec<SmartDiskInfo>, String> {
  get_smart_info_with_guidance().disks
}

pub fn get_smart_info_with_guidance() -> SmartInfoCollectionOutcome {
  get_smart_info_with_guidance_at(Path::new("/dev"), &smartctl::run_smartctl)
}

/// Asks `run_smartctl` (`smartctl <args>`) to scan for disks and, when the
/// scan finds none it can read, tries the whole disks named under `dev`.
fn get_smart_info_with_guidance_at(
  dev: &Path,
  run_smartctl: &impl Fn(&[&str]) -> Result<Output, String>,
) -> SmartInfoCollectionOutcome {
  match smartctl::collect_smart_info_from_scan_with(run_smartctl) {
    Ok(disks) => SmartInfoCollectionOutcome {
      disks: Ok(disks),
      guidance_candidates: Vec::new(),
    },
    Err(scan_error) => {
      let devices = linux_device_candidates(dev);
      if devices.is_empty() {
        return SmartInfoCollectionOutcome {
          disks: Err(scan_error.clone()),
          guidance_candidates: vec![
            ExternalComponentGuidanceCandidate::smartctl_storage_health(
              all_storage_health_signal_names(),
              None,
              scan_error,
            ),
          ],
        };
      }

      match smartctl::collect_smart_info_from_devices_with(&devices, run_smartctl) {
        Ok(disks) => SmartInfoCollectionOutcome {
          disks: Ok(disks),
          guidance_candidates: Vec::new(),
        },
        Err(fallback_error) => {
          let detail = format!(
            "Failed to collect SMART info from smartctl scan ({scan_error}) and Linux device candidates ({fallback_error})"
          );
          SmartInfoCollectionOutcome {
            disks: Err(detail.clone()),
            guidance_candidates: vec![
              ExternalComponentGuidanceCandidate::smartctl_storage_health(
                all_storage_health_signal_names(),
                None,
                detail,
              ),
            ],
          }
        }
      }
    }
  }
}

fn linux_device_candidates(dev: &Path) -> Vec<SmartctlDevice> {
  let mut devices = fs::read_dir(dev)
    .map(|entries| {
      entries
        .flatten()
        .filter_map(|entry| {
          let name = entry.file_name();
          let name = name.to_string_lossy();
          let device_type = linux_smartctl_device_type(&name)?;
          Some(SmartctlDevice::new(
            dev.join(name.as_ref()).to_string_lossy(),
            device_type.map(ToOwned::to_owned),
          ))
        })
        .collect::<Vec<_>>()
    })
    .unwrap_or_default();

  devices.sort_by(|a, b| a.name.cmp(&b.name));
  devices.dedup_by(|a, b| a.name == b.name);
  devices
}

fn linux_smartctl_device_type(device_name: &str) -> Option<Option<&'static str>> {
  if is_ata_block_device(device_name) {
    Some(None)
  } else if is_nvme_namespace(device_name) {
    Some(Some("nvme"))
  } else {
    None
  }
}

/// A whole SCSI/SATA disk (`sda`, `sdz`, `sdaa`), legacy IDE disk (`hda`)
/// or MMC device (`mmcblk0`, `mmcblk12`), never one of its partitions.
fn is_ata_block_device(device_name: &str) -> bool {
  let suffix_is = |prefix: &str, valid: fn(&u8) -> bool| {
    device_name
      .strip_prefix(prefix)
      .is_some_and(|suffix| !suffix.is_empty() && suffix.as_bytes().iter().all(valid))
  };
  suffix_is("sd", u8::is_ascii_lowercase)
    || (device_name.len() == 3 && suffix_is("hd", u8::is_ascii_lowercase))
    || suffix_is("mmcblk", u8::is_ascii_digit)
}

fn is_nvme_namespace(device_name: &str) -> bool {
  let Some(rest) = device_name.strip_prefix("nvme") else {
    return false;
  };
  let Some((controller, namespace)) = rest.split_once('n') else {
    return false;
  };

  !controller.is_empty()
    && !namespace.is_empty()
    && controller.chars().all(|c| c.is_ascii_digit())
    && namespace.chars().all(|c| c.is_ascii_digit())
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn detects_linux_block_devices() {
    assert!(is_ata_block_device("sda"));
    assert!(is_ata_block_device("hdb"));
    assert!(is_ata_block_device("mmcblk0"));
    assert!(!is_ata_block_device("sda1"));
    assert!(!is_ata_block_device("loop0"));
    assert!(is_ata_block_device("sdaa"));
    assert!(is_ata_block_device("mmcblk10"));
    assert!(!is_ata_block_device("sdaa1"));
    assert!(!is_ata_block_device("mmcblk0p1"));
    assert!(!is_ata_block_device("mmcblk0boot0"));
    assert!(!is_ata_block_device("sd"));
    // Three-letter names that are not IDE disks: an optical drive and a
    // software RAID array.
    assert!(!is_ata_block_device("sr0"));
    assert!(!is_ata_block_device("md0"));
  }

  #[test]
  fn smartctl_device_type_follows_the_device_kind() {
    // Without `-d`, smartctl detects the ATA or SCSI type itself; an NVMe
    // namespace gets `-d nvme`.
    assert_eq!(linux_smartctl_device_type("sda"), Some(None));
    assert_eq!(linux_smartctl_device_type("nvme0n1"), Some(Some("nvme")));
    assert_eq!(linux_smartctl_device_type("sda1"), None);
    assert_eq!(linux_smartctl_device_type("nvme0"), None);
  }

  #[test]
  fn detects_nvme_namespaces() {
    assert!(is_nvme_namespace("nvme0n1"));
    assert!(is_nvme_namespace("nvme12n3"));
    assert!(!is_nvme_namespace("nvme0"));
    assert!(!is_nvme_namespace("nvme0n1p1"));
  }
}
