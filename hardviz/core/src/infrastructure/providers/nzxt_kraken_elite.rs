//! NZXT Kraken 2023 Elite rules of the Windows passive HID provider: the
//! identity and collection gates, the status-report gate and decode, the
//! read-wait window, the freshness, release and retry bounds, and the
//! External Sensor Device each qualifying collection becomes.
//!
//! Implemented from
//! `docs/specs/sensors/cooler-nzxt-kraken-2023-elite-windows-hid.md`
//! revision 1. The SetupDi enumeration, the handles and the reader thread
//! live in `windows/nzxt_kraken_elite_hid.rs`. This part calls no OS API, so
//! its tests run on every host and not only on Windows.
//!
//! The application sends nothing to the cooler. It decodes the status
//! responses that another program's requests produce, in practice NZXT CAM,
//! so readings exist only while such a program polls the cooler.

use std::time::Duration;

use crate::models::{
  DuplicateExternalSensorChannel, ExternalSensorChannel, ExternalSensorChannelRole,
  ExternalSensorDevice, ExternalSensorDeviceAvailability, ExternalSensorDeviceKey,
  ExternalSensorDeviceKind, ExternalSensorDeviceProviderKind,
  ExternalSensorDeviceUnavailableReason, ExternalSensorQuantity, ExternalSensorValue,
};

/// The spec's identity inventory maps `1E71:300C` to this one model.
const DISPLAY_NAME: &str = "NZXT Kraken 2023 Elite";
/// The readings are the cooler's answers to NZXT CAM's status requests.
const SOURCE: &str = "CAM status report / Windows HID";
const KEY_PREFIX: &str = "windows-hid:";

/// USB identity read with `HidD_GetAttributes`.
const VENDOR_ID: u16 = 0x1E71;
const PRODUCT_ID: u16 = 0x300C;
/// The vendor-defined collection that carries the status reports.
const USAGE_PAGE: u16 = 0xFF00;
const USAGE: u16 = 0x0001;
/// `InputReportByteLength` of that collection, report ID byte included.
pub(crate) const INPUT_REPORT_LENGTH: usize = 64;

const STATUS_REPORT_ID: u8 = 0x75;
/// The status-report variant whose offsets E1 checked against CAM.
const STATUS_VARIANT: u8 = 0x02;
/// Both coolant bytes at this value mark a fault report.
const FAULT_BYTE: u8 = 0xFF;
const COOLANT_WHOLE_OFFSET: usize = 15;
const COOLANT_TENTHS_OFFSET: usize = 16;
const PUMP_RPM_OFFSET: usize = 17;
const FAN_RPM_OFFSET: usize = 23;
const MAX_COOLANT_TENTHS_DIGIT: u8 = 9;
/// Admitted coolant range in tenths of a degree Celsius, −55 through 125 °C
/// inclusive.
const MIN_COOLANT_TENTHS: i32 = -550;
const MAX_COOLANT_TENTHS: i32 = 1250;

/// A report that completes sooner after its read was issued may already have
/// been waiting in the handle's queue, so its age is unknown.
const MIN_READ_WAIT: Duration = Duration::from_millis(50);
/// A report whose completion is observed later than this can be older than
/// the freshness bound.
const MAX_READ_WAIT: Duration = Duration::from_secs(3);
/// A set is published while its receive time is less than this before the
/// sample.
const FRESHNESS: Duration = Duration::from_secs(3);
/// The handle closes when no report has been accepted for this long, counted
/// from the open or from the receive time of the last accepted report.
const RELEASE: Duration = Duration::from_secs(3);
/// No open sooner than this after a failed open, a release or a failed read.
pub(crate) const RETRY_DELAY: Duration = Duration::from_secs(30);
/// Product policy: the readings count as requested while samples keep
/// arriving within this interval. It stays above the Performance panel's
/// 2 s poll, so a visible panel keeps the handle open and a hidden one
/// releases it.
const REQUEST_LAPSE: Duration = Duration::from_secs(5);

/// Whether `HidD_GetAttributes` reports the Kraken 2023 Elite identity.
pub(crate) fn is_cooler_identity(vendor_id: u16, product_id: u16) -> bool {
  vendor_id == VENDOR_ID && product_id == PRODUCT_ID
}

/// Whether `HidP_GetCaps` reports the collection that carries the status
/// reports.
pub(crate) fn is_status_collection(
  usage_page: u16,
  usage: u16,
  input_report_length: u16,
) -> bool {
  usage_page == USAGE_PAGE
    && usage == USAGE
    && usize::from(input_report_length) == INPUT_REPORT_LENGTH
}

/// One decoded status report. Pump and fan are always readings once the
/// report passed its gates; only coolant can be unavailable per report.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Readings {
  pub coolant: ExternalSensorValue<f32>,
  pub pump_rpm: u32,
  pub fan_rpm: u32,
}

/// Decodes an input report, or `None` when it fails a report gate: not
/// exactly 64 bytes, another report ID or variant, or a fault report. Duty
/// bytes are not decoded because nothing publishes them.
fn decode_status_report(report: &[u8]) -> Option<Readings> {
  if report.len() != INPUT_REPORT_LENGTH
    || report[0] != STATUS_REPORT_ID
    || report[1] != STATUS_VARIANT
  {
    return None;
  }
  let whole = report[COOLANT_WHOLE_OFFSET];
  let tenths = report[COOLANT_TENTHS_OFFSET];
  if whole == FAULT_BYTE && tenths == FAULT_BYTE {
    return None;
  }
  Some(Readings {
    coolant: decode_coolant(whole, tenths),
    pump_rpm: u16_le(report, PUMP_RPM_OFFSET),
    fan_rpm: u16_le(report, FAN_RPM_OFFSET),
  })
}

/// Whole degrees plus tenths. A tenths byte above 9 or a value outside the
/// admitted range is unavailable for this report; a high value inside the
/// range is real and kept.
fn decode_coolant(whole: u8, tenths: u8) -> ExternalSensorValue<f32> {
  if tenths > MAX_COOLANT_TENTHS_DIGIT {
    return ExternalSensorValue::Unavailable;
  }
  let coolant_tenths = i32::from(whole) * 10 + i32::from(tenths);
  if (MIN_COOLANT_TENTHS..=MAX_COOLANT_TENTHS).contains(&coolant_tenths) {
    ExternalSensorValue::Reading(coolant_tenths as f32 / 10.0)
  } else {
    ExternalSensorValue::Unavailable
  }
}

fn u16_le(report: &[u8], offset: usize) -> u32 {
  u32::from(u16::from_le_bytes([report[offset], report[offset + 1]]))
}

/// An accepted report: its readings and its receive time, the
/// `QueryUnbiasedInterruptTime` reading taken just before its read was
/// issued.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct AcceptedSet {
  received: Duration,
  readings: Readings,
}

/// Why the reader closed its handle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CloseReason {
  /// `CreateFile` failed: a sharing violation, denied access or a removed
  /// device.
  OpenFailed,
  /// No report was accepted within the release bound.
  Released,
  /// A pending read failed, for example because the device was removed.
  ReadFailed,
  /// Samples stopped arriving, or the provider is shutting down.
  NotRequested,
}

impl CloseReason {
  /// A failed open, a release and a failed read start the retry delay. A
  /// close because nobody asks for readings does not: asking again reopens
  /// unless an earlier delay is still running.
  fn starts_retry_delay(self) -> bool {
    !matches!(self, Self::NotRequested)
  }
}

/// One open handle: the open time and the receive time of the last accepted
/// report, which together give the release time.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ReadSession {
  opened_at: Duration,
  last_received: Option<Duration>,
}

impl ReadSession {
  pub(crate) fn new(opened_at: Duration) -> Self {
    Self {
      opened_at,
      last_received: None,
    }
  }

  /// When the handle closes unless a report is accepted first.
  pub(crate) fn release_at(&self) -> Duration {
    self.last_received.unwrap_or(self.opened_at) + RELEASE
  }

  /// Applies the report gates and the read-wait window to a completed read
  /// that was issued at `issued` and whose completion was observed at
  /// `completed`. A report that fails either is ignored and changes nothing.
  pub(crate) fn accept(
    &mut self,
    report: &[u8],
    issued: Duration,
    completed: Duration,
  ) -> Option<AcceptedSet> {
    let readings = decode_status_report(report)?;
    let wait = completed.checked_sub(issued)?;
    if !(MIN_READ_WAIT..=MAX_READ_WAIT).contains(&wait) {
      return None;
    }
    self.last_received = Some(issued);
    Some(AcceptedSet {
      received: issued,
      readings,
    })
  }
}

/// The state of one qualifying collection shared between the provider's
/// samples and its reader: the last accepted set, when readings were last
/// requested, whether a reader holds the handle, and the retry delay.
#[derive(Debug, Default)]
pub(crate) struct ReaderControl {
  latest: Option<AcceptedSet>,
  last_request: Option<Duration>,
  reading: bool,
  retry_not_before: Option<Duration>,
}

impl ReaderControl {
  /// Records that a sample at `now` asks for readings. Returns `true` when
  /// the caller should start a reader: none holds the handle and no retry
  /// delay is running. The reader counts as running from this call.
  pub(crate) fn request(&mut self, now: Duration) -> bool {
    self.last_request = Some(now);
    let may_open = self
      .retry_not_before
      .is_none_or(|not_before| now >= not_before);
    if self.reading || !may_open {
      return false;
    }
    self.reading = true;
    true
  }

  /// Why an open reader must close at `now`, or `None` while it may keep
  /// its handle.
  pub(crate) fn close_reason(
    &self,
    session: &ReadSession,
    now: Duration,
  ) -> Option<CloseReason> {
    if now >= session.release_at() {
      return Some(CloseReason::Released);
    }
    let requested = self
      .last_request
      .is_some_and(|request| now.saturating_sub(request) <= REQUEST_LAPSE);
    (!requested).then_some(CloseReason::NotRequested)
  }

  /// Replaces the published set with a newly accepted one.
  pub(crate) fn store(&mut self, set: AcceptedSet) {
    self.latest = Some(set);
  }

  /// Records that the reader closed its handle at `now`.
  /// A failed open, a release or a failed read also makes the channels
  /// Unavailable at once, so a set accepted just before a failed read is not
  /// published after it.
  pub(crate) fn closed(&mut self, reason: CloseReason, now: Duration) {
    self.reading = false;
    if reason.starts_retry_delay() {
      self.retry_not_before = Some(now + RETRY_DELAY);
      self.latest = None;
    }
  }

  /// The readings a sample at `now` publishes: the current set while its
  /// receive time is less than the freshness bound before `now`. Reading
  /// the in-memory set causes no I/O.
  pub(crate) fn publishable(&self, now: Duration) -> Option<Readings> {
    self
      .latest
      .filter(|set| now.saturating_sub(set.received) < FRESHNESS)
      .map(|set| set.readings)
  }
}

/// What a sample knows about one identity-matched collection.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum EndpointReading {
  /// The identity matches but the collection gate failed; it is never
  /// opened.
  NotQualified,
  /// No fresh accepted set: nothing polls the cooler, the reader is waiting
  /// for a response, or the retry delay is running.
  AwaitingFreshReadings,
  /// The readings of a fresh accepted set.
  Published(Readings),
}

/// The External Sensor Device of the collection at `device_path`. The
/// coolant, fan and pump channels are always present; a channel without an
/// admitted value is unavailable, never zero.
///
/// The device path identifies a cooler only within a session, as the key
/// must.
pub(crate) fn device(
  device_path: &str,
  reading: EndpointReading,
) -> Result<ExternalSensorDevice, DuplicateExternalSensorChannel> {
  let unavailable = |reason| ExternalSensorDeviceAvailability::Unavailable { reason };
  let (availability, coolant, fan, pump) = match reading {
    EndpointReading::NotQualified => (
      unavailable(ExternalSensorDeviceUnavailableReason::EndpointNotQualified),
      ExternalSensorValue::Unavailable,
      ExternalSensorValue::Unavailable,
      ExternalSensorValue::Unavailable,
    ),
    EndpointReading::AwaitingFreshReadings => (
      unavailable(ExternalSensorDeviceUnavailableReason::AwaitingFreshReadings),
      ExternalSensorValue::Unavailable,
      ExternalSensorValue::Unavailable,
      ExternalSensorValue::Unavailable,
    ),
    EndpointReading::Published(readings) => (
      ExternalSensorDeviceAvailability::Available,
      readings.coolant,
      ExternalSensorValue::Reading(readings.fan_rpm),
      ExternalSensorValue::Reading(readings.pump_rpm),
    ),
  };
  ExternalSensorDevice::new(
    ExternalSensorDeviceKey::new(format!(
      "{KEY_PREFIX}{}",
      device_path.to_ascii_lowercase()
    )),
    ExternalSensorDeviceProviderKind::WindowsNzxtKrakenEliteHid,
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

#[cfg(test)]
mod tests;
