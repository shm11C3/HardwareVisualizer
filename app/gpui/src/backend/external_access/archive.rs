//! The recorded history, as other programs get it.

mod cooling;
pub mod processes;

use std::sync::atomic::{AtomicBool, Ordering};

use chrono::{DateTime, Utc};
use hardviz_mcp::query::{
  History, HistoryCapability, HistoryQuery, HistorySubject, Metric, Name, Point,
  QueryError, Series,
};
use hardviz_persistence::database::{
  archive_queries::{
    ArchiveBucketTimestamp, ArchiveSeriesPoint, DataArchiveColumn, GpuArchiveColumn,
  },
  dispatch::{self, DispatchError},
};

const MINUTE_MS: i64 = 60_000;

/// Each query is its own read of the database, so that the screens get their turn in
/// between, and dropping the future ends the one that runs.
#[derive(Default)]
pub struct Archive {
  /// Reads against a database that was never opened would panic in Core.
  is_open: bool,
  is_recording: AtomicBool,
  /// Held by the one query that reads.
  turn: tokio::sync::Mutex<()>,
}

/// Average, minimum and maximum column, in that order.
enum Source {
  Machine([DataArchiveColumn; 3]),
  /// With what turns a recorded value into the unit of the metric.
  Gpu([GpuArchiveColumn; 3], f64),
  Fans,
}

impl Archive {
  pub fn new(is_open: bool) -> Self {
    Self {
      is_open,
      ..Self::default()
    }
  }

  pub fn follow(&self, is_recording: bool) {
    self.is_recording.store(is_recording, Ordering::Relaxed);
  }

  pub fn is_recording(&self) -> bool {
    self.is_recording.load(Ordering::Relaxed)
  }

  pub async fn capability(&self) -> HistoryCapability {
    let oldest = self.oldest_record().await;
    HistoryCapability {
      available: oldest.is_ok(),
      recording: self.is_open && self.is_recording(),
      oldest_record: oldest.ok().flatten(),
      max_points: HistoryQuery::MAX_POINTS,
      max_series: HistoryQuery::MAX_SERIES as u32,
    }
  }

  async fn oldest_record(&self) -> Result<Option<DateTime<Utc>>, QueryError> {
    if !self.is_open {
      return Err(QueryError::HistoryUnavailable);
    }
    dispatch::cooling_daily_summary::earliest_archived_timestamp()
      .await
      .map_err(unavailable)
  }

  /// `query` is valid by itself.
  pub async fn history(
    &self,
    query: &HistoryQuery,
    now: DateTime<Utc>,
  ) -> Result<History, QueryError> {
    let window = Window::new(query, now)?;
    let _turn = self.turn.lock().await;
    let oldest_record = self.oldest_record().await?;
    let mut series = Vec::new();
    let mut metrics_without_records = Vec::new();
    let mut gpu_names = None;
    let mut is_device_known = query.device.is_none();
    let mut other_devices = Vec::new();
    for &metric in &query.metrics {
      let found = match source(metric)? {
        Source::Machine(columns) => {
          let points = window.machine(columns).await?;
          Recorded {
            series: points
              .map(|points| (HistorySubject::Machine, points))
              .into_iter()
              .collect(),
            ..Default::default()
          }
        }
        Source::Gpu(columns, factor) => {
          let names = match &mut gpu_names {
            Some(names) => names,
            unread => unread.insert(
              dispatch::gpu_archive::select_gpu_names()
                .await
                .map_err(unavailable)?,
            ),
          };
          window.gpus(names, columns, factor, query).await?
        }
        Source::Fans => window.fans(query).await?,
      };
      is_device_known |= found.has_device;
      if found.series.is_empty() && (found.has_device || found.others.is_empty()) {
        metrics_without_records.push(metric);
      }
      for name in found.others {
        if !other_devices.contains(&name) {
          other_devices.push(name);
        }
      }
      let found = found.series;
      if series.len() + found.len() > HistoryQuery::MAX_SERIES {
        return Err(too_many_series(&found));
      }
      series.extend(found.into_iter().map(|(subject, points)| Series {
        metric,
        unit: metric.unit(),
        subject,
        points,
      }));
    }
    if !is_device_known && !other_devices.is_empty() {
      return Err(unknown_device(&other_devices));
    }
    Ok(History {
      start: window.start,
      end: window.end,
      minutes_per_point: window.minutes,
      recording: self.is_recording(),
      oldest_record,
      starts_before_oldest_record: oldest_record
        .is_some_and(|oldest| window.start < oldest),
      series,
      metrics_without_records,
    })
  }
}

/// The cause is for the log only.
fn unavailable(error: DispatchError) -> QueryError {
  tracing::warn!(%error, "the history could not be read for another program");
  QueryError::HistoryUnavailable
}

fn unknown_device(others: &[Name]) -> QueryError {
  let names = others.iter().map(|name| format!("{:?}", name.as_str()));
  let names: Vec<_> = names.collect();
  QueryError::InvalidQuery {
    detail: format!(
      "no GPU or fan with the name in `device` has records in this range. Others that were recorded: {}",
      names.join(", ")
    ),
  }
}

fn too_many_series(found: &[(HistorySubject, Vec<Point>)]) -> QueryError {
  let names = found.iter().filter_map(|(subject, _)| match subject {
    HistorySubject::Machine => None,
    HistorySubject::Gpu { name, .. } | HistorySubject::Fan { name } => {
      Some(format!("{:?}", name.as_str()))
    }
  });
  let names: Vec<_> = names.collect();
  let mut detail = format!(
    "the answer would have more than {} series. Ask for fewer metrics",
    HistoryQuery::MAX_SERIES
  );
  if !names.is_empty() {
    detail += &format!(", or for one `device` of {}", names.join(", "));
  }
  QueryError::InvalidQuery { detail }
}

fn source(metric: Metric) -> Result<Source, QueryError> {
  use DataArchiveColumn as Data;
  use GpuArchiveColumn as Gpu;
  Ok(match metric {
    Metric::CpuUsage => Source::Machine([Data::CpuAvg, Data::CpuMin, Data::CpuMax]),
    Metric::CpuTemperature => Source::Machine([
      Data::CpuTemperatureAvg,
      Data::CpuTemperatureMin,
      Data::CpuTemperatureMax,
    ]),
    Metric::CpuPower => {
      Source::Machine([Data::CpuPowerAvg, Data::CpuPowerMin, Data::CpuPowerMax])
    }
    Metric::MemoryUsage => Source::Machine([Data::RamAvg, Data::RamMin, Data::RamMax]),
    Metric::GpuPower => {
      Source::Machine([Data::GpuPowerAvg, Data::GpuPowerMin, Data::GpuPowerMax])
    }
    Metric::AnePower => {
      Source::Machine([Data::AnePowerAvg, Data::AnePowerMin, Data::AnePowerMax])
    }
    Metric::PackagePower => Source::Machine([
      Data::PackagePowerAvg,
      Data::PackagePowerMin,
      Data::PackagePowerMax,
    ]),
    Metric::GpuUsage => Source::Gpu([Gpu::UsageAvg, Gpu::UsageMin, Gpu::UsageMax], 1.),
    Metric::GpuTemperature => Source::Gpu(
      [
        Gpu::TemperatureAvg,
        Gpu::TemperatureMin,
        Gpu::TemperatureMax,
      ],
      1.,
    ),
    // Recorded in KiB.
    Metric::GpuMemoryDedicated => Source::Gpu(
      [
        Gpu::DedicatedMemoryAvg,
        Gpu::DedicatedMemoryMin,
        Gpu::DedicatedMemoryMax,
      ],
      1024.,
    ),
    Metric::GpuClockCore => Source::Gpu(
      [Gpu::CoreClockAvg, Gpu::CoreClockMin, Gpu::CoreClockMax],
      1.,
    ),
    Metric::GpuClockMemory => Source::Gpu(
      [
        Gpu::MemoryClockAvg,
        Gpu::MemoryClockMin,
        Gpu::MemoryClockMax,
      ],
      1.,
    ),
    Metric::MotherboardFan => Source::Fans,
    Metric::GpuClockLimits | Metric::GpuFanLevel | Metric::MotherboardTemperature => {
      return Err(QueryError::Internal);
    }
  })
}

#[derive(Default)]
struct Recorded {
  series: Vec<(HistorySubject, Vec<Point>)>,
  /// Whether the GPU or fan that the query names is among the recorded ones.
  has_device: bool,
  /// The recorded GPUs or fans that the query does not ask for.
  others: Vec<Name>,
}

/// Nothing is recorded later than `now`.
fn until_now(
  start: DateTime<Utc>,
  end: DateTime<Utc>,
  now: DateTime<Utc>,
) -> Result<(DateTime<Utc>, DateTime<Utc>), QueryError> {
  let invalid = |detail: &str| {
    Err(QueryError::InvalidQuery {
      detail: detail.to_owned(),
    })
  };
  let end = end.min(now);
  if start >= end {
    return invalid("`start` is in the future.");
  }
  if start < DateTime::UNIX_EPOCH {
    return invalid("`start` is before 1970.");
  }
  Ok((start, end))
}

struct Window {
  start: DateTime<Utc>,
  end: DateTime<Utc>,
  minutes: u32,
}

impl Window {
  fn new(query: &HistoryQuery, now: DateTime<Utc>) -> Result<Self, QueryError> {
    let (start, end) = until_now(query.start.to_utc(), query.end.to_utc(), now)?;
    // Like the database, which rounds each end down to a millisecond.
    let length = (end.timestamp_millis() - start.timestamp_millis()) as u64;
    let minutes = length.div_ceil(u64::from(query.points()) * MINUTE_MS as u64);
    Ok(Self {
      start,
      end,
      // It fits for thousands of years.
      minutes: u32::try_from(minutes.max(1)).unwrap_or(u32::MAX),
    })
  }

  fn width(&self) -> i64 {
    i64::from(self.minutes) * MINUTE_MS
  }

  /// `None` without any record.
  async fn machine(
    &self,
    columns: [DataArchiveColumn; 3],
  ) -> Result<Option<Vec<Point>>, QueryError> {
    let read = async |column| {
      dispatch::data_archive::select_data_archive_series(
        column,
        &self.start,
        &self.end,
        self.width(),
        ArchiveBucketTimestamp::Start,
      )
      .await
      .map_err(unavailable)
    };
    let [average, minimum, maximum] = columns;
    let average = read(average).await?;
    if is_empty(&average) {
      return Ok(None);
    }
    let range = Some((read(minimum).await?, read(maximum).await?));
    Ok(Some(self.points(average, range, 1.)))
  }

  async fn gpus(
    &self,
    names: &[String],
    columns: [GpuArchiveColumn; 3],
    factor: f64,
    query: &HistoryQuery,
  ) -> Result<Recorded, QueryError> {
    let mut found = Recorded::default();
    for recorded_name in names {
      let name = Name::new(recorded_name);
      if !query.wants_device(&name) {
        found.others.push(name);
        continue;
      }
      found.has_device = true;
      let read = async |column| {
        dispatch::gpu_archive::select_gpu_archive_series(
          column,
          recorded_name,
          &self.start,
          &self.end,
          self.width(),
          ArchiveBucketTimestamp::Start,
        )
        .await
        .map_err(unavailable)
      };
      let [average, minimum, maximum] = columns;
      let average = read(average).await?;
      if is_empty(&average) {
        continue;
      }
      let range = Some((read(minimum).await?, read(maximum).await?));
      let subject = HistorySubject::Gpu { name };
      found
        .series
        .push((subject, self.points(average, range, factor)));
    }
    Ok(found)
  }

  async fn fans(&self, query: &HistoryQuery) -> Result<Recorded, QueryError> {
    let fans = dispatch::fan_archive::select_fan_archive_series(
      &self.start,
      &self.end,
      self.width(),
      ArchiveBucketTimestamp::Start,
    )
    .await
    .map_err(unavailable)?;
    let mut found = Recorded::default();
    for fan in fans.into_iter().filter(|fan| !is_empty(&fan.points)) {
      let name = Name::new(&fan.source);
      if query.wants_device(&name) {
        found.has_device = true;
        let points = self.points(fan.points, None, 1.);
        found.series.push((HistorySubject::Fan { name }, points));
      } else {
        found.others.push(name);
      }
    }
    Ok(found)
  }

  /// All series of one window have the same places in time.
  fn points(
    &self,
    average: Vec<ArchiveSeriesPoint>,
    range: Option<(Vec<ArchiveSeriesPoint>, Vec<ArchiveSeriesPoint>)>,
    factor: f64,
  ) -> Vec<Point> {
    let value = |point: &ArchiveSeriesPoint| {
      let value = point.value.filter(|value| value.is_finite())?;
      // What is beyond comes from the conversion.
      Some((value * factor * 100.).round() / 100.)
    };
    let (minimum, maximum) = range.unwrap_or_default();
    let points = average.iter().enumerate().filter_map(|(place, point)| {
      let average = value(point);
      // The three are read one after the other. A record written in between must
      // not give a gap a range.
      let bound = |bounds: &[ArchiveSeriesPoint]| {
        average.and_then(|_| bounds.get(place).and_then(value))
      };
      Some(Point {
        start: DateTime::from_timestamp_millis(point.timestamp)?,
        average,
        minimum: bound(&minimum),
        maximum: bound(&maximum),
        recorded_minutes: u32::try_from(point.minute_count).unwrap_or_default(),
      })
    });
    points.collect()
  }
}

fn is_empty(points: &[ArchiveSeriesPoint]) -> bool {
  points.iter().all(|point| point.value.is_none())
}

#[cfg(test)]
mod tests {
  use chrono::TimeDelta;
  use hardviz_persistence::archive_data::{
    FanArchiveRow, GpuData, HardwareArchiveRow, HardwareData,
  };

  use super::*;
  use crate::backend::database;

  fn now() -> DateTime<Utc> {
    DateTime::from_timestamp(1_800_000_000, 0).unwrap()
  }

  fn query(metrics: &[Metric], minutes: i64, points: u32) -> HistoryQuery {
    HistoryQuery {
      metrics: metrics.into(),
      start: (now() - TimeDelta::minutes(minutes)).into(),
      end: now().into(),
      points: Some(points),
      device: None,
    }
  }

  #[test]
  fn a_point_is_as_short_as_the_query_allows_but_never_below_a_minute() {
    let minutes = |length, points| {
      let window = Window::new(&query(&[], length, points), now()).unwrap();
      window.minutes
    };
    assert_eq!(minutes(60, 120), 1);
    assert_eq!(minutes(120, 120), 1);
    assert_eq!(minutes(121, 120), 2);
    assert_eq!(minutes(525_600, 1_000), 526);
  }

  #[test]
  fn parts_of_a_millisecond_do_not_add_a_point() {
    let mut query = query(&[], 1, 1);
    query.start -= TimeDelta::microseconds(100);
    query.end += TimeDelta::microseconds(100);
    let later = now() + TimeDelta::hours(1);
    assert_eq!(Window::new(&query, later).unwrap().minutes, 2);
  }

  #[test]
  fn a_record_written_between_the_reads_does_not_give_a_gap_a_range() {
    let window = Window::new(&query(&[], 2, 2), now()).unwrap();
    let point = |value| ArchiveSeriesPoint {
      timestamp: 0,
      value,
      minute_count: i64::from(value.is_some()),
    };
    let bound = || vec![point(Some(1.)), point(Some(2.))];
    let found = window.points(
      vec![point(Some(1.5)), point(None)],
      Some((bound(), bound())),
      1.,
    );
    assert_eq!((found[0].minimum, found[0].maximum), (Some(1.), Some(1.)));
    assert_eq!((found[1].minimum, found[1].maximum), (None, None));
  }

  #[test]
  fn a_range_ends_now_at_the_latest() {
    let mut query = query(&[], 60, 60);
    query.end = (now() + TimeDelta::days(1)).into();
    assert_eq!(Window::new(&query, now()).unwrap().end, now());
    query.start = (now() + TimeDelta::hours(1)).into();
    assert!(Window::new(&query, now()).is_err());
  }

  #[tokio::test]
  async fn without_a_database_the_history_is_unavailable_and_not_empty() {
    let archive = Archive::new(false);
    archive.follow(true);
    let query = query(&[Metric::CpuUsage], 60, 60);
    let answer = archive.history(&query, now()).await;
    assert_eq!(answer, Err(QueryError::HistoryUnavailable));
    let capability = archive.capability().await;
    assert!(!capability.available && !capability.recording);
  }

  fn stats(average: impl Into<Option<f32>>) -> HardwareData {
    let average = average.into();
    HardwareData {
      avg: average,
      max: average.map(|average| average + 1.),
      min: average.map(|average| average - 1.),
    }
  }

  fn row(cpu: f32) -> HardwareArchiveRow {
    HardwareArchiveRow {
      cpu: stats(cpu),
      memory: stats(50.),
      cpu_temperature: stats(None),
      cpu_power: stats(None),
      gpu_power: stats(None),
      ane_power: stats(None),
      package_power: stats(None),
    }
  }

  fn gpu(id: &str, name: &str, usage: f32) -> GpuData {
    GpuData {
      gpu_id: Some(id.to_owned()),
      gpu_name: name.to_owned(),
      usage_avg: Some(usage),
      usage_max: Some(usage + 5.),
      usage_min: Some(usage - 5.),
      temperature_avg: None,
      temperature_max: None,
      temperature_min: None,
      dedicated_memory_avg: Some(2),
      dedicated_memory_max: Some(3),
      dedicated_memory_min: Some(1),
      core_clock_avg: None,
      core_clock_max: None,
      core_clock_min: None,
      memory_clock_avg: None,
      memory_clock_max: None,
      memory_clock_min: None,
    }
  }

  fn fans(count: u32) -> Vec<FanArchiveRow> {
    let fan = |number| FanArchiveRow {
      source: format!("Fan {number}"),
      rpm: 1_000 + number,
    };
    (0..count).map(fan).collect()
  }

  #[tokio::test]
  async fn what_was_recorded_is_answered() {
    let folder = tempfile::tempdir().unwrap();
    let label = crate::saved::backup::label(None, &Default::default());
    database::open(folder.path(), label).await.unwrap();
    let archive = Archive::new(true);
    let metrics = [
      Metric::CpuUsage,
      Metric::CpuTemperature,
      Metric::GpuUsage,
      Metric::GpuMemoryDedicated,
      Metric::MotherboardFan,
    ];
    let ask = async |query: &HistoryQuery| archive.history(query, now()).await;

    let empty = ask(&query(&metrics, 60, 6)).await.unwrap();
    assert_eq!(empty.metrics_without_records, metrics);
    assert!(empty.series.is_empty() && !empty.recording);
    assert_eq!(empty.oldest_record, None);

    // Two minutes of the same point, and then nothing for two points.
    let minutes_ago = |minutes| now() - TimeDelta::minutes(minutes);
    let oldest = minutes_ago(35);
    for (at, cpu) in [(oldest, 10.), (minutes_ago(34), 20.), (minutes_ago(5), 70.)] {
      dispatch::data_archive::insert(row(cpu), at).await.unwrap();
      for (id, name, usage) in [("1", "twin", 20.), ("2", "twin", 40.), ("3", "one", 7.)]
      {
        let gpu = gpu(id, name, usage);
        dispatch::gpu_archive::insert(gpu, at).await.unwrap();
      }
      dispatch::fan_archive::insert(fans(2), at).await.unwrap();
    }
    archive.follow(true);

    let answer = ask(&query(&metrics, 60, 6)).await.unwrap();
    assert!(answer.recording && answer.starts_before_oldest_record);
    assert_eq!(answer.oldest_record, Some(oldest));
    assert_eq!(answer.minutes_per_point, 10);
    assert_eq!(answer.metrics_without_records, [Metric::CpuTemperature]);
    let subject = |place: usize| answer.series[place].subject.clone();
    let gpu = |name: &str| HistorySubject::Gpu {
      name: Name::new(name),
    };
    assert_eq!(answer.series.len(), 7);
    assert_eq!(subject(1), gpu("one"));
    assert_eq!(subject(2), gpu("twin"));

    let recorded = |place: usize| {
      let points = answer.series[place].points.iter();
      let points = points.filter(|point| point.recorded_minutes > 0);
      let points = points.map(|point| {
        let minutes = point.recorded_minutes;
        (point.average, point.minimum, point.maximum, minutes)
      });
      points.collect::<Vec<_>>()
    };
    let point = |average, minimum, maximum| (Some(average), Some(minimum), Some(maximum));
    let with =
      |(average, minimum, maximum), minutes| (average, minimum, maximum, minutes);
    assert_eq!(
      recorded(0),
      [with(point(15., 9., 21.), 2), with(point(70., 69., 71.), 1)]
    );
    // Both of the same name count as one minute.
    assert_eq!(recorded(2)[0], with(point(30., 15., 45.), 2));
    assert_eq!(recorded(3)[0], with(point(2_048., 1_024., 3_072.), 2));
    assert_eq!(recorded(5)[0], (Some(1_000.), None, None, 2));
    let gaps = answer.series[0].points.iter();
    let gaps = gaps.filter(|point| point.average.is_none());
    assert_eq!(gaps.count(), answer.series[0].points.len() - 2);

    let one = HistoryQuery {
      device: Some(Name::new("Fan 1")),
      ..query(&metrics, 30, 6)
    };
    let one = ask(&one).await.unwrap();
    assert!(!one.starts_before_oldest_record);
    let subjects = one.series.into_iter().map(|series| series.subject);
    let fan = HistorySubject::Fan {
      name: Name::new("Fan 1"),
    };
    assert_eq!(subjects.collect::<Vec<_>>(), [HistorySubject::Machine, fan]);
    // The GPUs have records, only not under this name.
    assert_eq!(one.metrics_without_records, [Metric::CpuTemperature]);

    let partial = HistoryQuery {
      device: Some(Name::new("twi")),
      ..query(&metrics, 60, 6)
    };
    let Err(QueryError::InvalidQuery { detail }) = ask(&partial).await else {
      panic!("there is no such device");
    };
    assert!(
      detail.ends_with(r#""one", "twin", "Fan 0", "Fan 1""#),
      "{detail}"
    );

    let before = HistoryQuery {
      end: minutes_ago(40).into(),
      device: Some(Name::new("twin")),
      ..query(&[Metric::GpuUsage], 60, 6)
    };
    let before = ask(&before).await.unwrap();
    assert_eq!(before.metrics_without_records, [Metric::GpuUsage]);

    dispatch::fan_archive::insert(fans(9), minutes_ago(1))
      .await
      .unwrap();
    let too_many = ask(&query(&[Metric::MotherboardFan], 60, 6)).await;
    let Err(QueryError::InvalidQuery { detail }) = too_many else {
      panic!("nine fans are too many: {too_many:?}");
    };
    assert!(detail.contains("\"Fan 8\""), "{detail}");

    processes::tests::what_was_recorded_is_answered(&archive, now()).await;
    cooling::tests::a_hardware_change_has_only_its_date(&archive).await;

    dispatch::shutdown().await.unwrap();
    let closed = ask(&query(&metrics, 60, 6)).await;
    assert_eq!(closed, Err(QueryError::HistoryUnavailable));
  }
}
