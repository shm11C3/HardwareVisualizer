use crate::infrastructure::providers::windows::pawn_io::{
  client::release_shared_intel_msr,
  cpu::{
    ccd_temperature::AmdCcdTarget, power::CpuPowerSampler,
    temperature::CpuTemperatureSampler,
  },
  super_io::{
    diagnostics::read_super_io_chip_id_diagnostics,
    motherboard::{MotherboardSensorSampler, end_motherboard_monitoring_session},
  },
};
use crate::models::{
  AttemptResult, CpuCcdTemperature, CpuTemperatureNotAnswered, MotherboardNotAnswered,
  MotherboardSensorCollection, SensorAvailability, SensorSupport, TemperatureSample,
  hardware::SuperIoChipIdDiagnostics,
};
use crate::platform::windows::sensors::{
  build_temperature_sample, motherboard_attempt_result,
  motherboard_collection_from_readout, temperature_attempt_result,
};
use crate::sensor_service::protocol::*;

use super::uptime_ms;

pub(super) const CPU_INTERVAL_MS: u64 = 1_000;
// Leave headroom over the ITE sampler's 1.5 s floor for the coarse uptime clock.
const MOTHERBOARD_INTERVAL_MS: u64 = 1_600;
const REOPEN_FAILED_PROVIDER_MS: u64 = 30_000;
const IDLE_RELEASE_MS: u64 = 15_000;
const DIAGNOSTIC_INTERVAL_MS: u64 = 60_000;

/// A reading together with whether its attempt answered. Both come from one
/// attempt, so they are cached, expired and stamped together.
#[derive(Clone)]
struct Attempted<T, R> {
  sample: T,
  result: AttemptResult<R>,
}

impl<T, R> Reading<Attempted<T, R>> {
  fn split(self) -> (Reading<T>, Reading<AttemptResult<R>>) {
    let acquired_at_ms = self.acquired_at_ms;
    (
      Reading {
        acquired_at_ms,
        value: self.value.sample,
      },
      Reading {
        acquired_at_ms,
        value: self.value.result,
      },
    )
  }
}

struct Slot<S, T> {
  sampler: Option<(u64, S)>,
  reading: Option<Reading<T>>,
}

impl<S, T> Default for Slot<S, T> {
  fn default() -> Self {
    Self {
      sampler: None,
      reading: None,
    }
  }
}

impl<S, T: Clone> Slot<S, T> {
  fn sample(
    &mut self,
    now: u64,
    interval: u64,
    open: impl FnOnce() -> S,
    read: impl FnOnce(&mut S) -> (T, bool),
  ) -> Reading<T> {
    if let Some(cached) = &self.reading
      && now.saturating_sub(cached.acquired_at_ms) < interval
    {
      return cached.clone();
    }

    let (opened, sampler) = self.sampler.get_or_insert_with(|| (now, open()));
    let (value, reopen) = read(sampler);

    if reopen && now.saturating_sub(*opened) >= REOPEN_FAILED_PROVIDER_MS {
      self.sampler = None;
    }

    let reading = Reading {
      acquired_at_ms: uptime_ms(),
      value,
    };
    self.reading = Some(reading.clone());
    reading
  }
}

pub(super) struct Providers {
  temperature:
    Slot<CpuTemperatureSampler, Attempted<TemperatureSample, CpuTemperatureNotAnswered>>,
  ccd_reading: Option<(AmdCcdTarget, Reading<Vec<CpuCcdTemperature>>)>,
  last_ccd_request_ms: Option<u64>,
  power: Slot<CpuPowerSampler, CpuPower>,
  motherboard: Slot<
    MotherboardSensorSampler,
    Attempted<MotherboardSensorCollection, MotherboardNotAnswered>,
  >,
  diagnostics: Option<(u64, SuperIoChipIdDiagnostics)>,
  last_sample_ms: Option<u64>,
}

impl Providers {
  pub(super) fn new() -> Self {
    Self {
      temperature: Slot::default(),
      ccd_reading: None,
      last_ccd_request_ms: None,
      power: Slot::default(),
      motherboard: Slot::default(),
      diagnostics: None,
      last_sample_ms: None,
    }
  }

  pub(super) fn reset(&mut self) {
    self.ccd_reading = None;
    self.last_ccd_request_ms = None;
    self.release_monitor_samplers();
    self.diagnostics = None;
  }

  fn release_monitor_samplers(&mut self) {
    self.temperature.reading = None;
    if self.last_ccd_request_ms.is_none() {
      self.temperature.sampler = None;
    }
    self.power = Slot::default();
    // Drop the motherboard sampler before ending its monitoring session, so
    // the released path is not counted as a discard in the next session.
    // Owed Super I/O cleanup survives the session end.
    self.motherboard = Slot::default();
    end_motherboard_monitoring_session();
    self.last_sample_ms = None;
    release_shared_intel_msr();
  }

  pub(super) fn expire_idle(&mut self) {
    let now = uptime_ms();
    if self
      .last_ccd_request_ms
      .is_some_and(|at| now.saturating_sub(at) > IDLE_RELEASE_MS)
    {
      self.ccd_reading = None;
      self.last_ccd_request_ms = None;
      if self.last_sample_ms.is_none() {
        self.temperature.sampler = None;
      }
    }
    if self
      .last_sample_ms
      .is_some_and(|at| now.saturating_sub(at) > IDLE_RELEASE_MS)
    {
      self.release_monitor_samplers();
    }
  }

  pub(super) fn sample(&mut self) -> Snapshot {
    let now = uptime_ms();

    // Reset the sampling baseline after a gap, including suspend before SCM's
    // power event reaches the service. Diagnostics cannot extend this lifetime.
    if self
      .last_sample_ms
      .is_some_and(|at| now.saturating_sub(at) > FRESHNESS_MS)
    {
      self.release_monitor_samplers();
    }

    self.last_sample_ms = Some(now);

    let (temperature, temperature_result) = self
      .temperature
      .sample(
        now,
        CPU_INTERVAL_MS,
        CpuTemperatureSampler::new,
        |sampler| {
          let pawnio = sampler.sample();
          let result = temperature_attempt_result(&pawnio);
          let sample = build_temperature_sample(pawnio, Vec::new());
          let reopen =
            matches!(sample.availability, SensorAvailability::Unavailable { .. });
          (Attempted { sample, result }, reopen)
        },
      )
      .split();
    let (motherboard, motherboard_result) = self
      .motherboard
      .sample(
        now,
        MOTHERBOARD_INTERVAL_MS,
        MotherboardSensorSampler::new,
        |sampler| {
          let readout = sampler.readout();
          let result = motherboard_attempt_result(&readout.sample);
          let sample = motherboard_collection_from_readout(readout);
          let reopen =
            matches!(sample.availability, SensorAvailability::Unavailable { .. });
          (Attempted { sample, result }, reopen)
        },
      )
      .split();

    Snapshot {
      temperature,
      power: self
        .power
        .sample(now, CPU_INTERVAL_MS, CpuPowerSampler::new, |sampler| {
          let sample = sampler.sample();
          let support = if sampler.diagnostics.selected_enablement.is_some() {
            SensorSupport::Supported
          } else {
            SensorSupport::Unsupported
          };
          let reopen = should_reopen_cpu_power(support, sample.is_ok());
          let watts = sample.ok().flatten().map(|v| v as f32);

          (CpuPower { watts, support }, reopen)
        }),
      motherboard,
      temperature_result,
      motherboard_result,
    }
  }

  pub(super) fn cpu_ccd_temperatures(
    &mut self,
  ) -> Option<Reading<Vec<CpuCcdTemperature>>> {
    self.sample_ccd_temperatures(AmdCcdTarget::detect(), uptime_ms())
  }

  fn sample_ccd_temperatures(
    &mut self,
    target: Option<AmdCcdTarget>,
    now: u64,
  ) -> Option<Reading<Vec<CpuCcdTemperature>>> {
    let Some(target) = target else {
      self.ccd_reading = None;
      return None;
    };

    self.last_ccd_request_ms = Some(now);
    if let Some((cached_target, cached)) = &self.ccd_reading
      && *cached_target == target
      && cached.is_fresh(now)
      && now - cached.acquired_at_ms < CPU_INTERVAL_MS
    {
      return Some(cached.clone());
    }

    // Reuse the same RyzenSMU handle as package temperature. This request
    // does not touch the package reading or its cadence.
    let (opened, sampler) = self
      .temperature
      .sampler
      .get_or_insert_with(|| (now, CpuTemperatureSampler::new()));
    let (value, reopen) = sampler.sample_ccd(target);
    if reopen && now.saturating_sub(*opened) >= REOPEN_FAILED_PROVIDER_MS {
      self.temperature.sampler = None;
    }

    let Some(value) = value else {
      self.ccd_reading = None;
      return None;
    };
    let reading = Reading {
      acquired_at_ms: uptime_ms(),
      value,
    };
    self.ccd_reading = Some((target, reading.clone()));
    Some(reading)
  }

  pub(super) fn diagnostics(&mut self) -> SuperIoChipIdDiagnostics {
    let now = uptime_ms();

    if self
      .diagnostics
      .as_ref()
      .is_none_or(|(at, _)| now.saturating_sub(*at) >= DIAGNOSTIC_INTERVAL_MS)
    {
      self.diagnostics = Some((now, read_super_io_chip_id_diagnostics()));
    }

    self.diagnostics.as_ref().unwrap().1.clone()
  }
}

fn should_reopen_cpu_power(support: SensorSupport, sample_ok: bool) -> bool {
  support == SensorSupport::Supported && !sample_ok
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::infrastructure::providers::windows::pawn_io::cpu::ccd_temperature::{
    synthetic_dragon_range_target, synthetic_fire_range_target, synthetic_genoa_target,
    synthetic_raphael_target, synthetic_storm_peak_target, synthetic_target,
  };

  #[test]
  fn missing_ccd_module_returns_both_slots_and_keeps_the_package_cache() {
    let now = uptime_ms();
    let mut providers = Providers::new();
    providers.temperature.sampler =
      Some((now, CpuTemperatureSampler::synthetic_unavailable()));
    providers.temperature.reading = Some(Reading {
      acquired_at_ms: now,
      value: Attempted {
        sample: TemperatureSample {
          cpu_temperature: Some(63.0),
          ..Default::default()
        },
        result: AttemptResult::Answered,
      },
    });

    let expected = [
      CpuCcdTemperature {
        package_index: 0,
        ccd_slot: 1,
        temperature_celsius: None,
      },
      CpuCcdTemperature {
        package_index: 0,
        ccd_slot: 2,
        temperature_celsius: None,
      },
    ];
    let first = providers
      .sample_ccd_temperatures(Some(synthetic_target()), now)
      .unwrap();
    assert_eq!(first.value, expected);
    assert!(providers.temperature.sampler.is_some());

    let cached = providers
      .sample_ccd_temperatures(
        Some(synthetic_target()),
        first.acquired_at_ms + CPU_INTERVAL_MS - 1,
      )
      .unwrap();
    assert_eq!(cached.acquired_at_ms, first.acquired_at_ms);
    assert_eq!(cached.value, expected);
    assert!(providers.temperature.sampler.is_some());

    let retry_due = providers
      .sample_ccd_temperatures(
        Some(synthetic_target()),
        first.acquired_at_ms + REOPEN_FAILED_PROVIDER_MS,
      )
      .unwrap();
    assert_eq!(retry_due.value, expected);
    assert!(providers.temperature.sampler.is_none());

    let package = providers.temperature.reading.as_ref().unwrap();
    assert_eq!(package.acquired_at_ms, now);
    assert_eq!(package.value.sample.cpu_temperature, Some(63.0));
    assert!(providers.sample_ccd_temperatures(None, now).is_none());
    assert!(providers.ccd_reading.is_none());
  }

  #[test]
  fn module_required_profiles_do_not_invalidate_package_temperature() {
    for target in [
      synthetic_dragon_range_target(),
      synthetic_fire_range_target(),
      synthetic_genoa_target(),
      // Storm Peak rev 1, Synthetic fixture acceptance row 8 (module).
      synthetic_storm_peak_target(),
    ] {
      let now = uptime_ms();
      let mut providers = Providers::new();
      providers.temperature.sampler =
        Some((now, CpuTemperatureSampler::synthetic_unavailable()));
      providers.temperature.reading = Some(Reading {
        acquired_at_ms: now,
        value: Attempted {
          sample: TemperatureSample {
            cpu_temperature: Some(63.0),
            ..Default::default()
          },
          result: AttemptResult::Answered,
        },
      });

      assert!(
        providers
          .sample_ccd_temperatures(Some(target), now)
          .is_none()
      );
      assert!(providers.ccd_reading.is_none());
      assert_eq!(
        providers
          .temperature
          .reading
          .unwrap()
          .value
          .sample
          .cpu_temperature,
        Some(63.0)
      );
    }
  }

  #[test]
  fn ccd_cache_is_scoped_to_the_selected_register_map() {
    let now = uptime_ms();
    let vermeer = synthetic_target();
    let raphael = synthetic_raphael_target();
    let mut providers = Providers::new();
    providers.temperature.sampler =
      Some((now, CpuTemperatureSampler::synthetic_unavailable()));

    let mut previous = vermeer.unavailable_readings();
    previous[0].temperature_celsius = Some(40.0);
    previous[1].temperature_celsius = Some(54.0);
    providers.ccd_reading = Some((
      vermeer,
      Reading {
        acquired_at_ms: now,
        value: previous,
      },
    ));

    let reading = providers
      .sample_ccd_temperatures(Some(raphael), now)
      .unwrap();
    assert_eq!(reading.value, raphael.unavailable_readings());
    assert!(
      providers
        .ccd_reading
        .is_some_and(|(cached, _)| cached == raphael)
    );
  }

  #[test]
  fn shared_cache_keeps_the_original_acquisition_until_the_provider_is_due() {
    let mut slot = Slot::<(), u32>::default();
    let interval = MOTHERBOARD_INTERVAL_MS;
    let first = slot.sample(uptime_ms(), interval, || (), |_| (40, false));

    let cached = slot.sample(
      first.acquired_at_ms + interval - 1,
      interval,
      || panic!("cached reads must not open a sampler"),
      |_| panic!("cached reads must not touch hardware"),
    );

    assert_eq!(cached.acquired_at_ms, first.acquired_at_ms);
    assert_eq!(cached.value, 40);

    let next = slot.sample(
      first.acquired_at_ms + interval,
      interval,
      || panic!("reuse the open sampler"),
      |_| (42, false),
    );

    assert_eq!(next.value, 42);
  }

  #[test]
  fn cpu_power_reopens_only_when_supported_sampling_fails() {
    assert!(!should_reopen_cpu_power(SensorSupport::Unsupported, false));
    assert!(!should_reopen_cpu_power(SensorSupport::Unsupported, true));
    assert!(!should_reopen_cpu_power(SensorSupport::Supported, true));
    assert!(should_reopen_cpu_power(SensorSupport::Supported, false));
  }
}
