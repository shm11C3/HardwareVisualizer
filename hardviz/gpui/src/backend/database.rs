//! The history database and the reads the Insights screen needs.

use std::path::Path;

use chrono::{DateTime, NaiveDate, SecondsFormat, Utc};
use hardviz_persistence::database::{
  archive_queries::{
    ArchiveBucketTimestamp, ArchiveSeriesPoint, DataArchiveColumn, GpuArchiveColumn,
  },
  dispatch::{self, NativeOnly},
  native_database::{
    AuthorityPaths, AuthorityRecovery, AuthorityState, MarkerFacts, NativeMetadataFacts,
    NativeState, create_empty_native_database, discard_interrupted_fresh_creation_work,
    inspect_authority, observe_authority, repair_authority_marker,
    upgrade_selected_native_database,
  },
  native_schema::{NATIVE_SCHEMA_VERSION, get_native_schema},
};
use hardviz_persistence::{
  baseline_period::load_period_baselines,
  hardware_change::{self, HardwareChangeRejection, HardwareChangeWriteError},
};

use super::Cooling;
use crate::{
  hardware_changes::{Edit, HardwareChanges},
  history::{
    Band, CoolingDay, GpuHistory, History, PowerHistory, ProcessHistoryRow, Range,
  },
};

/// Days of daily summaries on the Cooling tab.
const COOLING_DAYS: u32 = 90;

fn paths(directory: &Path) -> AuthorityPaths {
  AuthorityPaths::in_directory(directory, "hv-database.db", "hv-database.duckdb")
}

/// Whether the history in `directory` is still the SQLite one of 1.x, which only
/// 1.x can convert (ADR 0025). Writes nothing.
pub fn is_unconverted(directory: &Path) -> bool {
  let paths = paths(directory);
  // The usual case, without opening the native database once more.
  if !paths.source_database.is_file() {
    return false;
  }
  let facts = observe_authority(&paths, NATIVE_SCHEMA_VERSION);
  !may_be_selected(&facts.native_metadata, &facts.marker)
}

fn may_be_selected(native: &NativeMetadataFacts, marker: &MarkerFacts) -> bool {
  match native {
    NativeMetadataFacts::Present { state, .. }
    | NativeMetadataFacts::Legacy { state, .. } => *state == NativeState::Selected,
    NativeMetadataFacts::Absent | NativeMetadataFacts::Invalid => false,
    // The marker is written last, so with one the conversion was finished and
    // the file only cannot be read right now.
    NativeMetadataFacts::Unreadable => *marker != MarkerFacts::Absent,
  }
}

/// Open the database in `directory`, creating it on the first run. Anything
/// other than an empty folder or a healthy native database is reported, never
/// repaired by guessing.
pub async fn open(directory: &Path) -> Result<(), String> {
  let paths = paths(directory);
  let version = NATIVE_SCHEMA_VERSION;
  let definition = get_native_schema();

  let is_empty = ![
    &paths.source_database,
    &paths.native_database,
    &paths.marker,
  ]
  .iter()
  .any(|path| path.exists());
  if is_empty {
    discard_interrupted_fresh_creation_work(&paths).map_err(|e| e.to_string())?;
    create_empty_native_database(paths.clone(), definition)
      .await
      .map_err(|e| e.to_string())?;
  } else {
    let prepare = paths.clone();
    tokio::task::spawn_blocking(move || prepare_existing(&prepare))
      .await
      .map_err(|e| e.to_string())??;
  }

  dispatch::init(paths, version);
  dispatch::adopt_startup_native_selected()
    .await
    .map_err(|e| e.to_string())
}

fn prepare_existing(paths: &AuthorityPaths) -> Result<(), String> {
  let version = NATIVE_SCHEMA_VERSION;
  upgrade_selected_native_database(paths, get_native_schema())
    .map_err(|e| e.to_string())?;
  let mut state = inspect_authority(&observe_authority(paths, version));
  if let AuthorityState::Inconsistent {
    recovery: AuthorityRecovery::RepairSelectionMarkerFromNativeMetadata,
    ..
  } = state
  {
    repair_authority_marker(paths).map_err(|e| e.to_string())?;
    state = inspect_authority(&observe_authority(paths, version));
  }
  match state {
    AuthorityState::NativeSelected => Ok(()),
    other => Err(format!("the history database is not usable: {other:?}")),
  }
}

pub async fn history(range: Range, gpu: Option<String>) -> History {
  use DataArchiveColumn as Column;

  let gpu_history = async {
    match gpu {
      Some(name) => Some(gpu_history(range, &name).await),
      None => None,
    }
  };
  let (cpu, memory, cpu_temperature, power, gpu, processes) = tokio::join!(
    data_band(range, [Column::CpuAvg, Column::CpuMin, Column::CpuMax]),
    data_band(range, [Column::RamAvg, Column::RamMin, Column::RamMax]),
    data_band(
      range,
      [
        Column::CpuTemperatureAvg,
        Column::CpuTemperatureMin,
        Column::CpuTemperatureMax
      ]
    ),
    power_history(range),
    gpu_history,
    processes(range),
  );
  History {
    range,
    buckets: range.buckets(),
    cpu,
    memory,
    cpu_temperature,
    power,
    gpu,
    processes,
  }
}

async fn power_history(range: Range) -> PowerHistory {
  use DataArchiveColumn as Column;

  let (cpu, gpu, ane, package) = tokio::join!(
    data_band(
      range,
      [
        Column::CpuPowerAvg,
        Column::CpuPowerMin,
        Column::CpuPowerMax
      ]
    ),
    data_band(
      range,
      [
        Column::GpuPowerAvg,
        Column::GpuPowerMin,
        Column::GpuPowerMax
      ]
    ),
    data_band(
      range,
      [
        Column::AnePowerAvg,
        Column::AnePowerMin,
        Column::AnePowerMax
      ]
    ),
    data_band(
      range,
      [
        Column::PackagePowerAvg,
        Column::PackagePowerMin,
        Column::PackagePowerMax
      ]
    ),
  );
  PowerHistory {
    cpu,
    gpu,
    ane,
    package,
  }
}

async fn gpu_history(range: Range, name: &str) -> GpuHistory {
  use GpuArchiveColumn as Column;

  /// GPU memory is archived in KiB.
  const KIB_PER_GIB: f32 = 1024. * 1024.;

  let read = |columns, divisor| gpu_band(range, name, columns, divisor);
  let (usage, temperature, memory, core_clock, memory_clock) = tokio::join!(
    read([Column::UsageAvg, Column::UsageMin, Column::UsageMax], 1.),
    read(
      [
        Column::TemperatureAvg,
        Column::TemperatureMin,
        Column::TemperatureMax
      ],
      1.
    ),
    read(
      [
        Column::DedicatedMemoryAvg,
        Column::DedicatedMemoryMin,
        Column::DedicatedMemoryMax
      ],
      KIB_PER_GIB
    ),
    read(
      [
        Column::CoreClockAvg,
        Column::CoreClockMin,
        Column::CoreClockMax
      ],
      1.
    ),
    read(
      [
        Column::MemoryClockAvg,
        Column::MemoryClockMin,
        Column::MemoryClockMax
      ],
      1.
    ),
  );
  GpuHistory {
    usage,
    temperature,
    memory,
    core_clock,
    memory_clock,
  }
}

/// Average, minimum and maximum column, in that order.
async fn data_band(
  range: Range,
  columns: [DataArchiveColumn; 3],
) -> Result<Band, String> {
  let read = |column| async move {
    dispatch::data_archive::select_data_archive_series(
      column,
      &range.start,
      &range.end,
      range.bucket_ms,
      ArchiveBucketTimestamp::Start,
    )
    .await
    .map_err(|e| e.to_string())
  };
  let [average, minimum, maximum] = columns;
  let series = tokio::try_join!(read(average), read(minimum), read(maximum))?;
  Ok(band(range, series, 1.))
}

async fn gpu_band(
  range: Range,
  name: &str,
  columns: [GpuArchiveColumn; 3],
  divisor: f32,
) -> Result<Band, String> {
  let read = |column| async move {
    dispatch::gpu_archive::select_gpu_archive_series(
      column,
      name,
      &range.start,
      &range.end,
      range.bucket_ms,
      ArchiveBucketTimestamp::Start,
    )
    .await
    .map_err(|e| e.to_string())
  };
  let [average, minimum, maximum] = columns;
  let series = tokio::try_join!(read(average), read(minimum), read(maximum))?;
  Ok(band(range, series, divisor))
}

type Series = Vec<ArchiveSeriesPoint>;

/// Put three separately read series on one bucket grid.
fn band(
  range: Range,
  (average, minimum, maximum): (Series, Series, Series),
  divisor: f32,
) -> Band {
  let buckets = range.buckets();
  let index = |point: &ArchiveSeriesPoint| {
    let index = (point.timestamp - buckets[0]) / range.bucket_ms;
    usize::try_from(index)
      .ok()
      .filter(|index| *index < buckets.len())
  };
  let mut minutes = vec![0; buckets.len()];
  for point in &average {
    if let Some(index) = index(point) {
      minutes[index] = point.value_count;
    }
  }
  let place = |series: Series| {
    let mut values = vec![None; buckets.len()];
    for point in series {
      if let Some(index) = index(&point) {
        values[index] = point.value.map(|value| value as f32 / divisor);
      }
    }
    values
  };
  Band {
    average: place(average),
    range: place(minimum)
      .into_iter()
      .zip(place(maximum))
      .map(|(minimum, maximum)| minimum.zip(maximum))
      .collect(),
    minutes,
  }
}

async fn processes(range: Range) -> Result<Vec<ProcessHistoryRow>, String> {
  let bound = |time: DateTime<Utc>| time.to_rfc3339_opts(SecondsFormat::Millis, true);
  let (start, end) = (bound(range.start), bound(range.end));
  let (records, gpu) = tokio::try_join!(
    async {
      dispatch::process_stats::select_process_stats(&start, &end, true)
        .await
        .map_err(|e| e.to_string())
    },
    async {
      dispatch::process_gpu_stats::select_process_gpu_stats(start.clone(), end.clone())
        .await
        .map_err(|e| e.to_string())
    },
  )?;
  let gpu = match gpu {
    NativeOnly::Available(stats) => stats.records,
    NativeOnly::NeedsNativeDatabase => Vec::new(),
  };
  // A PID alone is reused by other programs.
  let mut gpu: std::collections::HashMap<(i64, String), f64> = gpu
    .into_iter()
    .map(|record| ((record.pid, record.process_name), record.avg_gpu_usage))
    .collect();
  Ok(
    records
      .into_iter()
      .filter(|record| record.total_execution_sec > 0)
      .map(|record| {
        let key = (record.pid, record.process_name);
        let gpu = gpu.remove(&key).map(|value| value as f32);
        ProcessHistoryRow {
          pid: key.0,
          name: key.1,
          cpu: record.avg_cpu_usage as f32,
          gpu,
          memory_mib: (record.avg_memory_usage / 1024.) as f32,
          seconds: record.total_execution_sec,
        }
      })
      .collect(),
  )
}

pub async fn cooling() -> Result<Cooling, String> {
  let delta = hardviz_persistence::cooling_baseline_delta::load_cooling_baseline_delta()
    .await
    .map_err(|e| e.to_string())?;
  let summaries = hardviz_persistence::cooling_trend::load_cooling_trend(COOLING_DAYS)
    .await
    .map_err(|e| e.to_string())?;

  // Days without a summary are absent; put them back as gaps.
  let mut days = Vec::<CoolingDay>::new();
  for summary in summaries {
    if let Some(before) = summary.date.pred_opt() {
      add_gaps(&mut days, before);
    }
    let bands = [&summary.idle, &summary.low, &summary.mid, &summary.high];
    let (total, minutes) = bands
      .iter()
      .filter_map(|band| {
        band
          .avg
          .map(|average| (average, band.sample_minutes as f32))
      })
      .fold((0., 0.), |(total, minutes), (average, weight)| {
        (total + average * weight, minutes + weight)
      });
    let minimum = bands.iter().filter_map(|band| band.min).reduce(f32::min);
    let maximum = bands.iter().filter_map(|band| band.max).reduce(f32::max);
    days.push(CoolingDay {
      date: summary.date,
      average: (minutes > 0.).then_some(total / minutes),
      range: minimum.zip(maximum),
      idle: summary.idle.avg,
    });
  }
  let changes = HardwareChanges {
    list: native(hardware_change::list().await.map_err(|e| e.to_string())?)?,
    periods: load_period_baselines().await.map_err(|e| e.to_string())?,
  };
  // A day is summarized when it is over. A change of today is shown at once.
  if let Some(change) = changes.list.last() {
    add_gaps(&mut days, change.date);
  }
  Ok(Cooling {
    delta,
    days,
    changes,
  })
}

pub async fn edit_hardware_changes(
  edit: Edit,
) -> Result<Result<(), HardwareChangeRejection>, String> {
  let written = match edit {
    Edit::Record(change) => hardware_change::record(change).await,
    Edit::Replace(date, change) => hardware_change::update(date, change).await,
    Edit::Delete(date) => hardware_change::delete(date).await,
  };
  match written {
    Ok(done) => native(done).map(Ok),
    Err(HardwareChangeWriteError::Rejected(rejection)) => Ok(Err(rejection)),
    Err(error) => Err(error.to_string()),
  }
}

/// Adds days without readings, up to and with `last`.
fn add_gaps(days: &mut Vec<CoolingDay>, last: NaiveDate) {
  while let Some(next) = days.last().and_then(|day| day.date.succ_opt())
    && next <= last
  {
    days.push(CoolingDay {
      date: next,
      average: None,
      range: None,
      idle: None,
    });
  }
}

/// This app opens no other database, so anything else is a failure.
fn native<T>(answer: NativeOnly<T>) -> Result<T, String> {
  match answer {
    NativeOnly::Available(value) => Ok(value),
    NativeOnly::NeedsNativeDatabase => Err("the history is not converted".into()),
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::history::{Period, Selection};
  use chrono::TimeZone;

  #[test]
  fn days_without_readings_reach_to_the_last_change() {
    let day = |text: &str| text.parse::<NaiveDate>().unwrap();
    let dates = |days: &[CoolingDay]| days.iter().map(|d| d.date).collect::<Vec<_>>();
    let mut days = Vec::new();
    add_gaps(&mut days, day("2026-12-30"));
    assert!(days.is_empty(), "nothing was recorded yet");
    days.push(CoolingDay {
      date: day("2026-12-28"),
      average: Some(50.),
      range: None,
      idle: None,
    });
    add_gaps(&mut days, day("2026-12-01"));
    assert_eq!(days.len(), 1);
    add_gaps(&mut days, day("2026-12-30"));
    let expected = ["2026-12-28", "2026-12-29", "2026-12-30"].map(day);
    assert_eq!(dates(&days), expected);
    assert_eq!(days[2].average, None);
  }

  /// Every file with its content.
  fn contents(directory: &Path) -> Vec<(std::ffi::OsString, Vec<u8>)> {
    let mut files: Vec<_> = std::fs::read_dir(directory)
      .unwrap()
      .map(|entry| entry.unwrap())
      .map(|entry| (entry.file_name(), std::fs::read(entry.path()).unwrap()))
      .collect();
    files.sort();
    files
  }

  #[tokio::test]
  async fn an_unconverted_history_is_recognized_and_left_alone() {
    let directory =
      std::env::temp_dir().join(format!("hardviz-gpui-sqlite-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&directory);
    assert!(!is_unconverted(&directory));
    assert!(!directory.exists());

    std::fs::create_dir_all(&directory).unwrap();
    let paths = paths(&directory);
    assert!(!is_unconverted(&directory));
    std::fs::write(&paths.source_database, b"SQLite format 3\0").unwrap();
    std::fs::write(directory.join("settings.json"), b"{}").unwrap();
    let before = contents(&directory);
    assert!(is_unconverted(&directory));
    assert_eq!(contents(&directory), before);

    // An interrupted conversion.
    std::fs::write(&paths.native_database, b"half a copy").unwrap();
    let before = contents(&directory);
    assert!(is_unconverted(&directory));
    assert_eq!(contents(&directory), before);

    // 1.x keeps the old file until it has started once with the converted one.
    std::fs::remove_file(&paths.native_database).unwrap();
    std::fs::remove_file(&paths.source_database).unwrap();
    create_empty_native_database(paths.clone(), get_native_schema())
      .await
      .unwrap();
    std::fs::write(&paths.source_database, b"SQLite format 3\0").unwrap();
    let before = contents(&directory);
    assert!(!is_unconverted(&directory));
    assert_eq!(contents(&directory), before);
    std::fs::remove_dir_all(&directory).unwrap();
  }

  #[test]
  fn only_a_finished_conversion_counts_as_selected() {
    let native = |state| NativeMetadataFacts::Legacy {
      state,
      schema_version: 1,
    };
    let selected = |native| may_be_selected(&native, &MarkerFacts::Absent);
    assert!(selected(native(NativeState::Selected)));
    assert!(!selected(native(NativeState::FinalizedUnselected)));
    assert!(!selected(NativeMetadataFacts::Absent));
    assert!(!selected(NativeMetadataFacts::Invalid));
    // A locked file is not a missing conversion.
    let unreadable = NativeMetadataFacts::Unreadable;
    assert!(!may_be_selected(&unreadable, &MarkerFacts::Absent));
    assert!(may_be_selected(&unreadable, &MarkerFacts::Unreadable));
  }

  #[test]
  fn a_band_keeps_gaps_and_ignores_points_outside_the_range() {
    let range = Selection::Latest(Period::Hour)
      .resolve(Utc.timestamp_opt(1_800_000_000, 0).unwrap());
    let first = range.buckets()[0];
    let point = |offset: i64, value: f64| ArchiveSeriesPoint {
      timestamp: first + offset * range.bucket_ms,
      value: Some(value),
      value_count: 1,
    };
    let result = band(
      range,
      (
        vec![point(1, 20.), point(9_999, 1.), point(-1, 1.)],
        vec![point(1, 10.)],
        vec![point(1, 30.), point(2, 5.)],
      ),
      10.,
    );
    assert_eq!(result.minutes[..3], [0, 1, 0]);
    assert_eq!(result.average[0], None);
    assert_eq!(result.average[1], Some(2.));
    assert_eq!(result.range[1], Some((1., 3.)));
    // A maximum without a minimum is not a range.
    assert_eq!(result.range[2], None);
  }
}
