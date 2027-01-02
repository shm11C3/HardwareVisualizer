//! The DuckDB database that holds the history: its file, its schema and the reads
//! and writes of each table.

pub mod ambient_archive;
pub mod analysis_run;
pub mod archive_export;
mod archive_sql;
pub(crate) mod backup;
mod binding;
mod compatibility;
pub mod cooling_band_power_fan_daily_summary;
pub mod cooling_baseline;
pub mod cooling_covariate_daily_summary;
pub mod cooling_daily_summary;
pub mod cooling_delta_baseline;
pub mod cooling_fan_daily_summary;
pub mod cooling_hourly_summary;
pub mod cooling_period_baseline;
pub mod cooling_rollup;
pub mod cooling_thermal_delta_daily_summary;
pub mod data_archive;
pub mod detected_hardware;
mod error;
pub mod fan_archive;
pub mod gpu_archive;
pub mod hardware_change;
pub(crate) mod kept;
mod metadata;
mod open;
pub mod process_executables;
pub mod process_gpu_stats;
pub mod process_stats;
pub mod process_usage;
pub(crate) mod publish;
pub mod run_series;
mod runtime;
mod schema;
mod selection;
mod series;
pub mod storage_health;
mod stored_text;
mod upgrade;
pub mod volume_capacity;
pub mod workload_period;
mod write_stamp;

use std::path::Path;

use duckdb::Connection;

/// Runtime spills created by earlier releases used the conversion-work prefix.
/// Keep this exact prefix classified as runtime data rather than conversion work.
pub const LEGACY_RUNTIME_SPILL_DIRECTORY_PREFIX: &str =
  ".hardwarevisualizer-duckdb-runtime-";

pub use crate::cooling_rollup::DayRollup;
pub use error::NativeDatabaseError;
pub use runtime::{
  NativeCancellation, NativeConnectionContext, NativeDatabase, NativeDatabaseOptions,
  NativeTransactionContext,
};
pub use schema::{
  NativeIdentity, NativeIdentityMode, NativeSchemaDefinition, NativeSchemaUpgrade,
};
pub use selection::{
  AUTHORITY_MARKER_FILE_NAME, AuthorityFacts, AuthorityInconsistency, AuthorityMarker,
  AuthorityPaths, AuthorityRecovery, AuthorityState, MarkerFacts, NativeMetadataFacts,
  NativeState, create_empty_native_database, discard_interrupted_fresh_creation_work,
  inspect_authority, observe_authority, repair_authority_marker,
};
pub use series::NativeSeriesWindow;
pub use upgrade::{
  NativeSchemaUpgradeError, NativeSchemaUpgradeOutcome, upgrade_selected_native_database,
  upgrade_selected_native_database_and_observe,
};

/// Point one DuckDB instance at its own spill directory and close it to the
/// filesystem afterwards.
///
/// DuckDB rejects `temp_directory` changes once external access is disabled, so
/// the owned spill path has to be set first. Independent instances must not
/// share a spill directory.
fn configure_spill(
  connection: &Connection,
  spill: &Path,
) -> Result<(), NativeDatabaseError> {
  let spill = spill.to_str().ok_or_else(|| NativeDatabaseError::Worker {
    message: format!("spill path is not valid UTF-8: {}", spill.display()),
  })?;
  connection
    .execute_batch(&format!(
      "SET temp_directory = '{}'; SET enable_external_access = false",
      spill.replace('\'', "''")
    ))
    .map_err(|error| NativeDatabaseError::duckdb("configure the spill directory", error))
}
