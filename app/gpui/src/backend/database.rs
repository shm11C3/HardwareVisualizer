//! The history database and the reads the Insights screen needs.

use std::path::{Path, PathBuf};

use chrono::{DateTime, Local, NaiveDate, SecondsFormat, TimeDelta, Utc};
use hardviz_persistence::database::{
  archive_queries::{
    AmbientArchiveBucket, ArchiveBucketTimestamp, ArchiveSeriesPoint, DataArchiveColumn,
    GpuArchiveColumn,
  },
  dispatch::{self, DispatchError},
  native_database::{
    AuthorityPaths, AuthorityRecovery, AuthorityState, MarkerFacts, NativeMetadataFacts,
    NativeState, create_empty_native_database, discard_interrupted_fresh_creation_work,
    inspect_authority, observe_authority, repair_authority_marker,
  },
  native_schema::{NATIVE_SCHEMA_VERSION, get_native_schema},
};
use hardviz_persistence::{
  archive_data::ProcessExecutable,
  archive_export::{self, ArchiveExportKind},
  backup::{self, BackupError, BackupLabel, upgrade_with_backup},
  baseline_period::load_period_baselines,
  cooling_covariate_comparison::load_cooling_covariate_comparison,
  cooling_rollup::{CpuLoadBand, DailyCoolingSummary},
  cooling_verdict::CoolingVerdict,
  detected_hardware,
  hardware_change::{
    self, HardwareChange, HardwareChangeRejection, HardwareChangeWriteError,
  },
  hardware_change_comparison::load_hardware_change_comparisons,
  period_temperature::load_period_temperatures,
  process_usage::{self, AppProcessUsage},
  volume_capacity::{VolumeCapacityHistoryRange, trend_records_since},
  workload_period::{self, WorkloadPeriods},
};

use super::{AppHistory, Cooling};
use crate::insights::{
  cooling_timeline::{CoolingPeriod, Fan, Load, Timeline, local_time},
  hardware_changes::{Edit, HardwareChanges},
  history::{Band, GpuHistory, History, PowerHistory, Range, Selection},
  storage_history::StorageHistory,
  volume_capacity::VolumeCapacity,
};

/// Whether the PC reports a CPU temperature is judged by this many days.
const COOLING_DAYS: u32 = 90;

pub fn paths(directory: &Path) -> AuthorityPaths {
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
/// repaired by guessing. `label` is for the backup that an upgrade needs.
pub async fn open(directory: &Path, label: BackupLabel) -> Result<(), String> {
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
    tokio::task::spawn_blocking(move || prepare_existing(&prepare, &label))
      .await
      .map_err(|e| e.to_string())??;
  }

  dispatch::init(paths, version);
  dispatch::adopt_startup_native_selected()
    .await
    .map_err(|e| e.to_string())
}

/// Why there is no history, for the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryProblem {
  /// Not translated.
  pub error: String,
  /// Written by a newer version of the app, so trying again cannot help this one.
  pub is_newer: bool,
}

/// What `error` of [`open`] means. Writes nothing.
pub fn explain(directory: &Path, error: String) -> HistoryProblem {
  let facts = observe_authority(&paths(directory), NATIVE_SCHEMA_VERSION);
  let is_newer = matches!(
    facts.native_metadata,
    NativeMetadataFacts::Present { schema_version, .. }
      | NativeMetadataFacts::Legacy { schema_version, .. }
      if schema_version > NATIVE_SCHEMA_VERSION
  );
  HistoryProblem { error, is_newer }
}

/// How the wish for an empty history ended. An error means that nothing has changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SetAside {
  /// The next start of the app makes an empty one.
  Moved,
  /// It can be opened by now.
  NotNeeded,
  /// Some of the files are left in `folder`. A start before the user has moved them
  /// back could take the rest for an empty history.
  Split { folder: PathBuf, reason: String },
}

/// Moves the history that [`open`] failed for out of the way. Deletes nothing. Only
/// after the user agreed.
pub async fn set_aside(directory: &Path) -> Result<SetAside, String> {
  match backup::set_history_aside(&paths(directory), crate::clock::now()).await {
    Ok(folder) => {
      tracing::info!(folder = %folder.display(), "the history was set aside");
      Ok(SetAside::Moved)
    }
    Err(BackupError::HistoryUsable) => Ok(SetAside::NotNeeded),
    Err(BackupError::HistorySplit { folder, reason }) => {
      Ok(SetAside::Split { folder, reason })
    }
    Err(error) => Err(why_not_moved(error)),
  }
}

/// These errors speak of a backup file, and none is involved here.
fn why_not_moved(error: BackupError) -> String {
  match error {
    BackupError::File(error) => error.to_string(),
    BackupError::Unreadable(error) => error.to_string(),
    error => error.to_string(),
  }
}

/// How a restore ended. An error means that nothing has changed.
#[derive(Debug, Clone, PartialEq)]
pub enum RestoreEnd {
  /// With what the backup holds beside its history.
  Restored(BackupLabel),
  /// The history that [`open`] failed for can be opened by now, and is as it was.
  HistoryUsable,
  /// As [`SetAside::Split`].
  Split { folder: PathBuf, reason: String },
}

/// Puts `backup` in the place of the history that [`open`] failed for, whose files
/// are kept as [`set_aside`] keeps them. Only after the user agreed.
pub async fn restore_unopenable(
  directory: &Path,
  backup: &Path,
) -> Result<RestoreEnd, String> {
  match backup::restore_unopenable(&paths(directory), backup, crate::clock::now()).await {
    Ok(restored) => {
      let folder = restored.previous.display();
      tracing::info!(%folder, "restored a backup and set the history aside");
      Ok(RestoreEnd::Restored(restored.contents.label))
    }
    Err(BackupError::HistoryUsable) => Ok(RestoreEnd::HistoryUsable),
    Err(BackupError::HistorySplit { folder, reason }) => {
      Ok(RestoreEnd::Split { folder, reason })
    }
    Err(error) => Err(error.to_string()),
  }
}

fn prepare_existing(paths: &AuthorityPaths, label: &BackupLabel) -> Result<(), String> {
  let version = NATIVE_SCHEMA_VERSION;
  upgrade_with_backup(paths, label).map_err(|e| e.to_string())?;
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
  let (cpu, memory, cpu_temperature, power, gpu) = tokio::join!(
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
  );
  History {
    range,
    read_at: crate::clock::now(),
    buckets: range.buckets(),
    cpu,
    memory,
    cpu_temperature,
    power,
    gpu,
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
  let minutes = average
    .iter()
    .map(|point| (point.timestamp, point.minute_count));
  let minutes = on_grid(range, 0, minutes);
  let place = |series| place(range, series, divisor);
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

/// Puts what was recorded on the bucket grid.
fn on_grid<T: Clone>(
  range: Range,
  empty: T,
  points: impl Iterator<Item = (i64, T)>,
) -> Vec<T> {
  let mut values = vec![empty; range.buckets().len()];
  for (timestamp, value) in points {
    let index = (timestamp - range.bucket_start(0)) / range.bucket_ms;
    if let Some(slot) = usize::try_from(index).ok().and_then(|i| values.get_mut(i)) {
      *slot = value;
    }
  }
  values
}

fn place(range: Range, series: Series, divisor: f32) -> Vec<Option<f32>> {
  let points = series.into_iter().map(|point| {
    let value = point.value.map(|value| value as f32 / divisor);
    (point.timestamp, value)
  });
  on_grid(range, None, points)
}

/// Every app recorded in the range, and since when GPU use is recorded at all.
pub async fn apps(range: Range) -> Result<AppHistory, String> {
  let start = range.start.to_rfc3339_opts(SecondsFormat::Millis, true);
  let (apps, gpu) = tokio::try_join!(
    process_usage::app_usage(range.start, range.end),
    // The first record is the same for every range, and an empty one is quick.
    dispatch::process_gpu_stats::select_process_gpu_stats(start.clone(), start),
  )
  .map_err(|e| e.to_string())?;
  let since = gpu.recorded_since;
  Ok(AppHistory {
    apps,
    gpu_since: since.and_then(|since| since.parse::<DateTime<Utc>>().ok()),
  })
}

pub async fn app_processes(
  name: &str,
  range: Range,
) -> Result<Vec<AppProcessUsage>, String> {
  let processes = process_usage::app_process_usage(name, range.start, range.end);
  processes.await.map_err(|e| e.to_string())
}

pub async fn workload_periods(
  start: DateTime<Utc>,
  end: DateTime<Utc>,
  threads: usize,
) -> Result<WorkloadPeriods, String> {
  let text = |time: DateTime<Utc>| time.to_rfc3339_opts(SecondsFormat::Millis, true);
  let periods = workload_period::workload_periods(text(start), text(end), threads);
  periods.await.map_err(|e| e.to_string())
}

/// Where the program behind each recorded process name is.
pub async fn executables() -> Result<Vec<ProcessExecutable>, String> {
  let executables = dispatch::process_executables::select_all().await;
  executables.map_err(|e| e.to_string())
}

pub async fn storage_history(days: u32) -> Result<StorageHistory, String> {
  let today = crate::clock::local_now().date_naive();
  // A stored period can reach back further than a date can.
  let since = today
    .checked_sub_days(chrono::Days::new(days.saturating_sub(1).into()))
    .unwrap_or(chrono::NaiveDate::MIN);
  let devices = dispatch::storage_health::records_since(since)
    .await
    .map_err(|e| e.to_string())?;
  Ok(StorageHistory::new(devices, days, today))
}

pub async fn volume_capacity(days: u32) -> Result<VolumeCapacity, String> {
  let now = crate::clock::now();
  let today = now.with_timezone(&Local).date_naive();
  let range = VolumeCapacityHistoryRange::for_period(days, now, today);
  let history = dispatch::volume_capacity::history(range, trend_records_since(today))
    .await
    .map_err(|e| e.to_string())?;
  Ok(VolumeCapacity::new(history, days, now))
}

/// What the Cooling tab answers first. Other programs get the same.
pub struct CoolingAnswer {
  pub verdict: CoolingVerdict,
  /// There are records, but none has a CPU temperature.
  pub has_no_temperature: bool,
  pub changes: Vec<HardwareChange>,
}

pub async fn cooling_answer() -> Result<CoolingAnswer, DispatchError> {
  let verdict = hardviz_persistence::cooling_verdict::load_cooling_verdict().await?;
  let summaries =
    hardviz_persistence::cooling_trend::load_cooling_trend(COOLING_DAYS).await?;
  let has_temperature = |day: &DailyCoolingSummary| {
    let bands = [&day.idle, &day.low, &day.mid, &day.high];
    bands.iter().any(|band| band.avg.is_some())
  };
  Ok(CoolingAnswer {
    verdict,
    has_no_temperature: !summaries.is_empty() && !summaries.iter().any(has_temperature),
    changes: hardware_change::list().await?,
  })
}

pub async fn cooling() -> Result<Cooling, String> {
  let answer = cooling_answer().await.map_err(|e| e.to_string())?;
  let bands =
    hardviz_persistence::cooling_band_comparison::load_cooling_band_comparison()
      .await
      .map_err(|e| e.to_string())?;
  let covariates = load_cooling_covariate_comparison(CpuLoadBand::Idle);
  let covariates = covariates.await.map_err(|e| e.to_string())?;
  let comparisons = load_hardware_change_comparisons().await;
  let comparisons = comparisons.map_err(|e| e.to_string())?;
  let temperatures = load_period_temperatures().await;
  let temperatures = temperatures.map_err(|e| e.to_string())?;
  let changes = HardwareChanges {
    list: answer.changes,
    periods: load_period_baselines().await.map_err(|e| e.to_string())?,
  };
  Ok(Cooling {
    verdict: answer.verdict,
    bands,
    covariates,
    comparisons,
    temperatures,
    detected: detected_hardware::detected_changes()
      .await
      .map_err(|e| e.to_string())?,
    has_no_temperature: answer.has_no_temperature,
    changes,
  })
}

pub async fn cooling_timeline(period: CoolingPeriod) -> Result<Timeline, String> {
  match period.days() {
    Some(days) => daily_timeline(days).await,
    None => {
      recent_timeline(Selection::Latest(period.period()).resolve(crate::clock::now()))
        .await
    }
  }
}

/// One day in small steps, also where the timeline shows whole days.
pub async fn cooling_day(date: NaiveDate) -> Result<Timeline, String> {
  recent_timeline(Range::day(date, crate::clock::now())).await
}

async fn daily_timeline(days: u32) -> Result<Timeline, String> {
  use hardviz_persistence::{cooling_fan_trend, cooling_trend};

  let (summaries, fans, changes) = tokio::try_join!(
    async {
      let days = cooling_trend::load_cooling_trend(days).await;
      days.map_err(|e| e.to_string())
    },
    async {
      let fans = cooling_fan_trend::load_cooling_fan_trend(days).await;
      fans.map_err(|e| e.to_string())
    },
    async { hardware_change::list().await.map_err(|e| e.to_string()) },
  )?;
  // A day is summarized when it is over. A change of today is shown at once.
  let today = crate::clock::local_now().date_naive();
  let changed_today = changes.iter().any(|change| change.date == today);
  let last = if changed_today {
    today
  } else {
    today.pred_opt().unwrap_or(today)
  };
  Ok(Timeline::daily(&summaries, &fans.series, days, last))
}

async fn recent_timeline(range: Range) -> Result<Timeline, String> {
  use DataArchiveColumn as Column;

  let (start, end, width) = (&range.start, &range.end, range.bucket_ms);
  let grid = ArchiveBucketTimestamp::Start;
  let (temperature, usage, power, fans, room) = tokio::try_join!(
    data_band(
      range,
      [
        Column::CpuTemperatureAvg,
        Column::CpuTemperatureMin,
        Column::CpuTemperatureMax
      ]
    ),
    data_band(range, [Column::CpuAvg, Column::CpuMin, Column::CpuMax]),
    data_band(
      range,
      [
        Column::CpuPowerAvg,
        Column::CpuPowerMin,
        Column::CpuPowerMax
      ]
    ),
    async {
      dispatch::fan_archive::select_fan_archive_series(start, end, width, grid)
        .await
        .map_err(|e| e.to_string())
    },
    async {
      dispatch::ambient_archive::select_ambient_archive_series(start, end, width, grid)
        .await
        .map_err(|e| e.to_string())
    },
  )?;
  let read_room = |value: fn(&AmbientArchiveBucket) -> Option<f64>| {
    let points = room.buckets.iter();
    let points = points.map(|bucket| {
      let value = value(bucket).map(|value| value as f32);
      (bucket.timestamp, value)
    });
    on_grid(range, None, points)
  };
  Ok(Timeline {
    times: range.buckets().into_iter().map(local_time).collect(),
    width: TimeDelta::milliseconds(range.bucket_ms),
    temperature,
    load: Load::Usage(usage.average),
    power,
    fans: fans
      .into_iter()
      .map(|fan| Fan {
        name: fan.source,
        rpm: place(range, fan.points, 1.),
      })
      .collect(),
    room: read_room(|bucket| bucket.ambient_avg),
    above_room: read_room(|bucket| bucket.delta_avg),
    ..Timeline::default()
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
    Ok(()) => Ok(Ok(())),
    Err(HardwareChangeWriteError::Rejected(rejection)) => Ok(Err(rejection)),
    Err(error) => Err(error.to_string()),
  }
}

pub async fn dismiss_detected_change(
  moment: chrono::NaiveDateTime,
) -> Result<(), String> {
  let dismissed = detected_hardware::dismiss(moment).await;
  dismissed.map_err(|e| e.to_string())
}

/// How many rows the file has.
pub async fn export_csv(
  kind: ArchiveExportKind,
  range: Range,
  file: &Path,
) -> Result<u64, String> {
  let export = archive_export::export_csv(kind, range.start, range.end, file).await;
  Ok(export.map_err(|e| e.to_string())?.rows)
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::insights::history::{Period, Read, Selection};
  use chrono::{Duration, TimeZone};
  use hardviz_persistence::{
    archive_data::{
      GpuData, HardwareArchiveRow, HardwareData, ProcessGpuStatData, ProcessStatData,
    },
    database::native_database::NativeSchemaDefinition,
    hardware_change::{HardwareChange, HardwareChangePart, HardwareChangeParts},
  };

  fn reading(average: f32) -> HardwareData {
    HardwareData {
      avg: Some(average),
      max: Some(average + 1.),
      min: Some(average - 1.),
    }
  }

  fn gpu(name: &str) -> GpuData {
    const MIB: i32 = 1024;
    GpuData {
      gpu_id: Some(name.to_owned()),
      gpu_name: name.to_owned(),
      usage_avg: Some(40.),
      usage_max: Some(90.),
      usage_min: Some(5.),
      temperature_avg: Some(55.),
      temperature_max: Some(60),
      temperature_min: Some(50),
      dedicated_memory_avg: Some(2_048 * MIB),
      dedicated_memory_max: Some(3_072 * MIB),
      dedicated_memory_min: Some(1_024 * MIB),
      core_clock_avg: Some(1_800),
      core_clock_max: Some(2_500),
      core_clock_min: Some(210),
      memory_clock_avg: Some(6_500),
      memory_clock_max: Some(7_000),
      memory_clock_min: Some(405),
    }
  }

  fn process(pid: i32, name: &str, execution_sec: i32) -> ProcessStatData {
    ProcessStatData {
      pid,
      process_name: name.to_owned(),
      cpu_usage: 12.5,
      memory_usage: 3_072,
      execution_sec,
    }
  }

  fn label() -> BackupLabel {
    crate::saved::backup::label(None, &Default::default())
  }

  #[tokio::test]
  async fn what_was_recorded_is_read_back() {
    let folder = tempfile::tempdir().unwrap();
    open(folder.path(), label()).await.unwrap();
    let now = Utc.timestamp_opt(1_800_000_000, 0).unwrap();
    let range = Selection::Latest(Period::Hour).resolve(now);
    let recorded = now - Duration::minutes(30);
    let row = HardwareArchiveRow {
      cpu: reading(10.),
      memory: reading(50.),
      cpu_temperature: reading(60.),
      cpu_power: reading(1.),
      gpu_power: reading(20.),
      ane_power: reading(3.),
      package_power: reading(24.),
    };
    dispatch::data_archive::insert(row, recorded).await.unwrap();
    for name in ["card", "other card"] {
      let data = gpu(name);
      dispatch::gpu_archive::insert(data, recorded).await.unwrap();
    }
    let processes = vec![
      process(7, "game", 90),
      process(8, "idle", 30),
      // How long it ran is not known.
      process(9, "unknown", 0),
    ];
    dispatch::process_stats::insert(processes, recorded)
      .await
      .unwrap();
    // The PID of the second one belonged to another program.
    let usage = [(7, "game"), (8, "former")].map(|(pid, name)| ProcessGpuStatData {
      pid,
      process_name: name.to_owned(),
      gpu_usage: 75.,
      covered_seconds: 60.,
    });
    dispatch::process_gpu_stats::insert(usage.into(), 60., recorded)
      .await
      .unwrap();

    let read = history(range, Some("card".to_owned())).await;
    let place = range.position(recorded.timestamp_millis());
    assert_eq!(read.buckets, range.buckets());
    let check = |band: &Read<Band>, average, range| {
      let band = band.as_ref().unwrap();
      assert_eq!(band.average.iter().flatten().count(), 1);
      assert_eq!(band.average[place], Some(average));
      assert_eq!(band.range[place], Some(range));
    };
    check(&read.cpu, 10., (9., 11.));
    check(&read.memory, 50., (49., 51.));
    check(&read.cpu_temperature, 60., (59., 61.));
    check(&read.power.cpu, 1., (0., 2.));
    check(&read.power.gpu, 20., (19., 21.));
    check(&read.power.ane, 3., (2., 4.));
    check(&read.power.package, 24., (23., 25.));
    let card = read.gpu.unwrap();
    check(&card.usage, 40., (5., 90.));
    check(&card.temperature, 55., (50., 60.));
    check(&card.memory, 2., (1., 3.));
    check(&card.core_clock, 1_800., (210., 2_500.));
    check(&card.memory_clock, 6_500., (405., 7_000.));

    let mut read = apps(range).await.unwrap();
    assert!(read.gpu_since.is_some());
    read
      .apps
      .sort_by(|a, b| a.process_name.cmp(&b.process_name));
    let apps = read.apps.iter().map(|app| {
      let gpu = app.usage.gpu.map(|gpu| gpu.avg_usage);
      (app.process_name.as_str(), app.usage.avg_cpu_usage, gpu)
    });
    assert_eq!(
      apps.collect::<Vec<_>>(),
      [
        ("game", 12.5, Some(75.)),
        ("idle", 12.5, Some(0.)),
        ("unknown", 12.5, Some(0.)),
      ]
    );
    let processes = app_processes("game", range).await.unwrap();
    assert_eq!(processes.len(), 1);
    assert_eq!(processes[0].pid, 7);
    assert_eq!(processes[0].usage.avg_memory_kib, 3_072.);
    assert_eq!(history(range, None).await.gpu, None);
    dispatch::shutdown().await.unwrap();
  }

  #[tokio::test]
  async fn a_hardware_change_is_recorded_moved_and_deleted() {
    let folder = tempfile::tempdir().unwrap();
    open(folder.path(), label()).await.unwrap();
    let today = crate::clock::local_now().date_naive();
    let change = |days_ago| {
      let parts = HardwareChangeParts::new([HardwareChangePart::Cooler]).unwrap();
      HardwareChange::new(today - Duration::days(days_ago), parts, None)
    };
    let edit = |edit| async { edit_hardware_changes(edit).await.unwrap() };
    let list = || async { cooling().await.unwrap().changes.list };

    edit(Edit::Record(change(3))).await.unwrap();
    assert_eq!(list().await, [change(3)]);
    edit(Edit::Replace(change(3).date, change(2)))
      .await
      .unwrap();
    assert_eq!(list().await, [change(2)]);
    // Refusing the future is an answer, not a failure of the database, which goes by
    // the real date.
    assert!(edit(Edit::Record(change(-36_500))).await.is_err());
    edit(Edit::Delete(change(2).date)).await.unwrap();
    assert_eq!(list().await, []);
    dispatch::shutdown().await.unwrap();
  }

  #[tokio::test]
  async fn a_history_that_is_not_usable_is_reported_and_left_alone() {
    let folder = tempfile::tempdir().unwrap();
    let paths = paths(folder.path());
    create_empty_native_database(paths.clone(), get_native_schema())
      .await
      .unwrap();
    prepare_existing(&paths, &label()).unwrap();
    std::fs::write(&paths.native_database, "damaged").unwrap();
    let before = contents(folder.path());
    let error = open(folder.path(), label()).await.unwrap_err();
    assert!(!explain(folder.path(), error).is_newer);
    assert_eq!(contents(folder.path()), before);
  }

  #[tokio::test]
  async fn a_history_set_aside_is_kept_and_makes_room_for_an_empty_one() {
    let folder = tempfile::tempdir().unwrap();
    let paths = paths(folder.path());
    create_empty_native_database(paths.clone(), get_native_schema())
      .await
      .unwrap();
    assert_eq!(set_aside(folder.path()).await, Ok(SetAside::NotNeeded));
    std::fs::write(&paths.native_database, "damaged").unwrap();
    assert!(open(folder.path(), label()).await.is_err());

    assert_eq!(set_aside(folder.path()).await, Ok(SetAside::Moved));
    let kept: Vec<_> = std::fs::read_dir(folder.path())
      .unwrap()
      .map(|entry| entry.unwrap().path().join("hv-database.duckdb"))
      .filter_map(|file| std::fs::read(file).ok())
      .collect();
    assert_eq!(kept, [b"damaged"]);
    open(folder.path(), label()).await.unwrap();
  }

  #[test]
  fn a_failed_move_does_not_speak_of_a_backup() {
    let error = std::io::Error::other("used by another process");
    let reason = why_not_moved(BackupError::File(error));
    assert_eq!(reason, "used by another process");
  }

  #[tokio::test]
  async fn a_backup_takes_the_place_of_a_history_that_cannot_be_opened() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("chosen.hvbackup");
    let data = folder.path().join("data");
    std::fs::create_dir(&data).unwrap();
    open(&data, label()).await.unwrap();
    backup::create_backup(label(), &file).await.unwrap();
    dispatch::shutdown().await.unwrap();

    let usable = restore_unopenable(&data, &file).await;
    assert_eq!(usable, Ok(RestoreEnd::HistoryUsable));

    let live = paths(&data).native_database;
    std::fs::write(&live, "damaged").unwrap();
    // The damaged file is no backup either.
    assert!(restore_unopenable(&data, &live).await.is_err());
    assert_eq!(std::fs::read(&live).unwrap(), b"damaged");
    let restored = restore_unopenable(&data, &file).await.unwrap();
    assert!(matches!(restored, RestoreEnd::Restored(_)), "{restored:?}");
    prepare_existing(&paths(&data), &label()).unwrap();
  }

  #[tokio::test]
  async fn a_history_of_a_newer_version_is_recognized() {
    let folder = tempfile::tempdir().unwrap();
    let newer = NativeSchemaDefinition {
      version: NATIVE_SCHEMA_VERSION + 1,
      upgrades: &[],
      ..get_native_schema()
    };
    create_empty_native_database(paths(folder.path()), newer)
      .await
      .unwrap();
    let error = open(folder.path(), label()).await.unwrap_err();
    assert!(explain(folder.path(), error).is_newer);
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
      minute_count: 1,
    };
    let after = range.buckets().len() as i64;
    let result = band(
      range,
      (
        vec![point(1, 20.), point(after, 1.), point(-1, 1.)],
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
