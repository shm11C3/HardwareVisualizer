//! Bounded, deterministic table reads used by finalization, reconciliation,
//! and post-reopen verification.
//!
//! Each table prefers a single ordered streaming DuckDB cursor
//! (`Statement::stream_arrow`), pulling one vector chunk (at most
//! [`DUCKDB_STANDARD_VECTOR_SIZE`] rows) at a time and slicing it into pages
//! bounded by [`COPY_BATCH_ROWS`] and [`MAX_BATCH_BYTES`]. Before streaming a
//! table with variable-width (`VARCHAR`/`BLOB`) columns, a single O(N)
//! `MAX(row_bytes)` check verifies that a full DuckDB vector chunk cannot
//! exceed [`MAX_BATCH_BYTES`]; tables containing oversized rows (> 4 KiB) fall
//! back to a pre-materialization byte-preflight key window so peak allocation
//! stays bounded by [`MAX_BATCH_BYTES`] even on multi-megabyte blob tables.

use duckdb::arrow::array::{
  Array, BinaryArray, BinaryViewArray, Float64Array, Int64Array, LargeBinaryArray,
  LargeStringArray, StringArray, StringViewArray, UInt64Array,
};
use duckdb::arrow::record_batch::RecordBatch;
use duckdb::types::Value;
use duckdb::{ArrowStream, Connection, Statement};

use super::NativeDatabaseError;
use super::cell::{
  COPY_BATCH_ROWS, Cell, MAX_BATCH_BYTES, NativeColumnKind, quote_identifier,
};

/// DuckDB's compiled `STANDARD_VECTOR_SIZE`, i.e., the maximum row count in
/// one Arrow `RecordBatch` chunk emitted by `Statement::stream_arrow`.
const DUCKDB_STANDARD_VECTOR_SIZE: u64 = 2048;

/// Largest per-row byte size for which a full [`DUCKDB_STANDARD_VECTOR_SIZE`]
/// Arrow chunk is guaranteed not to exceed [`MAX_BATCH_BYTES`] (8 MiB / 2048 =
/// 4096 bytes).
const MAX_STREAMING_ROW_BYTES: u64 = MAX_BATCH_BYTES / DUCKDB_STANDARD_VECTOR_SIZE;

/// One column read back from a DuckDB table.
#[derive(Clone, Debug)]
pub(super) struct ReadColumn {
  pub(super) name: String,
  pub(super) kind: NativeColumnKind,
}

/// Prepared ordered read over one DuckDB table.
///
/// Split from [`PagedReader`] so any prepared [`Statement`] lives on the
/// caller's stack while [`PagedReader`] borrows it without self-referential
/// storage.
pub(super) struct PreparedPagedReader<'conn> {
  plan: PreparedPlan<'conn>,
  columns: Vec<ReadColumn>,
}

enum PreparedPlan<'conn> {
  Streaming {
    statement: Statement<'conn>,
  },
  ByteBounded {
    connection: &'conn Connection,
    table: String,
    key_columns: Vec<String>,
    key_indices: Vec<usize>,
  },
}

impl<'conn> PreparedPagedReader<'conn> {
  pub(super) fn new(
    connection: &'conn Connection,
    table: &str,
    columns: Vec<ReadColumn>,
    key_columns: Vec<String>,
  ) -> Result<Self, NativeDatabaseError> {
    if key_columns.is_empty() {
      return Err(NativeDatabaseError::SchemaMismatch {
        table: table.to_owned(),
        detail: "table has no unique key to read it back in bounded pages".to_owned(),
      });
    }
    let key_indices = key_columns
      .iter()
      .map(|key| {
        columns
          .iter()
          .position(|column| &column.name == key)
          .ok_or_else(|| NativeDatabaseError::SchemaMismatch {
            table: table.to_owned(),
            detail: format!("paging key {key} is not part of the read projection"),
          })
      })
      .collect::<Result<Vec<_>, _>>()?;

    let max_row_bytes = max_table_row_bytes(connection, table, &columns)?;
    let plan = if max_row_bytes <= MAX_STREAMING_ROW_BYTES {
      let select_list = columns
        .iter()
        .map(projection)
        .collect::<Vec<_>>()
        .join(", ");
      let order_by = order_by_clause(&key_columns);
      let sql = format!(
        "SELECT {select_list} FROM {} ORDER BY {order_by}",
        quote_identifier(table)
      );
      let statement = connection.prepare(&sql).map_err(|error| {
        NativeDatabaseError::duckdb("prepare streaming table read", error)
      })?;
      PreparedPlan::Streaming { statement }
    } else {
      PreparedPlan::ByteBounded {
        connection,
        table: table.to_owned(),
        key_columns,
        key_indices,
      }
    };

    Ok(Self { plan, columns })
  }

  /// Start reading ordered pages from this prepared plan.
  pub(super) fn stream(&mut self) -> Result<PagedReader<'_>, NativeDatabaseError> {
    let columns = &self.columns;
    let mode = match &mut self.plan {
      PreparedPlan::Streaming { statement } => {
        let stream = statement.stream_arrow([]).map_err(|error| {
          NativeDatabaseError::duckdb("start streaming table read", error)
        })?;
        ReaderMode::Streaming {
          stream,
          current_batch: None,
          row_index: 0,
        }
      }
      PreparedPlan::ByteBounded {
        connection,
        table,
        key_columns,
        key_indices,
      } => ReaderMode::ByteBounded {
        connection,
        table: table.as_str(),
        key_columns: key_columns.as_slice(),
        key_indices: key_indices.as_slice(),
        cursor: None,
      },
    };
    Ok(PagedReader {
      mode,
      columns,
      finished: false,
    })
  }

  #[cfg(test)]
  fn is_streaming(&self) -> bool {
    matches!(self.plan, PreparedPlan::Streaming { .. })
  }
}

/// Reads a table in bounded pages ordered by its key columns.
pub(super) struct PagedReader<'stmt> {
  mode: ReaderMode<'stmt>,
  columns: &'stmt [ReadColumn],
  finished: bool,
}

enum ReaderMode<'stmt> {
  Streaming {
    stream: ArrowStream<'stmt>,
    current_batch: Option<RecordBatch>,
    row_index: usize,
  },
  ByteBounded {
    connection: &'stmt Connection,
    table: &'stmt str,
    key_columns: &'stmt [String],
    key_indices: &'stmt [usize],
    cursor: Option<Vec<Cell>>,
  },
}

impl PagedReader<'_> {
  /// The next page of decoded rows, or `None` once the table is exhausted.
  pub(super) fn next_page(
    &mut self,
  ) -> Result<Option<Vec<Vec<Cell>>>, NativeDatabaseError> {
    if self.finished {
      return Ok(None);
    }

    match &mut self.mode {
      ReaderMode::Streaming {
        stream,
        current_batch,
        row_index,
      } => next_streaming_page(
        stream,
        current_batch,
        row_index,
        self.columns,
        &mut self.finished,
      ),
      ReaderMode::ByteBounded {
        connection,
        table,
        key_columns,
        key_indices,
        cursor,
      } => next_byte_bounded_page(
        connection,
        table,
        self.columns,
        key_columns,
        key_indices,
        cursor,
        &mut self.finished,
      ),
    }
  }
}

fn next_streaming_page(
  stream: &mut ArrowStream<'_>,
  current_batch: &mut Option<RecordBatch>,
  row_index: &mut usize,
  columns: &[ReadColumn],
  finished: &mut bool,
) -> Result<Option<Vec<Vec<Cell>>>, NativeDatabaseError> {
  let mut page = Vec::new();
  let mut bytes = 0_u64;

  while (page.len() as u64) < COPY_BATCH_ROWS {
    if !ensure_current_batch(stream, current_batch, row_index, finished)? {
      *finished = true;
      break;
    }
    let batch = current_batch
      .as_ref()
      .expect("ensure_current_batch returned true");

    let row_bytes = estimate_row_bytes(batch, *row_index, columns)?;
    if !page.is_empty() && bytes.saturating_add(row_bytes) > MAX_BATCH_BYTES {
      break;
    }

    let row = decode_arrow_row(batch, *row_index, columns)?;
    *row_index += 1;
    if *row_index >= batch.num_rows() {
      // Release the finished Arrow chunk immediately rather than retaining it
      // until the caller asks for the next page.
      *current_batch = None;
      *row_index = 0;
    }
    bytes = bytes.saturating_add(row_bytes);
    page.push(row);
  }

  if page.is_empty() {
    *finished = true;
    Ok(None)
  } else {
    Ok(Some(page))
  }
}

fn ensure_current_batch(
  stream: &mut ArrowStream<'_>,
  current_batch: &mut Option<RecordBatch>,
  row_index: &mut usize,
  finished: &mut bool,
) -> Result<bool, NativeDatabaseError> {
  loop {
    let needs_next = match current_batch {
      Some(batch) => *row_index >= batch.num_rows(),
      None => true,
    };
    if !needs_next {
      return Ok(true);
    }
    *current_batch = None;
    *row_index = 0;
    match stream.next() {
      Some(Ok(batch)) => {
        if batch.num_rows() > 0 {
          *current_batch = Some(batch);
          return Ok(true);
        }
      }
      Some(Err(error)) => {
        *finished = true;
        return Err(NativeDatabaseError::duckdb(
          "read streaming table batch",
          error,
        ));
      }
      None => return Ok(false),
    }
  }
}

fn next_byte_bounded_page(
  connection: &Connection,
  table: &str,
  columns: &[ReadColumn],
  key_columns: &[String],
  key_indices: &[usize],
  cursor: &mut Option<Vec<Cell>>,
  finished: &mut bool,
) -> Result<Option<Vec<Vec<Cell>>>, NativeDatabaseError> {
  let Some(page_end) =
    byte_bounded_preflight(connection, table, columns, key_columns, key_indices, cursor)?
  else {
    *finished = true;
    return Ok(None);
  };

  let mut sql = format!(
    "SELECT {} FROM {}",
    columns
      .iter()
      .map(projection)
      .collect::<Vec<_>>()
      .join(", "),
    quote_identifier(table)
  );
  let mut parameters = Vec::new();
  let mut conditions = Vec::new();
  if let Some(previous) = cursor.as_ref() {
    conditions.push(format!(
      "({})",
      after_predicate(key_columns, &mut parameters, previous)
    ));
  }
  conditions.push(format!(
    "NOT ({})",
    after_predicate(key_columns, &mut parameters, &page_end)
  ));
  sql.push_str(" WHERE ");
  sql.push_str(&conditions.join(" AND "));
  sql.push_str(&format!(" ORDER BY {}", order_by_clause(key_columns)));

  let mut statement = connection
    .prepare(&sql)
    .map_err(|error| NativeDatabaseError::duckdb("prepare bounded table read", error))?;
  let mut rows = statement
    .query(duckdb::params_from_iter(parameters))
    .map_err(|error| NativeDatabaseError::duckdb("read bounded table page", error))?;
  let mut page = Vec::new();
  while let Some(row) = rows
    .next()
    .map_err(|error| NativeDatabaseError::duckdb("read bounded table page", error))?
  {
    page.push(decode_row(row, columns)?);
  }
  if page.is_empty() {
    return Err(NativeDatabaseError::Verification {
      message: format!(
        "{table} changed between the preflight and the payload of one bounded page"
      ),
    });
  }
  *cursor = Some(page_end);
  Ok(Some(page))
}

fn byte_bounded_preflight(
  connection: &Connection,
  table: &str,
  columns: &[ReadColumn],
  key_columns: &[String],
  key_indices: &[usize],
  cursor: &Option<Vec<Cell>>,
) -> Result<Option<Vec<Cell>>, NativeDatabaseError> {
  let keys = key_indices
    .iter()
    .map(|index| projection(&columns[*index]))
    .collect::<Vec<_>>()
    .join(", ");
  let mut sql = format!(
    "SELECT {keys}, {} FROM {}",
    row_bytes_expression(columns),
    quote_identifier(table)
  );
  let mut parameters = Vec::new();
  if let Some(previous) = cursor.as_ref() {
    sql.push_str(" WHERE ");
    sql.push_str(&after_predicate(key_columns, &mut parameters, previous));
  }
  sql.push_str(&format!(
    " ORDER BY {} LIMIT {COPY_BATCH_ROWS}",
    order_by_clause(key_columns)
  ));

  let projected_keys = key_indices
    .iter()
    .map(|index| columns[*index].clone())
    .collect::<Vec<_>>();
  let mut statement = connection.prepare(&sql).map_err(|error| {
    NativeDatabaseError::duckdb("prepare bounded page preflight", error)
  })?;
  let mut rows = statement
    .query(duckdb::params_from_iter(parameters))
    .map_err(|error| NativeDatabaseError::duckdb("read bounded page preflight", error))?;
  let mut accepted: Option<Vec<Cell>> = None;
  let mut bytes = 0_u64;
  while let Some(row) = rows
    .next()
    .map_err(|error| NativeDatabaseError::duckdb("read bounded page preflight", error))?
  {
    let key = decode_row(row, &projected_keys)?;
    let row_bytes: i64 = row.get(projected_keys.len()).map_err(|error| {
      NativeDatabaseError::duckdb("decode bounded page row size", error)
    })?;
    let row_bytes = u64::try_from(row_bytes).unwrap_or(u64::MAX);
    if accepted.is_some() && bytes.saturating_add(row_bytes) > MAX_BATCH_BYTES {
      break;
    }
    bytes = bytes.saturating_add(row_bytes);
    accepted = Some(key);
  }
  Ok(accepted)
}

fn max_table_row_bytes(
  connection: &Connection,
  table: &str,
  columns: &[ReadColumn],
) -> Result<u64, NativeDatabaseError> {
  let has_variable_width = columns.iter().any(|column| {
    matches!(
      column.kind,
      NativeColumnKind::Varchar | NativeColumnKind::Blob
    )
  });
  if !has_variable_width {
    return Ok((columns.len() as u64).saturating_mul(9));
  }
  let sql = format!(
    "SELECT COALESCE(MAX({}), 0) FROM {}",
    row_bytes_expression(columns),
    quote_identifier(table)
  );
  let max_bytes: i64 =
    connection
      .query_row(&sql, [], |row| row.get(0))
      .map_err(|error| {
        NativeDatabaseError::duckdb("measure maximum row size for streaming read", error)
      })?;
  Ok(u64::try_from(max_bytes).unwrap_or(u64::MAX))
}

fn order_by_clause(key_columns: &[String]) -> String {
  key_columns
    .iter()
    .map(|key| quote_identifier(key))
    .collect::<Vec<_>>()
    .join(", ")
}

fn after_predicate(
  key_columns: &[String],
  parameters: &mut Vec<Value>,
  cursor: &[Cell],
) -> String {
  fn build(
    keys: &[String],
    cursor: &[Cell],
    parameters: &mut Vec<Value>,
    index: usize,
  ) -> String {
    let column = quote_identifier(&keys[index]);
    let value = key_value(&cursor[index]);
    if index + 1 == keys.len() {
      parameters.push(value);
      return format!("{column} > ?");
    }
    parameters.push(value.clone());
    parameters.push(value);
    let rest = build(keys, cursor, parameters, index + 1);
    format!("{column} > ? OR ({column} = ? AND ({rest}))")
  }

  build(key_columns, cursor, parameters, 0)
}

fn row_bytes_expression(columns: &[ReadColumn]) -> String {
  if columns.is_empty() {
    return "0".to_owned();
  }
  columns
    .iter()
    .map(|column| {
      let name = quote_identifier(&column.name);
      match column.kind {
        NativeColumnKind::BigInt
        | NativeColumnKind::UBigInt
        | NativeColumnKind::Double => {
          format!("CASE WHEN {name} IS NULL THEN 0 ELSE 8 END")
        }
        NativeColumnKind::TaggedNumeric => {
          format!("CASE WHEN {name} IS NULL THEN 0 ELSE 9 END")
        }
        NativeColumnKind::Varchar => {
          format!("CASE WHEN {name} IS NULL THEN 0 ELSE octet_length(encode({name})) END")
        }
        NativeColumnKind::Blob => {
          format!("CASE WHEN {name} IS NULL THEN 0 ELSE octet_length({name}) END")
        }
      }
    })
    .collect::<Vec<_>>()
    .join(" + ")
}

fn key_value(cell: &Cell) -> Value {
  match cell {
    Cell::Integer(value) => Value::BigInt(*value),
    Cell::Real(bits) => Value::Double(f64::from_bits(*bits)),
    Cell::Text(value) => Value::Text(value.clone()),
    Cell::Blob(value) => Value::Blob(value.clone()),
    Cell::Null => Value::Null,
  }
}

/// A column's projection, expanding a tagged union into its tag and members so
/// the integer/real distinction survives decoding.
pub(super) fn projection(column: &ReadColumn) -> String {
  let name = quote_identifier(&column.name);
  match column.kind {
    NativeColumnKind::TaggedNumeric => format!(
      "CAST(union_tag({name}) AS VARCHAR), union_extract({name}, 'i'), union_extract({name}, 'r')"
    ),
    _ => name,
  }
}

fn decode_row(
  row: &duckdb::Row<'_>,
  columns: &[ReadColumn],
) -> Result<Vec<Cell>, NativeDatabaseError> {
  let mut cells = Vec::with_capacity(columns.len());
  let mut index = 0_usize;
  for column in columns {
    match column.kind {
      NativeColumnKind::TaggedNumeric => {
        let tag: Option<String> = row.get(index).map_err(decode_error)?;
        let integer: Option<i64> = row.get(index + 1).map_err(decode_error)?;
        let real: Option<f64> = row.get(index + 2).map_err(decode_error)?;
        cells.push(match (tag.as_deref(), integer, real) {
          (None, None, None) => Cell::Null,
          (Some("i"), Some(value), None) => Cell::Integer(value),
          (Some("r"), None, Some(value)) => Cell::Real(value.to_bits()),
          _ => {
            return Err(NativeDatabaseError::Verification {
              message: format!(
                "tagged numeric column {} has inconsistent tag and member payloads",
                column.name
              ),
            });
          }
        });
        index += 3;
      }
      NativeColumnKind::BigInt => {
        let value: Option<i64> = row.get(index).map_err(decode_error)?;
        cells.push(value.map_or(Cell::Null, Cell::Integer));
        index += 1;
      }
      NativeColumnKind::UBigInt => {
        let value: Option<u64> = row.get(index).map_err(decode_error)?;
        let value = value
          .map(|value| {
            i64::try_from(value).map_err(|_| NativeDatabaseError::Verification {
              message: format!(
                "unsigned column {} holds {value}, which does not fit a signed 64-bit value",
                column.name
              ),
            })
          })
          .transpose()?;
        cells.push(value.map_or(Cell::Null, Cell::Integer));
        index += 1;
      }
      NativeColumnKind::Double => {
        let value: Option<f64> = row.get(index).map_err(decode_error)?;
        cells.push(value.map_or(Cell::Null, |value| Cell::Real(value.to_bits())));
        index += 1;
      }
      NativeColumnKind::Varchar => {
        let value: Option<String> = row.get(index).map_err(decode_error)?;
        cells.push(value.map_or(Cell::Null, Cell::Text));
        index += 1;
      }
      NativeColumnKind::Blob => {
        let value: Option<Vec<u8>> = row.get(index).map_err(decode_error)?;
        cells.push(value.map_or(Cell::Null, Cell::Blob));
        index += 1;
      }
    }
  }
  Ok(cells)
}

fn decode_error(error: duckdb::Error) -> NativeDatabaseError {
  NativeDatabaseError::duckdb("decode a native table cell", error)
}

fn estimate_row_bytes(
  batch: &RecordBatch,
  row_index: usize,
  columns: &[ReadColumn],
) -> Result<u64, NativeDatabaseError> {
  let mut total = 0_u64;
  let mut col_index = 0_usize;
  for column in columns {
    match column.kind {
      NativeColumnKind::BigInt | NativeColumnKind::UBigInt | NativeColumnKind::Double => {
        let array = batch_column(batch, col_index, &column.name)?;
        if !array.is_null(row_index) {
          total = total.saturating_add(8);
        }
        col_index += 1;
      }
      NativeColumnKind::TaggedNumeric => {
        let tag_array = batch_column(batch, col_index, &column.name)?;
        if !tag_array.is_null(row_index) {
          total = total.saturating_add(9);
        }
        col_index += 3;
      }
      NativeColumnKind::Varchar => {
        let array = batch_column(batch, col_index, &column.name)?;
        if let Some(value) = read_str_value(array, row_index, &column.name)? {
          total = total.saturating_add(value.len() as u64);
        }
        col_index += 1;
      }
      NativeColumnKind::Blob => {
        let array = batch_column(batch, col_index, &column.name)?;
        if let Some(value) = read_bytes_value(array, row_index, &column.name)? {
          total = total.saturating_add(value.len() as u64);
        }
        col_index += 1;
      }
    }
  }
  Ok(total)
}

fn decode_arrow_row(
  batch: &RecordBatch,
  row_index: usize,
  columns: &[ReadColumn],
) -> Result<Vec<Cell>, NativeDatabaseError> {
  let mut cells = Vec::with_capacity(columns.len());
  let mut col_index = 0_usize;
  for column in columns {
    match column.kind {
      NativeColumnKind::TaggedNumeric => {
        let tag = read_str_value(
          batch_column(batch, col_index, &column.name)?,
          row_index,
          &column.name,
        )?;
        let integer = read_i64_value(
          batch_column(batch, col_index + 1, &column.name)?,
          row_index,
          &column.name,
        )?;
        let real = read_f64_value(
          batch_column(batch, col_index + 2, &column.name)?,
          row_index,
          &column.name,
        )?;
        cells.push(match (tag, integer, real) {
          (None, None, None) => Cell::Null,
          (Some("i"), Some(value), None) => Cell::Integer(value),
          (Some("r"), None, Some(value)) => Cell::Real(value.to_bits()),
          _ => {
            return Err(NativeDatabaseError::Verification {
              message: format!(
                "tagged numeric column {} has inconsistent tag and member payloads",
                column.name
              ),
            });
          }
        });
        col_index += 3;
      }
      NativeColumnKind::BigInt => {
        let value = read_i64_value(
          batch_column(batch, col_index, &column.name)?,
          row_index,
          &column.name,
        )?;
        cells.push(value.map_or(Cell::Null, Cell::Integer));
        col_index += 1;
      }
      NativeColumnKind::UBigInt => {
        let value = read_u64_value(
          batch_column(batch, col_index, &column.name)?,
          row_index,
          &column.name,
        )?;
        let value = value
          .map(|value| {
            i64::try_from(value).map_err(|_| NativeDatabaseError::Verification {
              message: format!(
                "unsigned column {} holds {value}, which does not fit a signed 64-bit value",
                column.name
              ),
            })
          })
          .transpose()?;
        cells.push(value.map_or(Cell::Null, Cell::Integer));
        col_index += 1;
      }
      NativeColumnKind::Double => {
        let value = read_f64_value(
          batch_column(batch, col_index, &column.name)?,
          row_index,
          &column.name,
        )?;
        cells.push(value.map_or(Cell::Null, |value| Cell::Real(value.to_bits())));
        col_index += 1;
      }
      NativeColumnKind::Varchar => {
        let value = read_str_value(
          batch_column(batch, col_index, &column.name)?,
          row_index,
          &column.name,
        )?;
        cells.push(value.map_or(Cell::Null, |value| Cell::Text(value.to_owned())));
        col_index += 1;
      }
      NativeColumnKind::Blob => {
        let value = read_bytes_value(
          batch_column(batch, col_index, &column.name)?,
          row_index,
          &column.name,
        )?;
        cells.push(value.map_or(Cell::Null, |value| Cell::Blob(value.to_vec())));
        col_index += 1;
      }
    }
  }
  Ok(cells)
}

fn batch_column<'a>(
  batch: &'a RecordBatch,
  index: usize,
  name: &str,
) -> Result<&'a dyn Array, NativeDatabaseError> {
  batch
    .columns()
    .get(index)
    .map(|column| column.as_ref())
    .ok_or_else(|| NativeDatabaseError::Verification {
      message: format!(
        "streaming batch is missing projected column {name} at index {index}"
      ),
    })
}

fn read_i64_value(
  array: &dyn Array,
  row_index: usize,
  name: &str,
) -> Result<Option<i64>, NativeDatabaseError> {
  if array.is_null(row_index) {
    return Ok(None);
  }
  let array = array.as_any().downcast_ref::<Int64Array>().ok_or_else(|| {
    NativeDatabaseError::Verification {
      message: format!(
        "column {name} expected Arrow Int64Array, got {:?}",
        array.data_type()
      ),
    }
  })?;
  Ok(Some(array.value(row_index)))
}

fn read_u64_value(
  array: &dyn Array,
  row_index: usize,
  name: &str,
) -> Result<Option<u64>, NativeDatabaseError> {
  if array.is_null(row_index) {
    return Ok(None);
  }
  let array = array
    .as_any()
    .downcast_ref::<UInt64Array>()
    .ok_or_else(|| NativeDatabaseError::Verification {
      message: format!(
        "column {name} expected Arrow UInt64Array, got {:?}",
        array.data_type()
      ),
    })?;
  Ok(Some(array.value(row_index)))
}

fn read_f64_value(
  array: &dyn Array,
  row_index: usize,
  name: &str,
) -> Result<Option<f64>, NativeDatabaseError> {
  if array.is_null(row_index) {
    return Ok(None);
  }
  let array = array
    .as_any()
    .downcast_ref::<Float64Array>()
    .ok_or_else(|| NativeDatabaseError::Verification {
      message: format!(
        "column {name} expected Arrow Float64Array, got {:?}",
        array.data_type()
      ),
    })?;
  Ok(Some(array.value(row_index)))
}

fn read_str_value<'a>(
  array: &'a dyn Array,
  row_index: usize,
  name: &str,
) -> Result<Option<&'a str>, NativeDatabaseError> {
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
  Err(NativeDatabaseError::Verification {
    message: format!(
      "column {name} expected Arrow UTF-8 array, got {:?}",
      array.data_type()
    ),
  })
}

fn read_bytes_value<'a>(
  array: &'a dyn Array,
  row_index: usize,
  name: &str,
) -> Result<Option<&'a [u8]>, NativeDatabaseError> {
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
  Err(NativeDatabaseError::Verification {
    message: format!(
      "column {name} expected Arrow binary array, got {:?}",
      array.data_type()
    ),
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn streaming_reader_pages_ordered_rows_across_arrow_chunks_and_batch_limits() {
    let connection = Connection::open_in_memory().unwrap();
    connection
      .execute_batch(
        "CREATE TABLE items (
           id BIGINT NOT NULL,
           tag VARCHAR NOT NULL,
           metric UNION(i BIGINT, r DOUBLE),
           payload BLOB,
           ordinal UBIGINT NOT NULL
         )",
      )
      .unwrap();

    // Insert 2,600 rows (more than one 2048-row DuckDB vector chunk and more
    // than 5 pages of COPY_BATCH_ROWS=512) in reverse order so ORDER BY must
    // sort them before streaming.
    let total_rows = 2_600_i64;
    let mut appender = connection.appender("items").unwrap();
    for id in (0..total_rows).rev() {
      let tag = format!("row-{id:04}");
      let payload = vec![(id % 251) as u8; 4];
      appender
        .append_row(duckdb::params![
          id,
          tag,
          duckdb::types::Value::Null,
          payload,
          id as u64
        ])
        .unwrap();
    }
    appender.flush().unwrap();
    drop(appender);

    // Populate tagged numeric cells across multiple rows so UNION decoding is
    // exercised alongside NULLs.
    connection
      .execute_batch(
        "UPDATE items SET metric = union_value(i := id * 10)::UNION(i BIGINT, r DOUBLE) WHERE id % 3 = 1;
         UPDATE items SET metric = union_value(r := id * 0.5)::UNION(i BIGINT, r DOUBLE) WHERE id % 3 = 2;",
      )
      .unwrap();

    let columns = vec![
      ReadColumn {
        name: "id".to_owned(),
        kind: NativeColumnKind::BigInt,
      },
      ReadColumn {
        name: "tag".to_owned(),
        kind: NativeColumnKind::Varchar,
      },
      ReadColumn {
        name: "metric".to_owned(),
        kind: NativeColumnKind::TaggedNumeric,
      },
      ReadColumn {
        name: "payload".to_owned(),
        kind: NativeColumnKind::Blob,
      },
      ReadColumn {
        name: "ordinal".to_owned(),
        kind: NativeColumnKind::UBigInt,
      },
    ];
    let mut prepared = PreparedPagedReader::new(
      &connection,
      "items",
      columns,
      vec!["id".to_owned(), "tag".to_owned()],
    )
    .unwrap();
    assert!(prepared.is_streaming());
    let mut reader = prepared.stream().unwrap();

    let mut seen = Vec::new();
    let mut page_count = 0_usize;
    while let Some(page) = reader.next_page().unwrap() {
      assert!(!page.is_empty());
      assert!((page.len() as u64) <= COPY_BATCH_ROWS);
      page_count += 1;
      seen.extend(page);
    }

    assert_eq!(page_count, 6);
    assert_eq!(seen.len(), total_rows as usize);
    for (index, row) in seen.iter().enumerate() {
      let id = index as i64;
      assert_eq!(row[0], Cell::Integer(id));
      assert_eq!(row[1], Cell::Text(format!("row-{id:04}")));
      let expected_metric = match id % 3 {
        0 => Cell::Null,
        1 => Cell::Integer(id * 10),
        _ => Cell::Real((id as f64 * 0.5).to_bits()),
      };
      assert_eq!(row[2], expected_metric);
      assert_eq!(row[3], Cell::Blob(vec![(id % 251) as u8; 4]));
      assert_eq!(row[4], Cell::Integer(id));
    }
    assert!(reader.next_page().unwrap().is_none());
  }

  #[test]
  fn oversized_blob_tables_fall_back_to_pre_materialization_byte_bounded_pages() {
    let connection = Connection::open_in_memory().unwrap();
    connection
      .execute_batch("CREATE TABLE blobs (id BIGINT NOT NULL, payload BLOB NOT NULL)")
      .unwrap();

    // 3 rows of 3 MiB each = 9 MiB total (> 8 MiB MAX_BATCH_BYTES). Because
    // each row exceeds MAX_STREAMING_ROW_BYTES (4 KiB), PreparedPagedReader
    // must choose the byte-bounded fallback so DuckDB never materializes a
    // full 2048-row vector chunk of multi-MiB blobs.
    let payload = vec![0xAB_u8; 3 * 1024 * 1024];
    for id in [2_i64, 0, 1] {
      connection
        .execute(
          "INSERT INTO blobs VALUES (?, ?)",
          duckdb::params![id, payload.as_slice()],
        )
        .unwrap();
    }

    let mut prepared = PreparedPagedReader::new(
      &connection,
      "blobs",
      vec![
        ReadColumn {
          name: "id".to_owned(),
          kind: NativeColumnKind::BigInt,
        },
        ReadColumn {
          name: "payload".to_owned(),
          kind: NativeColumnKind::Blob,
        },
      ],
      vec!["id".to_owned()],
    )
    .unwrap();
    assert!(!prepared.is_streaming());
    let mut reader = prepared.stream().unwrap();

    let first = reader.next_page().unwrap().unwrap();
    let second = reader.next_page().unwrap().unwrap();
    assert!(reader.next_page().unwrap().is_none());

    assert_eq!(first.len(), 2);
    assert_eq!(second.len(), 1);
    assert_eq!(first[0][0], Cell::Integer(0));
    assert_eq!(first[1][0], Cell::Integer(1));
    assert_eq!(second[0][0], Cell::Integer(2));
  }
}
