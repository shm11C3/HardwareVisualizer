//! External Sensor Device reads for the Performance panel (#2527, #2531).
//!
//! Runs the blocking Core collector read on a blocking worker, records
//! presence evidence for the Hardware Compatibility Report and converts the
//! collection to wire DTOs with temperatures in the user's unit. Nothing is
//! persisted.

use std::sync::Arc;

use hardviz_core::collector::ExternalSensorDeviceCollector;
use hardviz_core::models as core_models;

use crate::enums::settings::TemperatureUnit;
use crate::models::external_sensor_device::{
  ExternalSensorChannel, ExternalSensorDevice, ExternalSensorDeviceCollection,
  ExternalSensorReading,
};
use crate::services::hardware_compatibility_service::ReportEvidenceCache;

/// Read this platform's External Sensor Devices.
///
/// `collector` is `None` only when the platform could not be resolved at
/// startup; the read then fails rather than claiming that no device exists.
pub async fn get_external_sensor_devices(
  collector: Option<Arc<ExternalSensorDeviceCollector>>,
  temperature_unit: TemperatureUnit,
  report_evidence: &ReportEvidenceCache,
) -> Result<ExternalSensorDeviceCollection, String> {
  let Some(collector) = collector else {
    return Err("External sensor devices are unavailable".to_string());
  };

  // A PSU exchange can block up to its timeout, so the read never runs on
  // the async runtime thread.
  let collection = tokio::task::spawn_blocking(move || collector.read())
    .await
    .map_err(|e| format!("Failed to join external sensor device read: {e}"))?;

  report_evidence.record_external_sensor_devices(&collection);
  Ok(to_collection(collection, temperature_unit))
}

fn to_collection(
  collection: core_models::ExternalSensorDeviceCollection,
  temperature_unit: TemperatureUnit,
) -> ExternalSensorDeviceCollection {
  let devices = collection
    .devices
    .into_iter()
    .map(|device| to_device(device, &temperature_unit))
    .collect();
  ExternalSensorDeviceCollection {
    platform_support: collection.platform_support.into(),
    enumeration: collection.enumeration.into(),
    temperature_unit,
    devices,
  }
}

fn to_device(
  device: core_models::ExternalSensorDevice,
  temperature_unit: &TemperatureUnit,
) -> ExternalSensorDevice {
  let channels = device
    .channels()
    .iter()
    .map(|channel| ExternalSensorChannel {
      role: channel.role.into(),
      reading: to_reading(channel.quantity, temperature_unit),
    })
    .collect();
  ExternalSensorDevice {
    key: device.key.as_str().to_owned(),
    kind: device.kind.into(),
    display_name: device.display_name,
    source: device.source,
    availability: device.availability.into(),
    channels,
  }
}

fn to_reading(
  quantity: core_models::ExternalSensorQuantity,
  temperature_unit: &TemperatureUnit,
) -> ExternalSensorReading {
  use core_models::ExternalSensorQuantity as Quantity;

  match quantity {
    Quantity::Temperature(celsius) => ExternalSensorReading::Temperature {
      value: reading(celsius).map(|celsius| to_user_unit(celsius, temperature_unit)),
    },
    Quantity::RotationalSpeed(rpm) => ExternalSensorReading::RotationalSpeed {
      value: reading(rpm),
      status: quantity.fan_speed_status().map(Into::into),
    },
    Quantity::Voltage(volts) => ExternalSensorReading::Voltage {
      value: reading(volts),
    },
    Quantity::Current(amperes) => ExternalSensorReading::Current {
      value: reading(amperes),
    },
    Quantity::Power(watts) => ExternalSensorReading::Power {
      value: reading(watts),
    },
  }
}

fn reading<T>(value: core_models::ExternalSensorValue<T>) -> Option<T> {
  match value {
    core_models::ExternalSensorValue::Reading(value) => Some(value),
    core_models::ExternalSensorValue::Unavailable => None,
  }
}

/// Unrounded: number formatting is the view's.
fn to_user_unit(celsius: f32, temperature_unit: &TemperatureUnit) -> f32 {
  match temperature_unit {
    TemperatureUnit::Celsius => celsius,
    TemperatureUnit::Fahrenheit => celsius * 9.0 / 5.0 + 32.0,
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use hardviz_core::models::{
    ExternalSensorChannelRole as Role, ExternalSensorDeviceAvailability,
    ExternalSensorDeviceEnumeration, ExternalSensorDeviceKey, ExternalSensorDeviceKind,
    ExternalSensorDeviceProviderKind, ExternalSensorDeviceUnavailableReason,
    ExternalSensorQuantity as Quantity,
    ExternalSensorValue::{Reading, Unavailable},
    Rail, SensorSupport,
  };
  use serde_json::json;

  fn channel(role: Role, quantity: Quantity) -> core_models::ExternalSensorChannel {
    core_models::ExternalSensorChannel { role, quantity }
  }

  fn kraken(coolant_celsius: f32) -> core_models::ExternalSensorDevice {
    core_models::ExternalSensorDevice::new(
      ExternalSensorDeviceKey::new("linux-hid:0003:1E71:170E.0003"),
      ExternalSensorDeviceProviderKind::LinuxNzxtKraken2Hwmon,
      ExternalSensorDeviceKind::Cooler,
      "NZXT Kraken X42–X72",
      "kraken2 / Linux hwmon",
      ExternalSensorDeviceAvailability::Available,
      [
        channel(
          Role::Coolant,
          Quantity::Temperature(Reading(coolant_celsius)),
        ),
        channel(Role::Fan, Quantity::RotationalSpeed(Reading(0))),
        channel(Role::Pump, Quantity::RotationalSpeed(Reading(2817))),
      ],
    )
    .unwrap()
  }

  fn psu(
    suffix: &str,
    availability: ExternalSensorDeviceAvailability,
    channels: Vec<core_models::ExternalSensorChannel>,
  ) -> core_models::ExternalSensorDevice {
    core_models::ExternalSensorDevice::new(
      ExternalSensorDeviceKey::new(format!("linux-hid:0003:1B1C:1C05.{suffix}")),
      ExternalSensorDeviceProviderKind::LinuxCorsairPsuHwmon,
      ExternalSensorDeviceKind::PowerSupply,
      "Corsair HX750i",
      "corsairpsu / Linux hwmon",
      availability,
      channels,
    )
    .unwrap()
  }

  fn supported(
    devices: Vec<core_models::ExternalSensorDevice>,
  ) -> core_models::ExternalSensorDeviceCollection {
    core_models::ExternalSensorDeviceCollection {
      platform_support: SensorSupport::Supported,
      enumeration: ExternalSensorDeviceEnumeration::Complete,
      devices,
    }
  }

  #[test]
  fn temperatures_follow_the_user_unit_and_other_quantities_stay_in_si_units() {
    let rail = Role::RailOutput(Rail::Plus12V);
    let collection = supported(vec![
      kraken(30.0),
      psu(
        "0007",
        ExternalSensorDeviceAvailability::Available,
        vec![
          channel(Role::PsuVrm, Quantity::Temperature(Reading(-40.0))),
          channel(Role::AcInput, Quantity::Voltage(Reading(230.5))),
          channel(Role::TotalOutput, Quantity::Power(Reading(312.5))),
          channel(rail, Quantity::Voltage(Reading(12.125))),
          channel(rail, Quantity::Current(Reading(8.5))),
          channel(rail, Quantity::Power(Unavailable)),
        ],
      ),
    ]);

    let dto = to_collection(collection, TemperatureUnit::Fahrenheit);

    assert_eq!(
      serde_json::to_value(dto).unwrap(),
      json!({
        "platformSupport": "supported",
        "enumeration": "complete",
        "temperatureUnit": "F",
        "devices": [
          {
            "key": "linux-hid:0003:1E71:170E.0003",
            "kind": "cooler",
            "displayName": "NZXT Kraken X42–X72",
            "source": "kraken2 / Linux hwmon",
            "availability": {"status": "available"},
            "channels": [
              {"role": {"kind": "coolant"}, "reading": {"quantity": "temperature", "value": 86.0}},
              {"role": {"kind": "fan"}, "reading": {"quantity": "rotationalSpeed", "value": 0, "status": "inactive"}},
              {"role": {"kind": "pump"}, "reading": {"quantity": "rotationalSpeed", "value": 2817, "status": "active"}}
            ]
          },
          {
            "key": "linux-hid:0003:1B1C:1C05.0007",
            "kind": "powerSupply",
            "displayName": "Corsair HX750i",
            "source": "corsairpsu / Linux hwmon",
            "availability": {"status": "available"},
            "channels": [
              {"role": {"kind": "psuVrm"}, "reading": {"quantity": "temperature", "value": -40.0}},
              {"role": {"kind": "acInput"}, "reading": {"quantity": "voltage", "value": 230.5}},
              {"role": {"kind": "totalOutput"}, "reading": {"quantity": "power", "value": 312.5}},
              {"role": {"kind": "railOutput", "rail": "plus12V"}, "reading": {"quantity": "voltage", "value": 12.125}},
              {"role": {"kind": "railOutput", "rail": "plus12V"}, "reading": {"quantity": "current", "value": 8.5}},
              {"role": {"kind": "railOutput", "rail": "plus12V"}, "reading": {"quantity": "power", "value": null}}
            ]
          }
        ]
      }),
    );
  }

  #[test]
  fn celsius_temperatures_pass_through_unrounded() {
    let dto = to_collection(supported(vec![kraken(31.75)]), TemperatureUnit::Celsius);

    assert_eq!(dto.temperature_unit, TemperatureUnit::Celsius);
    assert_eq!(
      dto.devices[0].channels[0].reading,
      ExternalSensorReading::Temperature { value: Some(31.75) }
    );
  }

  #[test]
  fn an_unavailable_device_keeps_its_typed_reason_and_null_values_and_speed_status() {
    let collection = supported(vec![psu(
      "0007",
      ExternalSensorDeviceAvailability::Unavailable {
        reason: ExternalSensorDeviceUnavailableReason::AwaitingFreshReadings,
      },
      vec![
        channel(Role::PsuCase, Quantity::Temperature(Unavailable)),
        channel(Role::Fan, Quantity::RotationalSpeed(Unavailable)),
      ],
    )]);

    let wire =
      serde_json::to_value(to_collection(collection, TemperatureUnit::Celsius)).unwrap();
    let device = &wire["devices"][0];

    assert_eq!(
      device["availability"],
      json!({"status": "unavailable", "reason": "awaitingFreshReadings"})
    );
    assert_eq!(
      device["channels"],
      json!([
        {"role": {"kind": "psuCase"}, "reading": {"quantity": "temperature", "value": null}},
        {"role": {"kind": "fan"}, "reading": {"quantity": "rotationalSpeed", "value": null, "status": null}}
      ])
    );
  }

  #[test]
  fn every_unavailable_reason_reaches_the_wire() {
    use crate::models::external_sensor_device::ExternalSensorDeviceAvailability as WireAvailability;

    for (reason, wire) in [
      (
        ExternalSensorDeviceUnavailableReason::EndpointNotQualified,
        "endpointNotQualified",
      ),
      (
        ExternalSensorDeviceUnavailableReason::AwaitingFreshReadings,
        "awaitingFreshReadings",
      ),
      (
        ExternalSensorDeviceUnavailableReason::NotResponding,
        "notResponding",
      ),
      (
        ExternalSensorDeviceUnavailableReason::NoUsableReadings,
        "noUsableReadings",
      ),
    ] {
      let availability: WireAvailability =
        ExternalSensorDeviceAvailability::Unavailable { reason }.into();
      assert_eq!(
        serde_json::to_value(availability).unwrap(),
        json!({"status": "unavailable", "reason": wire})
      );
    }
  }

  #[test]
  fn identical_psus_keep_their_own_session_keys() {
    let dto = to_collection(
      supported(vec![
        psu("0007", ExternalSensorDeviceAvailability::Available, vec![]),
        psu("0008", ExternalSensorDeviceAvailability::Available, vec![]),
      ]),
      TemperatureUnit::Celsius,
    );

    let keys: Vec<_> = dto
      .devices
      .iter()
      .map(|device| device.key.as_str())
      .collect();
    assert_eq!(
      keys,
      [
        "linux-hid:0003:1B1C:1C05.0007",
        "linux-hid:0003:1B1C:1C05.0008"
      ]
    );
  }

  #[tokio::test]
  async fn a_missing_collector_fails_instead_of_reporting_no_devices() {
    let result = get_external_sensor_devices(
      None,
      TemperatureUnit::Celsius,
      &ReportEvidenceCache::default(),
    )
    .await;

    assert!(result.is_err());
  }

  #[tokio::test]
  async fn a_platform_without_providers_reads_as_unsupported() {
    let collector = Arc::new(ExternalSensorDeviceCollector::new(Vec::new()));

    let dto = get_external_sensor_devices(
      Some(collector),
      TemperatureUnit::Fahrenheit,
      &ReportEvidenceCache::default(),
    )
    .await
    .unwrap();

    assert_eq!(
      serde_json::to_value(dto).unwrap(),
      json!({
        "platformSupport": "unsupported",
        "enumeration": "complete",
        "temperatureUnit": "F",
        "devices": []
      })
    );
  }

  #[test]
  fn a_partial_or_failed_enumeration_reaches_the_wire() {
    for (enumeration, wire) in [
      (ExternalSensorDeviceEnumeration::Partial, "partial"),
      (ExternalSensorDeviceEnumeration::Failed, "failed"),
    ] {
      let collection = core_models::ExternalSensorDeviceCollection {
        enumeration,
        ..supported(vec![])
      };

      let dto = to_collection(collection, TemperatureUnit::Celsius);

      assert_eq!(serde_json::to_value(dto).unwrap()["enumeration"], wire);
    }
  }
}
