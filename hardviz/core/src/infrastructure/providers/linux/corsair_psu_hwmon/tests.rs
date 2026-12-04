//! Synthetic sysfs fixtures for the specification's "Synthetic fixture
//! acceptance" set. Every fixture is a temporary directory tree; read
//! failures such as `ETIMEDOUT` are injected per path.

use super::*;
use crate::models::FanSpeedStatus;
use std::cell::RefCell;
use std::os::unix::fs::symlink;
use tempfile::TempDir;

const EIO: i32 = 5;
const EOPNOTSUPP: i32 = 95;
const ETIMEDOUT: i32 = 110;

thread_local! {
  /// Every attribute path that `read_attribute` opened on this test thread.
  static READS: RefCell<Vec<PathBuf>> = const { RefCell::new(Vec::new()) };
  /// The errno that reading a path fails with on this test thread.
  static FAULTS: RefCell<HashMap<PathBuf, i32>> = RefCell::new(HashMap::new());
}

pub(super) fn record_read(path: &Path) -> io::Result<()> {
  READS.with_borrow_mut(|reads| reads.push(path.to_path_buf()));
  match FAULTS.with_borrow(|faults| faults.get(path).copied()) {
    Some(errno) => Err(io::Error::from_raw_os_error(errno)),
    None => Ok(()),
  }
}

fn fail(path: PathBuf, errno: i32) {
  FAULTS.with_borrow_mut(|faults| faults.insert(path, errno));
}

fn clear_faults() {
  FAULTS.with_borrow_mut(HashMap::clear);
}

/// The RM650i of the S9 observation.
const S9_NAME: &str = "0003:1B1C:1C0A.0003";
/// Two identical HX750i PSUs that differ only in the HID sequence suffix.
const HX750I_A: &str = "0003:1B1C:1C05.0007";
const HX750I_B: &str = "0003:1B1C:1C05.0008";
/// The S9 inputs in [`CHANNELS`] order.
const S9_INPUTS: [&str; 14] = [
  "47500", "39200", "0", "230000", "84000000", "12230", "3750", "44000000", "5050",
  "4880", "24000000", "3300", "5440", "17500000",
];
/// The parent of every fixture HID device.
const USB_INTERFACE: &str = "devices/pci0000:00/0000:00:14.0/usb1/1-4/1-4:1.0";

struct Fixture {
  _directory: TempDir,
  sysfs: PathBuf,
  provider: CorsairPsuHwmon,
}

impl Fixture {
  fn new() -> Self {
    clear_faults();
    READS.take();
    let directory = tempfile::tempdir().unwrap();
    let sysfs = directory.path().canonicalize().unwrap();
    for path in [
      "bus/hid/devices",
      "bus/hid/drivers/corsair-psu",
      "bus/hid/drivers/hid-generic",
      "class/hwmon",
    ] {
      fs::create_dir_all(sysfs.join(path)).unwrap();
    }
    let provider = CorsairPsuHwmon::at(sysfs.clone());
    Self {
      _directory: directory,
      sysfs,
      provider,
    }
  }

  fn device(&self, name: &str) -> PathBuf {
    self.sysfs.join(USB_INTERFACE).join(name)
  }

  /// A HID device on the HID bus with the given `HID_ID`, bound to `driver`.
  fn add_hid(&self, name: &str, hid_id: &str, driver: Option<&str>) -> PathBuf {
    let device = self.device(name);
    fs::create_dir_all(&device).unwrap();
    fs::write(
      device.join("uevent"),
      format!("HID_ID={hid_id}\nHID_NAME=CORSAIR PSU\nHID_UNIQ=\n"),
    )
    .unwrap();
    symlink(self.sysfs.join("bus/hid"), device.join("subsystem")).unwrap();
    if let Some(driver) = driver {
      symlink(
        self.sysfs.join("bus/hid/drivers").join(driver),
        device.join("driver"),
      )
      .unwrap();
    }
    symlink(&device, self.sysfs.join("bus/hid/devices").join(name)).unwrap();
    device
  }

  /// A `corsairpsu` hwmon child of `device` with its class link.
  fn add_hwmon(&self, device: &Path, hwmon: &str) -> PathBuf {
    let node = device.join("hwmon").join(hwmon);
    fs::create_dir_all(&node).unwrap();
    fs::write(node.join("name"), format!("{HWMON_NAME}\n")).unwrap();
    symlink(device, node.join("device")).unwrap();
    symlink(&node, self.sysfs.join("class/hwmon").join(hwmon)).unwrap();
    node
  }

  /// A qualified endpoint with all fourteen labels and the S9 inputs.
  fn add_psu(&self, name: &str, hwmon: &str) -> PathBuf {
    let device = self.add_hid(name, &hid_id_of(name), Some(HID_DRIVER));
    let node = self.add_hwmon(&device, hwmon);
    write_channels(&node);
    node
  }

  fn remove_psu(&self, name: &str, hwmon: &str) {
    fs::remove_file(self.sysfs.join("bus/hid/devices").join(name)).unwrap();
    fs::remove_file(self.sysfs.join("class/hwmon").join(hwmon)).unwrap();
    fs::remove_dir_all(self.device(name)).unwrap();
  }

  fn sample(&mut self) -> Vec<ExternalSensorDevice> {
    let mut devices = self.provider.sample().unwrap();
    devices.sort_by(|a, b| a.key.cmp(&b.key));
    devices
  }

  /// Drain the read log and return every path opened, relative to sysfs.
  fn reads(&self) -> Vec<String> {
    READS
      .take()
      .into_iter()
      .map(|path| {
        path
          .strip_prefix(&self.sysfs)
          .unwrap()
          .to_str()
          .unwrap()
          .to_owned()
      })
      .collect()
  }
}

fn hid_id_of(name: &str) -> String {
  let product_id = &name[HID_NAME_PREFIX.len()..HID_NAME_PREFIX.len() + 4];
  format!("0003:00001B1C:0000{product_id}")
}

fn write(node: &Path, attribute: &str, value: &str) {
  fs::write(node.join(attribute), format!("{value}\n")).unwrap();
}

fn write_channels(node: &Path) {
  for (channel, input) in CHANNELS.iter().zip(S9_INPUTS) {
    write(node, &format!("{}_label", channel.attribute), channel.label);
    write(node, &format!("{}_input", channel.attribute), input);
  }
}

/// Drain the read log and return the attributes opened under `node`.
fn node_reads(node: &Path) -> Vec<String> {
  READS
    .take()
    .into_iter()
    .filter_map(|path| {
      let attribute = path.strip_prefix(node).ok()?;
      Some(attribute.to_str()?.to_owned())
    })
    .collect()
}

fn input_reads(node: &Path) -> Vec<String> {
  node_reads(node)
    .into_iter()
    .filter(|attribute| attribute.ends_with("_input"))
    .collect()
}

fn attributes(suffix: &str) -> Vec<String> {
  CHANNELS
    .iter()
    .map(|channel| format!("{}_{suffix}", channel.attribute))
    .collect()
}

fn index_of(attribute: &str) -> usize {
  CHANNELS
    .iter()
    .position(|channel| channel.attribute == attribute)
    .unwrap()
}

fn channel(
  role: ExternalSensorChannelRole,
  quantity: ExternalSensorQuantity,
) -> ExternalSensorChannel {
  ExternalSensorChannel { role, quantity }
}

/// The S9 values of the first acceptance case.
fn s9_channels() -> Vec<ExternalSensorChannel> {
  use ExternalSensorChannelRole::{AcInput, Fan, PsuCase, PsuVrm, TotalOutput};
  use ExternalSensorQuantity::{Current, Power, RotationalSpeed, Temperature, Voltage};
  use ExternalSensorValue::Reading;
  vec![
    channel(PsuVrm, Temperature(Reading(47.5))),
    channel(PsuCase, Temperature(Reading(39.2))),
    channel(Fan, RotationalSpeed(Reading(0))),
    channel(AcInput, Voltage(Reading(230.0))),
    channel(TotalOutput, Power(Reading(84.0))),
    channel(PLUS_12V, Voltage(Reading(12.23))),
    channel(PLUS_12V, Current(Reading(3.75))),
    channel(PLUS_12V, Power(Reading(44.0))),
    channel(PLUS_5V, Voltage(Reading(5.05))),
    channel(PLUS_5V, Current(Reading(4.88))),
    channel(PLUS_5V, Power(Reading(24.0))),
    channel(PLUS_3V3, Voltage(Reading(3.3))),
    channel(PLUS_3V3, Current(Reading(5.44))),
    channel(PLUS_3V3, Power(Reading(17.5))),
  ]
}

fn psu(
  name: &str,
  display_name: &str,
  availability: ExternalSensorDeviceAvailability,
  channels: Vec<ExternalSensorChannel>,
) -> ExternalSensorDevice {
  ExternalSensorDevice::new(
    ExternalSensorDeviceKey::new(format!("linux-hid:{name}")),
    ExternalSensorDeviceProviderKind::LinuxCorsairPsuHwmon,
    ExternalSensorDeviceKind::PowerSupply,
    display_name,
    "corsairpsu / Linux hwmon",
    availability,
    channels,
  )
  .unwrap()
}

fn s9_device(channels: Vec<ExternalSensorChannel>) -> ExternalSensorDevice {
  psu(
    S9_NAME,
    "Corsair RM650i",
    ExternalSensorDeviceAvailability::Available,
    channels,
  )
}

/// The S9 channels with the named ones unavailable.
fn s9_unavailable(attributes: &[&str]) -> Vec<ExternalSensorChannel> {
  let mut channels = s9_channels();
  for attribute in attributes {
    let index = index_of(attribute);
    channels[index].quantity = CHANNELS[index].conversion.unavailable();
  }
  channels
}

fn not_qualified(name: &str, display_name: &str) -> ExternalSensorDevice {
  psu(
    name,
    display_name,
    unavailable(ExternalSensorDeviceUnavailableReason::EndpointNotQualified),
    Vec::new(),
  )
}

fn fan_status(device: &ExternalSensorDevice) -> Option<FanSpeedStatus> {
  device
    .channels()
    .iter()
    .find(|channel| channel.role == ExternalSensorChannelRole::Fan)
    .and_then(|channel| channel.quantity.fan_speed_status())
}

// Acceptance case 1: the S9 endpoint, all fourteen labels and inputs.
#[test]
fn s9_endpoint_reports_fourteen_channels_reading_only_labels_and_inputs() {
  let mut fixture = Fixture::new();
  let node = fixture.add_psu(S9_NAME, "hwmon3");
  fixture.reads();

  let devices = fixture.sample();

  assert_eq!(devices, vec![s9_device(s9_channels())]);
  assert_eq!(fan_status(&devices[0]), Some(FanSpeedStatus::Inactive));
  let node = node
    .strip_prefix(&fixture.sysfs)
    .unwrap()
    .to_str()
    .unwrap()
    .to_owned();
  let mut expected = vec![
    format!("bus/hid/devices/{S9_NAME}/uevent"),
    format!("{node}/name"),
  ];
  for attribute in attributes("label").into_iter().chain(attributes("input")) {
    expected.push(format!("{node}/{attribute}"));
  }
  assert_eq!(fixture.reads(), expected);
}

#[test]
fn a_spinning_fan_is_active() {
  let mut fixture = Fixture::new();
  let node = fixture.add_psu(S9_NAME, "hwmon3");
  write(&node, "fan1_input", "488");

  let devices = fixture.sample();

  let mut expected = s9_channels();
  expected[index_of("fan1")].quantity =
    ExternalSensorQuantity::RotationalSpeed(ExternalSensorValue::Reading(488));
  assert_eq!(devices, vec![s9_device(expected)]);
  assert_eq!(fan_status(&devices[0]), Some(FanSpeedStatus::Active));
}

#[test]
fn a_failed_fan_read_is_unavailable_not_zero() {
  let mut fixture = Fixture::new();
  let node = fixture.add_psu(S9_NAME, "hwmon3");
  fail(node.join("fan1_input"), EIO);

  let devices = fixture.sample();

  assert_eq!(devices, vec![s9_device(s9_unavailable(&["fan1"]))]);
  assert_eq!(fan_status(&devices[0]), None);
}

#[test]
fn a_timeout_ends_the_sample_for_that_psu_only_until_the_next_sample() {
  let mut fixture = Fixture::new();
  let node = fixture.add_psu(S9_NAME, "hwmon3");
  let other = fixture.add_psu(HX750I_A, "hwmon4");
  fail(node.join("in2_input"), ETIMEDOUT);
  fixture.sample();
  READS.take();

  let devices = fixture.sample();

  let later = ["in2", "curr3", "power3", "in3", "curr4", "power4"];
  assert_eq!(
    devices[1],
    psu(
      S9_NAME,
      "Corsair RM650i",
      unavailable(ExternalSensorDeviceUnavailableReason::NotResponding),
      s9_unavailable(&later),
    )
  );
  let reads = READS.take();
  let inputs = |node: &Path| {
    reads
      .iter()
      .filter_map(|path| path.strip_prefix(node).ok())
      .map(|attribute| attribute.to_str().unwrap().to_owned())
      .filter(|attribute| attribute.ends_with("_input"))
      .collect::<Vec<_>>()
  };
  assert_eq!(inputs(&node), attributes("input")[..=index_of("in2")]);
  // The other PSU is read in full.
  assert_eq!(
    devices[0].availability,
    ExternalSensorDeviceAvailability::Available
  );
  assert_eq!(inputs(&other), attributes("input"));

  clear_faults();
  assert_eq!(fixture.sample()[1], s9_device(s9_channels()));
}

#[test]
fn a_reply_check_failure_makes_only_that_channel_unavailable() {
  let mut fixture = Fixture::new();
  let node = fixture.add_psu(S9_NAME, "hwmon3");
  fail(node.join("curr3_input"), EOPNOTSUPP);
  READS.take();

  assert_eq!(
    fixture.sample(),
    vec![s9_device(s9_unavailable(&["curr3"]))]
  );
  assert_eq!(input_reads(&node), attributes("input"));
}

#[test]
fn an_absent_channel_is_omitted_without_error() {
  let mut fixture = Fixture::new();
  let node = fixture.add_psu(S9_NAME, "hwmon3");
  fs::remove_file(node.join("temp2_label")).unwrap();
  fs::remove_file(node.join("temp2_input")).unwrap();

  let mut expected = s9_channels();
  expected.remove(index_of("temp2"));
  assert_eq!(fixture.sample(), vec![s9_device(expected)]);
}

#[test]
fn a_missing_label_omits_the_channel_without_reading_its_input() {
  let mut fixture = Fixture::new();
  let node = fixture.add_psu(S9_NAME, "hwmon3");
  fs::remove_file(node.join("curr4_label")).unwrap();
  READS.take();

  let mut expected = s9_channels();
  expected.remove(index_of("curr4"));
  assert_eq!(fixture.sample(), vec![s9_device(expected)]);
  assert!(!input_reads(&node).contains(&"curr4_input".to_owned()));
}

#[test]
fn a_changed_label_makes_the_channel_unavailable_without_reading_its_input() {
  let mut fixture = Fixture::new();
  let node = fixture.add_psu(S9_NAME, "hwmon3");
  write(&node, "in1_label", "v_out +5v");
  READS.take();

  assert_eq!(fixture.sample(), vec![s9_device(s9_unavailable(&["in1"]))]);
  assert!(!input_reads(&node).contains(&"in1_input".to_owned()));
}

#[test]
fn out_of_range_values_are_unavailable_for_the_sample() {
  for (attribute, input) in [
    // v5.13–v7.1 decode of −1 °C encoded with exponent 0.
    ("temp1", "2047000"),
    ("power1", "2600000000"),
    ("in0", "0"),
    ("curr2", "-125"),
  ] {
    let mut fixture = Fixture::new();
    let node = fixture.add_psu(S9_NAME, "hwmon3");
    write(&node, &format!("{attribute}_input"), input);

    assert_eq!(
      fixture.sample(),
      vec![s9_device(s9_unavailable(&[attribute]))],
      "{attribute} {input}"
    );
  }
}

/// The residual the specification accepts: a v5.13–v7.1 decode of −1 °C
/// encoded as mantissa −32, exponent −5 is indistinguishable from 63 °C.
#[test]
fn a_plausible_misdecoded_temperature_is_published() {
  let mut fixture = Fixture::new();
  let node = fixture.add_psu(S9_NAME, "hwmon3");
  write(&node, "temp1_input", "63000");

  let mut expected = s9_channels();
  expected[index_of("temp1")].quantity =
    ExternalSensorQuantity::Temperature(ExternalSensorValue::Reading(63.0));
  assert_eq!(fixture.sample(), vec![s9_device(expected)]);
}

#[test]
fn an_out_of_range_or_malformed_fan_is_unavailable_without_a_fan_status() {
  for input in ["65536", "-1", "12x", ""] {
    let mut fixture = Fixture::new();
    let node = fixture.add_psu(S9_NAME, "hwmon3");
    write(&node, "fan1_input", input);

    let devices = fixture.sample();

    assert_eq!(
      devices,
      vec![s9_device(s9_unavailable(&["fan1"]))],
      "{input:?}"
    );
    assert_eq!(fan_status(&devices[0]), None);
  }
}

#[test]
fn whole_unit_values_from_a_v5_11_kernel_are_published_unchanged() {
  let mut fixture = Fixture::new();
  let node = fixture.add_psu(S9_NAME, "hwmon3");
  write(&node, "in1_input", "12000");

  let mut expected = s9_channels();
  expected[index_of("in1")].quantity =
    ExternalSensorQuantity::Voltage(ExternalSensorValue::Reading(12.0));
  assert_eq!(fixture.sample(), vec![s9_device(expected)]);
}

#[test]
fn an_unlisted_corsair_identity_is_not_this_scope() {
  let mut fixture = Fixture::new();
  let device = fixture.add_hid(
    "0003:1B1C:1C11.0005",
    "0003:00001B1C:00001C11",
    Some(HID_DRIVER),
  );
  write_channels(&fixture.add_hwmon(&device, "hwmon3"));
  fixture.reads();

  assert_eq!(fixture.sample(), Vec::new());
  assert_eq!(fixture.reads(), Vec::<String>::new());
}

#[test]
fn no_listed_device_reads_nothing() {
  let mut fixture = Fixture::new();
  fixture.add_hid("0003:046D:C52B.0001", "0003:0000046D:0000C52B", None);
  fixture.add_hid("0003:1B1C:1B2D.0002", "0003:00001B1C:00001B2D", None);
  fixture.reads();

  assert_eq!(fixture.sample(), Vec::new());
  assert_eq!(fixture.reads(), Vec::<String>::new());
}

#[test]
fn a_missing_hid_bus_lists_no_device() {
  let mut fixture = Fixture::new();
  fs::remove_dir_all(fixture.sysfs.join("bus/hid")).unwrap();

  assert_eq!(fixture.provider.sample(), Ok(Vec::new()));
}

#[test]
fn the_name_and_hid_id_must_both_match_a_listed_identity() {
  for (name, hid_id) in [
    // Added through `new_id`: the name and HID_ID disagree.
    (HX750I_A, "0003:00001B1C:00001C06"),
    ("0003:1b1c:1c05.0007", "0003:00001B1C:00001C05"),
    ("0003:1B1C:1C05.0007", "0003:00001b1c:00001c05"),
    ("0005:1B1C:1C05.0007", "0003:00001B1C:00001C05"),
    ("0003:1B1C:1C05.", "0003:00001B1C:00001C05"),
    ("0003:1B1C:1C05", "0003:00001B1C:00001C05"),
  ] {
    let mut fixture = Fixture::new();
    let device = fixture.add_hid(name, hid_id, Some(HID_DRIVER));
    let node = fixture.add_hwmon(&device, "hwmon3");
    write_channels(&node);
    READS.take();

    assert_eq!(fixture.sample(), Vec::new(), "{name} {hid_id}");
    assert_eq!(input_reads(&node), Vec::<String>::new());
  }
}

#[test]
fn a_matched_device_without_the_bound_driver_or_hwmon_child_is_not_qualified() {
  let name = "0003:1B1C:1C06.0004";
  let hid_id = hid_id_of(name);
  let cases: [(Option<&str>, bool); 3] = [
    (Some("hid-generic"), true),
    (None, true),
    (Some(HID_DRIVER), false),
  ];
  for (driver, with_hwmon) in cases {
    let mut fixture = Fixture::new();
    let device = fixture.add_hid(name, &hid_id, driver);
    if with_hwmon {
      write_channels(&fixture.add_hwmon(&device, "hwmon3"));
    }
    fixture.reads();

    assert_eq!(
      fixture.sample(),
      vec![not_qualified(name, "Corsair HX850i")],
      "{driver:?} {with_hwmon}"
    );
    assert!(
      fixture
        .reads()
        .iter()
        .all(|path| !path.ends_with("_input") && !path.ends_with("_label")),
      "{driver:?} {with_hwmon}"
    );
  }
}

/// Breaks one ownership gate of a fixture endpoint.
type BreakGate = dyn Fn(&Fixture, &Path);

fn replace_link(link: PathBuf, target: PathBuf) {
  fs::remove_file(&link).unwrap();
  symlink(target, link).unwrap();
}

#[test]
fn an_endpoint_failing_an_ownership_gate_is_not_qualified() {
  let cases: [(&str, &BreakGate); 5] = [
    ("device link", &|fixture, node| {
      replace_link(node.join("device"), fixture.sysfs.join("bus/hid"));
    }),
    ("class link", &|fixture, _| {
      let other = fixture.sysfs.join("devices/virtual/hwmon/hwmon3");
      fs::create_dir_all(&other).unwrap();
      replace_link(fixture.sysfs.join("class/hwmon/hwmon3"), other);
    }),
    ("two hwmon children", &|fixture, _| {
      fixture.add_hwmon(&fixture.device(S9_NAME), "hwmon9");
    }),
    ("hwmon name", &|_, node| write(node, "name", "nzxtkraken2")),
    ("subsystem", &|fixture, _| {
      replace_link(
        fixture.device(S9_NAME).join("subsystem"),
        fixture.sysfs.join("class/hwmon"),
      );
    }),
  ];
  for (case, break_gate) in cases {
    let mut fixture = Fixture::new();
    let node = fixture.add_psu(S9_NAME, "hwmon3");
    break_gate(&fixture, &node);
    READS.take();

    assert_eq!(
      fixture.sample(),
      vec![not_qualified(S9_NAME, "Corsair RM650i")],
      "{case}"
    );
    assert_eq!(input_reads(&node), Vec::<String>::new(), "{case}");
  }
}

#[test]
fn a_device_whose_every_label_fails_is_not_qualified() {
  let mut fixture = Fixture::new();
  let node = fixture.add_psu(S9_NAME, "hwmon3");
  for attribute in attributes("label") {
    write(&node, &attribute, "other");
  }
  READS.take();

  assert_eq!(
    fixture.sample(),
    vec![not_qualified(S9_NAME, "Corsair RM650i")]
  );
  assert_eq!(input_reads(&node), Vec::<String>::new());
}

#[test]
fn a_device_without_a_usable_reading_says_so() {
  let mut fixture = Fixture::new();
  let node = fixture.add_psu(S9_NAME, "hwmon3");
  for attribute in attributes("input") {
    fail(node.join(attribute), EIO);
  }

  let all = attributes("input");
  let all: Vec<&str> = all
    .iter()
    .map(|attribute| attribute.strip_suffix("_input").unwrap())
    .collect();
  assert_eq!(
    fixture.sample(),
    vec![psu(
      S9_NAME,
      "Corsair RM650i",
      unavailable(ExternalSensorDeviceUnavailableReason::NoUsableReadings),
      s9_unavailable(&all),
    )]
  );
}

#[test]
fn two_identical_psus_stay_separate_devices() {
  let mut fixture = Fixture::new();
  let a = fixture.add_psu(HX750I_A, "hwmon3");
  let b = fixture.add_psu(HX750I_B, "hwmon4");
  write(&b, "fan1_input", "488");
  fail(a.join("power1_input"), EIO);

  let mut a_channels = s9_unavailable(&["power1"]);
  a_channels[index_of("fan1")].quantity =
    ExternalSensorQuantity::RotationalSpeed(ExternalSensorValue::Reading(0));
  let mut b_channels = s9_channels();
  b_channels[index_of("fan1")].quantity =
    ExternalSensorQuantity::RotationalSpeed(ExternalSensorValue::Reading(488));
  let available = ExternalSensorDeviceAvailability::Available;
  assert_eq!(
    fixture.sample(),
    vec![
      psu(HX750I_A, "Corsair HX750i", available, a_channels),
      psu(HX750I_B, "Corsair HX750i", available, b_channels),
    ]
  );
}

#[test]
fn a_replugged_psu_resumes_after_requalification() {
  let mut fixture = Fixture::new();
  fixture.add_psu(S9_NAME, "hwmon3");
  assert_eq!(fixture.sample(), vec![s9_device(s9_channels())]);

  fixture.remove_psu(S9_NAME, "hwmon3");
  assert_eq!(fixture.sample(), Vec::new());
  assert!(fixture.provider.qualified.is_empty());

  let replugged = "0003:1B1C:1C0A.0004";
  let node = fixture.add_psu(replugged, "hwmon4");
  READS.take();
  assert_eq!(
    fixture.sample(),
    vec![psu(
      replugged,
      "Corsair RM650i",
      ExternalSensorDeviceAvailability::Available,
      s9_channels(),
    )]
  );
  assert_eq!(
    node_reads(&node),
    [
      vec!["name".to_owned()],
      attributes("label"),
      attributes("input")
    ]
    .concat()
  );
}

#[test]
fn labels_are_read_once_per_qualification() {
  let mut fixture = Fixture::new();
  let node = fixture.add_psu(S9_NAME, "hwmon3");
  fixture.sample();
  READS.take();

  // A label changed under a qualified endpoint is not re-read.
  write(&node, "in1_label", "v_out +5v");
  assert_eq!(fixture.sample(), vec![s9_device(s9_channels())]);
  assert_eq!(
    node_reads(&node),
    [vec!["name".to_owned()], attributes("input")].concat()
  );

  // Unbinding drops the qualification; rebinding reads the labels again.
  let driver = fixture.device(S9_NAME).join("driver");
  fs::remove_file(&driver).unwrap();
  assert_eq!(
    fixture.sample(),
    vec![not_qualified(S9_NAME, "Corsair RM650i")]
  );
  symlink(
    fixture.sysfs.join("bus/hid/drivers").join(HID_DRIVER),
    &driver,
  )
  .unwrap();
  READS.take();
  assert_eq!(fixture.sample(), vec![s9_device(s9_unavailable(&["in1"]))]);
  assert!(node_reads(&node).contains(&"in1_label".to_owned()));
}

#[test]
fn a_replaced_hwmon_node_is_requalified() {
  let mut fixture = Fixture::new();
  fixture.add_psu(S9_NAME, "hwmon3");
  fixture.sample();

  fs::remove_file(fixture.sysfs.join("class/hwmon/hwmon3")).unwrap();
  fs::remove_dir_all(fixture.device(S9_NAME).join("hwmon/hwmon3")).unwrap();
  let node = fixture.add_hwmon(&fixture.device(S9_NAME), "hwmon5");
  write_channels(&node);
  write(&node, "temp1_label", "other");
  READS.take();

  assert_eq!(
    fixture.sample(),
    vec![s9_device(s9_unavailable(&["temp1"]))]
  );
  assert!(node_reads(&node).contains(&"temp1_label".to_owned()));
}

#[test]
fn input_current_is_never_read_or_published() {
  let mut fixture = Fixture::new();
  let node = fixture.add_psu(S9_NAME, "hwmon3");
  write(&node, "curr1_label", "curr in");
  write(&node, "curr1_input", "1250");
  write(&node, "pwm1", "40");
  write(&node, "pwm1_enable", "0");
  READS.take();

  assert_eq!(fixture.sample(), vec![s9_device(s9_channels())]);
  let reads = node_reads(&node);
  for attribute in ["curr1_label", "curr1_input", "pwm1", "pwm1_enable"] {
    assert!(!reads.contains(&attribute.to_owned()), "{attribute}");
  }
}

#[test]
fn display_names_follow_the_identity_inventory() {
  let mut fixture = Fixture::new();
  fixture.add_psu("0003:1B1C:1C1F.0001", "hwmon1");
  fixture.add_psu(HX750I_A, "hwmon2");

  let names: Vec<String> = fixture
    .sample()
    .into_iter()
    .map(|device| device.display_name)
    .collect();
  assert_eq!(names, ["Corsair HX750i", "Corsair HXi/RMi"]);
}

#[test]
fn each_conversion_admits_only_its_inclusive_range() {
  use ExternalSensorQuantity::{Current, Power, RotationalSpeed, Temperature, Voltage};
  use ExternalSensorValue::{Reading, Unavailable};
  let cases = [
    ("temp1", "-55000", Temperature(Reading(-55.0))),
    ("temp1", "-55001", Temperature(Unavailable)),
    ("temp2", "125000", Temperature(Reading(125.0))),
    ("temp2", "125001", Temperature(Unavailable)),
    ("fan1", "0", RotationalSpeed(Reading(0))),
    ("fan1", "65535", RotationalSpeed(Reading(65_535))),
    ("fan1", "65536", RotationalSpeed(Unavailable)),
    ("fan1", "-1", RotationalSpeed(Unavailable)),
    ("in0", "1", Voltage(Reading(0.001))),
    ("in0", "0", Voltage(Unavailable)),
    ("in0", "300000", Voltage(Reading(300.0))),
    ("in0", "300001", Voltage(Unavailable)),
    ("in1", "18000", Voltage(Reading(18.0))),
    ("in1", "18001", Voltage(Unavailable)),
    ("in2", "7500", Voltage(Reading(7.5))),
    ("in2", "7501", Voltage(Unavailable)),
    ("in3", "4950", Voltage(Reading(4.95))),
    ("in3", "4951", Voltage(Unavailable)),
    ("in3", "-3300", Voltage(Unavailable)),
    ("curr2", "0", Current(Reading(0.0))),
    ("curr2", "200000", Current(Reading(200.0))),
    ("curr2", "200001", Current(Unavailable)),
    ("curr3", "50000", Current(Reading(50.0))),
    ("curr3", "50001", Current(Unavailable)),
    ("curr4", "50000", Current(Reading(50.0))),
    ("curr4", "50001", Current(Unavailable)),
    ("power1", "0", Power(Reading(0.0))),
    ("power2", "2500000000", Power(Reading(2500.0))),
    ("power3", "2500000001", Power(Unavailable)),
    ("power4", "-1", Power(Unavailable)),
    ("power4", "1.5", Power(Unavailable)),
    ("power4", " 1", Power(Unavailable)),
  ];
  for (attribute, text, expected) in cases {
    assert_eq!(
      CHANNELS[index_of(attribute)].conversion.decode(text),
      expected,
      "{attribute} {text:?}"
    );
  }
}
