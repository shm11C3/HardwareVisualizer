use hardviz_core::models::{MotherboardNotAnswered, ProviderAttemptOutcome};
use hardviz_core::platform::factory::PlatformFactory;
use hardviz_core::utils::sync::lock_unpoisoned;

#[tauri::command]
#[specta::specta]
pub async fn get_sensor_service_status() -> Result<bool, String> {
  let platform = PlatformFactory::shared().map_err(|e| e.to_string())?;
  Ok(platform.sensor_service_status().await)
}

/// Whether the latest monitor sample recorded that a Super I/O chip answered
/// but matched no profile. Reads the cached sample only; it probes nothing.
#[tauri::command]
#[specta::specta]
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
