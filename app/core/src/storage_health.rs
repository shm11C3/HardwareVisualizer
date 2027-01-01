//! Storage Health device and volume identity, SMART attribute values, and the
//! reasons a drive is not in a good state.
//!
//! Shared by Live Storage Health collection and the daily Storage Health
//! Record worker, so both key a device by the same identity and read a
//! SMART signal the same way.

use std::{fmt, str::FromStr};

use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;

use crate::models::UnreadDrive;
use crate::models::hardware::{
  SmartAttribute, SmartDiskInfo, StorageHealthStatus, StorageWarningLevel, VolumeCapacity,
};
use crate::settings::STORAGE_HEALTH_IDENTITY_HASH_KEY_BYTES;

const TEMPERATURE_WARNING_CELSIUS: f32 = 55.0;
const TEMPERATURE_CRITICAL_CELSIUS: f32 = 70.0;
const PERCENTAGE_USED_WARNING: f32 = 80.0;
const PERCENTAGE_USED_CRITICAL: f32 = 100.0;
const AVAILABLE_SPARE_WARNING_PERCENT: f32 = 20.0;
const AVAILABLE_SPARE_CRITICAL_PERCENT: f32 = 10.0;

/// Why a drive is not in a good state.
///
/// A Storage Health Record stores its reasons as the text of [`fmt::Display`],
/// and [`FromStr`] reads that text back, so that a display can say a reason in
/// the user's language and temperature unit. The texts are a storage format:
/// changing one makes the records written before unreadable, and 1.x shows them
/// as they are.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum StorageWarningReason {
  SmartFailed,
  /// In degrees Celsius.
  TemperatureCritical(f32),
  TemperatureElevated(f32),
  /// In percent, as the ones below.
  WearCritical(f32),
  WearHigh(f32),
  SpareCritical(f32),
  SpareLow(f32),
  ReallocatedSectors,
  PendingSectors,
  UncorrectableSectors,
  MediaErrors,
}

type WithValue = fn(f32) -> StorageWarningReason;

impl StorageWarningReason {
  const PLAIN: [(&str, Self); 5] = [
    ("SMART overall health check failed", Self::SmartFailed),
    ("Reallocated sectors are present", Self::ReallocatedSectors),
    ("Current pending sectors are present", Self::PendingSectors),
    (
      "Offline uncorrectable sectors are present",
      Self::UncorrectableSectors,
    ),
    ("NVMe media errors are present", Self::MediaErrors),
  ];
  /// What is before the value and after it.
  const WITH_VALUE: [(&str, &str, WithValue); 6] = [
    (
      "Temperature is critical (",
      "°C)",
      Self::TemperatureCritical,
    ),
    (
      "Temperature is elevated (",
      "°C)",
      Self::TemperatureElevated,
    ),
    (
      "NVMe percentage used is critical (",
      "%)",
      Self::WearCritical,
    ),
    ("NVMe percentage used is high (", "%)", Self::WearHigh),
    ("Available spare is critical (", "%)", Self::SpareCritical),
    ("Available spare is low (", "%)", Self::SpareLow),
  ];

  pub fn of_temperature(celsius: f32) -> Option<Self> {
    if celsius >= TEMPERATURE_CRITICAL_CELSIUS {
      Some(Self::TemperatureCritical(celsius))
    } else if celsius >= TEMPERATURE_WARNING_CELSIUS {
      Some(Self::TemperatureElevated(celsius))
    } else {
      None
    }
  }

  pub fn of_percentage_used(percent: f32) -> Option<Self> {
    if percent >= PERCENTAGE_USED_CRITICAL {
      Some(Self::WearCritical(percent))
    } else if percent >= PERCENTAGE_USED_WARNING {
      Some(Self::WearHigh(percent))
    } else {
      None
    }
  }

  pub fn of_available_spare(percent: f32) -> Option<Self> {
    if percent <= AVAILABLE_SPARE_CRITICAL_PERCENT {
      Some(Self::SpareCritical(percent))
    } else if percent <= AVAILABLE_SPARE_WARNING_PERCENT {
      Some(Self::SpareLow(percent))
    } else {
      None
    }
  }

  pub fn is_temperature(self) -> bool {
    matches!(
      self,
      Self::TemperatureCritical(_) | Self::TemperatureElevated(_)
    )
  }

  pub fn level(self) -> StorageWarningLevel {
    match self {
      Self::SmartFailed
      | Self::TemperatureCritical(_)
      | Self::WearCritical(_)
      | Self::SpareCritical(_)
      | Self::PendingSectors
      | Self::UncorrectableSectors
      | Self::MediaErrors => StorageWarningLevel::Critical,
      Self::TemperatureElevated(_)
      | Self::WearHigh(_)
      | Self::SpareLow(_)
      | Self::ReallocatedSectors => StorageWarningLevel::Warning,
    }
  }

  fn value(self) -> Option<f32> {
    match self {
      Self::TemperatureCritical(value)
      | Self::TemperatureElevated(value)
      | Self::WearCritical(value)
      | Self::WearHigh(value)
      | Self::SpareCritical(value)
      | Self::SpareLow(value) => Some(value),
      Self::SmartFailed
      | Self::ReallocatedSectors
      | Self::PendingSectors
      | Self::UncorrectableSectors
      | Self::MediaErrors => None,
    }
  }
}

impl fmt::Display for StorageWarningReason {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    if let Some((text, _)) = Self::PLAIN.iter().find(|(_, reason)| reason == self) {
      return f.write_str(text);
    }
    let value = self.value().unwrap_or_default();
    let mut texts = Self::WITH_VALUE.iter();
    match texts.find(|(_, _, reason)| reason(value) == *self) {
      Some((before, after, _)) => write!(f, "{before}{value:.0}{after}"),
      None => Err(fmt::Error),
    }
  }
}

/// The text is not one that [`StorageWarningReason`] writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UnknownStorageWarning;

impl FromStr for StorageWarningReason {
  type Err = UnknownStorageWarning;

  fn from_str(text: &str) -> Result<Self, Self::Err> {
    let plain = Self::PLAIN.iter().find(|(known, _)| *known == text);
    plain
      .map(|(_, reason)| *reason)
      .or_else(|| {
        Self::WITH_VALUE.iter().find_map(|(before, after, reason)| {
          let value = text.strip_prefix(before)?.strip_suffix(after)?;
          value.parse().ok().map(*reason)
        })
      })
      .ok_or(UnknownStorageWarning)
  }
}

/// The worst of `base` and the levels of `reasons`.
pub fn worst_level(
  base: StorageWarningLevel,
  reasons: impl IntoIterator<Item = StorageWarningReason>,
) -> StorageWarningLevel {
  let rank = |level: &StorageWarningLevel| match level {
    StorageWarningLevel::None => 0,
    StorageWarningLevel::Unknown => 1,
    StorageWarningLevel::Warning => 2,
    StorageWarningLevel::Critical => 3,
  };
  reasons
    .into_iter()
    .map(StorageWarningReason::level)
    .fold(base, |worst, level| {
      if rank(&level) > rank(&worst) {
        level
      } else {
        worst
      }
    })
}

impl From<StorageWarningLevel> for StorageHealthStatus {
  fn from(level: StorageWarningLevel) -> Self {
    match level {
      StorageWarningLevel::None => Self::Good,
      StorageWarningLevel::Warning => Self::Warning,
      StorageWarningLevel::Critical => Self::Critical,
      StorageWarningLevel::Unknown => Self::Unknown,
    }
  }
}

/// The Storage Health device identity: `storage:hmac-sha256:v1:<64 hex>`,
/// keyed by the user's own identity hash key so a serial number never reaches
/// the database.
///
/// Public because it is the one value a test may not invent. The archive
/// backends join, upsert and order on this id, and a fixture that seeded a
/// short unprefixed string would certify a backend against an identity shape
/// production never produces - the failure mode
/// `.agents/skills/verify-identity-contracts/SKILL.md` exists to prevent. The
/// differential DuckDB fixture derives every device id through this function
/// for that reason.
pub fn storage_device_id(
  disk: &SmartDiskInfo,
  identity_hash_key: &[u8; STORAGE_HEALTH_IDENTITY_HASH_KEY_BYTES],
) -> String {
  if let Some(serial) = normalized_serial(disk) {
    return serial_device_id(disk_protocol(disk), serial, identity_hash_key);
  }
  let identity = format!(
    "{}:{}:{}:{:?}",
    disk_protocol(disk),
    disk.model_name.as_deref().unwrap_or("unknown"),
    disk.device_name,
    disk.capacity_bytes,
  );
  format!("storage:{}", hash_identifier(&identity, identity_hash_key))
}

/// Every [`storage_device_id`] that the drive can have in the records of the days on
/// which it could be read. There is one for each name that a source has for the
/// protocol: a SATA drive is `ATA` to smartctl, `IDE` to WMI and `SATA` to the bus
/// query of Windows. Empty when the system does not tell the serial number.
pub fn unread_drive_ids(
  drive: &UnreadDrive,
  identity_hash_key: &[u8; STORAGE_HEALTH_IDENTITY_HASH_KEY_BYTES],
) -> Vec<String> {
  const BY_OTHER_SOURCES: [&str; 4] = ["ATA", "IDE", "NVMe", "SCSI"];

  let serial = drive.serial_number.as_deref().unwrap_or_default().trim();
  if serial.is_empty() {
    return Vec::new();
  }
  let own = drive.protocol.as_deref();
  own
    .into_iter()
    .chain(
      BY_OTHER_SOURCES
        .into_iter()
        .filter(|name| own != Some(name)),
    )
    .map(|protocol| serial_device_id(protocol, serial, identity_hash_key))
    .collect()
}

fn serial_device_id(
  protocol: &str,
  serial: &str,
  identity_hash_key: &[u8; STORAGE_HEALTH_IDENTITY_HASH_KEY_BYTES],
) -> String {
  let identity = format!("{protocol}:{serial}");
  format!("storage:{}", hash_identifier(&identity, identity_hash_key))
}

/// The Volume Capacity identity: `volume:hmac-sha256:v1:<64 hex>`, keyed
/// like `storage_device_id` so a mount point never reaches the database as an
/// id.
///
/// The mount point, filesystem and total bytes make the identity. Total bytes
/// separates volumes of different sizes mounted at the same place, so a
/// resized volume starts a new history. Used space is not part of it. The
/// parts are quoted before hashing, so a separator inside a mount point cannot
/// make two different volumes hash alike.
pub fn volume_id(
  volume: &VolumeCapacity,
  identity_hash_key: &[u8; STORAGE_HEALTH_IDENTITY_HASH_KEY_BYTES],
) -> String {
  let identity = format!(
    "{:?}:{:?}:{}",
    volume.mount_point, volume.file_system, volume.total_bytes
  );

  format!("volume:{}", hash_identifier(&identity, identity_hash_key))
}

/// The keyed hash of the device's serial number, or `None` when the device
/// reports no non-blank serial.
pub fn storage_serial_hash(
  disk: &SmartDiskInfo,
  identity_hash_key: &[u8; STORAGE_HEALTH_IDENTITY_HASH_KEY_BYTES],
) -> Option<String> {
  normalized_serial(disk).map(|serial| hash_identifier(serial, identity_hash_key))
}

fn normalized_serial(disk: &SmartDiskInfo) -> Option<&str> {
  disk
    .serial_number
    .as_deref()
    .map(str::trim)
    .filter(|serial| !serial.is_empty())
}

fn disk_protocol(disk: &SmartDiskInfo) -> &str {
  disk
    .protocol
    .as_deref()
    .or(disk.device_type.as_deref())
    .unwrap_or("unknown")
}

fn hash_identifier(
  value: &str,
  identity_hash_key: &[u8; STORAGE_HEALTH_IDENTITY_HASH_KEY_BYTES],
) -> String {
  let mut mac = Hmac::<Sha256>::new_from_slice(identity_hash_key)
    .expect("HMAC-SHA-256 accepts any key length");
  mac.update(value.trim().as_bytes());
  let digest = mac.finalize().into_bytes();
  format!("hmac-sha256:v1:{}", hex_encode(&digest))
}

fn hex_encode(bytes: &[u8]) -> String {
  const HEX: &[u8; 16] = b"0123456789abcdef";
  let mut output = String::with_capacity(bytes.len() * 2);
  for byte in bytes {
    output.push(HEX[(byte >> 4) as usize] as char);
    output.push(HEX[(byte & 0x0f) as usize] as char);
  }
  output
}

/// The SMART attribute's raw value as an integer, falling back to its
/// normalized current value. With `id`, only the attribute with that id
/// matches; without it, the name matches case-insensitively.
pub fn attr_value_u64(disk: &SmartDiskInfo, id: Option<u32>, name: &str) -> Option<u64> {
  find_attr(disk, id, name).and_then(|attr| {
    attr
      .raw_value
      .as_deref()
      .and_then(parse_smart_u64)
      .or(attr.current)
  })
}

/// [`attr_value_u64`] for attributes read as a fractional value.
pub fn attr_value_f32(disk: &SmartDiskInfo, id: Option<u32>, name: &str) -> Option<f32> {
  find_attr(disk, id, name).and_then(|attr| {
    attr
      .raw_value
      .as_deref()
      .and_then(parse_smart_f32)
      .or_else(|| attr.current.map(|v| v as f32))
  })
}

fn find_attr<'a>(
  disk: &'a SmartDiskInfo,
  id: Option<u32>,
  name: &str,
) -> Option<&'a SmartAttribute> {
  match id {
    Some(id) => disk.attributes.iter().find(|attr| attr.id == Some(id)),
    None => disk
      .attributes
      .iter()
      .find(|attr| attr.name.eq_ignore_ascii_case(name)),
  }
}

fn parse_smart_u64(raw: &str) -> Option<u64> {
  raw.split_whitespace().next()?.parse::<u64>().ok()
}

fn parse_smart_f32(raw: &str) -> Option<f32> {
  raw.split_whitespace().next()?.parse::<f32>().ok()
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::models::hardware::SmartHealthStatus;

  const TEST_IDENTITY_HASH_KEY: [u8; STORAGE_HEALTH_IDENTITY_HASH_KEY_BYTES] = [0x42; 32];

  fn disk(attributes: Vec<SmartAttribute>) -> SmartDiskInfo {
    SmartDiskInfo {
      device_name: "/dev/sda".to_string(),
      device_type: Some("sat".to_string()),
      protocol: Some("ATA".to_string()),
      model_name: Some("Example SSD".to_string()),
      serial_number: Some("SERIAL123".to_string()),
      firmware_version: None,
      capacity_bytes: Some(512_110_190_592),
      health_status: SmartHealthStatus::Passed,
      temperature_celsius: Some(40),
      power_on_hours: Some(100),
      power_cycle_count: Some(10),
      attributes,
    }
  }

  fn attr(id: Option<u32>, name: &str, raw: &str) -> SmartAttribute {
    SmartAttribute {
      id,
      name: name.to_string(),
      current: None,
      worst: None,
      threshold: None,
      raw_value: Some(raw.to_string()),
      when_failed: None,
    }
  }

  fn volume(mount_point: &str, file_system: &str, total_bytes: u64) -> VolumeCapacity {
    VolumeCapacity {
      mount_point: mount_point.to_string(),
      file_system: file_system.to_string(),
      total_bytes,
      used_bytes: 1_000,
    }
  }

  #[test]
  fn an_unread_drive_has_the_id_of_its_records_whichever_source_wrote_them() {
    let mut drive = UnreadDrive {
      name: "Example SSD".to_string(),
      protocol: Some("SATA".to_string()),
      serial_number: Some("  SERIAL123 ".to_string()),
    };
    let ids = unread_drive_ids(&drive, &TEST_IDENTITY_HASH_KEY);
    for protocol in ["SATA", "ATA", "IDE"] {
      let mut recorded = disk(Vec::new());
      recorded.protocol = Some(protocol.to_string());
      let id = storage_device_id(&recorded, &TEST_IDENTITY_HASH_KEY);
      assert_eq!(ids.iter().filter(|known| **known == id).count(), 1);
    }
    let mut other = disk(Vec::new());
    other.serial_number = Some("SERIAL124".to_string());
    assert!(!ids.contains(&storage_device_id(&other, &TEST_IDENTITY_HASH_KEY)));

    drive.serial_number = Some(" ".to_string());
    assert!(unread_drive_ids(&drive, &TEST_IDENTITY_HASH_KEY).is_empty());
  }

  /// Records written since 1.x hold these texts, so they must not change.
  #[test]
  fn stored_warning_texts_are_read_back() {
    use StorageWarningReason as Reason;
    let stored = [
      ("SMART overall health check failed", Reason::SmartFailed),
      (
        "Temperature is critical (72°C)",
        Reason::TemperatureCritical(72.),
      ),
      (
        "Temperature is elevated (58°C)",
        Reason::TemperatureElevated(58.),
      ),
      (
        "NVMe percentage used is critical (101%)",
        Reason::WearCritical(101.),
      ),
      ("NVMe percentage used is high (83%)", Reason::WearHigh(83.)),
      (
        "Available spare is critical (5%)",
        Reason::SpareCritical(5.),
      ),
      ("Available spare is low (20%)", Reason::SpareLow(20.)),
      (
        "Reallocated sectors are present",
        Reason::ReallocatedSectors,
      ),
      (
        "Current pending sectors are present",
        Reason::PendingSectors,
      ),
      (
        "Offline uncorrectable sectors are present",
        Reason::UncorrectableSectors,
      ),
      ("NVMe media errors are present", Reason::MediaErrors),
    ];
    for (text, reason) in stored {
      assert_eq!(text.parse(), Ok(reason));
      assert_eq!(reason.to_string(), text);
    }
    for unknown in ["", "Temperature is critical (hot°C)", "Something new"] {
      assert_eq!(unknown.parse::<Reason>(), Err(UnknownStorageWarning));
    }
  }

  #[test]
  fn warnings_start_at_their_thresholds() {
    use StorageWarningReason as Reason;
    assert_eq!(Reason::of_temperature(54.), None);
    assert_eq!(
      Reason::of_temperature(55.),
      Some(Reason::TemperatureElevated(55.))
    );
    assert_eq!(
      Reason::of_temperature(70.),
      Some(Reason::TemperatureCritical(70.))
    );
    assert_eq!(Reason::of_percentage_used(79.), None);
    assert_eq!(Reason::of_percentage_used(80.), Some(Reason::WearHigh(80.)));
    assert_eq!(
      Reason::of_percentage_used(100.),
      Some(Reason::WearCritical(100.))
    );
    assert_eq!(Reason::of_available_spare(21.), None);
    assert_eq!(Reason::of_available_spare(20.), Some(Reason::SpareLow(20.)));
    assert_eq!(
      Reason::of_available_spare(10.),
      Some(Reason::SpareCritical(10.))
    );
  }

  #[test]
  fn the_worst_level_wins_and_an_unknown_state_is_not_good() {
    use StorageWarningLevel as Level;
    let high = StorageWarningReason::WearHigh(83.);
    let failed = StorageWarningReason::SmartFailed;
    assert_eq!(worst_level(Level::None, []), Level::None);
    assert_eq!(worst_level(Level::Unknown, []), Level::Unknown);
    assert_eq!(worst_level(Level::Unknown, [high]), Level::Warning);
    assert_eq!(worst_level(Level::None, [failed, high]), Level::Critical);
    assert_eq!(worst_level(Level::Critical, [high]), Level::Critical);
  }

  #[test]
  fn volume_id_is_a_prefixed_keyed_hash() {
    let id = volume_id(
      &volume("C:\\", "NTFS", 1_000_204_886_016),
      &TEST_IDENTITY_HASH_KEY,
    );

    let hex = id
      .strip_prefix("volume:hmac-sha256:v1:")
      .expect("volume id prefix");
    assert_eq!(hex.len(), 64);
    assert!(!id.contains("C:"));
  }

  #[test]
  fn volume_id_ignores_used_space() {
    let mut fuller = volume("/", "ext4", 500_000_000_000);
    fuller.used_bytes = 400_000_000_000;

    assert_eq!(
      volume_id(
        &volume("/", "ext4", 500_000_000_000),
        &TEST_IDENTITY_HASH_KEY
      ),
      volume_id(&fuller, &TEST_IDENTITY_HASH_KEY)
    );
  }

  #[test]
  fn swapped_volumes_of_different_sizes_stay_apart() {
    assert_ne!(
      volume_id(
        &volume("D:\\", "NTFS", 1_000_204_886_016),
        &TEST_IDENTITY_HASH_KEY
      ),
      volume_id(
        &volume("D:\\", "NTFS", 2_000_398_934_016),
        &TEST_IDENTITY_HASH_KEY
      )
    );
  }

  #[test]
  fn volume_id_keeps_mount_point_and_filesystem_apart() {
    assert_ne!(
      volume_id(&volume("/a", "b:c", 100), &TEST_IDENTITY_HASH_KEY),
      volume_id(&volume("/a:b", "c", 100), &TEST_IDENTITY_HASH_KEY)
    );
  }

  #[test]
  fn stable_device_id_prefers_serial_identity() {
    let mut first = disk(Vec::new());
    first.device_name = "/dev/sda".to_string();
    let mut second = first.clone();
    second.device_name = "/dev/sdb".to_string();

    assert_eq!(
      storage_device_id(&first, &TEST_IDENTITY_HASH_KEY),
      storage_device_id(&second, &TEST_IDENTITY_HASH_KEY)
    );
  }

  #[test]
  fn blank_serial_is_treated_as_missing_identity() {
    let mut first = disk(Vec::new());
    first.serial_number = Some("   ".to_string());
    first.device_name = "/dev/sda".to_string();
    let mut second = first.clone();
    second.device_name = "/dev/sdb".to_string();

    assert_eq!(storage_serial_hash(&first, &TEST_IDENTITY_HASH_KEY), None);
    assert_ne!(
      storage_device_id(&first, &TEST_IDENTITY_HASH_KEY),
      storage_device_id(&second, &TEST_IDENTITY_HASH_KEY)
    );
  }

  #[test]
  fn serial_hash_is_the_keyed_hash_of_the_trimmed_serial() {
    let mut input = disk(Vec::new());
    input.serial_number = Some("  SERIAL123 ".to_string());

    assert_eq!(
      storage_serial_hash(&input, &TEST_IDENTITY_HASH_KEY),
      Some(hash_identifier("SERIAL123", &TEST_IDENTITY_HASH_KEY))
    );
  }

  #[test]
  fn device_id_uses_device_type_when_protocol_is_missing() {
    let mut input = disk(Vec::new());
    input.protocol = None;
    input.device_type = Some("nvme".to_string());

    let expected = format!(
      "storage:{}",
      hash_identifier("nvme:SERIAL123", &TEST_IDENTITY_HASH_KEY)
    );

    assert_eq!(storage_device_id(&input, &TEST_IDENTITY_HASH_KEY), expected);
  }

  #[test]
  fn hashed_identifier_preserves_the_persisted_v1_value() {
    // Keep the v1 identity stable across digest/HMAC dependency upgrades.
    assert_eq!(
      hash_identifier("SERIAL123", &TEST_IDENTITY_HASH_KEY),
      "hmac-sha256:v1:85da13c56494d443482cf8d352a7a9dbf903b1563c03448cc59c4b33fcbffd68"
    );
  }

  #[test]
  fn hashed_identifiers_are_versioned_and_keyed() {
    let first_key = [0x42; STORAGE_HEALTH_IDENTITY_HASH_KEY_BYTES];
    let second_key = [0x24; STORAGE_HEALTH_IDENTITY_HASH_KEY_BYTES];

    let first_hash = hash_identifier("SERIAL123", &first_key);
    let second_hash = hash_identifier("SERIAL123", &second_key);

    assert!(first_hash.starts_with("hmac-sha256:v1:"));
    assert_ne!(first_hash, second_hash);
  }

  #[test]
  fn attr_lookup_uses_id_only_when_id_is_specified() {
    let input = disk(vec![
      attr(Some(9), "Reallocated Sector Count", "99"),
      attr(Some(5), "Vendor Specific", "3"),
    ]);

    assert_eq!(
      attr_value_u64(&input, Some(5), "Reallocated Sector Count"),
      Some(3)
    );
  }

  #[test]
  fn attr_lookup_does_not_fallback_to_name_when_id_is_missing() {
    let input = disk(vec![attr(None, "Reallocated Sector Count", "99")]);

    assert_eq!(
      attr_value_u64(&input, Some(5), "Reallocated Sector Count"),
      None
    );
  }
}
