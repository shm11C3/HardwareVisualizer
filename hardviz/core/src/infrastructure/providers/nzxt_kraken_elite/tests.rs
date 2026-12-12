//! Synthetic fixtures of the spec's acceptance table. Every report here is
//! synthetic: E1 run 1 at 2.342 s with the listed bytes changed, and a
//! made-up serial in bytes 2–9.

use super::*;
use crate::models::FanSpeedStatus;

const PATH: &str =
  r"\\?\HID#VID_1E71&PID_300C&MI_01#b&0&0&0000#{4d1e55b2-f16f-11cf-88cb-001111000030}";

fn ms(milliseconds: u64) -> Duration {
  Duration::from_millis(milliseconds)
}

fn s(seconds: f64) -> Duration {
  Duration::from_secs_f64(seconds)
}

/// The base report: `75 02`, a synthetic serial, `00 00 00 00 01`, bytes
/// 15–26 `20 01 29 0B 64 64 01 02 79 04 37 37`, then zeros.
fn report() -> [u8; 64] {
  let mut report = [0u8; 64];
  report[..2].copy_from_slice(&[0x75, 0x02]);
  report[2..10].copy_from_slice(&[0xA5; 8]);
  report[14] = 0x01;
  report[15..27].copy_from_slice(&[
    0x20, 0x01, 0x29, 0x0B, 0x64, 0x64, 0x01, 0x02, 0x79, 0x04, 0x37, 0x37,
  ]);
  report
}

fn with(changes: &[(usize, u8)]) -> [u8; 64] {
  let mut report = report();
  for &(offset, value) in changes {
    report[offset] = value;
  }
  report
}

/// Accepts `report` from a read issued at `issued` and observed 400 ms later.
fn accept_at(
  session: &mut ReadSession,
  report: &[u8],
  issued: Duration,
) -> Option<AcceptedSet> {
  session.accept(report, issued, issued + ms(400))
}

fn decoded(report: &[u8]) -> Option<Readings> {
  let mut session = ReadSession::new(Duration::ZERO);
  accept_at(&mut session, report, s(1.0)).map(|set| set.readings)
}

fn speed(rpm: u32) -> ExternalSensorQuantity {
  ExternalSensorQuantity::RotationalSpeed(ExternalSensorValue::Reading(rpm))
}

fn quantities(
  device: &ExternalSensorDevice,
) -> Vec<(ExternalSensorChannelRole, ExternalSensorQuantity)> {
  device
    .channels()
    .iter()
    .map(|channel| (channel.role, channel.quantity))
    .collect()
}

#[test]
fn admits_only_the_kraken_elite_identity_and_its_status_collection() {
  assert!(is_cooler_identity(0x1E71, 0x300C));
  for (vendor, product) in [
    (0x1E71, 0x2012),
    (0x1E71, 0x201B),
    (0x1E71, 0x300E),
    (0x1B1C, 0x300C),
  ] {
    assert!(
      !is_cooler_identity(vendor, product),
      "{vendor:04X}:{product:04X}"
    );
  }

  assert!(is_status_collection(0xFF00, 0x0001, 64));
  assert!(!is_status_collection(0xFF00, 0x0002, 64));
  assert!(!is_status_collection(0xFF00, 0x0001, 65));
  assert!(!is_status_collection(0xFF01, 0x0001, 64));
}

#[test]
fn publishes_the_base_report_as_one_cooler_with_coolant_pump_and_fan() {
  let mut control = ReaderControl::default();
  let mut session = ReadSession::new(s(9.0));
  let set = accept_at(&mut session, &report(), s(10.0)).expect("accepted");
  control.store(set);

  let readings = control.publishable(s(10.4)).expect("fresh");
  let device = device(PATH, EndpointReading::Published(readings)).unwrap();

  assert_eq!(device.kind, ExternalSensorDeviceKind::Cooler);
  assert_eq!(
    device.availability,
    ExternalSensorDeviceAvailability::Available
  );
  assert_eq!(
    quantities(&device),
    vec![
      (
        ExternalSensorChannelRole::Coolant,
        ExternalSensorQuantity::Temperature(ExternalSensorValue::Reading(32.1)),
      ),
      (ExternalSensorChannelRole::Fan, speed(1145)),
      (ExternalSensorChannelRole::Pump, speed(2857)),
    ]
  );
  assert_eq!(speed(2857).fan_speed_status(), Some(FanSpeedStatus::Active));
}

#[test]
fn decodes_tenths_and_the_fan_speed_of_run_two_values() {
  let readings =
    decoded(&with(&[(15, 0x22), (16, 0x05), (23, 0xA6), (24, 0x04)])).unwrap();

  assert_eq!(readings.coolant, ExternalSensorValue::Reading(34.5));
  assert_eq!(readings.fan_rpm, 1190);
  assert_eq!(readings.pump_rpm, 2857);
}

#[test]
fn a_stopped_fan_is_an_inactive_reading_beside_unchanged_siblings() {
  let readings = decoded(&with(&[(23, 0x00), (24, 0x00)])).unwrap();

  assert_eq!(readings.fan_rpm, 0);
  assert_eq!(
    speed(readings.fan_rpm).fan_speed_status(),
    Some(FanSpeedStatus::Inactive)
  );
  assert_eq!(readings.coolant, ExternalSensorValue::Reading(32.1));
  assert_eq!(readings.pump_rpm, 2857);
}

#[test]
fn a_tenths_byte_above_nine_makes_only_coolant_unavailable() {
  let readings = decoded(&with(&[(16, 0x0A)])).unwrap();

  assert_eq!(readings.coolant, ExternalSensorValue::Unavailable);
  assert_eq!((readings.pump_rpm, readings.fan_rpm), (2857, 1145));
}

#[test]
fn coolant_above_125_degrees_is_omitted_and_61_degrees_is_published() {
  let hot = decoded(&with(&[(15, 0x7E), (16, 0x00)])).unwrap();
  assert_eq!(hot.coolant, ExternalSensorValue::Unavailable);
  assert_eq!((hot.pump_rpm, hot.fan_rpm), (2857, 1145));

  let edge = decoded(&with(&[(15, 0x7D), (16, 0x00)])).unwrap();
  assert_eq!(edge.coolant, ExternalSensorValue::Reading(125.0));

  let forced_pump = decoded(&with(&[(15, 0x3D), (16, 0x00)])).unwrap();
  assert_eq!(forced_pump.coolant, ExternalSensorValue::Reading(61.0));
}

#[test]
fn ignores_fault_reports_other_variants_other_report_ids_and_wrong_lengths() {
  assert_eq!(decoded(&with(&[(15, 0xFF), (16, 0xFF)])), None);
  assert_eq!(decoded(&with(&[(1, 0x01)])), None);
  for id in [0xFF, 0x37, 0x11] {
    assert_eq!(decoded(&with(&[(0, id)])), None, "report ID {id:#04X}");
  }

  let short = report();
  assert_eq!(decoded(&short[..63]), None);
  let mut long = report().to_vec();
  long.push(0);
  assert_eq!(decoded(&long), None);
}

#[test]
fn a_fault_report_leaves_the_previous_set_to_age_out() {
  let mut control = ReaderControl::default();
  let mut session = ReadSession::new(s(9.0));
  control.store(accept_at(&mut session, &report(), s(10.0)).unwrap());

  assert_eq!(
    accept_at(&mut session, &with(&[(15, 0xFF), (16, 0xFF)]), s(11.0)),
    None
  );

  assert!(control.publishable(s(12.9)).is_some());
  assert_eq!(control.publishable(s(13.0)), None);
  assert_eq!(session.release_at(), s(13.0));
}

#[test]
fn ignores_a_report_that_completed_too_soon_or_was_observed_too_late() {
  let mut session = ReadSession::new(s(9.0));
  let base = report();

  assert_eq!(session.accept(&base, s(10.0), s(10.0) + ms(10)), None);
  assert_eq!(session.accept(&base, s(10.0), s(13.4)), None);
  assert_eq!(session.accept(&base, s(10.0), s(9.9)), None);
  assert_eq!(
    session.release_at(),
    s(12.0),
    "ignored reports change nothing"
  );

  assert!(session.accept(&base, s(10.0), s(10.0) + ms(50)).is_some());
  assert!(session.accept(&base, s(20.0), s(23.0)).is_some());
}

#[test]
fn an_ignored_report_keeps_the_previous_set_aging_from_its_own_receive_time() {
  let mut control = ReaderControl::default();
  let mut session = ReadSession::new(s(9.0));
  control.store(accept_at(&mut session, &report(), s(10.0)).unwrap());

  let queued = with(&[(15, 0x30)]);
  assert_eq!(session.accept(&queued, s(11.0), s(11.0) + ms(10)), None);

  let readings = control.publishable(s(12.9)).unwrap();
  assert_eq!(readings.coolant, ExternalSensorValue::Reading(32.1));
  assert_eq!(control.publishable(s(13.0)), None);
}

#[test]
fn a_set_received_3_2_s_before_the_sample_is_not_published() {
  let mut control = ReaderControl::default();
  let mut session = ReadSession::new(s(0.0));
  control.store(accept_at(&mut session, &report(), s(1.0)).unwrap());

  assert_eq!(control.publishable(s(4.2)), None);
  let device = device(PATH, EndpointReading::AwaitingFreshReadings).unwrap();
  assert_eq!(
    device.availability,
    ExternalSensorDeviceAvailability::Unavailable {
      reason: ExternalSensorDeviceUnavailableReason::AwaitingFreshReadings,
    }
  );
  assert!(device.channels().iter().all(|channel| {
    matches!(
      channel.quantity,
      ExternalSensorQuantity::Temperature(ExternalSensorValue::Unavailable)
        | ExternalSensorQuantity::RotationalSpeed(ExternalSensorValue::Unavailable)
    )
  }));
}

#[test]
fn releases_from_the_receive_time_and_retries_30_s_after_the_close() {
  let mut control = ReaderControl::default();
  assert!(control.request(s(9.0)));
  let mut session = ReadSession::new(s(9.0));

  // Read issued at I = 10.0 s, accepted at 11.9 s; no later report.
  let set = session.accept(&report(), s(10.0), s(11.9)).unwrap();
  control.store(set);
  control.request(s(12.0));

  assert_eq!(session.release_at(), s(13.0));
  assert_eq!(control.close_reason(&session, s(12.9)), None);
  assert_eq!(
    control.close_reason(&session, s(13.0)),
    Some(CloseReason::Released)
  );
  assert!(control.publishable(s(12.9)).is_some());
  assert_eq!(control.publishable(s(13.0)), None);

  control.closed(CloseReason::Released, s(13.0));
  assert!(!control.request(s(42.9)));
  assert!(control.request(s(43.0)));
}

#[test]
fn an_open_with_no_report_in_3_s_closes_and_waits_30_s() {
  let mut control = ReaderControl::default();
  assert!(control.request(s(5.0)));
  let session = ReadSession::new(s(5.0));
  control.request(s(7.0));

  assert_eq!(control.close_reason(&session, s(7.9)), None);
  assert_eq!(
    control.close_reason(&session, s(8.0)),
    Some(CloseReason::Released)
  );
  control.closed(CloseReason::Released, s(8.0));

  assert!(!control.request(s(37.9)));
  assert!(control.request(s(38.0)));
}

#[test]
fn a_read_failing_right_after_an_accepted_report_makes_the_channels_unavailable() {
  let mut control = ReaderControl::default();
  assert!(control.request(s(9.0)));
  let mut session = ReadSession::new(s(9.0));
  control.store(accept_at(&mut session, &report(), s(10.0)).unwrap());
  assert!(control.publishable(s(10.5)).is_some());

  control.closed(CloseReason::ReadFailed, s(10.6));

  assert_eq!(control.publishable(s(10.7)), None);
}

#[test]
fn a_lapse_close_keeps_a_fresh_set_until_it_ages_out() {
  let mut control = ReaderControl::default();
  assert!(control.request(s(1.0)));
  let mut session = ReadSession::new(s(1.0));
  control.store(accept_at(&mut session, &report(), s(5.0)).unwrap());

  control.closed(CloseReason::NotRequested, s(6.1));

  assert!(control.publishable(s(7.9)).is_some());
  assert_eq!(control.publishable(s(8.0)), None);
}

#[test]
fn a_failed_open_or_read_waits_30_s_before_the_next_open() {
  for reason in [CloseReason::OpenFailed, CloseReason::ReadFailed] {
    let mut control = ReaderControl::default();
    assert!(control.request(s(1.0)));
    control.closed(reason, s(1.0));

    assert!(!control.request(s(2.0)), "{reason:?}");
    assert!(!control.request(s(30.9)), "{reason:?}");
    assert!(control.request(s(31.0)), "{reason:?}");
  }
}

#[test]
fn only_one_reader_runs_per_collection() {
  let mut control = ReaderControl::default();
  assert!(control.request(s(1.0)));
  assert!(!control.request(s(3.0)));
}

#[test]
fn a_reader_closes_when_readings_stop_being_requested_and_reopens_on_request() {
  let mut control = ReaderControl::default();
  assert!(control.request(s(1.0)));
  let mut session = ReadSession::new(s(1.0));
  control.store(session.accept(&report(), s(5.0), s(5.5)).unwrap());

  assert_eq!(control.close_reason(&session, s(6.0)), None);
  assert_eq!(
    control.close_reason(&session, s(6.1)),
    Some(CloseReason::NotRequested)
  );
  control.closed(CloseReason::NotRequested, s(6.1));

  assert!(control.request(s(6.2)), "no retry delay after a lapse");
}

#[test]
fn an_unqualified_collection_lists_three_unavailable_channels() {
  let device = device(PATH, EndpointReading::NotQualified).unwrap();

  assert_eq!(
    device.availability,
    ExternalSensorDeviceAvailability::Unavailable {
      reason: ExternalSensorDeviceUnavailableReason::EndpointNotQualified,
    }
  );
  assert_eq!(device.channels().len(), 3);
}

#[test]
fn two_collections_are_two_coolers_with_distinct_keys() {
  let other = PATH.replace("0000#", "0001#");
  let first = device(PATH, EndpointReading::AwaitingFreshReadings).unwrap();
  let second = device(&other, EndpointReading::AwaitingFreshReadings).unwrap();

  assert_ne!(first.key, second.key);
  assert!(
    first
      .key
      .as_str()
      .starts_with("windows-hid:\\\\?\\hid#vid_1e71&pid_300c")
  );
  assert_eq!(
    first.provider,
    ExternalSensorDeviceProviderKind::WindowsNzxtKrakenEliteHid
  );
}
