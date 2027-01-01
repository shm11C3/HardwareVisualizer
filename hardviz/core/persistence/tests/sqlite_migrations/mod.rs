//! The migrations that 1.x applied to its SQLite history.

mod definitions;

pub use definitions::{get_max_migration_version, get_migrations};

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn migration_v5_adds_gpu_id_column() {
    let migrations = get_migrations();
    let v5 = migrations
      .iter()
      .find(|m| m.version == 5)
      .expect("Version 5 up migration must exist");
    assert!(v5.sql.contains("gpu_id TEXT"));
    assert!(v5.sql.contains("GPU_DATA_ARCHIVE"));
  }

  #[test]
  fn migration_v6_adds_storage_smart_tables() {
    let migrations = get_migrations();
    let v6 = migrations
      .iter()
      .find(|m| m.version == 6)
      .expect("Version 6 up migration must exist");
    assert!(v6.sql.contains("CREATE TABLE storage_devices"));
    assert!(
      v6.sql
        .contains("CREATE TABLE storage_smart_daily_snapshots")
    );
    assert!(v6.sql.contains("UNIQUE(device_id, date)"));
  }

  #[test]
  fn migration_v7_renames_storage_health_records_table() {
    let migrations = get_migrations();
    let v7 = migrations
      .iter()
      .find(|m| m.version == 7)
      .expect("Version 7 up migration must exist");
    assert!(v7.sql.contains("ALTER TABLE storage_smart_daily_snapshots"));
    assert!(v7.sql.contains("RENAME TO storage_health_daily_records"));
  }

  #[test]
  fn migration_v8_adds_process_stats_timestamp_index() {
    let migrations = get_migrations();
    let v8 = migrations
      .iter()
      .find(|m| m.version == 8)
      .expect("Version 8 up migration must exist");
    assert!(v8.sql.contains("CREATE INDEX IF NOT EXISTS"));
    assert!(v8.sql.contains("idx_process_stats_timestamp"));
    assert!(v8.sql.contains("PROCESS_STATS(timestamp)"));
  }

  #[test]
  fn migration_v9_adds_cpu_temperature_archive_columns() {
    let migrations = get_migrations();
    let v9 = migrations
      .iter()
      .find(|m| m.version == 9)
      .expect("Version 9 up migration must exist");
    assert!(v9.sql.contains("cpu_temperature_avg REAL"));
    assert!(v9.sql.contains("cpu_temperature_max REAL"));
    assert!(v9.sql.contains("cpu_temperature_min REAL"));
    assert!(v9.sql.contains("DATA_ARCHIVE"));
  }

  #[test]
  fn migration_v10_adds_power_archive_columns() {
    let migration = get_migrations()
      .into_iter()
      .find(|migration| migration.version == 10)
      .expect("Version 10 up migration must exist");
    for component in ["cpu", "gpu", "ane", "package"] {
      for stats in ["avg", "max", "min"] {
        assert!(
          migration
            .sql
            .contains(&format!("{component}_power_{stats} REAL"))
        );
      }
    }
  }

  #[test]
  fn migration_v11_creates_cooling_daily_summary_table() {
    let migrations = get_migrations();
    let v11 = migrations
      .iter()
      .find(|m| m.version == 11)
      .expect("Version 11 up migration must exist");
    assert!(v11.sql.contains("CREATE TABLE cooling_daily_summary"));
    assert!(v11.sql.contains("date TEXT PRIMARY KEY"));
    for band in ["idle", "low", "mid", "high"] {
      assert!(
        v11
          .sql
          .contains(&format!("{band}_cpu_temperature_avg REAL"))
      );
      assert!(
        v11
          .sql
          .contains(&format!("{band}_cpu_temperature_max REAL"))
      );
      assert!(
        v11
          .sql
          .contains(&format!("{band}_cpu_temperature_min REAL"))
      );
      assert!(
        v11
          .sql
          .contains(&format!("{band}_sample_minutes INTEGER NOT NULL DEFAULT 0"))
      );
    }
    assert!(v11.sql.contains("coverage_minutes INTEGER NOT NULL"));
  }

  #[test]
  fn migration_v12_creates_the_single_row_cooling_baseline_table() {
    let migrations = get_migrations();
    let v12 = migrations
      .iter()
      .find(|m| m.version == 12)
      .expect("Version 12 up migration must exist");
    assert!(v12.sql.contains("CREATE TABLE cooling_baseline"));
    // The established baseline is a single row. The CHECK constraint is
    // what makes the insert idempotent: a second establishment can never
    // add a competing row, so the value cannot drift once pinned.
    assert!(v12.sql.contains("id INTEGER PRIMARY KEY CHECK (id = 1)"));
    assert!(v12.sql.contains("window_start_date TEXT NOT NULL"));
    assert!(v12.sql.contains("window_end_date TEXT NOT NULL"));
    assert!(v12.sql.contains("idle_temperature_avg REAL NOT NULL"));
    assert!(v12.sql.contains("sample_minutes INTEGER NOT NULL"));
    assert!(v12.sql.contains("established_at TEXT NOT NULL"));
  }

  #[test]
  fn migration_v13_creates_cooling_hourly_summary_table() {
    let migrations = get_migrations();
    let v13 = migrations
      .iter()
      .find(|m| m.version == 13)
      .expect("Version 13 up migration must exist");
    assert!(v13.sql.contains("CREATE TABLE cooling_hourly_summary"));
    // The key is the local wall-clock hour string, so it stays
    // prefix-comparable with `cooling_daily_summary.date`.
    assert!(v13.sql.contains("hour_start TEXT PRIMARY KEY"));
    assert!(v13.sql.contains("cpu_usage_avg REAL"));
    assert!(v13.sql.contains("cpu_temperature_avg REAL"));
    assert!(v13.sql.contains("sample_minutes INTEGER NOT NULL"));
  }

  #[test]
  fn migration_v14_adds_cooling_daily_summary_power_columns() {
    let migrations = get_migrations();
    let v14 = migrations
      .iter()
      .find(|m| m.version == 14)
      .expect("Version 14 up migration must exist");
    assert!(v14.sql.contains("ALTER TABLE cooling_daily_summary"));
    for stats in ["avg", "max", "min"] {
      assert!(v14.sql.contains(&format!("cpu_power_{stats} REAL")));
    }
    // Existing rows predate power collection, so the counter must default
    // rather than be NOT NULL without one.
    assert!(
      v14
        .sql
        .contains("power_sample_minutes INTEGER NOT NULL DEFAULT 0")
    );
  }

  #[test]
  fn migration_v15_creates_the_row_per_source_ambient_archive_table() {
    let migrations = get_migrations();
    let v15 = migrations
      .iter()
      .find(|m| m.version == 15)
      .expect("Version 15 up migration must exist");
    assert!(v15.sql.contains("CREATE TABLE AMBIENT_ARCHIVE"));
    // `source` identifies the row rather than being one column per
    // sensor, so several ambient sources can share one minute.
    assert!(v15.sql.contains("source TEXT NOT NULL"));
    // A row exists only when a fresh reading backs it, so the temperature
    // can never be a placeholder.
    assert!(v15.sql.contains("temperature REAL NOT NULL"));
    assert!(v15.sql.contains("humidity REAL"));
    assert!(v15.sql.contains("timestamp DATETIME NOT NULL"));
    assert!(v15.sql.contains("idx_ambient_archive_timestamp"));
  }

  #[test]
  fn migration_v16_adds_cooling_daily_summary_ambient_delta_columns() {
    let migrations = get_migrations();
    let v16 = migrations
      .iter()
      .find(|m| m.version == 16)
      .expect("Version 16 up migration must exist");
    assert!(v16.sql.contains("ALTER TABLE cooling_daily_summary"));
    for band in ["idle", "low", "mid", "high"] {
      for stats in ["avg", "max", "min"] {
        assert!(
          v16
            .sql
            .contains(&format!("{band}_delta_temperature_{stats} REAL"))
        );
      }
      // Rows written before ambient collection existed must read back as
      // "no paired minutes" rather than failing a NOT NULL constraint.
      assert!(v16.sql.contains(&format!(
        "{band}_delta_sample_minutes INTEGER NOT NULL DEFAULT 0"
      )));
    }
    assert!(
      v16
        .sql
        .contains("ambient_coverage_minutes INTEGER NOT NULL DEFAULT 0")
    );
  }

  #[test]
  fn migration_v17_creates_the_fan_archive_table() {
    let migrations = get_migrations();
    let v17 = migrations
      .iter()
      .find(|m| m.version == 17)
      .expect("Version 17 up migration must exist");
    assert!(v17.sql.contains("CREATE TABLE FAN_ARCHIVE"));
    // Row-per-fan: the identifier is a column, not one column per fan.
    assert!(v17.sql.contains("source TEXT NOT NULL"));
    // NOT NULL because a row only exists for a reading that was taken -
    // an Inactive Fan Reading is a real 0, and an absent one has no row.
    assert!(v17.sql.contains("rpm INTEGER NOT NULL"));
    assert!(v17.sql.contains("timestamp DATETIME NOT NULL"));
    assert!(v17.sql.contains("idx_fan_archive_timestamp"));
  }

  #[test]
  fn migration_v18_creates_the_cooling_fan_daily_summary_table() {
    let migrations = get_migrations();
    let v18 = migrations
      .iter()
      .find(|m| m.version == 18)
      .expect("Version 18 up migration must exist");
    assert!(v18.sql.contains("CREATE TABLE cooling_fan_daily_summary"));
    // The composite key is what makes a day carry one row per fan rather
    // than one row with a fixed fan column set.
    assert!(v18.sql.contains("PRIMARY KEY (date, source)"));
    assert!(v18.sql.contains("rpm_avg REAL NOT NULL"));
    assert!(v18.sql.contains("rpm_max INTEGER NOT NULL"));
    assert!(v18.sql.contains("rpm_min INTEGER NOT NULL"));
    assert!(v18.sql.contains("sample_minutes INTEGER NOT NULL"));
  }

  #[test]
  fn migration_v19_indexes_the_data_archive_timestamp() {
    let migrations = get_migrations();
    let v19 = migrations
      .iter()
      .find(|m| m.version == 19)
      .expect("Version 19 up migration must exist");
    assert!(v19.sql.contains("CREATE INDEX IF NOT EXISTS"));
    assert!(v19.sql.contains("idx_data_archive_timestamp"));
    assert!(v19.sql.contains("DATA_ARCHIVE(timestamp)"));
  }

  #[test]
  fn migration_v20_creates_the_single_row_cooling_delta_baseline_table() {
    let migrations = get_migrations();
    let v20 = migrations
      .iter()
      .find(|m| m.version == 20)
      .expect("Version 20 up migration must exist");
    assert!(v20.sql.contains("CREATE TABLE cooling_delta_baseline"));
    // The CHECK constraint is what makes the pin write-once, so the ΔT
    // baseline cannot drift once established - same as v12.
    assert!(v20.sql.contains("id INTEGER PRIMARY KEY CHECK (id = 1)"));
    assert!(v20.sql.contains("window_start_date TEXT NOT NULL"));
    assert!(v20.sql.contains("window_end_date TEXT NOT NULL"));
    assert!(v20.sql.contains("delta_temperature_avg REAL NOT NULL"));
    assert!(v20.sql.contains("sample_minutes INTEGER NOT NULL"));
    assert!(v20.sql.contains("established_at TEXT NOT NULL"));
  }

  #[test]
  fn the_delta_baseline_is_a_separate_table_from_the_absolute_baseline() {
    // The two must stay separate write-once rows: they establish at
    // different times, and an UPDATE-based pin is a weaker rule than an
    // insert-once one.
    let migrations = get_migrations();
    let v20 = migrations.iter().find(|m| m.version == 20).unwrap();
    assert!(
      !v20.sql.contains("ALTER TABLE cooling_baseline"),
      "the ΔT baseline must not be bolted onto the absolute baseline's row"
    );
  }

  #[test]
  fn migration_v21_creates_the_row_per_source_thermal_delta_table() {
    let migrations = get_migrations();
    let v21 = migrations
      .iter()
      .find(|m| m.version == 21)
      .expect("Version 21 up migration must exist");
    assert!(
      v21
        .sql
        .contains("CREATE TABLE cooling_thermal_delta_daily_summary")
    );
    // The composite key is what makes a day carry one row per ambient
    // source rather than one source-blind row, so a sensor change can
    // never blend two placements into one ΔT.
    assert!(v21.sql.contains("PRIMARY KEY (date, source)"));
    assert!(v21.sql.contains("coverage_minutes INTEGER NOT NULL"));
    for band in ["idle", "low", "mid", "high"] {
      for stats in ["avg", "max", "min"] {
        assert!(
          v21
            .sql
            .contains(&format!("{band}_delta_temperature_{stats} REAL"))
        );
      }
      assert!(v21.sql.contains(&format!(
        "{band}_delta_sample_minutes INTEGER NOT NULL DEFAULT 0"
      )));
      // The source-blind v16 columns leave `cooling_daily_summary`.
      assert!(v21.sql.contains(&format!(
        "ALTER TABLE cooling_daily_summary DROP COLUMN {band}_delta_sample_minutes"
      )));
    }
    assert!(v21.sql.contains(
      "ALTER TABLE cooling_daily_summary DROP COLUMN ambient_coverage_minutes"
    ));
  }

  #[test]
  fn migration_v22_records_the_delta_baselines_source() {
    let migrations = get_migrations();
    let v22 = migrations
      .iter()
      .find(|m| m.version == 22)
      .expect("Version 22 up migration must exist");
    assert!(v22.sql.contains("CREATE TABLE cooling_delta_baseline"));
    assert!(v22.sql.contains("source TEXT NOT NULL"));
    // Still write-once: the source is a column on the same single row.
    assert!(v22.sql.contains("id INTEGER PRIMARY KEY CHECK (id = 1)"));
  }

  #[test]
  fn migration_v23_creates_the_row_per_source_and_band_covariate_tables() {
    let migrations = get_migrations();
    let v23 = migrations
      .iter()
      .find(|m| m.version == 23)
      .expect("Version 23 up migration must exist");
    assert!(
      v23
        .sql
        .contains("CREATE TABLE cooling_covariate_daily_summary")
    );
    assert!(
      v23
        .sql
        .contains("CREATE TABLE cooling_fan_covariate_daily_summary")
    );
    // The ambient source and the band are part of both keys, so a sensor
    // change can never blend two placements into one fit.
    assert!(v23.sql.contains("PRIMARY KEY (date, source, band)"));
    assert!(
      v23
        .sql
        .contains("PRIMARY KEY (date, source, fan_source, band)")
    );
    // The six sums of a least-squares fit, per table, with `n` as the
    // presence flag.
    for prefix in ["power_fit", "fit"] {
      assert!(
        v23
          .sql
          .contains(&format!("{prefix}_n INTEGER NOT NULL DEFAULT 0"))
      );
      for sum in ["x", "y", "xy", "xx", "yy"] {
        assert!(
          v23
            .sql
            .contains(&format!("{prefix}_sum_{sum} REAL NOT NULL DEFAULT 0"))
        );
      }
    }
    // Readings a day never carried read back absent, never zero.
    assert!(v23.sql.contains("delta_temperature_median REAL,"));
    assert!(v23.sql.contains("cpu_power_median REAL,"));
  }

  #[test]
  fn migration_v25_indexes_the_gpu_data_archive_timestamp() {
    let migrations = get_migrations();
    let v25 = migrations
      .iter()
      .find(|m| m.version == 25)
      .expect("Version 25 up migration must exist");
    assert!(v25.sql.contains("CREATE INDEX IF NOT EXISTS"));
    assert!(v25.sql.contains("idx_gpu_data_archive_timestamp"));
    assert!(v25.sql.contains("GPU_DATA_ARCHIVE(timestamp)"));
  }

  #[test]
  fn max_migration_version() {
    assert_eq!(get_max_migration_version(), 26);
  }

  #[test]
  fn migration_count() {
    let migrations = get_migrations();
    // 16 was reserved while the ambient delta columns were in flight and
    // is now filled, so 1..=26 happens to be contiguous. The assertion
    // below still only requires unique and ascending - see it for why
    // contiguity is not something to depend on.
    assert_eq!(migrations.len(), 26);
  }

  #[test]
  fn migration_up_versions_are_unique_and_strictly_ascending() {
    // Strictly ascending and unique, deliberately *not* contiguous.
    //
    // The runner applies migrations in ascending version order and records
    // each applied version, so a gap costs nothing. Contiguity, on the
    // other hand, cannot survive parallel branches: a version reserved by
    // an in-flight PR has to stay claimed until that PR lands, and forcing
    // the numbers closed would mean two branches silently picking the same
    // version - which the checksum in `_sqlx_migrations` would only catch
    // on a user's machine, after both had shipped.
    //
    // Uniqueness and ordering are what actually protect the upgrade path,
    // and both are still asserted here.
    let versions: Vec<i64> = get_migrations().iter().map(|m| m.version).collect();

    assert!(
      versions.windows(2).all(|pair| pair[0] < pair[1]),
      "migrations must be declared in strictly ascending version order: {versions:?}"
    );
    assert!(
      versions.iter().all(|&version| version >= 1),
      "migration versions start at 1: {versions:?}"
    );
  }

  /// Regression for the reported `no such table: storage_devices` insert
  /// failure: applying the exact migration set the app ships must create the
  /// storage-health tables and let the previously-failing insert succeed.
  /// Guards against the migrations silently never running again.
  #[tokio::test]
  async fn shipped_migrations_create_storage_tables_and_allow_insert() {
    use hardviz_persistence::database::migrate;
    use sqlx::sqlite::SqlitePool;

    // A file-backed (not `:memory:`) throwaway DB so every pooled connection
    // shares the same schema the migrator just created.
    let file = tempfile::NamedTempFile::new().unwrap();
    let url = format!("sqlite:{}", file.path().to_string_lossy());
    let pool = SqlitePool::connect(&url).await.unwrap();

    migrate::run_on_pool(&pool, get_migrations())
      .await
      .expect("the shipped migration set must apply cleanly");

    for table in ["storage_devices", "storage_health_daily_records"] {
      let exists: (i64,) = sqlx::query_as(
        "SELECT COUNT(1) FROM sqlite_master WHERE type = 'table' AND name = $1",
      )
      .bind(table)
      .fetch_one(&pool)
      .await
      .unwrap();
      assert_eq!(exists.0, 1, "table `{table}` must exist after migrations");
    }

    let cpu_temperature_columns: (i64,) = sqlx::query_as(
      "SELECT COUNT(*)
       FROM pragma_table_info('DATA_ARCHIVE')
       WHERE name IN (
         'cpu_temperature_avg',
         'cpu_temperature_max',
         'cpu_temperature_min'
       )",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(cpu_temperature_columns.0, 3);

    let power_columns: (i64,) = sqlx::query_as(
      "SELECT COUNT(*) FROM pragma_table_info('DATA_ARCHIVE')
       WHERE name IN (
         'cpu_power_avg', 'cpu_power_max', 'cpu_power_min',
         'gpu_power_avg', 'gpu_power_max', 'gpu_power_min',
         'ane_power_avg', 'ane_power_max', 'ane_power_min',
         'package_power_avg', 'package_power_max', 'package_power_min'
       )",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(power_columns.0, 12);

    sqlx::query(
      "INSERT INTO DATA_ARCHIVE (
         cpu_avg,
         cpu_max,
         cpu_min,
         ram_avg,
         ram_max,
         ram_min,
         cpu_temperature_avg,
         cpu_temperature_max,
         cpu_temperature_min,
         cpu_power_avg, cpu_power_max, cpu_power_min,
         gpu_power_avg, gpu_power_max, gpu_power_min,
         ane_power_avg, ane_power_max, ane_power_min,
         package_power_avg, package_power_max, package_power_min,
         timestamp
       ) VALUES (
         25, 50, 10, 40, 45, 35, 52.5, 61, 44,
         8, 12, 4, 5, 9, 2, 1, 2, 0.5, 14, 20, 8,
         '2026-06-21T00:00:00Z'
       )",
    )
    .execute(&pool)
    .await
    .expect("insert with temperature and power archive columns must succeed");

    // The exact statement shape that used to fail now succeeds.
    sqlx::query(
      "INSERT INTO storage_devices (id, display_name, first_seen_at, last_seen_at) \
       VALUES ('disk-x', 'Disk X', '2026-06-21T00:00:00Z', '2026-06-21T00:00:00Z')",
    )
    .execute(&pool)
    .await
    .expect("insert into storage_devices must succeed after migrations");
  }

  /// Regression guard for the cooling daily rollup (#2015): the shipped
  /// migration set must create `cooling_daily_summary` with one row per
  /// local day and let a full 4-band insert succeed.
  #[tokio::test]
  async fn shipped_migrations_create_cooling_daily_summary_table_and_allow_insert() {
    use hardviz_persistence::database::migrate;
    use sqlx::sqlite::SqlitePool;

    let file = tempfile::NamedTempFile::new().unwrap();
    let url = format!("sqlite:{}", file.path().to_string_lossy());
    let pool = SqlitePool::connect(&url).await.unwrap();

    migrate::run_on_pool(&pool, get_migrations())
      .await
      .expect("the shipped migration set must apply cleanly");

    let exists: (i64,) = sqlx::query_as(
      "SELECT COUNT(1) FROM sqlite_master WHERE type = 'table' AND name = 'cooling_daily_summary'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
      exists.0, 1,
      "table `cooling_daily_summary` must exist after migrations"
    );

    sqlx::query(
      "INSERT INTO cooling_daily_summary (
         date,
         idle_cpu_temperature_avg, idle_cpu_temperature_max, idle_cpu_temperature_min, idle_sample_minutes,
         low_cpu_temperature_avg, low_cpu_temperature_max, low_cpu_temperature_min, low_sample_minutes,
         mid_cpu_temperature_avg, mid_cpu_temperature_max, mid_cpu_temperature_min, mid_sample_minutes,
         high_cpu_temperature_avg, high_cpu_temperature_max, high_cpu_temperature_min, high_sample_minutes,
         coverage_minutes
       ) VALUES (
         '2026-06-21',
         35.0, 40.0, 30.0, 600,
         45.0, 50.0, 40.0, 300,
         NULL, NULL, NULL, 0,
         70.0, 80.0, 60.0, 120,
         1020
       )",
    )
    .execute(&pool)
    .await
    .expect("insert into cooling_daily_summary must succeed after migrations");

    // `date` is the primary key: a second row for the same local day must
    // be rejected rather than silently duplicating the day.
    let duplicate = sqlx::query(
      "INSERT INTO cooling_daily_summary (date, coverage_minutes) VALUES ('2026-06-21', 1)",
    )
    .execute(&pool)
    .await;
    assert!(
      duplicate.is_err(),
      "date must be a primary key: one row per local day"
    );

    // A day written before #2021 (no power columns supplied) must read
    // back as absent power rather than 0 W.
    let power: (Option<f64>, i64) = sqlx::query_as(
      "SELECT cpu_power_avg, power_sample_minutes
       FROM cooling_daily_summary WHERE date = '2026-06-21'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(power, (None, 0));

    sqlx::query(
      "INSERT INTO cooling_daily_summary (
         date, coverage_minutes,
         cpu_power_avg, cpu_power_max, cpu_power_min, power_sample_minutes
       ) VALUES ('2026-06-22', 1440, 18.5, 42.0, 4.5, 1300)",
    )
    .execute(&pool)
    .await
    .expect("insert with the power columns must succeed after migrations");
  }

  /// The ambient archive (#2043) is row-per-source: the shipped migration
  /// set must let two ambient sources share one minute, accept a
  /// temperature-only sensor, and reject a row with no temperature.
  #[tokio::test]
  async fn shipped_migrations_create_ambient_archive_and_allow_row_per_source_insert() {
    use hardviz_persistence::database::migrate;
    use sqlx::sqlite::SqlitePool;

    let file = tempfile::NamedTempFile::new().unwrap();
    let url = format!("sqlite:{}", file.path().to_string_lossy());
    let pool = SqlitePool::connect(&url).await.unwrap();

    migrate::run_on_pool(&pool, get_migrations())
      .await
      .expect("the shipped migration set must apply cleanly");

    sqlx::query(
      "INSERT INTO AMBIENT_ARCHIVE (source, temperature, humidity, timestamp) VALUES
         ('Living Room', 24.5, 48.0, '2026-08-30T12:00:00Z'),
         ('Desk', 26.0, NULL, '2026-08-30T12:00:00Z')",
    )
    .execute(&pool)
    .await
    .expect("two ambient sources must be able to share one archive minute");

    let rows: Vec<(String, f64, Option<f64>)> = sqlx::query_as(
      "SELECT source, temperature, humidity FROM AMBIENT_ARCHIVE ORDER BY source",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
      rows,
      vec![
        ("Desk".to_string(), 26.0, None),
        ("Living Room".to_string(), 24.5, Some(48.0)),
      ]
    );

    let without_temperature = sqlx::query(
      "INSERT INTO AMBIENT_ARCHIVE (source, temperature, timestamp)
       VALUES ('Broken', NULL, '2026-08-30T12:01:00Z')",
    )
    .execute(&pool)
    .await;
    assert!(
      without_temperature.is_err(),
      "a minute without a usable ambient reading must have no row at all"
    );
  }

  /// The Thermal Delta rollup (#2045) is row-per-source (#2062): the
  /// shipped migration set must let two ambient sources share one day in
  /// `cooling_thermal_delta_daily_summary`, reject a second row for the
  /// same `(date, source)`, read a band with no paired minute back as
  /// absent rather than 0 K, and leave `cooling_daily_summary` without
  /// the source-blind v16 columns.
  #[tokio::test]
  async fn shipped_migrations_create_the_row_per_source_thermal_delta_table() {
    use hardviz_persistence::database::migrate;
    use sqlx::sqlite::SqlitePool;

    let file = tempfile::NamedTempFile::new().unwrap();
    let url = format!("sqlite:{}", file.path().to_string_lossy());
    let pool = SqlitePool::connect(&url).await.unwrap();

    migrate::run_on_pool(&pool, get_migrations())
      .await
      .expect("the shipped migration set must apply cleanly");

    sqlx::query(
      "INSERT INTO cooling_thermal_delta_daily_summary (
         date, source, coverage_minutes,
         idle_delta_temperature_avg, idle_delta_temperature_max,
         idle_delta_temperature_min, idle_delta_sample_minutes
       ) VALUES
         ('2026-08-30', 'Living Room', 720, 12.0, 14.0, 10.0, 500),
         ('2026-08-30', 'Desk', 300, 15.0, 16.0, 14.0, 200)",
    )
    .execute(&pool)
    .await
    .expect("two ambient sources must be able to share one summarized day");

    let duplicate = sqlx::query(
      "INSERT INTO cooling_thermal_delta_daily_summary (date, source, coverage_minutes)
       VALUES ('2026-08-30', 'Desk', 1)",
    )
    .execute(&pool)
    .await;
    assert!(
      duplicate.is_err(),
      "(date, source) must be the primary key: one row per source per day"
    );

    type ThermalDeltaRow = (String, Option<f64>, i64, Option<f64>, i64);
    let rows: Vec<ThermalDeltaRow> = sqlx::query_as(
      "SELECT source, idle_delta_temperature_avg, idle_delta_sample_minutes,
              high_delta_temperature_avg, high_delta_sample_minutes
       FROM cooling_thermal_delta_daily_summary ORDER BY source",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
      rows,
      vec![
        ("Desk".to_string(), Some(15.0), 200, None, 0),
        ("Living Room".to_string(), Some(12.0), 500, None, 0),
      ]
    );

    let dropped_columns: (i64,) = sqlx::query_as(
      "SELECT COUNT(*) FROM pragma_table_info('cooling_daily_summary')
       WHERE name LIKE '%_delta_%' OR name = 'ambient_coverage_minutes'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
      dropped_columns.0, 0,
      "the source-blind ΔT columns must be gone from cooling_daily_summary"
    );
    // ...while the columns the daily rollup still writes are intact.
    sqlx::query(
      "INSERT INTO cooling_daily_summary (
         date, coverage_minutes, idle_cpu_temperature_avg, idle_sample_minutes,
         cpu_power_avg, cpu_power_max, cpu_power_min, power_sample_minutes
       ) VALUES ('2026-08-30', 1440, 35.0, 600, 18.5, 42.0, 4.5, 1300)",
    )
    .execute(&pool)
    .await
    .expect("the daily rollup's own columns must survive the drop");
  }

  /// The pinned ΔT baseline names the ambient source it was established
  /// from (#2062), and stays a single write-once row.
  #[tokio::test]
  async fn shipped_migrations_pin_the_delta_baseline_with_its_source() {
    use hardviz_persistence::database::migrate;
    use sqlx::sqlite::SqlitePool;

    let file = tempfile::NamedTempFile::new().unwrap();
    let url = format!("sqlite:{}", file.path().to_string_lossy());
    let pool = SqlitePool::connect(&url).await.unwrap();

    migrate::run_on_pool(&pool, get_migrations())
      .await
      .expect("the shipped migration set must apply cleanly");

    let without_source = sqlx::query(
      "INSERT INTO cooling_delta_baseline
         (id, window_start_date, window_end_date, delta_temperature_avg, sample_minutes, established_at)
       VALUES (1, '2026-08-01', '2026-08-07', 12.0, 210, '2026-08-08T00:00:00Z')",
    )
    .execute(&pool)
    .await;
    assert!(
      without_source.is_err(),
      "a ΔT baseline that cannot say which sensor it came from must not pin"
    );

    sqlx::query(
      "INSERT INTO cooling_delta_baseline
         (id, source, window_start_date, window_end_date, delta_temperature_avg, sample_minutes, established_at)
       VALUES (1, 'Living Room', '2026-08-01', '2026-08-07', 12.0, 210, '2026-08-08T00:00:00Z')",
    )
    .execute(&pool)
    .await
    .expect("pinning with a source must succeed after migrations");

    let second_row = sqlx::query(
      "INSERT INTO cooling_delta_baseline
         (id, source, window_start_date, window_end_date, delta_temperature_avg, sample_minutes, established_at)
       VALUES (2, 'Desk', '2026-09-01', '2026-09-07', 15.0, 210, '2026-09-08T00:00:00Z')",
    )
    .execute(&pool)
    .await;
    assert!(
      second_row.is_err(),
      "the CHECK (id = 1) rule must survive the recreation"
    );
  }

  /// The co-variate tables (#2068) accept one row per ambient source and
  /// band per day, and per fan beside each, refuse a second row for the
  /// same key, and read a reading the day never carried back as absent.
  #[tokio::test]
  async fn shipped_migrations_create_the_row_per_source_and_band_covariate_tables() {
    use hardviz_persistence::database::migrate;
    use sqlx::sqlite::SqlitePool;

    let file = tempfile::NamedTempFile::new().unwrap();
    let url = format!("sqlite:{}", file.path().to_string_lossy());
    let pool = SqlitePool::connect(&url).await.unwrap();

    migrate::run_on_pool(&pool, get_migrations())
      .await
      .expect("the shipped migration set must apply cleanly");

    sqlx::query(
      "INSERT INTO cooling_covariate_daily_summary (
         date, source, band, sample_minutes, band_share, ambient_temperature_median,
         delta_minutes, delta_temperature_median, power_minutes, cpu_power_median,
         power_fit_n, power_fit_sum_x, power_fit_sum_y, power_fit_sum_xy, power_fit_sum_xx, power_fit_sum_yy
       ) VALUES
         ('2026-08-30', 'Living Room', 'idle', 500, 0.7, 25.0, 480, 12.0, 470, 18.5, 460, 8510.0, 5640.0, 104000.0, 160000.0, 69500.0),
         ('2026-08-30', 'Living Room', 'high', 200, 0.3, 25.5, 200, 30.0, 200, 60.0, 200, 12000.0, 6000.0, 360000.0, 720000.0, 180000.0),
         ('2026-08-30', 'Desk', 'idle', 300, 1.0, 27.0, 300, 15.0, 0, NULL, 0, 0, 0, 0, 0, 0)",
    )
    .execute(&pool)
    .await
    .expect("two ambient sources and two bands must be able to share one summarized day");

    let duplicate = sqlx::query(
      "INSERT INTO cooling_covariate_daily_summary
         (date, source, band, sample_minutes, band_share, ambient_temperature_median)
       VALUES ('2026-08-30', 'Desk', 'idle', 1, 1.0, 27.0)",
    )
    .execute(&pool)
    .await;
    assert!(
      duplicate.is_err(),
      "(date, source, band) must be the primary key: one row per source and band per day"
    );

    type CovariateRow = (String, String, Option<f64>, i64);
    let rows: Vec<CovariateRow> = sqlx::query_as(
      "SELECT source, band, cpu_power_median, power_fit_n
       FROM cooling_covariate_daily_summary ORDER BY source, band",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
      rows,
      vec![
        ("Desk".to_string(), "idle".to_string(), None, 0),
        (
          "Living Room".to_string(),
          "high".to_string(),
          Some(60.0),
          200
        ),
        (
          "Living Room".to_string(),
          "idle".to_string(),
          Some(18.5),
          460
        ),
      ]
    );

    sqlx::query(
      "INSERT INTO cooling_fan_covariate_daily_summary (
         date, source, fan_source, band, rpm_minutes, rpm_median,
         fit_n, fit_sum_x, fit_sum_y, fit_sum_xy, fit_sum_xx, fit_sum_yy
       ) VALUES
         ('2026-08-30', 'Living Room', 'Fan 1', 'idle', 480, 900.0, 480, 432000.0, 5760.0, 5184000.0, 388800000.0, 69120.0),
         ('2026-08-30', 'Living Room', 'Fan 2', 'idle', 480, 1500.0, 480, 720000.0, 5760.0, 8640000.0, 1080000000.0, 69120.0),
         ('2026-08-30', 'Desk', 'Fan 1', 'idle', 300, 900.0, 300, 270000.0, 4500.0, 4050000.0, 243000000.0, 67500.0)",
    )
    .execute(&pool)
    .await
    .expect("each fan must get its own row beside each ambient source");

    let duplicate_fan = sqlx::query(
      "INSERT INTO cooling_fan_covariate_daily_summary
         (date, source, fan_source, band, rpm_minutes, rpm_median)
       VALUES ('2026-08-30', 'Desk', 'Fan 1', 'idle', 1, 900.0)",
    )
    .execute(&pool)
    .await;
    assert!(
      duplicate_fan.is_err(),
      "(date, source, fan_source, band) must be the primary key"
    );
  }

  /// SHA-256 of each migration's `sql`, by version. `sqlx` stores a checksum of
  /// the SQL of every applied version and refuses to start on a database whose
  /// recorded checksum no longer matches, so released SQL must stay
  /// byte-identical. Append a pin with each new migration; change one only for
  /// a version that has not been released yet.
  const APPLIED_MIGRATION_SHA256: &[(i64, &str)] = &[
    (
      1,
      "b33f2c6e194df8e6a4398c809365b98e8b12bf2b545b93cbc5e51663eb9b89ec",
    ),
    (
      2,
      "5ae63f76758090b35a48247ddfc46013e3fe376a57e77d8cb7addd04964d0057",
    ),
    (
      3,
      "2167087c4a179783d288391e26834bba9fcf4be6e8a5d7569a1c02f770335074",
    ),
    (
      4,
      "6cb4fa10310ced7f8442e353c04237c2e255e614a22b18c585a736437448e4e9",
    ),
    (
      5,
      "38884e323d38f8bf8781092cbab347ad2adaf1baaa0b8bed9eb47d7408634284",
    ),
    (
      6,
      "b8808069148b5ad31335489ae981cb35077caabd4fb3616bb2ae3af1d04f34ae",
    ),
    (
      7,
      "c9d44ebbd51ae1f6b9d03d5da7ea93f3ca2f1d540c2764ceddc685ec335f8042",
    ),
    (
      8,
      "62ea7f465153e1777656ca0f1315e265bccc6d7201d15add5352c6ee3c6412d0",
    ),
    (
      9,
      "d78dc43ea317f510294b95d29cb626b3ea5b6a53f675d8af4f572df801c46834",
    ),
    (
      10,
      "2b0dd07a7a6d2ddd9de6b8109975c869bbd8b4b3be3c57ebe7bbb6faec607cc9",
    ),
    (
      11,
      "66ed27c0590298ec4a70b44303d8c3b62bca231268216876bd3c3e93ef3e82ab",
    ),
    (
      12,
      "f77201156c0ecee01b3210acb71d9bec8be2ba625aa804e7472fd56a25e2e93a",
    ),
    (
      13,
      "51bfa375b1dfee4baa1e8f5ebc9df7f67e9939113bf3de51e3f7e77f076c13b6",
    ),
    (
      14,
      "b6272e67818a6cad433e5dc3c783eedbda102cf0a2ef9271cf35a0d0a225d080",
    ),
    (
      15,
      "a444944ef3ed640a0b8a9083549676053baa62a1a451e74e1cb58b9ea2670081",
    ),
    (
      16,
      "120233ba658c84ac0cceb40b2ddb7ab2f65195e2317b3d65f3fc2122aac615f3",
    ),
    (
      17,
      "1897ac67dd241b1df3f87d7265ab9024a5d0460068f09e52d0f26c0de73c4fb9",
    ),
    (
      18,
      "0f00b58ac5f385f2422576c49ccfd58e59631143966002bb2489358465839df6",
    ),
    (
      19,
      "3a313f55560e7e7a8ad8480c01d71b3643c13994d95ffb30d577849c2cea3fda",
    ),
    (
      20,
      "8baaf02ba8157feea55f39d80a3a9c29f01a36e6941106d0e6c9efa08d2fc178",
    ),
    (
      21,
      "b2b17d24493d248665cfc4aa7c5f4a50768268baa000af53105fe0a4f5ac13aa",
    ),
    (
      22,
      "51eced0da80891b26fb0b578ef3f90066ca8ef979d8e344a2f4536ab302c44b0",
    ),
    (
      23,
      "0b8d612f4a223c00431ff82e352de4b7b3ce93447a4bc8602b0f81b8aa418c0f",
    ),
    (
      24,
      "45b05d464055c9158708075aab3ad2bd7d9767530ccf39f8b6199c7fb892f321",
    ),
    (
      25,
      "cc26282c937aeb4760f20d6151db937536682d8c9e5536122ede2c19d451be67",
    ),
    (
      26,
      "59f067955e48b27ced7bdbd1232f96277c4e385545bf08522790454ef220ab00",
    ),
  ];

  fn sql_sha256(sql: &str) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(sql.as_bytes())
      .iter()
      .map(|byte| format!("{byte:02x}"))
      .collect()
  }

  #[test]
  fn released_migration_sql_is_unchanged() {
    let actual: Vec<(i64, String)> = get_migrations()
      .iter()
      .map(|migration| (migration.version, sql_sha256(migration.sql)))
      .collect();
    let pinned: Vec<(i64, String)> = APPLIED_MIGRATION_SHA256
      .iter()
      .map(|(version, digest)| (*version, (*digest).to_owned()))
      .collect();
    assert_eq!(
      actual, pinned,
      "a migration's SQL changed or a new migration has no pin; add a new migration instead of editing a released one"
    );
  }
}
