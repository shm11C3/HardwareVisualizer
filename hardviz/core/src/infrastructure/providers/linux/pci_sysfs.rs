//! The vendor and device ids of one PCI function, read from sysfs.

use std::fs;
use std::path::Path;

const PCI_DEVICES: &str = "/sys/bus/pci/devices";

/// A PCI function's vendor and device ids, as `lspci -nn` prints them in
/// `[vvvv:dddd]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PciIds {
  pub vendor: u16,
  pub device: u16,
}

/// Read the ids of the function at a full PCI address such as
/// `0000:03:00.0`. The caller validates the address: it becomes a path
/// component.
pub fn pci_ids(address: &str) -> Option<PciIds> {
  pci_ids_at(Path::new(PCI_DEVICES), address)
}

pub(crate) fn pci_ids_at(devices: &Path, address: &str) -> Option<PciIds> {
  let function = devices.join(address);
  Some(PciIds {
    vendor: read_id(&function.join("vendor"))?,
    device: read_id(&function.join("device"))?,
  })
}

fn read_id(path: &Path) -> Option<u16> {
  let raw = fs::read_to_string(path).ok()?;
  u16::from_str_radix(raw.trim_end().strip_prefix("0x")?, 16).ok()
}

#[cfg(test)]
mod tests {
  use super::*;

  // `/sys/bus/pci/devices/0000:03:00.0/{vendor,device}` on an AMD Renoir
  // laptop (Ryzen 4000 APU), Linux 7.3.8-arch1-1.
  const RENOIR_VENDOR: &str = "0x1002\n";
  const RENOIR_DEVICE: &str = "0x1636\n";

  fn devices_with(address: &str, vendor: &str, device: &str) -> tempfile::TempDir {
    let devices = tempfile::tempdir().unwrap();
    let function = devices.path().join(address);
    fs::create_dir(&function).unwrap();
    fs::write(function.join("vendor"), vendor).unwrap();
    fs::write(function.join("device"), device).unwrap();
    devices
  }

  #[test]
  fn reads_the_ids_of_a_function() {
    let devices = devices_with("0000:03:00.0", RENOIR_VENDOR, RENOIR_DEVICE);
    assert_eq!(
      pci_ids_at(devices.path(), "0000:03:00.0"),
      Some(PciIds {
        vendor: 0x1002,
        device: 0x1636,
      })
    );
  }

  #[test]
  fn an_absent_function_has_no_ids() {
    let devices = devices_with("0000:03:00.0", RENOIR_VENDOR, RENOIR_DEVICE);
    assert_eq!(pci_ids_at(devices.path(), "0000:04:00.0"), None);
  }

  #[test]
  fn an_unreadable_id_gives_no_ids() {
    let devices = devices_with("0000:03:00.0", "1002\n", RENOIR_DEVICE);
    assert_eq!(pci_ids_at(devices.path(), "0000:03:00.0"), None);
  }
}
