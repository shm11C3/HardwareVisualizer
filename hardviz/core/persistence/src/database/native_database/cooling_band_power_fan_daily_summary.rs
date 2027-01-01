//! The per-band power and fan projections (#2543 slice 3) against a finalized
//! native database: `cooling_band_power_daily_summary`, keyed by
//! `(date, band)`, and `cooling_band_fan_daily_summary`, keyed by
//! `(date, band, fan_source)`.
//!
//! Native-only (ADR 0030), so there is no SQLite twin. Both tables are written
//! inside the day's rollup transaction ([`super::cooling_rollup`]), or alone by
//! the backfill of days the other projections already hold ([`persist_day`]),
//! and expire with the other cooling rollups.

use chrono::{DateTime, NaiveDate, Utc};
use duckdb::params;

use super::NativeDatabaseError;
use super::archive_sql::{
  DATA_EPOCH_MS, FAN_EPOCH_MS, date_key, local_retention_cutoff, minute_key,
  shifted_seconds_text,
};
use super::binding::required_real;
use super::runtime::{NativeCancellation, NativeDatabase, NativeTransactionContext};
use super::stored_text;
use crate::cooling_band_power_fan_rollup::{
  BandFanDailySummary, BandPowerDailySummary, BandPowerFanDaySummary,
};

const POWER_TABLE: &str = "cooling_band_power_daily_summary";
const FAN_TABLE: &str = "cooling_band_fan_daily_summary";

/// The latest day either table holds a row for: the projection's own
/// catch-up cursor.
pub async fn max_summarized_date(
  database: &NativeDatabase,
  cancellation: NativeCancellation,
) -> Result<Option<NaiveDate>, NativeDatabaseError> {
  database
    .request_read(cancellation, move |context| {
      context.check_cancelled()?;
      let latest: Option<String> = context
        .connection()
        .query_row(
          "SELECT MAX(date) FROM (
             SELECT date FROM cooling_band_power_daily_summary
             UNION ALL
             SELECT date FROM cooling_band_fan_daily_summary
           )",
          [],
          |row| row.get(0),
        )
        .map_err(|error| {
          NativeDatabaseError::duckdb(
            "read the latest summarized per-band power and fan day",
            error,
          )
        })?;
      latest
        .map(|text| stored_text::date(POWER_TABLE, "date", &text))
        .transpose()
    })
    .await
}

/// The most recent `DATA_ARCHIVE` timestamp strictly before `before` that
/// the fold can file a row from: a minute with a CPU usage reading that also
/// carries package power, or has a fan reading stamped in the same minute
/// (`cooling_band_power_fan_rollup::summarize_band_power_fan_day`).
///
/// Exactly the fold's row gate, so the backfill never chases a day it can
/// never fill: a powered minute without usage, or a fan reading with no
/// hardware minute beside it, is not evidence of a missed day. `before` is the
/// start of today, so only completed days count.
pub async fn max_classifiable_archive_timestamp_before(
  database: &NativeDatabase,
  cancellation: NativeCancellation,
  before: &DateTime<Utc>,
) -> Result<Option<DateTime<Utc>>, NativeDatabaseError> {
  let before_ms = before.timestamp_millis();
  let data_minute = minute_key(DATA_EPOCH_MS);
  let fan_minute = minute_key(FAN_EPOCH_MS);
  let lower = shifted_seconds_text(DATA_EPOCH_MS, -120_000);
  let upper = shifted_seconds_text(DATA_EPOCH_MS, 120_000);
  let sql = format!(
    "SELECT MAX(DATA_ARCHIVE.timestamp) FROM DATA_ARCHIVE
     WHERE {DATA_EPOCH_MS} < {before_ms}
       AND DATA_ARCHIVE.cpu_avg IS NOT NULL
       AND (
         DATA_ARCHIVE.cpu_power_avg IS NOT NULL
         OR EXISTS (
           SELECT 1 FROM FAN_ARCHIVE
           WHERE FAN_ARCHIVE.timestamp >= {lower}
             AND FAN_ARCHIVE.timestamp <= {upper}
             AND {fan_minute} = {data_minute}
         )
       )"
  );
  database
    .request_read(cancellation, move |context| {
      context.check_cancelled()?;
      let latest: Option<String> = context
        .connection()
        .query_row(&sql, [], |row| row.get(0))
        .map_err(|error| {
          NativeDatabaseError::duckdb(
            "read the latest archive minute with per-band power or fan evidence",
            error,
          )
        })?;
      latest
        .map(|text| stored_text::datetime("DATA_ARCHIVE", "timestamp", &text))
        .transpose()
    })
    .await
}

/// Write one day's rows of both tables, and nothing else: the backfill of
/// days the other projections already summarized. Re-rolling those days in
/// full would overwrite their summaries with whatever part of the day the
/// archive still holds.
pub async fn persist_day(
  database: &NativeDatabase,
  cancellation: NativeCancellation,
  summary: BandPowerFanDaySummary,
) -> Result<(), NativeDatabaseError> {
  database
    .request_write(cancellation, move |context| {
      context.with_transaction(|transaction| upsert_all_in(transaction, &summary))
    })
    .await
}

/// Every row of both tables, oldest first, then by stored band key (and fan).
pub async fn select_all(
  database: &NativeDatabase,
  cancellation: NativeCancellation,
) -> Result<BandPowerFanDaySummary, NativeDatabaseError> {
  database
    .request_read(cancellation, move |context| {
      context.check_cancelled()?;
      let connection = context.connection();

      let mut statement = connection
        .prepare(
          "SELECT date, band, power_avg, power_minutes
           FROM cooling_band_power_daily_summary
           ORDER BY date ASC, band ASC",
        )
        .map_err(|error| {
          NativeDatabaseError::duckdb("prepare the per-band power query", error)
        })?;
      let power_rows = statement
        .query_map([], |row| {
          Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, f64>(2)?,
            row.get::<_, i64>(3)?,
          ))
        })
        .map_err(|error| {
          NativeDatabaseError::duckdb("run the per-band power query", error)
        })?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| {
          NativeDatabaseError::duckdb("decode a per-band power row", error)
        })?;

      let mut statement = connection
        .prepare(
          "SELECT date, band, fan_source, rpm_avg, rpm_minutes
           FROM cooling_band_fan_daily_summary
           ORDER BY date ASC, band ASC, fan_source ASC",
        )
        .map_err(|error| {
          NativeDatabaseError::duckdb("prepare the per-band fan query", error)
        })?;
      let fan_rows = statement
        .query_map([], |row| {
          Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, f64>(3)?,
            row.get::<_, i64>(4)?,
          ))
        })
        .map_err(|error| {
          NativeDatabaseError::duckdb("run the per-band fan query", error)
        })?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| {
          NativeDatabaseError::duckdb("decode a per-band fan row", error)
        })?;

      Ok(BandPowerFanDaySummary {
        power: power_rows
          .into_iter()
          .map(|(date, band, power_avg, power_minutes)| {
            Ok(BandPowerDailySummary {
              date: stored_text::date(POWER_TABLE, "date", &date)?,
              band: stored_text::band(POWER_TABLE, &band)?,
              power_avg: power_avg as f32,
              power_minutes: stored_text::count(power_minutes),
            })
          })
          .collect::<Result<_, NativeDatabaseError>>()?,
        fans: fan_rows
          .into_iter()
          .map(|(date, band, fan_source, rpm_avg, rpm_minutes)| {
            Ok(BandFanDailySummary {
              date: stored_text::date(FAN_TABLE, "date", &date)?,
              band: stored_text::band(FAN_TABLE, &band)?,
              fan_source,
              rpm_avg: rpm_avg as f32,
              rpm_minutes: stored_text::count(rpm_minutes),
            })
          })
          .collect::<Result<_, NativeDatabaseError>>()?,
      })
    })
    .await
}

const UPSERT_POWER_SQL: &str = "INSERT INTO cooling_band_power_daily_summary
     (date, band, power_avg, power_minutes)
   VALUES (?, ?, ?, ?)
   ON CONFLICT (date, band) DO UPDATE SET
     power_avg = excluded.power_avg,
     power_minutes = excluded.power_minutes";

const UPSERT_FAN_SQL: &str = "INSERT INTO cooling_band_fan_daily_summary
     (date, band, fan_source, rpm_avg, rpm_minutes)
   VALUES (?, ?, ?, ?, ?)
   ON CONFLICT (date, band, fan_source) DO UPDATE SET
     rpm_avg = excluded.rpm_avg,
     rpm_minutes = excluded.rpm_minutes";

/// Upsert one day's rows of both shapes inside a caller's transaction.
pub(super) fn upsert_all_in(
  transaction: &NativeTransactionContext<'_, '_>,
  summary: &BandPowerFanDaySummary,
) -> Result<(), NativeDatabaseError> {
  if !summary.power.is_empty() {
    let mut statement =
      transaction
        .connection()
        .prepare(UPSERT_POWER_SQL)
        .map_err(|error| {
          NativeDatabaseError::duckdb("prepare a per-band power upsert", error)
        })?;
    for row in &summary.power {
      transaction.check_cancelled()?;
      statement
        .execute(params![
          date_key(row.date),
          row.band.column_key(),
          required_real(POWER_TABLE, "power_avg", f64::from(row.power_avg))?,
          i64::from(row.power_minutes),
        ])
        .map_err(|error| {
          NativeDatabaseError::duckdb("upsert a per-band power row", error)
        })?;
    }
  }
  if !summary.fans.is_empty() {
    let mut statement =
      transaction
        .connection()
        .prepare(UPSERT_FAN_SQL)
        .map_err(|error| {
          NativeDatabaseError::duckdb("prepare a per-band fan upsert", error)
        })?;
    for row in &summary.fans {
      transaction.check_cancelled()?;
      statement
        .execute(params![
          date_key(row.date),
          row.band.column_key(),
          row.fan_source.as_str(),
          required_real(FAN_TABLE, "rpm_avg", f64::from(row.rpm_avg))?,
          i64::from(row.rpm_minutes),
        ])
        .map_err(|error| {
          NativeDatabaseError::duckdb("upsert a per-band fan row", error)
        })?;
    }
  }
  Ok(())
}

/// Delete rows of both tables older than `retention_days`.
///
/// No preserved window: no pinned baseline is derived from these tables.
pub async fn delete_old_data(
  database: &NativeDatabase,
  cancellation: NativeCancellation,
  retention_days: u32,
) -> Result<(), NativeDatabaseError> {
  let cutoff = local_retention_cutoff(retention_days);
  database
    .request_write(cancellation, move |context| {
      context.with_transaction(|transaction| {
        for sql in [
          "DELETE FROM cooling_band_power_daily_summary WHERE date < ?",
          "DELETE FROM cooling_band_fan_daily_summary WHERE date < ?",
        ] {
          transaction
            .connection()
            .execute(sql, params![cutoff.as_str()])
            .map_err(|error| {
              NativeDatabaseError::duckdb(
                "delete expired per-band power and fan rows",
                error,
              )
            })?;
        }
        Ok(())
      })
    })
    .await
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::archive_data::{FanArchiveRow, HardwareArchiveRow};
  use crate::cooling_rollup::CpuLoadBand;
  use crate::database::native_database::fan_archive;
  use crate::database::native_database::{
    AuthorityPaths, NativeDatabaseOptions, NativeSchemaDefinition,
    create_empty_native_database,
  };
  use crate::database::test_database::{TestDatabase, empty_minute, steady, utc};

  /// The columns of the schema's version 6 step. The production DDL itself is
  /// exercised through dispatch in `tests/duckdb_dispatch.rs`.
  const SQL: &str = "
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
);";

  fn schema() -> NativeSchemaDefinition {
    NativeSchemaDefinition {
      version: 1,
      sql: SQL,
      tables: &[],
      native_only_tables: &[POWER_TABLE, FAN_TABLE],
      timestamp_columns: &[],
      identities: &[],
      upgrades: &[],
    }
  }

  async fn database(directory: &std::path::Path) -> NativeDatabase {
    let paths =
      AuthorityPaths::in_directory(directory, "hv-database.db", "hv-database.duckdb");
    create_empty_native_database(paths.clone(), schema())
      .await
      .unwrap();
    NativeDatabase::open(&paths.native_database, NativeDatabaseOptions::new(1))
      .await
      .unwrap()
  }

  fn day(text: &str) -> NaiveDate {
    text.parse().unwrap()
  }

  fn rows(date: &str, idle_watts: f32, cpu_fan_rpm: f32) -> BandPowerFanDaySummary {
    BandPowerFanDaySummary {
      power: vec![BandPowerDailySummary {
        date: day(date),
        band: CpuLoadBand::Idle,
        power_avg: idle_watts,
        power_minutes: 120,
      }],
      fans: vec![BandFanDailySummary {
        date: day(date),
        band: CpuLoadBand::Idle,
        fan_source: "cpu_fan".to_owned(),
        rpm_avg: cpu_fan_rpm,
        rpm_minutes: 110,
      }],
    }
  }

  /// Through the backfill's own band-only write.
  async fn write(database: &NativeDatabase, summary: BandPowerFanDaySummary) {
    persist_day(database, NativeCancellation::new(), summary)
      .await
      .unwrap();
  }

  #[tokio::test]
  async fn rows_round_trip_and_a_rerolled_day_replaces_its_rows() {
    let directory = tempfile::tempdir().unwrap();
    let database = database(directory.path()).await;
    assert_eq!(
      max_summarized_date(&database, NativeCancellation::new())
        .await
        .unwrap(),
      None
    );

    write(&database, rows("2026-10-23", 12.0, 900.0)).await;
    write(&database, rows("2026-10-24", 15.0, 950.0)).await;
    // Rolling a day up again replaces its rows rather than adding to them.
    write(&database, rows("2026-10-24", 16.5, 1000.0)).await;

    let stored = select_all(&database, NativeCancellation::new())
      .await
      .unwrap();
    let mut expected = rows("2026-10-23", 12.0, 900.0);
    let latest = rows("2026-10-24", 16.5, 1000.0);
    expected.power.extend(latest.power);
    expected.fans.extend(latest.fans);
    assert_eq!(stored, expected);
    assert_eq!(
      max_summarized_date(&database, NativeCancellation::new())
        .await
        .unwrap(),
      Some(day("2026-10-24"))
    );
  }

  #[tokio::test]
  async fn the_cursor_sees_a_day_that_only_recorded_fans() {
    let directory = tempfile::tempdir().unwrap();
    let database = database(directory.path()).await;

    write(
      &database,
      BandPowerFanDaySummary {
        power: Vec::new(),
        ..rows("2026-10-25", 0.0, 800.0)
      },
    )
    .await;

    assert_eq!(
      max_summarized_date(&database, NativeCancellation::new())
        .await
        .unwrap(),
      Some(day("2026-10-25"))
    );
  }

  /// The backfill would look for the day of any other minute on every pass,
  /// because the fold makes no row from it.
  #[tokio::test]
  async fn the_archive_cursor_sees_only_minutes_the_fold_can_file() {
    let database = TestDatabase::open().await;
    let latest = async || {
      max_classifiable_archive_timestamp_before(
        &database,
        NativeCancellation::new(),
        &utc("2026-09-02T00:00:00Z"),
      )
      .await
      .unwrap()
    };
    let fan = async |at: &str| {
      let row = FanArchiveRow {
        source: "cpu_fan".to_owned(),
        rpm: 900,
      };
      fan_archive::insert(&database, NativeCancellation::new(), vec![row], utc(at))
        .await
        .unwrap();
    };
    let without_load = HardwareArchiveRow {
      cpu_power: steady(20.0),
      ..empty_minute()
    };
    let powered = HardwareArchiveRow {
      cpu: steady(5.0),
      ..without_load.clone()
    };
    database
      .insert_minute(utc("2026-09-02T00:00:00Z"), powered.clone())
      .await;
    database
      .insert_minute(utc("2026-09-01T12:00:00Z"), without_load)
      .await;
    fan("2026-09-01T11:00:00Z").await;
    assert_eq!(latest().await, None);

    let powered_at = utc("2026-09-01T09:00:00Z");
    database.insert_minute(powered_at, powered).await;
    assert_eq!(latest().await, Some(powered_at));

    let with_fan = utc("2026-09-01T10:00:00Z");
    database.insert_idle_minute(with_fan, 40.0).await;
    assert_eq!(latest().await, Some(powered_at));
    fan("2026-09-01T10:00:30Z").await;
    assert_eq!(latest().await, Some(with_fan));
  }

  #[tokio::test]
  async fn retention_deletes_old_rows_of_both_tables() {
    let directory = tempfile::tempdir().unwrap();
    let database = database(directory.path()).await;
    let today = chrono::Local::now().date_naive();
    let old = (today - chrono::Duration::days(500))
      .format("%Y-%m-%d")
      .to_string();
    let recent = (today - chrono::Duration::days(2))
      .format("%Y-%m-%d")
      .to_string();
    write(&database, rows(&old, 10.0, 700.0)).await;
    write(&database, rows(&recent, 11.0, 750.0)).await;

    delete_old_data(&database, NativeCancellation::new(), 400)
      .await
      .unwrap();

    assert_eq!(
      select_all(&database, NativeCancellation::new())
        .await
        .unwrap(),
      rows(&recent, 11.0, 750.0)
    );
  }
}
