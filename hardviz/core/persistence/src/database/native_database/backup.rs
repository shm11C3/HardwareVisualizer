//! The database side of [`crate::backup`].
//!
//! A restore commits with one rename. The restored file takes over the origin the
//! live database records, so the authority marker describes it without being
//! rewritten, and an interruption leaves either the old or the restored history
//! under the live name.

use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use duckdb::{AccessMode, Connection, params};
use hardviz_core::log_warn;
use tempfile::TempDir;

use super::NativeDatabaseError;
use super::cell::quote_identifier;
use super::compatibility::{require_storage_version_column, verify_storage_version};
use super::finalize::{
  NATIVE_METADATA_TABLE, SELECTED, create_work_database, open_database,
  open_database_with_storage_version, open_database_with_storage_version_under,
  require_no_wal,
};
use super::publish::publish_without_replacing;
use super::runtime::{
  NativeCancellation, NativeDatabase, OpenClaim, opens, runtime_work,
};
use super::selection::{
  AuthorityPaths, AuthorityRecovery, AuthorityState, MarkerFacts, NativeMetadataFacts,
  NativeState, conversion_work_directory, inspect_authority, observe_authority,
  read_metadata_row, repair_authority_marker, selection_spill, sidecar_path,
  sync_directory, sync_file,
};
use super::stored_text::datetime;
use super::upgrade::{
  NativeSchemaUpgradeError, NativeSchemaUpgradeOutcome, apply_upgrade, needs_upgrade,
  upgrade_selected_native_database, upgrade_selected_native_database_after,
};
use crate::backup::{BackupContents, BackupError, BackupLabel, RecordedPeriod, Restored};
use crate::database::native_schema::{NATIVE_SCHEMA_VERSION, get_native_schema};

const BACKUP_TABLE: &str = "__hv_backup";
/// The name of the copy while it is attached to the live instance.
const COPY: &str = "__hv_backup_copy";
const BEFORE_UPGRADE: &str = "before-upgrade";

/// A finished backup in a folder that is removed with this value.
pub(crate) struct Snapshot {
  _folder: TempDir,
  path: PathBuf,
}

impl Snapshot {
  pub(crate) fn path(&self) -> &Path {
    &self.path
  }
}

/// What the live database records about where it came from. The authority marker
/// has to agree with it.
pub(crate) struct Origin {
  source_schema_sha256: String,
  source_rows: i64,
}

/// A checked copy of a backup, ready to take the place of the live database.
pub(crate) struct StagedRestore {
  folder: TempDir,
  path: PathBuf,
  contents: BackupContents,
}

impl StagedRestore {
  pub(crate) fn contents(&self) -> &BackupContents {
    &self.contents
  }
}

/// Copy the database and `label` into a new file, as of one moment.
///
/// This holds the read lane, so writes continue and the screens wait. The spill
/// directory is the one place the instance may still write to
/// ([`super::configure_spill`]). Dropping the future stops the copy.
pub(crate) async fn snapshot(
  database: &NativeDatabase,
  label: BackupLabel,
) -> Result<Snapshot, NativeDatabaseError> {
  let cancellation = CancelOnDrop(NativeCancellation::new());
  database
    .request_read(cancellation.0.clone(), move |context| {
      let connection = context.connection();
      let spill: String = connection
        .query_row("SELECT current_setting('temp_directory')", [], |row| {
          row.get(0)
        })
        .map_err(|error| {
          NativeDatabaseError::duckdb("find the spill directory", error)
        })?;
      let folder = tempfile::Builder::new()
        .prefix("backup-")
        .tempdir_in(spill)
        .map_err(worker("create the backup work directory"))?;
      let path = folder.path().join("backup.duckdb");
      let copied = copy_into(connection, &path, &label);
      let detached = connection
        .execute_batch(&format!("DETACH DATABASE IF EXISTS {COPY}"))
        .map_err(|error| NativeDatabaseError::duckdb("close the backup copy", error));
      copied.and(detached)?;
      require_no_wal(&path)?;
      Ok(Snapshot {
        _folder: folder,
        path,
      })
    })
    .await
}

/// Does nothing once the request has finished.
struct CancelOnDrop(NativeCancellation);

impl Drop for CancelOnDrop {
  fn drop(&mut self) {
    self.0.cancel();
  }
}

fn copy_into(
  connection: &Connection,
  path: &Path,
  label: &BackupLabel,
) -> Result<(), NativeDatabaseError> {
  let live: String = connection
    .query_row("SELECT current_database()", [], |row| row.get(0))
    .map_err(|error| NativeDatabaseError::duckdb("name the live database", error))?;
  let path = path.to_str().ok_or_else(|| NativeDatabaseError::Worker {
    message: format!("backup path is not valid UTF-8: {}", path.display()),
  })?;
  connection
    .execute_batch(&format!(
      "ATTACH '{}' AS {COPY}; COPY FROM DATABASE {} TO {COPY};",
      path.replace('\'', "''"),
      quote_identifier(&live)
    ))
    .map_err(|error| NativeDatabaseError::duckdb("copy the database", error))?;
  write_label(connection, &format!("{COPY}.{BACKUP_TABLE}"), label)?;
  connection
    .execute_batch(&format!("CHECKPOINT {COPY}"))
    .map_err(|error| NativeDatabaseError::duckdb("checkpoint the backup copy", error))
}

/// `OR REPLACE`, because a restore that stopped halfway leaves a label in the live
/// database, where nothing reads it.
fn write_label(
  connection: &Connection,
  table: &str,
  label: &BackupLabel,
) -> Result<(), NativeDatabaseError> {
  let settings = serde_json::to_string(&label.settings)
    .map_err(worker("encode the settings of a backup"))?;
  let panels = label.panels.as_ref().map(ToString::to_string);
  connection
    .execute_batch(&format!(
      "CREATE OR REPLACE TABLE {table} (app_version VARCHAR NOT NULL, \
       created_at VARCHAR NOT NULL, settings VARCHAR NOT NULL, panels VARCHAR)"
    ))
    .and_then(|()| {
      connection.execute(
        &format!("INSERT INTO {table} VALUES (?, ?, ?, ?)"),
        params![
          label.app_version,
          label.created_at.to_rfc3339(),
          settings,
          panels
        ],
      )
    })
    .map(|_| ())
    .map_err(|error| NativeDatabaseError::duckdb("label a backup", error))
}

/// Claim `path`, which fails while this process has it open as a database.
pub(crate) fn claim_if_present(
  path: &Path,
) -> Result<Option<OpenClaim>, NativeDatabaseError> {
  if path.exists() {
    OpenClaim::acquire(path).map(Some)
  } else {
    Ok(None)
  }
}

pub(crate) fn read(backup: &Path) -> Result<BackupContents, BackupError> {
  // Not from an open file: see `copy_file`.
  let bytes = fs::metadata(backup)?.len();
  let spill = selection_spill().map_err(BackupError::Unreadable)?;
  let connection = open_database(backup, AccessMode::ReadOnly, spill.path())
    .map_err(BackupError::Unreadable)?;
  read_contents(&connection, bytes)
}

/// The label is read first: it is what tells a newer backup from a file this app
/// cannot use.
fn read_contents(
  connection: &Connection,
  bytes: u64,
) -> Result<BackupContents, BackupError> {
  let label = read_label(connection).map_err(BackupError::Unreadable)?;
  let schema = get_native_schema();
  let version = schema_version(connection).map_err(BackupError::Unreadable)?;
  if version > schema.version {
    return Err(BackupError::NewerVersion {
      app_version: label.app_version,
    });
  }
  let recorded = recorded(connection).map_err(BackupError::Unreadable)?;
  Ok(BackupContents {
    label,
    bytes,
    recorded,
  })
}

fn read_label(connection: &Connection) -> Result<BackupLabel, NativeDatabaseError> {
  let (app_version, created_at, settings, panels) = connection
    .query_row(
      &format!("SELECT app_version, created_at, settings, panels FROM {BACKUP_TABLE}"),
      [],
      |row| {
        Ok((
          row.get(0)?,
          row.get::<_, String>(1)?,
          row.get::<_, String>(2)?,
          row.get::<_, Option<String>>(3)?,
        ))
      },
    )
    .map_err(|error| NativeDatabaseError::duckdb("read the label of a backup", error))?;
  Ok(BackupLabel {
    app_version,
    created_at: datetime(BACKUP_TABLE, "created_at", &created_at)?,
    settings: serde_json::from_str(&settings)
      .map_err(worker("decode the settings of a backup"))?,
    panels: panels
      .map(|panels| serde_json::from_str(&panels))
      .transpose()
      .map_err(worker("decode the panels of a backup"))?,
  })
}

/// Refuses what no backup of this app looks like.
fn schema_version(connection: &Connection) -> Result<u32, NativeDatabaseError> {
  require_storage_version_column(connection, NATIVE_METADATA_TABLE)?;
  let (state, version, storage_version, ..) = read_metadata_row(connection)?;
  verify_storage_version(connection, &storage_version)?;
  if state != SELECTED {
    return Err(NativeDatabaseError::UnexpectedState {
      operation: "restored",
      state,
      expected: SELECTED,
    });
  }
  u32::try_from(version).map_err(worker("read the schema version of a backup"))
}

fn recorded(
  connection: &Connection,
) -> Result<Option<RecordedPeriod>, NativeDatabaseError> {
  let (first, last): (Option<String>, Option<String>) = connection
    .query_row(
      "SELECT MIN(timestamp), MAX(timestamp) FROM DATA_ARCHIVE",
      [],
      |row| Ok((row.get(0)?, row.get(1)?)),
    )
    .map_err(|error| NativeDatabaseError::duckdb("read the period of a backup", error))?;
  let at = |stamp: String| datetime("DATA_ARCHIVE", "timestamp", &stamp);
  first
    .zip(last)
    .map(|(first, last)| {
      Ok(RecordedPeriod {
        first: at(first)?,
        last: at(last)?,
      })
    })
    .transpose()
}

pub(crate) fn upgrade_with_backup(
  paths: &AuthorityPaths,
  label: &BackupLabel,
) -> Result<NativeSchemaUpgradeOutcome, NativeSchemaUpgradeError> {
  let live = &paths.native_database;
  let mut kept = None;
  let upgraded =
    upgrade_selected_native_database_after(paths, get_native_schema(), |claim| {
      match keep_before_upgrade(claim, live, label) {
        Ok(backup) => kept = Some(backup),
        // Without room for a copy, the user would otherwise be left without a history.
        Err(error) => log_warn!(
          "upgrading the history without a backup of it",
          "native_database::backup::upgrade_with_backup",
          Some(error.to_string())
        ),
      }
    });
  let Some(kept) = kept else {
    return upgraded;
  };
  let warn = |removed: io::Result<()>| {
    if let Err(error) = removed {
      log_warn!(
        "could not remove a backup that is no longer needed",
        "native_database::backup::upgrade_with_backup",
        Some(error.to_string())
      );
    }
  };
  let Err(error) = upgraded else {
    warn(remove_others(live, &kept));
    return upgraded;
  };
  if !needs_upgrade(paths, &get_native_schema()) {
    // The failure came after the commit, or the version is unknown.
    return Err(error);
  }
  // The history is as it was. The older backup may be the one that is not damaged.
  warn(fs::remove_file(&kept));
  // The new one may have taken the room that the upgrade needed, and then every start
  // would fail in the same way.
  log_warn!(
    "upgrading the history again without a backup of it",
    "native_database::backup::upgrade_with_backup",
    Some(error.to_string())
  );
  upgrade_selected_native_database(paths, get_native_schema())
}

fn keep_before_upgrade(
  claim: &OpenClaim,
  live: &Path,
  label: &BackupLabel,
) -> Result<PathBuf, NativeDatabaseError> {
  // The next owner to open the database clears it, also after an interruption.
  let folder = runtime_work(live)?;
  let open = |claim: &OpenClaim, path: &Path| {
    open_database_with_storage_version_under(
      claim,
      path,
      AccessMode::ReadWrite,
      folder.path(),
    )
  };
  // What a crash left in the log has to be in the file that is copied.
  open(claim, live)?
    .execute_batch("CHECKPOINT")
    .map_err(|error| NativeDatabaseError::duckdb("checkpoint before a copy", error))?;
  require_no_wal(live)?;

  let copy = folder.path().join("backup.duckdb");
  fs::copy(live, &copy).map_err(worker("copy the database before an upgrade"))?;
  {
    let connection = open(&OpenClaim::acquire(&copy)?, &copy)?;
    write_label(&connection, BACKUP_TABLE, label)?;
    connection.execute_batch("CHECKPOINT").map_err(|error| {
      NativeDatabaseError::duckdb("checkpoint the copy before an upgrade", error)
    })?;
  }
  require_no_wal(&copy)?;
  sync_file(&copy)?;
  let kept = beside(live, BEFORE_UPGRADE, label.created_at, ".duckdb")?;
  publish_without_replacing(&copy, &kept)
    .map_err(worker("name the backup before an upgrade"))?;
  // Or a power loss could undo the name after the upgrade is written.
  if let Some(folder) = kept.parent() {
    sync_directory(folder)?;
  }
  Ok(kept)
}

/// Only the newest backup from before an upgrade stays. One that cannot be removed
/// is found again after the next upgrade.
fn remove_others(live: &Path, kept: &Path) -> io::Result<()> {
  let Some((folder, name)) = live.parent().zip(live.file_stem()) else {
    return Ok(());
  };
  let prefix = format!("{}-{BEFORE_UPGRADE}-", name.to_string_lossy());
  for entry in fs::read_dir(folder)? {
    let path = entry?.path();
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    if path != kept && name.starts_with(&prefix) && name.ends_with(".duckdb") {
      fs::remove_file(&path)?;
    }
  }
  Ok(())
}

/// Read where the live database came from, for [`stage`].
pub(crate) async fn origin(
  database: &NativeDatabase,
) -> Result<Origin, NativeDatabaseError> {
  database
    .request_read(NativeCancellation::new(), |context| {
      let (_, _, _, source_schema_sha256, source_rows, _) =
        read_metadata_row(context.connection())?;
      Ok(Origin {
        source_schema_sha256,
        source_rows,
      })
    })
    .await
}

/// Copy `backup` beside `live`, bring it to the current schema and read all of it,
/// so that a damaged backup is found before anything is replaced.
///
/// The copy is in the live database's spill scope, which its owner clears when it
/// next opens the file, so an interrupted restore leaves nothing behind.
pub(crate) fn stage(
  backup: &Path,
  live: &Path,
  origin: &Origin,
) -> Result<StagedRestore, BackupError> {
  let folder = runtime_work(live).map_err(|error| BackupError::Database(error.into()))?;
  let path = folder.path().join("restore.duckdb");
  let bytes = copy_file(backup, &path)?;

  let contents = {
    let connection =
      open_database_with_storage_version(&path, AccessMode::ReadWrite, folder.path())
        .map_err(BackupError::Unreadable)?;
    let contents = read_contents(&connection, bytes)?;
    adopt(&connection, origin, folder.path()).map_err(BackupError::Unreadable)?;
    contents
  };
  require_no_wal(&path)
    .and_then(|()| sync_file(&path))
    .map_err(BackupError::Unreadable)?;
  Ok(StagedRestore {
    folder,
    path,
    contents,
  })
}

/// The claim refuses the live database before it is opened here: on Linux and macOS,
/// closing any handle to a file drops DuckDB's lock on it for the whole process.
fn copy_file(backup: &Path, to: &Path) -> Result<u64, BackupError> {
  // A missing file is not an unusable backup.
  fs::metadata(backup)?;
  let _claim = OpenClaim::acquire(backup).map_err(BackupError::Unreadable)?;
  // Not `fs::copy`, which would also copy a read-only attribute.
  Ok(io::copy(
    &mut File::open(backup)?,
    &mut File::create_new(to)?,
  )?)
}

fn adopt(
  connection: &Connection,
  origin: &Origin,
  folder: &Path,
) -> Result<(), NativeDatabaseError> {
  let schema = get_native_schema();
  let from = schema_version(connection)?;
  let steps =
    schema
      .upgrade_path(from)
      .ok_or_else(|| NativeDatabaseError::IncompatibleSchema {
        expected: schema.version,
        actual: from,
      })?;
  connection
    .execute_batch(&format!("BEGIN TRANSACTION; DROP TABLE {BACKUP_TABLE}"))
    .map_err(|error| NativeDatabaseError::duckdb("begin to adopt a backup", error))?;
  apply_upgrade(connection, &schema, steps)?;
  connection
    .execute(
      &format!(
        "UPDATE {NATIVE_METADATA_TABLE} SET source_schema_sha256 = ?, source_rows = ?"
      ),
      params![origin.source_schema_sha256, origin.source_rows],
    )
    .and_then(|_| connection.execute_batch("COMMIT; CHECKPOINT"))
    .map_err(|error| NativeDatabaseError::duckdb("adopt a backup", error))?;

  let reference = create_work_database(&folder.join("schema.duckdb"), folder)?;
  schema.create_all(&reference)?;
  let columns = columns(connection)?;
  for expected in self::columns(&reference)? {
    if !columns.contains(&expected) {
      let (table, column, data_type, _) = expected;
      return Err(NativeDatabaseError::SchemaMismatch {
        table,
        detail: format!("the backup has no matching column {column} {data_type}"),
      });
    }
  }
  for table in schema.tables.iter().chain(schema.native_only_tables) {
    read_every_value(connection, table)?;
  }
  Ok(())
}

/// Table, column, type and whether it may be NULL.
fn columns(
  connection: &Connection,
) -> Result<Vec<(String, String, String, bool)>, NativeDatabaseError> {
  let read = || {
    connection
      .prepare(
        "SELECT table_name, column_name, data_type, is_nullable FROM duckdb_columns() \
         WHERE database_name = current_database() AND NOT internal",
      )?
      .query_map([], |row| {
        Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
      })?
      .collect::<Result<Vec<_>, _>>()
  };
  read().map_err(|error| NativeDatabaseError::duckdb("read the columns", error))
}

/// DuckDB verifies the checksum of a block when it reads it, and a count alone is
/// answered from the statistics.
fn read_every_value(
  connection: &Connection,
  table: &str,
) -> Result<(), NativeDatabaseError> {
  connection
    .query_row(
      &format!(
        "SELECT CAST(bit_xor(hash(r)) AS VARCHAR) FROM {} AS r",
        quote_identifier(table)
      ),
      [],
      |row| row.get::<_, Option<String>>(0),
    )
    .map(|_| ())
    .map_err(|error| NativeDatabaseError::duckdb("read all of a backup", error))
}

/// Put `staged` in the place of `live` and keep `live` beside it as a backup with
/// `label`. The caller has closed the live database and lets nobody open it.
pub(crate) fn exchange(
  staged: StagedRestore,
  live: &Path,
  label: &BackupLabel,
) -> Result<PathBuf, NativeDatabaseError> {
  let claim = OpenClaim::acquire(live)?;
  {
    let connection = open_database_with_storage_version_under(
      &claim,
      live,
      AccessMode::ReadWrite,
      staged.folder.path(),
    )?;
    write_label(&connection, BACKUP_TABLE, label)?;
    connection.execute_batch("CHECKPOINT").map_err(|error| {
      NativeDatabaseError::duckdb("checkpoint the replaced database", error)
    })?;
  }
  // A log left beside the live name would be applied to the restored file.
  require_no_wal(live)?;
  sync_file(live)?;

  let previous = beside(live, "before-restore", label.created_at, ".duckdb")?;
  publish_without_replacing(live, &previous)
    .map_err(worker("keep the replaced database"))?;
  if let Err(error) = fs::rename(&staged.path, live) {
    // Where hard links work it is a second name of the live file, not a copy.
    if let Err(error) = fs::remove_file(&previous) {
      log_warn!(
        "could not remove the backup of a restore that failed",
        "native_database::backup::exchange",
        Some(format!("{}: {error}", previous.display()))
      );
    }
    return Err(worker("replace the database")(error));
  }
  sync_restored(live);
  Ok(previous)
}

/// A failure is only logged: the restore is done, both files are complete, and the
/// caller has to learn where the old history is.
fn sync_restored(live: &Path) {
  if let Some(folder) = live.parent()
    && let Err(error) = sync_directory(folder)
  {
    log_warn!(
      "could not sync the folder after a restore",
      "native_database::backup::sync_restored",
      Some(error.to_string())
    );
  }
}

/// Whether the next start would open this history, or version 1.x would. It does what
/// a start does, so it can upgrade the database and repair the marker: only trying
/// tells an old history from one whose upgrade fails.
fn can_be_opened(paths: &AuthorityPaths) -> bool {
  if let Err(NativeSchemaUpgradeError::Unclaimed(_)) =
    upgrade_selected_native_database(paths, get_native_schema())
  {
    return true;
  }
  let facts = observe_authority(paths, NATIVE_SCHEMA_VERSION);
  let opens = || opens(&paths.native_database, NATIVE_SCHEMA_VERSION);
  match inspect_authority(&facts) {
    AuthorityState::NativeSelected => opens(),
    AuthorityState::Inconsistent {
      recovery: AuthorityRecovery::RepairSelectionMarkerFromNativeMetadata,
      ..
    } => {
      // A database whose upgrade failed gets its marker too, and still does not open.
      repair_authority_marker(paths).is_ok()
        && inspect_authority(&observe_authority(paths, NATIVE_SCHEMA_VERSION))
          == AuthorityState::NativeSelected
        && opens()
    }
    // Without a selection the SQLite history is still the one that counts, and only
    // 1.x can open or convert it.
    _ => {
      facts.source_database_present
        && facts.marker == MarkerFacts::Absent
        && !matches!(
          facts.native_metadata,
          NativeMetadataFacts::Present {
            state: NativeState::Selected,
            ..
          } | NativeMetadataFacts::Legacy {
            state: NativeState::Selected,
            ..
          }
        )
    }
  }
}

pub(crate) fn set_aside(
  paths: &AuthorityPaths,
  at: DateTime<Utc>,
) -> Result<PathBuf, BackupError> {
  if can_be_opened(paths) {
    return Err(BackupError::HistoryUsable);
  }
  Ok(move_aside(paths, at)?.folder)
}

/// The files that have moved into `folder`, each with the path it came from.
struct Aside {
  folder: PathBuf,
  moved: Vec<(PathBuf, PathBuf)>,
}

impl Aside {
  /// Each move is synced before the next one, so that a power loss cannot undo one
  /// and keep a later one.
  fn take(&mut self, file: &Path) -> Result<(), BackupError> {
    let Some(name) = file.file_name() else {
      return Ok(());
    };
    let to = self.folder.join(name);
    match fs::rename(file, &to) {
      Ok(()) => self.moved.push((file.to_owned(), to)),
      Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
      Err(error) => return Err(error.into()),
    }
    self.sync()
  }

  fn sync(&self) -> Result<(), BackupError> {
    for folder in self.folder.ancestors().take(2) {
      sync_directory(folder).map_err(|error| BackupError::Database(error.into()))?;
    }
    Ok(())
  }

  /// Puts everything back after `error`, the marker first, so that the error means
  /// that nothing has changed and a retry finds the whole history.
  fn undo(self, error: BackupError) -> BackupError {
    for (from, to) in self.moved.iter().rev() {
      // The rest stays too: the SQLite source must not come back alone.
      if let Err(stuck) = fs::rename(to, from) {
        return BackupError::HistorySplit {
          folder: self.folder,
          reason: format!("{error}; {stuck}"),
        };
      }
      if let Err(error) = self.sync() {
        log_warn!(
          "could not sync the folders while putting a history back",
          "native_database::backup::undo",
          Some(error.to_string())
        );
      }
    }
    // An empty folder that stays does no harm.
    let _ = fs::remove_dir(&self.folder);
    error
  }
}

fn move_aside(paths: &AuthorityPaths, at: DateTime<Utc>) -> Result<Aside, BackupError> {
  let live = &paths.native_database;
  let _claim = claim_if_present(live).map_err(|_| BackupError::HistoryUsable)?;

  let folder = beside(live, "unopened", at, "").map_err(BackupError::Unreadable)?;
  fs::create_dir(&folder)?;
  let mut aside = Aside {
    folder,
    moved: Vec::new(),
  };
  match move_files(paths, &mut aside) {
    Ok(()) => Ok(aside),
    Err(error) => Err(aside.undo(error)),
  }
}

/// In an order that never lets the next start create an empty history while a file
/// of the old one is still in its place.
fn move_files(paths: &AuthorityPaths, aside: &mut Aside) -> Result<(), BackupError> {
  let live = &paths.native_database;
  // What an interrupted conversion or creation left goes first: with nothing else
  // in place, a start would delete it.
  if let Some(data) = live.parent() {
    while let Some(work) =
      conversion_work_directory(data).map_err(BackupError::Unreadable)?
    {
      aside.take(&work)?;
    }
  }
  // Then the SQLite source: alone, it would look like a history that was never
  // converted.
  for file in [
    &paths.source_database,
    &sidecar_path(&paths.source_database, "-wal"),
    &sidecar_path(&paths.source_database, "-shm"),
    live,
    &sidecar_path(live, ".wal"),
  ] {
    aside.take(file)?;
  }
  // The marker goes last: until then the next start reports a problem.
  aside.take(&paths.marker)
}

/// An interruption after the old files have moved leaves an empty history, and one
/// before the marker is written leaves the gap that every start repairs.
pub(crate) fn restore_unopenable(
  paths: &AuthorityPaths,
  backup: &Path,
  at: DateTime<Utc>,
) -> Result<Restored, BackupError> {
  // Before the copy is staged, because opening the database clears its spill scope.
  if can_be_opened(paths) {
    return Err(BackupError::HistoryUsable);
  }
  let live = &paths.native_database;
  // What a history without a SQLite source records.
  let origin = Origin {
    source_schema_sha256: String::new(),
    source_rows: 0,
  };
  let staged = stage(backup, live, &origin)?;
  let aside = move_aside(paths, at)?;
  if let Err(error) = fs::rename(&staged.path, live) {
    return Err(aside.undo(error.into()));
  }
  // The marker's own sync does not run when writing it fails.
  sync_restored(live);
  if let Err(error) = repair_authority_marker(paths) {
    // The restore is done, and the caller has to learn where the old files are.
    log_warn!(
      "could not write the authority marker after a restore; the next start does",
      "native_database::backup::restore_unopenable",
      Some(error.to_string())
    );
  }
  Ok(Restored {
    contents: staged.contents,
    previous: aside.folder,
  })
}

/// `<name of live>-<what>-<time><extension>` in the folder of `live`.
fn beside(
  live: &Path,
  what: &str,
  at: DateTime<Utc>,
  extension: &str,
) -> Result<PathBuf, NativeDatabaseError> {
  let mut name = live
    .file_stem()
    .ok_or_else(|| NativeDatabaseError::Unavailable {
      path: live.to_owned(),
    })?
    .to_owned();
  let time = at.format("%Y%m%dT%H%M%S%3fZ");
  name.push(format!("-{what}-{time}{extension}"));
  Ok(live.with_file_name(name))
}

fn worker<E: std::fmt::Display>(
  context: &'static str,
) -> impl FnOnce(E) -> NativeDatabaseError {
  move |error| NativeDatabaseError::Worker {
    message: format!("failed to {context}: {error}"),
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_file_that_cannot_be_put_back_keeps_the_earlier_ones_with_it() {
    let data = tempfile::tempdir().unwrap();
    let folder = data.path().join("aside");
    fs::create_dir(&folder).unwrap();
    let mut aside = Aside {
      folder: folder.clone(),
      moved: Vec::new(),
    };
    for name in ["source", "native", "marker"] {
      fs::write(data.path().join(name), name).unwrap();
      aside.take(&data.path().join(name)).unwrap();
    }
    fs::remove_file(folder.join("native")).unwrap();

    let error = aside.undo(BackupError::HistoryUsable);
    assert!(
      matches!(&error, BackupError::HistorySplit { folder: at, .. } if *at == folder),
      "{error:?}"
    );
    assert!(data.path().join("marker").exists());
    assert!(folder.join("source").exists());
  }
}
