//! Experimental Corsair HXi/RMi PSU readings through the already bound
//! in-tree Linux `corsair-psu` hwmon endpoint.
//!
//! The application reads sysfs attributes only. It writes no attribute,
//! opens no `hidraw` node, reads no debugfs and never loads, binds or unbinds
//! a driver. Labels and `name` cause no PSU traffic, but every input read is a
//! live PSU exchange issued by the kernel driver that can wait up to 250 ms,
//! so the first timeout ends that PSU's sample.

use super::sysfs::{file_identity, is_hwmon_name, resolves_to};
use crate::infrastructure::providers::external_sensor_device::ExternalSensorDeviceProvider;
use crate::models::{
  ExternalSensorChannel, ExternalSensorChannelRole, ExternalSensorDevice,
  ExternalSensorDeviceAvailability, ExternalSensorDeviceKey, ExternalSensorDeviceKind,
  ExternalSensorDeviceProviderKind, ExternalSensorDeviceUnavailableReason,
  ExternalSensorQuantity, ExternalSensorValue, Rail,
};
use std::collections::HashMap;
use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

/// Linux HID sysfs name prefix of a USB (bus `0003`) Corsair (`1B1C`) device.
const HID_NAME_PREFIX: &str = "0003:1B1C:";
/// The kernel driver whose binding defines the ABI and the PSU requests.
const HID_DRIVER: &str = "corsair-psu";
const HWMON_NAME: &str = "corsairpsu";
const SOURCE: &str = "corsairpsu / Linux hwmon";
const KEY_PREFIX: &str = "linux-hid:";
/// Display name of a product id that the identity inventory maps to more
/// than one model.
const FAMILY_NAME: &str = "Corsair HXi/RMi";

/// A listed USB product id. The model is presentation only and never gates
/// a read.
struct Product {
  /// Four uppercase hex digits, as they appear in the HID sysfs name.
  id: &'static str,
  /// The one model behind the id, or `None` for an id shared by several.
  model: Option<&'static str>,
}

impl Product {
  fn display_name(&self) -> String {
    self.model.map_or_else(
      || FAMILY_NAME.to_owned(),
      |model| format!("Corsair {model}"),
    )
  }
}

/// The product ids of the identity gate.
static PRODUCTS: [Product; 15] = [
  Product {
    id: "1C03",
    model: Some("HX550i"),
  },
  Product {
    id: "1C04",
    model: Some("HX650i"),
  },
  Product {
    id: "1C05",
    model: Some("HX750i"),
  },
  Product {
    id: "1C06",
    model: Some("HX850i"),
  },
  Product {
    id: "1C07",
    model: Some("HX1000i"),
  },
  Product {
    id: "1C08",
    model: Some("HX1200i"),
  },
  Product {
    id: "1C09",
    model: Some("RM550i"),
  },
  Product {
    id: "1C0A",
    model: Some("RM650i"),
  },
  Product {
    id: "1C0B",
    model: Some("RM750i"),
  },
  Product {
    id: "1C0C",
    model: Some("RM850i"),
  },
  Product {
    id: "1C0D",
    model: Some("RM1000i"),
  },
  Product {
    id: "1C1E",
    model: Some("HX1000i"),
  },
  // HX1500i first generation, Series 2023 and Series 2025.
  Product {
    id: "1C1F",
    model: None,
  },
  Product {
    id: "1C23",
    model: Some("HX1200i"),
  },
  Product {
    id: "1C27",
    model: Some("HX1200i"),
  },
];

/// Inclusive temperature range in millidegrees Celsius.
const MIN_MILLI_CELSIUS: i64 = -55_000;
const MAX_MILLI_CELSIUS: i64 = 125_000;
/// Inclusive fan range in RPM. Zero is an Inactive Fan Reading.
const MAX_RPM: i64 = 65_535;
/// Voltages are admitted above zero.
const MIN_MILLIVOLTS: i64 = 1;
/// Inclusive power range in microwatts.
const MAX_MICROWATTS: i64 = 2_500_000_000;
const MILLI: f64 = 1_000.0;
const MICRO: f64 = 1_000_000.0;

/// How a channel's sysfs integer converts to its Core unit, and the range
/// it is admitted in.
#[derive(Debug, Clone, Copy)]
enum Conversion {
  /// Millidegrees Celsius to °C.
  Temperature,
  /// RPM.
  Fan,
  /// Millivolts to V, admitted above zero up to the maximum.
  Voltage { max_millivolts: i64 },
  /// Milliamperes to A, admitted from zero up to the maximum.
  Current { max_milliamps: i64 },
  /// Microwatts to W.
  Power,
}

impl Conversion {
  /// Decode a decimal integer, admitting only the channel's inclusive range.
  /// Malformed or out-of-range text is unavailable for this sample. The Core
  /// model has no Invalid value, so such a speed carries no Fan Speed Reading
  /// class.
  fn decode(self, text: &str) -> ExternalSensorQuantity {
    let raw = text.parse::<i64>().ok();
    let admitted = |min: i64, max: i64| raw.filter(|value| (min..=max).contains(value));
    let scaled = |min: i64, max: i64, scale: f64| {
      value(admitted(min, max).map(|value| (value as f64 / scale) as f32))
    };
    match self {
      Self::Temperature => ExternalSensorQuantity::Temperature(scaled(
        MIN_MILLI_CELSIUS,
        MAX_MILLI_CELSIUS,
        MILLI,
      )),
      Self::Fan => ExternalSensorQuantity::RotationalSpeed(value(
        admitted(0, MAX_RPM).and_then(|rpm| u32::try_from(rpm).ok()),
      )),
      Self::Voltage { max_millivolts } => {
        ExternalSensorQuantity::Voltage(scaled(MIN_MILLIVOLTS, max_millivolts, MILLI))
      }
      Self::Current { max_milliamps } => {
        ExternalSensorQuantity::Current(scaled(0, max_milliamps, MILLI))
      }
      Self::Power => ExternalSensorQuantity::Power(scaled(0, MAX_MICROWATTS, MICRO)),
    }
  }

  /// The channel's quantity without a reading. Never zero.
  fn unavailable(self) -> ExternalSensorQuantity {
    use ExternalSensorValue::Unavailable;
    match self {
      Self::Temperature => ExternalSensorQuantity::Temperature(Unavailable),
      Self::Fan => ExternalSensorQuantity::RotationalSpeed(Unavailable),
      Self::Voltage { .. } => ExternalSensorQuantity::Voltage(Unavailable),
      Self::Current { .. } => ExternalSensorQuantity::Current(Unavailable),
      Self::Power => ExternalSensorQuantity::Power(Unavailable),
    }
  }
}

fn value<T>(reading: Option<T>) -> ExternalSensorValue<T> {
  reading.map_or(
    ExternalSensorValue::Unavailable,
    ExternalSensorValue::Reading,
  )
}

/// A scoped hwmon channel.
struct Channel {
  /// The sysfs channel prefix, for example `temp1`.
  attribute: &'static str,
  /// The exact `<attribute>_label` content that qualifies the channel.
  label: &'static str,
  role: ExternalSensorChannelRole,
  conversion: Conversion,
}

const PLUS_12V: ExternalSensorChannelRole =
  ExternalSensorChannelRole::RailOutput(Rail::Plus12V);
const PLUS_5V: ExternalSensorChannelRole =
  ExternalSensorChannelRole::RailOutput(Rail::Plus5V);
const PLUS_3V3: ExternalSensorChannelRole =
  ExternalSensorChannelRole::RailOutput(Rail::Plus3V3);

/// The scoped channels in the specification's read order: the unselected
/// readings first, then each rail's voltage, current and power together.
/// `curr1` (input current), `pwm1` and `pwm1_enable` are queries outside the
/// scope and are never read.
static CHANNELS: [Channel; 14] = [
  Channel {
    attribute: "temp1",
    label: "vrm temp",
    role: ExternalSensorChannelRole::PsuVrm,
    conversion: Conversion::Temperature,
  },
  Channel {
    attribute: "temp2",
    label: "case temp",
    role: ExternalSensorChannelRole::PsuCase,
    conversion: Conversion::Temperature,
  },
  Channel {
    attribute: "fan1",
    label: "psu fan",
    role: ExternalSensorChannelRole::Fan,
    conversion: Conversion::Fan,
  },
  Channel {
    attribute: "in0",
    label: "v_in",
    role: ExternalSensorChannelRole::AcInput,
    conversion: Conversion::Voltage {
      max_millivolts: 300_000,
    },
  },
  Channel {
    attribute: "power1",
    label: "power total",
    role: ExternalSensorChannelRole::TotalOutput,
    conversion: Conversion::Power,
  },
  Channel {
    attribute: "in1",
    label: "v_out +12v",
    role: PLUS_12V,
    conversion: Conversion::Voltage {
      max_millivolts: 18_000,
    },
  },
  Channel {
    attribute: "curr2",
    label: "curr +12v",
    role: PLUS_12V,
    conversion: Conversion::Current {
      max_milliamps: 200_000,
    },
  },
  Channel {
    attribute: "power2",
    label: "power +12v",
    role: PLUS_12V,
    conversion: Conversion::Power,
  },
  Channel {
    attribute: "in2",
    label: "v_out +5v",
    role: PLUS_5V,
    conversion: Conversion::Voltage {
      max_millivolts: 7_500,
    },
  },
  Channel {
    attribute: "curr3",
    label: "curr +5v",
    role: PLUS_5V,
    conversion: Conversion::Current {
      max_milliamps: 50_000,
    },
  },
  Channel {
    attribute: "power3",
    label: "power +5v",
    role: PLUS_5V,
    conversion: Conversion::Power,
  },
  Channel {
    attribute: "in3",
    label: "v_out +3.3v",
    role: PLUS_3V3,
    conversion: Conversion::Voltage {
      max_millivolts: 4_950,
    },
  },
  Channel {
    attribute: "curr4",
    label: "curr +3.3v",
    role: PLUS_3V3,
    conversion: Conversion::Current {
      max_milliamps: 50_000,
    },
  },
  Channel {
    attribute: "power4",
    label: "power +3.3v",
    role: PLUS_3V3,
    conversion: Conversion::Power,
  },
];

/// The outcome of a channel's label check, kept for one qualification.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LabelGate {
  /// No label file: the endpoint does not offer the channel. Omitted.
  Absent,
  /// The label differs from the published one. Unavailable, never read.
  Mismatched,
  Qualified,
}

type Labels = [LabelGate; CHANNELS.len()];

/// A qualified hwmon endpoint. The identities tell a replaced node from the
/// one the labels were read on, even when the kernel reuses its path.
#[derive(Debug, PartialEq, Eq)]
struct Endpoint {
  hwmon: PathBuf,
  identities: [(u64, u64); 3],
}

struct QualifiedEndpoint {
  endpoint: Endpoint,
  labels: Labels,
}

/// Corsair HXi/RMi PSUs behind the bound `corsair-psu` driver. Keeps each
/// qualified endpoint's label qualification between samples and drops it
/// when the endpoint disappears, fails a gate or is replaced, so labels are
/// read again on re-qualification.
pub(crate) struct CorsairPsuHwmon {
  sysfs: PathBuf,
  /// By HID sysfs name.
  qualified: HashMap<String, QualifiedEndpoint>,
}

impl CorsairPsuHwmon {
  pub(crate) fn new() -> Self {
    Self::at(PathBuf::from("/sys"))
  }

  fn at(sysfs: PathBuf) -> Self {
    Self {
      sysfs,
      qualified: HashMap::new(),
    }
  }
}

impl ExternalSensorDeviceProvider for CorsairPsuHwmon {
  fn sample(&mut self) -> Result<Vec<ExternalSensorDevice>, String> {
    let matches = identity_matches(&self.sysfs)?;
    let mut previous = std::mem::take(&mut self.qualified);
    let mut devices = Vec::with_capacity(matches.len());
    for (name, product) in matches {
      let qualification = qualify(&self.sysfs, &name)
        .map(|endpoint| match previous.remove(&name) {
          Some(known) if known.endpoint == endpoint => known,
          _ => {
            let labels = read_labels(&endpoint.hwmon);
            QualifiedEndpoint { endpoint, labels }
          }
        })
        .filter(|qualified| qualified.labels.contains(&LabelGate::Qualified));
      let (availability, channels) = match &qualification {
        Some(qualified) => read_channels(&qualified.endpoint.hwmon, &qualified.labels),
        None => (
          unavailable(ExternalSensorDeviceUnavailableReason::EndpointNotQualified),
          Vec::new(),
        ),
      };
      let device = ExternalSensorDevice::new(
        ExternalSensorDeviceKey::new(format!("{KEY_PREFIX}{name}")),
        ExternalSensorDeviceProviderKind::LinuxCorsairPsuHwmon,
        ExternalSensorDeviceKind::PowerSupply,
        product.display_name(),
        SOURCE,
        availability,
        channels,
      )
      .map_err(|error| error.to_string())?;
      devices.push(device);
      if let Some(qualified) = qualification {
        self.qualified.insert(name, qualified);
      }
    }
    Ok(devices)
  }
}

fn unavailable(
  reason: ExternalSensorDeviceUnavailableReason,
) -> ExternalSensorDeviceAvailability {
  ExternalSensorDeviceAvailability::Unavailable { reason }
}

/// The HID devices whose name and `HID_ID` match a listed identity. A
/// missing HID bus means no device.
fn identity_matches(sysfs: &Path) -> Result<Vec<(String, &'static Product)>, String> {
  let devices = sysfs.join("bus/hid/devices");
  let entries = match fs::read_dir(&devices) {
    Ok(entries) => entries,
    Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
    Err(error) => {
      return Err(format!(
        "Failed to enumerate {}: {error}",
        devices.display()
      ));
    }
  };
  let mut matches = Vec::new();
  for entry in entries {
    let entry = entry
      .map_err(|error| format!("Failed to enumerate {}: {error}", devices.display()))?;
    let Ok(name) = entry.file_name().into_string() else {
      continue;
    };
    if let Some(product) = match_identity(&devices, &name) {
      matches.push((name, product));
    }
  }
  Ok(matches)
}

/// `0003:1B1C:<PID>.<seq>` with a listed `<PID>` and the matching
/// `HID_ID=0003:00001B1C:0000<PID>`. The `HID_ID` check excludes a device
/// added to the driver through `new_id`. The sequence suffix is a session
/// enumeration detail and does not gate.
fn match_identity(devices: &Path, name: &str) -> Option<&'static Product> {
  let (product_id, sequence) = name.strip_prefix(HID_NAME_PREFIX)?.split_once('.')?;
  let product = PRODUCTS.iter().find(|product| product.id == product_id)?;
  if sequence.is_empty() {
    return None;
  }
  let expected = format!("HID_ID=0003:00001B1C:0000{product_id}");
  read_attribute(&devices.join(name), "uevent")
    .ok()?
    .lines()
    .any(|line| line == expected)
    .then_some(product)
}

/// Qualify the HID device's bound driver and its one hwmon child.
fn qualify(sysfs: &Path, name: &str) -> Option<Endpoint> {
  let device = fs::canonicalize(sysfs.join("bus/hid/devices").join(name)).ok()?;
  let driver_link = device.join("driver");
  if device.file_name()?.to_str()? != name
    || !resolves_to(&device.join("subsystem"), &sysfs.join("bus/hid"))
    || !resolves_to(
      &driver_link,
      &sysfs.join("bus/hid/drivers").join(HID_DRIVER),
    )
  {
    return None;
  }
  let hwmon = only_hwmon_child(&device)?;
  if !resolves_to(&hwmon.join("device"), &device)
    || !resolves_to(&sysfs.join("class/hwmon").join(hwmon.file_name()?), &hwmon)
    || read_attribute(&hwmon, "name").ok().as_deref() != Some(HWMON_NAME)
  {
    return None;
  }
  let identities = [
    file_identity(&fs::metadata(&hwmon).ok()?),
    file_identity(&fs::metadata(&device).ok()?),
    file_identity(&fs::symlink_metadata(&driver_link).ok()?),
  ];
  Some(Endpoint { hwmon, identities })
}

/// The device's only `hwmon/hwmonN` child. More than one child is ambiguous.
fn only_hwmon_child(device: &Path) -> Option<PathBuf> {
  let mut child = None;
  for entry in fs::read_dir(device.join("hwmon")).ok()? {
    let entry = entry.ok()?;
    if !entry.file_name().to_str().is_some_and(is_hwmon_name) {
      continue;
    }
    if child.replace(entry.path()).is_some() {
      return None;
    }
  }
  child
}

/// Check every scoped channel's label once. A missing label file means the
/// endpoint does not offer the channel; any other unreadable label cannot be
/// confirmed and counts as mismatched.
fn read_labels(hwmon: &Path) -> Labels {
  std::array::from_fn(|index| {
    let channel = &CHANNELS[index];
    match read_attribute(hwmon, &format!("{}_label", channel.attribute)) {
      Ok(label) if label == channel.label => LabelGate::Qualified,
      Err(error) if error.kind() == ErrorKind::NotFound => LabelGate::Absent,
      _ => LabelGate::Mismatched,
    }
  })
}

/// Read the qualified inputs one at a time in [`CHANNELS`] order. A failed
/// read makes only that channel unavailable, except a timeout: it makes that
/// and every remaining channel unavailable and nothing more is read from the
/// PSU in this sample.
fn read_channels(
  hwmon: &Path,
  labels: &Labels,
) -> (ExternalSensorDeviceAvailability, Vec<ExternalSensorChannel>) {
  let mut timed_out = false;
  let mut channels = Vec::new();
  for (channel, gate) in CHANNELS.iter().zip(labels) {
    let quantity = match gate {
      LabelGate::Absent => continue,
      LabelGate::Mismatched => channel.conversion.unavailable(),
      LabelGate::Qualified if timed_out => channel.conversion.unavailable(),
      LabelGate::Qualified => {
        match read_attribute(hwmon, &format!("{}_input", channel.attribute)) {
          Ok(text) => channel.conversion.decode(&text),
          Err(error) => {
            timed_out = error.kind() == ErrorKind::TimedOut;
            channel.conversion.unavailable()
          }
        }
      }
    };
    channels.push(ExternalSensorChannel {
      role: channel.role,
      quantity,
    });
  }

  let availability = if timed_out {
    unavailable(ExternalSensorDeviceUnavailableReason::NotResponding)
  } else if channels
    .iter()
    .any(|channel| has_reading(&channel.quantity))
  {
    ExternalSensorDeviceAvailability::Available
  } else {
    unavailable(ExternalSensorDeviceUnavailableReason::NoUsableReadings)
  };
  (availability, channels)
}

fn has_reading(quantity: &ExternalSensorQuantity) -> bool {
  use ExternalSensorValue::Reading;
  matches!(
    quantity,
    ExternalSensorQuantity::Temperature(Reading(_))
      | ExternalSensorQuantity::RotationalSpeed(Reading(_))
      | ExternalSensorQuantity::Voltage(Reading(_))
      | ExternalSensorQuantity::Current(Reading(_))
      | ExternalSensorQuantity::Power(Reading(_))
  )
}

/// Read a sysfs attribute and trim its trailing line ending.
fn read_attribute(directory: &Path, attribute: &str) -> io::Result<String> {
  let path = directory.join(attribute);
  #[cfg(test)]
  tests::record_read(&path)?;
  let mut text = fs::read_to_string(path)?;
  text.truncate(text.trim_end_matches(['\r', '\n']).len());
  Ok(text)
}

#[cfg(test)]
mod tests;
