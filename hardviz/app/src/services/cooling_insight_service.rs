//! Thin service wrapping Cooling Insight's Core-owned query functions
//! (#2017). Mirrors `archive_history_service`: each function just calls
//! into `hardviz_persistence` and maps a `sqlx::Error` into the
//! `String` shape the command layer's `Result<T, String>` uses.

use hardviz_persistence::cooling_band_comparison::{self, CoolingBandComparison};
use hardviz_persistence::cooling_baseline_delta::{self, CoolingBaselineDelta};
use hardviz_persistence::cooling_covariate_comparison::{
  self, CoolingCovariateComparison,
};
use hardviz_persistence::cooling_fan_trend::{self, CoolingFanTrend};
use hardviz_persistence::cooling_load_temperature_explorer::{
  self, CoolingLoadTemperatureExplorer,
};
use hardviz_persistence::cooling_rollup::{CpuLoadBand, DailyCoolingSummary};
use hardviz_persistence::cooling_trend;

use crate::log_warn;

/// Logs one Cooling Insight read failure with its arguments, then returns the
/// string the frontend receives. The frontend shows these failures inline
/// without the Rust text, so this line is the diagnostic record in `app_log`
/// (#2311). `query` is the pre-formatted argument list for the failed read.
fn cooling_read_failure(
  function: &str,
  query: &str,
  error: impl std::fmt::Display,
  message: &str,
) -> String {
  log_warn!(
    format!("cooling insight read failed: {query}, error={error}"),
    function,
    None::<&str>
  );
  format!("{message}: {error}")
}

pub async fn fetch_cooling_trend(days: u32) -> Result<Vec<DailyCoolingSummary>, String> {
  cooling_trend::load_cooling_trend(days).await.map_err(|e| {
    cooling_read_failure(
      "cooling_insight_service::fetch_cooling_trend",
      &format!("cooling_trend days={days}"),
      e,
      "Failed to load cooling trend",
    )
  })
}

pub async fn fetch_cooling_fan_trend(days: u32) -> Result<CoolingFanTrend, String> {
  cooling_fan_trend::load_cooling_fan_trend(days)
    .await
    .map_err(|e| {
      cooling_read_failure(
        "cooling_insight_service::fetch_cooling_fan_trend",
        &format!("cooling_fan_trend days={days}"),
        e,
        "Failed to load cooling fan trend",
      )
    })
}

pub async fn fetch_cooling_band_comparison() -> Result<CoolingBandComparison, String> {
  cooling_band_comparison::load_cooling_band_comparison()
    .await
    .map_err(|e| {
      cooling_read_failure(
        "cooling_insight_service::fetch_cooling_band_comparison",
        "cooling_band_comparison",
        e,
        "Failed to load cooling band comparison",
      )
    })
}

pub async fn fetch_cooling_baseline_delta() -> Result<CoolingBaselineDelta, String> {
  cooling_baseline_delta::load_cooling_baseline_delta()
    .await
    .map_err(|e| {
      cooling_read_failure(
        "cooling_insight_service::fetch_cooling_baseline_delta",
        "cooling_baseline_delta",
        e,
        "Failed to load cooling baseline delta",
      )
    })
}

/// Every Baseline Period up to today (#2544), oldest first, each with the
/// cooling baseline it pinned. The last one is the current period.
pub async fn fetch_cooling_baseline_periods()
-> Result<Vec<crate::models::cooling_insight::CoolingBaselinePeriod>, String> {
  hardviz_persistence::baseline_period::load_period_baselines()
    .await
    .map(|periods| periods.into_iter().map(Into::into).collect())
    .map_err(|e| {
      cooling_read_failure(
        "cooling_insight_service::fetch_cooling_baseline_periods",
        "cooling baseline periods",
        e,
        "Failed to load cooling baseline periods",
      )
    })
}

pub async fn fetch_cooling_load_temperature_explorer(
  recent_days: u32,
) -> Result<CoolingLoadTemperatureExplorer, String> {
  cooling_load_temperature_explorer::load_cooling_load_temperature_explorer(recent_days)
    .await
    .map_err(|e| {
      cooling_read_failure(
        "cooling_insight_service::fetch_cooling_load_temperature_explorer",
        &format!("cooling_load_temperature_explorer recent_days={recent_days}"),
        e,
        "Failed to load cooling load-temperature explorer",
      )
    })
}

pub async fn fetch_cooling_covariate_comparison(
  band: CpuLoadBand,
) -> Result<CoolingCovariateComparison, String> {
  cooling_covariate_comparison::load_cooling_covariate_comparison(band)
    .await
    .map_err(|e| {
      cooling_read_failure(
        "cooling_insight_service::fetch_cooling_covariate_comparison",
        &format!("cooling_covariate_comparison band={band:?}"),
        e,
        "Failed to load cooling covariate comparison",
      )
    })
}

/// Every Hardware Change, with the dates a new one can be recorded for.
pub async fn fetch_hardware_changes()
-> Result<crate::models::hardware_change::HardwareChanges, String> {
  use crate::models::hardware_change::HardwareChanges;
  use hardviz_persistence::hardware_change;

  let recordable = hardware_change::current_recordable_dates();
  hardware_change::list()
    .await
    .map(|changes| HardwareChanges::new(changes, recordable))
    .map_err(|e| {
      cooling_read_failure(
        "fetch_hardware_changes",
        "hardware changes",
        e,
        "Failed to load hardware changes",
      )
    })
}

/// Every Hardware Change's before/after comparison (#2543), oldest change
/// first.
pub async fn fetch_hardware_change_comparisons()
-> Result<crate::models::hardware_change::HardwareChangeComparisons, String> {
  use hardviz_persistence::hardware_change_comparison;

  hardware_change_comparison::load_hardware_change_comparisons()
    .await
    .map(Into::into)
    .map_err(|e| {
      cooling_read_failure(
        "fetch_hardware_change_comparisons",
        "hardware change comparisons",
        e,
        "Failed to load hardware change comparisons",
      )
    })
}

/// The outcome of one Hardware Change write: a rule that refused it is an
/// outcome the frontend shows next to the field, not an error. A write that
/// failed for any other reason is logged and returned as an error string.
pub async fn write_hardware_change(
  function: &str,
  write: impl Future<
    Output = Result<
      hardviz_persistence::database::dispatch::NativeOnly<()>,
      hardviz_persistence::hardware_change::HardwareChangeWriteError,
    >,
  >,
) -> Result<crate::models::hardware_change::HardwareChangeWriteOutcome, String> {
  use hardviz_persistence::hardware_change::HardwareChangeWriteError;

  match write.await {
    Ok(write) => Ok(write.into()),
    Err(HardwareChangeWriteError::Rejected(rejection)) => Ok(rejection.into()),
    Err(error) => {
      log_warn!(
        format!("hardware change write failed: error={error}"),
        function,
        None::<&str>
      );
      Err(format!("Failed to save the hardware change: {error}"))
    }
  }
}
