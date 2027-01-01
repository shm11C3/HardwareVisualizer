//! Backup and restore (#3314): the history and the settings in one file.
//!
//! The file is a native database of its own: every table of the history, plus one
//! with the settings document, the version of the app and the time. It is made by
//! the live database owner, so recording continues and the copy is one moment.
//!
//! A restore replaces the history. The replaced one stays beside it as a backup
//! that can be restored in turn. The settings belong to the caller, who writes
//! what [`settings_after_restore`] returns.
//!
//! A backup contains process names, drive names and the key that identifies the
//! drives. Say so before the user shares it.

use std::io;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use serde_json::{Map, Value};
use tempfile::NamedTempFile;
use tokio::io::AsyncWriteExt;

use crate::database::dispatch::{self, DispatchError, NativeOnly};
use crate::database::native_database::{
  AuthorityPaths, NativeDatabaseError, NativeSchemaUpgradeError,
  NativeSchemaUpgradeOutcome, backup as native, kept,
};

pub type SettingsDocument = Map<String, Value>;

/// What a backup says about itself beside the history.
#[derive(Debug, Clone, PartialEq)]
pub struct BackupLabel {
  pub app_version: String,
  pub created_at: DateTime<Utc>,
  /// The whole `settings.json`, also the values that a restore leaves out.
  pub settings: SettingsDocument,
  /// The order and visibility of the panels of Performance, which the app keeps
  /// outside `settings.json`. Only the app knows what is in it.
  pub panels: Option<Value>,
}

/// What to show the user before a restore.
#[derive(Debug, Clone, PartialEq)]
pub struct BackupContents {
  pub label: BackupLabel,
  pub bytes: u64,
  /// `None` when nothing was recorded.
  pub recorded: Option<RecordedPeriod>,
}

/// The first and the last recorded minute.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecordedPeriod {
  pub first: DateTime<Utc>,
  pub last: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Restored {
  pub contents: BackupContents,
  /// The history from before the restore. A backup, except after
  /// [`restore_unopenable`].
  pub previous: PathBuf,
}

/// A history that was replaced and stays beside the live one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeptHistory {
  pub path: PathBuf,
  pub reason: KeptReason,
  /// When it was replaced.
  pub at: DateTime<Utc>,
  pub bytes: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeptReason {
  /// Replaced by [`restore_backup`]. A backup.
  Restore,
  /// From before [`upgrade_with_backup`]. A backup.
  Upgrade,
  /// The folder of a history that could not be opened. Not a backup.
  Unopened,
}

#[derive(Debug, thiserror::Error)]
pub enum BackupError {
  #[error(transparent)]
  Database(#[from] DispatchError),
  #[error("the file is not a usable backup: {0}")]
  Unreadable(#[source] NativeDatabaseError),
  #[error("the backup was made by a newer version of the app ({app_version})")]
  NewerVersion { app_version: String },
  #[error("the backup cannot replace a database that is in use")]
  DestinationInUse,
  #[error("the current history is in use or can be opened")]
  HistoryUsable,
  /// Setting a history aside failed, and so did putting it back. Tell the user the
  /// folder: until its files are moved back by hand the history is incomplete.
  #[error("a part of the history is left in {}: {reason}", folder.display())]
  HistorySplit { folder: PathBuf, reason: String },
  #[error("the backup file could not be read or written: {0}")]
  File(#[from] io::Error),
}

/// Write the current history and `label` to `destination`.
///
/// The file appears under its name only once it is complete. An error leaves an
/// existing file as it was. To cancel, drop the future.
pub async fn create_backup(
  label: BackupLabel,
  destination: &Path,
) -> Result<NativeOnly<()>, BackupError> {
  let snapshot = match dispatch::backup::snapshot(label).await? {
    NativeOnly::NeedsNativeDatabase => return Ok(NativeOnly::NeedsNativeDatabase),
    NativeOnly::Available(snapshot) => snapshot,
  };

  let folder = destination.parent().unwrap_or(Path::new("."));
  let (file, temporary) = NamedTempFile::new_in(folder)?.into_parts();
  let mut file = tokio::fs::File::from_std(file);
  let mut source = tokio::fs::File::open(snapshot.path()).await?;
  tokio::io::copy(&mut source, &mut file).await?;
  // `flush` is what reports a write that failed in the background.
  file.flush().await?;
  file.sync_all().await?;
  // Windows cannot rename a file that is still open.
  drop(file.into_std().await);

  // On Unix nothing else would stop a rename over the live history.
  let _unused =
    native::claim_if_present(destination).map_err(|_| BackupError::DestinationInUse)?;
  temporary
    .persist(destination)
    .map_err(|error| BackupError::File(error.error))?;
  Ok(NativeOnly::Available(()))
}

/// Bring the history up to the schema of this version at the start of the app, and
/// first keep it as a backup, because the version before cannot open it afterwards.
///
/// The backup is beside the database as `<name>-before-upgrade-<time>.duckdb`. It
/// replaces the one of the upgrade before. When it cannot be made, for example on a
/// full disk, the reason is logged and the upgrade goes on. When the upgrade fails
/// and the history is as it was, no new backup stays, and it is tried once more in
/// the room that this leaves.
///
/// Blocking, and before anything opens the database.
pub fn upgrade_with_backup(
  paths: &AuthorityPaths,
  label: &BackupLabel,
) -> Result<NativeSchemaUpgradeOutcome, NativeSchemaUpgradeError> {
  native::upgrade_with_backup(paths, label)
}

/// The replaced histories, the newest one first. Blocking.
pub fn kept_histories(paths: &AuthorityPaths) -> io::Result<Vec<KeptHistory>> {
  kept::list(&paths.native_database)
}

/// Delete one of [`kept_histories`] for good, after the user has confirmed. Any
/// other path is refused. Blocking.
pub fn remove_kept_history(paths: &AuthorityPaths, path: &Path) -> io::Result<()> {
  kept::remove(&paths.native_database, path)
}

/// Read what `backup` contains, without changing anything.
pub async fn read_backup(backup: &Path) -> Result<BackupContents, BackupError> {
  let backup = backup.to_owned();
  blocking(move || native::read(&backup)).await
}

/// Replace the history with the one in `backup`. `current` labels the backup that
/// is kept of the replaced history.
///
/// The backup is checked and brought to the current schema in a copy first, so an
/// unusable one changes nothing. Readers and writers of the database wait while
/// the files are exchanged. Once that has started it runs to its end, also when
/// this future is dropped.
///
/// Afterwards write [`settings_after_restore`] and restart the app: the workers
/// hold the old retention and the old key for the identity of drives, and under
/// that key every drive would be recorded as a new one.
pub async fn restore_backup(
  backup: &Path,
  current: BackupLabel,
) -> Result<NativeOnly<Restored>, BackupError> {
  let (live, origin) = match dispatch::backup::live_origin().await? {
    NativeOnly::NeedsNativeDatabase => return Ok(NativeOnly::NeedsNativeDatabase),
    NativeOnly::Available(live) => live,
  };
  let backup = backup.to_owned();
  let staged = blocking(move || native::stage(&backup, &live, &origin)).await?;
  let contents = staged.contents().clone();
  let previous = dispatch::backup::exchange(staged, current).await?;
  Ok(NativeOnly::Available(Restored { contents, previous }))
}

/// Move the files of a history that cannot be opened into a folder beside them and
/// return it, so that the app can start with an empty history. Nothing is deleted:
/// the files keep their names and work again when they are moved back.
/// When one of them cannot be moved, the others are put back, and if that fails too
/// the error is [`BackupError::HistorySplit`].
///
/// Call it only after opening has failed and the user has confirmed, and before
/// anything opens the database. A history that is open or can be opened is refused,
/// also one that first needs the upgrade or the marker repair of a start, which this
/// then does, and one that 1.x has not converted yet.
/// On Linux and macOS nothing here notices a second process that has it open.
pub async fn set_history_aside(
  paths: &AuthorityPaths,
  at: DateTime<Utc>,
) -> Result<PathBuf, BackupError> {
  let paths = paths.clone();
  blocking(move || native::set_aside(&paths, at)).await
}

/// [`restore_backup`] for a history that cannot be opened, under the conditions of
/// [`set_history_aside`]. The files of that history are not a backup, so
/// [`Restored::previous`] is the folder they were moved to.
///
/// The backup is checked before anything moves. Open the database afterwards the
/// way the app does at its start, and write [`settings_after_restore`] first.
pub async fn restore_unopenable(
  paths: &AuthorityPaths,
  backup: &Path,
  at: DateTime<Utc>,
) -> Result<Restored, BackupError> {
  let (paths, backup) = (paths.clone(), backup.to_owned());
  blocking(move || native::restore_unopenable(&paths, &backup, at)).await
}

async fn blocking<T: Send + 'static>(
  work: impl FnOnce() -> Result<T, BackupError> + Send + 'static,
) -> Result<T, BackupError> {
  tokio::task::spawn_blocking(work)
    .await
    .map_err(|error| BackupError::File(io::Error::other(error)))?
}

/// Top-level keys of `settings.json` that describe one PC or one installation, or
/// that need the user's consent there. A restore keeps the ones it finds.
const SETTINGS_OF_THIS_PC: &[&str] = &[
  // The version of the app that last wrote the file.
  "version",
  // Bluetooth meter in reach of this PC.
  "environmentalSensors",
  // Asks for administrator rights at every start.
  "elevatedStartupMode",
  "trayWidget",
  // The image files are not in a backup.
  "selectedBackgroundImg",
  // Consent, and a random identity that two PCs must not share.
  "productAnalytics",
  "externalComponentGuidance",
  "externalAccess",
  "nsisMigrationNoticeDismissed",
];

/// The settings to save after a restore: those of the backup, except for the ones
/// that belong to this PC, which stay as they are in `current`.
///
/// The key that identifies drives always comes from the backup, because the drives
/// in the restored history are recorded under it.
pub fn settings_after_restore(
  current: &SettingsDocument,
  backup: SettingsDocument,
) -> SettingsDocument {
  let mut settings = backup;
  for key in SETTINGS_OF_THIS_PC {
    match current.get(*key) {
      Some(value) => settings.insert((*key).to_owned(), value.clone()),
      None => settings.remove(*key),
    };
  }
  settings
}

#[cfg(test)]
mod tests {
  use super::*;
  use serde_json::json;

  fn document(value: Value) -> SettingsDocument {
    match value {
      Value::Object(document) => document,
      other => panic!("not an object: {other}"),
    }
  }

  #[test]
  fn settings_of_this_pc_stay_and_the_others_come_from_the_backup() {
    let current = document(json!({
      "theme": "light",
      "onlyHere": true,
      "elevatedStartupMode": false,
      "productAnalytics": { "consent": "denied" },
      "storageHealthIdentity": { "hashKey": "this-pc" },
    }));
    let backup = document(json!({
      "theme": "dark",
      "fromANewerApp": 1,
      "hardwareArchive": { "retentionDays": 365 },
      "elevatedStartupMode": true,
      "productAnalytics": { "consent": "granted", "seed": "other-pc" },
      "externalAccess": { "enabled": true, "confirmedVersion": 1 },
      "environmentalSensors": { "switchbotMeterEnabled": true },
      "storageHealthIdentity": { "hashKey": "backup" },
    }));

    assert_eq!(
      Value::Object(settings_after_restore(&current, backup)),
      json!({
        "theme": "dark",
        "fromANewerApp": 1,
        "hardwareArchive": { "retentionDays": 365 },
        "elevatedStartupMode": false,
        "productAnalytics": { "consent": "denied" },
        "storageHealthIdentity": { "hashKey": "backup" },
      })
    );
  }
}
