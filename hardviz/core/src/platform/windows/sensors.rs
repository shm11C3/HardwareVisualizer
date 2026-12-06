use std::sync::atomic::{AtomicBool, Ordering};

use crate::infrastructure::providers::windows::pawn_io::cpu::temperature::{
  CpuPackageTemperature, CpuPackageTemperatureError, CpuTemperatureSource,
};
use crate::infrastructure::providers::windows::pawn_io::super_io::motherboard::{
  MotherboardSensorError, MotherboardSensorReadout,
};
use crate::log_warn;
use crate::models::{
  ExternalComponentGuidanceCandidate, MotherboardSensorCollection,
  OptionalSensorProviderOutcomes, PowerDraw, ProviderAttemptOutcome, SensorAvailability,
  SensorSupport, SensorTemperature, TemperatureSample,
};
use crate::sensor_service::windows::SampleError;

static MOTHERBOARD_SENSOR_FALLBACK_LOGGED: AtomicBool = AtomicBool::new(false);

pub fn sample_motherboard_sensors() -> MotherboardSensorCollection {
  crate::sensor_service::windows::motherboard()
    .unwrap_or_else(motherboard_service_failure)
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
  use crate::infrastructure::providers::windows::thermal_zone;

  thermal_zone::init_thermal_zone_sampler();
  let sensor_temperatures = thermal_zone::read_thermal_zones_cached();
  let service = crate::sensor_service::windows::temperature()
    .unwrap_or_else(temperature_service_failure);
  merge_service_and_acpi(service, sensor_temperatures)
}

#[cfg(any(feature = "full", test))]
fn merge_service_and_acpi(
  mut sample: TemperatureSample,
  acpi: Vec<SensorTemperature>,
) -> TemperatureSample {
  if sample.cpu_temperature.is_none() {
    sample.cpu_temperature =
      crate::infrastructure::providers::acpi_thermal_zone::select_cpu_temperature(&acpi);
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

/// Classify the service's latest PawnIO results before the ACPI merge and
/// guidance suppression, so a fallback reading or an acknowledged notice
/// never reads as an answer or as a pending attempt. Reads the client's
/// cached snapshot only; it sends no request.
pub fn optional_sensor_provider_outcomes() -> OptionalSensorProviderOutcomes {
  OptionalSensorProviderOutcomes {
    cpu_package_temperature: Some(provider_attempt_outcome(
      crate::sensor_service::windows::temperature().map(|sample| sample.availability),
    )),
    motherboard_sensors: Some(provider_attempt_outcome(
      crate::sensor_service::windows::motherboard().map(|sample| sample.availability),
    )),
  }
}

fn provider_attempt_outcome(
  result: Result<SensorAvailability, SampleError>,
) -> ProviderAttemptOutcome {
  match result {
    Err(SampleError::Connecting) => ProviderAttemptOutcome::Pending,
    Err(SampleError::Unavailable(_)) => ProviderAttemptOutcome::NotAnswered,
    Ok(SensorAvailability::Available) => ProviderAttemptOutcome::Answered,
    Ok(
      SensorAvailability::Unsupported { .. } | SensorAvailability::Unavailable { .. },
    ) => ProviderAttemptOutcome::NotAnswered,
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
        crate::infrastructure::providers::acpi_thermal_zone::select_cpu_temperature(
          &sensor_temperatures,
        );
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

  #[test]
  fn provider_outcome_is_pending_while_the_service_connects() {
    assert_eq!(
      provider_attempt_outcome(Err(SampleError::Connecting)),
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
      provider_attempt_outcome(Err(missing())),
      ProviderAttemptOutcome::NotAnswered
    );
  }

  #[test]
  fn readings_with_unsupported_fans_count_as_answered() {
    let ite_like = MotherboardSensorCollection {
      availability: SensorAvailability::Available,
      fan_support: SensorSupport::Unsupported,
      ..MotherboardSensorCollection::default()
    };

    assert_eq!(
      provider_attempt_outcome(Ok(ite_like.availability)),
      ProviderAttemptOutcome::Answered
    );
  }

  #[test]
  fn an_answered_service_without_readings_is_not_answered() {
    for availability in [
      SensorAvailability::unsupported("unsupported chip"),
      SensorAvailability::unavailable("module missing"),
    ] {
      assert_eq!(
        provider_attempt_outcome(Ok(availability)),
        ProviderAttemptOutcome::NotAnswered
      );
    }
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
      sample: Err(MotherboardSensorError::Unsupported),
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
    let candidates = motherboard_guidance_candidates(
      &MotherboardSensorError::Unclassified("pawnio_open failed: 0x80070005".to_string()),
    );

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
      sample: Err(MotherboardSensorError::Unclassified(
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
        crate::infrastructure::providers::windows::pawn_io::cpu::temperature::CpuPackageTemperature {
          temperature_celsius: 61.25,
          source: crate::infrastructure::providers::windows::pawn_io::cpu::temperature::CpuTemperatureSource::IntelDtsPackageMsr,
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
        crate::infrastructure::providers::windows::pawn_io::cpu::temperature::CpuTemperatureFallbackReason::AmdFamilyUnsupported(0x0f),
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
