//! The parts of this PC as they were last reported, native-only (ADR 0030).
//!
//! `detected_hardware` keeps one row per part that can be asked for its name. A
//! row whose `previous` is set waits for the user: the rules are documented on
//! [`crate::detected_hardware`].

use chrono::NaiveDateTime;
use duckdb::{OptionalExt, params};

use super::NativeDatabaseError;
use super::runtime::{NativeCancellation, NativeDatabase};
use crate::detected_hardware::{DetectedChange, ReplacedPart, ReportedPart};
use crate::hardware_change::HardwareChangePart;

const MOMENT_FORMAT: &str = "%Y-%m-%d %H:%M";

fn moment_text(moment: NaiveDateTime) -> String {
  moment.format(MOMENT_FORMAT).to_string()
}

fn decode_error(what: &str) -> NativeDatabaseError {
  NativeDatabaseError::duckdb(
    "decode a detected hardware row",
    duckdb::Error::FromSqlConversionFailure(
      0,
      duckdb::types::Type::Text,
      format!("unreadable detected hardware {what}").into(),
    ),
  )
}

/// Store the names that are new. A name that differs from the stored one is
/// noticed at `now`, and one that returns to what it was is no change any more.
/// While a change waits, a further part only replaces the new name: the PC still
/// differs from the last known configuration since the first of them.
pub async fn observe(
  database: &NativeDatabase,
  cancellation: NativeCancellation,
  parts: Vec<ReportedPart>,
  now: NaiveDateTime,
) -> Result<(), NativeDatabaseError> {
  let now = moment_text(now);
  database
    .request_write(cancellation, move |context| {
      context.with_transaction(|transaction| {
        for part in &parts {
          transaction.check_cancelled()?;
          let key = part.part.key();
          let name = part.name.as_str();
          type Stored = (String, Option<String>, Option<String>);
          let stored: Option<Stored> = transaction
            .connection()
            .query_row(
              "SELECT name, previous, detected_at FROM detected_hardware \
               WHERE part = ?",
              params![key],
              |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()
            .map_err(|error| {
              NativeDatabaseError::duckdb("read a detected hardware row", error)
            })?;
          let (previous, detected_at) = match stored {
            Some((stored, ..)) if stored == name => continue,
            Some((_, Some(previous), _)) if previous == name => (None, None),
            Some((_, Some(previous), since)) => (Some(previous), since),
            Some((stored, None, _)) => (Some(stored), Some(now.clone())),
            None => (None, None),
          };
          transaction
            .connection()
            .execute(
              "INSERT OR REPLACE INTO detected_hardware \
               (part, name, previous, detected_at) VALUES (?, ?, ?, ?)",
              params![key, name, previous, detected_at],
            )
            .map_err(|error| {
              NativeDatabaseError::duckdb("write a detected hardware row", error)
            })?;
        }
        Ok(())
      })
    })
    .await
}

/// What waits for the user, oldest first. Parts noticed together are one change.
pub async fn list(
  database: &NativeDatabase,
  cancellation: NativeCancellation,
) -> Result<Vec<DetectedChange>, NativeDatabaseError> {
  let mut rows: Vec<(NaiveDateTime, ReplacedPart)> = database
    .request_read(cancellation, move |context| {
      let mut statement = context
        .connection()
        .prepare(
          "SELECT part, name, previous, detected_at FROM detected_hardware \
           WHERE previous IS NOT NULL",
        )
        .map_err(|error| {
          NativeDatabaseError::duckdb("prepare the detected hardware query", error)
        })?;
      let rows = statement
        .query_map([], |row| {
          Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })
        .map_err(|error| {
          NativeDatabaseError::duckdb("run the detected hardware query", error)
        })?
        .collect::<Result<Vec<(String, String, String, String)>, _>>()
        .map_err(|error| {
          NativeDatabaseError::duckdb("decode a detected hardware row", error)
        })?;
      rows
        .into_iter()
        .map(|(part, after, before, moment)| {
          let part =
            HardwareChangePart::from_key(&part).ok_or_else(|| decode_error("part"))?;
          let moment = NaiveDateTime::parse_from_str(&moment, MOMENT_FORMAT)
            .map_err(|_| decode_error("time"))?;
          let replaced = ReplacedPart {
            part,
            before,
            after,
          };
          Ok((moment, replaced))
        })
        .collect()
    })
    .await?;
  rows.sort_by_key(|(moment, replaced)| (*moment, replaced.part));
  let mut changes = Vec::<DetectedChange>::new();
  for (moment, replaced) in rows {
    match changes.last_mut().filter(|last| last.moment == moment) {
      Some(change) => change.parts.push(replaced),
      None => changes.push(DetectedChange {
        moment,
        parts: vec![replaced],
      }),
    }
  }
  Ok(changes)
}

/// The names stay, so the same parts are not noticed again.
pub async fn dismiss(
  database: &NativeDatabase,
  cancellation: NativeCancellation,
  moment: NaiveDateTime,
) -> Result<(), NativeDatabaseError> {
  let moment = moment_text(moment);
  database
    .request_write(cancellation, move |context| {
      context.with_transaction(|transaction| {
        transaction
          .connection()
          .execute(
            "UPDATE detected_hardware SET previous = NULL, detected_at = NULL \
             WHERE detected_at = ?",
            params![moment],
          )
          .map_err(|error| {
            NativeDatabaseError::duckdb("dismiss a detected hardware change", error)
          })?;
        Ok(())
      })
    })
    .await
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::database::native_database::{
    AuthorityPaths, NativeDatabaseOptions, NativeSchemaDefinition,
    create_empty_native_database,
  };
  use HardwareChangePart::{Cpu, Motherboard};

  fn schema() -> NativeSchemaDefinition {
    NativeSchemaDefinition {
      version: 1,
      sql: "CREATE TABLE detected_hardware (part VARCHAR PRIMARY KEY, \
            name VARCHAR NOT NULL, previous VARCHAR, detected_at VARCHAR)",
      tables: &[],
      native_only_tables: &["detected_hardware"],
      timestamp_columns: &[],
      identities: &[],
      upgrades: &[],
    }
  }

  fn at(text: &str) -> NaiveDateTime {
    text.parse().unwrap()
  }

  fn replaced(part: HardwareChangePart, before: &str, after: &str) -> ReplacedPart {
    ReplacedPart {
      part,
      before: before.to_owned(),
      after: after.to_owned(),
    }
  }

  #[tokio::test]
  async fn a_replaced_part_waits_until_it_is_dismissed_or_returns() {
    let directory = tempfile::tempdir().unwrap();
    let paths = AuthorityPaths::in_directory(
      directory.path(),
      "hv-database.db",
      "hv-database.duckdb",
    );
    create_empty_native_database(paths.clone(), schema())
      .await
      .unwrap();
    let database =
      NativeDatabase::open(&paths.native_database, NativeDatabaseOptions::new(1))
        .await
        .unwrap();
    let start = |time: &str, parts: &[(HardwareChangePart, &str)]| {
      let parts = parts.iter().map(|(part, name)| ReportedPart {
        part: *part,
        name: (*name).to_owned(),
      });
      observe(
        &database,
        NativeCancellation::new(),
        parts.collect(),
        at(time),
      )
    };
    let waiting = || async {
      let changes = list(&database, NativeCancellation::new()).await;
      changes.unwrap()
    };

    // The first start knows nothing to compare with.
    start("2026-12-01T09:00:00", &[(Cpu, "A"), (Motherboard, "M")])
      .await
      .unwrap();
    // A part that could not be read is not another one.
    start("2026-12-02T09:00:00", &[(Cpu, "A")]).await.unwrap();
    assert_eq!(waiting().await, []);

    // Parts replaced together are one change, which stays over the next starts.
    let new = [(Motherboard, "N"), (Cpu, "B")];
    start("2026-12-03T18:20:41", &new).await.unwrap();
    start("2026-12-04T09:00:00", &new).await.unwrap();
    let both = DetectedChange {
      moment: at("2026-12-03T18:20:00"),
      parts: vec![replaced(Cpu, "A", "B"), replaced(Motherboard, "M", "N")],
    };
    assert_eq!(waiting().await, [both]);

    // One part goes back, for example after a test.
    start("2026-12-05T09:00:00", &[(Motherboard, "M")])
      .await
      .unwrap();
    let cpu = DetectedChange {
      moment: at("2026-12-03T18:20:00"),
      parts: vec![replaced(Cpu, "A", "B")],
    };
    assert_eq!(waiting().await, std::slice::from_ref(&cpu));

    // Trying a third one meanwhile keeps the change that waits.
    start("2026-12-05T10:00:00", &[(Cpu, "C")]).await.unwrap();
    let third = DetectedChange {
      moment: cpu.moment,
      parts: vec![replaced(Cpu, "A", "C")],
    };
    assert_eq!(waiting().await, [third]);
    start("2026-12-05T11:00:00", &[(Cpu, "B")]).await.unwrap();
    assert_eq!(waiting().await, std::slice::from_ref(&cpu));

    // Dismissing one leaves the other, and it does not come back.
    start("2026-12-06T09:00:00", &[(Motherboard, "O")])
      .await
      .unwrap();
    assert_eq!(waiting().await.len(), 2);
    dismiss(&database, NativeCancellation::new(), cpu.moment)
      .await
      .unwrap();
    start("2026-12-07T09:00:00", &[(Cpu, "B"), (Motherboard, "O")])
      .await
      .unwrap();
    let board = DetectedChange {
      moment: at("2026-12-06T09:00:00"),
      parts: vec![replaced(Motherboard, "M", "O")],
    };
    assert_eq!(waiting().await, [board]);
    database.close().await.unwrap();
  }
}
