//! Renames for GPU archive subjects recorded under a legacy Linux name.
//!
//! Up to v1.13.1 an AMD, NVIDIA or unknown-vendor GPU was named with its
//! whole `lspci -D -nn` line, such as `03:00.0 VGA compatible controller
//! [0300]: ... [1002:1636] (rev c3)`. #3021 names it by vendor and model
//! instead. The archive is keyed by that name, so history from before the
//! change sat under a second Insights subject (#3060). This module decides
//! which legacy names belong to a GPU present now, so the archive can move
//! them to the name the GPU has today.
//!
//! A legacy name is matched by its PCI address *and* its vendor and device
//! ids. The address alone is not enough: a card swapped into the same slot
//! would inherit the history of the card it replaced. A legacy name that
//! matches no present GPU keeps its rows as they are: no name is derived
//! from the legacy string, because only the live naming code knows the
//! current name, including the ` (cardN)` suffix of a repeated model.
//!
//! The live name can itself be temporary: when `lspci` has not answered
//! yet, the card carries a placeholder such as `AMD GPU (card1)`, and a
//! later sample replaces it with the model. Rows moved to the placeholder
//! would split from that model's history for good, since a placeholder is
//! not a legacy name this module can match again. Such a move is deferred
//! instead.

use std::path::Path;

use super::gpu::{is_placeholder_name, pci_address_of_gpu_id};
use crate::infrastructure::providers::drm_sys::parse_pci_address_from_device_link;
use crate::infrastructure::providers::pci_sysfs::{PciIds, pci_ids_at};

/// Where [`legacy_name_renames`] reads the ids of a present PCI function.
pub const PCI_DEVICES: &str = "/sys/bus/pci/devices";

/// Move the archive rows named `from` to `to`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GpuArchiveRename {
  pub from: String,
  pub to: String,
}

/// What to do with the archive's legacy names now.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct LegacyNameRenames {
  pub renames: Vec<GpuArchiveRename>,
  /// A legacy name belongs to a present GPU whose live name is still a
  /// placeholder: ask again once the GPU has its model name.
  pub deferred: bool,
}

/// The renames for the `archived` subject names, given the live GPUs as
/// `(gpu_id, name)` pairs from the monitor samples. `pci_devices` is
/// [`PCI_DEVICES`] outside tests.
pub fn legacy_name_renames<'a>(
  pci_devices: &Path,
  archived: &[String],
  live: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> LegacyNameRenames {
  let live: Vec<(&str, &str, &str)> = live
    .into_iter()
    .filter_map(|(gpu_id, name)| Some((gpu_id, pci_address_of_gpu_id(gpu_id)?, name)))
    .collect();

  let mut result = LegacyNameRenames::default();
  for from in archived {
    let Some(legacy) = parse_legacy_name(from) else {
      continue;
    };
    let Some(&(gpu_id, _, to)) = live
      .iter()
      .find(|(_, address, _)| address.eq_ignore_ascii_case(&legacy.address))
    else {
      continue;
    };
    if pci_ids_at(pci_devices, &legacy.address) != Some(legacy.ids) || from == to {
      continue;
    }
    if is_placeholder_name(gpu_id, to) {
      result.deferred = true;
    } else {
      result.renames.push(GpuArchiveRename {
        from: from.clone(),
        to: to.to_owned(),
      });
    }
  }
  result
}

#[derive(Debug, PartialEq, Eq)]
struct LegacyName {
  /// Full PCI address, with the domain `lspci` left out for domain 0000.
  address: String,
  ids: PciIds,
}

/// Parse `<slot> <class> [cccc]: <description> [vvvv:dddd]`, optionally
/// followed by ` (rev xx)`. The slot was printed without its domain when
/// the domain was 0000.
fn parse_legacy_name(name: &str) -> Option<LegacyName> {
  let (slot, rest) = name.split_once(' ')?;
  let address = if slot.matches(':').count() == 1 {
    format!("0000:{slot}")
  } else {
    slot.to_owned()
  };
  let address = parse_pci_address_from_device_link(&address)?.to_ascii_lowercase();

  // The class code `[cccc]: ` separates the class name from the description.
  let (_, description) = rest.split_once("]: ")?;
  let description = match description.rsplit_once(" (rev ") {
    Some((head, revision)) if revision.ends_with(')') => head,
    _ => description,
  };
  let ids = description.rsplit_once(" [")?.1.strip_suffix(']')?;
  let (vendor, device) = ids.split_once(':')?;
  Some(LegacyName {
    address,
    ids: PciIds {
      vendor: parse_id(vendor)?,
      device: parse_id(device)?,
    },
  })
}

fn parse_id(id: &str) -> Option<u16> {
  (id.len() == 4)
    .then(|| u16::from_str_radix(id, 16).ok())
    .flatten()
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::fs;

  // The pre-#3021 name of an AMD Renoir laptop's integrated GPU: its
  // `lspci -D -nn` line (pciutils 3.15.0, Linux 7.3.8-arch1-1) without the
  // 0000 domain, as that version stored it.
  const RENOIR_LEGACY: &str = "03:00.0 VGA compatible controller [0300]: Advanced Micro Devices, Inc. [AMD/ATI] Renoir [Radeon Vega Series / Radeon Vega Mobile Series] [1002:1636] (rev c3)";
  const RENOIR_NAME: &str = "AMD Radeon Vega Series / Radeon Vega Mobile Series";
  const RENOIR_GPU_ID: &str = "pci:0000:03:00.0";

  /// A `/sys/bus/pci/devices` holding the given functions, with the id
  /// files as the kernel writes them (`0x1002\n`).
  fn pci_devices(functions: &[(&str, u16, u16)]) -> tempfile::TempDir {
    let devices = tempfile::tempdir().unwrap();
    for (address, vendor, device) in functions {
      let function = devices.path().join(address);
      fs::create_dir(&function).unwrap();
      fs::write(function.join("vendor"), format!("0x{vendor:04x}\n")).unwrap();
      fs::write(function.join("device"), format!("0x{device:04x}\n")).unwrap();
    }
    devices
  }

  fn renames(
    devices: &tempfile::TempDir,
    archived: &[&str],
    live: &[(&str, &str)],
  ) -> Vec<GpuArchiveRename> {
    let result = outcome(devices, archived, live);
    assert!(!result.deferred);
    result.renames
  }

  fn outcome(
    devices: &tempfile::TempDir,
    archived: &[&str],
    live: &[(&str, &str)],
  ) -> LegacyNameRenames {
    let archived: Vec<String> = archived.iter().map(|name| (*name).to_owned()).collect();
    legacy_name_renames(devices.path(), &archived, live.iter().copied())
  }

  fn rename(from: &str, to: &str) -> GpuArchiveRename {
    GpuArchiveRename {
      from: from.to_owned(),
      to: to.to_owned(),
    }
  }

  #[test]
  fn a_legacy_name_of_a_present_gpu_moves_to_its_current_name() {
    let devices = pci_devices(&[("0000:03:00.0", 0x1002, 0x1636)]);
    assert_eq!(
      renames(
        &devices,
        &[RENOIR_LEGACY, RENOIR_NAME],
        &[(RENOIR_GPU_ID, RENOIR_NAME)]
      ),
      [rename(RENOIR_LEGACY, RENOIR_NAME)]
    );
  }

  #[test]
  fn a_gpu_still_under_its_placeholder_defers_the_move() {
    // lspci has not named the model yet.
    let devices = pci_devices(&[("0000:03:00.0", 0x1002, 0x1636)]);
    assert_eq!(
      outcome(
        &devices,
        &[RENOIR_LEGACY],
        &[(RENOIR_GPU_ID, "AMD GPU (card1)")]
      ),
      LegacyNameRenames {
        renames: vec![],
        deferred: true,
      }
    );
  }

  #[test]
  fn a_card_swapped_into_the_same_slot_keeps_the_old_card_history() {
    // Another model now sits at 03:00.0.
    let devices = pci_devices(&[("0000:03:00.0", 0x1002, 0x744c)]);
    assert!(
      renames(
        &devices,
        &[RENOIR_LEGACY],
        &[(RENOIR_GPU_ID, "AMD Radeon RX 7900 XTX")]
      )
      .is_empty()
    );
  }

  #[test]
  fn a_legacy_name_of_an_absent_gpu_is_kept() {
    let devices = pci_devices(&[("0000:03:00.0", 0x1002, 0x1636)]);
    assert!(renames(&devices, &[RENOIR_LEGACY], &[]).is_empty());
    // Present in sysfs but not in the live samples, or the other way round.
    assert!(
      renames(
        &pci_devices(&[]),
        &[RENOIR_LEGACY],
        &[(RENOIR_GPU_ID, RENOIR_NAME)]
      )
      .is_empty()
    );
  }

  #[test]
  fn cards_of_the_same_model_each_take_their_own_current_name() {
    // Synthetic: the Renoir capture at a second slot.
    let second = RENOIR_LEGACY.replacen("03:00.0", "07:00.0", 1);
    let devices = pci_devices(&[
      ("0000:03:00.0", 0x1002, 0x1636),
      ("0000:07:00.0", 0x1002, 0x1636),
    ]);
    let first_name = format!("{RENOIR_NAME} (card1)");
    let second_name = format!("{RENOIR_NAME} (card2)");
    assert_eq!(
      renames(
        &devices,
        &[RENOIR_LEGACY, &second],
        &[
          (RENOIR_GPU_ID, &first_name),
          ("pci:0000:07:00.0", &second_name),
        ]
      ),
      [
        rename(RENOIR_LEGACY, &first_name),
        rename(&second, &second_name),
      ]
    );
  }

  #[test]
  fn a_legacy_name_outside_domain_0000_keeps_its_domain() {
    // Synthetic, in the `lspci -D -nn` line format, for the AD107 record
    // of the `lspci` provider tests.
    let legacy = "0001:01:00.0 3D controller [0302]: NVIDIA Corporation AD107 [GeForce RTX 4060] [10de:2882] (rev a1)";
    let devices = pci_devices(&[("0001:01:00.0", 0x10de, 0x2882)]);
    assert_eq!(
      renames(
        &devices,
        &[legacy],
        &[("pci:0001:01:00.0", "NVIDIA GeForce RTX 4060")]
      ),
      [rename(legacy, "NVIDIA GeForce RTX 4060")]
    );
  }

  #[test]
  fn current_names_and_other_names_are_not_legacy_names() {
    let devices = pci_devices(&[("0000:03:00.0", 0x1002, 0x1636)]);
    assert!(
      renames(
        &devices,
        &[
          RENOIR_NAME,
          "AMD GPU (card1)",
          "Intel GPU (card0)",
          "Unknown"
        ],
        &[
          (RENOIR_GPU_ID, RENOIR_NAME),
          ("drm:card1", "AMD GPU (card1)")
        ]
      )
      .is_empty()
    );
  }

  #[test]
  fn parses_the_address_and_ids_of_a_legacy_name() {
    assert_eq!(
      parse_legacy_name(RENOIR_LEGACY),
      Some(LegacyName {
        address: "0000:03:00.0".to_owned(),
        ids: PciIds {
          vendor: 0x1002,
          device: 0x1636,
        },
      })
    );
    // Without a revision. Synthetic, for the `Device 744c`-style record of
    // a device pci.ids does not name.
    assert_eq!(
      parse_legacy_name(
        "06:00.0 Display controller [0380]: Advanced Micro Devices, Inc. [AMD/ATI] Device [1002:7480]"
      )
      .map(|legacy| legacy.ids),
      Some(PciIds {
        vendor: 0x1002,
        device: 0x7480,
      })
    );
    // Not a PCI address, or no ids.
    assert_eq!(parse_legacy_name("AMD Radeon RX 7900 XTX"), None);
    assert_eq!(
      parse_legacy_name("03:00.0 VGA compatible controller [0300]: Some GPU"),
      None
    );
  }
}
