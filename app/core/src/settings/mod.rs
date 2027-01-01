//! Core-owned settings.
//!
//! [`CoreSettings`] holds the fields whose values change Core behavior
//! (for example archive workers' enabled/cadence/retention).
//! It is intentionally a strict subset of the on-disk `settings.json` —
//! UI-only fields (`theme`, `language`, `lineGraph*`, `burnInShift*`,
//! `temperatureUnit`, etc.) are owned by the App crate and stay
//! invisible to Core. Both crates read the same JSON file, but only the
//! App writes it: [`CoreSettings::merge_into_document`] merges Core's own
//! keys into the document the App's single writer holds, so App-owned keys
//! are preserved and no second read-merge-replace can race the App's
//! (#2538).

pub mod environmental_sensors;
pub mod hardware_archive;
pub mod storage_health;

use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;

pub use environmental_sensors::EnvironmentalSensorSettings;
pub use hardware_archive::{HardwareArchiveSettings, RetentionDays};
pub use storage_health::{
  STORAGE_HEALTH_IDENTITY_HASH_KEY_BYTES, StorageHealthIdentitySettings,
  StorageHealthSettings,
};

/// JSON key under which [`HardwareArchiveSettings`] is persisted.
const HARDWARE_ARCHIVE_KEY: &str = "hardwareArchive";
/// JSON key under which [`StorageHealthSettings`] is persisted.
const STORAGE_HEALTH_KEY: &str = "storageHealth";
/// Legacy JSON key accepted for unreleased Storage Health development builds.
const LEGACY_STORAGE_SMART_KEY: &str = "storageSmart";
/// JSON key under which [`StorageHealthIdentitySettings`] is persisted.
const STORAGE_HEALTH_IDENTITY_KEY: &str = "storageHealthIdentity";
/// JSON key under which [`EnvironmentalSensorSettings`] is persisted.
const ENVIRONMENTAL_SENSORS_KEY: &str = "environmentalSensors";
/// Legacy JSON key accepted for unreleased Storage Health development builds.
const LEGACY_STORAGE_SMART_IDENTITY_KEY: &str = "storageSmartIdentity";

/// Write the keys this version owns into `key`'s section, leaving any
/// other key already in that section untouched.
///
/// The same merge [`CoreSettings::merge_into_document`] performs at the top
/// level, one level deeper. At the top level it protects App-owned keys
/// from Core; here it protects keys owned by a *future* version from
/// this one. `environmentalSensors` gains a key per vendor, so a user
/// who runs a newer build, enables a second sensor, then downgrades
/// would otherwise have that choice silently deleted the first time this
/// version saved - and would find it gone on upgrading back.
///
/// A section that is absent or is not an object is replaced outright:
/// there is nothing to preserve, and a non-object there is not a
/// settings section this code can reason about.
///
/// Only the environmental section uses this so far. The older sections
/// still replace wholesale; changing them is a behavior change to
/// working code and belongs in its own commit, not this one.
fn merge_owned_keys_into_section(
  document: &mut serde_json::Map<String, serde_json::Value>,
  key: &str,
  owned: serde_json::Value,
) {
  let serde_json::Value::Object(owned) = owned else {
    return;
  };

  match document.get_mut(key) {
    Some(serde_json::Value::Object(existing)) => existing.extend(owned),
    _ => {
      document.insert(key.to_string(), serde_json::Value::Object(owned));
    }
  }
}

/// Subset of the on-disk settings document that Core consumes.
///
/// Deserializing from a settings file that contains additional App-owned
/// keys is supported: unknown keys are silently ignored, and missing
/// Core keys fall back to their defaults.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct CoreSettings {
  pub hardware_archive: HardwareArchiveSettings,
  pub storage_health: StorageHealthSettings,
  pub storage_health_identity: StorageHealthIdentitySettings,
  pub environmental_sensors: EnvironmentalSensorSettings,
}

impl CoreSettings {
  /// Load `CoreSettings` from a JSON file, returning defaults if the
  /// file does not exist. Field-level errors fall back to defaults so a
  /// malformed App-only key does not block Core startup.
  ///
  /// Uses the SQLite-era Hardware Archive Retention Period default
  /// ([`HardwareArchiveSettings::SQLITE_DEFAULT_RETENTION_DAYS`]) for a
  /// never-saved value. Callers that know the current database backend
  /// authority should use [`Self::load_from_path_with_retention_default`]
  /// instead, so a native-authoritative profile gets the backend-aware
  /// default (#2136).
  pub fn load_from_path(path: &Path) -> Result<Self, String> {
    Self::load_from_path_with_retention_default(
      path,
      HardwareArchiveSettings::SQLITE_DEFAULT_RETENTION_DAYS,
    )
  }

  /// Same as [`Self::load_from_path`], but `default_retention_days` picks
  /// the Hardware Archive Retention Period used when no value has ever
  /// been saved - a fresh profile, or an existing `settings.json` whose
  /// `hardwareArchive` section never set `retentionDays` (or its legacy
  /// `refreshIntervalDays` alias). A retention value already present in
  /// the file is never overridden: only the *absence* of a saved value
  /// resolves through this default, so an explicit user choice of the
  /// same number as the old default is preserved rather than mistaken for
  /// "never saved" (#2136).
  pub fn load_from_path_with_retention_default(
    path: &Path,
    default_retention_days: u32,
  ) -> Result<Self, String> {
    if !path.exists() {
      let mut settings = Self::default();
      settings.hardware_archive.retention_days =
        RetentionDays::Default(default_retention_days);
      return Ok(settings);
    }

    let input = fs::read_to_string(path)
      .map_err(|e| format!("Failed to read settings file: {e}"))?;

    Self::parse_with_recovery(&input, default_retention_days)
  }

  /// Parse Core settings from a JSON string. Falls back to per-field
  /// recovery when a strict deserialize fails so an unrelated invalid
  /// App-owned key doesn't poison the Core view.
  fn parse_with_recovery(
    input: &str,
    default_retention_days: u32,
  ) -> Result<Self, String> {
    let value: serde_json::Value = serde_json::from_str(input)
      .map_err(|e| format!("Settings file is not valid JSON: {e}"))?;
    let map = match value {
      serde_json::Value::Object(map) => map,
      _ => return Err("Settings file must be a JSON object".to_string()),
    };

    let mut settings = Self::default();
    if let Some(v) = map.get(HARDWARE_ARCHIVE_KEY)
      && let Ok(parsed) = serde_json::from_value::<HardwareArchiveSettings>(v.clone())
    {
      settings.hardware_archive = parsed;
    }
    // Only a never-saved value resolves through the backend-aware default,
    // whether the section is missing, unparsable, or lacks the key.
    if let RetentionDays::Default(_) = settings.hardware_archive.retention_days {
      settings.hardware_archive.retention_days =
        RetentionDays::Default(default_retention_days);
    }
    if let Some(v) = map
      .get(STORAGE_HEALTH_KEY)
      .or_else(|| map.get(LEGACY_STORAGE_SMART_KEY))
      && let Ok(parsed) = serde_json::from_value::<StorageHealthSettings>(v.clone())
    {
      settings.storage_health = parsed;
    }
    if let Some(v) = map
      .get(STORAGE_HEALTH_IDENTITY_KEY)
      .or_else(|| map.get(LEGACY_STORAGE_SMART_IDENTITY_KEY))
      && let Ok(parsed) =
        serde_json::from_value::<StorageHealthIdentitySettings>(v.clone())
    {
      settings.storage_health_identity = parsed;
    }
    if let Some(v) = map.get(ENVIRONMENTAL_SENSORS_KEY)
      && let Ok(parsed) = serde_json::from_value::<EnvironmentalSensorSettings>(v.clone())
    {
      settings.environmental_sensors = parsed;
    }
    Ok(settings)
  }

  pub fn ensure_storage_health_identity_key(&mut self) -> Result<bool, String> {
    self.storage_health_identity.ensure_hash_key()
  }

  /// Write the Storage Health identity section into `document`, leaving
  /// every other key exactly as it is (including absent).
  ///
  /// Used for the one-time identity-key bootstrap
  /// (`ensure_storage_health_identity_key`), which runs on every startup
  /// that has not yet generated a key. A never-saved retention value is
  /// not written by [`Self::merge_into_document`] either, but that merge
  /// would still materialize the other sections and fields this startup
  /// never touched (a fresh profile gets a whole `hardwareArchive` and
  /// `storageHealth` section), so the bootstrap merges only what it owns
  /// (#2136, #2736).
  pub fn merge_identity_into_document(
    &self,
    document: &mut serde_json::Map<String, serde_json::Value>,
  ) -> Result<(), String> {
    document.insert(
      STORAGE_HEALTH_IDENTITY_KEY.to_string(),
      serde_json::to_value(&self.storage_health_identity).map_err(|e| {
        format!("Failed to serialize storage health identity settings: {e}")
      })?,
    );
    Ok(())
  }

  /// Write every Core-owned section into `document`, leaving App-owned and
  /// unknown keys untouched, and drop the legacy Storage SMART keys.
  ///
  /// This is a pure merge with no file I/O. The App owns the only
  /// read-merge-replace of `settings.json`, so one lock covers both App and
  /// Core writes and neither can put back the other's stale keys (#2538).
  pub fn merge_into_document(
    &self,
    document: &mut serde_json::Map<String, serde_json::Value>,
  ) -> Result<(), String> {
    document.insert(
      HARDWARE_ARCHIVE_KEY.to_string(),
      serde_json::to_value(&self.hardware_archive)
        .map_err(|e| format!("Failed to serialize hardware archive settings: {e}"))?,
    );
    document.insert(
      STORAGE_HEALTH_KEY.to_string(),
      serde_json::to_value(&self.storage_health)
        .map_err(|e| format!("Failed to serialize storage health settings: {e}"))?,
    );
    self.merge_identity_into_document(document)?;
    merge_owned_keys_into_section(
      document,
      ENVIRONMENTAL_SENSORS_KEY,
      serde_json::to_value(&self.environmental_sensors)
        .map_err(|e| format!("Failed to serialize environmental sensor settings: {e}"))?,
    );
    document.remove(LEGACY_STORAGE_SMART_KEY);
    document.remove(LEGACY_STORAGE_SMART_IDENTITY_KEY);
    Ok(())
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::fs;
  use tempfile::TempDir;

  fn document(json: &str) -> serde_json::Map<String, serde_json::Value> {
    match serde_json::from_str(json).unwrap() {
      serde_json::Value::Object(map) => map,
      other => panic!("fixture must be a JSON object, got {other}"),
    }
  }

  /// `existing` with `settings`' Core sections merged in, as the App's
  /// writer would persist it.
  fn merged(settings: &CoreSettings, existing: &str) -> serde_json::Value {
    let mut document = document(existing);
    settings.merge_into_document(&mut document).unwrap();
    serde_json::Value::Object(document)
  }

  /// Same as [`merged`], for the identity-only bootstrap merge.
  fn merged_identity(settings: &CoreSettings, existing: &str) -> serde_json::Value {
    let mut document = document(existing);
    settings
      .merge_identity_into_document(&mut document)
      .unwrap();
    serde_json::Value::Object(document)
  }

  fn write_json(path: &Path, value: &serde_json::Value) {
    fs::write(path, serde_json::to_string(value).unwrap()).unwrap();
  }

  #[test]
  fn load_from_missing_path_yields_defaults() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("missing.json");
    let s = CoreSettings::load_from_path(&path).unwrap();
    assert_eq!(s, CoreSettings::default());
  }

  #[test]
  fn a_fresh_profile_uses_the_given_backend_aware_retention_default() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("missing.json");

    let s = CoreSettings::load_from_path_with_retention_default(
      &path,
      HardwareArchiveSettings::NATIVE_DEFAULT_RETENTION_DAYS,
    )
    .unwrap();

    assert_eq!(
      s.hardware_archive.retention_days,
      RetentionDays::Default(HardwareArchiveSettings::NATIVE_DEFAULT_RETENTION_DAYS)
    );
  }

  #[test]
  fn a_saved_section_without_a_saved_retention_value_uses_the_backend_aware_default() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("settings.json");
    fs::write(&path, r#"{"hardwareArchive": {"enabled": false}}"#).unwrap();

    let s = CoreSettings::load_from_path_with_retention_default(
      &path,
      HardwareArchiveSettings::NATIVE_DEFAULT_RETENTION_DAYS,
    )
    .unwrap();

    assert!(!s.hardware_archive.enabled);
    assert_eq!(
      s.hardware_archive.retention_days,
      RetentionDays::Default(HardwareArchiveSettings::NATIVE_DEFAULT_RETENTION_DAYS)
    );
  }

  #[test]
  fn an_explicitly_saved_retention_value_is_never_overridden_by_the_backend_default() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("settings.json");
    fs::write(
      &path,
      r#"{"hardwareArchive": {"enabled": true, "retentionDays": 30}}"#,
    )
    .unwrap();

    let s = CoreSettings::load_from_path_with_retention_default(
      &path,
      HardwareArchiveSettings::NATIVE_DEFAULT_RETENTION_DAYS,
    )
    .unwrap();

    // A saved 30 must stay 30 even though the native default is 365: an
    // explicit user choice is never rewritten by a backend default.
    assert_eq!(s.hardware_archive.retention_days, RetentionDays::Chosen(30));
  }

  #[test]
  fn a_saved_legacy_refresh_interval_days_counts_as_an_explicit_value() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("settings.json");
    fs::write(&path, r#"{"hardwareArchive": {"refreshIntervalDays": 14}}"#).unwrap();

    let s = CoreSettings::load_from_path_with_retention_default(
      &path,
      HardwareArchiveSettings::NATIVE_DEFAULT_RETENTION_DAYS,
    )
    .unwrap();

    assert_eq!(s.hardware_archive.retention_days, RetentionDays::Chosen(14));
  }

  #[test]
  fn load_from_path_keeps_the_sqlite_default_for_callers_that_do_not_know_authority() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("missing.json");

    let s = CoreSettings::load_from_path(&path).unwrap();

    assert_eq!(
      s.hardware_archive.retention_days,
      RetentionDays::Default(HardwareArchiveSettings::SQLITE_DEFAULT_RETENTION_DAYS)
    );
  }

  #[test]
  fn load_ignores_app_only_keys() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("settings.json");
    fs::write(
      &path,
      r#"{
        "version": "0.1.0",
        "language": "en",
        "theme": "dark",
        "burnInShift": true,
        "temperatureUnit": "F",
        "hardwareArchive": {
          "enabled": false,
          "retentionDays": 7,
          "scheduledDataDeletion": false
        },
        "storageHealth": {
          "enabled": false,
          "retentionDays": 730
        }
      }"#,
    )
    .unwrap();

    let s = CoreSettings::load_from_path(&path).unwrap();
    assert!(!s.hardware_archive.enabled);
    assert_eq!(s.hardware_archive.retention_days, RetentionDays::Chosen(7));
    assert!(!s.hardware_archive.scheduled_data_deletion);
    assert!(!s.storage_health.enabled);
    assert_eq!(s.storage_health.retention_days, 730);
  }

  /// A settings file written before #2044 carries no
  /// `environmentalSensors` key, and must not start a radio scan on
  /// upgrade.
  #[test]
  fn a_settings_file_without_the_environmental_key_leaves_the_scan_off() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("settings.json");
    fs::write(&path, r#"{"hardwareArchive": {"enabled": true}}"#).unwrap();

    let s = CoreSettings::load_from_path(&path).unwrap();
    assert!(!s.environmental_sensors.switchbot_meter_enabled);
  }

  #[test]
  fn load_reads_an_enabled_switchbot_meter_scan() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("settings.json");
    fs::write(
      &path,
      r#"{
        "theme": "dark",
        "environmentalSensors": {"switchbotMeterEnabled": true}
      }"#,
    )
    .unwrap();

    let s = CoreSettings::load_from_path(&path).unwrap();
    assert!(s.environmental_sensors.switchbot_meter_enabled);
  }

  /// The whole point of the shared document: Core writing its own block
  /// must not cost the user an App-owned preference.
  #[test]
  fn saving_the_environmental_key_preserves_app_owned_keys() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("settings.json");

    let mut settings = CoreSettings::default();
    settings.environmental_sensors.switchbot_meter_enabled = true;
    let written = merged(&settings, r#"{"theme": "dark", "language": "ja"}"#);
    write_json(&path, &written);

    assert_eq!(written["theme"], "dark");
    assert_eq!(written["language"], "ja");
    assert_eq!(
      written["environmentalSensors"]["switchbotMeterEnabled"],
      true
    );

    assert!(
      CoreSettings::load_from_path(&path)
        .unwrap()
        .environmental_sensors
        .switchbot_meter_enabled
    );
  }

  /// Regression: a downgrade must not delete a newer version's setting.
  ///
  /// `environmentalSensors` gains a key per vendor, so a user who runs a
  /// newer build, enables a second sensor there, then downgrades would
  /// have had that choice erased the first time this version saved -
  /// and would find it missing after upgrading back.
  #[test]
  fn saving_preserves_an_unknown_vendor_key_written_by_a_newer_version() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("settings.json");
    fs::write(
      &path,
      r#"{
        "environmentalSensors": {
          "switchbotMeterEnabled": false,
          "someFutureVendorEnabled": true
        }
      }"#,
    )
    .unwrap();

    let mut settings = CoreSettings::load_from_path(&path).unwrap();
    settings.environmental_sensors.switchbot_meter_enabled = true;
    let written = merged(&settings, &fs::read_to_string(&path).unwrap());

    assert_eq!(
      written["environmentalSensors"]["switchbotMeterEnabled"], true,
      "the key this version owns is still written"
    );
    assert_eq!(
      written["environmentalSensors"]["someFutureVendorEnabled"], true,
      "a key this version does not know about must survive the save"
    );
  }

  #[test]
  fn saving_creates_the_environmental_section_when_the_file_has_none() {
    let written = merged(&CoreSettings::default(), r#"{"theme": "dark"}"#);

    assert_eq!(
      written["environmentalSensors"]["switchbotMeterEnabled"],
      false
    );
  }

  /// A section that is not an object carries nothing worth preserving,
  /// and leaving it in place would keep the settings unreadable forever.
  #[test]
  fn saving_replaces_a_malformed_environmental_section() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("settings.json");

    let mut settings = CoreSettings::default();
    settings.environmental_sensors.switchbot_meter_enabled = true;
    write_json(
      &path,
      &merged(&settings, r#"{"environmentalSensors": "not an object"}"#),
    );

    assert!(
      CoreSettings::load_from_path(&path)
        .unwrap()
        .environmental_sensors
        .switchbot_meter_enabled
    );
  }

  #[test]
  fn load_recovers_when_unrelated_field_is_invalid() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("settings.json");
    // `theme` is invalid for the (App-side) Settings struct, but Core
    // doesn't care — it should still parse hardwareArchive correctly.
    fs::write(
      &path,
      r#"{
        "theme": "nonexistent_theme",
        "hardwareArchive": {"enabled": false, "retentionDays": 14, "scheduledDataDeletion": true},
        "storageHealth": {"enabled": true, "retentionDays": 3650}
      }"#,
    )
    .unwrap();

    let s = CoreSettings::load_from_path(&path).unwrap();
    assert!(!s.hardware_archive.enabled);
    assert_eq!(s.hardware_archive.retention_days, RetentionDays::Chosen(14));
    assert!(s.storage_health.enabled);
    assert_eq!(s.storage_health.retention_days, 3650);
  }

  #[test]
  fn load_accepts_legacy_storage_smart_keys() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("settings.json");
    fs::write(
      &path,
      r#"{
        "storageSmart": {"enabled": false, "retentionDays": 730},
        "storageSmartIdentity": {"hashKey": "v1:000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f"}
      }"#,
    )
    .unwrap();

    let s = CoreSettings::load_from_path(&path).unwrap();
    assert!(!s.storage_health.enabled);
    assert_eq!(s.storage_health.retention_days, 730);
    assert_eq!(
      s.storage_health_identity.hash_key,
      "v1:000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f"
    );
  }

  #[test]
  fn load_prefers_new_storage_health_keys_over_legacy_keys() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("settings.json");
    fs::write(
      &path,
      r#"{
        "storageHealth": {"enabled": true, "retentionDays": 3650},
        "storageSmart": {"enabled": false, "retentionDays": 730}
      }"#,
    )
    .unwrap();

    let s = CoreSettings::load_from_path(&path).unwrap();
    assert!(s.storage_health.enabled);
    assert_eq!(s.storage_health.retention_days, 3650);
  }

  #[test]
  fn load_accepts_legacy_hardware_archive_refresh_interval_days() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("settings.json");
    fs::write(
      &path,
      r#"{
        "hardwareArchive": {"enabled": false, "refreshIntervalDays": 21, "scheduledDataDeletion": true}
      }"#,
    )
    .unwrap();

    let s = CoreSettings::load_from_path(&path).unwrap();
    assert!(!s.hardware_archive.enabled);
    assert_eq!(s.hardware_archive.retention_days, RetentionDays::Chosen(21));
    assert!(s.hardware_archive.scheduled_data_deletion);
  }

  #[test]
  fn load_returns_err_on_invalid_json() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("settings.json");
    fs::write(&path, "not json {{{").unwrap();
    assert!(CoreSettings::load_from_path(&path).is_err());
  }

  #[test]
  fn merge_preserves_app_only_keys() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("settings.json");
    fs::write(
      &path,
      r#"{
        "language": "ja",
        "theme": "light",
        "hardwareArchive": {"enabled": true, "refreshIntervalDays": 30, "scheduledDataDeletion": true},
        "storageHealth": {"enabled": true, "retentionDays": 1825}
      }"#,
    )
    .unwrap();

    let mut s = CoreSettings::load_from_path(&path).unwrap();
    s.hardware_archive.enabled = false;
    s.hardware_archive.retention_days = RetentionDays::Chosen(90);
    s.storage_health.retention_days = 3650;
    let written = merged(&s, &fs::read_to_string(&path).unwrap());

    assert_eq!(written.get("language").and_then(|v| v.as_str()), Some("ja"));
    assert_eq!(written.get("theme").and_then(|v| v.as_str()), Some("light"));
    let hw = written.get("hardwareArchive").unwrap();
    assert_eq!(hw.get("enabled").and_then(|v| v.as_bool()), Some(false));
    assert_eq!(hw.get("retentionDays").and_then(|v| v.as_u64()), Some(90));
    assert!(hw.get("refreshIntervalDays").is_none());
    let storage = written.get("storageHealth").unwrap();
    assert_eq!(
      storage.get("retentionDays").and_then(|v| v.as_u64()),
      Some(3650)
    );
    assert!(written.get("storageSmart").is_none());
  }

  #[test]
  fn merge_removes_legacy_storage_smart_keys() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("settings.json");
    fs::write(
      &path,
      r#"{
        "storageSmart": {"enabled": false, "retentionDays": 730},
        "storageSmartIdentity": {"hashKey": "v1:000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f"}
      }"#,
    )
    .unwrap();

    let s = CoreSettings::load_from_path(&path).unwrap();
    let written = merged(&s, &fs::read_to_string(&path).unwrap());

    assert!(written.get("storageHealth").is_some());
    assert!(written.get("storageHealthIdentity").is_some());
    assert!(written.get("storageSmart").is_none());
    assert!(written.get("storageSmartIdentity").is_none());
  }

  #[test]
  fn merging_into_an_empty_document_writes_every_core_section() {
    let written = merged(&CoreSettings::default(), "{}");

    assert!(written.get("hardwareArchive").is_some());
    assert!(written.get("storageHealth").is_some());
    assert!(written.get("storageHealthIdentity").is_some());
    assert!(written.get("environmentalSensors").is_some());
  }

  #[test]
  fn round_trip_preserves_values() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("settings.json");

    let s = CoreSettings {
      hardware_archive: HardwareArchiveSettings {
        enabled: false,
        scheduled_data_deletion: false,
        retention_days: RetentionDays::Chosen(365),
      },
      storage_health: StorageHealthSettings {
        enabled: true,
        retention_days: 3_650,
      },
      storage_health_identity: StorageHealthIdentitySettings {
        hash_key: "v1:000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f"
          .to_string(),
      },
      environmental_sensors: EnvironmentalSensorSettings {
        switchbot_meter_enabled: true,
        switchbot_meter_device: Some("PeripheralId(AA:BB:CC:DD:A1:B2)".to_string()),
      },
    };
    write_json(&path, &merged(&s, "{}"));
    let loaded = CoreSettings::load_from_path(&path).unwrap();
    assert_eq!(s, loaded);
  }

  /// #2136 regression: the identity-key bootstrap must not write a
  /// never-saved retention default. A file with no `retentionDays` loads
  /// with the backend-aware default filled in; saving only the identity
  /// section afterward must leave `retentionDays` absent from disk.
  #[test]
  fn merging_only_the_identity_section_leaves_an_unsaved_retention_value_unsaved() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("settings.json");
    fs::write(&path, r#"{"hardwareArchive": {"enabled": true}}"#).unwrap();

    let mut s = CoreSettings::load_from_path_with_retention_default(
      &path,
      HardwareArchiveSettings::NATIVE_DEFAULT_RETENTION_DAYS,
    )
    .unwrap();
    assert_eq!(
      s.hardware_archive.retention_days,
      RetentionDays::Default(HardwareArchiveSettings::NATIVE_DEFAULT_RETENTION_DAYS)
    );
    assert!(s.ensure_storage_health_identity_key().unwrap());

    let written = merged_identity(&s, &fs::read_to_string(&path).unwrap());
    write_json(&path, &written);

    assert!(
      written["hardwareArchive"].get("retentionDays").is_none(),
      "the defaulted retention value must not be persisted as if saved"
    );
    assert!(written["storageHealthIdentity"]["hashKey"].is_string());

    // A later load must still resolve through the backend-aware default,
    // not read back a stale 30/365 as if it had been explicitly chosen.
    let reloaded = CoreSettings::load_from_path_with_retention_default(
      &path,
      HardwareArchiveSettings::SQLITE_DEFAULT_RETENTION_DAYS,
    )
    .unwrap();
    assert_eq!(
      reloaded.hardware_archive.retention_days,
      RetentionDays::Default(HardwareArchiveSettings::SQLITE_DEFAULT_RETENTION_DAYS)
    );
  }

  /// The identity-only merge must not disturb an already-saved,
  /// explicit `hardwareArchive` section (DP-06: a saved value is never
  /// rewritten).
  #[test]
  fn merging_only_the_identity_section_preserves_an_already_saved_hardware_archive_section()
   {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("settings.json");
    fs::write(
      &path,
      r#"{"hardwareArchive": {"enabled": true, "retentionDays": 7}}"#,
    )
    .unwrap();

    let mut s = CoreSettings::load_from_path(&path).unwrap();
    assert!(s.ensure_storage_health_identity_key().unwrap());
    let written = merged_identity(&s, &fs::read_to_string(&path).unwrap());

    assert_eq!(
      written["hardwareArchive"]["retentionDays"].as_u64(),
      Some(7)
    );
  }

  #[test]
  fn merging_only_the_identity_section_into_an_empty_document_writes_nothing_else() {
    let mut s = CoreSettings::default();
    assert!(s.ensure_storage_health_identity_key().unwrap());
    let written = merged_identity(&s, "{}");

    assert!(written["storageHealthIdentity"]["hashKey"].is_string());
    assert!(written.get("hardwareArchive").is_none());
  }

  #[test]
  fn saving_a_defaulted_retention_omits_it_and_a_later_load_resolves_its_own_default() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("settings.json");

    let mut s = CoreSettings::load_from_path_with_retention_default(
      &path,
      HardwareArchiveSettings::SQLITE_DEFAULT_RETENTION_DAYS,
    )
    .unwrap();
    s.storage_health.enabled = !s.storage_health.enabled;
    let written = merged(&s, "{}");
    write_json(&path, &written);

    assert!(written["hardwareArchive"].get("retentionDays").is_none());
    let reloaded = CoreSettings::load_from_path_with_retention_default(
      &path,
      HardwareArchiveSettings::NATIVE_DEFAULT_RETENTION_DAYS,
    )
    .unwrap();
    assert_eq!(
      reloaded.hardware_archive.retention_days,
      RetentionDays::Default(HardwareArchiveSettings::NATIVE_DEFAULT_RETENTION_DAYS)
    );
  }

  #[test]
  fn a_chosen_retention_equal_to_the_default_is_persisted_and_survives_another_default() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("settings.json");

    let mut s = CoreSettings::default();
    s.hardware_archive.retention_days =
      RetentionDays::Chosen(HardwareArchiveSettings::SQLITE_DEFAULT_RETENTION_DAYS);
    write_json(&path, &merged(&s, "{}"));

    let reloaded = CoreSettings::load_from_path_with_retention_default(
      &path,
      HardwareArchiveSettings::NATIVE_DEFAULT_RETENTION_DAYS,
    )
    .unwrap();
    assert_eq!(
      reloaded.hardware_archive.retention_days,
      RetentionDays::Chosen(HardwareArchiveSettings::SQLITE_DEFAULT_RETENTION_DAYS)
    );
  }

  #[test]
  fn a_saved_retention_value_survives_an_unrelated_save() {
    for (document, expected) in [
      (r#"{"hardwareArchive": {"retentionDays": 7}}"#, 7),
      (r#"{"hardwareArchive": {"refreshIntervalDays": 14}}"#, 14),
    ] {
      let dir = TempDir::new().unwrap();
      let path = dir.path().join("settings.json");
      fs::write(&path, document).unwrap();

      let mut s = CoreSettings::load_from_path_with_retention_default(
        &path,
        HardwareArchiveSettings::NATIVE_DEFAULT_RETENTION_DAYS,
      )
      .unwrap();
      s.storage_health.enabled = !s.storage_health.enabled;
      write_json(&path, &merged(&s, document));

      let reloaded = CoreSettings::load_from_path_with_retention_default(
        &path,
        HardwareArchiveSettings::NATIVE_DEFAULT_RETENTION_DAYS,
      )
      .unwrap();
      assert_eq!(
        reloaded.hardware_archive.retention_days,
        RetentionDays::Chosen(expected)
      );
    }
  }
}
