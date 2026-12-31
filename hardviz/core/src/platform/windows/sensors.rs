use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crate::log_warn;
use crate::models::{
  AttemptResult, CpuTemperatureNotAnswered, ExternalComponentGuidanceCandidate,
  MotherboardNotAnswered, MotherboardSensorCollection, OptionalSensorProviderOutcomes,
  PowerDraw, ProviderAttemptOutcome, SensorAvailability, SensorSupport,
  SensorTemperature, TemperatureSample,
};
use crate::providers::windows::pawn_io::cpu::temperature::{
  CpuPackageTemperature, CpuPackageTemperatureError, CpuTemperatureSource,
};
use crate::providers::windows::pawn_io::super_io::motherboard::{
  MotherboardSensorError, MotherboardSensorReadout,
};
use crate::sensor_service::windows::SampleError;
use crate::utils::sync::lock_unpoisoned;

static MOTHERBOARD_SENSOR_FALLBACK_LOGGED: AtomicBool = AtomicBool::new(false);

/// How long a path that has answered must keep failing before its guidance is
/// offered. The service client retries about 1, 3, 7, 15, 31 and 61 s after the
/// first failure, later when requests time out, so this covers the attempt
/// that follows its longest (30 s) backoff.
const INTERRUPTION_GRACE: Duration = Duration::from_secs(90);

static MOTHERBOARD_GUIDANCE: Mutex<GuidanceGate> = Mutex::new(GuidanceGate::new());
#[cfg(feature = "full")]
static TEMPERATURE_GUIDANCE: Mutex<GuidanceGate> = Mutex::new(GuidanceGate::new());

/// Withholds a path's guidance while a failure may be a brief interruption.
///
/// A lost ISA mutex wait or a dropped service connection recovers by itself,
/// and a path that has answered shows its component is installed, so setup
/// guidance would be wrong. A path that never answered is offered at once.
struct GuidanceGate {
  answered: bool,
  failing_since: Option<Instant>,
}

impl GuidanceGate {
  const fn new() -> Self {
    Self {
      answered: false,
      failing_since: None,
    }
  }

  /// Record one sample and drop its guidance during the grace period. The
  /// period starts at the first failure, not the last answer, so the time a
  /// suspended machine spent asleep does not count.
  fn apply(
    &mut self,
    now: Instant,
    availability: &SensorAvailability,
    guidance: &mut Vec<ExternalComponentGuidanceCandidate>,
  ) {
    if matches!(availability, SensorAvailability::Available) {
      self.answered = true;
      self.failing_since = None;
      return;
    }
    // Without guidance the sample is pending or unsupported, not a failure.
    if guidance.is_empty() {
      return;
    }

    let failing_since = *self.failing_since.get_or_insert(now);
    if self.answered && now.duration_since(failing_since) < INTERRUPTION_GRACE {
      guidance.clear();
    }
  }
}

pub fn sample_motherboard_sensors() -> MotherboardSensorCollection {
  let mut sample = crate::sensor_service::windows::motherboard()
    .unwrap_or_else(motherboard_service_failure);
  lock_unpoisoned(&MOTHERBOARD_GUIDANCE).apply(
    Instant::now(),
    &sample.availability,
    &mut sample.guidance_candidates,
  );
  sample
}

fn motherboard_service_failure(error: SampleError) -> MotherboardSensorCollection {
  let mut sample = MotherboardSensorCollection::unavailable(error.to_string());

  if let SampleError::Unavailable(reason) = error {
    sample.guidance_candidates =
      vec![ExternalComponentGuidanceCandidate::pawnio_motherboard_sensors(reason)];
  }

  sample
}

#[cfg(any(feature = "full", test))]
fn temperature_service_failure(error: SampleError) -> TemperatureSample {
  let mut sample = TemperatureSample::unavailable(error.to_string());

  if let SampleError::Unavailable(reason) = error {
    sample.guidance_candidates =
      vec![ExternalComponentGuidanceCandidate::pawnio_cpu_package_temperature(reason)];
  }

  sample
}

/// Convert a provider readout without deriving support from its current rows.
pub(crate) fn motherboard_collection_from_readout(
  readout: MotherboardSensorReadout,
) -> MotherboardSensorCollection {
  let fan_support = readout.fan_support;
  match readout.sample {
    Ok(sample) => MotherboardSensorCollection {
      fan_support,
      sample,
      availability: SensorAvailability::Available,
      guidance_candidates: Vec::new(),
    },
    Err(error) => {
      let reason = error.to_string();
      if !MOTHERBOARD_SENSOR_FALLBACK_LOGGED.swap(true, Ordering::Relaxed) {
        log_warn!(
          "motherboard_sensor_sampling_failed",
          "platform::windows::sensors::sample_motherboard_sensors",
          Some(reason.clone())
        );
      }

      let (availability, fan_support) = if error.is_unsupported() {
        (
          SensorAvailability::unsupported(reason.clone()),
          SensorSupport::Unsupported,
        )
      } else {
        (SensorAvailability::unavailable(reason.clone()), fan_support)
      };

      MotherboardSensorCollection {
        sample: Default::default(),
        availability,
        fan_support,
        guidance_candidates: motherboard_guidance_candidates(&error),
      }
    }
  }
}

fn motherboard_guidance_candidates(
  error: &MotherboardSensorError,
) -> Vec<ExternalComponentGuidanceCandidate> {
  if !error.offers_pawnio_guidance() {
    return Vec::new();
  }

  vec![ExternalComponentGuidanceCandidate::pawnio_motherboard_sensors(error.to_string())]
}

/// Read the latest CPU / sensor temperatures.
///
/// Windows: prefer CPU package temperature from a recognized PawnIO source,
/// then fall back to ACPI thermal zones via the WMI sampler thread. When only
/// ACPI is available, the headline CPU value picks a CPU-named zone when one
/// exists, otherwise the hottest zone.
#[cfg(feature = "full")]
pub fn sample_temperatures() -> TemperatureSample {
  use crate::providers::windows::thermal_zone;

  thermal_zone::init_thermal_zone_sampler();
  let sensor_temperatures = thermal_zone::read_thermal_zones_cached();
  let service = crate::sensor_service::windows::temperature()
    .unwrap_or_else(temperature_service_failure);
  gate_and_merge_temperatures(
    &mut lock_unpoisoned(&TEMPERATURE_GUIDANCE),
    Instant::now(),
    service,
    sensor_temperatures,
  )
}

/// Gate the service sample before ACPI fills it, because an ACPI reading does
/// not show that the PawnIO path has ever answered.
#[cfg(any(feature = "full", test))]
fn gate_and_merge_temperatures(
  gate: &mut GuidanceGate,
  now: Instant,
  mut service: TemperatureSample,
  acpi: Vec<SensorTemperature>,
) -> TemperatureSample {
  gate.apply(now, &service.availability, &mut service.guidance_candidates);
  merge_service_and_acpi(service, acpi)
}

#[cfg(any(feature = "full", test))]
fn merge_service_and_acpi(
  mut sample: TemperatureSample,
  acpi: Vec<SensorTemperature>,
) -> TemperatureSample {
  if sample.cpu_temperature.is_none() {
    sample.cpu_temperature =
      crate::providers::acpi_thermal_zone::select_cpu_temperature(&acpi);
    if sample.cpu_temperature.is_some() {
      sample.availability = SensorAvailability::Available;
      sample.guidance_candidates.clear();
    }
  }
  sample.sensor_temperatures.extend(acpi);
  sample
}

/// Read the Windows CPU package power path while leaving non-CPU fields
/// unavailable. The RAPL package domain is exposed as `cpu_watts`; the
/// product's derived `package_watts` total is intentionally not populated by
/// this CPU-only source.
pub fn sample_power_draw() -> PowerDraw {
  build_power_draw(
    crate::sensor_service::windows::power()
      .ok()
      .and_then(|value| value.watts),
  )
}

/// Whether CPU package power has a hardware path, independently of whether
/// the current sample produced watts (the first delta sample intentionally
/// does not).
pub fn cpu_power_support() -> SensorSupport {
  crate::sensor_service::windows::power()
    .map(|value| value.support)
    .unwrap_or(SensorSupport::Unknown)
}

/// Classify the service's latest PawnIO attempts before the ACPI merge and
/// guidance suppression, so a fallback reading or an acknowledged notice
/// never reads as an answer or as a pending attempt. Reads the client's
/// cached snapshot only; it sends no request.
pub fn optional_sensor_provider_outcomes() -> OptionalSensorProviderOutcomes {
  OptionalSensorProviderOutcomes {
    cpu_package_temperature: Some(provider_attempt_outcome(
      crate::sensor_service::windows::temperature_result(),
      CpuTemperatureNotAnswered::ServiceUnavailable,
    )),
    motherboard_sensors: Some(provider_attempt_outcome(
      crate::sensor_service::windows::motherboard_result(),
      MotherboardNotAnswered::ServiceUnavailable,
    )),
  }
}

/// The client's view of one attempt. Whether it is pending, answered or not
/// answered follows the service result alone; the reason is only added.
fn provider_attempt_outcome<R>(
  result: Result<AttemptResult<R>, SampleError>,
  service_unavailable: R,
) -> ProviderAttemptOutcome<R> {
  match result {
    Err(SampleError::Connecting) => ProviderAttemptOutcome::Pending,
    Err(SampleError::Unavailable(_)) => {
      ProviderAttemptOutcome::NotAnswered(service_unavailable)
    }
    Ok(result) => result.into(),
  }
}

/// The service-side result of one CPU package temperature attempt. It
/// answers exactly when the attempt produced a reading.
pub(crate) fn temperature_attempt_result(
  attempt: &Result<CpuPackageTemperature, CpuPackageTemperatureError>,
) -> AttemptResult<CpuTemperatureNotAnswered> {
  match attempt {
    Ok(_) => AttemptResult::Answered,
    Err(error) => AttemptResult::NotAnswered(error.not_answered()),
  }
}

/// The service-side result of one Super I/O attempt. It answers exactly when
/// the attempt produced a sample.
pub(crate) fn motherboard_attempt_result(
  sample: &Result<crate::models::MotherboardSensorSample, MotherboardSensorError>,
) -> AttemptResult<MotherboardNotAnswered> {
  match sample {
    Ok(_) => AttemptResult::Answered,
    Err(error) => error.attempt_result(),
  }
}

fn build_power_draw(cpu_watts: Option<f32>) -> PowerDraw {
  PowerDraw {
    cpu_watts,
    ..PowerDraw::default()
  }
}

pub(crate) fn build_temperature_sample(
  pawnio_cpu_temperature: Result<CpuPackageTemperature, CpuPackageTemperatureError>,
  mut sensor_temperatures: Vec<SensorTemperature>,
) -> TemperatureSample {
  match pawnio_cpu_temperature {
    Ok(sample) => {
      sensor_temperatures.insert(
        0,
        SensorTemperature {
          name: cpu_package_sensor_name(&sample).to_string(),
          temperature: sample.temperature_celsius,
        },
      );
      TemperatureSample {
        cpu_temperature: Some(sample.temperature_celsius),
        sensor_temperatures,
        cpu_package_thermal_status: sample.thermal_status,
        availability: SensorAvailability::Available,
        guidance_candidates: Vec::new(),
      }
    }
    Err(pawnio_error) => {
      let cpu_package_thermal_status = match &pawnio_error {
        CpuPackageTemperatureError::Unavailable { thermal_status, .. } => *thermal_status,
        _ => None,
      };
      let pawnio_reason = pawnio_error.to_string();
      let component_failed = matches!(
        &pawnio_error,
        CpuPackageTemperatureError::Unavailable { .. }
      );
      let unsupported =
        matches!(&pawnio_error, CpuPackageTemperatureError::Unsupported(_));
      let cpu_temperature =
        crate::providers::acpi_thermal_zone::select_cpu_temperature(&sensor_temperatures);
      let availability = if cpu_temperature.is_none() {
        let reason = match &pawnio_error {
          CpuPackageTemperatureError::Unsupported(_) => format!(
            "PawnIO CPU package path unsupported ({pawnio_reason}); ACPI thermal zones unavailable"
          ),
          CpuPackageTemperatureError::Unavailable { .. } => {
            format!(
              "PawnIO unavailable ({pawnio_reason}); ACPI thermal zones unavailable"
            )
          }
          CpuPackageTemperatureError::Internal(_) => format!(
            "CPU temperature sampler internal error ({pawnio_reason}); ACPI thermal zones unavailable"
          ),
          // Unavailable, not Unsupported, so the service retries the gate;
          // no component failed, so no setup guidance is offered.
          CpuPackageTemperatureError::Undetermined(_) => format!(
            "PawnIO CPU package path not admitted yet ({pawnio_reason}); ACPI thermal zones unavailable"
          ),
        };
        if unsupported {
          SensorAvailability::unsupported(reason)
        } else {
          SensorAvailability::unavailable(reason)
        }
      } else {
        SensorAvailability::Available
      };
      let guidance_candidates = if component_failed && cpu_temperature.is_none() {
        vec![
          ExternalComponentGuidanceCandidate::pawnio_cpu_package_temperature(
            pawnio_reason,
          ),
        ]
      } else {
        Vec::new()
      };
      TemperatureSample {
        cpu_temperature,
        sensor_temperatures,
        cpu_package_thermal_status,
        availability,
        guidance_candidates,
      }
    }
  }
}

fn cpu_package_sensor_name(sample: &CpuPackageTemperature) -> &'static str {
  match sample.source {
    CpuTemperatureSource::IntelDtsPackageMsr => "CPU Package (PawnIO Intel DTS)",
    CpuTemperatureSource::AmdZenSmnTctl => "CPU Package (PawnIO AMD SMN)",
    // A control temperature on AMD's own Tctl scale: the label must say Tctl
    // and never Package, die or case (cpu-amd-family-15h-16h-tctl.md rev 2).
    CpuTemperatureSource::AmdFamily15h16hTctl => "CPU Tctl (PawnIO AMD Family 15h/16h)",
    // The same rule for the D18F3xA4 control temperature of Family 10h, 11h,
    // 12h and 14h (cpu-amd-family-10h-14h-tctl.md rev 1, Meaning and label).
    CpuTemperatureSource::AmdFamily10h14hTctl => "CPU Tctl (PawnIO AMD Family 10h-14h)",
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::models::CpuPackageThermalStatus;

  use crate::models::{ConfigurationSequence, MotherboardSensorSample};
  use crate::providers::windows::pawn_io::client::{ACCESS_ISABUS_MUTEX, MutexError};
  use crate::providers::windows::pawn_io::cpu::temperature::{
    CpuTemperatureFailureCause, CpuTemperatureFallbackReason,
  };

  /// The attempt classification before reasons existed, from the visible
  /// availability: answered exactly when it is available.
  fn answered_by_availability(availability: &SensorAvailability) -> bool {
    matches!(availability, SensorAvailability::Available)
  }

  #[test]
  fn provider_outcome_is_pending_while_the_service_connects() {
    assert_eq!(
      provider_attempt_outcome::<MotherboardNotAnswered>(
        Err(SampleError::Connecting),
        MotherboardNotAnswered::ServiceUnavailable,
      ),
      ProviderAttemptOutcome::Pending
    );
  }

  #[test]
  fn missing_service_is_not_answered_even_when_acpi_fills_the_headline() {
    let missing = || SampleError::Unavailable("Sensor service not installed".into());
    let merged = merge_service_and_acpi(
      temperature_service_failure(missing()),
      vec![SensorTemperature {
        name: "CPU".to_string(),
        temperature: 50.0,
      }],
    );

    // The visible sample recovers through ACPI and drops its guidance ...
    assert_eq!(merged.availability, SensorAvailability::Available);
    assert!(merged.guidance_candidates.is_empty());
    // ... but the provider outcome is taken from the service result.
    assert_eq!(
      provider_attempt_outcome(
        Err(missing()),
        CpuTemperatureNotAnswered::ServiceUnavailable
      ),
      ProviderAttemptOutcome::NotAnswered(CpuTemperatureNotAnswered::ServiceUnavailable)
    );
  }

  #[test]
  fn a_pending_service_result_is_a_pending_outcome() {
    assert_eq!(
      provider_attempt_outcome(
        Ok(AttemptResult::<MotherboardNotAnswered>::Pending),
        MotherboardNotAnswered::ServiceUnavailable,
      ),
      ProviderAttemptOutcome::Pending
    );
  }

  #[test]
  fn a_service_result_reaches_the_outcome_unchanged() {
    let refused = AttemptResult::NotAnswered(MotherboardNotAnswered::Refused);
    assert_eq!(
      provider_attempt_outcome(Ok(refused), MotherboardNotAnswered::ServiceUnavailable),
      ProviderAttemptOutcome::NotAnswered(MotherboardNotAnswered::Refused)
    );
    assert_eq!(
      provider_attempt_outcome(
        Ok(AttemptResult::<MotherboardNotAnswered>::Answered),
        MotherboardNotAnswered::ServiceUnavailable,
      ),
      ProviderAttemptOutcome::Answered
    );
  }

  /// Adding reasons must not move any attempt between Pending, Answered and
  /// NotAnswered: the service's result answers exactly when the visible
  /// sample of the same attempt is available.
  #[test]
  fn motherboard_result_answers_exactly_when_the_sample_is_available() {
    let mutex = || {
      MotherboardSensorError::from(MutexError::Timeout {
        name: ACCESS_ISABUS_MUTEX,
      })
    };
    let attempts: Vec<Result<MotherboardSensorSample, MotherboardSensorError>> = vec![
      Ok(MotherboardSensorSample::default()),
      Err(MotherboardSensorError::NoChip),
      Err(MotherboardSensorError::UnrecognizedChip(
        ConfigurationSequence::Ite,
      )),
      Err(MotherboardSensorError::PawnIoUnavailable(
        "PawnIO.dll not found".to_string(),
      )),
      Err(MotherboardSensorError::AccessFailed(
        "chip ID read failed".to_string(),
      )),
      Err(MotherboardSensorError::synthetic_nuvoton_failure(
        true, "locked",
      )),
      Err(MotherboardSensorError::synthetic_ite_failure(false, "port")),
      Err(mutex()),
      Err(MotherboardSensorError::RediscoveryPending),
    ];

    for attempt in attempts {
      let result = motherboard_attempt_result(&attempt);
      // Only a path discarded without a failure is pending; every other
      // error is a finished, not-answered attempt.
      let discarded = matches!(attempt, Err(MotherboardSensorError::RediscoveryPending));
      assert_eq!(
        matches!(result, AttemptResult::Pending),
        discarded,
        "{result:?}"
      );
      assert_eq!(
        matches!(result, AttemptResult::NotAnswered(_)),
        attempt.is_err() && !discarded,
        "{result:?}"
      );
      let collection = motherboard_collection_from_readout(MotherboardSensorReadout {
        sample: attempt,
        fan_support: SensorSupport::Unknown,
      });
      assert_eq!(
        result == AttemptResult::Answered,
        answered_by_availability(&collection.availability),
        "{result:?} for {:?}",
        collection.availability
      );
    }
  }

  #[test]
  fn temperature_result_answers_exactly_when_the_sample_is_available() {
    let unavailable = |cause| CpuPackageTemperatureError::Unavailable {
      reason: "read failed".to_string(),
      enablement: crate::models::SensorEnablement::Verified,
      thermal_status: None,
      cause,
    };
    let attempts = vec![
      Ok(CpuPackageTemperature {
        temperature_celsius: 50.0,
        source: CpuTemperatureSource::IntelDtsPackageMsr,
        thermal_status: None,
      }),
      Err(CpuPackageTemperatureError::Unsupported(
        CpuTemperatureFallbackReason::IntelDtsUnavailable,
      )),
      Err(CpuPackageTemperatureError::Undetermined(
        CpuTemperatureFallbackReason::IntelDtsUnavailable,
      )),
      Err(unavailable(CpuTemperatureFailureCause::PawnIoUnavailable)),
      Err(unavailable(CpuTemperatureFailureCause::AccessFailed)),
      Err(CpuPackageTemperatureError::Internal("state".to_string())),
    ];

    for attempt in attempts {
      let result = temperature_attempt_result(&attempt);
      let sample = build_temperature_sample(attempt, Vec::new());
      assert_eq!(
        result == AttemptResult::Answered,
        answered_by_availability(&sample.availability),
        "{result:?} for {:?}",
        sample.availability
      );
    }
  }

  #[test]
  fn cpu_temperature_errors_map_to_the_reason_of_the_fact_they_record() {
    let unavailable = |cause| CpuPackageTemperatureError::Unavailable {
      reason: "failed".to_string(),
      enablement: crate::models::SensorEnablement::Verified,
      thermal_status: None,
      cause,
    };

    assert_eq!(
      CpuPackageTemperatureError::Unsupported(
        CpuTemperatureFallbackReason::IntelDtsUnavailable
      )
      .not_answered(),
      CpuTemperatureNotAnswered::UnsupportedCpu
    );
    assert_eq!(
      unavailable(CpuTemperatureFailureCause::PawnIoUnavailable).not_answered(),
      CpuTemperatureNotAnswered::PawnIoUnavailable
    );
    assert_eq!(
      unavailable(CpuTemperatureFailureCause::AccessFailed).not_answered(),
      CpuTemperatureNotAnswered::AccessFailed
    );
    assert_eq!(
      CpuPackageTemperatureError::Undetermined(
        CpuTemperatureFallbackReason::IntelDtsUnavailable
      )
      .not_answered(),
      CpuTemperatureNotAnswered::AccessFailed
    );
    assert_eq!(
      CpuPackageTemperatureError::Internal("state".to_string()).not_answered(),
      CpuTemperatureNotAnswered::AccessFailed
    );
  }

  #[test]
  fn service_guidance_waits_for_a_failed_attempt_and_respects_acpi_fallback() {
    assert!(
      temperature_service_failure(SampleError::Connecting)
        .guidance_candidates
        .is_empty()
    );
    assert!(
      motherboard_service_failure(SampleError::Connecting)
        .guidance_candidates
        .is_empty()
    );

    let failed = || SampleError::Unavailable("Sensor service not installed".into());
    let temperature =
      merge_service_and_acpi(temperature_service_failure(failed()), vec![]);
    assert_eq!(temperature.guidance_candidates.len(), 1);
    assert_eq!(
      motherboard_service_failure(failed())
        .guidance_candidates
        .len(),
      1
    );

    let fallback = merge_service_and_acpi(
      temperature_service_failure(failed()),
      vec![SensorTemperature {
        name: "CPU".into(),
        temperature: 45.0,
      }],
    );
    assert_eq!(fallback.cpu_temperature, Some(45.0));
    assert!(fallback.guidance_candidates.is_empty());
  }

  /// Feed one service result through the gate and report whether it still
  /// offers guidance.
  fn offers_guidance(
    gate: &mut GuidanceGate,
    now: Instant,
    result: Result<MotherboardSensorCollection, SampleError>,
  ) -> bool {
    let mut sample = result.unwrap_or_else(motherboard_service_failure);
    gate.apply(now, &sample.availability, &mut sample.guidance_candidates);
    !sample.guidance_candidates.is_empty()
  }

  fn answered() -> Result<MotherboardSensorCollection, SampleError> {
    Ok(motherboard_collection_from_readout(
      MotherboardSensorReadout {
        sample: Ok(MotherboardSensorSample::default()),
        fan_support: SensorSupport::Supported,
      },
    ))
  }

  fn lost_isa_mutex() -> Result<MotherboardSensorCollection, SampleError> {
    Ok(motherboard_collection_from_readout(
      MotherboardSensorReadout {
        sample: Err(MotherboardSensorError::from(MutexError::Timeout {
          name: ACCESS_ISABUS_MUTEX,
        })),
        fan_support: SensorSupport::Supported,
      },
    ))
  }

  fn dropped_connection() -> Result<MotherboardSensorCollection, SampleError> {
    Err(SampleError::Unavailable("The pipe is being closed".into()))
  }

  #[test]
  fn a_brief_interruption_after_an_answer_offers_no_guidance() {
    let start = Instant::now();
    let second = Duration::from_secs(1);

    for failure in [lost_isa_mutex, dropped_connection] {
      let mut gate = GuidanceGate::new();
      assert!(!offers_guidance(&mut gate, start, answered()));
      assert!(!offers_guidance(&mut gate, start + second, failure()));
      assert!(!offers_guidance(&mut gate, start + second * 2, answered()));
      // The recovery restarts the grace period, so a later interruption is
      // not added to the earlier one.
      let later = start + INTERRUPTION_GRACE * 2;
      assert!(!offers_guidance(&mut gate, later, failure()));
    }
  }

  #[test]
  fn a_failure_that_outlasts_the_grace_period_offers_guidance() {
    let start = Instant::now();
    let mut gate = GuidanceGate::new();
    offers_guidance(&mut gate, start, answered());

    assert!(!offers_guidance(&mut gate, start, dropped_connection()));
    let last_held = start + INTERRUPTION_GRACE - Duration::from_millis(1);
    // A pending sample in between is no answer and keeps the period running.
    assert!(!offers_guidance(
      &mut gate,
      last_held,
      Err(SampleError::Connecting)
    ));
    assert!(!offers_guidance(&mut gate, last_held, lost_isa_mutex()));
    assert!(offers_guidance(
      &mut gate,
      start + INTERRUPTION_GRACE,
      dropped_connection()
    ));
  }

  #[test]
  fn a_path_that_never_answered_offers_guidance_at_once() {
    let start = Instant::now();
    let mut gate = GuidanceGate::new();

    assert!(!offers_guidance(
      &mut gate,
      start,
      Err(SampleError::Connecting)
    ));
    assert!(offers_guidance(&mut gate, start, dropped_connection()));
  }

  #[test]
  fn an_acpi_reading_is_not_an_answer_of_the_pawnio_path() {
    let now = Instant::now();
    let failed =
      || temperature_service_failure(SampleError::Unavailable("not installed".into()));
    let zone = vec![SensorTemperature {
      name: "CPU".into(),
      temperature: 45.0,
    }];
    let mut gate = GuidanceGate::new();

    let filled = gate_and_merge_temperatures(&mut gate, now, failed(), zone);
    assert_eq!(filled.availability, SensorAvailability::Available);
    assert!(filled.guidance_candidates.is_empty());

    let unfilled = gate_and_merge_temperatures(&mut gate, now, failed(), Vec::new());
    assert_eq!(unfilled.guidance_candidates.len(), 1);
  }

  #[test]
  fn power_draw_maps_only_cpu_watts() {
    assert_eq!(
      build_power_draw(Some(42.5)),
      PowerDraw {
        cpu_watts: Some(42.5),
        gpu_watts: None,
        ane_watts: None,
        package_watts: None,
      }
    );
  }

  #[test]
  fn power_draw_preserves_an_unavailable_cpu_value() {
    assert_eq!(build_power_draw(None), PowerDraw::default());
  }

  #[test]
  fn unsupported_super_io_path_is_unsupported_without_guidance() {
    let collection = motherboard_collection_from_readout(MotherboardSensorReadout {
      sample: Err(MotherboardSensorError::NoChip),
      fan_support: SensorSupport::Unknown,
    });

    assert_eq!(
      collection.availability,
      SensorAvailability::unsupported(
        "No supported Super I/O hardware-monitor path found".to_string()
      )
    );
    assert_eq!(collection.fan_support, SensorSupport::Unsupported);
    assert!(collection.guidance_candidates.is_empty());
  }

  #[test]
  fn motherboard_guidance_remains_for_pawnio_access_failure() {
    let candidates =
      motherboard_guidance_candidates(&MotherboardSensorError::PawnIoUnavailable(
        "pawnio_open failed: 0x80070005".to_string(),
      ));

    assert_eq!(candidates.len(), 1);
    assert_eq!(
      candidates[0].key,
      crate::models::external_component_guidance::PAWNIO_MOTHERBOARD_SENSORS_KEY
    );
    assert_eq!(
      candidates[0].reason_kind,
      crate::models::ExternalComponentReasonKind::Permission
    );
  }

  #[test]
  fn motherboard_guidance_suppresses_experimental_ite_hardware_state_failure() {
    let candidates =
      motherboard_guidance_candidates(&MotherboardSensorError::synthetic_ite_failure(
        true,
        "no eligible physical TMPIN channels are enabled",
      ));

    assert!(candidates.is_empty());
  }

  #[test]
  fn motherboard_guidance_suppresses_experimental_nuvoton_hardware_state_failure() {
    let candidates = motherboard_guidance_candidates(
      &MotherboardSensorError::synthetic_nuvoton_failure(
        true,
        "Nuvoton hardware-monitor I/O space is locked (CR28=0x10, bit 4 set)",
      ),
    );

    assert!(candidates.is_empty());
  }

  #[test]
  fn motherboard_guidance_remains_for_experimental_nuvoton_runtime_failure() {
    let candidates = motherboard_guidance_candidates(
      &MotherboardSensorError::synthetic_nuvoton_failure(
        false,
        "pawnio_execute ioctl_pio_inb failed",
      ),
    );

    assert_eq!(candidates.len(), 1);
    assert_eq!(
      candidates[0].key,
      crate::models::external_component_guidance::PAWNIO_MOTHERBOARD_SENSORS_KEY
    );
    assert_eq!(
      candidates[0].diagnostic_detail.as_deref(),
      Some(
        "Experimental NCT6798D motherboard sensor path failed: \
         pawnio_execute ioctl_pio_inb failed"
      )
    );
  }

  #[test]
  fn motherboard_guidance_remains_for_experimental_ite_runtime_failure() {
    let candidates =
      motherboard_guidance_candidates(&MotherboardSensorError::synthetic_ite_failure(
        false,
        "EC port authorization probe failed: pawnio_execute ioctl_pio_inb failed",
      ));

    assert_eq!(candidates.len(), 1);
    assert_eq!(
      candidates[0].key,
      crate::models::external_component_guidance::PAWNIO_MOTHERBOARD_SENSORS_KEY
    );
  }

  #[test]
  fn empty_fan_sample_preserves_explicit_provider_support() {
    let collection = motherboard_collection_from_readout(MotherboardSensorReadout {
      sample: Ok(Default::default()),
      fan_support: SensorSupport::Supported,
    });

    assert!(collection.sample.fan_speeds.is_empty());
    assert_eq!(collection.fan_support, SensorSupport::Supported);
  }

  #[test]
  fn failed_sample_preserves_detected_provider_support() {
    let collection = motherboard_collection_from_readout(MotherboardSensorReadout {
      sample: Err(MotherboardSensorError::AccessFailed(
        "temporary fan read failure".to_string(),
      )),
      fan_support: SensorSupport::Supported,
    });

    assert!(collection.sample.fan_speeds.is_empty());
    assert_eq!(collection.fan_support, SensorSupport::Supported);
  }

  #[test]
  fn temperature_sample_prefers_pawnio_cpu_package() {
    let sample = build_temperature_sample(
      Ok(
        crate::providers::windows::pawn_io::cpu::temperature::CpuPackageTemperature {
          temperature_celsius: 61.25,
          source: crate::providers::windows::pawn_io::cpu::temperature::CpuTemperatureSource::IntelDtsPackageMsr,
          thermal_status: Some(crate::models::CpuPackageThermalStatus {
            thermal_status: true,
            prochot_or_forcepr_asserted: false,
            power_limitation_status: true,
          }),
        },
      ),
      vec![SensorTemperature {
        name: "TZ00".into(),
        temperature: 45.0,
      }],
    );

    assert_eq!(sample.cpu_temperature, Some(61.25));
    assert_eq!(
      sample.cpu_package_thermal_status,
      Some(crate::models::CpuPackageThermalStatus {
        thermal_status: true,
        prochot_or_forcepr_asserted: false,
        power_limitation_status: true,
      })
    );
    assert_eq!(
      sample.sensor_temperatures[0].name,
      "CPU Package (PawnIO Intel DTS)"
    );
    assert_eq!(sample.sensor_temperatures[0].temperature, 61.25);
    assert_eq!(sample.availability, SensorAvailability::Available);
  }

  #[test]
  fn temperature_sample_keeps_the_standard_amd_source_label() {
    let sample = build_temperature_sample(
      Ok(CpuPackageTemperature {
        temperature_celsius: 63.5,
        source: CpuTemperatureSource::AmdZenSmnTctl,
        thermal_status: None,
      }),
      Vec::new(),
    );

    assert_eq!(sample.cpu_temperature, Some(63.5));
    assert_eq!(sample.availability, SensorAvailability::Available);
    assert_eq!(
      sample.sensor_temperatures[0].name,
      "CPU Package (PawnIO AMD SMN)"
    );
    assert!(sample.guidance_candidates.is_empty());
  }

  #[test]
  fn family_15h_16h_reading_is_labelled_as_a_control_temperature() {
    let sample = build_temperature_sample(
      Ok(CpuPackageTemperature {
        temperature_celsius: 18.5,
        source: CpuTemperatureSource::AmdFamily15h16hTctl,
        thermal_status: None,
      }),
      Vec::new(),
    );

    let name = &sample.sensor_temperatures[0].name;
    assert_eq!(name, "CPU Tctl (PawnIO AMD Family 15h/16h)");
    assert!(!name.contains("Package") && !name.contains("Die"));
    assert_eq!(sample.cpu_temperature, Some(18.5));
    assert_eq!(sample.availability, SensorAvailability::Available);
  }

  // cpu-amd-family-10h-14h-tctl.md rev 1, Meaning and label: named as Tctl,
  // never as a die, case or package temperature; a low idle value is not an
  // error.
  #[test]
  fn family_10h_14h_reading_is_labelled_as_a_control_temperature() {
    let sample = build_temperature_sample(
      Ok(CpuPackageTemperature {
        temperature_celsius: 12.0,
        source: CpuTemperatureSource::AmdFamily10h14hTctl,
        thermal_status: None,
      }),
      Vec::new(),
    );

    let name = &sample.sensor_temperatures[0].name;
    assert_eq!(name, "CPU Tctl (PawnIO AMD Family 10h-14h)");
    for forbidden in ["Package", "Die", "Case"] {
      assert!(!name.contains(forbidden), "{name}");
    }
    assert_eq!(sample.cpu_temperature, Some(12.0));
    assert_eq!(sample.availability, SensorAvailability::Available);
    assert!(sample.guidance_candidates.is_empty());
  }

  #[test]
  fn temperature_sample_falls_back_to_acpi_cpu_zone() {
    let sample = build_temperature_sample(
      Err(CpuPackageTemperatureError::Unavailable {
        reason: "PawnIOLib.dll not found".to_string(),
        enablement: crate::models::SensorEnablement::Verified,
        thermal_status: None,
        cause: CpuTemperatureFailureCause::AccessFailed,
      }),
      vec![
        SensorTemperature {
          name: "TZ00".into(),
          temperature: 70.0,
        },
        SensorTemperature {
          name: "CPUZ".into(),
          temperature: 51.0,
        },
      ],
    );

    assert_eq!(sample.cpu_temperature, Some(51.0));
    assert_eq!(sample.availability, SensorAvailability::Available);
  }

  #[test]
  fn temperature_sample_returns_unavailable_reason_when_all_sources_fail() {
    let sample = build_temperature_sample(
      Err(CpuPackageTemperatureError::Unavailable {
        reason: "pawnio_open failed".to_string(),
        enablement: crate::models::SensorEnablement::Verified,
        thermal_status: None,
        cause: CpuTemperatureFailureCause::AccessFailed,
      }),
      Vec::new(),
    );

    assert_eq!(sample.cpu_temperature, None);
    assert_eq!(
      sample.availability,
      SensorAvailability::unavailable(
        "PawnIO unavailable (pawnio_open failed); ACPI thermal zones unavailable"
      )
    );
  }

  #[test]
  fn temperature_sample_preserves_package_status_when_temperature_decode_fails() {
    let thermal_status = CpuPackageThermalStatus {
      thermal_status: true,
      prochot_or_forcepr_asserted: true,
      power_limitation_status: true,
    };
    let sample = build_temperature_sample(
      Err(CpuPackageTemperatureError::Unavailable {
        reason: "CPU temperature decode failed".to_string(),
        enablement: crate::models::SensorEnablement::Verified,
        thermal_status: Some(thermal_status),
        cause: CpuTemperatureFailureCause::AccessFailed,
      }),
      Vec::new(),
    );

    assert_eq!(sample.cpu_temperature, None);
    assert_eq!(sample.cpu_package_thermal_status, Some(thermal_status));
  }

  #[test]
  fn temperature_sample_returns_guidance_when_pawnio_and_acpi_fail() {
    let sample = build_temperature_sample(
      Err(CpuPackageTemperatureError::Unavailable {
        reason: "PawnIOLib.dll not found".to_string(),
        enablement: crate::models::SensorEnablement::Verified,
        thermal_status: None,
        cause: CpuTemperatureFailureCause::AccessFailed,
      }),
      Vec::new(),
    );

    assert_eq!(sample.cpu_temperature, None);
    assert_eq!(sample.guidance_candidates.len(), 1);
    assert_eq!(
      sample.guidance_candidates[0].key,
      "pawnio:cpu-package-temperature:v1"
    );
    assert_eq!(
      sample.guidance_candidates[0].missing_signals,
      vec!["cpu-temperature".to_string()]
    );
  }

  #[test]
  fn temperature_sample_identifies_an_experimental_failure_when_all_sources_fail() {
    let sample = build_temperature_sample(
      Err(CpuPackageTemperatureError::Unavailable {
        reason: "CPU temperature decode failed".to_string(),
        enablement: crate::models::SensorEnablement::Experimental,
        thermal_status: None,
        cause: CpuTemperatureFailureCause::AccessFailed,
      }),
      Vec::new(),
    );

    assert_eq!(
      sample.availability,
      SensorAvailability::unavailable(
        "PawnIO unavailable (experimental CPU package temperature attempt failed: CPU temperature decode failed); ACPI thermal zones unavailable"
      )
    );
    assert_eq!(
      sample.guidance_candidates[0].diagnostic_detail.as_deref(),
      Some(
        "experimental CPU package temperature attempt failed: CPU temperature decode failed"
      )
    );
  }

  #[test]
  fn temperature_sample_suppresses_guidance_for_unsupported_cpu_path() {
    let sample = build_temperature_sample(
      Err(CpuPackageTemperatureError::Unsupported(
        crate::providers::windows::pawn_io::cpu::temperature::CpuTemperatureFallbackReason::AmdFamilyUnsupported(0x0f),
      )),
      Vec::new(),
    );

    assert_eq!(sample.cpu_temperature, None);
    assert!(matches!(
      sample.availability,
      SensorAvailability::Unsupported { .. }
    ));
    assert!(sample.guidance_candidates.is_empty());
  }

  #[test]
  fn temperature_sample_suppresses_guidance_for_internal_failure() {
    let sample = build_temperature_sample(
      Err(CpuPackageTemperatureError::Internal(
        "CPU temperature sampler lock poisoned".to_string(),
      )),
      Vec::new(),
    );

    assert_eq!(sample.cpu_temperature, None);
    assert_eq!(
      sample.availability,
      SensorAvailability::unavailable(
        "CPU temperature sampler internal error (CPU temperature sampler lock poisoned); ACPI thermal zones unavailable"
      )
    );
    assert!(sample.guidance_candidates.is_empty());
  }

  #[test]
  fn temperature_sample_does_not_return_guidance_when_acpi_fallback_succeeds() {
    let sample = build_temperature_sample(
      Err(CpuPackageTemperatureError::Unavailable {
        reason: "PawnIOLib.dll not found".to_string(),
        enablement: crate::models::SensorEnablement::Verified,
        thermal_status: None,
        cause: CpuTemperatureFailureCause::AccessFailed,
      }),
      vec![SensorTemperature {
        name: "CPUZ".into(),
        temperature: 51.0,
      }],
    );

    assert_eq!(sample.cpu_temperature, Some(51.0));
    assert!(sample.guidance_candidates.is_empty());
  }
}
