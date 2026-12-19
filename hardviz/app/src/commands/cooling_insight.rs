//! Cooling Insight query commands (#2017): long-range trend, load-band
//! comparison, and baseline delta. Every judgment - qualifying windows,
//! comparability thresholds, and the delta observation classification -
//! is decided in `hardviz_persistence`; these commands only fetch
//! and convert to the wire DTOs in `crate::models::cooling_insight`.
//!
//! Periods of 30 days and below keep using `get_data_archive_series`
//! (see `commands::hardware`) - these commands exist only for the
//! 90-day and 1-year windows the daily rollup backs.

use crate::models::cooling_insight::{
  CoolingBandComparison, CoolingBaselineDelta, CoolingBaselinePeriod,
  CoolingCovariateComparison, CoolingDailyTrendPoint, CoolingFanTrend, CoolingLoadBand,
  CoolingLoadTemperatureExplorer,
};
use crate::models::hardware_change::{
  HardwareChange, HardwareChangeComparisons, HardwareChangeWriteOutcome, HardwareChanges,
};
use tauri::command;

///
/// ## Get the long-range cooling trend (90-day / 1-year)
///
#[command]
#[specta::specta]
pub async fn get_cooling_trend(
  app: tauri::AppHandle,
  days: u32,
) -> Result<Vec<CoolingDailyTrendPoint>, String> {
  use crate::app::database_availability::ensure_database_available;
  use crate::services::cooling_insight_service;

  ensure_database_available(&app)?;
  cooling_insight_service::fetch_cooling_trend(days)
    .await
    .map(|days| days.into_iter().map(Into::into).collect())
}

///
/// ## Get the long-range per-fan speed trend (90-day / 1-year)
///
#[command]
#[specta::specta]
pub async fn get_cooling_fan_trend(
  app: tauri::AppHandle,
  days: u32,
) -> Result<CoolingFanTrend, String> {
  use crate::app::database_availability::ensure_database_available;
  use crate::services::cooling_insight_service;

  ensure_database_available(&app)?;
  cooling_insight_service::fetch_cooling_fan_trend(days)
    .await
    .map(Into::into)
}

///
/// ## Get the per-load-band baseline-vs-recent cooling comparison
///
#[command]
#[specta::specta]
pub async fn get_cooling_band_comparison(
  app: tauri::AppHandle,
) -> Result<CoolingBandComparison, String> {
  use crate::app::database_availability::ensure_database_available;
  use crate::services::cooling_insight_service;

  ensure_database_available(&app)?;
  cooling_insight_service::fetch_cooling_band_comparison()
    .await
    .map(Into::into)
}

///
/// ## Get the idle cooling baseline delta and its observation state
///
#[command]
#[specta::specta]
pub async fn get_cooling_baseline_delta(
  app: tauri::AppHandle,
) -> Result<CoolingBaselineDelta, String> {
  use crate::app::database_availability::ensure_database_available;
  use crate::services::cooling_insight_service;

  ensure_database_available(&app)?;
  cooling_insight_service::fetch_cooling_baseline_delta()
    .await
    .map(Into::into)
}

///
/// ## Get the CPU load vs. CPU temperature Explorer for two windows
///
/// `recent_days` is the requested length of the trailing window; Core
/// clamps it to the range the hourly rollup can answer for.
///
#[command]
#[specta::specta]
pub async fn get_cooling_load_temperature_explorer(
  app: tauri::AppHandle,
  recent_days: u32,
) -> Result<CoolingLoadTemperatureExplorer, String> {
  use crate::app::database_availability::ensure_database_available;
  use crate::services::cooling_insight_service;

  ensure_database_available(&app)?;
  cooling_insight_service::fetch_cooling_load_temperature_explorer(recent_days)
    .await
    .map(Into::into)
}

/// Get the co-variate comparison of the Thermal Delta windows for `band` - which archived factors moved with the Thermal Delta and which stayed within range, with each window's ΔT-per-watt fit (#2068). `band` is the CPU-load band the observation strip compares under; the windows, the comparability gate, and every judgement are Core's.
#[command]
#[specta::specta]
pub async fn get_cooling_covariate_comparison(
  app: tauri::AppHandle,
  band: CoolingLoadBand,
) -> Result<CoolingCovariateComparison, String> {
  use crate::app::database_availability::ensure_database_available;
  use crate::services::cooling_insight_service;

  ensure_database_available(&app)?;
  cooling_insight_service::fetch_cooling_covariate_comparison(band.into())
    .await
    .map(Into::into)
}

/// Get every Baseline Period up to today (#2544), oldest first: the date of the Hardware Change that started it, or null for the period before the first change, and the cooling baseline it pinned, or null while it has none. The last one is the current period, the one every comparison reads.
#[command]
#[specta::specta]
pub async fn get_cooling_baseline_periods(
  app: tauri::AppHandle,
) -> Result<Vec<CoolingBaselinePeriod>, String> {
  use crate::app::database_availability::ensure_database_available;
  use crate::services::cooling_insight_service;

  ensure_database_available(&app)?;
  cooling_insight_service::fetch_cooling_baseline_periods().await
}

/// Get every Hardware Change (#2543), oldest first, with the dates a new one can be recorded for, or `needsNativeDatabase` while the native database is not in use.
#[command]
#[specta::specta]
pub async fn get_hardware_changes(
  app: tauri::AppHandle,
) -> Result<HardwareChanges, String> {
  use crate::app::database_availability::ensure_database_available;
  use crate::services::cooling_insight_service;

  ensure_database_available(&app)?;
  cooling_insight_service::fetch_hardware_changes().await
}

/// Get every Hardware Change's before/after comparison (#2543), oldest change first: per CPU-load band, the last recorded days before the change against the first recorded days after it, or `needsNativeDatabase` while the native database is not in use. The windows, the comparability gates, and the ambient-source rule are Core's.
#[command]
#[specta::specta]
pub async fn get_hardware_change_comparisons(
  app: tauri::AppHandle,
) -> Result<HardwareChangeComparisons, String> {
  use crate::app::database_availability::ensure_database_available;
  use crate::services::cooling_insight_service;

  ensure_database_available(&app)?;
  cooling_insight_service::fetch_hardware_change_comparisons().await
}

/// Record a Hardware Change. On a date that already has one, the parts are added to it and the note replaces its note.
#[command]
#[specta::specta]
pub async fn record_hardware_change(
  app: tauri::AppHandle,
  change: HardwareChange,
) -> Result<HardwareChangeWriteOutcome, String> {
  use crate::app::database_availability::ensure_database_writable;
  use crate::services::cooling_insight_service;
  use hardviz_persistence::hardware_change;

  ensure_database_writable(&app)?;
  let change = change.try_into()?;
  cooling_insight_service::write_hardware_change(
    "record_hardware_change",
    hardware_change::record(change),
  )
  .await
}

/// Replace the Hardware Change recorded on `originalDate` with `change`, which may move it to a date that has no record.
#[command]
#[specta::specta]
pub async fn update_hardware_change(
  app: tauri::AppHandle,
  original_date: String,
  change: HardwareChange,
) -> Result<HardwareChangeWriteOutcome, String> {
  use crate::app::database_availability::ensure_database_writable;
  use crate::models::hardware_change::parse_date;
  use crate::services::cooling_insight_service;
  use hardviz_persistence::hardware_change;

  ensure_database_writable(&app)?;
  let original_date = parse_date(&original_date)?;
  let change = change.try_into()?;
  cooling_insight_service::write_hardware_change(
    "update_hardware_change",
    hardware_change::update(original_date, change),
  )
  .await
}

/// Delete the Hardware Change recorded on `date`.
#[command]
#[specta::specta]
pub async fn delete_hardware_change(
  app: tauri::AppHandle,
  date: String,
) -> Result<HardwareChangeWriteOutcome, String> {
  use crate::app::database_availability::ensure_database_writable;
  use crate::models::hardware_change::parse_date;
  use crate::services::cooling_insight_service;
  use hardviz_persistence::hardware_change;

  ensure_database_writable(&app)?;
  let date = parse_date(&date)?;
  cooling_insight_service::write_hardware_change(
    "delete_hardware_change",
    hardware_change::delete(date),
  )
  .await
}
