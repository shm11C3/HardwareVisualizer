use super::device_io;
use super::wmi_provider::wmi_query_in_namespace;
use crate::log_warn;
use crate::models::UnreadDrive;
use crate::models::external_component_guidance::{
  SIGNAL_AVAILABLE_SPARE, SIGNAL_CURRENT_PENDING_SECTORS, SIGNAL_MEDIA_ERRORS,
  SIGNAL_OFFLINE_UNCORRECTABLE_SECTORS, SIGNAL_PERCENTAGE_USED,
  SIGNAL_REALLOCATED_SECTORS, SIGNAL_SMART_OVERALL_HEALTH, SIGNAL_TEMPERATURE,
  all_storage_health_signal_names,
};
use crate::models::hardware::{SmartAttribute, SmartDiskInfo, SmartHealthStatus};
use crate::models::{ExternalComponentGuidanceCandidate, SmartInfoCollectionOutcome};
use crate::providers::smartctl;
use serde::Deserialize;
use std::collections::HashMap;
use std::ptr;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct MsStorageDriverFailurePredictStatus {
  instance_name: String,
  predict_failure: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct MsStorageDriverFailurePredictData {
  instance_name: String,
  vendor_specific: Option<Vec<u8>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct MsStorageDriverFailurePredictThresholds {
  instance_name: String,
  vendor_specific: Option<Vec<u8>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Win32DiskDrive {
  #[serde(rename = "DeviceID")]
  device_id: Option<String>,
  #[serde(rename = "PNPDeviceID")]
  pnp_device_id: Option<String>,
  model: Option<String>,
  serial_number: Option<String>,
  firmware_revision: Option<String>,
  size: Option<u64>,
  interface_type: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct MsftPhysicalDisk {
  device_id: Option<String>,
  friendly_name: Option<String>,
  serial_number: Option<String>,
  firmware_version: Option<String>,
  size: Option<u64>,
  health_status: Option<u16>,
  bus_type: Option<u16>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct MsftStorageReliabilityCounter {
  device_id: Option<String>,
  temperature: Option<i64>,
  wear: Option<u64>,
  read_errors_total: Option<u64>,
  write_errors_total: Option<u64>,
}

pub fn get_smart_info() -> Result<Vec<SmartDiskInfo>, String> {
  get_smart_info_with_guidance().disks
}

pub fn get_smart_info_with_guidance() -> SmartInfoCollectionOutcome {
  let listed = device_io::enumerate_storage_devices_strict();
  let detected = listed
    .iter()
    .flatten()
    .map(|device| {
      let descriptor = device_io::device_descriptor(&device.device_path);
      DetectedDrive {
        device_path: device.device_path.clone(),
        model: device.model.clone(),
        serial_number: device.serial_number.clone(),
        bus_name: descriptor
          .and_then(|descriptor| u16::try_from(descriptor.BusType.0).ok())
          .map(bus_type_name),
        can_report_health: device_io::can_report_health(descriptor.as_ref()),
      }
    })
    .collect::<Vec<_>>();
  let devices = device_io::devices_or_fallback(listed);

  collect_with_fallbacks_with_guidance(
    &detected,
    || device_io::get_smart_info(&devices),
    query_wmi_smart_info,
    smartctl::collect_smart_info_from_scan,
    query_storage_management_cim_info,
  )
}

/// A drive Windows listed before the sources were asked.
struct DetectedDrive {
  device_path: String,
  model: Option<String>,
  serial_number: Option<String>,
  /// `None` when the drive did not answer the bus query.
  bus_name: Option<&'static str>,
  /// False for drives such as USB sticks and virtual disks. Leaving one unread
  /// does not run the slower sources.
  can_report_health: bool,
}

impl DetectedDrive {
  fn name(&self) -> String {
    let model = self.model.as_deref().map(str::trim);
    let model = model.filter(|model| !model.is_empty());
    model.unwrap_or(&self.device_path).to_string()
  }

  fn as_unread(&self) -> UnreadDrive {
    UnreadDrive {
      name: self.name(),
      protocol: self.bus_name.map(ToOwned::to_owned),
      serial_number: self.serial_number.clone(),
    }
  }
}

struct DriveCollection<'a> {
  /// Empty when Windows could not list the drives. The first source that
  /// returns a drive is then the only one used.
  detected: &'a [DetectedDrive],
  disks: Vec<SmartDiskInfo>,
  failures: Vec<String>,
}

impl DriveCollection<'_> {
  /// Asks `source` unless no drive is left to read, and returns why it gave
  /// nothing.
  ///
  /// Everything the first successful source reports is kept. A later source
  /// only fills a detected drive that is still unread, matched by physical
  /// drive path or by a serial number that one detected drive has. Any other
  /// entry could be a drive that is already listed, and would start a second
  /// history for it.
  fn ask(
    &mut self,
    label: &'static str,
    mut source: impl FnMut() -> Result<Vec<SmartDiskInfo>, String>,
  ) -> Option<String> {
    if self.is_complete() {
      return None;
    }

    match collect_from_source(label, &mut source) {
      Ok(disks) if self.disks.is_empty() => self.disks = disks,
      Ok(disks) => {
        for mut disk in disks {
          let Some(drive) = self
            .find_detected(&disk)
            .filter(|drive| self.is_unread(drive))
          else {
            continue;
          };
          // The history id is made from the protocol and the serial number.
          // Each source names the protocol of one drive differently, so take
          // both from Windows.
          if let Some(bus_name) = drive.bus_name {
            disk.protocol = Some(bus_name.to_string());
          }
          if drive.serial_number.is_some() {
            disk.serial_number.clone_from(&drive.serial_number);
          }
          self.disks.push(disk);
        }
      }
      Err(detail) => {
        self.failures.push(detail.clone());
        return Some(detail);
      }
    }
    None
  }

  fn is_complete(&self) -> bool {
    !self.disks.is_empty() && self.unread().is_empty()
  }

  /// Whether a disk that was read matches no detected drive. It may then be any of
  /// those that look unread.
  fn has_unmatched_disk(&self) -> bool {
    let mut disks = self.disks.iter();
    disks.any(|disk| self.find_detected(disk).is_none())
  }

  /// Empty when it cannot be told which drives are unread.
  fn unread(&self) -> Vec<&DetectedDrive> {
    if self.has_unmatched_disk() {
      return Vec::new();
    }
    self
      .detected
      .iter()
      .filter(|drive| self.is_unread(drive))
      .collect()
  }

  fn is_unread(&self, drive: &DetectedDrive) -> bool {
    drive.can_report_health
      && !self.disks.iter().any(|disk| {
        self
          .find_detected(disk)
          .is_some_and(|found| ptr::eq(found, drive))
      })
  }

  fn find_detected(&self, disk: &SmartDiskInfo) -> Option<&DetectedDrive> {
    if let Some(drive) = self
      .detected
      .iter()
      .find(|drive| drive.device_path.eq_ignore_ascii_case(&disk.device_name))
    {
      return Some(drive);
    }

    let serial = normalized_serial(disk.serial_number.as_deref())?;
    let mut matches = self.detected.iter().filter(|drive| {
      normalized_serial(drive.serial_number.as_deref()).as_ref() == Some(&serial)
    });
    matches.next().filter(|_| matches.next().is_none())
  }
}

#[cfg(test)]
fn collect_with_fallbacks<D, W, S, C>(
  mut device_io: D,
  mut wmi: W,
  mut smartctl: S,
  mut cim: C,
) -> Result<Vec<SmartDiskInfo>, String>
where
  D: FnMut() -> Result<Vec<SmartDiskInfo>, String>,
  W: FnMut() -> Result<Vec<SmartDiskInfo>, String>,
  S: FnMut() -> Result<Vec<SmartDiskInfo>, String>,
  C: FnMut() -> Result<Vec<SmartDiskInfo>, String>,
{
  collect_with_fallbacks_with_guidance(
    &[],
    &mut device_io,
    &mut wmi,
    &mut smartctl,
    &mut cim,
  )
  .disks
}

fn collect_with_fallbacks_with_guidance<D, W, S, C>(
  detected: &[DetectedDrive],
  device_io: D,
  wmi: W,
  smartctl: S,
  cim: C,
) -> SmartInfoCollectionOutcome
where
  D: FnMut() -> Result<Vec<SmartDiskInfo>, String>,
  W: FnMut() -> Result<Vec<SmartDiskInfo>, String>,
  S: FnMut() -> Result<Vec<SmartDiskInfo>, String>,
  C: FnMut() -> Result<Vec<SmartDiskInfo>, String>,
{
  let mut collection = DriveCollection {
    detected,
    disks: Vec::new(),
    failures: Vec::new(),
  };

  collection.ask("DeviceIoControl", device_io);
  collection.ask("Windows WMI", wmi);
  let smartctl_failure = collection.ask("smartctl", smartctl);
  let read_before_cim = collection.disks.len();
  collection.ask("Storage Management CIM", cim);

  if collection.disks.is_empty() {
    return SmartInfoCollectionOutcome {
      disks: Err(format!(
        "Failed to collect Windows storage health info: {}",
        collection.failures.join("; ")
      )),
      guidance_candidates: smartctl_failure
        .map(|detail| {
          ExternalComponentGuidanceCandidate::smartctl_storage_health(
            all_storage_health_signal_names(),
            None,
            detail,
          )
        })
        .into_iter()
        .collect(),
      unread_drives: collection
        .unread()
        .into_iter()
        .map(DetectedDrive::as_unread)
        .collect(),
      is_partial: true,
    };
  }

  let unread = collection.unread();
  let unread_drives = unread.iter().map(|drive| drive.as_unread()).collect();
  let unread = unread
    .into_iter()
    .map(|drive| drive.device_path.as_str())
    .collect::<Vec<_>>();
  if !unread.is_empty() {
    log_warn!(
      "Some detected drives have no Windows Storage Health reading",
      "providers::windows::smart::collect_with_fallbacks_with_guidance",
      Some(format!(
        "{}: {}",
        unread.join(", "),
        collection.failures.join("; ")
      ))
    );
  }

  let guidance_candidates = smartctl_failure
    .and_then(|detail| {
      smartctl_guidance(
        collection.disks[read_before_cim..]
          .iter()
          .map(missing_storage_health_signals)
          .chain(unread.iter().map(|_| {
            vec![
              SIGNAL_SMART_OVERALL_HEALTH.to_string(),
              SIGNAL_TEMPERATURE.to_string(),
            ]
          })),
        detail,
      )
    })
    .into_iter()
    .collect();

  let is_partial = collection.has_unmatched_disk();
  SmartInfoCollectionOutcome {
    disks: Ok(collection.disks),
    guidance_candidates,
    unread_drives,
    is_partial,
  }
}

fn collect_from_source(
  label: &'static str,
  source: &mut impl FnMut() -> Result<Vec<SmartDiskInfo>, String>,
) -> Result<Vec<SmartDiskInfo>, String> {
  match source() {
    Ok(disks) if !disks.is_empty() => Ok(disks),
    Ok(_) => {
      let detail = format!("{label} returned no SMART devices");
      log_warn!(
        "Windows Storage Health collection source returned no devices",
        "providers::windows::smart::collect_from_source",
        Some(detail.clone())
      );
      Err(detail)
    }
    Err(e) => {
      let detail = format!("{label} failed: {e}");
      log_warn!(
        "Windows Storage Health collection source failed",
        "providers::windows::smart::collect_from_source",
        Some(detail.clone())
      );
      Err(detail)
    }
  }
}

fn smartctl_guidance(
  missing_signals_by_drive: impl Iterator<Item = Vec<String>>,
  diagnostic_detail: String,
) -> Option<ExternalComponentGuidanceCandidate> {
  let mut missing_signals = Vec::new();
  let mut affected_device_count = 0_u32;

  for drive_missing in missing_signals_by_drive {
    if !drive_missing.is_empty() {
      affected_device_count += 1;
    }
    for signal in drive_missing {
      if !missing_signals.contains(&signal) {
        missing_signals.push(signal);
      }
    }
  }

  (!missing_signals.is_empty()).then(|| {
    ExternalComponentGuidanceCandidate::smartctl_storage_health(
      missing_signals,
      Some(affected_device_count),
      diagnostic_detail,
    )
  })
}

fn missing_storage_health_signals(disk: &SmartDiskInfo) -> Vec<String> {
  let mut missing = Vec::new();

  if matches!(disk.health_status, SmartHealthStatus::Unknown) {
    missing.push(SIGNAL_SMART_OVERALL_HEALTH.to_string());
  }
  if disk.temperature_celsius.is_none() {
    missing.push(SIGNAL_TEMPERATURE.to_string());
  }

  match storage_protocol_kind(disk) {
    StorageProtocolKind::Nvme => {
      push_if_attr_missing(
        disk,
        None,
        "Percentage Used",
        SIGNAL_PERCENTAGE_USED,
        &mut missing,
      );
      push_if_attr_missing(
        disk,
        None,
        "Available Spare",
        SIGNAL_AVAILABLE_SPARE,
        &mut missing,
      );
      push_if_attr_missing(
        disk,
        None,
        "Media Errors",
        SIGNAL_MEDIA_ERRORS,
        &mut missing,
      );
    }
    StorageProtocolKind::Ata => {
      push_if_attr_missing(
        disk,
        Some(5),
        "Reallocated Sector Count",
        SIGNAL_REALLOCATED_SECTORS,
        &mut missing,
      );
      push_if_attr_missing(
        disk,
        Some(197),
        "Current Pending Sector Count",
        SIGNAL_CURRENT_PENDING_SECTORS,
        &mut missing,
      );
      push_if_attr_missing(
        disk,
        Some(198),
        "Offline Uncorrectable Sector Count",
        SIGNAL_OFFLINE_UNCORRECTABLE_SECTORS,
        &mut missing,
      );
    }
    StorageProtocolKind::Unknown => {}
  }

  missing
}

enum StorageProtocolKind {
  Ata,
  Nvme,
  Unknown,
}

fn storage_protocol_kind(disk: &SmartDiskInfo) -> StorageProtocolKind {
  let value = disk
    .protocol
    .as_deref()
    .or(disk.device_type.as_deref())
    .unwrap_or_default()
    .to_ascii_lowercase();

  if value.contains("nvme") {
    StorageProtocolKind::Nvme
  } else if value.contains("ata") || value.contains("sata") || value.contains("sat") {
    StorageProtocolKind::Ata
  } else {
    StorageProtocolKind::Unknown
  }
}

fn push_if_attr_missing(
  disk: &SmartDiskInfo,
  id: Option<u32>,
  name: &str,
  signal: &str,
  missing: &mut Vec<String>,
) {
  if !has_attr_value(disk, id, name) {
    missing.push(signal.to_string());
  }
}

fn has_attr_value(disk: &SmartDiskInfo, id: Option<u32>, name: &str) -> bool {
  disk.attributes.iter().any(|attr| {
    let matches = match id {
      Some(id) => attr.id == Some(id),
      None => attr.name.eq_ignore_ascii_case(name),
    };
    matches && (attr.raw_value.is_some() || attr.current.is_some())
  })
}

fn query_wmi_smart_info() -> Result<Vec<SmartDiskInfo>, String> {
  let statuses: Vec<MsStorageDriverFailurePredictStatus> = wmi_query_in_namespace(
    "ROOT\\WMI",
    "SELECT InstanceName, PredictFailure FROM MSStorageDriver_FailurePredictStatus",
  )?;

  let data_by_instance: HashMap<String, Vec<u8>> =
    wmi_query_in_namespace::<MsStorageDriverFailurePredictData>(
      "ROOT\\WMI",
      "SELECT InstanceName, VendorSpecific FROM MSStorageDriver_FailurePredictData",
    )
    .unwrap_or_default()
    .into_iter()
    .filter_map(|item| item.vendor_specific.map(|data| (item.instance_name, data)))
    .collect();

  let thresholds_by_instance: HashMap<String, Vec<u8>> =
    wmi_query_in_namespace::<MsStorageDriverFailurePredictThresholds>(
      "ROOT\\WMI",
      "SELECT InstanceName, VendorSpecific FROM MSStorageDriver_FailurePredictThresholds",
    )
    .unwrap_or_default()
    .into_iter()
    .filter_map(|item| item.vendor_specific.map(|data| (item.instance_name, data)))
    .collect();

  let disk_drives: Vec<Win32DiskDrive> = wmi_query_in_namespace(
    "ROOT\\CIMV2",
    "SELECT DeviceID, PNPDeviceID, Model, SerialNumber, FirmwareRevision, Size, InterfaceType FROM Win32_DiskDrive",
  )
  .unwrap_or_default();

  Ok(
    statuses
      .into_iter()
      .map(|status| {
        let attributes = data_by_instance
          .get(&status.instance_name)
          .map(|data| {
            parse_vendor_specific_attributes(
              data,
              thresholds_by_instance
                .get(&status.instance_name)
                .map(Vec::as_slice),
            )
          })
          .unwrap_or_default();

        let disk_drive = find_disk_drive(&status.instance_name, &disk_drives);

        SmartDiskInfo {
          device_name: disk_drive
            .and_then(|disk| trimmed(disk.device_id.as_deref()))
            .unwrap_or_else(|| status.instance_name.clone()),
          device_type: disk_drive
            .and_then(|disk| trimmed(disk.interface_type.as_deref())),
          protocol: disk_drive.and_then(|disk| trimmed(disk.interface_type.as_deref())),
          model_name: disk_drive.and_then(|disk| trimmed(disk.model.as_deref())),
          serial_number: disk_drive
            .and_then(|disk| trimmed(disk.serial_number.as_deref())),
          firmware_version: disk_drive
            .and_then(|disk| trimmed(disk.firmware_revision.as_deref())),
          capacity_bytes: disk_drive.and_then(|disk| disk.size),
          health_status: if status.predict_failure {
            SmartHealthStatus::Failed
          } else {
            SmartHealthStatus::Passed
          },
          temperature_celsius: temperature_from_attributes(&attributes),
          power_on_hours: raw_attribute_value(&attributes, 9),
          power_cycle_count: raw_attribute_value(&attributes, 12),
          attributes,
        }
      })
      .collect(),
  )
}

fn query_storage_management_cim_info() -> Result<Vec<SmartDiskInfo>, String> {
  let physical_disks: Vec<MsftPhysicalDisk> = wmi_query_in_namespace(
    "ROOT\\Microsoft\\Windows\\Storage",
    "SELECT * FROM MSFT_PhysicalDisk",
  )?;
  // MSFT_StorageReliabilityCounter often returns no rows without elevation;
  // continue with identity and health data only in that case.
  let reliability_counters: Vec<MsftStorageReliabilityCounter> = wmi_query_in_namespace(
    "ROOT\\Microsoft\\Windows\\Storage",
    "SELECT * FROM MSFT_StorageReliabilityCounter",
  )
  .unwrap_or_else(|e| {
    log_warn!(
      "Failed to query MSFT_StorageReliabilityCounter; continuing without reliability data",
      "providers::windows::smart::query_storage_management_cim_info",
      Some(e)
    );
    Vec::new()
  });
  let counters_by_device_id: HashMap<String, MsftStorageReliabilityCounter> =
    reliability_counters
      .into_iter()
      .filter_map(|counter| {
        let device_id = trimmed(counter.device_id.as_deref())?;
        Some((device_id, counter))
      })
      .collect();

  Ok(
    physical_disks
      .into_iter()
      .enumerate()
      .map(|(index, disk)| {
        let device_id = trimmed(disk.device_id.as_deref());
        let reliability = device_id
          .as_deref()
          .and_then(|id| counters_by_device_id.get(id));
        let temperature_celsius = reliability
          .and_then(|counter| counter.temperature)
          .and_then(|value| i32::try_from(value).ok());
        let wear = reliability.and_then(|counter| counter.wear);
        let media_errors = reliability.and_then(|counter| {
          match (counter.read_errors_total, counter.write_errors_total) {
            (Some(read), Some(write)) => read.checked_add(write),
            (Some(read), None) => Some(read),
            (None, Some(write)) => Some(write),
            (None, None) => None,
          }
        });
        let protocol = disk.bus_type.map(bus_type_name);

        SmartDiskInfo {
          device_name: trimmed(disk.friendly_name.as_deref())
            .or_else(|| device_id.clone())
            .unwrap_or_else(|| format!("MSFT_PhysicalDisk#{index}")),
          device_type: protocol.map(str::to_ascii_lowercase),
          protocol: protocol.map(ToOwned::to_owned),
          model_name: trimmed(disk.friendly_name.as_deref()),
          serial_number: trimmed(disk.serial_number.as_deref()),
          firmware_version: trimmed(disk.firmware_version.as_deref()),
          capacity_bytes: disk.size,
          health_status: cim_health_status(disk.health_status),
          temperature_celsius,
          power_on_hours: None,
          power_cycle_count: None,
          attributes: [
            wear.map(|value| cim_attr("Percentage Used", value)),
            media_errors.map(|value| cim_attr("Media Errors", value)),
          ]
          .into_iter()
          .flatten()
          .collect(),
        }
      })
      .collect(),
  )
}

fn cim_attr(name: &str, value: u64) -> SmartAttribute {
  SmartAttribute {
    id: None,
    name: name.to_string(),
    current: Some(value),
    worst: None,
    threshold: None,
    raw_value: Some(value.to_string()),
    when_failed: None,
  }
}

fn cim_health_status(value: Option<u16>) -> SmartHealthStatus {
  // MSFT_PhysicalDisk HealthStatus: 0 = Healthy, 1 = Warning, 2 = Unhealthy.
  match value {
    Some(0) => SmartHealthStatus::Passed,
    Some(1 | 2) => SmartHealthStatus::Failed,
    _ => SmartHealthStatus::Unknown,
  }
}

/// Names a bus type. MSFT_PhysicalDisk and STORAGE_BUS_TYPE share the values.
fn bus_type_name(value: u16) -> &'static str {
  match value {
    1 => "SCSI",
    2 => "ATAPI",
    3 => "ATA",
    4 => "IEEE1394",
    5 => "SSA",
    6 => "Fibre",
    7 => "USB",
    8 => "RAID",
    9 => "iSCSI",
    10 => "SAS",
    11 => "SATA",
    12 => "SD",
    13 => "MMC",
    14 => "Virtual",
    15 => "FileBackedVirtual",
    16 => "StorageSpaces",
    17 => "NVMe",
    18 => "SCM",
    19 => "UFS",
    _ => "Unknown",
  }
}

fn parse_vendor_specific_attributes(
  data: &[u8],
  thresholds: Option<&[u8]>,
) -> Vec<SmartAttribute> {
  let threshold_map = thresholds.map(parse_threshold_map).unwrap_or_default();
  let mut attributes = Vec::new();

  for index in 0..30 {
    let offset = 2 + index * 12;
    if offset + 12 > data.len() {
      break;
    }

    let id = data[offset] as u32;
    if id == 0 {
      continue;
    }

    let raw = raw_u48_le(&data[offset + 5..offset + 11]);

    attributes.push(SmartAttribute {
      id: Some(id),
      name: smartctl::ata_smart_attribute_name(id)
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| format!("SMART Attribute {id}")),
      current: Some(data[offset + 3] as u64),
      worst: Some(data[offset + 4] as u64),
      threshold: threshold_map.get(&id).copied(),
      raw_value: Some(raw.to_string()),
      when_failed: None,
    });
  }

  attributes
}

fn parse_threshold_map(data: &[u8]) -> HashMap<u32, u64> {
  let mut thresholds = HashMap::new();

  for index in 0..30 {
    let offset = 2 + index * 12;
    if offset + 2 > data.len() {
      break;
    }

    let id = data[offset] as u32;
    if id == 0 {
      continue;
    }

    thresholds.insert(id, data[offset + 1] as u64);
  }

  thresholds
}

fn raw_u48_le(bytes: &[u8]) -> u64 {
  bytes
    .iter()
    .take(6)
    .enumerate()
    .fold(0, |acc, (index, byte)| {
      acc | ((*byte as u64) << (index * 8))
    })
}

fn temperature_from_attributes(attributes: &[SmartAttribute]) -> Option<i32> {
  [194, 190].into_iter().find_map(|id| {
    let raw = raw_attribute_value(attributes, id)?;
    let celsius = (raw & 0xff) as i32;
    if (1..=255).contains(&celsius) {
      Some(celsius)
    } else {
      None
    }
  })
}

fn raw_attribute_value(attributes: &[SmartAttribute], id: u32) -> Option<u64> {
  attributes
    .iter()
    .find(|attr| attr.id == Some(id))
    .and_then(|attr| attr.raw_value.as_deref())
    .and_then(|raw| raw.parse::<u64>().ok())
}

fn find_disk_drive<'a>(
  instance_name: &str,
  disk_drives: &'a [Win32DiskDrive],
) -> Option<&'a Win32DiskDrive> {
  if disk_drives.len() == 1 {
    return disk_drives.first();
  }

  let normalized_instance = normalize_identifier(instance_name);

  disk_drives.iter().find(|disk| {
    disk
      .pnp_device_id
      .as_deref()
      .map(normalize_identifier)
      .filter(|id| !id.is_empty())
      .map(|id| normalized_instance.contains(&id) || id.contains(&normalized_instance))
      .unwrap_or(false)
      || disk
        .serial_number
        .as_deref()
        .map(normalize_identifier)
        .filter(|serial| !serial.is_empty())
        .map(|serial| normalized_instance.contains(&serial))
        .unwrap_or(false)
  })
}

fn normalize_identifier(value: &str) -> String {
  value
    .chars()
    .filter(|c| c.is_ascii_alphanumeric())
    .flat_map(char::to_uppercase)
    .collect()
}

fn normalized_serial(serial: Option<&str>) -> Option<String> {
  serial
    .map(normalize_identifier)
    .filter(|serial| !serial.is_empty())
}

fn trimmed(value: Option<&str>) -> Option<String> {
  value
    .map(str::trim)
    .filter(|value| !value.is_empty())
    .map(ToOwned::to_owned)
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::settings::STORAGE_HEALTH_IDENTITY_HASH_KEY_BYTES;
  use crate::storage_health::storage_device_id;
  use std::cell::RefCell;

  fn smart_disk(device_name: &str) -> SmartDiskInfo {
    SmartDiskInfo {
      device_name: device_name.to_string(),
      device_type: None,
      protocol: None,
      model_name: None,
      serial_number: None,
      firmware_version: None,
      capacity_bytes: None,
      health_status: SmartHealthStatus::Passed,
      temperature_celsius: None,
      power_on_hours: None,
      power_cycle_count: None,
      attributes: Vec::new(),
    }
  }

  #[test]
  fn device_io_success_prevents_later_windows_storage_health_fallbacks() {
    let calls = RefCell::new(Vec::new());

    let disks = collect_with_fallbacks(
      || {
        calls.borrow_mut().push("device_io");
        Ok(vec![smart_disk("device-io")])
      },
      || {
        calls.borrow_mut().push("wmi");
        Ok(vec![smart_disk("wmi")])
      },
      || {
        calls.borrow_mut().push("smartctl");
        Ok(vec![smart_disk("smartctl")])
      },
      || {
        calls.borrow_mut().push("cim");
        Ok(vec![smart_disk("cim")])
      },
    )
    .expect("DeviceIoControl source should win");

    assert_eq!(calls.into_inner(), vec!["device_io"]);
    assert_eq!(disks[0].device_name, "device-io");
  }

  #[test]
  fn storage_management_cim_is_used_after_device_io_wmi_and_smartctl_fail() {
    let calls = RefCell::new(Vec::new());

    let disks = collect_with_fallbacks(
      || {
        calls.borrow_mut().push("device_io");
        Err("unsupported".to_string())
      },
      || {
        calls.borrow_mut().push("wmi");
        Ok(Vec::new())
      },
      || {
        calls.borrow_mut().push("smartctl");
        Err("smartctl is not installed".to_string())
      },
      || {
        calls.borrow_mut().push("cim");
        Ok(vec![smart_disk("cim")])
      },
    )
    .expect("CIM should be the final fallback");

    assert_eq!(
      calls.into_inner(),
      vec!["device_io", "wmi", "smartctl", "cim"]
    );
    assert_eq!(disks[0].device_name, "cim");
  }

  #[test]
  fn guidance_candidate_is_returned_when_smartctl_fails_and_cim_lacks_health_signals() {
    let outcome = collect_with_fallbacks_with_guidance(
      &[],
      || Err("unsupported".to_string()),
      || Ok(Vec::new()),
      || Err("smartctl is not installed".to_string()),
      || Ok(vec![smart_disk("cim")]),
    );

    let disks = outcome.disks.expect("CIM should still be used as fallback");

    assert_eq!(disks[0].device_name, "cim");
    assert_eq!(outcome.guidance_candidates.len(), 1);
    assert_eq!(
      outcome.guidance_candidates[0].key,
      "smartctl:storage-health:v1"
    );
    assert_eq!(
      outcome.guidance_candidates[0].affected_device_count,
      Some(1)
    );
    assert!(
      outcome.guidance_candidates[0]
        .missing_signals
        .contains(&"temperature".to_string())
    );
  }

  #[test]
  fn guidance_candidate_is_not_returned_when_cim_covers_health_signals() {
    let mut disk = smart_disk("cim");
    disk.protocol = Some("NVMe".to_string());
    disk.temperature_celsius = Some(40);
    disk.attributes = vec![
      cim_attr("Percentage Used", 3),
      cim_attr("Available Spare", 98),
      cim_attr("Media Errors", 0),
    ];

    let outcome = collect_with_fallbacks_with_guidance(
      &[],
      || Err("unsupported".to_string()),
      || Ok(Vec::new()),
      || Err("Failed to execute smartctl: not found".to_string()),
      || Ok(vec![disk.clone()]),
    );

    assert!(outcome.disks.is_ok());
    assert!(outcome.guidance_candidates.is_empty());
  }

  // Synthetic drives. The shapes follow what each source reports: DeviceIoControl
  // and WMI name the physical drive path, smartctl a device node, and CIM the
  // model. The Windows serial of an NVMe drive differs from the one smartctl
  // reads.
  const NVME_SERIAL: &str = "0000_0000_0000_0001.";
  const NVME_SMARTCTL_SERIAL: &str = "NVMESERIAL";
  const SATA_SERIAL: &str = "SATASERIAL";
  const USB_SERIAL: &str = "USBSERIAL";

  fn detected(path: &str, serial: &str) -> DetectedDrive {
    DetectedDrive {
      device_path: path.to_string(),
      model: Some(format!("Drive {serial} ")),
      serial_number: Some(serial.to_string()),
      bus_name: None,
      can_report_health: true,
    }
  }

  fn nvme_drive() -> DetectedDrive {
    detected(r"\\.\PHYSICALDRIVE0", NVME_SERIAL)
  }

  fn sata_drive() -> DetectedDrive {
    DetectedDrive {
      bus_name: Some("SATA"),
      ..detected(r"\\.\PHYSICALDRIVE1", SATA_SERIAL)
    }
  }

  fn usb_drive() -> DetectedDrive {
    DetectedDrive {
      can_report_health: false,
      ..detected(r"\\.\PHYSICALDRIVE2", USB_SERIAL)
    }
  }

  fn reported(device_name: &str, serial: &str) -> SmartDiskInfo {
    SmartDiskInfo {
      serial_number: Some(serial.to_string()),
      ..smart_disk(device_name)
    }
  }

  fn nvme_from_device_io() -> SmartDiskInfo {
    reported(r"\\.\PHYSICALDRIVE0", NVME_SERIAL)
  }

  fn sata_from_wmi() -> SmartDiskInfo {
    reported(r"\\.\PHYSICALDRIVE1", SATA_SERIAL)
  }

  /// Runs the collection with one fixed answer per source, and returns the
  /// sources that were asked with the outcome.
  fn collect_answers(
    detected: &[DetectedDrive],
    [device_io, wmi, smartctl, cim]: [Result<Vec<SmartDiskInfo>, String>; 4],
  ) -> (Vec<&'static str>, SmartInfoCollectionOutcome) {
    let asked = RefCell::new(Vec::new());
    let answer = |name: &'static str, result: Result<Vec<SmartDiskInfo>, String>| {
      let asked = &asked;
      move || {
        asked.borrow_mut().push(name);
        result.clone()
      }
    };
    let outcome = collect_with_fallbacks_with_guidance(
      detected,
      answer("device_io", device_io),
      answer("wmi", wmi),
      answer("smartctl", smartctl),
      answer("cim", cim),
    );
    (asked.into_inner(), outcome)
  }

  fn device_names(outcome: &SmartInfoCollectionOutcome) -> Vec<&str> {
    outcome
      .disks
      .as_ref()
      .expect("some drives should be read")
      .iter()
      .map(|disk| disk.device_name.as_str())
      .collect()
  }

  fn unavailable() -> Result<Vec<SmartDiskInfo>, String> {
    Err("unavailable".to_string())
  }

  #[test]
  fn sata_drive_beside_nvme_is_read_by_the_next_source() {
    let (asked, outcome) = collect_answers(
      &[nvme_drive(), sata_drive()],
      [
        Ok(vec![nvme_from_device_io()]),
        Ok(vec![sata_from_wmi()]),
        unavailable(),
        unavailable(),
      ],
    );

    assert_eq!(asked, ["device_io", "wmi"]);
    assert_eq!(
      device_names(&outcome),
      [r"\\.\PHYSICALDRIVE0", r"\\.\PHYSICALDRIVE1"]
    );
    assert!(outcome.guidance_candidates.is_empty());
  }

  #[test]
  fn sata_only_pc_stops_at_the_source_that_reads_it() {
    let (asked, outcome) = collect_answers(
      &[sata_drive()],
      [
        unavailable(),
        Ok(vec![sata_from_wmi()]),
        unavailable(),
        unavailable(),
      ],
    );

    assert_eq!(asked, ["device_io", "wmi"]);
    assert_eq!(device_names(&outcome), [r"\\.\PHYSICALDRIVE1"]);
  }

  #[test]
  fn slower_sources_are_not_asked_when_only_drives_without_health_are_unread() {
    for drives in [vec![nvme_drive()], vec![nvme_drive(), usb_drive()]] {
      let (asked, outcome) = collect_answers(
        &drives,
        [
          Ok(vec![nvme_from_device_io()]),
          unavailable(),
          unavailable(),
          unavailable(),
        ],
      );

      assert_eq!(asked, ["device_io"]);
      assert_eq!(device_names(&outcome), [r"\\.\PHYSICALDRIVE0"]);
      assert!(outcome.guidance_candidates.is_empty());
    }
  }

  #[test]
  fn later_sources_add_only_the_unread_drive() {
    // CIM lists every drive again and pads the serial; the USB stick is not
    // one that was missing.
    let (asked, outcome) = collect_answers(
      &[nvme_drive(), sata_drive(), usb_drive()],
      [
        Ok(vec![nvme_from_device_io()]),
        unavailable(),
        unavailable(),
        Ok(vec![
          reported("Example NVMe", NVME_SERIAL),
          reported("Example SATA", &format!("  {SATA_SERIAL} ")),
          reported("Example USB", USB_SERIAL),
        ]),
      ],
    );

    assert_eq!(asked, ["device_io", "wmi", "smartctl", "cim"]);
    assert_eq!(
      device_names(&outcome),
      [r"\\.\PHYSICALDRIVE0", "Example SATA"]
    );
  }

  #[test]
  fn filled_drive_keeps_one_history_id_whichever_source_reads_it() {
    let nvme = Ok(vec![nvme_from_device_io()]);
    let sata = |device_name: &str, serial: &str, protocol: &str| {
      Ok(vec![SmartDiskInfo {
        protocol: Some(protocol.to_string()),
        ..reported(device_name, serial)
      }])
    };
    let answers = [
      [
        nvme.clone(),
        sata(r"\\.\PHYSICALDRIVE1", SATA_SERIAL, "IDE"),
        unavailable(),
        unavailable(),
      ],
      [
        nvme.clone(),
        unavailable(),
        sata("/dev/sdb", "SATA-SERIAL", "ATA"),
        unavailable(),
      ],
      [
        nvme,
        unavailable(),
        unavailable(),
        sata("Example SATA", SATA_SERIAL, "SATA"),
      ],
    ];

    let ids = answers.map(|answers| {
      let (_, outcome) = collect_answers(&[nvme_drive(), sata_drive()], answers);
      let disks = outcome.disks.expect("both drives should be read");
      assert_eq!(disks.len(), 2);
      storage_device_id(&disks[1], &[0x42; STORAGE_HEALTH_IDENTITY_HASH_KEY_BYTES])
    });

    assert_eq!(ids[0], ids[1]);
    assert_eq!(ids[1], ids[2]);
  }

  #[test]
  fn smartctl_entry_of_a_drive_already_read_is_not_listed_again() {
    let (asked, outcome) = collect_answers(
      &[nvme_drive(), sata_drive()],
      [
        Ok(vec![nvme_from_device_io()]),
        unavailable(),
        Ok(vec![
          reported("/dev/sda", NVME_SMARTCTL_SERIAL),
          reported("/dev/sdb", SATA_SERIAL),
        ]),
        unavailable(),
      ],
    );

    assert_eq!(asked, ["device_io", "wmi", "smartctl"]);
    assert_eq!(device_names(&outcome), [r"\\.\PHYSICALDRIVE0", "/dev/sdb"]);
  }

  #[test]
  fn collection_stops_when_a_listed_drive_matches_no_detected_drive() {
    // The first smartctl entry is the NVMe drive under another serial, so the
    // CIM entry of that drive would be a duplicate.
    let (asked, outcome) = collect_answers(
      &[nvme_drive(), sata_drive()],
      [
        unavailable(),
        unavailable(),
        Ok(vec![
          reported("/dev/sda", NVME_SMARTCTL_SERIAL),
          reported("/dev/sdb", SATA_SERIAL),
        ]),
        Ok(vec![reported("Example NVMe", NVME_SERIAL)]),
      ],
    );

    assert_eq!(asked, ["device_io", "wmi", "smartctl"]);
    assert_eq!(device_names(&outcome), ["/dev/sda", "/dev/sdb"]);
  }

  #[test]
  fn serial_number_shared_by_two_detected_drives_is_not_a_match() {
    let (_, outcome) = collect_answers(
      &[
        nvme_drive(),
        sata_drive(),
        detected(r"\\.\PHYSICALDRIVE3", SATA_SERIAL),
      ],
      [
        Ok(vec![nvme_from_device_io()]),
        unavailable(),
        unavailable(),
        Ok(vec![reported("Example SATA", SATA_SERIAL)]),
      ],
    );

    assert_eq!(device_names(&outcome), [r"\\.\PHYSICALDRIVE0"]);
  }

  #[test]
  fn drive_no_source_can_read_is_left_out_and_gets_smartctl_guidance() {
    let (asked, outcome) = collect_answers(
      &[nvme_drive(), sata_drive()],
      [
        Ok(vec![nvme_from_device_io()]),
        unavailable(),
        unavailable(),
        unavailable(),
      ],
    );

    assert_eq!(asked, ["device_io", "wmi", "smartctl", "cim"]);
    assert_eq!(device_names(&outcome), [r"\\.\PHYSICALDRIVE0"]);
    let [candidate] = outcome.guidance_candidates.as_slice() else {
      panic!("expected one guidance candidate");
    };
    assert_eq!(candidate.key, "smartctl:storage-health:v1");
    assert_eq!(candidate.affected_device_count, Some(1));
    assert_eq!(
      candidate.missing_signals,
      [SIGNAL_SMART_OVERALL_HEALTH, SIGNAL_TEMPERATURE]
    );
    assert_eq!(
      outcome.unread_drives,
      [UnreadDrive {
        name: "Drive SATASERIAL".to_string(),
        protocol: Some("SATA".to_string()),
        serial_number: Some("SATASERIAL".to_string()),
      }]
    );
    assert!(!outcome.is_partial);
  }

  #[test]
  fn every_drive_with_health_is_named_when_all_sources_fail() {
    let mut nameless = sata_drive();
    nameless.model = Some(" ".to_string());
    let (_, outcome) = collect_answers(
      &[nvme_drive(), nameless, usb_drive()],
      [unavailable(), unavailable(), unavailable(), unavailable()],
    );

    assert!(outcome.disks.is_err());
    let unread = outcome.unread_drives.iter();
    assert_eq!(
      unread.map(|drive| drive.name.as_str()).collect::<Vec<_>>(),
      ["Drive 0000_0000_0000_0001.", r"\\.\PHYSICALDRIVE1"]
    );
  }

  #[test]
  fn cim_entry_that_matches_no_detected_drive_is_not_also_counted_as_unread() {
    let mut disk = smart_disk("Example SATA");
    disk.temperature_celsius = Some(30);

    let (_, outcome) = collect_answers(
      &[sata_drive()],
      [unavailable(), unavailable(), unavailable(), Ok(vec![disk])],
    );

    assert_eq!(device_names(&outcome), ["Example SATA"]);
    assert!(outcome.guidance_candidates.is_empty());
    assert!(outcome.unread_drives.is_empty());
    // Another drive could be unread without being named.
    assert!(outcome.is_partial);
  }

  #[test]
  fn cim_health_status_maps_msft_physical_disk_values() {
    // MSFT_PhysicalDisk HealthStatus: 0 = Healthy, 1 = Warning, 2 = Unhealthy.
    assert_eq!(cim_health_status(Some(0)), SmartHealthStatus::Passed);
    assert_eq!(cim_health_status(Some(1)), SmartHealthStatus::Failed);
    assert_eq!(cim_health_status(Some(2)), SmartHealthStatus::Failed);
    assert_eq!(cim_health_status(Some(5)), SmartHealthStatus::Unknown);
    assert_eq!(cim_health_status(None), SmartHealthStatus::Unknown);
  }

  #[test]
  fn parses_vendor_specific_attributes() {
    let mut data = vec![0_u8; 362];
    let offset = 2;
    data[offset] = 9;
    data[offset + 3] = 99;
    data[offset + 4] = 98;
    data[offset + 5] = 0xd2;
    data[offset + 6] = 0x04;

    let mut thresholds = vec![0_u8; 362];
    thresholds[offset] = 9;
    thresholds[offset + 1] = 10;

    let attributes = parse_vendor_specific_attributes(&data, Some(&thresholds));

    assert_eq!(attributes.len(), 1);
    assert_eq!(attributes[0].id, Some(9));
    assert_eq!(attributes[0].name, "Power-On Hours");
    assert_eq!(attributes[0].current, Some(99));
    assert_eq!(attributes[0].worst, Some(98));
    assert_eq!(attributes[0].threshold, Some(10));
    assert_eq!(attributes[0].raw_value.as_deref(), Some("1234"));
  }

  #[test]
  fn extracts_temperature_low_byte() {
    let attributes = vec![SmartAttribute {
      id: Some(194),
      name: "Temperature Celsius".to_string(),
      current: Some(70),
      worst: Some(60),
      threshold: Some(0),
      raw_value: Some("33".to_string()),
      when_failed: None,
    }];

    assert_eq!(temperature_from_attributes(&attributes), Some(33));
  }
}
