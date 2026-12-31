use serde::{Deserialize, Deserializer, Serialize};

/// Core-owned hardware archive settings.
///
/// Persisted as the `hardwareArchive` key in the shared `settings.json`.
/// The struct intentionally lives in `hardviz_core` (not the App crate) so
/// that the archive worker and any future Core consumer can read these
/// values without depending on Tauri.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HardwareArchiveSettings {
  pub enabled: bool,
  pub scheduled_data_deletion: bool,
  #[serde(skip_serializing_if = "RetentionDays::is_default")]
  pub retention_days: RetentionDays,
}

/// The Hardware Archive Retention Period, tagged by where it came from.
///
/// The startup default depends on the database authority, so a default and a
/// user's choice that happen to be the same number are not the same thing: a
/// choice is persisted and never rewritten, a default is resolved again on
/// every startup and never written to `settings.json` (#2736).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetentionDays {
  /// Never saved; resolved at startup and never persisted.
  Default(u32),
  /// Chosen by the user, or read from a saved value.
  Chosen(u32),
}

impl RetentionDays {
  pub const fn days(self) -> u32 {
    match self {
      Self::Default(days) | Self::Chosen(days) => days,
    }
  }

  const fn is_default(&self) -> bool {
    matches!(self, Self::Default(_))
  }
}

impl Serialize for RetentionDays {
  fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_u32(self.days())
  }
}

impl HardwareArchiveSettings {
  /// The Retention Period default while SQLite is authoritative: long
  /// retention is the disk cost the native database migration exists to
  /// remove, so SQLite keeps the conservative historical default.
  pub const SQLITE_DEFAULT_RETENTION_DAYS: u32 = 30;

  /// The Retention Period default while the native database is
  /// authoritative. The native database makes a year of history affordable
  /// in the same space, so a fresh or never-saved value should reflect
  /// that rather than the SQLite-era default (#2136, decided 2026-09-22).
  pub const NATIVE_DEFAULT_RETENTION_DAYS: u32 = 365;
}

impl Default for HardwareArchiveSettings {
  fn default() -> Self {
    Self {
      enabled: true,
      retention_days: RetentionDays::Default(Self::SQLITE_DEFAULT_RETENTION_DAYS),
      scheduled_data_deletion: true,
    }
  }
}

impl<'de> Deserialize<'de> for HardwareArchiveSettings {
  fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
  where
    D: Deserializer<'de>,
  {
    #[derive(Default, Deserialize)]
    #[serde(default, rename_all = "camelCase")]
    struct WireSettings {
      #[serde(deserialize_with = "valid")]
      enabled: Option<bool>,
      #[serde(deserialize_with = "valid")]
      scheduled_data_deletion: Option<bool>,
      #[serde(deserialize_with = "valid")]
      retention_days: Option<u32>,
      #[serde(deserialize_with = "valid")]
      refresh_interval_days: Option<u32>,
    }

    let wire = WireSettings::deserialize(deserializer)?;
    let defaults = Self::default();
    Ok(Self {
      enabled: wire.enabled.unwrap_or(defaults.enabled),
      scheduled_data_deletion: wire
        .scheduled_data_deletion
        .unwrap_or(defaults.scheduled_data_deletion),
      retention_days: wire
        .retention_days
        .or(wire.refresh_interval_days)
        .map_or(defaults.retention_days, RetentionDays::Chosen),
    })
  }
}

/// `None` for a value of the wrong type. An invalid period must not turn
/// scheduled deletion back on with the rest of the defaults.
fn valid<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
  D: Deserializer<'de>,
  T: serde::de::DeserializeOwned,
{
  let value = serde_json::Value::deserialize(deserializer)?;
  Ok(serde_json::from_value(value).ok())
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn defaults_match_documented_values() {
    let s = HardwareArchiveSettings::default();
    assert!(s.enabled);
    assert!(s.scheduled_data_deletion);
    assert_eq!(s.retention_days, RetentionDays::Default(30));
  }

  #[test]
  fn missing_fields_fall_back_to_defaults() {
    let s: HardwareArchiveSettings =
      serde_json::from_str(r#"{"enabled": false}"#).unwrap();
    assert!(!s.enabled);
    // Missing fields preserve defaults thanks to #[serde(default)]
    assert!(s.scheduled_data_deletion);
    assert_eq!(s.retention_days, RetentionDays::Default(30));
  }

  #[test]
  fn an_invalid_field_does_not_reset_the_others() {
    let s: HardwareArchiveSettings = serde_json::from_str(
      r#"{"enabled": "yes", "scheduledDataDeletion": false, "retentionDays": -1}"#,
    )
    .unwrap();
    assert!(s.enabled);
    assert!(!s.scheduled_data_deletion);
    assert_eq!(s.retention_days, RetentionDays::Default(30));
  }

  #[test]
  fn serializes_in_camel_case() {
    let s = HardwareArchiveSettings {
      retention_days: RetentionDays::Chosen(30),
      ..HardwareArchiveSettings::default()
    };
    let json = serde_json::to_string(&s).unwrap();
    assert!(json.contains("\"retentionDays\""));
    assert!(!json.contains("\"refreshIntervalDays\""));
    assert!(json.contains("\"scheduledDataDeletion\""));
  }

  #[test]
  fn deserializes_legacy_refresh_interval_days() {
    let s: HardwareArchiveSettings =
      serde_json::from_str(r#"{"refreshIntervalDays": 14}"#).unwrap();
    assert_eq!(s.retention_days, RetentionDays::Chosen(14));
  }

  #[test]
  fn retention_days_takes_precedence_over_legacy_refresh_interval_days() {
    let s: HardwareArchiveSettings =
      serde_json::from_str(r#"{"retentionDays": 90, "refreshIntervalDays": 14}"#)
        .unwrap();
    assert_eq!(s.retention_days, RetentionDays::Chosen(90));
  }
}
