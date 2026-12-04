//! Bounded, deterministic streaming table reads used by finalization,
//! reconciliation, and post-reopen verification.
//!
//! Each table is read through a single ordered streaming DuckDB cursor
//! (`Statement::stream_arrow`), pulling one vector chunk at a time and slicing
//! it into pages bounded by [`COPY_BATCH_ROWS`] and [`MAX_BATCH_BYTES`]. That
//! keeps client-side memory bounded by a fixed batch budget without repeating
//! `WHERE key > ? ORDER BY key LIMIT ...` scans over unindexed candidate
//! tables.

use duckdb::arrow::array::{
  Array, BinaryArray, BinaryViewArray, Float64Array, Int64Array, LargeBinaryArray,
  LargeStringArray, StringArray, StringViewArray, UInt64Array,
};
use duckdb::arrow::record_batch::RecordBatch;
use duckdb::{ArrowStream, Connection, Statement};

use super::NativeDatabaseError;
use super::cell::{
  COPY_BATCH_ROWS, Cell, MAX_BATCH_BYTES, NativeColumnKind, quote_identifier,
};

/// One column read back from a DuckDB table.
#[derive(Clone, Debug)]
pub(super) struct ReadColumn {
  pub(super) name: String,
  pub(super) kind: NativeColumnKind,
}

/// Prepared ordered read over one DuckDB table.
///
/// Split from [`PagedReader`] so the prepared [`Statement`] lives on the
/// caller's stack while [`PagedReader`] borrows it as a streaming Arrow cursor
/// without self-referential storage.
pub(super) struct PreparedPagedReader<'conn> {
  statement: Statement<'conn>,
  columns: Vec<ReadColumn>,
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
    for key in &key_columns {
      if !columns.iter().any(|column| &column.name == key) {
        return Err(NativeDatabaseError::SchemaMismatch {
          table: table.to_owned(),
          detail: format!("paging key {key} is not part of the read projection"),
        });
      }
    }

    let select_list = columns
      .iter()
      .map(projection)
      .collect::<Vec<_>>()
      .join(", ");
    let order_by = key_columns
      .iter()
      .map(|key| quote_identifier(key))
      .collect::<Vec<_>>()
      .join(", ");
    let sql = format!(
      "SELECT {select_list} FROM {} ORDER BY {order_by}",
      quote_identifier(table)
    );
    let statement = connection.prepare(&sql).map_err(|error| {
      NativeDatabaseError::duckdb("prepare streaming table read", error)
    })?;
    Ok(Self { statement, columns })
  }

  /// Start streaming ordered pages from this prepared statement.
  pub(super) fn stream(&mut self) -> Result<PagedReader<'_>, NativeDatabaseError> {
    let stream = self.statement.stream_arrow([]).map_err(|error| {
      NativeDatabaseError::duckdb("start streaming table read", error)
    })?;
    Ok(PagedReader {
      stream,
      columns: &self.columns,
      current_batch: None,
      row_index: 0,
      finished: false,
    })
  }
}

/// Streams a table in bounded pages ordered by its key columns.
pub(super) struct PagedReader<'stmt> {
  stream: ArrowStream<'stmt>,
  columns: &'stmt [ReadColumn],
  current_batch: Option<RecordBatch>,
  row_index: usize,
  finished: bool,
}

impl PagedReader<'_> {
  /// The next page of decoded rows, or `None` once the table is exhausted.
  pub(super) fn next_page(
    &mut self,
  ) -> Result<Option<Vec<Vec<Cell>>>, NativeDatabaseError> {
    if self.finished {
      return Ok(None);
    }

    let mut page = Vec::new();
    let mut bytes = 0_u64;

    while (page.len() as u64) < COPY_BATCH_ROWS {
      if !self.ensure_current_batch()? {
        self.finished = true;
        break;
      }
      let batch = self
        .current_batch
        .as_ref()
        .expect("ensure_current_batch returned true");

      let row_bytes = estimate_row_bytes(batch, self.row_index, self.columns)?;
      if !page.is_empty() && bytes.saturating_add(row_bytes) > MAX_BATCH_BYTES {
        break;
      }

      let row = decode_arrow_row(batch, self.row_index, self.columns)?;
      self.row_index += 1;
      bytes = bytes.saturating_add(row_bytes);
      page.push(row);
    }

    if page.is_empty() {
      self.finished = true;
      Ok(None)
    } else {
      Ok(Some(page))
    }
  }

  fn ensure_current_batch(&mut self) -> Result<bool, NativeDatabaseError> {
    loop {
      let needs_next = match &self.current_batch {
        Some(batch) => self.row_index >= batch.num_rows(),
        None => true,
      };
      if !needs_next {
        return Ok(true);
      }
      self.current_batch = None;
      self.row_index = 0;
      match self.stream.next() {
        Some(Ok(batch)) => {
          if batch.num_rows() > 0 {
            self.current_batch = Some(batch);
            return Ok(true);
          }
        }
        Some(Err(error)) => {
          self.finished = true;
          return Err(NativeDatabaseError::duckdb(
            "read streaming table batch",
            error,
          ));
        }
        None => return Ok(false),
      }
    }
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
  fn streaming_reader_splits_pages_at_max_batch_bytes_without_dropping_rows() {
    let connection = Connection::open_in_memory().unwrap();
    connection
      .execute_batch("CREATE TABLE blobs (id BIGINT NOT NULL, payload BLOB NOT NULL)")
      .unwrap();

    // 3 rows of 3 MiB each = 9 MiB total (> 8 MiB MAX_BATCH_BYTES), so page 1
    // must take 2 rows (6 MiB) and page 2 must take the 3rd row (3 MiB).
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
