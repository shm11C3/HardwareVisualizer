//! The owner of the native database: what it refuses to open, how it serves its
//! requests, and the upgrade of a database that the first version made.

use std::path::{Path, PathBuf};
use std::time::Duration;

use duckdb::Connection;
use hardviz_persistence::archive_data::ProcessStatData;
use hardviz_persistence::database::native_database::{
  AuthorityInconsistency, AuthorityPaths, AuthorityState, NativeCancellation,
  NativeDatabase, NativeDatabaseError, NativeDatabaseOptions, NativeIdentityMode,
  NativeSchemaDefinition, NativeSchemaUpgradeOutcome, create_empty_native_database,
  inspect_authority, observe_authority, process_stats, upgrade_selected_native_database,
};
use hardviz_persistence::database::native_schema;
use tempfile::TempDir;

/// A selected native database in a temporary folder.
struct NativeFixture {
  directory: TempDir,
  paths: AuthorityPaths,
  path: PathBuf,
}

impl NativeFixture {
  async fn with_schema(schema: NativeSchemaDefinition) -> Self {
    let directory = tempfile::tempdir().unwrap();
    let paths = AuthorityPaths::in_directory(
      directory.path(),
      "hv-database.db",
      "hv-database.duckdb",
    );
    create_empty_native_database(paths.clone(), schema)
      .await
      .unwrap();
    Self {
      directory,
      path: paths.native_database.clone(),
      paths,
    }
  }

  fn authority_state(&self) -> AuthorityState {
    inspect_authority(&observe_authority(
      &self.paths,
      native_schema::NATIVE_SCHEMA_VERSION,
    ))
  }

  async fn try_open(&self, version: u32) -> Result<NativeDatabase, NativeDatabaseError> {
    NativeDatabase::open(&self.path, NativeDatabaseOptions::new(version)).await
  }

  async fn open(&self) -> NativeDatabase {
    self
      .try_open(native_schema::NATIVE_SCHEMA_VERSION)
      .await
      .unwrap()
  }
}

/// The current schema with one process record and two rows in the archive.
async fn seeded_native() -> NativeFixture {
  let fixture = NativeFixture::with_schema(native_schema::get_native_schema()).await;
  let database = fixture.open().await;
  process_stats::insert(
    &database,
    NativeCancellation::new(),
    vec![process("seeded", 2.5)],
    "2026-09-01T00:00:00Z".parse().unwrap(),
  )
  .await
  .unwrap();
  database.close().await.unwrap();
  read_write(&fixture.path)
    .execute_batch("INSERT INTO DATA_ARCHIVE (id) VALUES (1), (2); CHECKPOINT")
    .unwrap();
  fixture
}

fn read_only(path: &Path) -> Connection {
  let config = duckdb::Config::default()
    .access_mode(duckdb::AccessMode::ReadOnly)
    .unwrap();
  Connection::open_with_flags(path, config).unwrap()
}

fn read_write(path: &Path) -> Connection {
  Connection::open(path).unwrap()
}

/// Older builds and 1.x open the same file, so a new one must not use a newer
/// storage format.
#[tokio::test]
async fn a_new_database_is_written_in_the_pinned_storage_format() {
  let fixture = seeded_native().await;

  assert_eq!(storage_header_version(&fixture.path), 64);
  let (recorded, engine): (String, String) = read_only(&fixture.path)
    .query_row(
      "SELECT (SELECT storage_version FROM __hv_native_metadata),
              (SELECT tags['storage_version'] FROM duckdb_databases()
               WHERE database_name = current_database())",
      [],
      |row| Ok((row.get(0)?, row.get(1)?)),
    )
    .unwrap();
  assert_eq!(recorded, "v1.0.0+");
  assert_eq!(engine, recorded);
}

#[tokio::test]
async fn refuses_a_native_file_when_recorded_storage_version_disagrees() {
  let fixture = seeded_native().await;
  {
    let connection = read_write(&fixture.path);
    connection
      .execute(
        "UPDATE __hv_native_metadata SET storage_version = 'v1.2.0+'",
        [],
      )
      .unwrap();
    connection.execute_batch("CHECKPOINT").unwrap();
  }

  let error = fixture
    .try_open(native_schema::NATIVE_SCHEMA_VERSION)
    .await
    .unwrap_err();
  assert!(
    matches!(error, NativeDatabaseError::StorageVersionMismatch { .. }),
    "{error:?}"
  );
  assert!(matches!(
    fixture.authority_state(),
    AuthorityState::Inconsistent {
      reason: AuthorityInconsistency::StorageVersionMismatch,
      ..
    }
  ));
}

#[tokio::test]
async fn refuses_legacy_native_metadata_with_an_explicit_compatibility_error() {
  let fixture = seeded_native().await;
  {
    let connection = read_write(&fixture.path);
    connection
      .execute(
        "ALTER TABLE __hv_native_metadata DROP COLUMN storage_version",
        [],
      )
      .unwrap();
    connection.execute_batch("CHECKPOINT").unwrap();
  }

  let error = fixture
    .try_open(native_schema::NATIVE_SCHEMA_VERSION)
    .await
    .unwrap_err();
  assert!(
    matches!(error, NativeDatabaseError::StorageVersionMetadataMissing),
    "{error:?}"
  );
  assert!(matches!(
    fixture.authority_state(),
    AuthorityState::Inconsistent {
      reason: AuthorityInconsistency::StorageVersionMetadataMissing,
      ..
    }
  ));
}

#[test]
fn duckdb_lock_bumps_require_a_storage_format_review() {
  let lock = include_str!("../../../../Cargo.lock").replace("\r\n", "\n");
  assert!(
    lock.contains("name = \"duckdb\"\nversion = \"1.20001.0\""),
    "a DuckDB crate bump requires reviewing the pinned native storage format"
  );
  assert!(
    lock.contains("name = \"libduckdb-sys\"\nversion = \"1.20001.0\""),
    "a libduckdb-sys bump requires reviewing the pinned native storage format"
  );
}

#[tokio::test]
async fn refuses_an_absent_unselected_or_incompatible_database() {
  let fixture = seeded_native().await;

  let error = fixture
    .try_open(native_schema::NATIVE_SCHEMA_VERSION + 1)
    .await
    .unwrap_err();
  assert!(
    matches!(
      error,
      NativeDatabaseError::IncompatibleSchema {
        actual: native_schema::NATIVE_SCHEMA_VERSION,
        ..
      }
    ),
    "{error:?}"
  );

  let open = async |name: &str| {
    NativeDatabase::open(
      &fixture.directory.path().join(name),
      NativeDatabaseOptions::new(native_schema::NATIVE_SCHEMA_VERSION),
    )
    .await
    .unwrap_err()
  };
  let error = open("absent.duckdb").await;
  assert!(
    matches!(error, NativeDatabaseError::Unavailable { .. }),
    "{error:?}"
  );

  // A DuckDB file without the metadata of a native database.
  drop(read_write(&fixture.directory.path().join("other.duckdb")));
  let error = open("other.duckdb").await;
  assert!(
    matches!(error, NativeDatabaseError::Unfinalized),
    "{error:?}"
  );

  // What 1.x leaves when it ends between a conversion and its selection.
  read_write(&fixture.path)
    .execute_batch(
      "UPDATE __hv_native_metadata SET state = 'finalized_unselected'; CHECKPOINT",
    )
    .unwrap();
  let error = open("hv-database.duckdb").await;
  assert!(
    matches!(error, NativeDatabaseError::Unfinalized),
    "{error:?}"
  );
}

#[tokio::test]
async fn identity_allocation_survives_deletion_and_reopen() {
  let fixture = seeded_native().await;

  let database = fixture.open().await;
  let stamp = "2026-09-03T00:00:00Z".parse().unwrap();
  process_stats::insert(
    &database,
    NativeCancellation::new(),
    vec![process("first", 1.0)],
    stamp,
  )
  .await
  .unwrap();
  let first = highest_process_id(&database).await;
  assert_eq!(first, 2);

  // Deleting the highest AUTOINCREMENT row must not release its id, while the
  // rowid table beside it reuses it.
  database
    .request_write(NativeCancellation::new(), |context| {
      context.with_transaction(|transaction| {
        transaction
          .connection()
          .execute("DELETE FROM PROCESS_STATS WHERE id >= 1", [])
          .unwrap();
        transaction
          .connection()
          .execute("DELETE FROM DATA_ARCHIVE WHERE id = 2", [])
          .unwrap();
        Ok(())
      })
    })
    .await
    .unwrap();

  process_stats::insert(
    &database,
    NativeCancellation::new(),
    vec![process("second", 2.0)],
    stamp,
  )
  .await
  .unwrap();
  assert_eq!(highest_process_id(&database).await, 3);
  database.close().await.unwrap();

  let database = fixture.open().await;
  process_stats::insert(
    &database,
    NativeCancellation::new(),
    vec![process("third", 3.0)],
    stamp,
  )
  .await
  .unwrap();
  assert_eq!(highest_process_id(&database).await, 4);

  // The rowid table reuses the id of the deleted highest row.
  let reused = database
    .request_write(NativeCancellation::new(), |context| {
      context.with_transaction(|transaction| transaction.next_id("DATA_ARCHIVE"))
    })
    .await
    .unwrap();
  assert_eq!(reused, 2);
  database.close().await.unwrap();
}

#[tokio::test]
async fn requests_after_close_report_closed() {
  let fixture = seeded_native().await;
  let database = fixture.open().await;
  database.close().await.unwrap();
  // Closing twice is a no-op rather than an error.
  database.close().await.unwrap();

  let error = process_stats::select_process_stats(
    &database,
    NativeCancellation::new(),
    String::new(),
    "z".to_owned(),
    false,
  )
  .await
  .unwrap_err();
  assert!(matches!(error, NativeDatabaseError::Closed), "{error:?}");

  let error = process_stats::insert(
    &database,
    NativeCancellation::new(),
    vec![process("after-close", 1.0)],
    "2026-09-03T00:00:00Z".parse().unwrap(),
  )
  .await
  .unwrap_err();
  assert!(matches!(error, NativeDatabaseError::Closed), "{error:?}");
}

#[tokio::test]
async fn a_cancellation_may_be_attached_to_only_one_request() {
  let fixture = seeded_native().await;
  let database = fixture.open().await;
  let cancellation = NativeCancellation::new();
  process_stats::select_process_stats(
    &database,
    cancellation.clone(),
    String::new(),
    "z".to_owned(),
    false,
  )
  .await
  .unwrap();

  let error = process_stats::select_process_stats(
    &database,
    cancellation,
    String::new(),
    "z".to_owned(),
    false,
  )
  .await
  .unwrap_err();
  assert!(
    matches!(error, NativeDatabaseError::CancellationAlreadyUsed),
    "{error:?}"
  );
  database.close().await.unwrap();
}

/// The running one would take minutes, and the waiting one is behind it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_dropped_read_ends_whether_it_runs_or_waits() {
  let fixture = seeded_native().await;
  let database = fixture.open().await;
  let (started, mut started_rx) = tokio::sync::mpsc::channel::<()>(1);
  let (waited, mut waited_rx) = tokio::sync::mpsc::channel::<()>(1);
  let running = database.request_read(NativeCancellation::new(), move |context| {
    started.blocking_send(()).unwrap();
    context
      .connection()
      .query_row(
        "SELECT max(hash(range)) FROM range(0, 500000000000)",
        [],
        |row| row.get::<_, u64>(0),
      )
      .map_err(|error| NativeDatabaseError::Worker {
        message: error.to_string(),
      })
  });
  let waiting = database.request_read(NativeCancellation::new(), move |_| {
    waited.blocking_send(()).unwrap();
    Ok(())
  });
  tokio::select! {
    biased;
    _ = running => panic!("it is too long to finish"),
    _ = waiting => panic!("it has to wait"),
    () = async {
      started_rx.recv().await.unwrap();
      tokio::time::sleep(Duration::from_millis(100)).await;
    } => {}
  }

  let next = database.request_read(NativeCancellation::new(), |_| Ok(()));
  tokio::time::timeout(Duration::from_secs(60), next)
    .await
    .expect("the dropped reads must not hold the lane")
    .unwrap();
  assert!(waited_rx.recv().await.is_none(), "it must not start");
  database.close().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cancellation_interrupts_a_read_and_the_owner_keeps_serving() {
  let fixture = seeded_native().await;
  let database = fixture.open().await;
  let cancellation = NativeCancellation::new();
  let (started, mut started_rx) = tokio::sync::mpsc::channel::<()>(1);
  let running = database.clone();
  let token = cancellation.clone();
  let long_read = tokio::spawn(async move {
    running
      .request_read(token, move |context| {
        started.blocking_send(()).unwrap();
        context
          .connection()
          .query_row(
            "SELECT max(hash(range)) FROM range(0, 5000000000)",
            [],
            |row| row.get::<_, u64>(0),
          )
          .map_err(|error| NativeDatabaseError::Worker {
            message: error.to_string(),
          })
      })
      .await
  });

  started_rx.recv().await.unwrap();
  tokio::time::sleep(Duration::from_millis(400)).await;
  cancellation.cancel();
  let error = tokio::time::timeout(Duration::from_secs(60), long_read)
    .await
    .expect("the interrupted read must finish")
    .unwrap()
    .unwrap_err();
  assert!(matches!(error, NativeDatabaseError::Cancelled), "{error:?}");

  // The same owner keeps serving both lanes afterwards.
  let before = process_stats::select_process_stats(
    &database,
    NativeCancellation::new(),
    String::new(),
    "z".to_owned(),
    false,
  )
  .await
  .unwrap();
  process_stats::insert(
    &database,
    NativeCancellation::new(),
    vec![process("after-cancellation", 9.5)],
    "2026-09-03T00:00:00Z".parse().unwrap(),
  )
  .await
  .unwrap();
  let after = process_stats::select_process_stats(
    &database,
    NativeCancellation::new(),
    String::new(),
    "z".to_owned(),
    false,
  )
  .await
  .unwrap();
  assert_eq!(after.len(), before.len() + 1);
  database.close().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_reader_snapshot_stays_pinned_while_a_write_commits() {
  let fixture = seeded_native().await;
  let database = fixture.open().await;
  let (started, mut started_rx) = tokio::sync::mpsc::channel::<i64>(1);
  let (release, mut release_rx) = tokio::sync::mpsc::channel::<()>(1);
  let reader = database.clone();
  let pinned = tokio::spawn(async move {
    reader
      .request_read(NativeCancellation::new(), move |context| {
        context.with_transaction(|transaction| {
          let first = count_processes(transaction.connection());
          started.blocking_send(first).unwrap();
          release_rx.blocking_recv().unwrap();
          Ok((first, count_processes(transaction.connection())))
        })
      })
      .await
  });

  let before = started_rx.recv().await.unwrap();
  process_stats::insert(
    &database,
    NativeCancellation::new(),
    vec![process("committed-during-read", 4.5)],
    "2026-09-03T00:00:00Z".parse().unwrap(),
  )
  .await
  .unwrap();
  release.send(()).await.unwrap();

  let (first, second) = pinned.await.unwrap().unwrap();
  assert_eq!(first, before);
  assert_eq!(
    second, before,
    "the pinned snapshot must not see the commit"
  );

  let after = database
    .request_read(NativeCancellation::new(), |context| {
      Ok(count_processes(context.connection()))
    })
    .await
    .unwrap();
  assert_eq!(after, before + 1);
  database.close().await.unwrap();
}

#[tokio::test]
async fn a_failed_write_rolls_back_and_the_owner_stays_healthy() {
  let fixture = seeded_native().await;
  let database = fixture.open().await;
  let before = database
    .request_read(NativeCancellation::new(), |context| {
      Ok(count_processes(context.connection()))
    })
    .await
    .unwrap();

  let error = database
    .request_write(NativeCancellation::new(), |context| {
      context.with_transaction(|transaction| {
        transaction
          .connection()
          .execute(
            "INSERT INTO PROCESS_STATS VALUES (5000, 1, 'rolled-back', 1.0, 1, 1, '2026-09-03T00:00:00+00:00')",
            [],
          )
          .unwrap();
        Err::<(), _>(NativeDatabaseError::Worker {
          message: "deliberate failure after a write".to_owned(),
        })
      })
    })
    .await
    .unwrap_err();
  assert!(
    matches!(error, NativeDatabaseError::Worker { .. }),
    "{error:?}"
  );

  process_stats::insert(
    &database,
    NativeCancellation::new(),
    vec![process("after-rollback", 1.5)],
    "2026-09-03T00:00:00Z".parse().unwrap(),
  )
  .await
  .unwrap();
  let after = database
    .request_read(NativeCancellation::new(), |context| {
      Ok(count_processes(context.connection()))
    })
    .await
    .unwrap();
  assert_eq!(after, before + 1, "only the successful write survived");
  database.close().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn bounded_request_capacity_makes_a_caller_wait() {
  let fixture = seeded_native().await;
  let database = NativeDatabase::open(
    &fixture.path,
    NativeDatabaseOptions {
      expected_schema_version: native_schema::NATIVE_SCHEMA_VERSION,
      request_capacity: 1,
    },
  )
  .await
  .unwrap();

  let (started, mut started_rx) = tokio::sync::mpsc::channel::<()>(1);
  let (release, mut release_rx) = tokio::sync::mpsc::channel::<()>(1);
  let blocking = database.clone();
  let occupied = tokio::spawn(async move {
    blocking
      .request_read(NativeCancellation::new(), move |_| {
        started.blocking_send(()).unwrap();
        release_rx.blocking_recv().unwrap();
        Ok(())
      })
      .await
  });
  started_rx.recv().await.unwrap();

  // One request fits the bounded channel; the next caller has to wait for room
  // rather than queueing without limit.
  let queued = database.clone();
  let waiting = tokio::spawn(async move {
    queued
      .request_read(NativeCancellation::new(), |context| {
        Ok(count_processes(context.connection()))
      })
      .await
  });
  tokio::time::sleep(Duration::from_millis(200)).await;
  let refused = tokio::time::timeout(
    Duration::from_millis(300),
    database.request_read(NativeCancellation::new(), |context| {
      Ok(count_processes(context.connection()))
    }),
  )
  .await;
  assert!(refused.is_err(), "a third request must not be accepted yet");

  release.send(()).await.unwrap();
  occupied.await.unwrap().unwrap();
  waiting.await.unwrap().unwrap();
  database
    .request_read(NativeCancellation::new(), |context| {
      Ok(count_processes(context.connection()))
    })
    .await
    .unwrap();
  database.close().await.unwrap();
}

#[tokio::test]
async fn refuses_a_request_capacity_of_zero() {
  let fixture = seeded_native().await;
  let error = NativeDatabase::open(
    &fixture.path,
    NativeDatabaseOptions {
      expected_schema_version: native_schema::NATIVE_SCHEMA_VERSION,
      request_capacity: 0,
    },
  )
  .await
  .unwrap_err();
  assert!(
    matches!(error, NativeDatabaseError::InvalidRequestCapacity),
    "{error:?}"
  );
}

#[tokio::test]
async fn checkpoint_flushes_the_write_ahead_log_and_keeps_the_data() {
  let fixture = seeded_native().await;
  let database = fixture.open().await;

  process_stats::insert(
    &database,
    NativeCancellation::new(),
    vec![process("checkpoint-survivor", 1.0)],
    "2026-09-03T00:00:00Z".parse().unwrap(),
  )
  .await
  .unwrap();

  let mut wal_path = fixture.path.as_os_str().to_os_string();
  wal_path.push(".wal");
  let wal_path = std::path::PathBuf::from(wal_path);
  assert!(
    wal_path.is_file() && std::fs::metadata(&wal_path).unwrap().len() > 0,
    "a committed write should leave a non-empty WAL before checkpointing"
  );

  database
    .checkpoint(NativeCancellation::new())
    .await
    .unwrap();

  assert!(
    !wal_path.is_file() || std::fs::metadata(&wal_path).unwrap().len() == 0,
    "CHECKPOINT should flush the WAL"
  );

  let rows = process_stats::select_process_stats(
    &database,
    NativeCancellation::new(),
    String::new(),
    "z".to_owned(),
    false,
  )
  .await
  .unwrap();
  // The fixture already holds process rows, so a non-empty result would pass
  // even if the row written before the checkpoint had been lost.
  assert!(
    rows
      .iter()
      .any(|row| row.process_name == "checkpoint-survivor"),
    "the row written before the checkpoint must still be readable"
  );

  database.close().await.unwrap();
}

#[tokio::test]
async fn checkpoint_after_close_reports_closed() {
  let fixture = seeded_native().await;
  let database = fixture.open().await;
  database.close().await.unwrap();

  let error = database
    .checkpoint(NativeCancellation::new())
    .await
    .unwrap_err();
  assert!(matches!(error, NativeDatabaseError::Closed), "{error:?}");
}

/// DuckDB's own lock does not stop this on Linux and macOS, where it is a
/// process-scoped `fcntl` lock, so the owner has to refuse it itself.
#[tokio::test]
async fn a_second_owner_in_the_same_process_is_refused_until_the_first_closes() {
  let fixture = seeded_native().await;
  let first = fixture.open().await;

  let error = fixture
    .try_open(native_schema::NATIVE_SCHEMA_VERSION)
    .await
    .unwrap_err();
  assert!(
    matches!(error, NativeDatabaseError::AlreadyOpen { .. }),
    "{error:?}"
  );

  // Another spelling of the same file is the same file.
  let respelled = fixture
    .path
    .parent()
    .unwrap()
    .join(".")
    .join(fixture.path.file_name().unwrap());
  let error = NativeDatabase::open(
    &respelled,
    NativeDatabaseOptions::new(native_schema::NATIVE_SCHEMA_VERSION),
  )
  .await
  .unwrap_err();
  assert!(
    matches!(error, NativeDatabaseError::AlreadyOpen { .. }),
    "{error:?}"
  );

  // A hard link is the same file under another name. Unix only: that is where
  // the claim is the only guard, and where `canonicalize` would not collapse it.
  #[cfg(unix)]
  {
    let linked = fixture.path.with_extension("linked.duckdb");
    std::fs::hard_link(&fixture.path, &linked).unwrap();
    let error = NativeDatabase::open(
      &linked,
      NativeDatabaseOptions::new(native_schema::NATIVE_SCHEMA_VERSION),
    )
    .await
    .unwrap_err();
    assert!(
      matches!(error, NativeDatabaseError::AlreadyOpen { .. }),
      "{error:?}"
    );
  }

  first.close().await.unwrap();
  let reopened = fixture.open().await;
  reopened.close().await.unwrap();
}

/// The production schema as the first version shipped it: the same baseline,
/// without the steps that came later.
fn v1() -> NativeSchemaDefinition {
  let production = native_schema::get_native_schema();
  let identities = production
    .identities
    .iter()
    .copied()
    .filter(|identity| identity.mode != NativeIdentityMode::NativeOnly)
    .collect::<Vec<_>>();
  NativeSchemaDefinition {
    version: 1,
    native_only_tables: &[],
    identities: Box::leak(identities.into_boxed_slice()),
    upgrades: &[],
    ..production
  }
}

/// A database of the first version with rows, as 1.x selected it: an id was
/// given out and deleted, and the allocator remembers it.
async fn v1_with_rows() -> NativeFixture {
  let fixture = NativeFixture::with_schema(v1()).await;
  read_write(&fixture.path)
    .execute_batch(
      "INSERT INTO DATA_ARCHIVE (id, cpu_avg, timestamp)
         VALUES (1, 10, '2026-09-01T00:00:00+00:00'), (2, 11, '2026-09-01T00:01:00+00:00');
       INSERT INTO PROCESS_STATS VALUES
         (1, 4000, 'renderer', 12.5, 4096, 60, '2026-09-01T00:00:00+00:00');
       UPDATE __hv_native_identities SET high_water = 3 WHERE table_name = 'PROCESS_STATS';
       INSERT INTO GPU_DATA_ARCHIVE
         (id, gpu_id, gpu_name, usage_avg, temperature_max, dedicated_memory_max, timestamp)
         VALUES (1, 'gpu-1', 'Fixture GPU', 12.5::DOUBLE, 61, 4096,
                 '2026-09-01T00:00:00+00:00');
       INSERT INTO storage_devices (id, display_name, first_seen_at, last_seen_at)
         VALUES ('drive', 'Drive', '2026-09-01', '2026-09-01');
       INSERT INTO storage_health_daily_records (id, device_id, date, health_status, collected_at)
         VALUES (1, 'drive', '2026-09-01', 'healthy', '2026-09-01T23:59:00+00:00');
       CHECKPOINT",
    )
    .unwrap();
  fixture
}

fn identities(path: &Path) -> Vec<(String, String, i64)> {
  read_only(path)
    .prepare(
      "SELECT table_name, mode, high_water FROM __hv_native_identities ORDER BY table_name",
    )
    .unwrap()
    .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
    .unwrap()
    .collect::<Result<Vec<_>, _>>()
    .unwrap()
}

fn count(path: &Path, table: &str) -> i64 {
  read_only(path)
    .query_row(&format!("SELECT count(*) FROM {table}"), [], |row| {
      row.get(0)
    })
    .unwrap()
}

fn recorded_version(path: &Path) -> u32 {
  read_only(path)
    .query_row(
      "SELECT schema_version FROM __hv_native_metadata",
      [],
      |row| row.get(0),
    )
    .unwrap()
}

async fn next_id(database: &NativeDatabase, table: &'static str) -> i64 {
  database
    .request_write(NativeCancellation::new(), move |context| {
      context.with_transaction(|transaction| transaction.next_id(table))
    })
    .await
    .unwrap()
}

#[tokio::test]
async fn a_database_of_the_first_version_upgrades_and_keeps_its_rows() {
  let fixture = v1_with_rows().await;
  let production = native_schema::get_native_schema();
  let identities_before = identities(&fixture.path);

  assert_eq!(
    upgrade_selected_native_database(&fixture.paths, production).unwrap(),
    NativeSchemaUpgradeOutcome::Upgraded {
      from: 1,
      to: native_schema::NATIVE_SCHEMA_VERSION
    }
  );

  assert_eq!(
    recorded_version(&fixture.path),
    native_schema::NATIVE_SCHEMA_VERSION
  );
  assert_eq!(fixture.authority_state(), AuthorityState::NativeSelected);
  assert_eq!(count(&fixture.path, "DATA_ARCHIVE"), 2);
  assert_eq!(count(&fixture.path, "PROCESS_STATS"), 1);
  for table in production.native_only_tables {
    assert_eq!(count(&fixture.path, table), 0, "{table}");
  }
  // A step that adds columns leaves the rest of the row as it was, and the new
  // readings absent.
  let gpu: (String, f64, i64, i64, bool) = read_only(&fixture.path)
    .query_row(
      "SELECT gpu_name, union_extract(usage_avg, 'r'), temperature_max, dedicated_memory_max,
              COALESCE(core_clock_avg, core_clock_max, core_clock_min,
                       memory_clock_avg, memory_clock_max, memory_clock_min) IS NULL
       FROM GPU_DATA_ARCHIVE",
      [],
      |row| {
        Ok((
          row.get(0)?,
          row.get(1)?,
          row.get(2)?,
          row.get(3)?,
          row.get(4)?,
        ))
      },
    )
    .unwrap();
  assert_eq!(gpu, ("Fixture GPU".to_owned(), 12.5, 61, 4096, true));
  let host_writes_absent: bool = read_only(&fixture.path)
    .query_row(
      "SELECT host_writes_bytes IS NULL FROM storage_health_daily_records",
      [],
      |row| row.get(0),
    )
    .unwrap();
  assert!(host_writes_absent);

  let mut expected = identities_before;
  for added in ["PROCESS_GPU_STATS", "analysis_runs", "run_series"] {
    expected.push((added.to_owned(), "autoincrement".to_owned(), 0));
  }
  expected.sort();
  assert_eq!(identities(&fixture.path), expected);

  let database = fixture.open().await;
  assert_eq!(next_id(&database, "PROCESS_GPU_STATS").await, 1);
  assert_eq!(next_id(&database, "PROCESS_STATS").await, 4);
  database.close().await.unwrap();

  assert_eq!(
    upgrade_selected_native_database(&fixture.paths, production).unwrap(),
    NativeSchemaUpgradeOutcome::NotNeeded
  );
}

/// The upgrade only ever touches the selected database.
#[tokio::test]
async fn an_unselected_database_is_not_upgraded() {
  let fixture = v1_with_rows().await;
  read_write(&fixture.path)
    .execute_batch(
      "UPDATE __hv_native_metadata SET state = 'finalized_unselected'; CHECKPOINT",
    )
    .unwrap();
  std::fs::remove_file(&fixture.paths.marker).unwrap();

  assert_eq!(
    upgrade_selected_native_database(&fixture.paths, native_schema::get_native_schema())
      .unwrap(),
    NativeSchemaUpgradeOutcome::NotNeeded
  );
  assert_eq!(recorded_version(&fixture.path), 1);
}

fn process(name: &str, cpu: f32) -> ProcessStatData {
  ProcessStatData {
    pid: 4242,
    process_name: name.to_owned(),
    cpu_usage: cpu,
    memory_usage: 4096,
    execution_sec: 60,
  }
}

fn count_processes(connection: &Connection) -> i64 {
  connection
    .query_row("SELECT COUNT(*) FROM PROCESS_STATS", [], |row| row.get(0))
    .unwrap()
}

fn storage_header_version(path: &Path) -> u64 {
  let bytes = std::fs::read(path).unwrap();
  // DuckDB reserves the first idx_t bytes for the block header, then writes
  // four magic bytes followed by the storage header version.
  u64::from_le_bytes(bytes[12..20].try_into().unwrap())
}

async fn highest_process_id(database: &NativeDatabase) -> i64 {
  database
    .request_read(NativeCancellation::new(), |context| {
      Ok(
        context
          .connection()
          .query_row(
            "SELECT COALESCE(MAX(id), 0) FROM PROCESS_STATS",
            [],
            |row| row.get(0),
          )
          .unwrap(),
      )
    })
    .await
    .unwrap()
}
