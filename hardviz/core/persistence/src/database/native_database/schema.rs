//! The types that describe the stable native schema.
//!
//! This module gives the shape of a definition: which tables exist, in which
//! order they may be created, and how each `id` column gets its values. The definition itself is
//! [`crate::database::native_schema`]. Callers pass it in, so a test can run
//! the same code against an older or altered schema.

use duckdb::Connection;

use super::NativeDatabaseError;

/// How a table's `id` is given out. Databases that 1.x converted keep the rule
/// SQLite had for the table. See `NativeTransactionContext::next_id` for the
/// contract each mode has to reproduce.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NativeIdentityMode {
  /// One more than the highest id in the table, as SQLite's `INTEGER PRIMARY
  /// KEY`: the id of a deleted highest row is given out again.
  RowId,
  /// One more than the highest id ever given out, as SQLite's `AUTOINCREMENT`.
  AutoIncrement,
  /// [`Self::AutoIncrement`] for a table that an upgrade step added
  /// (ADR 0030): the upgrade may start its ids from the table's current
  /// maximum, zero for an empty table.
  NativeOnly,
}

impl NativeIdentityMode {
  /// The allocation rule `__hv_native_identities.mode` records for this mode.
  pub(super) fn stored_mode(self) -> &'static str {
    match self {
      Self::RowId => "rowid",
      Self::AutoIncrement | Self::NativeOnly => "autoincrement",
    }
  }
}

/// One ordered native schema step: the DDL that takes a database recorded at
/// `from` to `to`.
///
/// Databases in use already hold the result of a released step, so it never
/// changes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NativeSchemaUpgrade {
  pub from: u32,
  pub to: u32,
  pub sql: &'static str,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NativeIdentity {
  pub table: &'static str,
  pub column: &'static str,
  pub mode: NativeIdentityMode,
}

#[derive(Clone, Copy, Debug)]
pub struct NativeSchemaDefinition {
  /// The version every path below produces: fresh creation and the
  /// startup upgrade of an existing selected database.
  pub version: u32,
  /// Baseline DDL, executed once against the empty destination. It describes
  /// the first version of the upgrade chain (`upgrades[0].from`), or
  /// `version` itself when there are no upgrades.
  pub sql: &'static str,
  /// The tables of the baseline DDL, ordered so a table is created after the
  /// tables its foreign keys reference.
  pub tables: &'static [&'static str],
  /// The tables that an upgrade step added. SQLite never had them (ADR 0030).
  pub native_only_tables: &'static [&'static str],
  pub identities: &'static [NativeIdentity],
  /// Contiguous ordered steps after the baseline: each step's `from` is the
  /// previous step's `to`, and the last `to` is `version`. Every path runs
  /// `sql` and then these steps, so fresh and upgraded files share
  /// one DDL source.
  pub upgrades: &'static [NativeSchemaUpgrade],
}

impl NativeSchemaDefinition {
  /// The steps that take a database recorded at `from` to [`Self::version`],
  /// or `None` when `from` is not on a contiguous chain that ends there. An
  /// empty slice means `from` already is the current version.
  pub(super) fn upgrade_path(&self, from: u32) -> Option<&'static [NativeSchemaUpgrade]> {
    let upgrades = self.upgrades;
    let contiguous = upgrades.windows(2).all(|pair| pair[0].to == pair[1].from)
      && upgrades.iter().all(|step| step.from < step.to)
      && upgrades.last().is_none_or(|last| last.to == self.version);
    if !contiguous {
      return None;
    }
    if from == self.version {
      return Some(&[]);
    }
    let start = upgrades.iter().position(|step| step.from == from)?;
    Some(&upgrades[start..])
  }

  /// Every step after the baseline DDL, for a path that builds the schema
  /// from nothing (fresh creation and finalization).
  pub(super) fn steps_after_baseline(
    &self,
  ) -> Result<&'static [NativeSchemaUpgrade], NativeDatabaseError> {
    let baseline = self.upgrades.first().map_or(self.version, |step| step.from);
    self.upgrade_path(baseline).ok_or_else(|| {
      NativeDatabaseError::InvalidSchemaDefinition {
        detail: format!(
          "the upgrade steps do not form a contiguous chain from {baseline} to {}",
          self.version
        ),
      }
    })
  }

  /// Run the baseline DDL and then every upgrade step, so a schema built from
  /// nothing is the same one an upgraded database ends up with.
  pub(super) fn create_all(
    &self,
    connection: &Connection,
  ) -> Result<(), NativeDatabaseError> {
    let steps = self.steps_after_baseline()?;
    connection
      .execute_batch(self.sql)
      .map_err(|error| NativeDatabaseError::duckdb("create the native schema", error))?;
    apply_upgrade_steps(connection, steps)
  }
}

/// Execute `steps` in order on `connection`, inside whatever transaction the
/// caller holds.
pub(super) fn apply_upgrade_steps(
  connection: &Connection,
  steps: &[NativeSchemaUpgrade],
) -> Result<(), NativeDatabaseError> {
  for step in steps {
    connection.execute_batch(step.sql).map_err(|error| {
      NativeDatabaseError::duckdb("apply a native schema upgrade step", error)
    })?;
  }
  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;

  fn definition(
    version: u32,
    upgrades: &'static [NativeSchemaUpgrade],
  ) -> NativeSchemaDefinition {
    NativeSchemaDefinition {
      version,
      sql: "",
      tables: &[],
      native_only_tables: &[],
      identities: &[],
      upgrades,
    }
  }

  const fn step(from: u32, to: u32) -> NativeSchemaUpgrade {
    NativeSchemaUpgrade { from, to, sql: "" }
  }

  #[test]
  fn a_contiguous_chain_upgrades_from_any_version_on_it() {
    static CHAIN: &[NativeSchemaUpgrade] = &[step(1, 2), step(2, 3)];
    let schema = definition(3, CHAIN);

    assert_eq!(schema.upgrade_path(1), Some(CHAIN));
    assert_eq!(schema.upgrade_path(2), Some(&CHAIN[1..]));
    assert_eq!(schema.upgrade_path(3), Some(&[][..]));
    assert_eq!(schema.steps_after_baseline().unwrap(), CHAIN);
  }

  #[test]
  fn a_version_off_the_chain_has_no_upgrade_path() {
    static CHAIN: &[NativeSchemaUpgrade] = &[step(1, 2)];
    let schema = definition(2, CHAIN);

    // Older than the baseline, and newer than this build.
    assert_eq!(schema.upgrade_path(0), None);
    assert_eq!(schema.upgrade_path(4), None);
  }

  #[test]
  fn a_chain_with_a_gap_or_a_wrong_end_has_no_upgrade_path() {
    static GAP: &[NativeSchemaUpgrade] = &[step(1, 2), step(3, 4)];
    static SHORT: &[NativeSchemaUpgrade] = &[step(1, 2)];
    static BACKWARDS: &[NativeSchemaUpgrade] = &[step(2, 1)];

    for schema in [
      definition(4, GAP),
      definition(3, SHORT),
      definition(1, BACKWARDS),
    ] {
      assert_eq!(schema.upgrade_path(1), None);
      assert!(matches!(
        schema.steps_after_baseline(),
        Err(NativeDatabaseError::InvalidSchemaDefinition { .. })
      ));
    }
  }

  #[test]
  fn a_definition_without_upgrades_is_its_own_baseline() {
    let schema = definition(1, &[]);

    assert_eq!(schema.upgrade_path(1), Some(&[][..]));
    assert_eq!(schema.upgrade_path(0), None);
    assert_eq!(schema.steps_after_baseline().unwrap(), &[][..]);
  }
}
