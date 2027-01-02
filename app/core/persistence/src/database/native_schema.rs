//! The stable native DuckDB schema.
//!
//! Every interface on this branch that opens the database takes the definition
//! from here. The `v1.x` branch has its own copy and opens the same database, so
//! a version number must mean the same step on both branches: never use one for
//! something else.
//!
//! Original timestamp text stays stored verbatim. The `__hv_timestamp_epoch_ms`
//! columns are derived query keys: the instant of the stored text.

use super::native_database::{
  NativeIdentity, NativeIdentityMode, NativeSchemaDefinition, NativeSchemaUpgrade,
};

pub const NATIVE_SCHEMA_VERSION: u32 = 16;

/// The tables of the version 1 baseline, ordered so a table is created after
/// the tables its foreign keys reference (`storage_health_daily_records`
/// references `storage_devices`).
const TABLES: &[&str] = &[
  "DATA_ARCHIVE",
  "GPU_DATA_ARCHIVE",
  "PROCESS_STATS",
  "storage_devices",
  "storage_health_daily_records",
  "cooling_daily_summary",
  "cooling_baseline",
  "cooling_hourly_summary",
  "AMBIENT_ARCHIVE",
  "FAN_ARCHIVE",
  "cooling_fan_daily_summary",
  "cooling_delta_baseline",
  "cooling_thermal_delta_daily_summary",
  "cooling_covariate_daily_summary",
  "cooling_fan_covariate_daily_summary",
];

/// How each `id` column gets its values.
const IDENTITIES: &[NativeIdentity] = &[
  NativeIdentity {
    table: "DATA_ARCHIVE",
    column: "id",
    mode: NativeIdentityMode::RowId,
  },
  NativeIdentity {
    table: "GPU_DATA_ARCHIVE",
    column: "id",
    mode: NativeIdentityMode::RowId,
  },
  NativeIdentity {
    table: "PROCESS_STATS",
    column: "id",
    mode: NativeIdentityMode::AutoIncrement,
  },
  NativeIdentity {
    table: "AMBIENT_ARCHIVE",
    column: "id",
    mode: NativeIdentityMode::AutoIncrement,
  },
  NativeIdentity {
    table: "FAN_ARCHIVE",
    column: "id",
    mode: NativeIdentityMode::RowId,
  },
  NativeIdentity {
    table: "storage_health_daily_records",
    column: "id",
    mode: NativeIdentityMode::AutoIncrement,
  },
  NativeIdentity {
    table: "PROCESS_GPU_STATS",
    column: "id",
    mode: NativeIdentityMode::NativeOnly,
  },
  NativeIdentity {
    table: "analysis_runs",
    column: "id",
    mode: NativeIdentityMode::NativeOnly,
  },
  NativeIdentity {
    table: "run_series",
    column: "id",
    mode: NativeIdentityMode::NativeOnly,
  },
];

/// Tables that version 1 did not have (ADR 0030). Each one arrives with its
/// family, as the step in [`UPGRADES`] that creates it, together with a
/// `NativeIdentityMode::NativeOnly` row in [`IDENTITIES`] when it has an
/// allocated `id`.
const NATIVE_ONLY_TABLES: &[&str] = &[
  "PROCESS_GPU_STATS",
  "volume_capacity_samples",
  "volume_capacity_daily_records",
  "hardware_changes",
  "cooling_band_power_daily_summary",
  "cooling_band_fan_daily_summary",
  "cooling_period_baseline",
  "cooling_period_delta_baseline",
  "PROCESS_GPU_COVERAGE",
  "process_executables",
  "detected_hardware",
  "analysis_runs",
  "analysis_run_conditions",
  "analysis_run_results",
  "analysis_run_environment",
  "run_series",
  "run_series_conditions",
  "run_series_runs",
];

/// Version 2 (#2720): per-process GPU usage beside `PROCESS_STATS`.
///
/// One row per archived process that had GPU readings in an archive minute,
/// written in the same cycle as that minute's `PROCESS_STATS` rows and
/// stamped with the same timestamp text, so ADR 0019's Process identity,
/// `(timestamp, pid, process_name)`, pairs the two. `gpu_usage` is the minute's
/// time-weighted average in percent, summed across every GPU and engine, so
/// it may exceed 100 and 0 is a real reading; `covered_seconds` is how much
/// of the minute the readings covered, which a range query weights by.
const PROCESS_GPU_STATS_SQL: &str = "
CREATE TABLE PROCESS_GPU_STATS (
  id BIGINT PRIMARY KEY,
  pid BIGINT NOT NULL,
  process_name VARCHAR NOT NULL,
  gpu_usage DOUBLE NOT NULL,
  covered_seconds DOUBLE NOT NULL,
  timestamp VARCHAR NOT NULL
);
";

/// The ordered native schema steps after [`NATIVE_SCHEMA_SQL`], which stays
/// the version 1 baseline. A new step takes `NATIVE_SCHEMA_VERSION` from the
/// previous step's `to` to its own; App startup runs the steps a selected
/// database still needs, and fresh creation runs all of them.
///
/// The upgrade is one-way: a build that predates a step stops on the
/// upgraded database with a schema version mismatch, and the data is kept.
const UPGRADES: &[NativeSchemaUpgrade] = &[
  NativeSchemaUpgrade {
    from: 1,
    to: 2,
    sql: PROCESS_GPU_STATS_SQL,
  },
  NativeSchemaUpgrade {
    from: 2,
    to: 3,
    sql: STORAGE_HOST_WRITES_SQL,
  },
  NativeSchemaUpgrade {
    from: 3,
    to: 4,
    sql: VOLUME_CAPACITY_SQL,
  },
  NativeSchemaUpgrade {
    from: 4,
    to: 5,
    sql: HARDWARE_CHANGES_SQL,
  },
  NativeSchemaUpgrade {
    from: 5,
    to: 6,
    sql: COOLING_BAND_POWER_FAN_SQL,
  },
  NativeSchemaUpgrade {
    from: 6,
    to: 7,
    sql: COOLING_PERIOD_BASELINE_SQL,
  },
  NativeSchemaUpgrade {
    from: 7,
    to: 8,
    sql: PROCESS_GPU_COVERAGE_SQL,
  },
  NativeSchemaUpgrade {
    from: 8,
    to: 9,
    sql: GPU_ARCHIVE_CLOCKS_SQL,
  },
  NativeSchemaUpgrade {
    from: 9,
    to: 10,
    sql: PROCESS_EXECUTABLES_SQL,
  },
  NativeSchemaUpgrade {
    from: 10,
    to: 11,
    sql: HARDWARE_CHANGE_TIME_SQL,
  },
  NativeSchemaUpgrade {
    from: 11,
    to: 12,
    sql: DETECTED_HARDWARE_SQL,
  },
  NativeSchemaUpgrade {
    from: 12,
    to: 13,
    sql: ANALYSIS_RUNS_SQL,
  },
  NativeSchemaUpgrade {
    from: 13,
    to: 14,
    sql: RUN_OUTCOMES_SQL,
  },
  NativeSchemaUpgrade {
    from: 14,
    to: 15,
    sql: RUN_ENVIRONMENT_SQL,
  },
  NativeSchemaUpgrade {
    from: 15,
    to: 16,
    sql: RUN_SERIES_SQL,
  },
];

/// Adds the cumulative host writes to Storage Health Records. Existing rows
/// keep `NULL`: the writes before this version were never read.
const STORAGE_HOST_WRITES_SQL: &str =
  "ALTER TABLE storage_health_daily_records ADD COLUMN host_writes_bytes BIGINT;";

/// Version 4 (#2948): volume capacity history for Storage Insight.
///
/// A sample is one fixed local volume's total and used bytes at one instant,
/// kept for 30 days. A daily record is that volume's total bytes and its used
/// bytes at the start, end, minimum and maximum of one local date, with the
/// number of samples behind it. `volume_id` is Core's keyed volume id and
/// `mount_point` its display name. `sampled_at` is UTC text to the second, so
/// it orders byte-wise; `date` is the local date the sample was taken on, so a
/// daily record never depends on the time zone at read time. Byte counts are
/// `UBIGINT`, the filesystem's own unsigned type. Neither table has an `id`,
/// so neither needs an identity.
const VOLUME_CAPACITY_SQL: &str = "
CREATE TABLE volume_capacity_samples (
  volume_id VARCHAR NOT NULL,
  mount_point VARCHAR NOT NULL,
  total_bytes UBIGINT NOT NULL,
  used_bytes UBIGINT NOT NULL,
  sampled_at VARCHAR NOT NULL,
  date VARCHAR NOT NULL,
  PRIMARY KEY (volume_id, sampled_at)
);

CREATE TABLE volume_capacity_daily_records (
  volume_id VARCHAR NOT NULL,
  date VARCHAR NOT NULL,
  mount_point VARCHAR NOT NULL,
  total_bytes UBIGINT NOT NULL,
  start_used_bytes UBIGINT NOT NULL,
  end_used_bytes UBIGINT NOT NULL,
  min_used_bytes UBIGINT NOT NULL,
  max_used_bytes UBIGINT NOT NULL,
  sample_count BIGINT NOT NULL,
  PRIMARY KEY (volume_id, date)
);
";

/// Version 5 (#2543): Hardware Change records for Cooling Insight.
///
/// One row per local date the user recorded a Hardware Change on. `date` is
/// the local date text, so a record never depends on the time zone at read
/// time. `parts` is the changed parts' keys
/// (`crate::hardware_change::HardwareChangePart::key`) in display order, joined with
/// commas, and never empty; `note` is the user's note, `NULL` when they wrote
/// none. The records are user-entered, so nothing expires them. The table has
/// no `id`, so it needs no identity.
const HARDWARE_CHANGES_SQL: &str = "
CREATE TABLE hardware_changes (
  date VARCHAR PRIMARY KEY,
  parts VARCHAR NOT NULL CHECK (parts <> ''),
  note VARCHAR
);
";

/// Version 6 (#2543 slice 3): CPU package power and each fan's speed per
/// CPU-load band, per completed local day, for every machine whether or not
/// it has an ambient sensor (`crate::cooling_band_power_fan_rollup`).
///
/// Written by the cooling rollup in the same transaction as the other
/// projections of a day, and expired with them. `band` is
/// `CpuLoadBand::column_key`. A row stores a mean with its minute count, so
/// the means of several days combine; a band or fan with no minute has no
/// row, never a zero. Neither table has an `id`, so neither needs an
/// identity.
const COOLING_BAND_POWER_FAN_SQL: &str = "
CREATE TABLE cooling_band_power_daily_summary (
  date VARCHAR NOT NULL,
  band VARCHAR NOT NULL,
  power_avg DOUBLE NOT NULL,
  power_minutes BIGINT NOT NULL CHECK (power_minutes > 0),
  PRIMARY KEY (date, band)
);
CREATE TABLE cooling_band_fan_daily_summary (
  date VARCHAR NOT NULL,
  band VARCHAR NOT NULL,
  fan_source VARCHAR NOT NULL,
  rpm_avg DOUBLE NOT NULL,
  rpm_minutes BIGINT NOT NULL CHECK (rpm_minutes > 0),
  PRIMARY KEY (date, band, fan_source)
);
";

/// Version 7 (#2544, ADR 0034): the pinned baselines of each Baseline Period
/// after a Hardware Change.
///
/// One row per Hardware Change whose period has established that baseline,
/// keyed by the change's local date, with the columns and the write-once rule
/// of `cooling_baseline` and `cooling_delta_baseline`. Those single-row
/// SQLite-sourced tables stay the baselines of the period before the first
/// change, so these are separate tables rather than a key column
/// on them (ADR 0030 decision 3). The Hardware Change writes remove a
/// change's rows when it moves or is deleted. Neither table has an `id`, so
/// neither needs an identity.
const COOLING_PERIOD_BASELINE_SQL: &str = "
CREATE TABLE cooling_period_baseline (
  change_date VARCHAR PRIMARY KEY,
  window_start_date VARCHAR NOT NULL,
  window_end_date VARCHAR NOT NULL,
  idle_temperature_avg DOUBLE NOT NULL,
  sample_minutes BIGINT NOT NULL,
  established_at VARCHAR NOT NULL
);
CREATE TABLE cooling_period_delta_baseline (
  change_date VARCHAR PRIMARY KEY,
  source VARCHAR NOT NULL,
  window_start_date VARCHAR NOT NULL,
  window_end_date VARCHAR NOT NULL,
  delta_temperature_avg DOUBLE NOT NULL,
  sample_minutes BIGINT NOT NULL,
  established_at VARCHAR NOT NULL
);
";

/// Version 8 (#3169): how long per-process GPU usage was collected in each
/// archive minute.
///
/// `PROCESS_GPU_STATS` holds a row only for a process that had a GPU reading,
/// so on its own it cannot tell a process that used no GPU from a minute in
/// which collection read nothing. One row per minute in which collection read
/// at least one process, written in the same transaction as that minute's
/// `PROCESS_GPU_STATS` rows and stamped with the same timestamp text, so a
/// reader pairs them by the stamp. Within a minute that has a row, an archived
/// process without a GPU row used no GPU; a minute without one leaves its GPU
/// use unknown. `collected_seconds` is how much of the minute collection
/// covered, never 0: a minute with no coverage has no row. Expired with
/// `PROCESS_GPU_STATS`. The table has no `id`, so it needs no identity.
const PROCESS_GPU_COVERAGE_SQL: &str = "
CREATE TABLE PROCESS_GPU_COVERAGE (
  timestamp VARCHAR PRIMARY KEY,
  collected_seconds DOUBLE NOT NULL CHECK (collected_seconds > 0)
);
";

/// Version 9 (#2980): each archived GPU minute's core and memory clocks in
/// MHz, the native form of SQLite migration 26. Existing rows keep `NULL`.
const GPU_ARCHIVE_CLOCKS_SQL: &str = "
ALTER TABLE GPU_DATA_ARCHIVE ADD COLUMN core_clock_avg BIGINT;
ALTER TABLE GPU_DATA_ARCHIVE ADD COLUMN core_clock_max BIGINT;
ALTER TABLE GPU_DATA_ARCHIVE ADD COLUMN core_clock_min BIGINT;
ALTER TABLE GPU_DATA_ARCHIVE ADD COLUMN memory_clock_avg BIGINT;
ALTER TABLE GPU_DATA_ARCHIVE ADD COLUMN memory_clock_max BIGINT;
ALTER TABLE GPU_DATA_ARCHIVE ADD COLUMN memory_clock_min BIGINT;
";

/// Version 10 (#3283): the executable path last seen for each archived process name, so
/// Workload Periods can show the icon of a program that no longer runs.
///
/// One row per name, written by the archive cycle that records the process and
/// only when the path changed; two programs that share a name share the row. The
/// path can hold the user name, so it stays in this local file and is not
/// logged. A row is deleted once `PROCESS_STATS` holds no record of its name.
/// The table has no `id`, so it needs no identity.
const PROCESS_EXECUTABLES_SQL: &str = "
CREATE TABLE process_executables (
  process_name VARCHAR PRIMARY KEY,
  path VARCHAR NOT NULL
);
";

/// Version 11 (ADR 0034): the local time of a Hardware Change as `HH:MM`, which
/// divides the change day between the two configurations. `NULL` when the user
/// did not enter one, as for every record made before this version.
const HARDWARE_CHANGE_TIME_SQL: &str =
  "ALTER TABLE hardware_changes ADD COLUMN time VARCHAR;";

/// Version 12: the name each part of this PC last reported, so that a replaced
/// part can be suggested as a Hardware Change.
///
/// One row per part, as its key in `hardware_changes`. `previous` and
/// `detected_at`, a local time as `YYYY-MM-DD HH:MM`, are set while a suggestion
/// waits for the user. The table has no `id`, so it needs no identity.
const DETECTED_HARDWARE_SQL: &str = "
CREATE TABLE detected_hardware (
  part VARCHAR PRIMARY KEY,
  name VARCHAR NOT NULL,
  previous VARCHAR,
  detected_at VARCHAR,
  CHECK ((previous IS NULL) = (detected_at IS NULL))
);
";

/// Version 13 (#3216): saved Analysis Runs and the scores of benchmark runs.
///
/// `goal` and `source` are the keys in `crate::analysis_run`. `started_at` is UTC
/// text to the millisecond, so it orders byte-wise. In a result, `NULL` is a value
/// that nobody stated, which makes two scores incomparable. Ids are never reused,
/// so a run that was deleted is not mistaken for a later one.
///
/// A result refers to its run without a foreign key: DuckDB refuses to delete a
/// row and the row it references in one transaction.
const ANALYSIS_RUNS_SQL: &str = "
CREATE TABLE analysis_runs (
  id BIGINT PRIMARY KEY,
  goal VARCHAR NOT NULL,
  process_name VARCHAR NOT NULL,
  started_at VARCHAR NOT NULL,
  duration_ms BIGINT NOT NULL CHECK (duration_ms >= 0)
);
CREATE TABLE analysis_benchmark_results (
  run_id BIGINT PRIMARY KEY,
  benchmark VARCHAR NOT NULL,
  version VARCHAR,
  test VARCHAR,
  settings VARCHAR,
  device VARCHAR,
  score DOUBLE NOT NULL,
  unit VARCHAR,
  higher_is_better BOOLEAN NOT NULL,
  source VARCHAR NOT NULL
);
";

/// Version 14 (#3218, #3221): one form of outcome for every Analysis Goal.
///
/// It replaces the scores of version 13, which could hold only a benchmark. They are
/// dropped without a copy, because no build of the App ever saved one.
///
/// A condition that nobody stated has no row, and one that does not apply has a row
/// without a value. A result without a unit has `NULL` there. `condition` and
/// `source` are the keys in `crate::analysis_run`.
const RUN_OUTCOMES_SQL: &str = "
DROP TABLE analysis_benchmark_results;
CREATE TABLE analysis_run_conditions (
  run_id BIGINT NOT NULL,
  condition VARCHAR NOT NULL,
  applies BOOLEAN NOT NULL,
  value VARCHAR,
  source VARCHAR NOT NULL,
  PRIMARY KEY (run_id, condition),
  CHECK (applies = (value IS NOT NULL))
);
CREATE TABLE analysis_run_results (
  run_id BIGINT NOT NULL,
  name VARCHAR NOT NULL,
  value DOUBLE NOT NULL,
  unit VARCHAR,
  higher_is_better BOOLEAN NOT NULL,
  source VARCHAR NOT NULL,
  PRIMARY KEY (run_id, name)
);
";

/// Version 15 (#3221): what decides whether a run counts in a comparison.
///
/// `recording_end` and `part` are the keys in `crate::analysis_run`. An unknown loss
/// is `NULL`, and a part of the PC that could not be read has no row. DuckDB cannot add
/// a `NOT NULL` column. Every run has a `recording_end`, because no build of the App saved a
/// run before this version.
const RUN_ENVIRONMENT_SQL: &str = "
ALTER TABLE analysis_runs ADD COLUMN recording_end VARCHAR;
ALTER TABLE analysis_runs ADD COLUMN lost BIGINT;
CREATE TABLE analysis_run_environment (
  run_id BIGINT NOT NULL,
  part VARCHAR NOT NULL,
  value VARCHAR NOT NULL,
  PRIMARY KEY (run_id, part)
);
";

/// Version 16 (#3221): planned series of runs.
///
/// `goal`, `changed_part` and `condition` are the keys in `crate::analysis_run`.
/// `planned_at` and `round_planned_at` are UTC text to the millisecond. A condition without
/// a value does not apply. `place` counts from zero through all rounds and decides the side.
///
/// The row of a deleted run stays, so that its series knows that one is missing. A run
/// belongs to one series at most.
const RUN_SERIES_SQL: &str = "
CREATE TABLE run_series (
  id BIGINT PRIMARY KEY,
  goal VARCHAR NOT NULL,
  process_name VARCHAR NOT NULL,
  changed_part VARCHAR NOT NULL,
  baseline VARCHAR NOT NULL,
  changed VARCHAR NOT NULL,
  result VARCHAR NOT NULL,
  runs_per_side UINTEGER NOT NULL,
  rules_version UINTEGER NOT NULL,
  planned_at VARCHAR NOT NULL,
  rounds UINTEGER NOT NULL,
  round_planned_at VARCHAR NOT NULL
);
CREATE TABLE run_series_conditions (
  series_id BIGINT NOT NULL,
  condition VARCHAR NOT NULL,
  value VARCHAR,
  PRIMARY KEY (series_id, condition)
);
CREATE TABLE run_series_runs (
  run_id BIGINT PRIMARY KEY,
  series_id BIGINT NOT NULL,
  place UINTEGER NOT NULL,
  usable BOOLEAN NOT NULL
);
";

pub fn get_native_schema() -> NativeSchemaDefinition {
  NativeSchemaDefinition {
    version: NATIVE_SCHEMA_VERSION,
    sql: NATIVE_SCHEMA_SQL,
    tables: TABLES,
    native_only_tables: NATIVE_ONLY_TABLES,
    identities: IDENTITIES,
    upgrades: UPGRADES,
  }
}

/// The fifteen tables of version 1. Metadata and allocator state live outside
/// these domain tables.
///
/// `UNION(i BIGINT, r DOUBLE)` marks the ten measurement columns whose SQLite
/// declaration was INTEGER but whose writers bound `Option<f32>`, so databases
/// that 1.x converted hold both storage classes in the same column (see the
/// Design Doc, "Preserving meaning through conversion"). Converting them to
/// DOUBLE would round large integers; converting them to BIGINT would drop the
/// fractional readings.
///
/// `__hv_timestamp_epoch_ms` is nullable even where its source `timestamp` is
/// NOT NULL: 1.x left it NULL for a stored text SQLite could not read as an
/// instant, and an absent conversion is not a guessable zero (DP-02).
const NATIVE_SCHEMA_SQL: &str = r#"
CREATE TABLE DATA_ARCHIVE (
  id BIGINT PRIMARY KEY,
  cpu_avg UNION(i BIGINT, r DOUBLE),
  cpu_max UNION(i BIGINT, r DOUBLE),
  cpu_min UNION(i BIGINT, r DOUBLE),
  ram_avg UNION(i BIGINT, r DOUBLE),
  ram_max UNION(i BIGINT, r DOUBLE),
  ram_min UNION(i BIGINT, r DOUBLE),
  timestamp VARCHAR,
  cpu_temperature_avg DOUBLE,
  cpu_temperature_max DOUBLE,
  cpu_temperature_min DOUBLE,
  cpu_power_avg DOUBLE,
  cpu_power_max DOUBLE,
  cpu_power_min DOUBLE,
  gpu_power_avg DOUBLE,
  gpu_power_max DOUBLE,
  gpu_power_min DOUBLE,
  ane_power_avg DOUBLE,
  ane_power_max DOUBLE,
  ane_power_min DOUBLE,
  package_power_avg DOUBLE,
  package_power_max DOUBLE,
  package_power_min DOUBLE,
  __hv_timestamp_epoch_ms BIGINT
);

CREATE TABLE GPU_DATA_ARCHIVE (
  id BIGINT PRIMARY KEY,
  gpu_name VARCHAR,
  usage_avg UNION(i BIGINT, r DOUBLE),
  usage_max UNION(i BIGINT, r DOUBLE),
  usage_min UNION(i BIGINT, r DOUBLE),
  temperature_avg UNION(i BIGINT, r DOUBLE),
  temperature_max BIGINT,
  temperature_min BIGINT,
  timestamp VARCHAR,
  dedicated_memory_avg BIGINT,
  dedicated_memory_max BIGINT,
  dedicated_memory_min BIGINT,
  gpu_id VARCHAR,
  __hv_timestamp_epoch_ms BIGINT
);

CREATE TABLE PROCESS_STATS (
  id BIGINT PRIMARY KEY,
  pid BIGINT NOT NULL,
  process_name VARCHAR NOT NULL,
  cpu_usage DOUBLE NOT NULL,
  memory_usage BIGINT NOT NULL,
  execution_sec BIGINT NOT NULL,
  timestamp VARCHAR NOT NULL
);

CREATE TABLE storage_devices (
  id VARCHAR PRIMARY KEY,
  display_name VARCHAR NOT NULL,
  model VARCHAR,
  serial_hash VARCHAR,
  protocol VARCHAR,
  capacity_bytes BIGINT,
  first_seen_at VARCHAR NOT NULL,
  last_seen_at VARCHAR NOT NULL,
  is_active BIGINT NOT NULL DEFAULT 1
);

CREATE TABLE storage_health_daily_records (
  id BIGINT PRIMARY KEY,
  device_id VARCHAR NOT NULL,
  date VARCHAR NOT NULL,
  health_status VARCHAR NOT NULL,
  warning_level VARCHAR NOT NULL DEFAULT 'none',
  warning_reasons VARCHAR,
  temperature_celsius DOUBLE,
  power_on_hours BIGINT,
  percentage_used DOUBLE,
  available_spare_percent DOUBLE,
  reallocated_sector_count BIGINT,
  current_pending_sector_count BIGINT,
  offline_uncorrectable_count BIGINT,
  media_errors BIGINT,
  error_log_entries BIGINT,
  unsafe_shutdown_count BIGINT,
  collected_at VARCHAR NOT NULL,
  UNIQUE(device_id, date),
  FOREIGN KEY(device_id) REFERENCES storage_devices(id)
);

CREATE TABLE cooling_daily_summary (
  date VARCHAR PRIMARY KEY,
  idle_cpu_temperature_avg DOUBLE,
  idle_cpu_temperature_max DOUBLE,
  idle_cpu_temperature_min DOUBLE,
  idle_sample_minutes BIGINT NOT NULL DEFAULT 0,
  low_cpu_temperature_avg DOUBLE,
  low_cpu_temperature_max DOUBLE,
  low_cpu_temperature_min DOUBLE,
  low_sample_minutes BIGINT NOT NULL DEFAULT 0,
  mid_cpu_temperature_avg DOUBLE,
  mid_cpu_temperature_max DOUBLE,
  mid_cpu_temperature_min DOUBLE,
  mid_sample_minutes BIGINT NOT NULL DEFAULT 0,
  high_cpu_temperature_avg DOUBLE,
  high_cpu_temperature_max DOUBLE,
  high_cpu_temperature_min DOUBLE,
  high_sample_minutes BIGINT NOT NULL DEFAULT 0,
  coverage_minutes BIGINT NOT NULL,
  cpu_power_avg DOUBLE,
  cpu_power_max DOUBLE,
  cpu_power_min DOUBLE,
  power_sample_minutes BIGINT NOT NULL DEFAULT 0
);

CREATE TABLE cooling_baseline (
  id BIGINT PRIMARY KEY CHECK (id = 1),
  window_start_date VARCHAR NOT NULL,
  window_end_date VARCHAR NOT NULL,
  idle_temperature_avg DOUBLE NOT NULL,
  sample_minutes BIGINT NOT NULL,
  established_at VARCHAR NOT NULL
);

CREATE TABLE cooling_hourly_summary (
  hour_start VARCHAR PRIMARY KEY,
  cpu_usage_avg DOUBLE,
  cpu_temperature_avg DOUBLE,
  sample_minutes BIGINT NOT NULL
);

CREATE TABLE AMBIENT_ARCHIVE (
  id BIGINT PRIMARY KEY,
  source VARCHAR NOT NULL,
  temperature DOUBLE NOT NULL,
  humidity DOUBLE,
  timestamp VARCHAR NOT NULL,
  __hv_timestamp_epoch_ms BIGINT
);

CREATE TABLE FAN_ARCHIVE (
  id BIGINT PRIMARY KEY,
  source VARCHAR NOT NULL,
  rpm BIGINT NOT NULL,
  timestamp VARCHAR NOT NULL,
  __hv_timestamp_epoch_ms BIGINT
);

CREATE TABLE cooling_fan_daily_summary (
  date VARCHAR NOT NULL,
  source VARCHAR NOT NULL,
  rpm_avg DOUBLE NOT NULL,
  rpm_max BIGINT NOT NULL,
  rpm_min BIGINT NOT NULL,
  sample_minutes BIGINT NOT NULL,
  PRIMARY KEY (date, source)
);

CREATE TABLE cooling_delta_baseline (
  id BIGINT PRIMARY KEY CHECK (id = 1),
  source VARCHAR NOT NULL,
  window_start_date VARCHAR NOT NULL,
  window_end_date VARCHAR NOT NULL,
  delta_temperature_avg DOUBLE NOT NULL,
  sample_minutes BIGINT NOT NULL,
  established_at VARCHAR NOT NULL
);

CREATE TABLE cooling_thermal_delta_daily_summary (
  date VARCHAR NOT NULL,
  source VARCHAR NOT NULL,
  coverage_minutes BIGINT NOT NULL,
  idle_delta_temperature_avg DOUBLE,
  idle_delta_temperature_max DOUBLE,
  idle_delta_temperature_min DOUBLE,
  idle_delta_sample_minutes BIGINT NOT NULL DEFAULT 0,
  low_delta_temperature_avg DOUBLE,
  low_delta_temperature_max DOUBLE,
  low_delta_temperature_min DOUBLE,
  low_delta_sample_minutes BIGINT NOT NULL DEFAULT 0,
  mid_delta_temperature_avg DOUBLE,
  mid_delta_temperature_max DOUBLE,
  mid_delta_temperature_min DOUBLE,
  mid_delta_sample_minutes BIGINT NOT NULL DEFAULT 0,
  high_delta_temperature_avg DOUBLE,
  high_delta_temperature_max DOUBLE,
  high_delta_temperature_min DOUBLE,
  high_delta_sample_minutes BIGINT NOT NULL DEFAULT 0,
  PRIMARY KEY (date, source)
);

CREATE TABLE cooling_covariate_daily_summary (
  date VARCHAR NOT NULL,
  source VARCHAR NOT NULL,
  band VARCHAR NOT NULL,
  sample_minutes BIGINT NOT NULL,
  band_share DOUBLE NOT NULL,
  ambient_temperature_median DOUBLE NOT NULL,
  delta_minutes BIGINT NOT NULL DEFAULT 0,
  delta_temperature_median DOUBLE,
  power_minutes BIGINT NOT NULL DEFAULT 0,
  cpu_power_median DOUBLE,
  power_fit_n BIGINT NOT NULL DEFAULT 0,
  power_fit_sum_x DOUBLE NOT NULL DEFAULT 0,
  power_fit_sum_y DOUBLE NOT NULL DEFAULT 0,
  power_fit_sum_xy DOUBLE NOT NULL DEFAULT 0,
  power_fit_sum_xx DOUBLE NOT NULL DEFAULT 0,
  power_fit_sum_yy DOUBLE NOT NULL DEFAULT 0,
  PRIMARY KEY (date, source, band)
);

CREATE TABLE cooling_fan_covariate_daily_summary (
  date VARCHAR NOT NULL,
  source VARCHAR NOT NULL,
  fan_source VARCHAR NOT NULL,
  band VARCHAR NOT NULL,
  rpm_minutes BIGINT NOT NULL,
  rpm_median DOUBLE NOT NULL,
  fit_n BIGINT NOT NULL DEFAULT 0,
  fit_sum_x DOUBLE NOT NULL DEFAULT 0,
  fit_sum_y DOUBLE NOT NULL DEFAULT 0,
  fit_sum_xy DOUBLE NOT NULL DEFAULT 0,
  fit_sum_xx DOUBLE NOT NULL DEFAULT 0,
  fit_sum_yy DOUBLE NOT NULL DEFAULT 0,
  PRIMARY KEY (date, source, fan_source, band)
);
"#;

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn stable_schema_names_every_current_domain_table_once() {
    assert_eq!(TABLES.len(), 15);
    for table in TABLES {
      assert_eq!(
        NATIVE_SCHEMA_SQL
          .matches(&format!("CREATE TABLE {table} "))
          .count(),
        1,
        "{table}"
      );
    }
    assert_eq!(
      NATIVE_SCHEMA_SQL.matches("CREATE TABLE ").count(),
      TABLES.len()
    );
  }

  #[test]
  fn storage_devices_is_created_before_the_table_referencing_it() {
    let parent = TABLES.iter().position(|t| *t == "storage_devices").unwrap();
    let child = TABLES
      .iter()
      .position(|t| *t == "storage_health_daily_records")
      .unwrap();
    assert!(parent < child);
  }

  #[test]
  fn only_writer_proven_mixed_measurements_use_tagged_unions() {
    assert_eq!(
      NATIVE_SCHEMA_SQL
        .matches("UNION(i BIGINT, r DOUBLE)")
        .count(),
      10
    );
  }

  #[test]
  fn derived_epoch_columns_stay_nullable_so_an_unconvertible_stamp_reads_absent() {
    assert_eq!(
      NATIVE_SCHEMA_SQL
        .matches("__hv_timestamp_epoch_ms BIGINT\n")
        .count(),
      4
    );
    assert!(!NATIVE_SCHEMA_SQL.contains("__hv_timestamp_epoch_ms BIGINT NOT NULL"));
  }

  #[test]
  fn mutable_domain_keys_have_native_constraints() {
    for constraint in [
      "UNIQUE(device_id, date)",
      "PRIMARY KEY (date, source)",
      "PRIMARY KEY (date, source, band)",
      "PRIMARY KEY (date, source, fan_source, band)",
      "CHECK (id = 1)",
    ] {
      assert!(
        NATIVE_SCHEMA_SQL.contains(constraint),
        "missing {constraint}"
      );
    }
  }

  /// ADR 0030: the baseline DDL stays version 1, every later version is one
  /// ordered step, and a table of a later version is created by exactly one step
  /// and never shares a name with a table of version 1.
  #[test]
  fn upgrade_steps_end_at_the_schema_version_and_create_native_only_tables() {
    assert_eq!(
      UPGRADES.last().map_or(1, |step| step.to),
      NATIVE_SCHEMA_VERSION
    );
    assert_eq!(UPGRADES.first().map_or(1, |step| step.from), 1);
    for pair in UPGRADES.windows(2) {
      assert_eq!(pair[0].to, pair[1].from);
    }
    for table in NATIVE_ONLY_TABLES {
      assert!(!TABLES.contains(table), "{table}");
      assert!(!NATIVE_SCHEMA_SQL.contains(&format!("CREATE TABLE {table} ")));
      assert_eq!(
        UPGRADES
          .iter()
          .filter(|step| step.sql.contains(&format!("CREATE TABLE {table} ")))
          .count(),
        1,
        "{table}"
      );
    }
  }

  #[test]
  fn every_identity_names_a_declared_table() {
    assert_eq!(IDENTITIES.len(), 9);
    for identity in IDENTITIES {
      assert!(
        TABLES.contains(&identity.table) || NATIVE_ONLY_TABLES.contains(&identity.table),
        "{}",
        identity.table
      );
      assert_eq!(
        NATIVE_ONLY_TABLES.contains(&identity.table),
        identity.mode == NativeIdentityMode::NativeOnly,
        "{}",
        identity.table
      );
    }
    let autoincrement = IDENTITIES
      .iter()
      .filter(|identity| matches!(identity.mode, NativeIdentityMode::AutoIncrement))
      .count();
    assert_eq!(autoincrement, 3);
  }
}
