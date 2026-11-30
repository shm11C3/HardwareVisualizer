//! Wire DTOs for External Sensor Devices (#2527, #2531).
//!
//! Hand-written rather than generated (ADR 0009): temperatures are converted
//! to the user's unit, and channels flatten the Core value enum into a
//! nullable value. Device power stays in these DTOs and never in Power Draw.

use crate::enums::settings::TemperatureUnit;
use crate::models::hardware::{FanSpeedStatus, SensorSupport};
use hardviz_core::models as core_models;
use serde::Serialize;
use specta::Type;

/// This platform's External Sensor Devices with temperatures in `temperatureUnit`. An empty `devices` list means no matching device was found only when `platformSupport` is `supported` and `enumeration` is `complete`.
#[derive(Debug, Clone, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ExternalSensorDeviceCollection {
  pub platform_support: SensorSupport,
  pub enumeration: ExternalSensorDeviceEnumeration,
  pub temperature_unit: TemperatureUnit,
  pub devices: Vec<ExternalSensorDevice>,
}

/// Whether every provider answered this read. `partial` lists only the devices of the providers that answered; `failed` means none answered, so the panel shows a load failure rather than an empty state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum ExternalSensorDeviceEnumeration {
  Complete,
  Partial,
  Failed,
}

/// One USB-attached cooling or power device and its readings for this sample.
#[derive(Debug, Clone, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ExternalSensorDevice {
  /// Session-local key, valid only while the device is listed. Never persist it or treat it as a device identity.
  pub key: String,
  pub kind: ExternalSensorDeviceKind,
  pub display_name: String,
  /// Sensor Source Label, for example `kraken2 / Linux hwmon`.
  pub source: String,
  pub availability: ExternalSensorDeviceAvailability,
  pub channels: Vec<ExternalSensorChannel>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum ExternalSensorDeviceKind {
  Cooler,
  PowerSupply,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
#[serde(
  tag = "status",
  rename_all = "camelCase",
  rename_all_fields = "camelCase"
)]
pub enum ExternalSensorDeviceAvailability {
  Available,
  Unavailable {
    reason: ExternalSensorDeviceUnavailableReason,
  },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum ExternalSensorDeviceUnavailableReason {
  EndpointNotQualified,
  AwaitingFreshReadings,
  NotResponding,
  NoUsableReadings,
}

/// One role-tagged reading of an External Sensor Device.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ExternalSensorChannel {
  pub role: ExternalSensorChannelRole,
  pub reading: ExternalSensorReading,
}

/// What a channel measures on its device. `totalOutput` is the PSU's reported total DC output, not wall power and not Power Draw.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
#[serde(
  tag = "kind",
  rename_all = "camelCase",
  rename_all_fields = "camelCase"
)]
pub enum ExternalSensorChannelRole {
  Coolant,
  PsuVrm,
  PsuCase,
  Fan,
  Pump,
  AcInput,
  TotalOutput,
  RailOutput { rail: Rail },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum Rail {
  Plus12V,
  Plus5V,
  Plus3V3,
}

/// A channel's quantity and value. `value` is `null` when the channel is unavailable in this sample, never zero, and a rotational speed's `status` is then `null` too. Temperature is in the collection's `temperatureUnit`; the other units are RPM, V, A and W.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Type)]
#[serde(
  tag = "quantity",
  rename_all = "camelCase",
  rename_all_fields = "camelCase"
)]
pub enum ExternalSensorReading {
  Temperature {
    value: Option<f32>,
  },
  RotationalSpeed {
    value: Option<u32>,
    status: Option<FanSpeedStatus>,
  },
  Voltage {
    value: Option<f32>,
  },
  Current {
    value: Option<f32>,
  },
  Power {
    value: Option<f32>,
  },
}

impl From<core_models::ExternalSensorDeviceEnumeration>
  for ExternalSensorDeviceEnumeration
{
  fn from(src: core_models::ExternalSensorDeviceEnumeration) -> Self {
    match src {
      core_models::ExternalSensorDeviceEnumeration::Complete => Self::Complete,
      core_models::ExternalSensorDeviceEnumeration::Partial => Self::Partial,
      core_models::ExternalSensorDeviceEnumeration::Failed => Self::Failed,
    }
  }
}

impl From<core_models::ExternalSensorDeviceKind> for ExternalSensorDeviceKind {
  fn from(src: core_models::ExternalSensorDeviceKind) -> Self {
    match src {
      core_models::ExternalSensorDeviceKind::Cooler => Self::Cooler,
      core_models::ExternalSensorDeviceKind::PowerSupply => Self::PowerSupply,
    }
  }
}

impl From<core_models::ExternalSensorDeviceAvailability>
  for ExternalSensorDeviceAvailability
{
  fn from(src: core_models::ExternalSensorDeviceAvailability) -> Self {
    match src {
      core_models::ExternalSensorDeviceAvailability::Available => Self::Available,
      core_models::ExternalSensorDeviceAvailability::Unavailable { reason } => {
        Self::Unavailable {
          reason: reason.into(),
        }
      }
    }
  }
}

impl From<core_models::ExternalSensorDeviceUnavailableReason>
  for ExternalSensorDeviceUnavailableReason
{
  fn from(src: core_models::ExternalSensorDeviceUnavailableReason) -> Self {
    match src {
      core_models::ExternalSensorDeviceUnavailableReason::EndpointNotQualified => {
        Self::EndpointNotQualified
      }
      core_models::ExternalSensorDeviceUnavailableReason::AwaitingFreshReadings => {
        Self::AwaitingFreshReadings
      }
      core_models::ExternalSensorDeviceUnavailableReason::NotResponding => {
        Self::NotResponding
      }
      core_models::ExternalSensorDeviceUnavailableReason::NoUsableReadings => {
        Self::NoUsableReadings
      }
    }
  }
}

impl From<core_models::ExternalSensorChannelRole> for ExternalSensorChannelRole {
  fn from(src: core_models::ExternalSensorChannelRole) -> Self {
    match src {
      core_models::ExternalSensorChannelRole::Coolant => Self::Coolant,
      core_models::ExternalSensorChannelRole::PsuVrm => Self::PsuVrm,
      core_models::ExternalSensorChannelRole::PsuCase => Self::PsuCase,
      core_models::ExternalSensorChannelRole::Fan => Self::Fan,
      core_models::ExternalSensorChannelRole::Pump => Self::Pump,
      core_models::ExternalSensorChannelRole::AcInput => Self::AcInput,
      core_models::ExternalSensorChannelRole::TotalOutput => Self::TotalOutput,
      core_models::ExternalSensorChannelRole::RailOutput(rail) => {
        Self::RailOutput { rail: rail.into() }
      }
    }
  }
}

impl From<core_models::Rail> for Rail {
  fn from(src: core_models::Rail) -> Self {
    match src {
      core_models::Rail::Plus12V => Self::Plus12V,
      core_models::Rail::Plus5V => Self::Plus5V,
      core_models::Rail::Plus3V3 => Self::Plus3V3,
    }
  }
}
