//! Experimental NZXT Kraken X42/X52/X62/X72 coolant temperature, fan speed
//! and pump speed through the already bound Linux `nzxt-kraken2` hwmon
//! endpoint, from `docs/specs/sensors/cooler-nzxt-kraken-x42-x72.md`
//! revision 2.
//!
//! The application reads sysfs attributes only. It opens no `hidraw` node,
//! writes nothing, and never loads, binds or unbinds a driver. The driver
//! serves values cached from the cooler's own status reports, so a read
//! causes no USB traffic.
//!
//! The identity gate, the decode and the resume rule are in
//! [`crate::infrastructure::providers::nzxt_kraken2`].

use super::sysfs::{file_identity, is_hwmon_name, resolves_to};
use crate::infrastructure::providers::external_sensor_device::ExternalSensorDeviceProvider;
use crate::infrastructure::providers::nzxt_kraken2::{
  self, Clock, Inputs, Reading, ResumeRule,
};
use crate::models::ExternalSensorDevice;
use std::collections::HashMap;
use std::fs;
use std::io::ErrorKind;
use std::mem::MaybeUninit;
use std::path::{Path, PathBuf};
use std::time::Duration;

const DRIVER: &str = "nzxt-kraken2";
const HWMON_NAME: &str = "kraken2";
/// The channel labels that confirm the driver's channel assignment.
const LABELS: [(&str, &str); 3] = [
  ("temp1_label", "Coolant"),
  ("fan1_label", "Fan"),
  ("fan2_label", "Pump"),
];

/// The system's `CLOCK_MONOTONIC` and `CLOCK_BOOTTIME`.
pub(crate) struct SystemClock;

impl Clock for SystemClock {
  fn monotonic(&self) -> Option<Duration> {
    read_clock(libc::CLOCK_MONOTONIC)
  }

  fn boottime(&self) -> Option<Duration> {
    read_clock(libc::CLOCK_BOOTTIME)
  }
}

fn read_clock(clock: libc::clockid_t) -> Option<Duration> {
  let mut time = MaybeUninit::<libc::timespec>::uninit();
  // SAFETY: `time` is valid, writable storage for one `timespec`.
  if unsafe { libc::clock_gettime(clock, time.as_mut_ptr()) } != 0 {
    return None;
  }
  // SAFETY: `clock_gettime` returned 0, so it initialized `time`.
  let time = unsafe { time.assume_init() };
  Some(Duration::new(
    u64::try_from(time.tv_sec).ok()?,
    u32::try_from(time.tv_nsec).ok()?,
  ))
}

/// Lists every HID device with the X42–X72 identity and reads the qualified
/// ones. Owns each endpoint's resume rule.
pub(crate) struct NzxtKraken2HwmonProvider<C = SystemClock> {
  sysfs: PathBuf,
  clock: C,
  /// The endpoints qualified in the previous sample, by HID device name.
  /// An endpoint missing from one sample, or replaced by a new hwmon node,
  /// starts over with a new resume rule.
  endpoints: HashMap<String, TrackedEndpoint>,
}

impl NzxtKraken2HwmonProvider {
  pub(crate) fn new() -> Self {
    Self::at(PathBuf::from("/sys"), SystemClock)
  }
}

impl<C: Clock> NzxtKraken2HwmonProvider<C> {
  fn at(sysfs: PathBuf, clock: C) -> Self {
    Self {
      sysfs,
      clock,
      endpoints: HashMap::new(),
    }
  }

  fn sample_devices(&mut self) -> Result<Vec<(String, Reading)>, String> {
    // Enumerate before taking the tracked endpoints: a failed listing does not
    // show that the coolers went away, so their resume rules are kept.
    let devices = matching_hid_devices(&self.sysfs)?;
    let mut previous = std::mem::take(&mut self.endpoints);
    let mut readings = Vec::new();
    for (name, device) in devices {
      let Some(endpoint) = qualify(&self.sysfs, &device) else {
        readings.push((name, Reading::NotQualified));
        continue;
      };
      let mut tracked = match previous.remove(&name) {
        Some(tracked) if tracked.endpoint == endpoint => tracked,
        _ => TrackedEndpoint {
          endpoint,
          rule: ResumeRule::default(),
        },
      };
      let reading = match tracked
        .rule
        .sample(&self.clock, || read_inputs(&tracked.endpoint.path))
      {
        Some(inputs) => Reading::Published(inputs),
        None => Reading::Withheld,
      };
      self.endpoints.insert(name.clone(), tracked);
      readings.push((name, reading));
    }
    Ok(readings)
  }
}

impl<C: Clock + Send> ExternalSensorDeviceProvider for NzxtKraken2HwmonProvider<C> {
  fn sample(&mut self) -> Result<Vec<ExternalSensorDevice>, String> {
    self
      .sample_devices()?
      .iter()
      .map(|(name, reading)| {
        nzxt_kraken2::device(name, reading).map_err(|error| error.to_string())
      })
      .collect()
  }
}

struct TrackedEndpoint {
  endpoint: Endpoint,
  rule: ResumeRule,
}

/// A qualified hwmon node. The node identity tells a rebound driver's new
/// node from the old one even when the kernel reuses the path.
#[derive(Debug, PartialEq, Eq)]
struct Endpoint {
  path: PathBuf,
  identity: (u64, u64),
}

/// Every HID device whose sysfs name and `HID_ID` match the X42–X72
/// identity, as its name and canonical path. No HID bus is no device.
fn matching_hid_devices(sysfs: &Path) -> Result<Vec<(String, PathBuf)>, String> {
  let bus = sysfs.join("bus/hid/devices");
  let entries = match fs::read_dir(&bus) {
    Ok(entries) => entries,
    Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
    Err(error) => return Err(format!("Failed to list {}: {error}", bus.display())),
  };
  Ok(
    entries
      .filter_map(|entry| {
        let device = fs::canonicalize(entry.ok()?.path()).ok()?;
        let name = device.file_name()?.to_str()?.to_owned();
        if !nzxt_kraken2::is_device_name(&name) {
          return None;
        }
        let uevent = read_attribute(&device, "uevent")?;
        nzxt_kraken2::has_device_hid_id(&uevent).then_some((name, device))
      })
      .collect(),
  )
}

/// The driver, hwmon ownership and label gates of one identity-matched HID
/// device at its canonical path. Reads no input.
fn qualify(sysfs: &Path, device: &Path) -> Option<Endpoint> {
  if !resolves_to(&device.join("subsystem"), &sysfs.join("bus/hid"))
    || !resolves_to(
      &device.join("driver"),
      &sysfs.join("bus/hid/drivers").join(DRIVER),
    )
  {
    return None;
  }
  let path = only_hwmon_child(device)?;
  let index = path.file_name()?;
  if !resolves_to(&path.join("device"), device)
    || !resolves_to(&sysfs.join("class/hwmon").join(index), &path)
    || read_attribute(&path, "name").as_deref() != Some(HWMON_NAME)
    || !LABELS.iter().all(|(attribute, label)| {
      read_attribute(&path, attribute).as_deref() == Some(*label)
    })
  {
    return None;
  }
  let identity = file_identity(&fs::metadata(&path).ok()?);
  Some(Endpoint { path, identity })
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

/// Each input is read on its own; a failed read affects only its channel.
fn read_inputs(path: &Path) -> Inputs {
  Inputs {
    coolant: read_attribute(path, "temp1_input"),
    fan: read_attribute(path, "fan1_input"),
    pump: read_attribute(path, "fan2_input"),
  }
}

/// Read a sysfs attribute and trim one trailing line ending.
fn read_attribute(directory: &Path, attribute: &str) -> Option<String> {
  let path = directory.join(attribute);
  #[cfg(test)]
  tests::record_read(&path);
  let text = fs::read_to_string(path).ok()?;
  let text = text
    .strip_suffix("\r\n")
    .or_else(|| text.strip_suffix('\n'))
    .unwrap_or(&text);
  Some(text.to_owned())
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::models::{
    ExternalSensorChannelRole, ExternalSensorDeviceAvailability,
    ExternalSensorDeviceUnavailableReason, ExternalSensorQuantity, ExternalSensorValue,
  };
  use std::cell::{Cell, RefCell};
  use std::os::unix::fs::symlink;
  use tempfile::TempDir;

  thread_local! {
    /// Every attribute path that `read_attribute` opened on this test thread.
    static READS: RefCell<Vec<PathBuf>> = const { RefCell::new(Vec::new()) };
  }

  pub(super) fn record_read(path: &Path) {
    READS.with_borrow_mut(|reads| reads.push(path.to_path_buf()));
  }

  /// Drain the read log.
  fn take_reads() -> Vec<PathBuf> {
    READS.take()
  }

  fn input_reads(reads: &[PathBuf]) -> Vec<&PathBuf> {
    reads
      .iter()
      .filter(|path| {
        path
          .file_name()
          .and_then(|name| name.to_str())
          .is_some_and(|name| name.ends_with("_input"))
      })
      .collect()
  }

  /// A clock without suspends: both clocks read the test's current time
  /// plus a fixed boot-time offset.
  struct TestClock {
    now: Cell<Duration>,
  }

  impl Clock for TestClock {
    fn monotonic(&self) -> Option<Duration> {
      Some(self.now.get())
    }

    fn boottime(&self) -> Option<Duration> {
      Some(self.now.get() + Duration::from_secs(10))
    }
  }

  const KRAKEN: &str = "0003:1E71:170E.000B";
  const S13_INPUTS: [&str; 3] = ["32300", "1473", "2196"];

  struct Fixture {
    _directory: TempDir,
    sysfs: PathBuf,
  }

  impl Fixture {
    fn new() -> Self {
      let directory = tempfile::tempdir().unwrap();
      let sysfs = directory.path().canonicalize().unwrap();
      for path in [
        "bus/hid/devices",
        "bus/hid/drivers",
        "class/hwmon",
        "devices",
      ] {
        fs::create_dir_all(sysfs.join(path)).unwrap();
      }
      Self {
        _directory: directory,
        sysfs,
      }
    }

    /// One qualified X42–X72 endpoint with the S13 values.
    fn kraken() -> Self {
      let fixture = Self::new();
      fixture.add_kraken(KRAKEN, "hwmon3");
      fixture
    }

    fn device(&self, name: &str) -> PathBuf {
      self.sysfs.join("devices/usb1/1-4/1-4:1.0").join(name)
    }

    fn node(&self, name: &str, hwmon: &str) -> PathBuf {
      self.device(name).join("hwmon").join(hwmon)
    }

    /// A HID device on the bus, bound to `driver` when given.
    fn add_hid_device(&self, name: &str, hid_id: &str, driver: Option<&str>) {
      let device = self.device(name);
      fs::create_dir_all(&device).unwrap();
      fs::write(
        device.join("uevent"),
        format!("HID_ID={hid_id}\nHID_NAME=NZXT.-Inc. NZXT USB Device\n"),
      )
      .unwrap();
      symlink(self.sysfs.join("bus/hid"), device.join("subsystem")).unwrap();
      symlink(&device, self.sysfs.join("bus/hid/devices").join(name)).unwrap();
      if let Some(driver) = driver {
        let driver = self.sysfs.join("bus/hid/drivers").join(driver);
        fs::create_dir_all(&driver).unwrap();
        symlink(&driver, device.join("driver")).unwrap();
      }
    }

    /// A hwmon child of `name` with its class link and the given chip name.
    fn add_hwmon(&self, name: &str, hwmon: &str, chip: &str) -> PathBuf {
      let node = self.node(name, hwmon);
      fs::create_dir_all(&node).unwrap();
      symlink(self.device(name), node.join("device")).unwrap();
      symlink(&node, self.sysfs.join("class/hwmon").join(hwmon)).unwrap();
      fs::write(node.join("name"), format!("{chip}\n")).unwrap();
      node
    }

    fn write_channels(node: &Path, labels: [&str; 3], inputs: [&str; 3]) {
      for ((channel, label), input) in
        ["temp1", "fan1", "fan2"].iter().zip(labels).zip(inputs)
      {
        fs::write(node.join(format!("{channel}_label")), format!("{label}\n")).unwrap();
        fs::write(node.join(format!("{channel}_input")), format!("{input}\n")).unwrap();
      }
    }

    fn add_kraken(&self, name: &str, hwmon: &str) -> PathBuf {
      self.add_hid_device(name, "0003:00001E71:0000170E", Some(DRIVER));
      let node = self.add_hwmon(name, hwmon, HWMON_NAME);
      Self::write_channels(&node, ["Coolant", "Fan", "Pump"], S13_INPUTS);
      node
    }

    /// Unplug: the HID device, its bus entry and its class link disappear.
    fn remove_kraken(&self, name: &str, hwmon: &str) {
      fs::remove_file(self.sysfs.join("bus/hid/devices").join(name)).unwrap();
      fs::remove_file(self.sysfs.join("class/hwmon").join(hwmon)).unwrap();
      fs::remove_dir_all(self.device(name)).unwrap();
    }

    /// Replace an input file with a directory, which fails to read like an
    /// `ENODATA` input.
    fn fail_input(node: &Path, attribute: &str) {
      let path = node.join(attribute);
      fs::remove_file(&path).unwrap();
      fs::create_dir(path).unwrap();
    }

    fn provider(&self) -> NzxtKraken2HwmonProvider<TestClock> {
      NzxtKraken2HwmonProvider::at(
        self.sysfs.clone(),
        TestClock {
          now: Cell::new(Duration::from_secs(100)),
        },
      )
    }
  }

  impl NzxtKraken2HwmonProvider<TestClock> {
    fn advance(&self, seconds: u64) {
      self
        .clock
        .now
        .set(self.clock.now.get() + Duration::from_secs(seconds));
    }

    /// Samples past the first-observation hold of every endpoint present
    /// now: the first sample records the hold, the next one starts 3 s
    /// later.
    fn sample_past_hold(&mut self) -> Vec<ExternalSensorDevice> {
      self.sample().unwrap();
      self.advance(3);
      self.sample().unwrap()
    }
  }

  type Values = (
    ExternalSensorValue<f32>,
    ExternalSensorValue<u32>,
    ExternalSensorValue<u32>,
  );

  fn values(device: &ExternalSensorDevice) -> Values {
    let speed = |role: ExternalSensorChannelRole| {
      device
        .channels()
        .iter()
        .find(|channel| channel.role == role)
        .map(|channel| match channel.quantity {
          ExternalSensorQuantity::RotationalSpeed(value) => value,
          other => panic!("unexpected quantity {other:?}"),
        })
        .unwrap()
    };
    let coolant = match device.channels()[0].quantity {
      ExternalSensorQuantity::Temperature(value) => value,
      other => panic!("unexpected quantity {other:?}"),
    };
    (
      coolant,
      speed(ExternalSensorChannelRole::Fan),
      speed(ExternalSensorChannelRole::Pump),
    )
  }

  fn s13_values() -> Values {
    (
      ExternalSensorValue::Reading(32.3),
      ExternalSensorValue::Reading(1473),
      ExternalSensorValue::Reading(2196),
    )
  }

  fn unavailable_values() -> Values {
    (
      ExternalSensorValue::Unavailable,
      ExternalSensorValue::Unavailable,
      ExternalSensorValue::Unavailable,
    )
  }

  fn unavailable(
    reason: ExternalSensorDeviceUnavailableReason,
  ) -> ExternalSensorDeviceAvailability {
    ExternalSensorDeviceAvailability::Unavailable { reason }
  }

  fn only(devices: &[ExternalSensorDevice]) -> &ExternalSensorDevice {
    assert_eq!(devices.len(), 1, "{devices:?}");
    &devices[0]
  }

  #[test]
  fn reads_a_qualified_endpoint_past_its_first_observation_hold() {
    let fixture = Fixture::kraken();
    let mut provider = fixture.provider();
    let devices = provider.sample_past_hold();
    let device = only(&devices);

    assert_eq!(device.key.as_str(), "linux-hid:0003:1E71:170E.000B");
    assert_eq!(
      device.availability,
      ExternalSensorDeviceAvailability::Available
    );
    assert_eq!(values(device), s13_values());

    // Only the gate attributes and the three inputs are read.
    take_reads();
    provider.sample().unwrap();
    let node = fixture.node(KRAKEN, "hwmon3");
    let mut reads: Vec<String> = take_reads()
      .iter()
      .map(|path| {
        path
          .strip_prefix(&fixture.sysfs)
          .unwrap()
          .to_str()
          .unwrap()
          .to_owned()
      })
      .collect();
    reads.sort();
    let relative = |attribute: &str| {
      node
        .join(attribute)
        .strip_prefix(&fixture.sysfs)
        .unwrap()
        .to_str()
        .unwrap()
        .to_owned()
    };
    let mut expected: Vec<String> = [
      "name",
      "temp1_label",
      "fan1_label",
      "fan2_label",
      "temp1_input",
      "fan1_input",
      "fan2_input",
    ]
    .into_iter()
    .map(relative)
    .collect();
    expected.push(
      fixture
        .device(KRAKEN)
        .join("uevent")
        .strip_prefix(&fixture.sysfs)
        .unwrap()
        .to_str()
        .unwrap()
        .to_owned(),
    );
    expected.sort();
    assert_eq!(reads, expected);
  }

  #[test]
  fn withholds_a_first_observation_for_3_s() {
    let fixture = Fixture::kraken();
    let mut provider = fixture.provider();

    let first = provider.sample().unwrap();
    assert_eq!(
      only(&first).availability,
      unavailable(ExternalSensorDeviceUnavailableReason::AwaitingFreshReadings)
    );
    assert_eq!(values(only(&first)), unavailable_values());
    provider.advance(2);
    assert_eq!(
      only(&provider.sample().unwrap()).availability,
      unavailable(ExternalSensorDeviceUnavailableReason::AwaitingFreshReadings)
    );
    provider.advance(1);
    assert_eq!(values(only(&provider.sample().unwrap())), s13_values());
  }

  #[test]
  fn a_stopped_fan_is_inactive_and_failed_inputs_stay_per_channel() {
    let fixture = Fixture::kraken();
    let node = fixture.node(KRAKEN, "hwmon3");
    let mut provider = fixture.provider();
    provider.sample_past_hold();

    fs::write(node.join("fan1_input"), "0\n").unwrap();
    assert_eq!(
      values(only(&provider.sample().unwrap())),
      (
        ExternalSensorValue::Reading(32.3),
        ExternalSensorValue::Reading(0),
        ExternalSensorValue::Reading(2196),
      )
    );

    Fixture::fail_input(&node, "temp1_input");
    assert_eq!(
      values(only(&provider.sample().unwrap())),
      (
        ExternalSensorValue::Unavailable,
        ExternalSensorValue::Reading(0),
        ExternalSensorValue::Reading(2196),
      )
    );

    fs::write(node.join("fan2_input"), "65536\n").unwrap();
    assert_eq!(
      values(only(&provider.sample().unwrap())).2,
      ExternalSensorValue::Unavailable
    );
  }

  #[test]
  fn every_failed_input_keeps_the_device_qualified() {
    let fixture = Fixture::kraken();
    let node = fixture.node(KRAKEN, "hwmon3");
    let mut provider = fixture.provider();
    provider.sample_past_hold();

    for attribute in ["temp1_input", "fan1_input", "fan2_input"] {
      Fixture::fail_input(&node, attribute);
    }
    let devices = provider.sample().unwrap();
    assert_eq!(
      only(&devices).availability,
      unavailable(ExternalSensorDeviceUnavailableReason::NoUsableReadings)
    );
    assert_eq!(values(only(&devices)), unavailable_values());

    // Still qualified: values return without a new hold.
    for (attribute, input) in ["temp1_input", "fan1_input", "fan2_input"]
      .into_iter()
      .zip(S13_INPUTS)
    {
      fs::remove_dir(node.join(attribute)).unwrap();
      fs::write(node.join(attribute), format!("{input}\n")).unwrap();
    }
    assert_eq!(values(only(&provider.sample().unwrap())), s13_values());
  }

  #[test]
  fn another_kraken_generation_is_not_in_scope() {
    let fixture = Fixture::new();
    let name = "0003:1E71:2007.0004";
    fixture.add_hid_device(name, "0003:00001E71:00002007", Some(DRIVER));
    let node = fixture.add_hwmon(name, "hwmon3", HWMON_NAME);
    Fixture::write_channels(&node, ["Coolant", "Fan", "Pump"], S13_INPUTS);
    let mut provider = fixture.provider();

    assert_eq!(provider.sample_past_hold(), Vec::new());
    assert!(input_reads(&take_reads()).is_empty());
  }

  #[test]
  fn a_matching_name_with_another_hid_id_is_not_in_scope() {
    let fixture = Fixture::new();
    fixture.add_hid_device(KRAKEN, "0003:00001E71:00002007", Some(DRIVER));
    let node = fixture.add_hwmon(KRAKEN, "hwmon3", HWMON_NAME);
    Fixture::write_channels(&node, ["Coolant", "Fan", "Pump"], S13_INPUTS);

    assert_eq!(fixture.provider().sample_past_hold(), Vec::new());
  }

  #[test]
  fn no_hid_bus_or_no_matching_device_lists_nothing() {
    let directory = tempfile::tempdir().unwrap();
    let mut provider = NzxtKraken2HwmonProvider::at(
      directory.path().to_path_buf(),
      TestClock {
        now: Cell::new(Duration::ZERO),
      },
    );
    assert_eq!(provider.sample(), Ok(Vec::new()));

    assert_eq!(Fixture::new().provider().sample(), Ok(Vec::new()));
    assert!(input_reads(&take_reads()).is_empty());
  }

  fn assert_not_qualified(fixture: &Fixture) {
    take_reads();
    let devices = fixture.provider().sample_past_hold();
    let device = only(&devices);
    assert_eq!(device.key.as_str(), "linux-hid:0003:1E71:170E.000B");
    assert_eq!(
      device.availability,
      unavailable(ExternalSensorDeviceUnavailableReason::EndpointNotQualified)
    );
    assert_eq!(values(device), unavailable_values());
    assert!(input_reads(&take_reads()).is_empty());
  }

  #[test]
  fn a_device_bound_to_another_driver_unbound_or_without_hwmon_is_not_qualified() {
    let other_driver = Fixture::new();
    other_driver.add_hid_device(KRAKEN, "0003:00001E71:0000170E", Some("hid-generic"));
    let node = other_driver.add_hwmon(KRAKEN, "hwmon3", HWMON_NAME);
    Fixture::write_channels(&node, ["Coolant", "Fan", "Pump"], S13_INPUTS);
    assert_not_qualified(&other_driver);

    let unbound = Fixture::new();
    unbound.add_hid_device(KRAKEN, "0003:00001E71:0000170E", None);
    let node = unbound.add_hwmon(KRAKEN, "hwmon3", HWMON_NAME);
    Fixture::write_channels(&node, ["Coolant", "Fan", "Pump"], S13_INPUTS);
    assert_not_qualified(&unbound);

    let without_hwmon = Fixture::new();
    without_hwmon.add_hid_device(KRAKEN, "0003:00001E71:0000170E", Some(DRIVER));
    assert_not_qualified(&without_hwmon);
  }

  #[test]
  fn swapped_fan_and_pump_labels_are_not_qualified() {
    let fixture = Fixture::new();
    fixture.add_hid_device(KRAKEN, "0003:00001E71:0000170E", Some(DRIVER));
    let node = fixture.add_hwmon(KRAKEN, "hwmon3", HWMON_NAME);
    Fixture::write_channels(&node, ["Coolant", "Pump", "Fan"], S13_INPUTS);
    assert_not_qualified(&fixture);
  }

  #[test]
  fn a_wrong_chip_name_is_not_qualified() {
    let fixture = Fixture::new();
    fixture.add_hid_device(KRAKEN, "0003:00001E71:0000170E", Some(DRIVER));
    let node = fixture.add_hwmon(KRAKEN, "hwmon3", "kraken3");
    Fixture::write_channels(&node, ["Coolant", "Fan", "Pump"], S13_INPUTS);
    assert_not_qualified(&fixture);
  }

  #[test]
  fn hwmon_ownership_must_resolve_to_the_device_and_be_unique() {
    let wrong_device = Fixture::kraken();
    let node = wrong_device.node(KRAKEN, "hwmon3");
    fs::remove_file(node.join("device")).unwrap();
    symlink(wrong_device.sysfs.join("devices"), node.join("device")).unwrap();
    assert_not_qualified(&wrong_device);

    let wrong_class = Fixture::kraken();
    let class = wrong_class.sysfs.join("class/hwmon/hwmon3");
    fs::remove_file(&class).unwrap();
    let elsewhere = wrong_class.sysfs.join("devices/virtual/hwmon/hwmon3");
    fs::create_dir_all(&elsewhere).unwrap();
    symlink(&elsewhere, &class).unwrap();
    assert_not_qualified(&wrong_class);

    let two_children = Fixture::kraken();
    let second = two_children.add_hwmon(KRAKEN, "hwmon4", HWMON_NAME);
    Fixture::write_channels(&second, ["Coolant", "Fan", "Pump"], S13_INPUTS);
    assert_not_qualified(&two_children);
  }

  #[test]
  fn two_coolers_stay_separate() {
    let fixture = Fixture::kraken();
    let other = "0003:1E71:170E.000C";
    let node = fixture.add_kraken(other, "hwmon4");
    Fixture::write_channels(&node, ["Coolant", "Fan", "Pump"], ["41500", "0", "2900"]);
    let mut provider = fixture.provider();

    let devices = provider.sample_past_hold();
    let by_key = |key: &str| {
      devices
        .iter()
        .find(|device| device.key.as_str() == key)
        .unwrap()
    };
    assert_eq!(devices.len(), 2);
    assert_eq!(
      values(by_key("linux-hid:0003:1E71:170E.000B")),
      s13_values()
    );
    assert_eq!(
      values(by_key("linux-hid:0003:1E71:170E.000C")),
      (
        ExternalSensorValue::Reading(41.5),
        ExternalSensorValue::Reading(0),
        ExternalSensorValue::Reading(2900),
      )
    );
  }

  #[test]
  fn a_replugged_cooler_is_held_again_after_re_qualification() {
    let fixture = Fixture::kraken();
    let mut provider = fixture.provider();
    assert_eq!(values(only(&provider.sample_past_hold())), s13_values());

    fixture.remove_kraken(KRAKEN, "hwmon3");
    provider.advance(1);
    assert_eq!(provider.sample(), Ok(Vec::new()));

    let replugged = "0003:1E71:170E.000D";
    fixture.add_kraken(replugged, "hwmon5");
    provider.advance(1);
    let devices = provider.sample().unwrap();
    assert_eq!(only(&devices).key.as_str(), "linux-hid:0003:1E71:170E.000D");
    assert_eq!(
      only(&devices).availability,
      unavailable(ExternalSensorDeviceUnavailableReason::AwaitingFreshReadings)
    );
    provider.advance(3);
    assert_eq!(values(only(&provider.sample().unwrap())), s13_values());
  }

  #[test]
  fn an_unbound_then_rebound_driver_is_held_again() {
    let fixture = Fixture::kraken();
    let mut provider = fixture.provider();
    provider.sample_past_hold();

    let driver_link = fixture.device(KRAKEN).join("driver");
    fs::remove_file(&driver_link).unwrap();
    provider.advance(1);
    assert_eq!(
      only(&provider.sample().unwrap()).availability,
      unavailable(ExternalSensorDeviceUnavailableReason::EndpointNotQualified)
    );

    symlink(
      fixture.sysfs.join("bus/hid/drivers").join(DRIVER),
      &driver_link,
    )
    .unwrap();
    provider.advance(1);
    assert_eq!(
      only(&provider.sample().unwrap()).availability,
      unavailable(ExternalSensorDeviceUnavailableReason::AwaitingFreshReadings)
    );
  }

  #[test]
  fn a_failed_listing_keeps_the_resume_rule_and_an_empty_listing_clears_it() {
    let fixture = Fixture::kraken();
    let mut provider = fixture.provider();
    assert_eq!(values(only(&provider.sample_past_hold())), s13_values());
    let listing = fixture.sysfs.join("bus/hid/devices");
    let aside = fixture.sysfs.join("bus/hid/devices-aside");

    // A file where the HID device listing belongs fails to open.
    fs::rename(&listing, &aside).unwrap();
    fs::write(&listing, "").unwrap();
    provider.advance(1);
    assert!(provider.sample().is_err());

    // The cooler is still tracked, so it publishes without a new hold.
    fs::remove_file(&listing).unwrap();
    fs::rename(&aside, &listing).unwrap();
    provider.advance(1);
    assert_eq!(values(only(&provider.sample().unwrap())), s13_values());

    // A listing that opens without the cooler forgets it.
    fs::rename(&listing, &aside).unwrap();
    fs::create_dir(&listing).unwrap();
    provider.advance(1);
    assert_eq!(provider.sample(), Ok(Vec::new()));
    fs::remove_dir(&listing).unwrap();
    fs::rename(&aside, &listing).unwrap();
    provider.advance(1);
    assert_eq!(
      only(&provider.sample().unwrap()).availability,
      unavailable(ExternalSensorDeviceUnavailableReason::AwaitingFreshReadings)
    );
  }

  #[test]
  fn a_replaced_hwmon_node_is_held_again() {
    let fixture = Fixture::kraken();
    let mut provider = fixture.provider();
    provider.sample_past_hold();

    // Move the old node aside so the new one cannot reuse its inode.
    fs::remove_file(fixture.sysfs.join("class/hwmon/hwmon3")).unwrap();
    fs::rename(
      fixture.node(KRAKEN, "hwmon3"),
      fixture.sysfs.join("old-hwmon3"),
    )
    .unwrap();
    let node = fixture.add_hwmon(KRAKEN, "hwmon3", HWMON_NAME);
    Fixture::write_channels(&node, ["Coolant", "Fan", "Pump"], S13_INPUTS);
    provider.advance(1);
    assert_eq!(
      only(&provider.sample().unwrap()).availability,
      unavailable(ExternalSensorDeviceUnavailableReason::AwaitingFreshReadings)
    );
  }
}
