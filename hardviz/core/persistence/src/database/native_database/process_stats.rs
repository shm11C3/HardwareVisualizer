//! The Process Stats table: one row per listed process and write cycle.

use chrono::{DateTime, Duration, SecondsFormat, Utc};
use duckdb::params;

use super::NativeDatabaseError;
use super::binding::required_real;
use super::runtime::{NativeCancellation, NativeDatabase};
use crate::archive_data::ProcessStatData;
use crate::database::archive_queries::ProcessStatRecord;

const TABLE: &str = "PROCESS_STATS";

/// Render an instant the way every timestamp in the database is stored: with
/// `+00:00` rather than `Z`, and sub-second digits only when the instant has
/// them. A 1.x database that was converted holds the same spelling, because its
/// writer used the same rule.
///
/// Every timestamp comparison in this table is a byte-wise string comparison, so
/// a writer has to produce these bytes rather than an equivalent instant.
pub fn sqlite_timestamp_text(timestamp: &DateTime<Utc>) -> String {
  timestamp.to_rfc3339_opts(SecondsFormat::AutoSi, false)
}

/// Insert one write cycle's process rows, all stamped with the cycle's own
/// `timestamp`, in a single transaction.
pub async fn insert(
  database: &NativeDatabase,
  cancellation: NativeCancellation,
  processes: Vec<ProcessStatData>,
  timestamp: DateTime<Utc>,
) -> Result<(), NativeDatabaseError> {
  if processes.is_empty() {
    return Ok(());
  }
  let stamp = sqlite_timestamp_text(&timestamp);
  database
    .request_write(cancellation, move |context| {
      context.with_transaction(|transaction| {
        let connection = transaction.connection();
        let mut statement = connection
          .prepare(
            "INSERT INTO PROCESS_STATS \
             (id, pid, process_name, cpu_usage, memory_usage, execution_sec, timestamp) \
             VALUES (?, ?, ?, ?, ?, ?, ?)",
          )
          .map_err(|error| {
            NativeDatabaseError::duckdb("prepare the process stats insert", error)
          })?;
        let first_id = transaction.next_id_range(TABLE, processes.len())?;
        for (offset, process) in processes.iter().enumerate() {
          transaction.check_cancelled()?;
          let id = first_id + offset as i64;
          statement
            .execute(params![
              id,
              i64::from(process.pid),
              process.process_name.as_str(),
              required_real(TABLE, "cpu_usage", f64::from(process.cpu_usage))?,
              i64::from(process.memory_usage),
              i64::from(process.execution_sec),
              stamp.as_str()
            ])
            .map_err(|error| {
              NativeDatabaseError::duckdb("insert a process stats row", error)
            })?;
        }
        Ok(())
      })
    })
    .await
}

/// Delete rows older than the Retention Period, returning how many went.
///
/// The comparison is byte-wise on the stored text, not chronological.
pub async fn delete_old_data(
  database: &NativeDatabase,
  cancellation: NativeCancellation,
  retention_days: u32,
) -> Result<u64, NativeDatabaseError> {
  let bound =
    sqlite_timestamp_text(&(Utc::now() - Duration::days(i64::from(retention_days))));
  database
    .request_write(cancellation, move |context| {
      context.with_transaction(|transaction| {
        let deleted = transaction
          .connection()
          .execute(
            "DELETE FROM PROCESS_STATS WHERE timestamp < ?",
            params![bound.as_str()],
          )
          .map_err(|error| {
            NativeDatabaseError::duckdb("delete expired process stats rows", error)
          })?;
        Ok(deleted as u64)
      })
    })
    .await
}

/// The average of integers: the exact `i64` sum converted to binary64, divided by
/// the count converted to binary64.
///
/// DuckDB's own `AVG(BIGINT)` is not used for `memory_usage` because it divides
/// the exact sum as a `long double`, whose width depends on the platform
/// (80-bit on x86_64 Linux, 64-bit on aarch64 macOS and MSVC), so its last bit
/// differs between operating systems. Two conversions and one IEEE division give
/// the same bits everywhere.
fn integer_average(sum: i64, count: i64) -> f64 {
  sum as f64 / count as f64
}

/// What each process used between `start` and `end`.
///
/// Both bounds are inclusive and compared as text, as they are stored. A process
/// is its recorded `(pid, process_name)` (ADR 0019).
///
/// `avg_memory_usage` is rebuilt from DuckDB's exact 128-bit `SUM` and the count
/// by [`integer_average`]. A sum beyond `i64` is refused with
/// [`NativeDatabaseError::IntegerSumOverflow`] instead of losing precision
/// silently: `memory_usage` is written from an `i32`, so no archive within a
/// Retention Period reaches it.
pub async fn select_process_stats(
  database: &NativeDatabase,
  cancellation: NativeCancellation,
  start: String,
  end: String,
  order_by_cpu_desc: bool,
) -> Result<Vec<ProcessStatRecord>, NativeDatabaseError> {
  let order_by = if order_by_cpu_desc {
    " ORDER BY avg_cpu_usage DESC"
  } else {
    " ORDER BY pid, process_name"
  };
  let sql = format!(
    "SELECT
       pid,
       process_name,
       AVG(cpu_usage) AS avg_cpu_usage,
       SUM(memory_usage) AS memory_usage_sum,
       COUNT(memory_usage) AS memory_usage_count,
       MAX(execution_sec) AS total_execution_sec,
       MAX(timestamp) AS latest_timestamp
     FROM PROCESS_STATS
     WHERE timestamp BETWEEN ? AND ?
     GROUP BY pid, process_name{order_by}"
  );
  database
    .request_read(cancellation, move |context| {
      context.check_cancelled()?;
      let mut statement = context.connection().prepare(&sql).map_err(|error| {
        NativeDatabaseError::duckdb("prepare the process stats query", error)
      })?;
      let rows = statement
        .query_map(params![start.as_str(), end.as_str()], |row| {
          Ok((
            row.get::<_, i64>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, f64>(2)?,
            row.get::<_, i128>(3)?,
            row.get::<_, i64>(4)?,
            row.get::<_, i64>(5)?,
            row.get::<_, String>(6)?,
          ))
        })
        .map_err(|error| {
          NativeDatabaseError::duckdb("run the process stats query", error)
        })?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| {
          NativeDatabaseError::duckdb("decode a process stats row", error)
        })?;
      rows
        .into_iter()
        .map(
          |(
            pid,
            process_name,
            avg_cpu_usage,
            memory_sum,
            memory_count,
            total_execution_sec,
            latest_timestamp,
          )| {
            let memory_sum = i64::try_from(memory_sum).map_err(|_| {
              NativeDatabaseError::IntegerSumOverflow {
                column: "memory_usage",
                pid,
                process_name: process_name.clone(),
              }
            })?;
            Ok(ProcessStatRecord {
              pid,
              process_name,
              avg_cpu_usage,
              avg_memory_usage: integer_average(memory_sum, memory_count),
              total_execution_sec,
              latest_timestamp,
            })
          },
        )
        .collect()
    })
    .await
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::database::test_database::{TestDatabase, utc};

  #[test]
  fn an_instant_is_spelled_with_its_offset_and_only_the_digits_it_has() {
    let whole = "2026-09-01T00:00:00Z".parse::<DateTime<Utc>>().unwrap();
    assert_eq!(sqlite_timestamp_text(&whole), "2026-09-01T00:00:00+00:00");
    let millis = "2026-09-01T00:00:00.125Z".parse::<DateTime<Utc>>().unwrap();
    assert_eq!(
      sqlite_timestamp_text(&millis),
      "2026-09-01T00:00:00.125+00:00"
    );
    let micros = "2026-09-01T00:00:00.000125Z"
      .parse::<DateTime<Utc>>()
      .unwrap();
    assert_eq!(
      sqlite_timestamp_text(&micros),
      "2026-09-01T00:00:00.000125+00:00"
    );
  }

  fn process(pid: i32, process_name: &str, cpu_usage: f32) -> ProcessStatData {
    ProcessStatData {
      pid,
      process_name: process_name.to_owned(),
      cpu_usage,
      memory_usage: 4_096,
      execution_sec: 60,
    }
  }

  impl TestDatabase {
    async fn insert_processes(&self, at: DateTime<Utc>, processes: Vec<ProcessStatData>) {
      insert(self, NativeCancellation::new(), processes, at)
        .await
        .unwrap();
    }

    async fn processes(
      &self,
      start: &str,
      end: &str,
      order_by_cpu_desc: bool,
    ) -> Vec<ProcessStatRecord> {
      let (start, end) = (start.to_owned(), end.to_owned());
      select_process_stats(
        self,
        NativeCancellation::new(),
        start,
        end,
        order_by_cpu_desc,
      )
      .await
      .unwrap()
    }
  }

  const START: &str = "2026-09-01T00:00:00+00:00";
  const END: &str = "2026-09-01T00:10:00+00:00";

  #[tokio::test]
  async fn a_process_is_averaged_over_its_minutes() {
    let database = TestDatabase::open().await;
    let first = process(7, "renderer", 12.5);
    let second = ProcessStatData {
      memory_usage: 4_097,
      execution_sec: 120,
      ..process(7, "renderer", 37.5)
    };
    database.insert_processes(utc(START), vec![first]).await;
    database
      .insert_processes(utc("2026-09-01T00:01:00.125Z"), vec![second])
      .await;

    let found = database.processes(START, END, false).await;

    assert_eq!(found.len(), 1);
    assert_eq!(
      (found[0].pid, found[0].process_name.as_str()),
      (7, "renderer")
    );
    assert_eq!(found[0].avg_cpu_usage, 25.0);
    assert_eq!(found[0].avg_memory_usage, 4_096.5);
    assert_eq!(found[0].total_execution_sec, 120);
    assert_eq!(found[0].latest_timestamp, "2026-09-01T00:01:00.125+00:00");
  }

  #[tokio::test]
  async fn a_process_id_used_again_by_another_program_is_another_process() {
    let database = TestDatabase::open().await;
    // An embedded NUL is part of the name.
    let processes = vec![
      process(8, "a", 1.0),
      process(7, "b", 2.0),
      process(7, "a\0b", 4.0),
      process(7, "a", 3.0),
    ];
    database.insert_processes(utc(START), processes).await;

    let names = |found: Vec<ProcessStatRecord>| -> Vec<(i64, String)> {
      found
        .into_iter()
        .map(|record| (record.pid, record.process_name))
        .collect()
    };
    let expected =
      |list: [(i64, &str); 4]| list.map(|(pid, name)| (pid, name.to_owned()));
    assert_eq!(
      names(database.processes(START, END, false).await),
      expected([(7, "a"), (7, "a\0b"), (7, "b"), (8, "a")])
    );
    assert_eq!(
      names(database.processes(START, END, true).await),
      expected([(7, "a\0b"), (7, "a"), (7, "b"), (8, "a")])
    );
  }

  #[tokio::test]
  async fn both_ends_of_the_range_are_included() {
    let database = TestDatabase::open().await;
    for (pid, at) in [
      (1, "2026-08-31T23:59:59Z"),
      (2, START),
      (3, END),
      (4, "2026-09-01T00:10:01Z"),
    ] {
      database
        .insert_processes(utc(at), vec![process(pid, "app", 1.0)])
        .await;
    }

    let found = database.processes(START, END, false).await;
    let pids: Vec<_> = found.iter().map(|record| record.pid).collect();
    assert_eq!(pids, vec![2, 3]);
  }

  #[tokio::test]
  async fn a_memory_sum_that_does_not_fit_is_refused() {
    let database = TestDatabase::open().await;
    let insert_largest = |id: i64| {
      format!(
        "INSERT INTO PROCESS_STATS
           (id, pid, process_name, cpu_usage, memory_usage, execution_sec, timestamp)
         VALUES ({id}, 7, 'app', 1.0, {}, 1, '{START}')",
        i64::MAX
      )
    };

    database.execute(insert_largest(1)).await;
    let found = database.processes(START, END, false).await;
    assert_eq!(found[0].avg_memory_usage, i64::MAX as f64);

    database.execute(insert_largest(2)).await;
    let refused = select_process_stats(
      &database,
      NativeCancellation::new(),
      START.to_owned(),
      END.to_owned(),
      false,
    )
    .await;
    assert!(matches!(
      refused,
      Err(NativeDatabaseError::IntegerSumOverflow { pid: 7, .. })
    ));
  }

  #[tokio::test]
  async fn a_cycle_with_a_nan_writes_none_of_its_processes() {
    let database = TestDatabase::open().await;
    let processes = vec![process(1, "app", 1.0), process(2, "app", f32::NAN)];

    let refused =
      insert(&database, NativeCancellation::new(), processes, utc(START)).await;

    assert!(refused.is_err());
    assert_eq!(database.count(TABLE).await, 0);
  }

  #[tokio::test]
  async fn a_cleanup_deletes_what_is_older_than_the_retention_period() {
    let database = TestDatabase::open().await;
    for (pid, days) in [(1, 10), (2, 6), (3, 1)] {
      database
        .insert_processes(
          Utc::now() - Duration::days(days),
          vec![process(pid, "app", 1.0)],
        )
        .await;
    }

    let deleted = delete_old_data(&database, NativeCancellation::new(), 7).await;

    assert_eq!(deleted.unwrap(), 1);
    let pids = database
      .rows("SELECT pid FROM PROCESS_STATS ORDER BY pid", |row| {
        row.get::<_, i64>(0)
      })
      .await;
    assert_eq!(pids, vec![2, 3]);
  }
}
