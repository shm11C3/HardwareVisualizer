//! The PoC's own history database and the reads the Insights screen needs.

use std::path::Path;

use chrono::{DateTime, SecondsFormat, Utc};
use hardviz_persistence::database::{
  archive_queries::{
    ArchiveBucketTimestamp, ArchiveSeriesPoint, DataArchiveColumn, GpuArchiveColumn,
  },
  dispatch::{self, NativeOnly},
  native_database::{
    AuthorityPaths, AuthorityRecovery, AuthorityState, create_empty_native_database,
    discard_interrupted_fresh_creation_work, inspect_authority, observe_authority,
    repair_authority_marker, upgrade_selected_native_database,
  },
};

use super::Cooling;
use crate::history::{Band, CoolingDay, GpuHistory, History, ProcessHistoryRow, Range};

/// Days of daily summaries on the Cooling tab.
const COOLING_DAYS: u32 = 90;

/// The schema the shipped app records with. The file has no dependency on the
/// app crate, which is also how Core's integration tests load it.
#[path = "../../../hardviz/app/src/database/native_schema_definitions.rs"]
mod schema;

/// Open the database in `directory`, creating it on the first run. Anything
/// other than an empty folder or a healthy native database is reported, never
/// repaired by guessing.
pub async fn open(directory: &Path) -> Result<(), String> {
  let paths =
    AuthorityPaths::in_directory(directory, "hv-database.db", "hv-database.duckdb");
  let version = schema::NATIVE_SCHEMA_VERSION;
  let definition = schema::get_native_schema();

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
  let version = schema::NATIVE_SCHEMA_VERSION;
  upgrade_selected_native_database(paths, schema::get_native_schema())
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

pub async fn history(range: Range, gpu: Option<String>) -> Result<History, String> {
  use DataArchiveColumn as Column;

  let gpu_history = async {
    match gpu {
      Some(name) => gpu_history(range, &name).await.map(Some),
      None => Ok(None),
    }
  };
  let (cpu, memory, cpu_temperature, gpu, processes) = tokio::try_join!(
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
    gpu_history,
    processes(range),
  )?;
  Ok(History {
    range,
    buckets: range.buckets(),
    cpu,
    memory,
    cpu_temperature,
    gpu,
    processes,
  })
}

async fn gpu_history(range: Range, name: &str) -> Result<GpuHistory, String> {
  use GpuArchiveColumn as Column;

  /// GPU memory is archived in KiB.
  const KIB_PER_GIB: f32 = 1024. * 1024.;

  let (usage, temperature, memory) = tokio::try_join!(
    gpu_band(
      range,
      name,
      [Column::UsageAvg, Column::UsageMin, Column::UsageMax],
      1.
    ),
    gpu_band(
      range,
      name,
      [
        Column::TemperatureAvg,
        Column::TemperatureMin,
        Column::TemperatureMax
      ],
      1.
    ),
    gpu_band(
      range,
      name,
      [
        Column::DedicatedMemoryAvg,
        Column::DedicatedMemoryMin,
        Column::DedicatedMemoryMax
      ],
      KIB_PER_GIB
    ),
  )?;
  Ok(GpuHistory {
    usage,
    temperature,
    memory,
  })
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
  let place = |series: Series| {
    let mut values = vec![None; buckets.len()];
    for point in series {
      let index = (point.timestamp - buckets[0]) / range.bucket_ms;
      if let Some(slot) = usize::try_from(index).ok().and_then(|i| values.get_mut(i)) {
        *slot = point.value.map(|value| value as f32 / divisor);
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
    while let Some(next) = days.last().and_then(|day| day.date.succ_opt())
      && next < summary.date
    {
      days.push(CoolingDay {
        date: next,
        average: None,
        range: None,
        idle: None,
      });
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
  Ok(Cooling { delta, days })
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::history::{Period, Selection};
  use chrono::TimeZone;

  #[test]
  fn a_band_keeps_gaps_and_ignores_points_outside_the_range() {
    let range = Selection::Latest(Period::Hour)
      .resolve(Utc.timestamp_opt(1_800_000_000, 0).unwrap());
    let first = range.buckets()[0];
    let point = |offset: i64, value: f64| ArchiveSeriesPoint {
      timestamp: first + offset * range.bucket_ms,
      value: Some(value),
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
    assert_eq!(result.average[0], None);
    assert_eq!(result.average[1], Some(2.));
    assert_eq!(result.range[1], Some((1., 3.)));
    // A maximum without a minimum is not a range.
    assert_eq!(result.range[2], None);
  }
}
