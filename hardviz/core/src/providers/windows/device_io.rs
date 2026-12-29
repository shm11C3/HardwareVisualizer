use super::wmi_provider::wmi_query_in_namespace;
use crate::log_warn;
use crate::models::hardware::{SmartAttribute, SmartDiskInfo, SmartHealthStatus};
use serde::Deserialize;
use std::ffi::c_void;
use std::mem::{align_of, offset_of, size_of};
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Storage::FileSystem::{
  BusTypeFileBackedVirtual, BusTypeMmc, BusTypeSd, BusTypeSpaces, BusTypeUsb,
  BusTypeVirtual, BusTypeiScsi, CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ,
  FILE_SHARE_WRITE, OPEN_EXISTING, STORAGE_BUS_TYPE,
};
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::Ioctl::{
  IOCTL_STORAGE_QUERY_PROPERTY, NVMeDataTypeLogPage, PropertyStandardQuery,
  ProtocolTypeNvme, STORAGE_DEVICE_DESCRIPTOR, STORAGE_PROPERTY_QUERY,
  STORAGE_PROTOCOL_DATA_DESCRIPTOR, STORAGE_PROTOCOL_SPECIFIC_DATA,
  StorageDeviceProperty, StorageDeviceProtocolSpecificProperty,
};
use windows::core::PCWSTR;

const MAX_PHYSICAL_DRIVES: usize = 32;
const NVME_HEALTH_LOG_MIN_LEN: usize = 192;
const NVME_HEALTH_LOG_LEN: usize = 512;
const NVME_HEALTH_INFO_LOG_PAGE: u32 = 0x02;
const PROTOCOL_SPECIFIC_DATA_OFFSET: usize =
  offset_of!(STORAGE_PROTOCOL_DATA_DESCRIPTOR, ProtocolSpecificData);
const PROTOCOL_DATA_OFFSET_FIELD: usize = PROTOCOL_SPECIFIC_DATA_OFFSET
  + offset_of!(STORAGE_PROTOCOL_SPECIFIC_DATA, ProtocolDataOffset);
const PROTOCOL_DATA_LENGTH_FIELD: usize = PROTOCOL_SPECIFIC_DATA_OFFSET
  + offset_of!(STORAGE_PROTOCOL_SPECIFIC_DATA, ProtocolDataLength);

/// Aligned in/out buffer for `IOCTL_STORAGE_QUERY_PROPERTY` protocol-specific
/// NVMe health log queries. Matches `STORAGE_PROPERTY_QUERY` followed
/// immediately by `STORAGE_PROTOCOL_SPECIFIC_DATA` and the 512-byte log page.
#[repr(C)]
struct NvmeHealthLogQueryBuffer {
  property_id: i32,
  query_type: i32,
  protocol: STORAGE_PROTOCOL_SPECIFIC_DATA,
  payload: [u8; NVME_HEALTH_LOG_LEN],
}

const _: () = {
  assert!(
    offset_of!(NvmeHealthLogQueryBuffer, property_id)
      == offset_of!(STORAGE_PROPERTY_QUERY, PropertyId)
  );
  assert!(
    offset_of!(NvmeHealthLogQueryBuffer, query_type)
      == offset_of!(STORAGE_PROPERTY_QUERY, QueryType)
  );
  assert!(
    offset_of!(NvmeHealthLogQueryBuffer, protocol)
      == offset_of!(STORAGE_PROPERTY_QUERY, AdditionalParameters)
  );
  assert!(align_of::<NvmeHealthLogQueryBuffer>() >= align_of::<STORAGE_PROPERTY_QUERY>());
  assert!(
    align_of::<NvmeHealthLogQueryBuffer>()
      >= align_of::<STORAGE_PROTOCOL_SPECIFIC_DATA>()
  );
  assert!(
    align_of::<NvmeHealthLogQueryBuffer>()
      >= align_of::<STORAGE_PROTOCOL_DATA_DESCRIPTOR>()
  );
  assert!(
    size_of::<NvmeHealthLogQueryBuffer>()
      >= size_of::<STORAGE_PROTOCOL_DATA_DESCRIPTOR>() + NVME_HEALTH_LOG_LEN
  );
};

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Win32DiskDriveForDeviceIo {
  #[serde(rename = "DeviceID")]
  device_id: Option<String>,
  model: Option<String>,
  serial_number: Option<String>,
  firmware_revision: Option<String>,
  size: Option<u64>,
  interface_type: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WindowsStorageDevice {
  pub(crate) device_path: String,
  pub(crate) model: Option<String>,
  pub(crate) serial_number: Option<String>,
  pub(crate) firmware_version: Option<String>,
  pub(crate) capacity_bytes: Option<u64>,
  pub(crate) interface_type: Option<String>,
}

pub(crate) fn get_smart_info(
  devices: &[WindowsStorageDevice],
) -> Result<Vec<SmartDiskInfo>, String> {
  collect_from_devices(devices, &DeviceIoControlNvmeReader)
}

pub(crate) fn enumerate_storage_devices() -> Vec<WindowsStorageDevice> {
  devices_or_fallback(enumerate_storage_devices_strict())
}

pub(crate) fn devices_or_fallback(
  devices: Result<Vec<WindowsStorageDevice>, String>,
) -> Vec<WindowsStorageDevice> {
  match devices {
    Ok(devices) if !devices.is_empty() => devices,
    Ok(_) => fallback_physical_drive_candidates(),
    Err(e) => {
      log_warn!(
        "Failed to enumerate disks before Windows DeviceIoControl collection",
        "providers::windows::device_io::enumerate_storage_devices",
        Some(e)
      );
      fallback_physical_drive_candidates()
    }
  }
}

pub(crate) fn enumerate_storage_devices_strict()
-> Result<Vec<WindowsStorageDevice>, String> {
  let mut devices = query_win32_disk_drives()?
    .into_iter()
    .filter_map(WindowsStorageDevice::from_win32_disk_drive)
    .collect::<Vec<_>>();

  devices.sort_by_key(|device| {
    !device
      .interface_type
      .as_deref()
      .map(|value| value.eq_ignore_ascii_case("nvme"))
      .unwrap_or(false)
  });

  Ok(devices)
}

impl WindowsStorageDevice {
  fn from_win32_disk_drive(disk: Win32DiskDriveForDeviceIo) -> Option<Self> {
    let device_path = trimmed(disk.device_id.as_deref())?;
    Some(Self {
      device_path,
      model: trimmed(disk.model.as_deref()),
      serial_number: trimmed(disk.serial_number.as_deref()),
      firmware_version: trimmed(disk.firmware_revision.as_deref()),
      capacity_bytes: disk.size,
      interface_type: trimmed(disk.interface_type.as_deref()),
    })
  }
}

fn fallback_physical_drive_candidates() -> Vec<WindowsStorageDevice> {
  (0..MAX_PHYSICAL_DRIVES)
    .map(|index| WindowsStorageDevice {
      device_path: format!(r"\\.\PhysicalDrive{index}"),
      model: None,
      serial_number: None,
      firmware_version: None,
      capacity_bytes: None,
      interface_type: None,
    })
    .collect()
}

pub(crate) fn nvme_health_log_to_smart_disk_info(
  device: &WindowsStorageDevice,
  raw: &[u8],
) -> Result<SmartDiskInfo, String> {
  if raw.len() < NVME_HEALTH_LOG_MIN_LEN {
    return Err(format!(
      "NVMe health log is too short: expected at least {NVME_HEALTH_LOG_MIN_LEN} bytes, got {}",
      raw.len()
    ));
  }

  let critical_warning = raw[0] as u64;
  let temperature_celsius = read_u16(raw, 1)
    .filter(|kelvin| *kelvin > 0)
    .and_then(|kelvin| i32::from(kelvin).checked_sub(273));
  let available_spare = raw[3] as u64;
  let available_spare_threshold = raw[4] as u64;
  let percentage_used = raw[5] as u64;
  let data_units_written = read_u128_as_u64(raw, 48);
  let power_cycles = read_u128_as_u64(raw, 112);
  let power_on_hours = read_u128_as_u64(raw, 128);
  let unsafe_shutdowns = read_u128_as_u64(raw, 144);
  let media_errors = read_u128_as_u64(raw, 160);
  let error_log_entries = read_u128_as_u64(raw, 176);

  Ok(SmartDiskInfo {
    device_name: device.device_path.clone(),
    device_type: Some("nvme".to_string()),
    protocol: Some("NVMe".to_string()),
    model_name: device.model.clone(),
    serial_number: device.serial_number.clone(),
    firmware_version: device.firmware_version.clone(),
    capacity_bytes: device.capacity_bytes,
    health_status: if critical_warning == 0 {
      SmartHealthStatus::Passed
    } else {
      SmartHealthStatus::Failed
    },
    temperature_celsius,
    power_on_hours,
    power_cycle_count: power_cycles,
    attributes: vec![
      nvme_attr("Critical Warning", critical_warning),
      nvme_temp_attr(temperature_celsius),
      nvme_attr("Available Spare", available_spare),
      nvme_attr("Available Spare Threshold", available_spare_threshold),
      nvme_attr("Percentage Used", percentage_used),
      nvme_attr_opt("Data Units Written", data_units_written),
      nvme_attr_opt("Power Cycles", power_cycles),
      nvme_attr_opt("Power-On Hours", power_on_hours),
      nvme_attr_opt("Unsafe Shutdowns", unsafe_shutdowns),
      nvme_attr_opt("Media Errors", media_errors),
      nvme_attr_opt("Error Information Log Entries", error_log_entries),
    ],
  })
}

pub(crate) trait NvmeHealthLogReader {
  fn read_nvme_health_log(&self, device_path: &str) -> Result<Vec<u8>, String>;
}

pub(crate) struct DeviceIoControlNvmeReader;

impl NvmeHealthLogReader for DeviceIoControlNvmeReader {
  fn read_nvme_health_log(&self, device_path: &str) -> Result<Vec<u8>, String> {
    let handle = StorageHandle::open(device_path)?;
    query_nvme_health_log(handle.raw())
  }
}

fn collect_from_devices<R: NvmeHealthLogReader>(
  devices: &[WindowsStorageDevice],
  reader: &R,
) -> Result<Vec<SmartDiskInfo>, String> {
  let mut disks = Vec::new();
  let mut errors = Vec::new();

  for device in devices {
    match reader
      .read_nvme_health_log(&device.device_path)
      .and_then(|raw| nvme_health_log_to_smart_disk_info(device, &raw))
    {
      Ok(disk) => disks.push(disk),
      Err(e) => errors.push(format!("{}: {e}", device.device_path)),
    }
  }

  if disks.is_empty() {
    let detail = if errors.is_empty() {
      "no devices found".to_string()
    } else {
      errors.join("; ")
    };
    Err(format!(
      "Failed to collect Windows DeviceIoControl storage health info: {detail}"
    ))
  } else {
    if !errors.is_empty() {
      log_warn!(
        "Some Windows DeviceIoControl storage devices failed to collect",
        "providers::windows::device_io::collect_from_devices",
        Some(errors.join("; "))
      );
    }
    Ok(disks)
  }
}

/// The bus type and removable flag of a drive, or `None` when it does not answer.
pub(crate) fn device_descriptor(device_path: &str) -> Option<STORAGE_DEVICE_DESCRIPTOR> {
  let handle = StorageHandle::open(device_path).ok()?;
  query_device_descriptor(handle.raw()).ok()
}

/// Whether a Storage Health source is expected to read this drive. A drive
/// that does not answer the query counts as one, so an internal drive is not
/// skipped by mistake.
pub(crate) fn can_report_health(descriptor: Option<&STORAGE_DEVICE_DESCRIPTOR>) -> bool {
  descriptor.is_none_or(|descriptor| {
    descriptor.RemovableMedia == 0 && bus_can_report_health(descriptor.BusType)
  })
}

fn bus_can_report_health(bus_type: STORAGE_BUS_TYPE) -> bool {
  ![
    BusTypeUsb,
    BusTypeSd,
    BusTypeMmc,
    BusTypeiScsi,
    BusTypeVirtual,
    BusTypeFileBackedVirtual,
    BusTypeSpaces,
  ]
  .contains(&bus_type)
}

fn query_device_descriptor(handle: HANDLE) -> Result<STORAGE_DEVICE_DESCRIPTOR, String> {
  let query = STORAGE_PROPERTY_QUERY {
    PropertyId: StorageDeviceProperty,
    QueryType: PropertyStandardQuery,
    AdditionalParameters: [0],
  };
  // The strings that follow the fixed part are cut off; only the bus type and
  // the removable flag are needed.
  let mut descriptor = STORAGE_DEVICE_DESCRIPTOR::default();
  let mut bytes_returned = 0_u32;
  // SAFETY: both pointers name live values of the sizes passed with them.
  unsafe {
    DeviceIoControl(
      handle,
      IOCTL_STORAGE_QUERY_PROPERTY,
      Some((&raw const query).cast::<c_void>()),
      size_of::<STORAGE_PROPERTY_QUERY>() as u32,
      Some((&raw mut descriptor).cast::<c_void>()),
      size_of::<STORAGE_DEVICE_DESCRIPTOR>() as u32,
      Some(&mut bytes_returned),
      None,
    )
  }
  .map_err(|e| format!("DeviceIoControl device descriptor query failed: {e:?}"))?;

  if (bytes_returned as usize)
    < offset_of!(STORAGE_DEVICE_DESCRIPTOR, RawPropertiesLength)
  {
    return Err(format!(
      "DeviceIoControl device descriptor is too short: {bytes_returned} bytes"
    ));
  }
  Ok(descriptor)
}

struct StorageHandle(HANDLE);

impl StorageHandle {
  fn open(device_path: &str) -> Result<Self, String> {
    let wide_path = wide_null(device_path);
    let handle = unsafe {
      CreateFileW(
        PCWSTR(wide_path.as_ptr()),
        0,
        FILE_SHARE_READ | FILE_SHARE_WRITE,
        None,
        OPEN_EXISTING,
        FILE_ATTRIBUTE_NORMAL,
        None,
      )
    }
    .map_err(|e| format!("Failed to open {device_path}: {e:?}"))?;

    if handle.is_invalid() {
      Err(format!("Failed to open {device_path}: invalid handle"))
    } else {
      Ok(Self(handle))
    }
  }

  fn raw(&self) -> HANDLE {
    self.0
  }
}

impl Drop for StorageHandle {
  fn drop(&mut self) {
    let _ = unsafe { CloseHandle(self.0) };
  }
}

fn query_nvme_health_log(handle: HANDLE) -> Result<Vec<u8>, String> {
  let protocol_data_offset = size_of::<STORAGE_PROTOCOL_SPECIFIC_DATA>();
  let buffer_len = size_of::<NvmeHealthLogQueryBuffer>();
  // Zero-initialize the entire `#[repr(C)]` struct so every byte (including
  // any struct padding) is initialized before viewing the output as `&[u8]`.
  let mut buffer: NvmeHealthLogQueryBuffer = unsafe { std::mem::zeroed() };
  buffer.property_id = StorageDeviceProtocolSpecificProperty.0;
  buffer.query_type = PropertyStandardQuery.0;
  buffer.protocol = STORAGE_PROTOCOL_SPECIFIC_DATA {
    ProtocolType: ProtocolTypeNvme,
    DataType: NVMeDataTypeLogPage.0 as u32,
    ProtocolDataRequestValue: NVME_HEALTH_INFO_LOG_PAGE,
    ProtocolDataRequestSubValue: 0,
    ProtocolDataOffset: protocol_data_offset as u32,
    ProtocolDataLength: NVME_HEALTH_LOG_LEN as u32,
    FixedProtocolReturnData: 0,
    ProtocolDataRequestSubValue2: 0,
    ProtocolDataRequestSubValue3: 0,
    ProtocolDataRequestSubValue4: 0,
  };

  let mut bytes_returned = 0_u32;
  let buffer_ptr = (&mut buffer as *mut NvmeHealthLogQueryBuffer).cast::<c_void>();
  unsafe {
    DeviceIoControl(
      handle,
      IOCTL_STORAGE_QUERY_PROPERTY,
      Some(buffer_ptr.cast_const()),
      buffer_len as u32,
      Some(buffer_ptr),
      buffer_len as u32,
      Some(&mut bytes_returned),
      None,
    )
  }
  .map_err(|e| format!("DeviceIoControl NVMe health log query failed: {e:?}"))?;

  let raw_bytes = unsafe {
    std::slice::from_raw_parts(
      (&buffer as *const NvmeHealthLogQueryBuffer).cast::<u8>(),
      buffer_len,
    )
  };
  extract_nvme_health_log(raw_bytes, bytes_returned)
}

fn extract_nvme_health_log(
  buffer: &[u8],
  bytes_returned: u32,
) -> Result<Vec<u8>, String> {
  let descriptor_len = size_of::<STORAGE_PROTOCOL_DATA_DESCRIPTOR>();
  let returned_len = bytes_returned as usize;
  if returned_len < descriptor_len || returned_len > buffer.len() {
    return Err(format!(
      "DeviceIoControl NVMe health log query returned invalid byte count: {bytes_returned}"
    ));
  }
  let returned = &buffer[..returned_len];

  // Per the IOCTL_STORAGE_QUERY_PROPERTY protocol query contract, the storage
  // stack reports both Version and Size as sizeof(STORAGE_PROTOCOL_DATA_DESCRIPTOR).
  let version = read_u32(returned, 0).unwrap_or_default();
  let size = read_u32(returned, 4).unwrap_or_default();
  if version as usize != descriptor_len || size as usize != descriptor_len {
    return Err(format!(
      "DeviceIoControl NVMe health log descriptor is invalid: version {version}, size {size}, expected {descriptor_len}"
    ));
  }

  let protocol_data_offset =
    read_u32(returned, PROTOCOL_DATA_OFFSET_FIELD).unwrap_or_default() as usize;
  let protocol_data_len =
    read_u32(returned, PROTOCOL_DATA_LENGTH_FIELD).unwrap_or_default() as usize;
  if protocol_data_offset < size_of::<STORAGE_PROTOCOL_SPECIFIC_DATA>() {
    return Err(format!(
      "DeviceIoControl NVMe health log descriptor has invalid data offset {protocol_data_offset}"
    ));
  }

  // ProtocolDataOffset is relative to the start of STORAGE_PROTOCOL_SPECIFIC_DATA.
  let data_offset = PROTOCOL_SPECIFIC_DATA_OFFSET
    .checked_add(protocol_data_offset)
    .ok_or_else(|| {
      format!(
        "DeviceIoControl NVMe health log descriptor offset overflow: {protocol_data_offset}"
      )
    })?;
  let data_len = protocol_data_len.min(NVME_HEALTH_LOG_LEN);
  let data_end = data_offset.checked_add(data_len).ok_or_else(|| {
    format!(
      "DeviceIoControl NVMe health log data range overflow: offset {data_offset}, length {data_len}"
    )
  })?;
  let data = returned.get(data_offset..data_end).ok_or_else(|| {
    format!(
      "DeviceIoControl NVMe health log data is out of range: offset {data_offset}, length {data_len}, returned {returned_len}"
    )
  })?;

  Ok(data.to_vec())
}

fn nvme_attr(name: &str, value: u64) -> SmartAttribute {
  nvme_attr_opt(name, Some(value))
}

fn nvme_temp_attr(temperature_celsius: Option<i32>) -> SmartAttribute {
  SmartAttribute {
    id: None,
    name: "Temperature".to_string(),
    current: temperature_celsius.and_then(|value| u64::try_from(value).ok()),
    worst: None,
    threshold: None,
    raw_value: temperature_celsius.map(|value| value.to_string()),
    when_failed: None,
  }
}

fn nvme_attr_opt(name: &str, value: Option<u64>) -> SmartAttribute {
  SmartAttribute {
    id: None,
    name: name.to_string(),
    current: value,
    worst: None,
    threshold: None,
    raw_value: value.map(|v| v.to_string()),
    when_failed: None,
  }
}

fn read_u16(raw: &[u8], offset: usize) -> Option<u16> {
  let bytes: [u8; 2] = raw.get(offset..offset + 2)?.try_into().ok()?;
  Some(u16::from_le_bytes(bytes))
}

fn read_u32(raw: &[u8], offset: usize) -> Option<u32> {
  let bytes: [u8; 4] = raw.get(offset..offset + 4)?.try_into().ok()?;
  Some(u32::from_le_bytes(bytes))
}

fn read_u128_as_u64(raw: &[u8], offset: usize) -> Option<u64> {
  let bytes: [u8; 16] = raw.get(offset..offset + 16)?.try_into().ok()?;
  u64::try_from(u128::from_le_bytes(bytes)).ok()
}

fn query_win32_disk_drives() -> Result<Vec<Win32DiskDriveForDeviceIo>, String> {
  wmi_query_in_namespace(
    "ROOT\\CIMV2",
    "SELECT DeviceID, Model, SerialNumber, FirmwareRevision, Size, InterfaceType FROM Win32_DiskDrive",
  )
}

fn trimmed(value: Option<&str>) -> Option<String> {
  value
    .map(str::trim)
    .filter(|value| !value.is_empty())
    .map(ToOwned::to_owned)
}

fn wide_null(value: &str) -> Vec<u16> {
  value.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::collections::HashMap;

  struct FakeReader {
    logs: HashMap<String, Result<Vec<u8>, String>>,
  }

  impl NvmeHealthLogReader for FakeReader {
    fn read_nvme_health_log(&self, device_path: &str) -> Result<Vec<u8>, String> {
      self
        .logs
        .get(device_path)
        .cloned()
        .unwrap_or_else(|| Err("missing fake log".to_string()))
    }
  }

  fn descriptor_buffer(
    version: u32,
    size: u32,
    data_offset: u32,
    data_len: u32,
    payload: &[u8],
  ) -> Vec<u8> {
    let mut buffer = vec![
      0_u8;
      PROTOCOL_SPECIFIC_DATA_OFFSET
        + (data_offset as usize)
          .max(size_of::<STORAGE_PROTOCOL_SPECIFIC_DATA>())
        + payload.len()
    ];
    buffer[0..4].copy_from_slice(&version.to_le_bytes());
    buffer[4..8].copy_from_slice(&size.to_le_bytes());
    buffer[PROTOCOL_DATA_OFFSET_FIELD..PROTOCOL_DATA_OFFSET_FIELD + 4]
      .copy_from_slice(&data_offset.to_le_bytes());
    buffer[PROTOCOL_DATA_LENGTH_FIELD..PROTOCOL_DATA_LENGTH_FIELD + 4]
      .copy_from_slice(&data_len.to_le_bytes());
    let start = PROTOCOL_SPECIFIC_DATA_OFFSET + data_offset as usize;
    buffer[start..start + payload.len()].copy_from_slice(payload);
    buffer
  }

  #[test]
  fn extracts_health_log_from_descriptor_with_driver_reported_version() {
    // Real Windows drivers report Version and Size as
    // sizeof(STORAGE_PROTOCOL_DATA_DESCRIPTOR), not STORAGE_PROTOCOL_STRUCTURE_VERSION.
    let payload = vec![0xAB_u8; NVME_HEALTH_LOG_LEN];
    let descriptor_len = size_of::<STORAGE_PROTOCOL_DATA_DESCRIPTOR>() as u32;
    let buffer = descriptor_buffer(
      descriptor_len,
      descriptor_len,
      size_of::<STORAGE_PROTOCOL_SPECIFIC_DATA>() as u32,
      NVME_HEALTH_LOG_LEN as u32,
      &payload,
    );

    let log = extract_nvme_health_log(&buffer, buffer.len() as u32)
      .expect("driver-reported descriptor version should be accepted");

    assert_eq!(log, payload);
  }

  #[test]
  fn rejects_descriptor_with_unexpected_version() {
    let payload = vec![0_u8; NVME_HEALTH_LOG_LEN];
    let buffer = descriptor_buffer(
      1,
      1,
      size_of::<STORAGE_PROTOCOL_SPECIFIC_DATA>() as u32,
      NVME_HEALTH_LOG_LEN as u32,
      &payload,
    );

    let error = extract_nvme_health_log(&buffer, buffer.len() as u32)
      .expect_err("unexpected descriptor version should be rejected");

    assert!(error.contains("descriptor"));
  }

  #[test]
  fn parses_nvme_health_log_into_existing_smart_fields() {
    let device = WindowsStorageDevice {
      device_path: r"\\.\PhysicalDrive0".to_string(),
      model: Some("Example NVMe".to_string()),
      serial_number: Some("SERIAL123".to_string()),
      firmware_version: Some("1.0".to_string()),
      capacity_bytes: Some(1_000_204_886_016),
      interface_type: Some("NVMe".to_string()),
    };
    let mut raw = vec![0_u8; 512];
    raw[1..3].copy_from_slice(&315_u16.to_le_bytes());
    raw[3] = 97;
    raw[4] = 10;
    raw[5] = 8;
    raw[48..64].copy_from_slice(&140_000_u128.to_le_bytes());
    raw[112..128].copy_from_slice(&55_u128.to_le_bytes());
    raw[128..144].copy_from_slice(&3_200_u128.to_le_bytes());
    raw[144..160].copy_from_slice(&2_u128.to_le_bytes());
    raw[160..176].copy_from_slice(&1_u128.to_le_bytes());
    raw[176..192].copy_from_slice(&7_u128.to_le_bytes());

    let disk = nvme_health_log_to_smart_disk_info(&device, &raw)
      .expect("NVMe health log should parse");

    assert_eq!(disk.device_name, r"\\.\PhysicalDrive0");
    assert_eq!(disk.device_type.as_deref(), Some("nvme"));
    assert_eq!(disk.protocol.as_deref(), Some("NVMe"));
    assert_eq!(disk.model_name.as_deref(), Some("Example NVMe"));
    assert_eq!(disk.serial_number.as_deref(), Some("SERIAL123"));
    assert_eq!(disk.firmware_version.as_deref(), Some("1.0"));
    assert_eq!(disk.capacity_bytes, Some(1_000_204_886_016));
    assert_eq!(disk.health_status, SmartHealthStatus::Passed);
    assert_eq!(disk.temperature_celsius, Some(42));
    assert_eq!(disk.power_on_hours, Some(3_200));
    assert!(disk.attributes.iter().any(
      |attr| attr.name == "Available Spare" && attr.raw_value.as_deref() == Some("97")
    ));
    assert!(disk.attributes.iter().any(
      |attr| attr.name == "Percentage Used" && attr.raw_value.as_deref() == Some("8")
    ));
    assert!(
      disk
        .attributes
        .iter()
        .any(|attr| attr.name == "Media Errors" && attr.raw_value.as_deref() == Some("1"))
    );
    assert!(disk.attributes.iter().any(
      |attr| attr.name == "Unsafe Shutdowns" && attr.raw_value.as_deref() == Some("2")
    ));
    assert!(
      disk
        .attributes
        .iter()
        .any(|attr| attr.name == "Data Units Written"
          && attr.raw_value.as_deref() == Some("140000"))
    );
  }

  #[test]
  fn only_drives_on_an_internal_bus_are_expected_to_report_health() {
    use windows::Win32::Storage::FileSystem::{
      BusTypeAta, BusTypeNvme, BusTypeRAID, BusTypeSata,
    };

    for bus in [BusTypeAta, BusTypeSata, BusTypeNvme, BusTypeRAID] {
      assert!(bus_can_report_health(bus), "{bus:?}");
    }
    for bus in [BusTypeUsb, BusTypeSd, BusTypeVirtual, BusTypeSpaces] {
      assert!(!bus_can_report_health(bus), "{bus:?}");
    }
  }

  #[test]
  fn returns_successful_devices_when_one_device_io_read_fails() {
    let mut raw = vec![0_u8; 512];
    raw[1..3].copy_from_slice(&300_u16.to_le_bytes());

    let devices = vec![
      WindowsStorageDevice {
        device_path: r"\\.\PhysicalDrive0".to_string(),
        model: Some("Healthy NVMe".to_string()),
        serial_number: Some("GOOD".to_string()),
        firmware_version: None,
        capacity_bytes: None,
        interface_type: Some("NVMe".to_string()),
      },
      WindowsStorageDevice {
        device_path: r"\\.\PhysicalDrive1".to_string(),
        model: Some("Blocked NVMe".to_string()),
        serial_number: Some("BAD".to_string()),
        firmware_version: None,
        capacity_bytes: None,
        interface_type: Some("NVMe".to_string()),
      },
    ];
    let reader = FakeReader {
      logs: HashMap::from([
        (r"\\.\PhysicalDrive0".to_string(), Ok(raw)),
        (
          r"\\.\PhysicalDrive1".to_string(),
          Err("access denied".to_string()),
        ),
      ]),
    };

    let disks = collect_from_devices(&devices, &reader)
      .expect("partial success should be returned");

    assert_eq!(disks.len(), 1);
    assert_eq!(disks[0].device_name, r"\\.\PhysicalDrive0");
    assert_eq!(disks[0].model_name.as_deref(), Some("Healthy NVMe"));
  }

  #[test]
  fn rejects_health_log_extending_past_bytes_returned() {
    let payload = vec![0xAB_u8; NVME_HEALTH_LOG_LEN];
    let descriptor_len = size_of::<STORAGE_PROTOCOL_DATA_DESCRIPTOR>() as u32;
    let buffer = descriptor_buffer(
      descriptor_len,
      descriptor_len,
      size_of::<STORAGE_PROTOCOL_SPECIFIC_DATA>() as u32,
      NVME_HEALTH_LOG_LEN as u32,
      &payload,
    );

    let short_bytes_returned = (buffer.len() - 64) as u32;
    let error = extract_nvme_health_log(&buffer, short_bytes_returned)
      .expect_err("payload extending beyond bytes_returned must be rejected");

    assert!(error.contains("out of range"));
  }

  #[test]
  fn rejects_health_log_with_overflowing_protocol_data_offset() {
    let descriptor_len = size_of::<STORAGE_PROTOCOL_DATA_DESCRIPTOR>() as u32;
    let mut buffer = vec![0_u8; size_of::<STORAGE_PROTOCOL_DATA_DESCRIPTOR>() + 64];
    buffer[0..4].copy_from_slice(&descriptor_len.to_le_bytes());
    buffer[4..8].copy_from_slice(&descriptor_len.to_le_bytes());
    buffer[PROTOCOL_DATA_OFFSET_FIELD..PROTOCOL_DATA_OFFSET_FIELD + 4]
      .copy_from_slice(&u32::MAX.to_le_bytes());
    buffer[PROTOCOL_DATA_LENGTH_FIELD..PROTOCOL_DATA_LENGTH_FIELD + 4]
      .copy_from_slice(&(NVME_HEALTH_LOG_LEN as u32).to_le_bytes());

    let error = extract_nvme_health_log(&buffer, buffer.len() as u32)
      .expect_err("overflowing data offset must be rejected");

    assert!(error.contains("out of range") || error.contains("overflow"));
  }

  #[test]
  fn preserves_missing_and_negative_temperatures_without_fabricating_zero_or_wrapping() {
    let device = WindowsStorageDevice {
      device_path: r"\\.\PhysicalDrive0".to_string(),
      model: None,
      serial_number: None,
      firmware_version: None,
      capacity_bytes: None,
      interface_type: Some("NVMe".to_string()),
    };

    // Missing temperature (0 K in NVMe SMART log) must not become 0 °C.
    let raw_missing = vec![0_u8; 512];
    let missing_disk = nvme_health_log_to_smart_disk_info(&device, &raw_missing)
      .expect("missing temperature log should parse");
    assert_eq!(missing_disk.temperature_celsius, None);
    let missing_temp_attr = missing_disk
      .attributes
      .iter()
      .find(|attr| attr.name == "Temperature")
      .expect("Temperature attribute should exist");
    assert_eq!(missing_temp_attr.current, None);
    assert_eq!(missing_temp_attr.raw_value, None);

    // Sub-zero temperature (268 K = -5 °C) must not wrap to u64::MAX - 4.
    let mut raw_subzero = vec![0_u8; 512];
    raw_subzero[1..3].copy_from_slice(&268_u16.to_le_bytes());
    let subzero_disk = nvme_health_log_to_smart_disk_info(&device, &raw_subzero)
      .expect("sub-zero temperature log should parse");
    assert_eq!(subzero_disk.temperature_celsius, Some(-5));
    let subzero_temp_attr = subzero_disk
      .attributes
      .iter()
      .find(|attr| attr.name == "Temperature")
      .expect("Temperature attribute should exist");
    assert_eq!(subzero_temp_attr.current, None);
    assert_eq!(subzero_temp_attr.raw_value.as_deref(), Some("-5"));
  }
}
