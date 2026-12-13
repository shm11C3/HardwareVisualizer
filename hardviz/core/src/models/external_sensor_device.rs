//! External Sensor Device model (#2527, #2531).
//!
//! A USB-attached cooling or power device whose live readings belong to that
//! device and never to the motherboard lists, Power Draw or the Hardware
//! Archive. Values are raw SI units; the App converts temperature to the
//! user's unit. See `docs/design/external-sensor-devices.md`.

use super::{FanSpeedStatus, SensorSupport};

/// Session-local key of one External Sensor Device, built from the provider
/// and the sysfs name of the qualifying HID device, for example
/// `linux-hid:0003:1B1C:1C05.0007`.
///
/// Opaque and valid only while the device is listed: the HID sequence suffix
/// changes across reboots and re-plugs, so the key is never persisted and is
/// not a stable device identity.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ExternalSensorDeviceKey(String);

impl ExternalSensorDeviceKey {
  pub fn new(key: impl Into<String>) -> Self {
    Self(key.into())
  }

  pub fn as_str(&self) -> &str {
    &self.0
  }
}

/// Which provider listed an External Sensor Device, one variant per pinned
/// sensor spec. Consumers that report on a provider, such as the Hardware
/// Compatibility Report, match on this instead of on the Sensor Source
/// Label, which is display text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ExternalSensorDeviceProviderKind {
  /// NZXT Kraken X42–X72 through the Linux `nzxt-kraken2` hwmon driver.
  LinuxNzxtKraken2Hwmon,
  /// Corsair HXi/RMi PSUs through the Linux `corsair-psu` hwmon driver.
  LinuxCorsairPsuHwmon,
  /// NZXT Kraken 2023 Elite through a passive, shared read-only Windows HID
  /// read of the status reports another program requests.
  WindowsNzxtKrakenEliteHid,
}

/// What an External Sensor Device is. Variant order is the listing order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ExternalSensorDeviceKind {
  Cooler,
  PowerSupply,
}

/// Why a listed External Sensor Device has no readings in this sample.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExternalSensorDeviceUnavailableReason {
  /// The HID identity matches but the driver, hwmon ownership or label gate
  /// fails.
  EndpointNotQualified,
  /// The provider holds readings back until fresh ones arrive: first
  /// observation, re-qualification or a detected suspend.
  AwaitingFreshReadings,
  /// The device hit its timeout limit in this sample.
  NotResponding,
  /// Every channel of the sample is unavailable or out of range.
  NoUsableReadings,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExternalSensorDeviceAvailability {
  Available,
  Unavailable {
    reason: ExternalSensorDeviceUnavailableReason,
  },
}

/// A PSU output rail.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Rail {
  Plus12V,
  Plus5V,
  Plus3V3,
}

/// What a channel measures on its device.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ExternalSensorChannelRole {
  /// Cooler coolant (liquid) temperature.
  Coolant,
  /// PSU VRM temperature.
  PsuVrm,
  /// PSU case temperature.
  PsuCase,
  Fan,
  Pump,
  /// PSU AC input.
  AcInput,
  /// The PSU's reported total DC output. Not wall power and not Power Draw.
  TotalOutput,
  /// One PSU output rail.
  RailOutput(Rail),
}

/// One channel value in this sample. A channel the endpoint offers but that
/// failed, timed out or fell outside its admitted range is `Unavailable`,
/// never zero.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ExternalSensorValue<T> {
  Reading(T),
  Unavailable,
}

/// A channel's quantity, carrying its value in the Core unit.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ExternalSensorQuantity {
  /// Degrees Celsius.
  Temperature(ExternalSensorValue<f32>),
  /// Revolutions per minute; see [`Self::fan_speed_status`].
  RotationalSpeed(ExternalSensorValue<u32>),
  /// Volts.
  Voltage(ExternalSensorValue<f32>),
  /// Amperes.
  Current(ExternalSensorValue<f32>),
  /// Watts.
  Power(ExternalSensorValue<f32>),
}

/// The quantity a channel measures, without its value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ExternalSensorQuantityKind {
  Temperature,
  RotationalSpeed,
  Voltage,
  Current,
  Power,
}

impl ExternalSensorQuantity {
  pub fn kind(&self) -> ExternalSensorQuantityKind {
    match self {
      Self::Temperature(_) => ExternalSensorQuantityKind::Temperature,
      Self::RotationalSpeed(_) => ExternalSensorQuantityKind::RotationalSpeed,
      Self::Voltage(_) => ExternalSensorQuantityKind::Voltage,
      Self::Current(_) => ExternalSensorQuantityKind::Current,
      Self::Power(_) => ExternalSensorQuantityKind::Power,
    }
  }

  /// The Fan Speed Reading class of a speed reading: 0 RPM is Inactive and a
  /// positive value is Active. `None` when the speed is Unavailable, because
  /// a read failure or timeout is not an Invalid reading, and for every other
  /// quantity.
  pub fn fan_speed_status(&self) -> Option<FanSpeedStatus> {
    match self {
      Self::RotationalSpeed(ExternalSensorValue::Reading(0)) => {
        Some(FanSpeedStatus::Inactive)
      }
      Self::RotationalSpeed(ExternalSensorValue::Reading(_)) => {
        Some(FanSpeedStatus::Active)
      }
      Self::RotationalSpeed(ExternalSensorValue::Unavailable) => None,
      _ => None,
    }
  }
}

/// One role-tagged reading of an External Sensor Device.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ExternalSensorChannel {
  pub role: ExternalSensorChannelRole,
  pub quantity: ExternalSensorQuantity,
}

/// A device was given two channels with the same role (including rail) and
/// quantity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("Duplicate external sensor channel: {role:?} {quantity:?}")]
pub struct DuplicateExternalSensorChannel {
  pub role: ExternalSensorChannelRole,
  pub quantity: ExternalSensorQuantityKind,
}

/// One identity-matched endpoint of an External Sensor Device provider.
#[derive(Debug, Clone, PartialEq)]
pub struct ExternalSensorDevice {
  pub key: ExternalSensorDeviceKey,
  pub provider: ExternalSensorDeviceProviderKind,
  pub kind: ExternalSensorDeviceKind,
  /// Model or family name. Presentation only; never gates a read.
  pub display_name: String,
  /// Sensor Source Label, for example `kraken2 / Linux hwmon`.
  pub source: String,
  pub availability: ExternalSensorDeviceAvailability,
  /// At most one channel per role (including rail) and quantity.
  channels: Vec<ExternalSensorChannel>,
}

impl ExternalSensorDevice {
  /// Builds a device, refusing a second channel with the same role and
  /// quantity so a rail keeps exactly one voltage, current and power channel.
  pub fn new(
    key: ExternalSensorDeviceKey,
    provider: ExternalSensorDeviceProviderKind,
    kind: ExternalSensorDeviceKind,
    display_name: impl Into<String>,
    source: impl Into<String>,
    availability: ExternalSensorDeviceAvailability,
    channels: impl IntoIterator<Item = ExternalSensorChannel>,
  ) -> Result<Self, DuplicateExternalSensorChannel> {
    let mut accepted: Vec<ExternalSensorChannel> = Vec::new();
    for channel in channels {
      let quantity = channel.quantity.kind();
      if accepted.iter().any(|existing| {
        existing.role == channel.role && existing.quantity.kind() == quantity
      }) {
        return Err(DuplicateExternalSensorChannel {
          role: channel.role,
          quantity,
        });
      }
      accepted.push(channel);
    }
    Ok(Self {
      key,
      provider,
      kind,
      display_name: display_name.into(),
      source: source.into(),
      availability,
      channels: accepted,
    })
  }

  pub fn channels(&self) -> &[ExternalSensorChannel] {
    &self.channels
  }
}

/// Whether every provider answered the collection pass. `Partial` keeps the
/// devices of the providers that answered. `Failed` means no provider
/// answered, so an empty device list does not mean that no device is present.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ExternalSensorDeviceEnumeration {
  #[default]
  Complete,
  Partial,
  Failed,
}

/// This platform's External Sensor Devices. `Unsupported` when the platform
/// has no External Sensor Device provider. When `Supported` and the
/// enumeration is `Complete`, an empty device list means no matching device
/// was found.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ExternalSensorDeviceCollection {
  pub platform_support: SensorSupport,
  pub enumeration: ExternalSensorDeviceEnumeration,
  pub devices: Vec<ExternalSensorDevice>,
}

impl ExternalSensorDeviceCollection {
  pub fn unsupported() -> Self {
    Self {
      platform_support: SensorSupport::Unsupported,
      enumeration: ExternalSensorDeviceEnumeration::Complete,
      devices: Vec::new(),
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn channel(
    role: ExternalSensorChannelRole,
    quantity: ExternalSensorQuantity,
  ) -> ExternalSensorChannel {
    ExternalSensorChannel { role, quantity }
  }

  fn psu(
    channels: Vec<ExternalSensorChannel>,
  ) -> Result<ExternalSensorDevice, DuplicateExternalSensorChannel> {
    ExternalSensorDevice::new(
      ExternalSensorDeviceKey::new("linux-hid:0003:1B1C:1C05.0007"),
      ExternalSensorDeviceProviderKind::LinuxCorsairPsuHwmon,
      ExternalSensorDeviceKind::PowerSupply,
      "Corsair HX750i",
      "corsairpsu / Linux hwmon",
      ExternalSensorDeviceAvailability::Available,
      channels,
    )
  }

  #[test]
  fn a_rail_keeps_its_voltage_current_and_power_side_by_side() {
    let rail = ExternalSensorChannelRole::RailOutput(Rail::Plus12V);
    let device = psu(vec![
      channel(
        rail,
        ExternalSensorQuantity::Voltage(ExternalSensorValue::Reading(12.1)),
      ),
      channel(
        rail,
        ExternalSensorQuantity::Current(ExternalSensorValue::Reading(8.5)),
      ),
      channel(
        rail,
        ExternalSensorQuantity::Power(ExternalSensorValue::Unavailable),
      ),
      channel(
        ExternalSensorChannelRole::RailOutput(Rail::Plus5V),
        ExternalSensorQuantity::Voltage(ExternalSensorValue::Reading(5.0)),
      ),
    ])
    .expect("distinct role and quantity triples");

    assert_eq!(device.channels().len(), 4);
  }

  #[test]
  fn a_second_channel_with_the_same_role_rail_and_quantity_is_refused() {
    let rail = ExternalSensorChannelRole::RailOutput(Rail::Plus3V3);
    let result = psu(vec![
      channel(
        rail,
        ExternalSensorQuantity::Voltage(ExternalSensorValue::Reading(3.3)),
      ),
      channel(
        rail,
        ExternalSensorQuantity::Voltage(ExternalSensorValue::Unavailable),
      ),
    ]);

    assert_eq!(
      result,
      Err(DuplicateExternalSensorChannel {
        role: rail,
        quantity: ExternalSensorQuantityKind::Voltage,
      })
    );
  }

  #[test]
  fn speed_channels_reuse_the_fan_speed_reading_classes() {
    let speed = ExternalSensorQuantity::RotationalSpeed;
    assert_eq!(
      speed(ExternalSensorValue::Reading(0)).fan_speed_status(),
      Some(FanSpeedStatus::Inactive)
    );
    assert_eq!(
      speed(ExternalSensorValue::Reading(1450)).fan_speed_status(),
      Some(FanSpeedStatus::Active)
    );
    assert_eq!(
      ExternalSensorQuantity::Temperature(ExternalSensorValue::Reading(31.5))
        .fan_speed_status(),
      None
    );
  }

  #[test]
  fn an_unavailable_speed_has_no_fan_speed_status() {
    assert_eq!(
      ExternalSensorQuantity::RotationalSpeed(ExternalSensorValue::Unavailable)
        .fan_speed_status(),
      None
    );
  }
}
