//! Every way a database file is opened, except by its owner ([`super::runtime`]).

use std::fs;
use std::ops::{Deref, DerefMut};
use std::path::{Path, PathBuf};

use duckdb::{AccessMode, Connection};

use super::NativeDatabaseError;
use super::compatibility::native_config;
use super::runtime::OpenClaim;

/// A DuckDB connection opened under its file's in-process [`OpenClaim`].
///
/// The connection is declared before the claim so it closes first: the
/// claim must outlive every connection to the file it covers (#3069).
pub(super) struct ClaimedConnection {
  connection: Connection,
  _claim: OpenClaim,
}

impl Deref for ClaimedConnection {
  type Target = Connection;

  fn deref(&self) -> &Connection {
    &self.connection
  }
}

impl DerefMut for ClaimedConnection {
  fn deref_mut(&mut self) -> &mut Connection {
    &mut self.connection
  }
}

/// Open an existing database file, claiming it first.
///
/// Fails with [`NativeDatabaseError::AlreadyOpen`] while any other instance
/// in this process - the live owner included - holds the file, on every
/// platform, instead of relying on DuckDB's lock, which does not refuse a
/// second instance in the same process on Linux and macOS.
pub(super) fn open_database(
  path: &Path,
  access_mode: AccessMode,
  spill: &Path,
) -> Result<ClaimedConnection, NativeDatabaseError> {
  open_claimed(path, access_mode, spill, false)
}

pub(super) fn open_database_with_storage_version(
  path: &Path,
  access_mode: AccessMode,
  spill: &Path,
) -> Result<ClaimedConnection, NativeDatabaseError> {
  open_claimed(path, access_mode, spill, true)
}

/// Open an existing database file under a claim the caller already holds,
/// for a caller that must keep the file claimed across more than one open.
pub(super) fn open_database_under(
  claim: &OpenClaim,
  path: &Path,
  access_mode: AccessMode,
  spill: &Path,
) -> Result<Connection, NativeDatabaseError> {
  open_with_pin(claim, path, access_mode, spill, false)
}

pub(super) fn open_database_with_storage_version_under(
  claim: &OpenClaim,
  path: &Path,
  access_mode: AccessMode,
  spill: &Path,
) -> Result<Connection, NativeDatabaseError> {
  open_with_pin(claim, path, access_mode, spill, true)
}

/// Create a new database file inside a work directory this process made.
///
/// A claim needs an existing file to identify, and nothing else can know
/// the path of a file that does not exist yet, so this is the one open that
/// takes none. It refuses a path that already exists, a dangling link
/// included, so it can never be used to reach a file another instance holds.
pub(super) fn create_work_database(
  path: &Path,
  spill: &Path,
) -> Result<Connection, NativeDatabaseError> {
  if fs::symlink_metadata(path).is_ok() {
    return Err(NativeDatabaseError::Verification {
      message: format!(
        "refusing to create {} because something already exists there",
        path.display()
      ),
    });
  }
  let config = native_config(AccessMode::ReadWrite, true)?;
  #[expect(
    clippy::disallowed_methods,
    reason = "the file does not exist yet, so there is no identity an `OpenClaim` could cover"
  )]
  let connection = Connection::open_with_flags(path, config)
    .map_err(|error| NativeDatabaseError::duckdb("create a work database", error))?;
  super::configure_spill(&connection, spill)?;
  Ok(connection)
}

fn open_claimed(
  path: &Path,
  access_mode: AccessMode,
  spill: &Path,
  pin_storage_version: bool,
) -> Result<ClaimedConnection, NativeDatabaseError> {
  let claim = OpenClaim::acquire(path)?;
  let connection = open_with_pin(&claim, path, access_mode, spill, pin_storage_version)?;
  Ok(ClaimedConnection {
    connection,
    _claim: claim,
  })
}

fn open_with_pin(
  claim: &OpenClaim,
  path: &Path,
  access_mode: AccessMode,
  spill: &Path,
  pin_storage_version: bool,
) -> Result<Connection, NativeDatabaseError> {
  let config = native_config(access_mode, pin_storage_version)?;
  let connection = claim.open(path, config, "open a native database")?;
  super::configure_spill(&connection, spill)?;
  Ok(connection)
}

pub(super) fn require_no_wal(database: &Path) -> Result<(), NativeDatabaseError> {
  let mut wal = database.as_os_str().to_os_string();
  wal.push(".wal");
  if PathBuf::from(&wal).exists() {
    return Err(NativeDatabaseError::Verification {
      message: format!(
        "a write-ahead log remains beside the native database: {}",
        PathBuf::from(wal).display()
      ),
    });
  }
  Ok(())
}
