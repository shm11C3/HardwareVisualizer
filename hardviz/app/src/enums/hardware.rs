use hardviz_core::enums::hardware as core_hw;
use hardviz_core::utils::formatter as core_formatter;
use serde::{Deserialize, Deserializer, Serialize};
use specta::Type;
use std::fmt;

#[derive(Debug, PartialEq, Eq, Clone, Type, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum HardwareType {
  #[serde(rename = "cpu")]
  Cpu,
  Memory,
  #[serde(rename = "gpu")]
  Gpu,
}

#[derive(Debug, PartialEq, Eq, Clone, Copy, Type, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PowerDisplayTarget {
  Cpu,
  Gpu,
  Ane,
  Package,
}

impl<'de> Deserialize<'de> for HardwareType {
  fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
  where
    D: Deserializer<'de>,
  {
    let s = String::deserialize(deserializer)?.to_lowercase();
    match s.as_str() {
      "cpu" => Ok(HardwareType::Cpu),
      "memory" => Ok(HardwareType::Memory),
      "gpu" => Ok(HardwareType::Gpu),
      _ => Err(serde::de::Error::unknown_variant(
        &s,
        &["cpu", "memory", "gpu"],
      )),
    }
  }
}

impl From<sysinfo::DiskKind> for DiskKind {
  fn from(kind: sysinfo::DiskKind) -> Self {
    match kind {
      sysinfo::DiskKind::HDD => DiskKind::Hdd,

      sysinfo::DiskKind::SSD => DiskKind::Ssd,

      _ => DiskKind::Unknown,
    }
  }
}

#[derive(Serialize, Deserialize, Type, Debug, PartialEq, Eq, Clone)]
pub enum DiskKind {
  #[serde(rename = "hdd")]
  Hdd,
  #[serde(rename = "ssd")]
  Ssd,
  #[serde(rename = "other")]
  Unknown,
}

impl fmt::Display for DiskKind {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    f.write_str(match *self {
      DiskKind::Hdd => "HDD",
      DiskKind::Ssd => "SSD",
      _ => "Other",
    })
  }
}

impl From<core_hw::DiskKind> for DiskKind {
  fn from(src: core_hw::DiskKind) -> Self {
    match src {
      core_hw::DiskKind::Hdd => Self::Hdd,
      core_hw::DiskKind::Ssd => Self::Ssd,
      core_hw::DiskKind::Unknown => Self::Unknown,
    }
  }
}

// Wire-format unit of a `StorageInfo` size, mirroring
// `hardviz_core::utils::formatter::SizeUnit`.
#[derive(Serialize, Deserialize, Type, Debug, PartialEq, Eq, Clone)]
pub enum SizeUnit {
  #[serde(rename = "B")]
  Bytes,
  #[serde(rename = "KB")]
  KBytes,
  #[serde(rename = "MB")]
  MBytes,
  #[serde(rename = "GB")]
  GBytes,
}

impl fmt::Display for SizeUnit {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    f.write_str(match *self {
      SizeUnit::Bytes => "B",
      SizeUnit::KBytes => "KB",
      SizeUnit::MBytes => "MB",
      SizeUnit::GBytes => "GB",
    })
  }
}

impl From<core_formatter::SizeUnit> for SizeUnit {
  fn from(src: core_formatter::SizeUnit) -> Self {
    match src {
      core_formatter::SizeUnit::Bytes => Self::Bytes,
      core_formatter::SizeUnit::KBytes => Self::KBytes,
      core_formatter::SizeUnit::MBytes => Self::MBytes,
      core_formatter::SizeUnit::GBytes => Self::GBytes,
    }
  }
}

impl From<SizeUnit> for core_formatter::SizeUnit {
  fn from(src: SizeUnit) -> Self {
    match src {
      SizeUnit::Bytes => Self::Bytes,
      SizeUnit::KBytes => Self::KBytes,
      SizeUnit::MBytes => Self::MBytes,
      SizeUnit::GBytes => Self::GBytes,
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use serde_json;

  #[test]
  fn test_hardware_type_serialization() {
    let test_cases = vec![
      (HardwareType::Cpu, "cpu"),
      (HardwareType::Memory, "memory"),
      (HardwareType::Gpu, "gpu"),
    ];

    for (hardware_type, expected_json) in test_cases {
      let serialized = serde_json::to_string(&hardware_type).unwrap();
      assert_eq!(serialized, format!("\"{}\"", expected_json));
    }
  }

  #[test]
  fn test_hardware_type_deserialization() {
    let test_cases = vec![
      ("\"cpu\"", HardwareType::Cpu),
      ("\"memory\"", HardwareType::Memory),
      ("\"gpu\"", HardwareType::Gpu),
      ("\"CPU\"", HardwareType::Cpu),
      ("\"MEMORY\"", HardwareType::Memory),
      ("\"GPU\"", HardwareType::Gpu),
    ];

    for (json_str, expected_type) in test_cases {
      let deserialized: HardwareType = serde_json::from_str(json_str).unwrap();
      assert_eq!(deserialized, expected_type);
    }
  }

  #[test]
  fn test_hardware_type_deserialization_invalid() {
    let invalid_cases = vec!["\"invalid\"", "\"network\"", "\"storage\""];

    for invalid_json in invalid_cases {
      let result: Result<HardwareType, _> = serde_json::from_str(invalid_json);
      assert!(result.is_err());
    }
  }

  #[test]
  fn test_hardware_type_clone_and_eq() {
    let original = HardwareType::Cpu;
    let cloned = original.clone();
    assert_eq!(original, cloned);

    assert_eq!(HardwareType::Memory, HardwareType::Memory);
    assert_ne!(HardwareType::Cpu, HardwareType::Memory);
  }

  #[test]
  fn test_disk_kind_serialization() {
    let test_cases = vec![
      (DiskKind::Hdd, "hdd"),
      (DiskKind::Ssd, "ssd"),
      (DiskKind::Unknown, "other"),
    ];

    for (disk_kind, expected_json) in test_cases {
      let serialized = serde_json::to_string(&disk_kind).unwrap();
      assert_eq!(serialized, format!("\"{}\"", expected_json));
    }
  }

  #[test]
  fn test_disk_kind_deserialization() {
    let test_cases = vec![
      ("\"hdd\"", DiskKind::Hdd),
      ("\"ssd\"", DiskKind::Ssd),
      ("\"other\"", DiskKind::Unknown),
    ];

    for (json_str, expected_type) in test_cases {
      let deserialized: DiskKind = serde_json::from_str(json_str).unwrap();
      assert_eq!(deserialized, expected_type);
    }
  }

  #[test]
  fn test_disk_kind_display() {
    assert_eq!(DiskKind::Hdd.to_string(), "HDD");
    assert_eq!(DiskKind::Ssd.to_string(), "SSD");
    assert_eq!(DiskKind::Unknown.to_string(), "Other");
  }

  #[test]
  fn test_disk_kind_from_sysinfo() {
    assert_eq!(DiskKind::from(sysinfo::DiskKind::HDD), DiskKind::Hdd);
    assert_eq!(DiskKind::from(sysinfo::DiskKind::SSD), DiskKind::Ssd);
    assert_eq!(
      DiskKind::from(sysinfo::DiskKind::Unknown(-1)),
      DiskKind::Unknown
    );
  }

  #[test]
  fn test_disk_kind_clone_and_eq() {
    let original = DiskKind::Ssd;
    let cloned = original.clone();
    assert_eq!(original, cloned);

    assert_eq!(DiskKind::Hdd, DiskKind::Hdd);
    assert_ne!(DiskKind::Ssd, DiskKind::Hdd);
  }

  #[test]
  fn test_all_hardware_types_covered() {
    let all_types = vec![HardwareType::Cpu, HardwareType::Memory, HardwareType::Gpu];

    for hardware_type in all_types {
      assert!(serde_json::to_string(&hardware_type).is_ok());
    }
  }

  #[test]
  fn test_all_disk_kinds_covered() {
    let all_kinds = vec![DiskKind::Hdd, DiskKind::Ssd, DiskKind::Unknown];

    for disk_kind in all_kinds {
      assert!(serde_json::to_string(&disk_kind).is_ok());
    }
  }

  #[test]
  fn test_size_unit_display() {
    assert_eq!(SizeUnit::Bytes.to_string(), "B");
    assert_eq!(SizeUnit::KBytes.to_string(), "KB");
    assert_eq!(SizeUnit::MBytes.to_string(), "MB");
    assert_eq!(SizeUnit::GBytes.to_string(), "GB");
  }

  #[test]
  fn test_size_unit_round_trip_to_core() {
    let cases = [
      SizeUnit::Bytes,
      SizeUnit::KBytes,
      SizeUnit::MBytes,
      SizeUnit::GBytes,
    ];
    for u in cases {
      let core: core_formatter::SizeUnit = u.clone().into();
      let back: SizeUnit = core.into();
      assert_eq!(u, back);
    }
  }
}
