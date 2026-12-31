//! Tauri-independent persistence for HardwareVisualizer (ADR 0033).
//!
//! - [`database`] owns the SQLite and native DuckDB engines and the one
//!   dispatch boundary every database consumer goes through.
//! - [`preflight`] runs the schema-version compatibility check before
//!   the App brings up the SQLite plugin. The recovery dialog and
//!   process restart flow live in App (`hardviz/app/src/app/startup.rs`);
//!   this module owns only the read-only, Tauri-independent decision.
//! - [`archive`] hosts the hardware-archive worker, which subscribes to
//!   [`hardviz_core::event_bus::EventBus`] and writes summaries to SQLite via
//!   [`crate::database`]. It does not share the
//!   collector's history bag; that decoupling is the point of #1407.

#![cfg_attr(not(test), deny(unused_crate_dependencies))]
#![cfg_attr(not(test), warn(clippy::disallowed_methods, clippy::string_slice))]

pub mod database;

pub mod archive;
pub mod archive_data;
pub mod archive_export;
#[cfg(feature = "duckdb-archive")]
pub mod backup;
pub mod baseline_period;
pub mod change_day;
pub mod cooling_band_comparison;
pub mod cooling_band_power_fan_rollup;
pub mod cooling_baseline;
pub mod cooling_baseline_delta;
pub mod cooling_covariate_comparison;
pub mod cooling_covariate_rollup;
pub mod cooling_delta_baseline;
pub mod cooling_fan_rollup;
pub mod cooling_fan_trend;
pub mod cooling_hourly_rollup;
pub mod cooling_load_temperature_explorer;
pub mod cooling_rollup;
pub mod cooling_thermal_delta_rollup;
pub mod cooling_trend;
pub mod cooling_verdict;
pub mod detected_hardware;
pub mod hardware_change;
pub mod hardware_change_comparison;
pub mod period_temperature;
pub mod preflight;
pub mod process_usage;
pub mod storage_health;
pub mod volume_capacity;
pub mod workload_period;

pub use archive::{
  ArchiveController, HARDWARE_ARCHIVE_INTERVAL_SECONDS, cleanup_old_data,
};
pub use cooling_rollup::CoolingRollupController;
pub use storage_health::{
  StorageHealthCheckSink, StorageHealthController, local_storage_health_date_string,
  refresh_storage_health_for_date,
};
pub use volume_capacity::record_volume_capacity;
