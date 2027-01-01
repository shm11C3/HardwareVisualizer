//! What a native database records about itself: its state, its schema and storage
//! versions, and the highest id given out in every table.

use duckdb::Connection;

use super::NativeDatabaseError;
use super::schema::NativeIdentity;

pub(super) const NATIVE_METADATA_TABLE: &str = "__hv_native_metadata";
pub(super) const NATIVE_IDENTITY_TABLE: &str = "__hv_native_identities";
/// A database that 1.x converted from SQLite and did not start to use yet. This
/// app only recognizes it, as a part of an unfinished conversion.
pub(super) const FINALIZED_UNSELECTED: &str = "finalized_unselected";
pub(super) const SELECTED: &str = "selected";

pub(super) fn quote_identifier(identifier: &str) -> String {
  format!("\"{}\"", identifier.replace('"', "\"\""))
}

/// The largest id `identity`'s table holds, or zero when it is empty.
pub(super) fn identity_maximum(
  connection: &Connection,
  identity: &NativeIdentity,
) -> Result<i64, NativeDatabaseError> {
  connection
    .query_row(
      &format!(
        "SELECT COALESCE(MAX({}), 0) FROM {}",
        quote_identifier(identity.column),
        quote_identifier(identity.table)
      ),
      [],
      |row| row.get(0),
    )
    .map_err(|error| {
      NativeDatabaseError::duckdb("read the native identity maximum", error)
    })
}

pub(super) fn insert_identity(
  connection: &Connection,
  identity: &NativeIdentity,
  high_water: i64,
) -> Result<(), NativeDatabaseError> {
  connection
    .execute(
      &format!(
        "INSERT INTO {} VALUES (?, ?, ?, ?)",
        quote_identifier(NATIVE_IDENTITY_TABLE)
      ),
      duckdb::params![
        identity.table,
        identity.column,
        identity.mode.stored_mode(),
        high_water
      ],
    )
    .map(|_| ())
    .map_err(|error| {
      NativeDatabaseError::duckdb("write the native identity metadata", error)
    })
}
