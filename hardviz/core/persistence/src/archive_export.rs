//! Archive Export (#3314): the recorded minutes of a period as a CSV file.
//!
//! One file holds one [`ArchiveExportKind`], because the kinds have different
//! rows: one per minute for the machine, one per minute and GPU, fan, sensor
//! or process for the others. Process names are only in their own kind, so a
//! user who shares another file does not share them. Every kind starts with the
//! same two time columns, and one archive minute has the same time in each of
//! them.
//!
//! The file is for a spreadsheet first and other tools second:
//!
//! - it starts with a UTF-8 byte order mark, without which Excel reads the file
//!   in the system code page and garbles names that are not ASCII;
//! - the local time has the form a spreadsheet reads as a date, and the UTC time
//!   beside it stays unambiguous when the clocks change;
//! - units are part of the column name and do not follow a display setting;
//! - a reading that was not recorded is an empty cell, never 0.

use std::io;
use std::path::Path;

use chrono::{DateTime, Duration, Local, SecondsFormat, TimeZone, Utc};
use tempfile::NamedTempFile;
use tokio::io::AsyncWriteExt;

use crate::database::dispatch::{self, DispatchError, NativeOnly};

const BYTE_ORDER_MARK: &str = "\u{feff}";

/// How much of the period one database read covers. Reading in parts keeps
/// memory flat for a long period and lets the screens read in between.
const WINDOW: Duration = Duration::days(1);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArchiveExportKind {
  /// CPU, memory, temperature and power of the machine.
  Hardware,
  Gpu,
  Fan,
  /// Room temperature and humidity.
  Ambient,
  /// The top processes of each minute, with their names.
  Process,
}

impl ArchiveExportKind {
  pub const ALL: [Self; 5] = [
    Self::Hardware,
    Self::Gpu,
    Self::Fan,
    Self::Ambient,
    Self::Process,
  ];

  /// The column names after the two time columns, in the order the reader
  /// (`native_database::archive_export`) returns the cells. They are part of the
  /// file format: a spreadsheet or script refers to them.
  pub fn columns(self) -> &'static [&'static str] {
    match self {
      Self::Hardware => &[
        "cpu_usage_avg_percent",
        "cpu_usage_min_percent",
        "cpu_usage_max_percent",
        "memory_usage_avg_percent",
        "memory_usage_min_percent",
        "memory_usage_max_percent",
        "cpu_temperature_avg_celsius",
        "cpu_temperature_min_celsius",
        "cpu_temperature_max_celsius",
        "cpu_power_avg_watts",
        "cpu_power_min_watts",
        "cpu_power_max_watts",
        "gpu_power_avg_watts",
        "gpu_power_min_watts",
        "gpu_power_max_watts",
        "ane_power_avg_watts",
        "ane_power_min_watts",
        "ane_power_max_watts",
        "package_power_avg_watts",
        "package_power_min_watts",
        "package_power_max_watts",
      ],
      Self::Gpu => &[
        "gpu_name",
        "usage_avg_percent",
        "usage_min_percent",
        "usage_max_percent",
        "temperature_avg_celsius",
        "temperature_min_celsius",
        "temperature_max_celsius",
        "dedicated_memory_avg_kib",
        "dedicated_memory_min_kib",
        "dedicated_memory_max_kib",
        "core_clock_avg_mhz",
        "core_clock_min_mhz",
        "core_clock_max_mhz",
        "memory_clock_avg_mhz",
        "memory_clock_min_mhz",
        "memory_clock_max_mhz",
      ],
      Self::Fan => &["fan_name", "speed_avg_rpm"],
      Self::Ambient => &["sensor_name", "temperature_celsius", "humidity_percent"],
      Self::Process => &[
        "process_name",
        "pid",
        "cpu_usage_percent",
        "memory_kib",
        "running_seconds",
        "gpu_usage_percent",
      ],
    }
  }
}

/// One recorded row, in the order of [`ArchiveExportKind::columns`].
#[derive(Debug, Clone, PartialEq)]
pub struct ArchiveExportRow {
  pub at: DateTime<Utc>,
  pub cells: Vec<ArchiveExportCell>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ArchiveExportCell {
  /// Not recorded.
  Missing,
  Integer(i64),
  Reading(f64),
  Name(String),
}

/// The stored timestamps of the first and last row of a period.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordedStamps {
  pub first: String,
  pub first_at: DateTime<Utc>,
  pub last: String,
}

/// A finished export. `rows` is without the header, so a caller can say that the
/// period had no data or that a spreadsheet cannot open the whole file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArchiveExport {
  pub rows: u64,
}

#[derive(Debug, thiserror::Error)]
pub enum ArchiveExportError {
  #[error(transparent)]
  Read(#[from] DispatchError),
  #[error("the export file could not be written: {0}")]
  Write(#[from] io::Error),
  #[error("the history was replaced during the export")]
  Replaced,
}

/// Write the minutes recorded from `start` up to, but not including, `end` to
/// `destination`, with local times in the time zone of this PC.
///
/// The rows go to a temporary file in the same folder, which replaces
/// `destination` only once it is complete. An error leaves an existing file as it
/// was. To cancel, drop the future.
pub async fn export_csv(
  kind: ArchiveExportKind,
  start: DateTime<Utc>,
  end: DateTime<Utc>,
  destination: &Path,
) -> Result<NativeOnly<ArchiveExport>, ArchiveExportError> {
  // A file must not mix two histories.
  let times_replaced = dispatch::archive_export::times_replaced();
  let end = stamp_bound(&end);
  let recorded = match dispatch::archive_export::recorded_stamps(
    kind,
    stamp_bound(&start),
    end.clone(),
  )
  .await?
  {
    NativeOnly::NeedsNativeDatabase => return Ok(NativeOnly::NeedsNativeDatabase),
    NativeOnly::Available(recorded) => recorded,
  };

  let folder = destination.parent().unwrap_or(Path::new("."));
  let (file, temporary) = NamedTempFile::new_in(folder)?.into_parts();
  let mut file = tokio::fs::File::from_std(file);
  file.write_all(header(kind).as_bytes()).await?;

  let mut rows = 0;
  for (from, to) in recorded
    .into_iter()
    .flat_map(|recorded| read_windows(recorded, end.clone()))
  {
    let window = match dispatch::archive_export::select_rows(kind, from, to).await? {
      NativeOnly::NeedsNativeDatabase => return Ok(NativeOnly::NeedsNativeDatabase),
      NativeOnly::Available(window) => window,
    };
    if dispatch::archive_export::times_replaced() != times_replaced {
      return Err(ArchiveExportError::Replaced);
    }
    rows += window.len() as u64;
    file.write_all(lines(&window, &Local).as_bytes()).await?;
  }

  // `flush` is what reports a write that failed in the background.
  file.flush().await?;
  file.sync_all().await?;
  // Windows cannot rename a file that is still open.
  drop(file.into_std().await);
  temporary
    .persist(destination)
    .map_err(|error| ArchiveExportError::Write(error.error))?;
  Ok(NativeOnly::Available(ArchiveExport { rows }))
}

/// The stamps from `recorded.first` up to `end` in parts of [`WINDOW`], each from
/// its first bound up to its second. Every bound is compared with the stored text,
/// so consecutive windows share their bound as text and no row falls between two
/// of them.
pub(crate) fn read_windows(
  recorded: RecordedStamps,
  end: String,
) -> impl Iterator<Item = (String, String)> {
  let RecordedStamps {
    first,
    first_at,
    last,
  } = recorded;
  let mut from = first;
  let mut window_end = first_at;
  std::iter::from_fn(move || {
    if from > last || from >= end {
      return None;
    }
    window_end += WINDOW;
    let to = stamp_bound(&window_end).min(end.clone());
    Some((std::mem::replace(&mut from, to.clone()), to))
  })
}

/// `at` in the spelling the archive writers store, which makes the byte-wise
/// comparison with a stored stamp a comparison of the instants: `+`, `.` and the
/// digits sort in that order, so a whole second comes before its fractions.
pub(crate) fn stamp_bound(at: &DateTime<Utc>) -> String {
  at.to_rfc3339_opts(SecondsFormat::AutoSi, false)
}

fn header(kind: ArchiveExportKind) -> String {
  format!(
    "{BYTE_ORDER_MARK}time_local,time_utc,{}\r\n",
    kind.columns().join(",")
  )
}

fn lines<Tz: TimeZone>(rows: &[ArchiveExportRow], zone: &Tz) -> String {
  let mut text = String::new();
  for row in rows {
    let local = row.at.with_timezone(zone).naive_local();
    text.push_str(&local.format("%Y-%m-%d %H:%M:%S").to_string());
    text.push(',');
    text.push_str(&row.at.to_rfc3339_opts(SecondsFormat::Secs, true));
    for cell in &row.cells {
      text.push(',');
      push_cell(&mut text, cell);
    }
    text.push_str("\r\n");
  }
  text
}

fn push_cell(text: &mut String, cell: &ArchiveExportCell) {
  match cell {
    ArchiveExportCell::Integer(value) => text.push_str(&value.to_string()),
    // The archive stores `f32` readings widened to `f64`. Printed as `f64`, a
    // reading of 0.1 would come out as 0.10000000149011612.
    ArchiveExportCell::Reading(value) if value.is_finite() => {
      text.push_str(&(*value as f32).to_string());
    }
    ArchiveExportCell::Missing | ArchiveExportCell::Reading(_) => {}
    ArchiveExportCell::Name(name) => push_name(text, name),
  }
}

/// Names come from other programs and devices. A spreadsheet runs a cell that
/// starts with one of these characters as a formula, so such a name gets a
/// leading apostrophe, and quoting keeps separators inside the cell.
fn push_name(text: &mut String, name: &str) {
  let guard = if name.starts_with(['=', '+', '-', '@', '\t', '\r']) {
    "'"
  } else {
    ""
  };
  if name.contains([',', '"', '\r', '\n']) {
    text.push('"');
    text.push_str(guard);
    text.push_str(&name.replace('"', "\"\""));
    text.push('"');
  } else {
    text.push_str(guard);
    text.push_str(name);
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use chrono::FixedOffset;

  fn cell(cell: ArchiveExportCell) -> String {
    let mut text = String::new();
    push_cell(&mut text, &cell);
    text
  }

  fn name(name: &str) -> String {
    cell(ArchiveExportCell::Name(name.to_owned()))
  }

  #[test]
  fn a_missing_reading_is_an_empty_cell_and_zero_is_a_value() {
    assert_eq!(cell(ArchiveExportCell::Missing), "");
    assert_eq!(cell(ArchiveExportCell::Reading(f64::INFINITY)), "");
    assert_eq!(cell(ArchiveExportCell::Reading(0.0)), "0");
    assert_eq!(cell(ArchiveExportCell::Integer(0)), "0");
  }

  #[test]
  fn a_reading_prints_as_it_was_measured() {
    assert_eq!(cell(ArchiveExportCell::Reading(f64::from(0.1_f32))), "0.1");
    // Past the integers an `f32` can hold: 24 GiB of GPU memory in KiB.
    assert_eq!(cell(ArchiveExportCell::Integer(25_165_825)), "25165825");
  }

  #[test]
  fn a_name_stays_one_cell() {
    assert_eq!(name("ゲーム.exe"), "ゲーム.exe");
    assert_eq!(name("a,b"), "\"a,b\"");
    assert_eq!(name("say \"hi\""), "\"say \"\"hi\"\"\"");
    assert_eq!(name("two\nlines"), "\"two\nlines\"");
  }

  #[test]
  fn a_name_is_never_a_formula() {
    assert_eq!(name("=1+1"), "'=1+1");
    assert_eq!(name("-bash"), "'-bash");
    assert_eq!(name("@SUM(1,2)"), "\"'@SUM(1,2)\"");
    assert_eq!(name("a=b"), "a=b");
  }

  #[test]
  fn a_row_has_the_local_and_the_utc_time() {
    let row = ArchiveExportRow {
      at: "2026-12-31T15:00:30.250Z".parse().unwrap(),
      cells: vec![
        ArchiveExportCell::Name("Fan 1".to_owned()),
        ArchiveExportCell::Integer(900),
      ],
    };
    let tokyo = FixedOffset::east_opt(9 * 60 * 60).unwrap();

    assert_eq!(
      lines(&[row], &tokyo),
      "2027-01-01 00:00:30,2026-12-31T15:00:30Z,Fan 1,900\r\n"
    );
  }
}
