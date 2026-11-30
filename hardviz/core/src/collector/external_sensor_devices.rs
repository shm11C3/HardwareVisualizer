//! External Sensor Device on-demand collection (#2527, #2531).
//!
//! Live readings of USB cooling and power devices, collected only while a
//! consumer asks for them and never part of the periodic
//! [`crate::models::MetricsSnapshot`], so they cannot reach the motherboard
//! lists, Power Draw or the Hardware Archive.
//!
//! - One collector per process owns this platform's provider instances and
//!   with them each provider's per-endpoint state.
//! - A minimum-interval guard returns the last collection when callers poll
//!   within [`LIVE_READ_MIN_INTERVAL`], so several callers cannot raise the
//!   device traffic rate.
//! - Providers are sampled in turn. One provider failing or finding nothing
//!   does not affect the others' devices (partial results).
//! - Devices are ordered by kind, then key.
//! - With no provider the platform is Unsupported.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::infrastructure::providers::external_sensor_device::ExternalSensorDeviceProvider;
use crate::log_warn;
use crate::models::{ExternalSensorDeviceCollection, SensorSupport};

/// Minimum interval between collection passes. Calls inside the window
/// return the cached collection instead of sampling the providers.
pub const LIVE_READ_MIN_INTERVAL: Duration = Duration::from_secs(1);

struct CollectorState {
  providers: Vec<Box<dyn ExternalSensorDeviceProvider>>,
  last_reading: Option<(Instant, ExternalSensorDeviceCollection)>,
}

/// On-demand External Sensor Device collector. Holds the provider instances
/// and the last collection; never persists anything.
pub struct ExternalSensorDeviceCollector {
  state: Mutex<CollectorState>,
}

impl ExternalSensorDeviceCollector {
  /// Takes ownership of the platform's providers, from
  /// [`crate::platform::traits::SensorPlatform::external_sensor_device_providers`].
  pub fn new(providers: Vec<Box<dyn ExternalSensorDeviceProvider>>) -> Self {
    Self {
      state: Mutex::new(CollectorState {
        providers,
        last_reading: None,
      }),
    }
  }

  /// Samples every provider, returning the last collection when called
  /// again within [`LIVE_READ_MIN_INTERVAL`]. Blocking: callers on an async
  /// runtime should use `spawn_blocking`.
  pub fn read(&self) -> ExternalSensorDeviceCollection {
    self.read_at(Instant::now())
  }

  fn read_at(&self, now: Instant) -> ExternalSensorDeviceCollection {
    // The lock is held across the provider reads on purpose: concurrent
    // callers serialize here, and whoever loses the race finds a fresh
    // collection inside the interval guard instead of re-sampling.
    let mut state = self.state.lock().unwrap();

    if state.providers.is_empty() {
      return ExternalSensorDeviceCollection::unsupported();
    }

    if let Some((collected_at, reading)) = &state.last_reading
      && now.duration_since(*collected_at) < LIVE_READ_MIN_INTERVAL
    {
      return reading.clone();
    }

    let mut devices = Vec::new();
    for provider in &mut state.providers {
      match provider.sample() {
        Ok(provider_devices) => devices.extend(provider_devices),
        Err(e) => {
          log_warn!(
            "External sensor device provider failed; keeping the other providers' devices",
            "collector::external_sensor_devices::read",
            Some(e)
          );
        }
      }
    }
    devices.sort_by(|a, b| a.kind.cmp(&b.kind).then_with(|| a.key.cmp(&b.key)));

    let collection = ExternalSensorDeviceCollection {
      platform_support: SensorSupport::Supported,
      devices,
    };
    state.last_reading = Some((now, collection.clone()));
    collection
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::models::{
    ExternalSensorChannel, ExternalSensorChannelRole, ExternalSensorDevice,
    ExternalSensorDeviceAvailability, ExternalSensorDeviceKey, ExternalSensorDeviceKind,
    ExternalSensorQuantity, ExternalSensorValue,
  };
  use std::collections::VecDeque;
  use std::sync::Arc;
  use std::sync::atomic::{AtomicUsize, Ordering};

  type Sample = Result<Vec<ExternalSensorDevice>, String>;

  /// Answers each sample with the next scripted result, repeating the last.
  struct FakeProvider {
    samples: VecDeque<Sample>,
    reads: Arc<AtomicUsize>,
  }

  impl ExternalSensorDeviceProvider for FakeProvider {
    fn sample(&mut self) -> Sample {
      self.reads.fetch_add(1, Ordering::SeqCst);
      if self.samples.len() > 1 {
        self.samples.pop_front().unwrap()
      } else {
        self.samples.front().cloned().unwrap()
      }
    }
  }

  fn provider(
    samples: Vec<Sample>,
  ) -> (Box<dyn ExternalSensorDeviceProvider>, Arc<AtomicUsize>) {
    let reads = Arc::new(AtomicUsize::new(0));
    let provider = FakeProvider {
      samples: samples.into(),
      reads: Arc::clone(&reads),
    };
    (Box::new(provider), reads)
  }

  fn device(
    key: &str,
    kind: ExternalSensorDeviceKind,
    display_name: &str,
    channels: Vec<ExternalSensorChannel>,
  ) -> ExternalSensorDevice {
    ExternalSensorDevice::new(
      ExternalSensorDeviceKey::new(key),
      kind,
      display_name,
      "fake / Linux hwmon",
      ExternalSensorDeviceAvailability::Available,
      channels,
    )
    .unwrap()
  }

  fn fan(rpm: u32) -> ExternalSensorChannel {
    ExternalSensorChannel {
      role: ExternalSensorChannelRole::Fan,
      quantity: ExternalSensorQuantity::RotationalSpeed(ExternalSensorValue::Reading(
        rpm,
      )),
    }
  }

  fn total_output(watts: f32) -> ExternalSensorChannel {
    ExternalSensorChannel {
      role: ExternalSensorChannelRole::TotalOutput,
      quantity: ExternalSensorQuantity::Power(ExternalSensorValue::Reading(watts)),
    }
  }

  fn psu(suffix: &str, fan_rpm: u32, watts: f32) -> ExternalSensorDevice {
    device(
      &format!("linux-hid:0003:1B1C:1C05.{suffix}"),
      ExternalSensorDeviceKind::PowerSupply,
      "Corsair HX750i",
      vec![fan(fan_rpm), total_output(watts)],
    )
  }

  fn kraken(suffix: &str) -> ExternalSensorDevice {
    device(
      &format!("linux-hid:0003:1E71:170E.{suffix}"),
      ExternalSensorDeviceKind::Cooler,
      "NZXT Kraken X42–X72",
      vec![fan(1200)],
    )
  }

  fn keys(collection: &ExternalSensorDeviceCollection) -> Vec<&str> {
    collection
      .devices
      .iter()
      .map(|device| device.key.as_str())
      .collect()
  }

  #[test]
  fn no_provider_is_unsupported() {
    let collector = ExternalSensorDeviceCollector::new(Vec::new());

    assert_eq!(
      collector.read_at(Instant::now()),
      ExternalSensorDeviceCollection::unsupported()
    );
  }

  #[test]
  fn a_provider_finding_nothing_is_supported_and_empty() {
    let (only, _) = provider(vec![Ok(Vec::new())]);
    let collector = ExternalSensorDeviceCollector::new(vec![only]);

    let collection = collector.read_at(Instant::now());

    assert_eq!(collection.platform_support, SensorSupport::Supported);
    assert!(collection.devices.is_empty());
  }

  #[test]
  fn two_calls_within_the_floor_cause_one_provider_read() {
    let (only, reads) = provider(vec![Ok(vec![psu("0007", 0, 120.0)])]);
    let collector = ExternalSensorDeviceCollector::new(vec![only]);
    let t0 = Instant::now();

    let first = collector.read_at(t0);
    let second = collector.read_at(t0 + Duration::from_millis(999));

    assert_eq!(first, second);
    assert_eq!(reads.load(Ordering::SeqCst), 1);
  }

  #[test]
  fn a_call_after_the_floor_reads_again() {
    let (only, reads) = provider(vec![
      Ok(vec![psu("0007", 0, 120.0)]),
      Ok(vec![psu("0007", 640, 310.0)]),
    ]);
    let collector = ExternalSensorDeviceCollector::new(vec![only]);
    let t0 = Instant::now();

    collector.read_at(t0);
    let second = collector.read_at(t0 + LIVE_READ_MIN_INTERVAL);

    assert_eq!(reads.load(Ordering::SeqCst), 2);
    assert_eq!(second.devices, vec![psu("0007", 640, 310.0)]);
  }

  #[test]
  fn one_provider_failing_keeps_the_other_providers_devices() {
    let (failing, failing_reads) =
      provider(vec![Err("hidraw enumeration failed".into())]);
    let (empty, _) = provider(vec![Ok(Vec::new())]);
    let (working, _) = provider(vec![Ok(vec![psu("0007", 0, 120.0)])]);
    let collector = ExternalSensorDeviceCollector::new(vec![failing, empty, working]);

    let collection = collector.read_at(Instant::now());

    assert_eq!(failing_reads.load(Ordering::SeqCst), 1);
    assert_eq!(collection.platform_support, SensorSupport::Supported);
    assert_eq!(collection.devices, vec![psu("0007", 0, 120.0)]);
  }

  #[test]
  fn devices_are_ordered_by_kind_then_key() {
    let (psus, _) = provider(vec![Ok(vec![psu("0008", 0, 1.0), psu("0007", 0, 2.0)])]);
    let (coolers, _) = provider(vec![Ok(vec![kraken("000A"), kraken("0003")])]);
    let collector = ExternalSensorDeviceCollector::new(vec![psus, coolers]);

    let collection = collector.read_at(Instant::now());

    assert_eq!(
      keys(&collection),
      [
        "linux-hid:0003:1E71:170E.0003",
        "linux-hid:0003:1E71:170E.000A",
        "linux-hid:0003:1B1C:1C05.0007",
        "linux-hid:0003:1B1C:1C05.0008",
      ]
    );
  }

  #[test]
  fn identical_devices_differing_only_in_the_hid_suffix_stay_separate() {
    let (psus, _) = provider(vec![
      Ok(vec![psu("0007", 0, 120.0), psu("0008", 640, 310.0)]),
      // The second sample sees only `.0008`, with new values.
      Ok(vec![psu("0008", 700, 330.0)]),
    ]);
    let collector = ExternalSensorDeviceCollector::new(vec![psus]);
    let t0 = Instant::now();

    let first = collector.read_at(t0);
    let cached = collector.read_at(t0 + Duration::from_millis(500));
    let second = collector.read_at(t0 + LIVE_READ_MIN_INTERVAL);

    // Each device keeps its own channels; nothing is merged or summed.
    assert_eq!(
      first.devices,
      vec![psu("0007", 0, 120.0), psu("0008", 640, 310.0)]
    );
    assert_eq!(cached, first);
    // A device that is gone is not carried over from the cached collection,
    // and the remaining one carries only its own new readings.
    assert_eq!(second.devices, vec![psu("0008", 700, 330.0)]);
  }
}
