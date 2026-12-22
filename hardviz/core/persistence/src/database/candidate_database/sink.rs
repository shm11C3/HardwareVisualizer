use std::fs::{self, OpenOptions};
use std::path::{Path, PathBuf};

use duckdb::arrow::array::{
  Array, BinaryArray, BinaryViewArray, Float64Array, Int64Array, LargeBinaryArray,
  LargeStringArray, StringArray, StringViewArray, UInt64Array,
};
use duckdb::arrow::record_batch::RecordBatch;
use duckdb::types::Value;
use duckdb::{
  AccessMode, Appender, Config, Connection, appender_params_from_iter, params,
};
use sha2::{Digest, Sha256};
use tempfile::TempDir;

use super::CandidateError;
use super::CandidateTableReport;
use super::cell::{
  CanonicalKind, Cell, MAX_BATCH_BYTES, RowBatch, SourceRow, TableDigest,
};
use super::encode_hex;
use super::source::{SourceSchema, TableSchema};

const METADATA_TABLE: &str = "__hv_snapshot_metadata";
const SOURCE_ORDINAL_COLUMN: &str = "__hv_source_ordinal";
const VERIFY_ROWS: u64 = 512;
const DUCKDB_STANDARD_VECTOR_SIZE: u64 = 2048;
const MAX_STREAMING_ROW_BYTES: u64 = MAX_BATCH_BYTES / DUCKDB_STANDARD_VECTOR_SIZE;
/// Upper bound on rows accumulated in a mixed-numeric staging table before
/// materializing and clearing it, preventing sparse/all-NULL tables from
/// creating an arbitrarily large staging sort.
const MAX_STAGED_MIXED_ROWS: usize = 8192;
const EXPECTED_DUCKDB_MAJOR_MINOR: (u64, u64) = (2, 0);

pub(super) struct CandidateSink {
  destination: PathBuf,
  database_path: PathBuf,
  connection: Option<Connection>,
  // Declared after `connection` so failure-path drop closes DuckDB before
  // TempDir removes the database and spill directory on Windows.
  directory: TempDir,
  schema_json: Vec<u8>,
  schema_digest: [u8; 32],
  tables: Vec<TableState>,
  current_table: usize,
}

pub(super) struct SinkValidation {
  pub(super) tables: Vec<CandidateTableReport>,
  pub(super) candidate_bytes: u64,
}

struct TableState {
  schema: TableSchema,
  next_ordinal: u64,
  row_count: u64,
  digest: Sha256,
  finished: bool,
}

impl CandidateSink {
  pub(super) fn create(
    destination: &Path,
    schema: &SourceSchema,
  ) -> Result<Self, CandidateError> {
    if destination.exists() {
      return Err(candidate_error(
        "reserve candidate destination",
        format!("destination already exists: {}", destination.display()),
      ));
    }
    let parent = destination
      .parent()
      .filter(|path| !path.as_os_str().is_empty())
      .ok_or_else(|| {
        candidate_error(
          "reserve candidate destination",
          "destination must have a parent",
        )
      })?;
    if !parent.is_dir() {
      return Err(candidate_error(
        "reserve candidate destination",
        format!("destination parent does not exist: {}", parent.display()),
      ));
    }
    validate_reserved_names(schema)?;

    let directory = tempfile::Builder::new()
      .prefix(".hardwarevisualizer-duckdb-candidate-")
      .tempdir_in(parent)
      .map_err(|error| candidate_error("reserve candidate work directory", error))?;
    let database_path = directory.path().join("snapshot.duckdb");
    let spill_path = directory.path().join("spill");
    fs::create_dir(&spill_path)
      .map_err(|error| candidate_error("create candidate spill directory", error))?;
    let config = candidate_config(AccessMode::ReadWrite)?;
    #[expect(
      clippy::disallowed_methods,
      reason = "creates the candidate inside the private temporary directory made just above, so no other instance can hold it"
    )]
    let connection = Connection::open_with_flags(&database_path, config)
      .map_err(|error| candidate_error("open DuckDB candidate", error))?;
    configure_spill(&connection, &spill_path)?;
    let version: String = connection
      .query_row("SELECT version()", [], |row| row.get(0))
      .map_err(|error| candidate_error("read DuckDB candidate version", error))?;
    if !is_compatible_duckdb_version(&version) {
      return Err(candidate_error(
        "verify DuckDB candidate version",
        format!(
          "expected {}.x, got {version}",
          format_major_minor(EXPECTED_DUCKDB_MAJOR_MINOR)
        ),
      ));
    }

    let schema_json = serde_json::to_vec(schema)
      .map_err(|error| candidate_error("encode source schema metadata", error))?;
    connection
      .execute_batch("BEGIN TRANSACTION")
      .map_err(|error| candidate_error("begin candidate transaction", error))?;
    connection
      .execute_batch(&format!(
        "CREATE TABLE {} (snapshot_kind VARCHAR NOT NULL, source_schema_json BLOB NOT NULL, source_schema_digest BLOB NOT NULL)",
        quote_identifier(METADATA_TABLE)
      ))
      .map_err(|error| candidate_error("create candidate metadata table", error))?;
    connection
      .execute(
        &format!(
          "INSERT INTO {} VALUES (?, ?, ?)",
          quote_identifier(METADATA_TABLE)
        ),
        params![
          "immutable_source_snapshot",
          &schema_json,
          schema.digest.as_slice()
        ],
      )
      .map_err(|error| candidate_error("write candidate metadata", error))?;

    for table in &schema.tables {
      connection
        .execute_batch(&create_table_sql(table))
        .map_err(|error| {
          candidate_error(format!("create candidate table {}", table.name), error)
        })?;
    }
    for (table_index, table) in schema.tables.iter().enumerate() {
      if has_mixed_columns(table) {
        connection
          .execute_batch(&create_staging_table_sql(table_index, table))
          .map_err(|error| {
            candidate_error(
              format!("create bounded staging table for {}", table.name),
              error,
            )
          })?;
      }
    }

    Ok(Self {
      destination: destination.to_owned(),
      database_path,
      connection: Some(connection),
      directory,
      schema_json,
      schema_digest: schema.digest,
      tables: schema
        .tables
        .iter()
        .cloned()
        .map(|schema| TableState {
          schema,
          next_ordinal: 0,
          row_count: 0,
          digest: Sha256::new(),
          finished: false,
        })
        .collect(),
      current_table: 0,
    })
  }

  /// Open a writer that reuses one DuckDB [`Appender`] across all batches of
  /// the next source table, flushing it once when [`TableWriter::finish`] is
  /// called.
  pub(super) fn table_writer(
    &mut self,
    table: &TableSchema,
  ) -> Result<TableWriter<'_>, CandidateError> {
    let state_index = self.current_state_index(table)?;
    let connection = self.connection.as_ref().ok_or_else(|| {
      candidate_error("write candidate batch", "candidate connection is closed")
    })?;
    let state = &mut self.tables[state_index];
    let appender = if has_mixed_columns(&state.schema) {
      TableAppender::Mixed {
        appender: None,
        staged_bytes: 0,
        staged_rows: 0,
      }
    } else {
      let appender = connection.appender(&state.schema.name).map_err(|error| {
        candidate_error(format!("open appender for {}", state.schema.name), error)
      })?;
      TableAppender::Direct {
        appender,
        buffered_bytes: 0,
      }
    };
    Ok(TableWriter {
      connection,
      state_index,
      state,
      current_table: &mut self.current_table,
      appender,
    })
  }

  pub(super) fn finish_and_validate(
    mut self,
    expected: &[TableDigest],
  ) -> Result<SinkValidation, CandidateError> {
    if self.current_table != self.tables.len() || expected.len() != self.tables.len() {
      return Err(candidate_error(
        "finish candidate snapshot",
        format!(
          "finished {} of {} tables with {} expected digests",
          self.current_table,
          self.tables.len(),
          expected.len()
        ),
      ));
    }
    for (state, expected) in self.tables.iter().zip(expected) {
      if !state.finished || state.schema.name != expected.name {
        return Err(candidate_error(
          "finish candidate snapshot",
          "table completion order does not match the source schema",
        ));
      }
    }

    let connection = self.connection.take().ok_or_else(|| {
      candidate_error(
        "finish candidate snapshot",
        "candidate connection is closed",
      )
    })?;
    connection
      .execute_batch("COMMIT; CHECKPOINT")
      .map_err(|error| {
        candidate_error("commit and checkpoint candidate snapshot", error)
      })?;
    drop(connection);
    require_no_wal(&self.database_path)?;

    let spill_path = self.directory.path().join("spill");
    let config = candidate_config(AccessMode::ReadOnly)?;
    #[expect(
      clippy::disallowed_methods,
      reason = "reopens the candidate in its private temporary directory, after the only connection to it was dropped"
    )]
    let reopened = Connection::open_with_flags(&self.database_path, config)
      .map_err(|error| candidate_error("reopen candidate read-only", error))?;
    configure_spill(&reopened, &spill_path)?;
    validate_metadata(&reopened, &self.schema_json, &self.schema_digest)?;
    let mut table_reports = Vec::with_capacity(self.tables.len());
    for (state, expected) in self.tables.iter().zip(expected) {
      let reopened = validate_table(&reopened, &state.schema, expected)?;
      table_reports.push(CandidateTableReport {
        name: state.schema.name.clone(),
        source_rows: expected.row_count,
        source_sha256: encode_hex(&expected.sha256),
        reopened_rows: reopened.row_count,
        reopened_sha256: encode_hex(&reopened.sha256),
      });
    }
    drop(reopened);
    require_no_wal(&self.database_path)?;

    let candidate_file = OpenOptions::new()
      .read(true)
      .write(true)
      .open(&self.database_path)
      .map_err(|error| candidate_error("open validated candidate for sync", error))?;
    candidate_file
      .sync_all()
      .map_err(|error| candidate_error("sync validated candidate", error))?;
    let candidate_bytes = candidate_file
      .metadata()
      .map_err(|error| candidate_error("measure validated candidate", error))?
      .len();
    drop(candidate_file);
    crate::database::native_database::publish::publish_without_replacing(
      &self.database_path,
      &self.destination,
    )
    .map_err(|error| {
      candidate_error(
        "publish validated candidate without replacement",
        format!("{}: {error}", self.destination.display()),
      )
    })?;
    drop(self.directory);
    Ok(SinkValidation {
      tables: table_reports,
      candidate_bytes,
    })
  }

  fn current_state_index(&self, table: &TableSchema) -> Result<usize, CandidateError> {
    let state = self.tables.get(self.current_table).ok_or_else(|| {
      candidate_error(
        "write candidate snapshot",
        "all source tables are already finished",
      )
    })?;
    if state.finished || state.schema != *table {
      return Err(candidate_error(
        "write candidate snapshot",
        format!(
          "received table {} while expecting {}",
          table.name, state.schema.name
        ),
      ));
    }
    Ok(self.current_table)
  }
}

fn has_mixed_columns(table: &TableSchema) -> bool {
  table
    .columns
    .iter()
    .any(|column| column.native_kind == CanonicalKind::IntegerOrReal)
}

fn staging_table_name(table_index: usize) -> String {
  format!("__hv_snapshot_stage_{table_index}")
}

fn staging_value_name(column_index: usize) -> String {
  format!("c{column_index:04}")
}

fn staging_tag_name(column_index: usize) -> String {
  format!("c{column_index:04}_tag")
}

fn staging_integer_name(column_index: usize) -> String {
  format!("c{column_index:04}_i")
}

fn staging_real_name(column_index: usize) -> String {
  format!("c{column_index:04}_r")
}

fn create_staging_table_sql(table_index: usize, table: &TableSchema) -> String {
  let mut columns = Vec::new();
  for (column_index, column) in table.columns.iter().enumerate() {
    if column.native_kind == CanonicalKind::IntegerOrReal {
      columns.push(format!(
        "{} UTINYINT NOT NULL",
        quote_identifier(&staging_tag_name(column_index))
      ));
      columns.push(format!(
        "{} BIGINT",
        quote_identifier(&staging_integer_name(column_index))
      ));
      columns.push(format!(
        "{} DOUBLE",
        quote_identifier(&staging_real_name(column_index))
      ));
    } else {
      columns.push(format!(
        "{} {}",
        quote_identifier(&staging_value_name(column_index)),
        duckdb_type(column.native_kind)
      ));
    }
  }
  columns.push(format!(
    "{} UBIGINT NOT NULL",
    quote_identifier(SOURCE_ORDINAL_COLUMN)
  ));
  format!(
    "CREATE TEMP TABLE {} ({})",
    quote_identifier(&staging_table_name(table_index)),
    columns.join(", ")
  )
}

pub(super) struct TableWriter<'a> {
  connection: &'a Connection,
  state_index: usize,
  state: &'a mut TableState,
  current_table: &'a mut usize,
  appender: TableAppender<'a>,
}

enum TableAppender<'a> {
  Direct {
    appender: Appender<'a>,
    buffered_bytes: u64,
  },
  Mixed {
    appender: Option<Appender<'a>>,
    staged_bytes: u64,
    staged_rows: usize,
  },
}

impl TableWriter<'_> {
  pub(super) fn write_batch(&mut self, batch: &RowBatch) -> Result<(), CandidateError> {
    let table = &self.state.schema;
    let expected_ordinal = self.state.next_ordinal;
    if batch.rows.len() > 512 {
      return Err(candidate_error(
        format!("write candidate table {}", table.name),
        format!("batch contains {} rows; maximum is 512", batch.rows.len()),
      ));
    }
    for (offset, row) in batch.rows.iter().enumerate() {
      let ordinal = expected_ordinal.checked_add(offset as u64).ok_or_else(|| {
        candidate_error(
          format!("write candidate table {}", table.name),
          "source ordinal overflowed u64",
        )
      })?;
      if row.ordinal != ordinal {
        return Err(candidate_error(
          format!("write candidate table {}", table.name),
          format!(
            "source ordinal {} is not the expected contiguous ordinal {}",
            row.ordinal, ordinal
          ),
        ));
      }
      if row.cells.len() != table.columns.len() {
        return Err(candidate_error(
          format!("write candidate table {}", table.name),
          format!(
            "row {} has {} cells for {} columns",
            row.ordinal,
            row.cells.len(),
            table.columns.len()
          ),
        ));
      }
    }

    let batch_bytes = estimate_batch_bytes(&self.state.schema, batch);
    match &mut self.appender {
      TableAppender::Direct {
        appender,
        buffered_bytes,
      } => {
        if *buffered_bytes > 0
          && buffered_bytes.saturating_add(batch_bytes) > MAX_BATCH_BYTES
        {
          appender.flush().map_err(|error| {
            candidate_error(
              format!("flush appender for {}", self.state.schema.name),
              error,
            )
          })?;
          *buffered_bytes = 0;
        }
        append_direct_batch(appender, &self.state.schema, batch)?;
        *buffered_bytes = buffered_bytes.saturating_add(batch_bytes);
        if *buffered_bytes >= MAX_BATCH_BYTES {
          appender.flush().map_err(|error| {
            candidate_error(
              format!("flush appender for {}", self.state.schema.name),
              error,
            )
          })?;
          *buffered_bytes = 0;
        }
      }
      TableAppender::Mixed {
        appender,
        staged_bytes,
        staged_rows,
      } => {
        if appender.is_some()
          && (staged_bytes.saturating_add(batch_bytes) > MAX_BATCH_BYTES
            || staged_rows.saturating_add(batch.rows.len()) > MAX_STAGED_MIXED_ROWS)
        {
          flush_mixed_staging(
            self.connection,
            self.state_index,
            &self.state.schema,
            appender,
            staged_bytes,
            staged_rows,
          )?;
        }
        let active = match appender {
          Some(active) => active,
          None => {
            let staging_name = staging_table_name(self.state_index);
            let opened = self
              .connection
              .appender_to_catalog_and_db(&staging_name, "temp", "main")
              .map_err(|error| {
                candidate_error(
                  format!(
                    "open bounded staging appender for {}",
                    self.state.schema.name
                  ),
                  error,
                )
              })?;
            appender.insert(opened)
          }
        };
        append_mixed_batch(active, &self.state.schema, batch)?;
        *staged_bytes = staged_bytes.saturating_add(batch_bytes);
        *staged_rows = staged_rows.saturating_add(batch.rows.len());
        if *staged_bytes >= MAX_BATCH_BYTES || *staged_rows >= MAX_STAGED_MIXED_ROWS {
          flush_mixed_staging(
            self.connection,
            self.state_index,
            &self.state.schema,
            appender,
            staged_bytes,
            staged_rows,
          )?;
        }
      }
    }

    for row in &batch.rows {
      row.update_digest(&mut self.state.digest);
      self.state.next_ordinal =
        self.state.next_ordinal.checked_add(1).ok_or_else(|| {
          candidate_error(
            format!("write candidate table {}", self.state.schema.name),
            "source ordinal overflowed u64",
          )
        })?;
      self.state.row_count = self.state.row_count.checked_add(1).ok_or_else(|| {
        candidate_error(
          format!("write candidate table {}", self.state.schema.name),
          "candidate row count overflowed u64",
        )
      })?;
    }
    Ok(())
  }

  pub(super) fn finish(mut self, expected: &TableDigest) -> Result<(), CandidateError> {
    match &mut self.appender {
      TableAppender::Direct {
        appender,
        buffered_bytes,
      } => {
        appender.flush().map_err(|error| {
          candidate_error(
            format!("flush appender for {}", self.state.schema.name),
            error,
          )
        })?;
        *buffered_bytes = 0;
      }
      TableAppender::Mixed {
        appender,
        staged_bytes,
        staged_rows,
      } => {
        flush_mixed_staging(
          self.connection,
          self.state_index,
          &self.state.schema,
          appender,
          staged_bytes,
          staged_rows,
        )?;
      }
    }
    drop(self.appender);

    let actual_digest: [u8; 32] = self.state.digest.clone().finalize().into();
    if expected.name != self.state.schema.name
      || expected.row_count != self.state.row_count
      || expected.sha256 != actual_digest
    {
      return Err(candidate_error(
        format!("finish candidate table {}", self.state.schema.name),
        "source count or tagged-cell digest changed between source and sink",
      ));
    }
    self.state.finished = true;
    *self.current_table += 1;
    Ok(())
  }
}

fn estimate_batch_bytes(table: &TableSchema, batch: &RowBatch) -> u64 {
  // Every appended row carries a mandatory 8-byte UBIGINT ordinal, and every
  // mixed-numeric column carries a mandatory 1-byte staging tag even when the
  // source cell is NULL.
  let fixed_row_overhead = 8_u64.saturating_add(
    table
      .columns
      .iter()
      .filter(|column| column.native_kind == CanonicalKind::IntegerOrReal)
      .count() as u64,
  );
  batch.rows.iter().fold(0_u64, |acc, row| {
    let row_bytes = row.cells.iter().fold(fixed_row_overhead, |row_acc, cell| {
      let bytes = match cell {
        Cell::Null => 0,
        Cell::Integer(_) | Cell::Real(_) => 8,
        Cell::Text(value) => value.len() as u64,
        Cell::Blob(value) => value.len() as u64,
      };
      row_acc.saturating_add(bytes)
    });
    acc.saturating_add(row_bytes)
  })
}

fn append_direct_batch(
  appender: &mut Appender<'_>,
  table: &TableSchema,
  batch: &RowBatch,
) -> Result<(), CandidateError> {
  for row in &batch.rows {
    let mut values = Vec::with_capacity(row.cells.len() + 1);
    for (cell, column) in row.cells.iter().zip(&table.columns) {
      values.push(
        direct_cell_value(cell, column.native_kind).map_err(|error| {
          candidate_error(format!("encode candidate row into {}", table.name), error)
        })?,
      );
    }
    values.push(Value::UBigInt(row.ordinal));
    appender
      .append_row(appender_params_from_iter(values))
      .map_err(|error| {
        candidate_error(format!("append candidate row into {}", table.name), error)
      })?;
  }
  Ok(())
}

fn append_mixed_batch(
  appender: &mut Appender<'_>,
  table: &TableSchema,
  batch: &RowBatch,
) -> Result<(), CandidateError> {
  for row in &batch.rows {
    let mut values = Vec::with_capacity(row.cells.len() * 3 + 1);
    for (cell, column) in row.cells.iter().zip(&table.columns) {
      if column.native_kind == CanonicalKind::IntegerOrReal {
        match cell {
          Cell::Null => {
            values.push(Value::UTinyInt(0));
            values.push(Value::Null);
            values.push(Value::Null);
          }
          Cell::Integer(value) => {
            values.push(Value::UTinyInt(1));
            values.push(Value::BigInt(*value));
            values.push(Value::Null);
          }
          Cell::Real(bits) => {
            values.push(Value::UTinyInt(2));
            values.push(Value::Null);
            values.push(Value::Double(f64::from_bits(*bits)));
          }
          Cell::Text(_) | Cell::Blob(_) => {
            return Err(candidate_error(
              format!("encode mixed candidate row into {}", table.name),
              "mixed numeric column received a non-numeric source cell",
            ));
          }
        }
      } else {
        values.push(
          direct_cell_value(cell, column.native_kind).map_err(|error| {
            candidate_error(
              format!("encode candidate staging row into {}", table.name),
              error,
            )
          })?,
        );
      }
    }
    values.push(Value::UBigInt(row.ordinal));
    appender
      .append_row(appender_params_from_iter(values))
      .map_err(|error| {
        candidate_error(
          format!("append bounded staging row for {}", table.name),
          error,
        )
      })?;
  }
  Ok(())
}

fn flush_mixed_staging(
  connection: &Connection,
  table_index: usize,
  table: &TableSchema,
  appender: &mut Option<Appender<'_>>,
  staged_bytes: &mut u64,
  staged_rows: &mut usize,
) -> Result<(), CandidateError> {
  let Some(mut active) = appender.take() else {
    return Ok(());
  };
  *staged_bytes = 0;
  *staged_rows = 0;
  active.flush().map_err(|error| {
    candidate_error(
      format!("flush bounded staging rows for {}", table.name),
      error,
    )
  })?;
  drop(active);

  let staging_name = staging_table_name(table_index);
  connection
    .execute_batch(&insert_staging_sql(table_index, table))
    .map_err(|error| {
      candidate_error(
        format!("materialize mixed numeric rows for {}", table.name),
        error,
      )
    })?;
  connection
    .execute_batch(&format!(
      "DELETE FROM temp.main.{}",
      quote_identifier(&staging_name)
    ))
    .map_err(|error| {
      candidate_error(
        format!("clear bounded staging rows for {}", table.name),
        error,
      )
    })?;
  Ok(())
}

fn insert_staging_sql(table_index: usize, table: &TableSchema) -> String {
  let mut projections = Vec::with_capacity(table.columns.len() + 1);
  for (column_index, column) in table.columns.iter().enumerate() {
    if column.native_kind == CanonicalKind::IntegerOrReal {
      let tag = quote_identifier(&staging_tag_name(column_index));
      let integer = quote_identifier(&staging_integer_name(column_index));
      let real = quote_identifier(&staging_real_name(column_index));
      projections.push(format!(
        "CASE {tag} WHEN 1 THEN union_value(i := {integer})::UNION(i BIGINT, r DOUBLE) WHEN 2 THEN union_value(r := {real})::UNION(i BIGINT, r DOUBLE) ELSE NULL END"
      ));
    } else {
      projections.push(quote_identifier(&staging_value_name(column_index)));
    }
  }
  projections.push(quote_identifier(SOURCE_ORDINAL_COLUMN));
  format!(
    "INSERT INTO {} SELECT {} FROM temp.main.{} ORDER BY {}",
    quote_identifier(&table.name),
    projections.join(", "),
    quote_identifier(&staging_table_name(table_index)),
    quote_identifier(SOURCE_ORDINAL_COLUMN)
  )
}

fn direct_cell_value(cell: &Cell, kind: CanonicalKind) -> Result<Value, &'static str> {
  match (kind, cell) {
    (_, Cell::Null) => Ok(Value::Null),
    (CanonicalKind::Integer, Cell::Integer(value)) => Ok(Value::BigInt(*value)),
    (CanonicalKind::Real, Cell::Real(bits)) => Ok(Value::Double(f64::from_bits(*bits))),
    (CanonicalKind::Text, Cell::Text(value)) => Ok(Value::Text(value.clone())),
    (CanonicalKind::Blob, Cell::Blob(value)) => Ok(Value::Blob(value.clone())),
    (CanonicalKind::IntegerOrReal, _) => {
      Err("mixed numeric cells require bounded staging")
    }
    _ => Err("source cell tag does not match the resolved native column kind"),
  }
}

fn validate_reserved_names(schema: &SourceSchema) -> Result<(), CandidateError> {
  for table in &schema.tables {
    if table.name.eq_ignore_ascii_case(METADATA_TABLE) {
      return Err(candidate_error(
        "validate candidate schema",
        format!("source table uses reserved name {METADATA_TABLE}"),
      ));
    }
    if table
      .columns
      .iter()
      .any(|column| column.name.eq_ignore_ascii_case(SOURCE_ORDINAL_COLUMN))
    {
      return Err(candidate_error(
        "validate candidate schema",
        format!(
          "source table {} uses reserved column name {SOURCE_ORDINAL_COLUMN}",
          table.name
        ),
      ));
    }
  }
  Ok(())
}

fn create_table_sql(table: &TableSchema) -> String {
  let mut columns = table
    .columns
    .iter()
    .map(|column| {
      format!(
        "{} {}",
        quote_identifier(&column.name),
        duckdb_type(column.native_kind)
      )
    })
    .collect::<Vec<_>>();
  // Source rowid order is validation metadata for this immutable candidate.
  // It is deliberately not a source key or part of the future authoritative schema.
  columns.push(format!(
    "{} UBIGINT NOT NULL",
    quote_identifier(SOURCE_ORDINAL_COLUMN)
  ));
  format!(
    "CREATE TABLE {} ({})",
    quote_identifier(&table.name),
    columns.join(", ")
  )
}

fn validate_metadata(
  connection: &Connection,
  expected_json: &[u8],
  expected_digest: &[u8; 32],
) -> Result<(), CandidateError> {
  let (kind, schema_json, schema_digest): (String, Vec<u8>, Vec<u8>) = connection
    .query_row(
      &format!(
        "SELECT snapshot_kind, source_schema_json, source_schema_digest FROM {}",
        quote_identifier(METADATA_TABLE)
      ),
      [],
      |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )
    .map_err(|error| {
      candidate_error("validate candidate metadata after reopen", error)
    })?;
  if kind != "immutable_source_snapshot"
    || schema_json != expected_json
    || schema_digest.as_slice() != expected_digest
  {
    return Err(candidate_error(
      "validate candidate metadata after reopen",
      "snapshot kind, source schema metadata, or schema digest differs",
    ));
  }
  Ok(())
}

fn validate_table(
  connection: &Connection,
  table: &TableSchema,
  expected: &TableDigest,
) -> Result<TableDigest, CandidateError> {
  let count: i64 = connection
    .query_row(
      &format!("SELECT COUNT(*) FROM {}", quote_identifier(&table.name)),
      [],
      |row| row.get(0),
    )
    .map_err(|error| {
      candidate_error(format!("count reopened table {}", table.name), error)
    })?;
  let count = u64::try_from(count).map_err(|_| {
    candidate_error(
      format!("count reopened table {}", table.name),
      "DuckDB returned a negative row count",
    )
  })?;
  if expected.name != table.name || count != expected.row_count {
    return Err(candidate_error(
      format!("validate reopened table {}", table.name),
      format!("expected {} rows, found {count}", expected.row_count),
    ));
  }

  let mut digest = Sha256::new();
  if count > 0 {
    if max_table_row_bytes(connection, table)? <= MAX_STREAMING_ROW_BYTES {
      validate_table_streaming(connection, table, count, &mut digest)?;
    } else {
      validate_table_byte_bounded(connection, table, count, &mut digest)?;
    }
  }
  let actual: [u8; 32] = digest.finalize().into();
  if actual != expected.sha256 {
    return Err(candidate_error(
      format!("validate reopened table {}", table.name),
      "tagged full-cell digest differs after close and reopen",
    ));
  }
  Ok(TableDigest {
    name: table.name.clone(),
    row_count: count,
    sha256: actual,
  })
}

fn table_row_bytes_expression(table: &TableSchema) -> String {
  if table.columns.is_empty() {
    return "0".to_owned();
  }
  table
    .columns
    .iter()
    .map(|column| match column.native_kind {
      CanonicalKind::Integer | CanonicalKind::Real => format!(
        "CASE WHEN {} IS NULL THEN 0 ELSE 8 END",
        quote_identifier(&column.name)
      ),
      CanonicalKind::IntegerOrReal => format!(
        "CASE WHEN {} IS NULL THEN 0 ELSE 9 END",
        quote_identifier(&column.name)
      ),
      CanonicalKind::Text => format!(
        "CASE WHEN {} IS NULL THEN 0 ELSE octet_length(encode({})) END",
        quote_identifier(&column.name),
        quote_identifier(&column.name)
      ),
      CanonicalKind::Blob => format!(
        "CASE WHEN {} IS NULL THEN 0 ELSE octet_length({}) END",
        quote_identifier(&column.name),
        quote_identifier(&column.name)
      ),
    })
    .collect::<Vec<_>>()
    .join(" + ")
}

fn max_table_row_bytes(
  connection: &Connection,
  table: &TableSchema,
) -> Result<u64, CandidateError> {
  let has_variable_width = table.columns.iter().any(|column| {
    matches!(
      column.native_kind,
      CanonicalKind::Text | CanonicalKind::Blob
    )
  });
  if !has_variable_width {
    return Ok((table.columns.len() as u64).saturating_mul(9));
  }
  let sql = format!(
    "SELECT COALESCE(MAX({}), 0) FROM {}",
    table_row_bytes_expression(table),
    quote_identifier(&table.name)
  );
  let max_bytes: i64 =
    connection
      .query_row(&sql, [], |row| row.get(0))
      .map_err(|error| {
        candidate_error(
          format!("measure maximum reopened row size for {}", table.name),
          error,
        )
      })?;
  Ok(u64::try_from(max_bytes).unwrap_or(u64::MAX))
}

fn validate_table_streaming(
  connection: &Connection,
  table: &TableSchema,
  count: u64,
  digest: &mut Sha256,
) -> Result<(), CandidateError> {
  let mut next_ordinal = 0_u64;
  let sql = readback_stream_sql(table);
  let mut statement = connection.prepare(&sql).map_err(|error| {
    candidate_error(format!("prepare reopened read for {}", table.name), error)
  })?;
  let stream = statement.stream_arrow([]).map_err(|error| {
    candidate_error(format!("read reopened table {}", table.name), error)
  })?;
  for batch in stream {
    let batch = batch.map_err(|error| {
      candidate_error(format!("read reopened table {}", table.name), error)
    })?;
    let ordinals = batch_column(&batch, 0, SOURCE_ORDINAL_COLUMN, &table.name)?;
    for row_index in 0..batch.num_rows() {
      let ordinal =
        read_arrow_u64(ordinals, row_index, SOURCE_ORDINAL_COLUMN, &table.name)?
          .ok_or_else(|| {
            candidate_error(
              format!("decode reopened ordinal for {}", table.name),
              "source ordinal is NULL",
            )
          })?;
      if ordinal != next_ordinal {
        return Err(candidate_error(
          format!("validate reopened table {}", table.name),
          format!("non-contiguous source ordinal {ordinal}"),
        ));
      }
      let cells = read_arrow_cells(&batch, row_index, table)?;
      SourceRow { ordinal, cells }.update_digest(digest);
      next_ordinal = next_ordinal.checked_add(1).ok_or_else(|| {
        candidate_error(
          format!("validate reopened table {}", table.name),
          "source ordinal overflowed u64",
        )
      })?;
    }
  }
  if next_ordinal != count {
    return Err(candidate_error(
      format!("validate reopened table {}", table.name),
      format!("expected {count} rows during streaming readback, read {next_ordinal}"),
    ));
  }
  Ok(())
}

fn validate_table_byte_bounded(
  connection: &Connection,
  table: &TableSchema,
  count: u64,
  digest: &mut Sha256,
) -> Result<(), CandidateError> {
  let mut next_ordinal = 0_u64;
  let payload_sql = readback_payload_sql(table);
  while next_ordinal < count {
    let ordinals = readback_preflight(connection, table, next_ordinal)?;
    if ordinals.is_empty() {
      return Err(candidate_error(
        format!("validate reopened table {}", table.name),
        format!("missing source ordinal {next_ordinal}"),
      ));
    }
    let last = *ordinals.last().expect("non-empty preflight");
    let mut statement = connection.prepare(&payload_sql).map_err(|error| {
      candidate_error(format!("prepare reopened read for {}", table.name), error)
    })?;
    let mut rows = statement
      .query(params![next_ordinal, last])
      .map_err(|error| {
        candidate_error(format!("read reopened table {}", table.name), error)
      })?;
    let mut read = 0_usize;
    while let Some(row) = rows.next().map_err(|error| {
      candidate_error(format!("read reopened table {}", table.name), error)
    })? {
      let ordinal: u64 = row.get(0).map_err(|error| {
        candidate_error(format!("decode reopened ordinal for {}", table.name), error)
      })?;
      if ordinal != next_ordinal + read as u64 {
        return Err(candidate_error(
          format!("validate reopened table {}", table.name),
          format!("non-contiguous source ordinal {ordinal}"),
        ));
      }
      let cells = read_cells(row, table)?;
      SourceRow { ordinal, cells }.update_digest(digest);
      read += 1;
    }
    if read != ordinals.len() {
      return Err(candidate_error(
        format!("validate reopened table {}", table.name),
        "readback preflight and payload row counts differ",
      ));
    }
    next_ordinal = last.checked_add(1).ok_or_else(|| {
      candidate_error(
        format!("validate reopened table {}", table.name),
        "source ordinal overflowed u64",
      )
    })?;
  }
  Ok(())
}

fn readback_preflight(
  connection: &Connection,
  table: &TableSchema,
  next_ordinal: u64,
) -> Result<Vec<u64>, CandidateError> {
  let end_ordinal = next_ordinal.checked_add(VERIFY_ROWS).ok_or_else(|| {
    candidate_error(
      format!("bound readback preflight for {}", table.name),
      "source ordinal window overflowed u64",
    )
  })?;
  let byte_expression = table_row_bytes_expression(table);
  let sql = format!(
    "SELECT {}, {byte_expression} FROM {} WHERE {} >= ? AND {} < ? ORDER BY {} LIMIT {VERIFY_ROWS}",
    quote_identifier(SOURCE_ORDINAL_COLUMN),
    quote_identifier(&table.name),
    quote_identifier(SOURCE_ORDINAL_COLUMN),
    quote_identifier(SOURCE_ORDINAL_COLUMN),
    quote_identifier(SOURCE_ORDINAL_COLUMN),
  );
  let mut statement = connection.prepare(&sql).map_err(|error| {
    candidate_error(
      format!("prepare readback preflight for {}", table.name),
      error,
    )
  })?;
  let mut rows = statement
    .query(params![next_ordinal, end_ordinal])
    .map_err(|error| {
      candidate_error(format!("readback preflight for {}", table.name), error)
    })?;
  let mut accepted = Vec::new();
  let mut bytes = 0_u64;
  while let Some(row) = rows.next().map_err(|error| {
    candidate_error(format!("readback preflight for {}", table.name), error)
  })? {
    let ordinal: u64 = row.get(0).map_err(|error| {
      candidate_error(format!("decode readback ordinal for {}", table.name), error)
    })?;
    let row_bytes: i64 = row.get(1).map_err(|error| {
      candidate_error(format!("decode readback size for {}", table.name), error)
    })?;
    let row_bytes = u64::try_from(row_bytes).map_err(|_| {
      candidate_error(
        format!("decode readback size for {}", table.name),
        "DuckDB returned a negative row byte count",
      )
    })?;
    if !accepted.is_empty() && bytes.saturating_add(row_bytes) > MAX_BATCH_BYTES {
      break;
    }
    bytes = bytes.saturating_add(row_bytes);
    accepted.push(ordinal);
  }
  Ok(accepted)
}

fn readback_payload_sql(table: &TableSchema) -> String {
  let mut columns = vec![quote_identifier(SOURCE_ORDINAL_COLUMN)];
  for column in &table.columns {
    let name = quote_identifier(&column.name);
    if column.native_kind == CanonicalKind::IntegerOrReal {
      columns.push(format!("CAST(union_tag({name}) AS VARCHAR)"));
      columns.push(format!("union_extract({name}, 'i')"));
      columns.push(format!("union_extract({name}, 'r')"));
    } else {
      columns.push(name);
    }
  }
  format!(
    "SELECT {} FROM {} WHERE {} BETWEEN ? AND ? ORDER BY {}",
    columns.join(", "),
    quote_identifier(&table.name),
    quote_identifier(SOURCE_ORDINAL_COLUMN),
    quote_identifier(SOURCE_ORDINAL_COLUMN),
  )
}

fn read_cells(
  row: &duckdb::Row<'_>,
  table: &TableSchema,
) -> Result<Vec<Cell>, CandidateError> {
  let mut cells = Vec::with_capacity(table.columns.len());
  let mut index = 1_usize;
  for column in &table.columns {
    if column.native_kind == CanonicalKind::IntegerOrReal {
      let tag: Option<String> = row
        .get(index)
        .map_err(|error| candidate_error("decode reopened mixed numeric tag", error))?;
      let integer: Option<i64> = row.get(index + 1).map_err(|error| {
        candidate_error("decode reopened mixed integer member", error)
      })?;
      let real: Option<f64> = row
        .get(index + 2)
        .map_err(|error| candidate_error("decode reopened mixed real member", error))?;
      let cell = match (tag.as_deref(), integer, real) {
        (None, None, None) => Cell::Null,
        (Some("i"), Some(value), None) => Cell::Integer(value),
        (Some("r"), None, Some(value)) => Cell::Real(value.to_bits()),
        _ => {
          return Err(candidate_error(
            "decode reopened mixed numeric cell",
            "UNION tag and member payloads are inconsistent",
          ));
        }
      };
      cells.push(cell);
      index += 3;
    } else {
      cells.push(read_cell(row, index, column.native_kind)?);
      index += 1;
    }
  }
  Ok(cells)
}

fn read_cell(
  row: &duckdb::Row<'_>,
  index: usize,
  kind: CanonicalKind,
) -> Result<Cell, CandidateError> {
  match kind {
    CanonicalKind::Integer => row
      .get::<_, Option<i64>>(index)
      .map(|value| value.map_or(Cell::Null, Cell::Integer)),
    CanonicalKind::Real => row
      .get::<_, Option<f64>>(index)
      .map(|value| value.map_or(Cell::Null, |value| Cell::Real(value.to_bits()))),
    CanonicalKind::IntegerOrReal => {
      return Err(candidate_error(
        "decode reopened candidate cell",
        "mixed numeric cells require union tag and member projections",
      ));
    }
    CanonicalKind::Text => row
      .get::<_, Option<String>>(index)
      .map(|value| value.map_or(Cell::Null, Cell::Text)),
    CanonicalKind::Blob => row
      .get::<_, Option<Vec<u8>>>(index)
      .map(|value| value.map_or(Cell::Null, Cell::Blob)),
  }
  .map_err(|error| candidate_error("decode reopened candidate cell", error))
}

fn readback_stream_sql(table: &TableSchema) -> String {
  let mut columns = vec![quote_identifier(SOURCE_ORDINAL_COLUMN)];
  for column in &table.columns {
    let name = quote_identifier(&column.name);
    if column.native_kind == CanonicalKind::IntegerOrReal {
      columns.push(format!("CAST(union_tag({name}) AS VARCHAR)"));
      columns.push(format!("union_extract({name}, 'i')"));
      columns.push(format!("union_extract({name}, 'r')"));
    } else {
      columns.push(name);
    }
  }
  format!(
    "SELECT {} FROM {} ORDER BY {}",
    columns.join(", "),
    quote_identifier(&table.name),
    quote_identifier(SOURCE_ORDINAL_COLUMN),
  )
}

fn read_arrow_cells(
  batch: &RecordBatch,
  row_index: usize,
  table: &TableSchema,
) -> Result<Vec<Cell>, CandidateError> {
  let mut cells = Vec::with_capacity(table.columns.len());
  let mut index = 1_usize;
  for column in &table.columns {
    if column.native_kind == CanonicalKind::IntegerOrReal {
      let tag = read_arrow_str(
        batch_column(batch, index, &column.name, &table.name)?,
        row_index,
        &column.name,
        &table.name,
      )?;
      let integer = read_arrow_i64(
        batch_column(batch, index + 1, &column.name, &table.name)?,
        row_index,
        &column.name,
        &table.name,
      )?;
      let real = read_arrow_f64(
        batch_column(batch, index + 2, &column.name, &table.name)?,
        row_index,
        &column.name,
        &table.name,
      )?;
      let cell = match (tag, integer, real) {
        (None, None, None) => Cell::Null,
        (Some("i"), Some(value), None) => Cell::Integer(value),
        (Some("r"), None, Some(value)) => Cell::Real(value.to_bits()),
        _ => {
          return Err(candidate_error(
            "decode reopened mixed numeric cell",
            "UNION tag and member payloads are inconsistent",
          ));
        }
      };
      cells.push(cell);
      index += 3;
    } else {
      let array = batch_column(batch, index, &column.name, &table.name)?;
      let cell = match column.native_kind {
        CanonicalKind::Integer => {
          read_arrow_i64(array, row_index, &column.name, &table.name)?
            .map_or(Cell::Null, Cell::Integer)
        }
        CanonicalKind::Real => {
          read_arrow_f64(array, row_index, &column.name, &table.name)?
            .map_or(Cell::Null, |value| Cell::Real(value.to_bits()))
        }
        CanonicalKind::IntegerOrReal => {
          return Err(candidate_error(
            "decode reopened candidate cell",
            "mixed numeric cells require union tag and member projections",
          ));
        }
        CanonicalKind::Text => {
          read_arrow_str(array, row_index, &column.name, &table.name)?
            .map_or(Cell::Null, |value| Cell::Text(value.to_owned()))
        }
        CanonicalKind::Blob => {
          read_arrow_bytes(array, row_index, &column.name, &table.name)?
            .map_or(Cell::Null, |value| Cell::Blob(value.to_vec()))
        }
      };
      cells.push(cell);
      index += 1;
    }
  }
  Ok(cells)
}

fn batch_column<'a>(
  batch: &'a RecordBatch,
  index: usize,
  column_name: &str,
  table_name: &str,
) -> Result<&'a dyn Array, CandidateError> {
  batch
    .columns()
    .get(index)
    .map(|column| column.as_ref())
    .ok_or_else(|| {
      candidate_error(
        format!("decode reopened table {table_name}"),
        format!("streaming batch is missing column {column_name} at index {index}"),
      )
    })
}

fn read_arrow_i64(
  array: &dyn Array,
  row_index: usize,
  column_name: &str,
  table_name: &str,
) -> Result<Option<i64>, CandidateError> {
  if array.is_null(row_index) {
    return Ok(None);
  }
  let array = array.as_any().downcast_ref::<Int64Array>().ok_or_else(|| {
    candidate_error(
      format!("decode reopened column {table_name}.{column_name}"),
      format!("expected Int64Array, got {:?}", array.data_type()),
    )
  })?;
  Ok(Some(array.value(row_index)))
}

fn read_arrow_u64(
  array: &dyn Array,
  row_index: usize,
  column_name: &str,
  table_name: &str,
) -> Result<Option<u64>, CandidateError> {
  if array.is_null(row_index) {
    return Ok(None);
  }
  let array = array
    .as_any()
    .downcast_ref::<UInt64Array>()
    .ok_or_else(|| {
      candidate_error(
        format!("decode reopened column {table_name}.{column_name}"),
        format!("expected UInt64Array, got {:?}", array.data_type()),
      )
    })?;
  Ok(Some(array.value(row_index)))
}

fn read_arrow_f64(
  array: &dyn Array,
  row_index: usize,
  column_name: &str,
  table_name: &str,
) -> Result<Option<f64>, CandidateError> {
  if array.is_null(row_index) {
    return Ok(None);
  }
  let array = array
    .as_any()
    .downcast_ref::<Float64Array>()
    .ok_or_else(|| {
      candidate_error(
        format!("decode reopened column {table_name}.{column_name}"),
        format!("expected Float64Array, got {:?}", array.data_type()),
      )
    })?;
  Ok(Some(array.value(row_index)))
}

fn read_arrow_str<'a>(
  array: &'a dyn Array,
  row_index: usize,
  column_name: &str,
  table_name: &str,
) -> Result<Option<&'a str>, CandidateError> {
  if array.is_null(row_index) {
    return Ok(None);
  }
  if let Some(array) = array.as_any().downcast_ref::<StringArray>() {
    return Ok(Some(array.value(row_index)));
  }
  if let Some(array) = array.as_any().downcast_ref::<LargeStringArray>() {
    return Ok(Some(array.value(row_index)));
  }
  if let Some(array) = array.as_any().downcast_ref::<StringViewArray>() {
    return Ok(Some(array.value(row_index)));
  }
  Err(candidate_error(
    format!("decode reopened column {table_name}.{column_name}"),
    format!("expected UTF-8 array, got {:?}", array.data_type()),
  ))
}

fn read_arrow_bytes<'a>(
  array: &'a dyn Array,
  row_index: usize,
  column_name: &str,
  table_name: &str,
) -> Result<Option<&'a [u8]>, CandidateError> {
  if array.is_null(row_index) {
    return Ok(None);
  }
  if let Some(array) = array.as_any().downcast_ref::<BinaryArray>() {
    return Ok(Some(array.value(row_index)));
  }
  if let Some(array) = array.as_any().downcast_ref::<LargeBinaryArray>() {
    return Ok(Some(array.value(row_index)));
  }
  if let Some(array) = array.as_any().downcast_ref::<BinaryViewArray>() {
    return Ok(Some(array.value(row_index)));
  }
  Err(candidate_error(
    format!("decode reopened column {table_name}.{column_name}"),
    format!("expected binary array, got {:?}", array.data_type()),
  ))
}

fn duckdb_type(kind: CanonicalKind) -> &'static str {
  match kind {
    CanonicalKind::Integer => "BIGINT",
    CanonicalKind::Real => "DOUBLE",
    CanonicalKind::IntegerOrReal => "UNION(i BIGINT, r DOUBLE)",
    CanonicalKind::Text => "VARCHAR",
    CanonicalKind::Blob => "BLOB",
  }
}

fn candidate_config(access_mode: AccessMode) -> Result<Config, CandidateError> {
  Config::default()
    .access_mode(access_mode)
    .and_then(|config| config.threads(2))
    .and_then(|config| config.max_memory("128MB"))
    .and_then(|config| {
      config.with(
        "async_threads",
        crate::database::NATIVE_DATABASE_ASYNC_THREADS,
      )
    })
    .and_then(|config| {
      config.with(
        "default_block_size",
        crate::database::NATIVE_DATABASE_DEFAULT_BLOCK_SIZE_BYTES,
      )
    })
    .and_then(|config| config.enable_autoload_extension(false))
    .map_err(|error| candidate_error("configure DuckDB candidate", error))
}

fn configure_spill(
  connection: &Connection,
  spill_path: &Path,
) -> Result<(), CandidateError> {
  let spill = spill_path.to_str().ok_or_else(|| {
    candidate_error(
      "configure candidate spill directory",
      format!("path is not valid UTF-8: {}", spill_path.display()),
    )
  })?;
  // DuckDB rejects temp_directory changes after external access is disabled.
  // Set the owned spill path first, before any copy or validation query runs.
  connection
    .execute_batch(&format!(
      "SET temp_directory = '{}'; SET enable_external_access = false",
      spill.replace('\'', "''")
    ))
    .map_err(|error| candidate_error("configure candidate spill directory", error))
}

fn quote_identifier(identifier: &str) -> String {
  format!("\"{}\"", identifier.replace('"', "\"\""))
}

fn require_no_wal(database: &Path) -> Result<(), CandidateError> {
  let mut wal = database.as_os_str().to_os_string();
  wal.push(".wal");
  let wal = PathBuf::from(wal);
  if wal.exists() {
    return Err(candidate_error(
      "verify closed candidate has no WAL",
      format!("WAL remains at {}", wal.display()),
    ));
  }
  Ok(())
}

fn is_compatible_duckdb_version(version: &str) -> bool {
  let trimmed = version.trim().trim_start_matches('v');
  let mut parts = trimmed.split('.');
  let Some(major) = parts.next().and_then(|part| part.parse::<u64>().ok()) else {
    return false;
  };
  let Some(minor) = parts.next().and_then(|part| part.parse::<u64>().ok()) else {
    return false;
  };
  let Some(patch) = parts.next() else {
    return false;
  };
  let patch_digits = patch.split(['-', '+']).next().unwrap_or("");
  if patch_digits.is_empty() || !patch_digits.bytes().all(|b| b.is_ascii_digit()) {
    return false;
  }
  (major, minor) == EXPECTED_DUCKDB_MAJOR_MINOR
}

fn format_major_minor((major, minor): (u64, u64)) -> String {
  format!("{major}.{minor}")
}

fn candidate_error(
  context: impl Into<String>,
  error: impl std::fmt::Display,
) -> CandidateError {
  let context = context.into();
  CandidateError::candidate(&context, error)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn duckdb_version_check_accepts_same_major_minor_patches_only() {
    assert!(is_compatible_duckdb_version("v2.0.0"));
    assert!(is_compatible_duckdb_version("2.0.0"));
    assert!(is_compatible_duckdb_version("v2.0.1"));
    assert!(is_compatible_duckdb_version("v2.0.12-dev"));

    assert!(!is_compatible_duckdb_version("v1.5.0"));
    assert!(!is_compatible_duckdb_version("v2.1.0"));
    assert!(!is_compatible_duckdb_version("v3.0.0"));
    assert!(!is_compatible_duckdb_version("v2.0"));
    assert!(!is_compatible_duckdb_version("v2.0.abc"));
    assert!(!is_compatible_duckdb_version(""));
  }

  /// A DuckDB upgrade or a refactor must not silently bring back the default
  /// asynchronous I/O thread pool.
  #[test]
  fn candidate_config_starts_no_async_io_threads() {
    let directory = tempfile::tempdir().unwrap();
    let connection = Connection::open_with_flags(
      directory.path().join("config.duckdb"),
      candidate_config(AccessMode::ReadWrite).unwrap(),
    )
    .unwrap();

    let async_threads: i64 = connection
      .query_row("SELECT current_setting('async_threads')", [], |row| {
        row.get(0)
      })
      .unwrap();

    assert_eq!(async_threads, 0);
  }

  #[test]
  fn estimate_batch_bytes_counts_ordinal_and_mixed_tags_even_for_null_rows() {
    use super::super::source::ColumnSchema;

    let table = TableSchema {
      name: "mixed".to_owned(),
      sql: Some("CREATE TABLE mixed (a INTEGER, b INTEGER)".to_owned()),
      columns: vec![
        ColumnSchema {
          cid: 0,
          name: "a".to_owned(),
          declared_type: "INTEGER".to_owned(),
          not_null: false,
          default_sql: None,
          primary_key_ordinal: 0,
          hidden: 0,
          canonical_kind: CanonicalKind::Integer,
          native_kind: CanonicalKind::IntegerOrReal,
        },
        ColumnSchema {
          cid: 1,
          name: "b".to_owned(),
          declared_type: "INTEGER".to_owned(),
          not_null: false,
          default_sql: None,
          primary_key_ordinal: 0,
          hidden: 0,
          canonical_kind: CanonicalKind::Integer,
          native_kind: CanonicalKind::IntegerOrReal,
        },
      ],
      indexes: Vec::new(),
      foreign_keys: Vec::new(),
    };
    let batch = RowBatch {
      rows: vec![
        SourceRow {
          ordinal: 0,
          cells: vec![Cell::Null, Cell::Null],
        },
        SourceRow {
          ordinal: 1,
          cells: vec![Cell::Integer(42), Cell::Null],
        },
      ],
    };

    // Row 0: 8 (ordinal) + 2 (mixed tags) = 10 bytes.
    // Row 1: 8 (ordinal) + 2 (mixed tags) + 8 (integer) = 18 bytes.
    assert_eq!(estimate_batch_bytes(&table, &batch), 28);
  }
}
