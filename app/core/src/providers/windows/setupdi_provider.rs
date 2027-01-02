///
/// Windows SetupDi provider — enumerates display adapters with PCI bus location.
///
/// Uses `SetupDiGetClassDevs` / `SetupDiEnumDeviceInfo` /
/// `SetupDiGetDeviceRegistryProperty` to retrieve each display adapter's
/// human-readable description together with its PCI Bus/Device/Function
/// address.  The description returned by `SPDRP_DEVICEDESC` matches the
/// string reported by DXGI (`DXGI_ADAPTER_DESC.Description`), so the
/// result can be used to correlate DXGI names with ADL names via BDF.
///
use windows::Win32::Devices::DeviceAndDriverInstallation::{
  DIGCF_PRESENT, GUID_DEVCLASS_DISPLAY, HDEVINFO, SETUP_DI_REGISTRY_PROPERTY,
  SP_DEVINFO_DATA, SPDRP_ADDRESS, SPDRP_BUSNUMBER, SPDRP_DEVICEDESC,
  SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInfo, SetupDiGetClassDevsW,
  SetupDiGetDeviceInstanceIdW, SetupDiGetDevicePropertyW,
  SetupDiGetDeviceRegistryPropertyW,
};
use windows::Win32::Devices::Properties::{
  DEVPKEY_Device_DriverVersion, DEVPROP_MASK_TYPE, DEVPROP_TYPE_STRING,
  DEVPROP_TYPE_UINT64, DEVPROPTYPE,
};
use windows::Win32::Foundation::{
  DEVPROPKEY, ERROR_INSUFFICIENT_BUFFER, ERROR_NO_MORE_ITEMS, WIN32_ERROR,
};
use windows::core::{GUID, PCWSTR};

use crate::log_debug;

const DEVPKEY_DEVICE_ADAPTER_LUID: DEVPROPKEY = DEVPROPKEY {
  fmtid: GUID::from_values(
    0xc50a3f10,
    0xaa5c,
    0x4247,
    [0xb8, 0x30, 0xd6, 0xa6, 0xf8, 0xea, 0xa3, 0x10],
  ),
  pid: 3,
};

/// Owns a valid `HDEVINFO` handle returned by `SetupDiGetClassDevsW` and
/// releases it via `SetupDiDestroyDeviceInfoList` on drop.
struct DeviceInfoSet(HDEVINFO);

impl DeviceInfoSet {
  fn open_present_display_adapters() -> Option<Self> {
    // SAFETY: `GUID_DEVCLASS_DISPLAY` is a valid static GUID, optional
    // enumerator/parent pointers are null/None, and `DIGCF_PRESENT` is valid.
    let dev_info = unsafe {
      SetupDiGetClassDevsW(
        Some(&GUID_DEVCLASS_DISPLAY),
        PCWSTR::null(),
        None,
        DIGCF_PRESENT,
      )
    };
    match dev_info {
      Ok(handle) if !handle.is_invalid() => Some(Self(handle)),
      _ => None,
    }
  }

  fn handle(&self) -> HDEVINFO {
    self.0
  }
}

impl Drop for DeviceInfoSet {
  fn drop(&mut self) {
    // SAFETY: `self.0` is an exclusively owned valid handle from
    // `SetupDiGetClassDevsW`.
    let _ = unsafe { SetupDiDestroyDeviceInfoList(self.0) };
  }
}

/// PCI Bus/Device/Function together with the Windows device description
/// (which matches the DXGI adapter name).
#[derive(Debug, Clone)]
pub struct DisplayAdapterBdf {
  pub description: String,
  pub bus: i32,
  pub device: i32,
  pub function: i32,
  /// DXGI's adapter LUID, used to associate this PnP device with PDH data.
  pub adapter_luid: Option<(i32, u32)>,
  /// Reboot-stable identity for this installed adapter.
  pub device_instance_id: Option<String>,
  pub driver_version: Option<String>,
}

/// Enumerate all *present* display adapters and return their device
/// description and PCI BDF address.
pub fn enumerate_display_adapters() -> Vec<DisplayAdapterBdf> {
  let Some(dev_info) = DeviceInfoSet::open_present_display_adapters() else {
    log_debug!(
      "SetupDiGetClassDevsW failed",
      "setupdi_provider",
      None::<&str>
    );
    return Vec::new();
  };

  let mut result = Vec::new();
  let mut index: u32 = 0;

  loop {
    let mut dev_info_data = SP_DEVINFO_DATA {
      cbSize: std::mem::size_of::<SP_DEVINFO_DATA>() as u32,
      ..Default::default()
    };

    // SAFETY: `dev_info.handle()` is valid for the lifetime of `dev_info` and
    // `dev_info_data.cbSize` is initialized to `size_of::<SP_DEVINFO_DATA>()`.
    if let Err(error) =
      unsafe { SetupDiEnumDeviceInfo(dev_info.handle(), index, &mut dev_info_data) }
    {
      if WIN32_ERROR::from_error(&error) != Some(ERROR_NO_MORE_ITEMS) {
        log_debug!(
          &format!("SetupDiEnumDeviceInfo failed at index {index}: {error}"),
          "setupdi_provider",
          None::<&str>
        );
      }
      break;
    }
    index += 1;

    // --- Device description (= DXGI adapter name) ---
    let Some(description) =
      read_registry_string(dev_info.handle(), &dev_info_data, SPDRP_DEVICEDESC)
    else {
      continue;
    };

    // --- PCI bus number ---
    let Some(bus) = read_registry_u32(dev_info.handle(), &dev_info_data, SPDRP_BUSNUMBER)
    else {
      continue;
    };

    // --- PCI address (device << 16 | function) ---
    let Some(address) =
      read_registry_u32(dev_info.handle(), &dev_info_data, SPDRP_ADDRESS)
    else {
      continue;
    };

    let device_num = (address >> 16) as i32;
    let function_num = (address & 0xFFFF) as i32;

    result.push(DisplayAdapterBdf {
      description,
      bus: bus as i32,
      device: device_num,
      function: function_num,
      adapter_luid: read_adapter_luid(dev_info.handle(), &dev_info_data),
      device_instance_id: read_device_instance_id(dev_info.handle(), &dev_info_data),
      driver_version: read_driver_version(dev_info.handle(), &dev_info_data),
    });
  }

  log_debug!(
    &format!("enumerated {} display adapters", result.len()),
    "setupdi_provider",
    None::<&str>
  );

  result
}

fn read_registry_u32(
  dev_info: HDEVINFO,
  dev_info_data: &SP_DEVINFO_DATA,
  property: SETUP_DI_REGISTRY_PROPERTY,
) -> Option<u32> {
  let mut bytes = [0u8; std::mem::size_of::<u32>()];
  let mut reg_type = 0u32;
  let mut required_size = 0u32;
  // SAFETY: `dev_info` and `dev_info_data` are valid handles from the active
  // SetupDi enumeration, and `bytes` is a 4-byte writable buffer.
  let ok = unsafe {
    SetupDiGetDeviceRegistryPropertyW(
      dev_info,
      dev_info_data,
      property,
      Some(&mut reg_type),
      Some(&mut bytes),
      Some(&mut required_size),
    )
  };
  if ok.is_err() {
    return None;
  }
  Some(u32::from_le_bytes(bytes))
}

/// Read the DXGI adapter LUID exposed by the display device properties.
///
/// This is the bridge between SetupDi's reboot-stable device identity and
/// DXGI/PDH's process-lifetime adapter handle.
fn read_adapter_luid(
  dev_info: HDEVINFO,
  dev_info_data: &SP_DEVINFO_DATA,
) -> Option<(i32, u32)> {
  let mut property_type = DEVPROPTYPE::default();
  let mut required_size = 0u32;
  let mut bytes = [0u8; std::mem::size_of::<u64>()];
  // SAFETY: `dev_info`, `dev_info_data`, and `DEVPKEY_DEVICE_ADAPTER_LUID` are
  // valid for the duration of this call, and `bytes` holds 8 writable bytes.
  let result = unsafe {
    SetupDiGetDevicePropertyW(
      dev_info,
      dev_info_data,
      &DEVPKEY_DEVICE_ADAPTER_LUID,
      &mut property_type,
      Some(&mut bytes),
      Some(&mut required_size),
      0,
    )
  };
  if result.is_err()
    || (property_type.0 & DEVPROP_MASK_TYPE) != DEVPROP_TYPE_UINT64.0
    || required_size < std::mem::size_of::<u64>() as u32
  {
    return None;
  }

  let value = u64::from_le_bytes(bytes);
  Some(((value >> 32) as i32, value as u32))
}

fn read_driver_version(
  dev_info: HDEVINFO,
  dev_info_data: &SP_DEVINFO_DATA,
) -> Option<String> {
  let mut property_type = DEVPROPTYPE::default();
  // Four numbers of up to five digits, with room to spare.
  let mut bytes = [0u8; 64 * std::mem::size_of::<u16>()];
  // SAFETY: `dev_info`, `dev_info_data`, and the property key are valid for the
  // duration of this call, and `bytes` is a writable byte buffer.
  unsafe {
    SetupDiGetDevicePropertyW(
      dev_info,
      dev_info_data,
      &DEVPKEY_Device_DriverVersion,
      &mut property_type,
      Some(&mut bytes),
      None,
      0,
    )
  }
  .ok()?;
  decode_string_property(property_type, &bytes)
}

/// The text of a device property. `None` for another type and for empty text.
fn decode_string_property(property_type: DEVPROPTYPE, bytes: &[u8]) -> Option<String> {
  if property_type != DEVPROP_TYPE_STRING {
    return None;
  }
  let text = decode_utf16_le_bytes_nul_terminated(bytes);
  (!text.is_empty()).then_some(text)
}

/// Read the PnP instance id used to persist an adapter across reboots.
fn read_device_instance_id(
  dev_info: HDEVINFO,
  dev_info_data: &SP_DEVINFO_DATA,
) -> Option<String> {
  let mut buffer = vec![0u16; 256];
  let mut required_size = 0u32;
  // SAFETY: `dev_info` and `dev_info_data` are valid, and `buffer` is a valid
  // writable UTF-16 slice whose length is passed by the `windows` wrapper.
  if let Err(error) = unsafe {
    SetupDiGetDeviceInstanceIdW(
      dev_info,
      dev_info_data,
      Some(&mut buffer),
      Some(&mut required_size),
    )
  } {
    if WIN32_ERROR::from_error(&error) != Some(ERROR_INSUFFICIENT_BUFFER)
      || required_size == 0
    {
      return None;
    }
    buffer.resize(required_size as usize, 0);
    // SAFETY: `buffer` has been resized to `required_size` UTF-16 code units.
    if unsafe {
      SetupDiGetDeviceInstanceIdW(
        dev_info,
        dev_info_data,
        Some(&mut buffer),
        Some(&mut required_size),
      )
    }
    .is_err()
    {
      return None;
    }
  }

  Some(decode_utf16_nul_terminated(&buffer))
}

/// Read a REG_SZ registry property from a SetupDi device, dynamically
/// allocating a buffer based on `required_size` when the initial attempt
/// with a stack buffer fails due to insufficient space.
fn read_registry_string(
  dev_info: HDEVINFO,
  dev_info_data: &SP_DEVINFO_DATA,
  property: SETUP_DI_REGISTRY_PROPERTY,
) -> Option<String> {
  let mut reg_type = 0u32;
  let mut required_size = 0u32;

  // First attempt: stack buffer (covers almost all device descriptions).
  let mut buf = [0u8; 256 * std::mem::size_of::<u16>()];
  // SAFETY: `dev_info` and `dev_info_data` are valid and `buf` is a writable
  // byte buffer.
  match unsafe {
    SetupDiGetDeviceRegistryPropertyW(
      dev_info,
      dev_info_data,
      property,
      Some(&mut reg_type),
      Some(&mut buf),
      Some(&mut required_size),
    )
  } {
    Ok(()) => return Some(decode_utf16_le_bytes_nul_terminated(&buf)),
    Err(error) => {
      if WIN32_ERROR::from_error(&error) != Some(ERROR_INSUFFICIENT_BUFFER)
        || required_size == 0
      {
        return None;
      }
    }
  }

  let mut dyn_buf = vec![0u8; required_size as usize];
  // SAFETY: `dyn_buf` has `required_size` writable bytes.
  if unsafe {
    SetupDiGetDeviceRegistryPropertyW(
      dev_info,
      dev_info_data,
      property,
      Some(&mut reg_type),
      Some(&mut dyn_buf),
      None,
    )
  }
  .is_err()
  {
    return None;
  }

  Some(decode_utf16_le_bytes_nul_terminated(&dyn_buf))
}

fn decode_utf16_nul_terminated(buffer: &[u16]) -> String {
  let length = buffer
    .iter()
    .position(|&unit| unit == 0)
    .unwrap_or(buffer.len());
  String::from_utf16_lossy(&buffer[..length])
}

fn decode_utf16_le_bytes_nul_terminated(bytes: &[u8]) -> String {
  let (pairs, _) = bytes.as_chunks::<2>();
  let units: Vec<u16> = pairs
    .iter()
    .map(|&pair| u16::from_le_bytes(pair))
    .take_while(|&unit| unit != 0)
    .collect();
  String::from_utf16_lossy(&units)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn decode_utf16_stops_at_first_nul_and_ignores_trailing_data() {
    let units = [b'A' as u16, b'B' as u16, 0, b'X' as u16, b'Y' as u16, 0];
    assert_eq!(decode_utf16_nul_terminated(&units), "AB");

    let bytes: Vec<u8> = units.iter().flat_map(|u| u.to_le_bytes()).collect();
    assert_eq!(decode_utf16_le_bytes_nul_terminated(&bytes), "AB");
  }

  #[test]
  fn only_a_filled_text_property_is_a_version() {
    let bytes: Vec<u8> = "32.0.16.2140\0"
      .encode_utf16()
      .flat_map(u16::to_le_bytes)
      .collect();

    let decode = decode_string_property;
    assert_eq!(
      decode(DEVPROP_TYPE_STRING, &bytes).as_deref(),
      Some("32.0.16.2140")
    );
    assert_eq!(decode(DEVPROP_TYPE_STRING, &[0, 0]), None);
    assert_eq!(decode(DEVPROP_TYPE_UINT64, &bytes), None);
  }

  #[test]
  fn decode_utf16_handles_unterminated_and_empty_buffers() {
    assert_eq!(decode_utf16_nul_terminated(&[]), "");
    assert_eq!(decode_utf16_le_bytes_nul_terminated(&[]), "");
    assert_eq!(
      decode_utf16_nul_terminated(&[b'O' as u16, b'K' as u16]),
      "OK"
    );
    assert_eq!(
      decode_utf16_le_bytes_nul_terminated(&[b'O', 0, b'K', 0]),
      "OK"
    );
  }
}
