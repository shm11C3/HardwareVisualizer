//! Canonical table definitions for Core's own tests.
//!
//! Every module that exercises a query against an in-memory database used
//! to carry its own hand-written `CREATE TABLE` copy of the shipped
//! migration. Five copies of `cooling_daily_summary` meant that adding a
//! column (#2045 added seventeen) broke unrelated test modules one at a
//! time, and - worse - that a copy could silently drift from the shipped
//! schema and keep passing.
//!
//! The DDL still lives here rather than being read from the migration set
//! itself, which belongs to the App of 1.x. The tests in
//! `tests/sqlite_migrations/` apply that set and insert against the result; they
//! do not compare it with these definitions.

/// `DATA_ARCHIVE` as the cooling queries read it: the columns migrations
/// 1, 9 and 10 leave behind. Deliberately not the full archive table -
/// the GPU and non-CPU power columns are irrelevant here and only make
/// the fixtures noisier.
pub(crate) const DATA_ARCHIVE_DDL: &str = "CREATE TABLE DATA_ARCHIVE (
  id INTEGER PRIMARY KEY,
  cpu_avg REAL,
  cpu_temperature_avg REAL,
  cpu_temperature_max REAL,
  cpu_temperature_min REAL,
  cpu_power_avg REAL,
  cpu_power_max REAL,
  cpu_power_min REAL,
  timestamp DATETIME
)";

/// `AMBIENT_ARCHIVE` as migration 15 creates it (#2043): row-per-source,
/// temperature NOT NULL, humidity nullable.
pub(crate) const AMBIENT_ARCHIVE_DDL: &str = "CREATE TABLE AMBIENT_ARCHIVE (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  source TEXT NOT NULL,
  temperature REAL NOT NULL,
  humidity REAL,
  timestamp DATETIME NOT NULL
)";

/// The one-minute fan-speed archive (migration 17): row-per-fan, both
/// value columns NOT NULL because a row exists only for a reading that
/// was actually taken.
pub(crate) const FAN_ARCHIVE_DDL: &str = "CREATE TABLE FAN_ARCHIVE (
  id INTEGER PRIMARY KEY,
  source TEXT NOT NULL,
  rpm INTEGER NOT NULL,
  timestamp DATETIME NOT NULL
)";

/// Create each of `tables` on `pool`.
pub(crate) async fn create_tables(pool: &sqlx::SqlitePool, tables: &[&'static str]) {
  for ddl in tables {
    sqlx::query(*ddl)
      .execute(pool)
      .await
      .expect("test schema DDL must apply");
  }
}
