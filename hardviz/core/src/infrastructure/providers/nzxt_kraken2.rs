//! NZXT Kraken X42/X52/X62/X72 rules shared by the Linux `nzxt-kraken2`
//! hwmon provider: the HID identity gate, the input decode, the resume rule
//! and the External Sensor Device each endpoint becomes.
//!
//! Implemented from `docs/specs/sensors/cooler-nzxt-kraken-x42-x72.md`
//! revision 2. The sysfs walk, the link gates and the attribute reads live
//! in `linux/nzxt_kraken2_hwmon.rs`. This part touches no file system, so
//! its tests run on every host and not only on Linux CI.

use std::time::Duration;

use crate::models::{
  DuplicateExternalSensorChannel, ExternalSensorChannel, ExternalSensorChannelRole,
  ExternalSensorDevice, ExternalSensorDeviceAvailability, ExternalSensorDeviceKey,
  ExternalSensorDeviceKind, ExternalSensorDeviceProviderKind,
  ExternalSensorDeviceUnavailableReason, ExternalSensorQuantity, ExternalSensorValue,
};

/// The four models share one USB identity and cannot be told apart, so the
/// device carries the family name.
const DISPLAY_NAME: &str = "NZXT Kraken X42–X72";
const SOURCE: &str = "kraken2 / Linux hwmon";
const KEY_PREFIX: &str = "linux-hid:";

/// HID device sysfs name before the sequence suffix: bus USB, vendor
/// `0x1E71`, product `0x170E`, four uppercase hex digits each.
const HID_NAME_PREFIX: &str = "0003:1E71:170E.";
const HID_SEQUENCE_DIGITS: usize = 4;
/// The `uevent` `HID_ID` value of the same identity.
const HID_ID: &str = "0003:00001E71:0000170E";

/// Admitted coolant range, the motherboard plausibility range, inclusive.
const MIN_MILLI_CELSIUS: i64 = -55_000;
const MAX_MILLI_CELSIUS: i64 = 125_000;
/// Fan and pump speeds are unsigned 16-bit source values.
const MAX_RPM: u32 = 65_535;

/// A clock pair whose two `CLOCK_BOOTTIME` reads are further apart than this
/// is untrusted.
const MAX_TRUSTED_PAIR_SPAN: Duration = Duration::from_millis(50);
/// A trusted difference that grew by more than this shows a suspend.
const SUSPEND_GROWTH: Duration = Duration::from_millis(100);
/// Samples starting within this much `CLOCK_MONOTONIC` time of the hold
/// start are withheld.
const HOLD: Duration = Duration::from_secs(3);

/// Whether `name` is the sysfs name of a HID device with the X42–X72 USB
/// identity, `0003:1E71:170E.<seq>`.
pub(crate) fn is_device_name(name: &str) -> bool {
  name.strip_prefix(HID_NAME_PREFIX).is_some_and(|sequence| {
    sequence.len() == HID_SEQUENCE_DIGITS
      && sequence
        .bytes()
        .all(|byte| matches!(byte, b'0'..=b'9' | b'A'..=b'F'))
  })
}

/// Whether a HID device `uevent` carries exactly one `HID_ID`, with the
/// X42–X72 identity.
pub(crate) fn has_device_hid_id(uevent: &str) -> bool {
  uevent
    .lines()
    .filter_map(|line| line.strip_prefix("HID_ID="))
    .eq([HID_ID])
}

/// The monotonic and boot-time clocks of the resume rule.
pub(crate) trait Clock {
  /// `CLOCK_MONOTONIC`, which stops while the system is suspended.
  fn monotonic(&self) -> Option<Duration>;
  /// `CLOCK_BOOTTIME`, which also counts suspended time.
  fn boottime(&self) -> Option<Duration>;
}

/// The text of the three input attributes, `None` where the read failed
/// (`ENODATA` included).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Inputs {
  pub coolant: Option<String>,
  pub fan: Option<String>,
  pub pump: Option<String>,
}

/// The recorded difference and the hold start of a trusted clock pair.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Baseline {
  /// `CLOCK_BOOTTIME` minus `CLOCK_MONOTONIC`, which grows only by
  /// suspended time.
  difference: Duration,
  /// `CLOCK_MONOTONIC` time from which samples are withheld for [`HOLD`].
  hold_start: Duration,
}

/// The clock reads around one sample's input reads.
#[derive(Debug, Clone, Copy)]
struct SampleClocks {
  /// `CLOCK_MONOTONIC` immediately before the input reads.
  start: Duration,
  /// `CLOCK_BOOTTIME`, `CLOCK_MONOTONIC`, `CLOCK_BOOTTIME`, in this order,
  /// immediately after the input reads.
  boot_before: Duration,
  monotonic: Duration,
  boot_after: Duration,
}

/// Per-endpoint resume rule. Values cached by the driver before a suspend
/// stay readable after resume because the driver's staleness window does
/// not count suspended time, so every first observation and every detected
/// suspend withholds the endpoint's samples for [`HOLD`].
///
/// A new rule has no recorded difference; the provider starts a new rule
/// whenever an endpoint is (re-)qualified.
#[derive(Debug, Default)]
pub(crate) struct ResumeRule {
  baseline: Option<Baseline>,
}

impl ResumeRule {
  /// Reads one sample of a qualified endpoint between the resume rule's
  /// clock reads and returns the inputs when the sample may be published.
  pub(crate) fn sample(
    &mut self,
    clock: &impl Clock,
    read_inputs: impl FnOnce() -> Inputs,
  ) -> Option<Inputs> {
    let start = clock.monotonic();
    let inputs = read_inputs();
    let boot_before = clock.boottime();
    let monotonic = clock.monotonic();
    let boot_after = clock.boottime();
    let (Some(start), Some(boot_before), Some(monotonic), Some(boot_after)) =
      (start, boot_before, monotonic, boot_after)
    else {
      // Without the clocks a suspend cannot be ruled out. Forgetting the
      // recorded difference makes the next sample a first observation.
      self.baseline = None;
      return None;
    };
    self
      .admit(SampleClocks {
        start,
        boot_before,
        monotonic,
        boot_after,
      })
      .then_some(inputs)
  }

  /// Steps 4 to 7 of the resume rule. `true` publishes the sample.
  fn admit(&mut self, clocks: SampleClocks) -> bool {
    let difference = clocks.boot_after.saturating_sub(clocks.monotonic);
    if clocks.boot_after.saturating_sub(clocks.boot_before) > MAX_TRUSTED_PAIR_SPAN {
      // Untrusted pair: keep the recorded difference so a suspend hidden in
      // this pair still shows in the next trusted one. Without a recorded
      // difference the next trusted sample starts the hold anyway.
      if let Some(baseline) = &mut self.baseline {
        baseline.hold_start = clocks.monotonic;
      }
      return false;
    }
    let restart = Baseline {
      difference,
      hold_start: clocks.monotonic,
    };
    let Some(baseline) = &mut self.baseline else {
      self.baseline = Some(restart);
      return false;
    };
    if difference.saturating_sub(baseline.difference) > SUSPEND_GROWTH {
      *baseline = restart;
      return false;
    }
    baseline.difference = difference;
    clocks.start.saturating_sub(baseline.hold_start) >= HOLD
  }
}

/// What one sample of an identity-matched HID device produced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Reading {
  /// The driver, hwmon ownership or label gate failed; nothing was read.
  NotQualified,
  /// The resume rule withheld the sample.
  Withheld,
  /// The inputs of a published sample.
  Published(Inputs),
}

/// The External Sensor Device of the HID device named `hid_name`. The
/// coolant, fan and pump channels are always present; a channel without an
/// admitted value is unavailable, never zero.
pub(crate) fn device(
  hid_name: &str,
  reading: &Reading,
) -> Result<ExternalSensorDevice, DuplicateExternalSensorChannel> {
  let unavailable = |reason| ExternalSensorDeviceAvailability::Unavailable { reason };
  let (availability, coolant, fan, pump) = match reading {
    Reading::NotQualified => (
      unavailable(ExternalSensorDeviceUnavailableReason::EndpointNotQualified),
      ExternalSensorValue::Unavailable,
      ExternalSensorValue::Unavailable,
      ExternalSensorValue::Unavailable,
    ),
    Reading::Withheld => (
      unavailable(ExternalSensorDeviceUnavailableReason::AwaitingFreshReadings),
      ExternalSensorValue::Unavailable,
      ExternalSensorValue::Unavailable,
      ExternalSensorValue::Unavailable,
    ),
    Reading::Published(inputs) => {
      let coolant = decode_coolant(inputs.coolant.as_deref());
      let fan = decode_speed(inputs.fan.as_deref());
      let pump = decode_speed(inputs.pump.as_deref());
      let usable = matches!(coolant, ExternalSensorValue::Reading(_))
        || matches!(fan, ExternalSensorValue::Reading(_))
        || matches!(pump, ExternalSensorValue::Reading(_));
      let availability = if usable {
        ExternalSensorDeviceAvailability::Available
      } else {
        unavailable(ExternalSensorDeviceUnavailableReason::NoUsableReadings)
      };
      (availability, coolant, fan, pump)
    }
  };
  ExternalSensorDevice::new(
    ExternalSensorDeviceKey::new(format!("{KEY_PREFIX}{hid_name}")),
    ExternalSensorDeviceProviderKind::LinuxNzxtKraken2Hwmon,
    ExternalSensorDeviceKind::Cooler,
    DISPLAY_NAME,
    SOURCE,
    availability,
    [
      ExternalSensorChannel {
        role: ExternalSensorChannelRole::Coolant,
        quantity: ExternalSensorQuantity::Temperature(coolant),
      },
      ExternalSensorChannel {
        role: ExternalSensorChannelRole::Fan,
        quantity: ExternalSensorQuantity::RotationalSpeed(fan),
      },
      ExternalSensorChannel {
        role: ExternalSensorChannelRole::Pump,
        quantity: ExternalSensorQuantity::RotationalSpeed(pump),
      },
    ],
  )
}

/// `temp1_input`: a signed decimal millidegree value, admitted from −55 to
/// 125 °C inclusive. A failed read, malformed text or a value outside the
/// range is unavailable. A high coolant value inside the range is real and
/// kept.
fn decode_coolant(raw: Option<&str>) -> ExternalSensorValue<f32> {
  let admitted = raw
    .and_then(|raw| {
      let digits = raw.strip_prefix('-').unwrap_or(raw);
      if !is_decimal(digits) {
        return None;
      }
      raw.parse::<i64>().ok()
    })
    .filter(|milli_celsius| {
      (MIN_MILLI_CELSIUS..=MAX_MILLI_CELSIUS).contains(milli_celsius)
    });
  match admitted {
    Some(milli_celsius) => ExternalSensorValue::Reading(milli_celsius as f32 / 1000.0),
    None => ExternalSensorValue::Unavailable,
  }
}

/// `fan1_input` and `fan2_input`: an unsigned decimal RPM value from 0
/// through 65535. 0 stays a reading (an Inactive Fan Reading); a failed
/// read, malformed text or a larger value is unavailable, never zero.
fn decode_speed(raw: Option<&str>) -> ExternalSensorValue<u32> {
  match raw
    .filter(|raw| is_decimal(raw))
    .and_then(|raw| raw.parse::<u32>().ok())
    .filter(|rpm| *rpm <= MAX_RPM)
  {
    Some(rpm) => ExternalSensorValue::Reading(rpm),
    None => ExternalSensorValue::Unavailable,
  }
}

fn is_decimal(text: &str) -> bool {
  !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit())
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::models::FanSpeedStatus;
  use std::cell::RefCell;

  fn ms(milliseconds: u64) -> Duration {
    Duration::from_millis(milliseconds)
  }

  fn inputs(coolant: &str, fan: &str, pump: &str) -> Inputs {
    Inputs {
      coolant: Some(coolant.to_owned()),
      fan: Some(fan.to_owned()),
      pump: Some(pump.to_owned()),
    }
  }

  /// The S13 observation the spec's first fixture case uses.
  fn s13_inputs() -> Inputs {
    inputs("32300", "1473", "2196")
  }

  // --- Identity gate ---

  #[test]
  fn admits_only_the_x42_x72_hid_name() {
    assert!(is_device_name("0003:1E71:170E.000B"));
    assert!(is_device_name("0003:1E71:170E.0004"));
    for name in [
      "0003:1E71:2007.0004",
      "0003:1E71:1715.0004",
      "0005:1E71:170E.0004",
      "0003:1e71:170e.0004",
      "0003:1E71:170E.000b",
      "0003:1E71:170E.04",
      "0003:1E71:170E.00004",
      "0003:1E71:170E.",
      "hwmon3",
    ] {
      assert!(!is_device_name(name), "{name}");
    }
  }

  #[test]
  fn requires_exactly_one_matching_hid_id() {
    assert!(has_device_hid_id(
      "DRIVER=nzxt-kraken2\nHID_ID=0003:00001E71:0000170E\nHID_NAME=NZXT.-Inc. NZXT USB Device\n"
    ));
    for uevent in [
      "HID_ID=0003:00001E71:00002007\n",
      "HID_ID=0003:00001e71:0000170e\n",
      "HID_ID=0003:00001E71:0000170E\nHID_ID=0003:00001E71:0000170E\n",
      "DRIVER=nzxt-kraken2\n",
      "",
    ] {
      assert!(!has_device_hid_id(uevent), "{uevent:?}");
    }
  }

  // --- Decode and device ---

  fn published(reading: Inputs) -> ExternalSensorDevice {
    device("0003:1E71:170E.000B", &Reading::Published(reading)).unwrap()
  }

  fn quantities(device: &ExternalSensorDevice) -> Vec<ExternalSensorQuantity> {
    device
      .channels()
      .iter()
      .map(|channel| channel.quantity)
      .collect()
  }

  fn values(
    coolant: ExternalSensorValue<f32>,
    fan: ExternalSensorValue<u32>,
    pump: ExternalSensorValue<u32>,
  ) -> Vec<ExternalSensorQuantity> {
    vec![
      ExternalSensorQuantity::Temperature(coolant),
      ExternalSensorQuantity::RotationalSpeed(fan),
      ExternalSensorQuantity::RotationalSpeed(pump),
    ]
  }

  use ExternalSensorValue::{Reading as Value, Unavailable};

  #[test]
  fn publishes_the_s13_observation_as_one_cooler() {
    let device = published(s13_inputs());

    assert_eq!(device.key.as_str(), "linux-hid:0003:1E71:170E.000B");
    assert_eq!(device.kind, ExternalSensorDeviceKind::Cooler);
    assert_eq!(
      device.provider,
      ExternalSensorDeviceProviderKind::LinuxNzxtKraken2Hwmon
    );
    assert_eq!(device.display_name, "NZXT Kraken X42–X72");
    assert_eq!(device.source, "kraken2 / Linux hwmon");
    assert_eq!(
      device.availability,
      ExternalSensorDeviceAvailability::Available
    );
    let roles: Vec<_> = device.channels().iter().map(|c| c.role).collect();
    assert_eq!(
      roles,
      [
        ExternalSensorChannelRole::Coolant,
        ExternalSensorChannelRole::Fan,
        ExternalSensorChannelRole::Pump,
      ]
    );
    assert_eq!(
      quantities(&device),
      values(Value(32.3), Value(1473), Value(2196))
    );
    let statuses: Vec<_> = device
      .channels()
      .iter()
      .filter_map(|channel| channel.quantity.fan_speed_status())
      .collect();
    assert_eq!(statuses, [FanSpeedStatus::Active, FanSpeedStatus::Active]);
  }

  #[test]
  fn a_stopped_fan_is_an_inactive_reading_beside_unchanged_siblings() {
    let device = published(inputs("32300", "0", "2196"));

    assert_eq!(
      quantities(&device),
      values(Value(32.3), Value(0), Value(2196))
    );
    assert_eq!(
      device.channels()[1].quantity.fan_speed_status(),
      Some(FanSpeedStatus::Inactive)
    );
  }

  #[test]
  fn every_failed_input_leaves_the_device_without_usable_readings() {
    let device = published(Inputs::default());

    assert_eq!(
      quantities(&device),
      values(Unavailable, Unavailable, Unavailable)
    );
    assert_eq!(
      device.availability,
      ExternalSensorDeviceAvailability::Unavailable {
        reason: ExternalSensorDeviceUnavailableReason::NoUsableReadings,
      }
    );
  }

  #[test]
  fn a_failed_coolant_read_keeps_fan_and_pump() {
    let device = published(Inputs {
      coolant: None,
      ..s13_inputs()
    });

    assert_eq!(
      quantities(&device),
      values(Unavailable, Value(1473), Value(2196))
    );
    assert_eq!(
      device.availability,
      ExternalSensorDeviceAvailability::Available
    );
  }

  #[test]
  fn a_malformed_negative_or_too_large_pump_is_unavailable_beside_its_siblings() {
    for pump in ["abc", "-1", "65536", "", "2196.0", "+2196", " 2196"] {
      let device = published(inputs("32300", "1473", pump));

      assert_eq!(
        quantities(&device),
        values(Value(32.3), Value(1473), Unavailable),
        "{pump:?}"
      );
      assert_eq!(device.channels()[2].quantity.fan_speed_status(), None);
    }
    assert_eq!(
      quantities(&published(inputs("32300", "1473", "65535"))),
      values(Value(32.3), Value(1473), Value(65_535))
    );
  }

  #[test]
  fn admits_coolant_up_to_125_degrees_inclusive() {
    assert_eq!(
      quantities(&published(inputs("125000", "1473", "2196")))[0],
      ExternalSensorQuantity::Temperature(Value(125.0))
    );
    assert_eq!(
      quantities(&published(inputs("125100", "1473", "2196")))[0],
      ExternalSensorQuantity::Temperature(Unavailable)
    );
    assert_eq!(
      quantities(&published(inputs("60000", "1473", "2196")))[0],
      ExternalSensorQuantity::Temperature(Value(60.0))
    );
  }

  #[test]
  fn admits_coolant_down_to_minus_55_degrees_and_rejects_malformed_text() {
    assert_eq!(decode_coolant(Some("-55000")), Value(-55.0));
    for raw in ["-55001", "", "-", "32.3", "+32300", "32300 ", "abc"] {
      assert_eq!(decode_coolant(Some(raw)), Unavailable, "{raw:?}");
    }
    assert_eq!(decode_coolant(None), Unavailable);
  }

  #[test]
  fn unqualified_and_withheld_devices_list_three_unavailable_channels() {
    for (reading, reason) in [
      (
        Reading::NotQualified,
        ExternalSensorDeviceUnavailableReason::EndpointNotQualified,
      ),
      (
        Reading::Withheld,
        ExternalSensorDeviceUnavailableReason::AwaitingFreshReadings,
      ),
    ] {
      let device = device("0003:1E71:170E.000B", &reading).unwrap();

      assert_eq!(
        device.availability,
        ExternalSensorDeviceAvailability::Unavailable { reason }
      );
      assert_eq!(
        quantities(&device),
        values(Unavailable, Unavailable, Unavailable)
      );
    }
  }

  // --- Resume rule ---

  /// One clock read or the input read, in call order.
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  enum Event {
    Monotonic,
    Boottime,
    Inputs,
  }

  /// A clock that answers each read from a script and logs the call order.
  #[derive(Default)]
  struct ScriptedClock {
    monotonic: RefCell<Vec<Duration>>,
    boottime: RefCell<Vec<Duration>>,
    log: RefCell<Vec<Event>>,
  }

  impl Clock for ScriptedClock {
    fn monotonic(&self) -> Option<Duration> {
      self.log.borrow_mut().push(Event::Monotonic);
      let mut values = self.monotonic.borrow_mut();
      (!values.is_empty()).then(|| values.remove(0))
    }

    fn boottime(&self) -> Option<Duration> {
      self.log.borrow_mut().push(Event::Boottime);
      let mut values = self.boottime.borrow_mut();
      (!values.is_empty()).then(|| values.remove(0))
    }
  }

  /// The clocks of one sample: start and M in `CLOCK_MONOTONIC`
  /// milliseconds, the difference B2 − M and the span B2 − B1.
  struct Pair {
    start: u64,
    monotonic: u64,
    difference: u64,
    span: u64,
  }

  /// A sample starting at `start` ms with M 1 ms later, a recorded
  /// difference of `difference` ms and a 2 ms pair span.
  fn trusted(start: u64, difference: u64) -> Pair {
    Pair {
      start,
      monotonic: start + 1,
      difference,
      span: 2,
    }
  }

  /// Runs one sample through `rule` and reports whether it was published.
  fn run(rule: &mut ResumeRule, pair: Pair) -> bool {
    let boot_after = ms(pair.monotonic + pair.difference);
    let clock = ScriptedClock {
      monotonic: RefCell::new(vec![ms(pair.start), ms(pair.monotonic)]),
      boottime: RefCell::new(vec![boot_after - ms(pair.span), boot_after]),
      ..ScriptedClock::default()
    };
    let published = rule.sample(&clock, s13_inputs);
    if let Some(inputs) = &published {
      assert_eq!(inputs, &s13_inputs());
    }
    published.is_some()
  }

  /// A rule whose first observation was at 0 ms and that published at
  /// 3001 ms, with a recorded difference of 10 s.
  fn publishing_rule() -> ResumeRule {
    let mut rule = ResumeRule::default();
    assert!(!run(&mut rule, trusted(0, 10_000)));
    assert!(run(&mut rule, trusted(3_001, 10_000)));
    rule
  }

  #[test]
  fn reads_the_clocks_in_the_specified_order_around_the_inputs() {
    let clock = ScriptedClock {
      monotonic: RefCell::new(vec![ms(0), ms(1)]),
      boottime: RefCell::new(vec![ms(1), ms(2)]),
      ..ScriptedClock::default()
    };
    ResumeRule::default().sample(&clock, || {
      clock.log.borrow_mut().push(Event::Inputs);
      Inputs::default()
    });

    assert_eq!(
      clock.log.take(),
      [
        Event::Monotonic,
        Event::Inputs,
        Event::Boottime,
        Event::Monotonic,
        Event::Boottime,
      ]
    );
  }

  #[test]
  fn holds_a_first_observation_until_a_sample_starts_3_s_after_it() {
    let mut rule = ResumeRule::default();

    // The hold starts at the first sample's M, 1 ms.
    assert!(!run(&mut rule, trusted(0, 10_000)));
    assert!(!run(&mut rule, trusted(1_000, 10_000)));
    assert!(!run(&mut rule, trusted(3_000, 10_000)));
    assert!(run(&mut rule, trusted(3_001, 10_000)));
    assert!(run(&mut rule, trusted(4_000, 10_000)));
  }

  #[test]
  fn a_trusted_600_s_growth_restarts_the_hold_at_m() {
    let mut rule = publishing_rule();

    // The inputs still return the pre-suspend values; the pair is trusted.
    assert!(!run(&mut rule, trusted(4_000, 610_000)));
    assert!(!run(&mut rule, trusted(5_000, 610_000)));
    assert!(!run(&mut rule, trusted(7_000, 610_000)));
    assert!(run(&mut rule, trusted(7_001, 610_000)));
  }

  #[test]
  fn a_suspend_between_the_start_read_and_the_inputs_withholds_that_sample() {
    let mut rule = publishing_rule();

    // Start at 4000 ms; the system sleeps 600 s before the inputs, so B2 − M
    // grew by 600 s although every input returned a value.
    assert!(!run(
      &mut rule,
      Pair {
        start: 4_000,
        monotonic: 4_002,
        difference: 610_000,
        span: 1,
      }
    ));
    assert!(!run(&mut rule, trusted(7_000, 610_000)));
    assert!(run(&mut rule, trusted(7_002, 610_000)));
  }

  #[test]
  fn a_20_ms_growth_is_jitter() {
    let mut rule = publishing_rule();

    assert!(run(&mut rule, trusted(4_000, 10_020)));
    assert!(run(&mut rule, trusted(5_000, 10_000)));
  }

  #[test]
  fn a_suspend_inside_the_clock_reads_untrusts_the_pair_and_the_next_pair_restarts_the_hold()
   {
    let mut rule = publishing_rule();

    // 600 s between B1 and M (or M and B2): B2 − B1 is 600 s.
    assert!(!run(
      &mut rule,
      Pair {
        start: 4_000,
        monotonic: 4_001,
        difference: 610_000,
        span: 600_001,
      }
    ));
    // The recorded difference stayed 10 s, so the next trusted pair shows
    // the 600 s growth and restarts the hold at its own M (5001 ms).
    assert!(!run(&mut rule, trusted(5_000, 610_000)));
    assert!(!run(&mut rule, trusted(8_000, 610_000)));
    assert!(run(&mut rule, trusted(8_001, 610_000)));
  }

  #[test]
  fn a_delayed_pair_holds_from_its_m_and_the_next_trusted_pair_shows_no_growth() {
    let mut rule = publishing_rule();

    assert!(!run(
      &mut rule,
      Pair {
        start: 4_000,
        monotonic: 4_040,
        difference: 10_000,
        span: 80,
      }
    ));
    // Hold start is 4040 ms; the recorded difference is unchanged.
    assert!(!run(&mut rule, trusted(5_000, 10_000)));
    assert!(!run(&mut rule, trusted(7_039, 10_000)));
    assert!(run(&mut rule, trusted(7_040, 10_000)));
  }

  #[test]
  fn an_untrusted_first_pair_leaves_the_hold_to_the_next_trusted_sample() {
    let mut rule = ResumeRule::default();

    assert!(!run(
      &mut rule,
      Pair {
        start: 0,
        monotonic: 1,
        difference: 10_000,
        span: 80,
      }
    ));
    // First trusted sample: records the difference, holds from its M.
    assert!(!run(&mut rule, trusted(1_000, 10_000)));
    assert!(!run(&mut rule, trusted(4_000, 10_000)));
    assert!(run(&mut rule, trusted(4_001, 10_000)));
  }

  #[test]
  fn a_missing_clock_read_withholds_and_restarts_as_a_first_observation() {
    let mut rule = publishing_rule();
    let clock = ScriptedClock {
      monotonic: RefCell::new(vec![ms(4_000), ms(4_001)]),
      boottime: RefCell::new(vec![ms(14_000)]),
      ..ScriptedClock::default()
    };

    assert_eq!(rule.sample(&clock, s13_inputs), None);
    assert!(!run(&mut rule, trusted(5_000, 10_000)));
    assert!(!run(&mut rule, trusted(8_000, 10_000)));
    assert!(run(&mut rule, trusted(8_001, 10_000)));
  }
}
