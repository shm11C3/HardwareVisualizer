/// Run `lspci -vmm -D` and return its machine-readable stdout, one record per
/// device with every PCI domain shown.
pub fn get_lspci_vmm_output() -> Option<String> {
  use std::process::Command;

  let output = Command::new("lspci").args(["-vmm", "-D"]).output().ok()?;

  if !output.status.success() {
    return None;
  }

  Some(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// Look up a GPU model name by its full PCI address.
///
/// Note: forks `lspci` on each call. For hot loops, prefer calling
/// [`get_lspci_vmm_output`] once and then [`parse_gpu_model_by_bdf`] per card.
pub fn get_gpu_model_from_lspci_by_bdf(bdf: &str, with_vendor: bool) -> Option<String> {
  let stdout = get_lspci_vmm_output()?;
  parse_gpu_model_by_bdf(&stdout, bdf, with_vendor)
}

/// Extract the model name of the display controller at the given full PCI
/// address from `lspci -vmm -D` output.
///
/// The `Device` field names the chip, then the products in brackets, as in
/// `AD107 [GeForce RTX 4060]`. The bracketed product name is the model; a
/// device without one keeps the chip name.
///
/// With `with_vendor`, the record's vendor (its bracketed short name when
/// it has one) precedes the model, for a caller that cannot name the vendor
/// itself.
#[cfg(any(target_os = "linux", test))]
pub fn parse_gpu_model_by_bdf(
  lspci_output: &str,
  bdf: &str,
  with_vendor: bool,
) -> Option<String> {
  lspci_output.split("\n\n").find_map(|record| {
    let field = |name: &str| {
      record.lines().find_map(|line| {
        let (key, value) = line.split_once(':')?;
        (key == name).then(|| value.trim())
      })
    };
    if field("Slot")? != bdf {
      return None;
    }
    let class = field("Class")?;
    if !matches!(
      class,
      "VGA compatible controller" | "Display controller" | "3D controller"
    ) {
      return None;
    }
    let device = field("Device")?;
    let model = bracketed_product(device).unwrap_or(device);
    match field("Vendor").filter(|_| with_vendor) {
      Some(vendor) => Some(format!(
        "{} {model}",
        bracketed_product(vendor).unwrap_or(vendor)
      )),
      None => Some(model.to_owned()),
    }
  })
}

fn bracketed_product(device: &str) -> Option<&str> {
  let inner = device.strip_suffix(']')?;
  let (_, product) = inner.rsplit_once('[')?;
  let product = product.trim();
  (!product.is_empty()).then_some(product)
}

#[cfg(test)]
mod tests {
  use super::*;

  const OUTPUT: &str = "\
Slot:\t0000:03:00.0
Class:\tVGA compatible controller
Vendor:\tAdvanced Micro Devices, Inc. [AMD/ATI]
Device:\tRenoir [Radeon Vega Series / Radeon Vega Mobile Series]
SVendor:\tDell
SDevice:\tDevice 0a1d
Rev:\tc3

Slot:\t0000:03:00.1
Class:\tAudio device
Vendor:\tAdvanced Micro Devices, Inc. [AMD/ATI]
Device:\tRenoir Radeon High Definition Audio Controller

Slot:\t0001:01:00.0
Class:\t3D controller
Vendor:\tNVIDIA Corporation
Device:\tAD107 [GeForce RTX 4060]

Slot:\t0000:06:00.0
Class:\tDisplay controller
Vendor:\tAdvanced Micro Devices, Inc. [AMD/ATI]
Device:\tDevice 744c

Slot:\t0000:07:00.0
Class:\tVGA compatible controller
Vendor:\tMatrox Electronics Systems Ltd.
Device:\tMGA G200e [Pilot] ServerEngines (SEP1)
";

  #[test]
  fn the_bracketed_product_is_the_model() {
    assert_eq!(
      parse_gpu_model_by_bdf(OUTPUT, "0000:03:00.0", false).as_deref(),
      Some("Radeon Vega Series / Radeon Vega Mobile Series")
    );
    assert_eq!(
      parse_gpu_model_by_bdf(OUTPUT, "0001:01:00.0", false).as_deref(),
      Some("GeForce RTX 4060")
    );
  }

  #[test]
  fn a_device_without_a_product_keeps_its_name() {
    assert_eq!(
      parse_gpu_model_by_bdf(OUTPUT, "0000:06:00.0", false).as_deref(),
      Some("Device 744c")
    );
  }

  #[test]
  fn the_vendor_precedes_the_model_when_asked() {
    assert_eq!(
      parse_gpu_model_by_bdf(OUTPUT, "0000:07:00.0", true).as_deref(),
      Some("Matrox Electronics Systems Ltd. MGA G200e [Pilot] ServerEngines (SEP1)")
    );
    assert_eq!(
      parse_gpu_model_by_bdf(OUTPUT, "0001:01:00.0", true).as_deref(),
      Some("NVIDIA Corporation GeForce RTX 4060")
    );
  }

  #[test]
  fn only_a_display_controller_at_the_exact_full_address_matches() {
    assert!(parse_gpu_model_by_bdf(OUTPUT, "0000:03:00.1", false).is_none());
    assert!(parse_gpu_model_by_bdf(OUTPUT, "03:00.0", false).is_none());
    assert!(parse_gpu_model_by_bdf(OUTPUT, "0000:03:00.00", false).is_none());
    assert!(parse_gpu_model_by_bdf(OUTPUT, "0002:01:00.0", false).is_none());
  }
}
