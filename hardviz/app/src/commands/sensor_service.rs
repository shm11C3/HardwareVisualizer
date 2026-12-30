use hardviz_core::models::{MotherboardNotAnswered, ProviderAttemptOutcome};
use hardviz_core::platform::factory::PlatformFactory;
use hardviz_core::utils::sync::lock_unpoisoned;

/// The other program that keeps the motherboard sensors locked.
#[derive(Debug, Clone, serde::Serialize, specta::Type)]
pub struct MotherboardSensorBlockerInfo {
  /// Absent when the program runs with more rights than this one.
  pub program: Option<String>,
}

#[tauri::command]
pub async fn get_sensor_service_status() -> Result<bool, String> {
  let platform = PlatformFactory::shared().map_err(|e| e.to_string())?;
  Ok(platform.sensor_service_status().await)
}

/// Whether the latest monitor sample recorded that a Super I/O chip answered
/// but matched no profile. Reads the cached sample only; it probes nothing.
#[tauri::command]
pub async fn is_motherboard_chip_unrecognized(
  workers: tauri::State<'_, crate::workers::WorkersState>,
) -> Result<bool, String> {
  let snapshot = lock_unpoisoned(&workers.window_adapter)
    .as_ref()
    .and_then(|adapter| adapter.latest_snapshot());
  Ok(snapshot.is_some_and(|sample| {
    is_unrecognized_chip(sample.optional_sensor_providers.motherboard_sensors)
  }))
}

/// The program that keeps the motherboard sensors locked, if that is why the
/// latest monitor sample has none. It may search every open handle of the PC,
/// so ask only while the readings are missing.
#[tauri::command]
pub async fn get_motherboard_sensor_blocker(
  workers: tauri::State<'_, crate::workers::WorkersState>,
) -> Result<Option<MotherboardSensorBlockerInfo>, String> {
  let snapshot = lock_unpoisoned(&workers.window_adapter)
    .as_ref()
    .and_then(|adapter| adapter.latest_snapshot());
  let access_failed = snapshot.is_some_and(|sample| {
    is_access_failed(sample.optional_sensor_providers.motherboard_sensors)
  });
  if !access_failed {
    return Ok(None);
  }
  let platform = PlatformFactory::shared().map_err(|e| e.to_string())?;
  tauri::async_runtime::spawn_blocking(move || platform.motherboard_sensor_blocker())
    .await
    .map(|blocker| {
      blocker.map(|blocker| MotherboardSensorBlockerInfo {
        program: blocker.program,
      })
    })
    .map_err(|e| e.to_string())
}

/// Only then can a program that holds the lock be the reason.
fn is_access_failed(
  outcome: Option<ProviderAttemptOutcome<MotherboardNotAnswered>>,
) -> bool {
  matches!(
    outcome,
    Some(ProviderAttemptOutcome::NotAnswered(
      MotherboardNotAnswered::AccessFailed
    ))
  )
}

fn is_unrecognized_chip(
  outcome: Option<ProviderAttemptOutcome<MotherboardNotAnswered>>,
) -> bool {
  matches!(
    outcome,
    Some(ProviderAttemptOutcome::NotAnswered(
      MotherboardNotAnswered::UnrecognizedChip(_)
    ))
  )
}

#[cfg(test)]
mod tests {
  use super::*;
  use hardviz_core::models::ConfigurationSequence;

  #[test]
  fn only_a_failed_access_can_have_a_blocker() {
    use MotherboardNotAnswered::{AccessFailed, NoChip, PawnIoUnavailable};
    use ProviderAttemptOutcome::{Answered, NotAnswered, Pending};

    assert!(is_access_failed(Some(NotAnswered(AccessFailed))));
    for outcome in [
      None,
      Some(Pending),
      Some(Answered),
      Some(NotAnswered(NoChip)),
      Some(NotAnswered(PawnIoUnavailable)),
    ] {
      assert!(!is_access_failed(outcome));
    }
  }

  #[test]
  fn only_a_chip_that_answered_without_a_profile_is_unrecognized() {
    use MotherboardNotAnswered::{
      AccessFailed, NoChip, PawnIoUnavailable, Refused, ServiceUnavailable,
      UnrecognizedChip,
    };

    for sequence in [
      ConfigurationSequence::NuvotonLineage,
      ConfigurationSequence::Ite,
    ] {
      assert!(is_unrecognized_chip(Some(
        ProviderAttemptOutcome::NotAnswered(UnrecognizedChip(sequence))
      )));
    }
    // A machine without a Super I/O chip, such as many laptops, is `NoChip`.
    for reason in [
      NoChip,
      ServiceUnavailable,
      PawnIoUnavailable,
      Refused,
      AccessFailed,
    ] {
      assert!(!is_unrecognized_chip(Some(
        ProviderAttemptOutcome::NotAnswered(reason)
      )));
    }
    for outcome in [
      None,
      Some(ProviderAttemptOutcome::Pending),
      Some(ProviderAttemptOutcome::Answered),
    ] {
      assert!(!is_unrecognized_chip(outcome));
    }
  }
}
