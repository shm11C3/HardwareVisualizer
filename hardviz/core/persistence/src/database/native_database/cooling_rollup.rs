//! One rolled-up day's cooling projections, written in a single native
//! transaction.
//!
//! One transaction on purpose: a committed daily row with its hourly rows
//! missing is a half-written state the catch-up cursor would have to repair,
//! and it cannot tell that case apart from a day that legitimately had no
//! pairs once the archive rows behind it age out. Failing the day as a whole
//! leaves the cursor unmoved, so the next pass simply retries it.

use super::NativeDatabaseError;
use super::runtime::{NativeCancellation, NativeDatabase};
use super::{
  cooling_band_power_fan_daily_summary, cooling_covariate_daily_summary,
  cooling_daily_summary, cooling_fan_daily_summary, cooling_hourly_summary,
  cooling_thermal_delta_daily_summary,
};
use crate::cooling_rollup::DayRollup;

/// Write one day's rollup projections in a single transaction.
pub async fn persist_day_rollup(
  database: &NativeDatabase,
  cancellation: NativeCancellation,
  rollup: DayRollup,
) -> Result<(), NativeDatabaseError> {
  database
    .request_write(cancellation, move |context| {
      context.with_transaction(|transaction| {
        if let Some(summary) = &rollup.summary {
          cooling_daily_summary::upsert_in(transaction, summary)?;
        }
        cooling_hourly_summary::upsert_all_in(transaction, &rollup.hours)?;
        cooling_fan_daily_summary::upsert_all_in(transaction, &rollup.fans)?;
        cooling_thermal_delta_daily_summary::upsert_all_in(
          transaction,
          &rollup.thermal_deltas,
        )?;
        cooling_covariate_daily_summary::upsert_all_in(
          transaction,
          &rollup.covariates.bands,
        )?;
        cooling_covariate_daily_summary::upsert_all_fans_in(
          transaction,
          &rollup.covariates.fans,
        )?;
        cooling_band_power_fan_daily_summary::upsert_all_in(
          transaction,
          &rollup.band_power_fans,
        )?;
        Ok(())
      })
    })
    .await
}
