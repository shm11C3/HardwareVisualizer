//! The `cooling_covariate_daily_summary` and
//! `cooling_fan_covariate_daily_summary` projections against a finalized
//! native database.
//!
//! One module for both tables: they are two shapes of one
//! projection, folded from one read and written in one transaction, and
//! nothing reads one without the other. The ambient source is on every row
//! because which sensor the Thermal Delta was measured against is part of the
//! fit, so a sensor change can never blend two placements into one row.

use chrono::{DateTime, NaiveDate, Utc};
use duckdb::params;

use super::NativeDatabaseError;
use super::archive_sql::{date_key, local_retention_cutoff, preserving_delete_sql};
use super::binding::{required_real, sqlite_real_binding};
use super::cooling_thermal_delta_daily_summary::pairable_ambient_cursor;
use super::runtime::{NativeCancellation, NativeDatabase, NativeTransactionContext};
use super::stored_text;
use crate::cooling_covariate_rollup::{
  CovariateDailySummary, FanCovariateDailySummary, PairedFitStatistics,
};

const TABLE: &str = "cooling_covariate_daily_summary";
const FAN_TABLE: &str = "cooling_fan_covariate_daily_summary";

/// The hardware-side clause that makes a paired minute classifiable.
const CLASSIFIABLE_PREDICATE: &str = "AND DATA_ARCHIVE.cpu_avg IS NOT NULL";

/// `MAX(date)` - the co-variate projection's own catch-up cursor.
///
/// The fan table has no cursor of its own: a fan row needs a paired
/// classifiable minute to sit beside, so it never exists on a day the band
/// table has no row for.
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
          "SELECT MAX(date) FROM cooling_covariate_daily_summary",
          [],
          |row| row.get(0),
        )
        .map_err(|error| {
          NativeDatabaseError::duckdb("read the latest summarized co-variate day", error)
        })?;
      latest
        .map(|text| stored_text::date(TABLE, "date", &text))
        .transpose()
    })
    .await
}

/// The most recent ambient archive timestamp strictly before `before` whose
/// minute also has a `DATA_ARCHIVE` row carrying a CPU usage reading.
///
/// The ΔT cursor narrowed by one more predicate, because this rollup's row
/// gate is one step stricter: a paired minute with no usage reading has no
/// band to be filed under and yields no row here, so counting it as evidence
/// of a missed day would send the catch-up chasing a day it can never fill.
pub async fn max_classifiable_pairable_ambient_archive_timestamp_before(
  database: &NativeDatabase,
  cancellation: NativeCancellation,
  before: &DateTime<Utc>,
) -> Result<Option<DateTime<Utc>>, NativeDatabaseError> {
  pairable_ambient_cursor(
    database,
    cancellation,
    before,
    CLASSIFIABLE_PREDICATE,
    "read the latest classifiable pairable ambient stamp",
  )
  .await
}

/// Every summarized source-band-day, oldest first and grouped by source then
/// band within a day.
pub async fn select_all_covariate_daily_summaries(
  database: &NativeDatabase,
  cancellation: NativeCancellation,
) -> Result<Vec<CovariateDailySummary>, NativeDatabaseError> {
  database
    .request_read(cancellation, move |context| {
      context.check_cancelled()?;
      let mut statement = context
        .connection()
        .prepare(
          "SELECT date, source, band, sample_minutes, band_share, ambient_temperature_median,
             delta_minutes, delta_temperature_median, power_minutes, cpu_power_median,
             power_fit_n, power_fit_sum_x, power_fit_sum_y, power_fit_sum_xy, power_fit_sum_xx, power_fit_sum_yy
           FROM cooling_covariate_daily_summary
           ORDER BY date ASC, source ASC, band ASC",
        )
        .map_err(|error| {
          NativeDatabaseError::duckdb("prepare the co-variate daily summary query", error)
        })?;
      let rows = statement
        .query_map([], |row| {
          let mut fit = [0f64; 5];
          for (slot, column) in fit.iter_mut().zip([11, 12, 13, 14, 15]) {
            *slot = row.get::<_, f64>(column)?;
          }
          Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            [
              row.get::<_, i64>(3)?,
              row.get::<_, i64>(6)?,
              row.get::<_, i64>(8)?,
              row.get::<_, i64>(10)?,
            ],
            row.get::<_, f64>(4)?,
            row.get::<_, f64>(5)?,
            row.get::<_, Option<f64>>(7)?,
            row.get::<_, Option<f64>>(9)?,
            fit,
          ))
        })
        .map_err(|error| {
          NativeDatabaseError::duckdb("run the co-variate daily summary query", error)
        })?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| {
          NativeDatabaseError::duckdb("decode a co-variate daily summary row", error)
        })?;
      rows
        .into_iter()
        .map(
          |(
            date,
            source,
            band,
            counts,
            band_share,
            ambient_temperature_median,
            delta_temperature_median,
            cpu_power_median,
            fit,
          )| {
            Ok(CovariateDailySummary {
              date: stored_text::date(TABLE, "date", &date)?,
              source,
              band: stored_text::band(TABLE, &band)?,
              sample_minutes: stored_text::count(counts[0]),
              band_share: band_share as f32,
              ambient_temperature_median: ambient_temperature_median as f32,
              delta_minutes: stored_text::count(counts[1]),
              delta_temperature_median: delta_temperature_median
                .map(|value| value as f32),
              power_minutes: stored_text::count(counts[2]),
              cpu_power_median: cpu_power_median.map(|value| value as f32),
              delta_per_watt: PairedFitStatistics {
                n: stored_text::count(counts[3]),
                sum_x: fit[0],
                sum_y: fit[1],
                sum_xy: fit[2],
                sum_xx: fit[3],
                sum_yy: fit[4],
              },
            })
          },
        )
        .collect()
    })
    .await
}

/// Every summarized fan row, oldest first and grouped by source, fan and band
/// within a day.
pub async fn select_all_fan_covariate_daily_summaries(
  database: &NativeDatabase,
  cancellation: NativeCancellation,
) -> Result<Vec<FanCovariateDailySummary>, NativeDatabaseError> {
  database
    .request_read(cancellation, move |context| {
      context.check_cancelled()?;
      let mut statement = context
        .connection()
        .prepare(
          "SELECT date, source, fan_source, band, rpm_minutes, rpm_median,
             fit_n, fit_sum_x, fit_sum_y, fit_sum_xy, fit_sum_xx, fit_sum_yy
           FROM cooling_fan_covariate_daily_summary
           ORDER BY date ASC, source ASC, fan_source ASC, band ASC",
        )
        .map_err(|error| {
          NativeDatabaseError::duckdb(
            "prepare the fan co-variate daily summary query",
            error,
          )
        })?;
      let rows = statement
        .query_map([], |row| {
          let mut fit = [0f64; 5];
          for (slot, column) in fit.iter_mut().zip([7, 8, 9, 10, 11]) {
            *slot = row.get::<_, f64>(column)?;
          }
          Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, String>(3)?,
            row.get::<_, i64>(4)?,
            row.get::<_, f64>(5)?,
            row.get::<_, i64>(6)?,
            fit,
          ))
        })
        .map_err(|error| {
          NativeDatabaseError::duckdb("run the fan co-variate daily summary query", error)
        })?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| {
          NativeDatabaseError::duckdb("decode a fan co-variate daily summary row", error)
        })?;
      rows
        .into_iter()
        .map(
          |(date, source, fan_source, band, rpm_minutes, rpm_median, fit_n, fit)| {
            Ok(FanCovariateDailySummary {
              date: stored_text::date(FAN_TABLE, "date", &date)?,
              source,
              fan_source,
              band: stored_text::band(FAN_TABLE, &band)?,
              rpm_minutes: stored_text::count(rpm_minutes),
              rpm_median: rpm_median as f32,
              delta_per_rpm: PairedFitStatistics {
                n: stored_text::count(fit_n),
                sum_x: fit[0],
                sum_y: fit[1],
                sum_xy: fit[2],
                sum_xx: fit[3],
                sum_yy: fit[4],
              },
            })
          },
        )
        .collect()
    })
    .await
}

const UPSERT_SQL: &str = "INSERT INTO cooling_covariate_daily_summary (
     date, source, band, sample_minutes, band_share, ambient_temperature_median,
     delta_minutes, delta_temperature_median, power_minutes, cpu_power_median,
     power_fit_n, power_fit_sum_x, power_fit_sum_y, power_fit_sum_xy, power_fit_sum_xx, power_fit_sum_yy
   )
   VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
   ON CONFLICT (date, source, band) DO UPDATE SET
     sample_minutes = excluded.sample_minutes,
     band_share = excluded.band_share,
     ambient_temperature_median = excluded.ambient_temperature_median,
     delta_minutes = excluded.delta_minutes,
     delta_temperature_median = excluded.delta_temperature_median,
     power_minutes = excluded.power_minutes,
     cpu_power_median = excluded.cpu_power_median,
     power_fit_n = excluded.power_fit_n,
     power_fit_sum_x = excluded.power_fit_sum_x,
     power_fit_sum_y = excluded.power_fit_sum_y,
     power_fit_sum_xy = excluded.power_fit_sum_xy,
     power_fit_sum_xx = excluded.power_fit_sum_xx,
     power_fit_sum_yy = excluded.power_fit_sum_yy";

const UPSERT_FAN_SQL: &str = "INSERT INTO cooling_fan_covariate_daily_summary (
     date, source, fan_source, band, rpm_minutes, rpm_median,
     fit_n, fit_sum_x, fit_sum_y, fit_sum_xy, fit_sum_xx, fit_sum_yy
   )
   VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
   ON CONFLICT (date, source, fan_source, band) DO UPDATE SET
     rpm_minutes = excluded.rpm_minutes,
     rpm_median = excluded.rpm_median,
     fit_n = excluded.fit_n,
     fit_sum_x = excluded.fit_sum_x,
     fit_sum_y = excluded.fit_sum_y,
     fit_sum_xy = excluded.fit_sum_xy,
     fit_sum_xx = excluded.fit_sum_xx,
     fit_sum_yy = excluded.fit_sum_yy";

/// Upsert a batch of source-band-day rows inside a caller's transaction with
/// one prepared statement.
pub(super) fn upsert_all_in(
  transaction: &NativeTransactionContext<'_, '_>,
  summaries: &[CovariateDailySummary],
) -> Result<(), NativeDatabaseError> {
  if summaries.is_empty() {
    return Ok(());
  }
  let mut statement = transaction
    .connection()
    .prepare(UPSERT_SQL)
    .map_err(|error| {
      NativeDatabaseError::duckdb("prepare a co-variate daily summary upsert", error)
    })?;
  for summary in summaries {
    transaction.check_cancelled()?;
    let fit = &summary.delta_per_watt;
    statement
      .execute(params![
        date_key(summary.date),
        summary.source.as_str(),
        summary.band.column_key(),
        i64::from(summary.sample_minutes),
        required_real(TABLE, "band_share", f64::from(summary.band_share))?,
        required_real(
          TABLE,
          "ambient_temperature_median",
          f64::from(summary.ambient_temperature_median),
        )?,
        i64::from(summary.delta_minutes),
        summary
          .delta_temperature_median
          .and_then(|reading| sqlite_real_binding(f64::from(reading))),
        i64::from(summary.power_minutes),
        summary
          .cpu_power_median
          .and_then(|reading| sqlite_real_binding(f64::from(reading))),
        i64::from(fit.n),
        required_real(TABLE, "power_fit_sum_x", fit.sum_x)?,
        required_real(TABLE, "power_fit_sum_y", fit.sum_y)?,
        required_real(TABLE, "power_fit_sum_xy", fit.sum_xy)?,
        required_real(TABLE, "power_fit_sum_xx", fit.sum_xx)?,
        required_real(TABLE, "power_fit_sum_yy", fit.sum_yy)?,
      ])
      .map_err(|error| {
        NativeDatabaseError::duckdb("upsert a co-variate daily summary", error)
      })?;
  }
  Ok(())
}

/// Upsert a batch of fan co-variate rows inside a caller's transaction with
/// one prepared statement.
pub(super) fn upsert_all_fans_in(
  transaction: &NativeTransactionContext<'_, '_>,
  summaries: &[FanCovariateDailySummary],
) -> Result<(), NativeDatabaseError> {
  if summaries.is_empty() {
    return Ok(());
  }
  let mut statement =
    transaction
      .connection()
      .prepare(UPSERT_FAN_SQL)
      .map_err(|error| {
        NativeDatabaseError::duckdb(
          "prepare a fan co-variate daily summary upsert",
          error,
        )
      })?;
  for summary in summaries {
    transaction.check_cancelled()?;
    let fit = &summary.delta_per_rpm;
    statement
      .execute(params![
        date_key(summary.date),
        summary.source.as_str(),
        summary.fan_source.as_str(),
        summary.band.column_key(),
        i64::from(summary.rpm_minutes),
        required_real(FAN_TABLE, "rpm_median", f64::from(summary.rpm_median))?,
        i64::from(fit.n),
        required_real(FAN_TABLE, "fit_sum_x", fit.sum_x)?,
        required_real(FAN_TABLE, "fit_sum_y", fit.sum_y)?,
        required_real(FAN_TABLE, "fit_sum_xy", fit.sum_xy)?,
        required_real(FAN_TABLE, "fit_sum_xx", fit.sum_xx)?,
        required_real(FAN_TABLE, "fit_sum_yy", fit.sum_yy)?,
      ])
      .map_err(|error| {
        NativeDatabaseError::duckdb("upsert a fan co-variate daily summary", error)
      })?;
  }
  Ok(())
}

/// Delete rows of both tables older than `retention_days`, except those inside
/// any of `preserved_windows` - the pinned ΔT baseline's calendar window, from
/// which the co-variate comparison reads its baseline side.
///
/// Both tables go in one transaction: they are two shapes of one projection,
/// and a cutoff applied to one but not the other would leave a band row whose
/// fan rows had aged out from under it.
pub async fn delete_old_data(
  database: &NativeDatabase,
  cancellation: NativeCancellation,
  retention_days: u32,
  preserved_windows: &[(NaiveDate, NaiveDate)],
) -> Result<(), NativeDatabaseError> {
  let mut bounds = vec![local_retention_cutoff(retention_days)];
  for (start, end) in preserved_windows {
    bounds.push(date_key(*start));
    bounds.push(date_key(*end));
  }
  let statements = [TABLE, FAN_TABLE]
    .map(|table| preserving_delete_sql(table, "date", preserved_windows.len()));
  database
    .request_write(cancellation, move |context| {
      context.with_transaction(|transaction| {
        for sql in &statements {
          transaction.check_cancelled()?;
          transaction
            .connection()
            .execute(sql, duckdb::params_from_iter(bounds.iter()))
            .map_err(|error| {
              NativeDatabaseError::duckdb(
                "delete expired co-variate daily summaries",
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
  use crate::archive_data::HardwareArchiveRow;
  use crate::cooling_covariate_rollup::{CovariateDaySummary, PairedFitStatistics};
  use crate::cooling_rollup::{CpuLoadBand, DayRollup};
  use crate::database::test_database::{
    RetentionEdges, TestDatabase, day, empty_minute, steady, utc,
  };

  fn fit(n: u32) -> PairedFitStatistics {
    PairedFitStatistics {
      n,
      sum_x: 10.0 * n as f64,
      sum_y: 15.0 * n as f64,
      sum_xy: 150.0 * n as f64,
      sum_xx: 100.0 * n as f64,
      sum_yy: 225.0 * n as f64,
    }
  }

  fn summary(date: NaiveDate, source: &str, band: CpuLoadBand) -> CovariateDailySummary {
    CovariateDailySummary {
      date,
      source: source.to_owned(),
      band,
      sample_minutes: 600,
      band_share: 0.8,
      ambient_temperature_median: 25.0,
      delta_minutes: 590,
      delta_temperature_median: Some(12.0),
      power_minutes: 580,
      cpu_power_median: Some(12.5),
      delta_per_watt: fit(570),
    }
  }

  fn fan_summary(date: NaiveDate, source: &str, fan: &str) -> FanCovariateDailySummary {
    FanCovariateDailySummary {
      date,
      source: source.to_owned(),
      fan_source: fan.to_owned(),
      band: CpuLoadBand::Idle,
      rpm_minutes: 600,
      rpm_median: 950.0,
      delta_per_rpm: fit(590),
    }
  }

  async fn write(
    database: &TestDatabase,
    bands: Vec<CovariateDailySummary>,
    fans: Vec<FanCovariateDailySummary>,
  ) {
    database
      .roll_up(DayRollup {
        covariates: CovariateDaySummary { bands, fans },
        ..DayRollup::default()
      })
      .await;
  }

  async fn bands(database: &NativeDatabase) -> Vec<CovariateDailySummary> {
    select_all_covariate_daily_summaries(database, NativeCancellation::new())
      .await
      .unwrap()
  }

  async fn fans(database: &NativeDatabase) -> Vec<FanCovariateDailySummary> {
    select_all_fan_covariate_daily_summaries(database, NativeCancellation::new())
      .await
      .unwrap()
  }

  /// As the cursor of the temperature difference, except that a minute without
  /// a load has no band, so it never becomes a row.
  #[tokio::test]
  async fn the_cursor_skips_a_pair_without_a_load() {
    let database = TestDatabase::open().await;
    let latest = async || {
      max_classifiable_pairable_ambient_archive_timestamp_before(
        &database,
        NativeCancellation::new(),
        &utc("2026-08-20T00:00:00Z"),
      )
      .await
      .unwrap()
    };
    let without_load = HardwareArchiveRow {
      cpu_temperature: steady(40.0),
      ..empty_minute()
    };
    let (classifiable, unclassifiable) =
      (utc("2026-08-18T10:00:00Z"), utc("2026-08-19T10:00:00Z"));
    database.insert_idle_minute(classifiable, 40.0).await;
    database.insert_minute(unclassifiable, without_load).await;
    database
      .insert_idle_minute(utc("2026-08-20T00:00:00Z"), 40.0)
      .await;
    assert_eq!(latest().await, None);

    for at in [classifiable, unclassifiable, utc("2026-08-20T00:00:00Z")] {
      database.insert_ambient(at, "Desk", 25.0).await;
    }
    assert_eq!(latest().await, Some(classifiable));
  }

  #[tokio::test]
  async fn rows_read_back_as_written_by_date_source_and_band() {
    let database = TestDatabase::open().await;
    assert_eq!(
      max_summarized_date(&database, NativeCancellation::new())
        .await
        .unwrap(),
      None
    );
    let date = day("2026-08-15");
    // Only the room was measured: absent, never zero.
    let ambient_only = CovariateDailySummary {
      delta_minutes: 0,
      delta_temperature_median: None,
      power_minutes: 0,
      cpu_power_median: None,
      delta_per_watt: PairedFitStatistics::default(),
      ..summary(date, "Living Room", CpuLoadBand::Idle)
    };
    let in_order = vec![
      summary(day("2026-08-10"), "Desk", CpuLoadBand::Idle),
      summary(date, "Desk", CpuLoadBand::High),
      summary(date, "Desk", CpuLoadBand::Idle),
      ambient_only,
    ];
    let fans_in_order = vec![
      fan_summary(date, "Desk", "Fan 1"),
      fan_summary(date, "Desk", "Fan 2"),
      fan_summary(date, "Living Room", "Fan 1"),
    ];
    write(
      &database,
      in_order.iter().rev().cloned().collect(),
      fans_in_order.iter().rev().cloned().collect(),
    )
    .await;

    assert_eq!(bands(&database).await, in_order);
    assert_eq!(fans(&database).await, fans_in_order);
    assert_eq!(
      max_summarized_date(&database, NativeCancellation::new())
        .await
        .unwrap(),
      Some(date)
    );
  }

  #[tokio::test]
  async fn a_day_that_is_rolled_up_again_replaces_its_rows() {
    let database = TestDatabase::open().await;
    let date = day("2026-08-15");
    let mut band = summary(date, "Desk", CpuLoadBand::Idle);
    let mut fan = fan_summary(date, "Desk", "Fan 1");
    write(&database, vec![band.clone()], vec![fan.clone()]).await;
    band.delta_temperature_median = Some(20.0);
    band.delta_per_watt = fit(1200);
    fan.rpm_median = 1200.0;
    write(&database, vec![band.clone()], vec![fan.clone()]).await;

    assert_eq!(bands(&database).await, [band]);
    assert_eq!(fans(&database).await, [fan]);
  }

  #[tokio::test]
  async fn an_unknown_band_is_an_error() {
    let database = TestDatabase::open().await;
    database
      .execute(
        "INSERT INTO cooling_covariate_daily_summary \
           (date, source, band, sample_minutes, band_share, ambient_temperature_median) \
         VALUES ('2026-08-15', 'Desk', 'turbo', 1, 1.0, 25.0)",
      )
      .await;

    assert!(
      select_all_covariate_daily_summaries(&database, NativeCancellation::new())
        .await
        .is_err()
    );
  }

  #[tokio::test]
  async fn expiry_keeps_the_oldest_day_and_the_pinned_window_of_both_tables() {
    let database = TestDatabase::open().await;
    let edges = RetentionEdges::of(400);
    write(
      &database,
      edges
        .all()
        .map(|date| summary(date, "Desk", CpuLoadBand::Idle))
        .to_vec(),
      edges
        .all()
        .map(|date| fan_summary(date, "Desk", "Fan 1"))
        .to_vec(),
    )
    .await;

    delete_old_data(&database, NativeCancellation::new(), 400, &[edges.window()])
      .await
      .unwrap();

    let band_dates: Vec<_> = bands(&database).await.iter().map(|row| row.date).collect();
    let fan_dates: Vec<_> = fans(&database).await.iter().map(|row| row.date).collect();
    assert_eq!(band_dates, edges.kept());
    assert_eq!(fan_dates, edges.kept());
  }
}
