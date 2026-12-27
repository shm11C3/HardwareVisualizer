//! Where each archived process name's executable is, native-only (ADR 0030).
//!
//! `process_executables` holds the path last seen for a process name, so a
//! view of past minutes can show the icon of a program that no longer runs. It
//! describes the name, not a `PROCESS_STATS` row: ADR 0019's Process identity
//! is unchanged, and two programs that share a name share one path.

use duckdb::params;

use super::NativeDatabaseError;
use super::runtime::{NativeCancellation, NativeDatabase};
use crate::archive_data::ProcessExecutable;

/// Store each name's path, writing only the ones that changed.
pub async fn record(
  database: &NativeDatabase,
  cancellation: NativeCancellation,
  executables: Vec<ProcessExecutable>,
) -> Result<(), NativeDatabaseError> {
  database
    .request_write(cancellation, move |context| {
      context.with_transaction(|transaction| {
        let mut statement = transaction
          .connection()
          .prepare(
            "INSERT INTO process_executables (process_name, path) VALUES (?, ?) \
             ON CONFLICT (process_name) DO UPDATE SET path = excluded.path \
             WHERE process_executables.path <> excluded.path",
          )
          .map_err(|error| {
            NativeDatabaseError::duckdb("prepare the process executable write", error)
          })?;
        for executable in &executables {
          transaction.check_cancelled()?;
          statement
            .execute(params![
              executable.process_name.as_str(),
              executable.path.as_str()
            ])
            .map_err(|error| {
              NativeDatabaseError::duckdb("write a process executable row", error)
            })?;
        }
        Ok(())
      })
    })
    .await
}

/// Delete the names the archive no longer holds, so a path never outlives the
/// process records it illustrates. Run after `PROCESS_STATS` expires.
pub async fn delete_unarchived(
  database: &NativeDatabase,
  cancellation: NativeCancellation,
) -> Result<(), NativeDatabaseError> {
  database
    .request_write(cancellation, move |context| {
      context.with_transaction(|transaction| {
        transaction
          .connection()
          .execute(
            "DELETE FROM process_executables WHERE process_name NOT IN \
             (SELECT process_name FROM PROCESS_STATS)",
            [],
          )
          .map_err(|error| {
            NativeDatabaseError::duckdb("delete unarchived process executables", error)
          })?;
        Ok(())
      })
    })
    .await
}

pub async fn select_all(
  database: &NativeDatabase,
  cancellation: NativeCancellation,
) -> Result<Vec<ProcessExecutable>, NativeDatabaseError> {
  database
    .request_read(cancellation, move |context| {
      let mut statement = context
        .connection()
        .prepare(
          "SELECT process_name, path FROM process_executables ORDER BY process_name",
        )
        .map_err(|error| {
          NativeDatabaseError::duckdb("prepare the process executable query", error)
        })?;
      statement
        .query_map([], |row| {
          Ok(ProcessExecutable {
            process_name: row.get(0)?,
            path: row.get(1)?,
          })
        })
        .map_err(|error| {
          NativeDatabaseError::duckdb("run the process executable query", error)
        })?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| {
          NativeDatabaseError::duckdb("decode a process executable row", error)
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

  fn schema() -> NativeSchemaDefinition {
    NativeSchemaDefinition {
      version: 1,
      sql: "CREATE TABLE process_executables (process_name VARCHAR PRIMARY KEY, \
            path VARCHAR NOT NULL); \
            CREATE TABLE PROCESS_STATS (process_name VARCHAR NOT NULL)",
      tables: &[],
      native_only_tables: &["process_executables", "PROCESS_STATS"],
      timestamp_columns: &[],
      identities: &[],
      upgrades: &[],
    }
  }

  fn executable(process_name: &str, path: &str) -> ProcessExecutable {
    ProcessExecutable {
      process_name: process_name.to_owned(),
      path: path.to_owned(),
    }
  }

  #[tokio::test]
  async fn keeps_the_latest_path_of_each_name_until_its_records_expire() {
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
    let write = |rows| record(&database, NativeCancellation::new(), rows);

    write(vec![
      executable("game.exe", r"C:\old\game.exe"),
      executable("tool.exe", r"C:\tool.exe"),
    ])
    .await
    .unwrap();
    write(vec![
      executable("game.exe", r"D:\new\game.exe"),
      executable("tool.exe", r"C:\tool.exe"),
    ])
    .await
    .unwrap();
    assert_eq!(
      select_all(&database, NativeCancellation::new())
        .await
        .unwrap(),
      [
        executable("game.exe", r"D:\new\game.exe"),
        executable("tool.exe", r"C:\tool.exe"),
      ]
    );

    database
      .request_write(NativeCancellation::new(), |context| {
        context.with_transaction(|transaction| {
          transaction
            .connection()
            .execute("INSERT INTO PROCESS_STATS VALUES ('game.exe')", [])
            .unwrap();
          Ok(())
        })
      })
      .await
      .unwrap();
    delete_unarchived(&database, NativeCancellation::new())
      .await
      .unwrap();
    assert_eq!(
      select_all(&database, NativeCancellation::new())
        .await
        .unwrap(),
      [executable("game.exe", r"D:\new\game.exe")]
    );
    database.close().await.unwrap();
  }
}
