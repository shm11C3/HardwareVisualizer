//! Which programs were recorded, as other programs get it. Core has more than the
//! names, such as where a program is. Nothing of that is answered.

use std::cmp::Ordering;

use chrono::{DateTime, SecondsFormat, Utc};
use hardviz_mcp::query::{
  Name, ProcessUsage, ProcessUsageQuery, ProgramUsage, QueryError, RecordedRange,
  RecordedUsage, UsageOrder, UsageSummary, UsageTime, WorkloadPeriod, WorkloadPeriods,
  WorkloadPeriodsQuery,
};
use hardviz_persistence::{
  process_usage::{self, AppUsage},
  workload_period::{self, MetricSummary, is_generic_runtime},
};

use super::{Archive, unavailable, until_now};

impl Archive {
  /// `query` is valid by itself.
  pub async fn process_usage(
    &self,
    query: &ProcessUsageQuery,
    (start, end): (DateTime<Utc>, DateTime<Utc>),
    now: DateTime<Utc>,
  ) -> Result<ProcessUsage, QueryError> {
    let (start, end) = until_now(start, end, now)?;
    let _turn = self.turn.lock().await;
    let range = self.recorded_range(start, end).await?;
    let apps = process_usage::app_usage(start, end)
      .await
      .map_err(unavailable)?;
    let programs = apps.into_iter().map(program).collect();
    Ok(ranked(query, UsageTime::Recorded(range), programs))
  }

  /// `query` is valid by itself.
  pub async fn workload_periods(
    &self,
    query: &WorkloadPeriodsQuery,
    logical_processors: usize,
    now: DateTime<Utc>,
  ) -> Result<WorkloadPeriods, QueryError> {
    let (start, end) = until_now(query.start.to_utc(), query.end.to_utc(), now)?;
    let _turn = self.turn.lock().await;
    let range = self.recorded_range(start, end).await?;
    let text = |time: DateTime<Utc>| time.to_rfc3339_opts(SecondsFormat::Millis, true);
    let found =
      workload_period::workload_periods(text(start), text(end), logical_processors)
        .await
        .map_err(unavailable)?;
    let wanted = |name: &str| {
      let wanted = query.name.as_ref();
      wanted.is_none_or(|wanted| *wanted == Name::new(name))
    };
    let mut periods = found.periods;
    periods.retain(|period| wanted(&period.process_name));
    let period_count = count(periods.len());
    // Core gives the oldest first.
    let periods = periods.into_iter().rev().take(query.limit() as usize);
    Ok(WorkloadPeriods {
      range,
      periods: periods.map(period).collect(),
      period_count,
    })
  }

  async fn recorded_range(
    &self,
    start: DateTime<Utc>,
    end: DateTime<Utc>,
  ) -> Result<RecordedRange, QueryError> {
    if !self.is_open {
      return Err(QueryError::HistoryUnavailable);
    }
    let oldest_record = process_usage::oldest_record().await.map_err(unavailable)?;
    Ok(RecordedRange {
      start,
      end,
      recording: self.is_recording(),
      oldest_record,
      starts_before_oldest_record: oldest_record.is_some_and(|oldest| start < oldest),
    })
  }
}

fn program(app: AppUsage) -> ProgramUsage {
  let usage = app.usage;
  ProgramUsage {
    name: Name::new(&app.process_name),
    is_shared_name: is_generic_runtime(&app.process_name),
    process_count: None,
    cpu_percent: rounded(usage.avg_cpu_usage),
    gpu_percent: usage.gpu.map(|gpu| rounded(gpu.avg_usage)),
    memory_bytes: (usage.avg_memory_kib * 1024.) as u64,
    recorded: Some(RecordedUsage {
      minutes: usage.recorded_minutes,
      cpu_minutes: rounded(usage.cpu_minutes),
      gpu_minutes: usage.gpu.map(|gpu| rounded(gpu.gpu_minutes)),
      last_seen: usage.last_seen,
    }),
  }
}

fn period(period: workload_period::WorkloadPeriod) -> WorkloadPeriod {
  let overlaps = period.overlapping_process_names.iter();
  WorkloadPeriod {
    name: Name::new(&period.process_name),
    is_shared_name: period.generic_runtime,
    start: period.start,
    end: period.end,
    busy_minutes: period.high_load_minutes,
    cpu_percent: summary(period.process_cpu_usage),
    gpu_percent: summary(period.process_gpu_usage),
    gpu_fully_measured: period.gpu_usage_recorded,
    overlaps_with: overlaps.map(|name| Name::new(name)).collect(),
  }
}

fn summary(summary: MetricSummary) -> Option<UsageSummary> {
  Some(UsageSummary {
    average: rounded(summary.avg?),
    maximum: rounded(summary.max?),
  })
}

pub fn rounded(value: f64) -> f64 {
  (value * 100.).round() / 100.
}

fn count(length: usize) -> u32 {
  u32::try_from(length).unwrap_or(u32::MAX)
}

/// Over a time range, what was used in total decides and not the mean. What is not
/// known comes last.
pub fn ranked(
  query: &ProcessUsageQuery,
  time: UsageTime,
  mut programs: Vec<ProgramUsage>,
) -> ProcessUsage {
  let wanted = query.name.as_ref();
  programs.retain(|program| wanted.is_none_or(|wanted| *wanted == program.name));
  let usage = |program: &ProgramUsage| {
    let recorded = program.recorded.as_ref();
    match query.order_by {
      UsageOrder::Cpu => {
        Some(recorded.map_or(program.cpu_percent, |recorded| recorded.cpu_minutes))
      }
      UsageOrder::Gpu => {
        recorded.map_or(program.gpu_percent, |recorded| recorded.gpu_minutes)
      }
      UsageOrder::Memory => Some(program.memory_bytes as f64),
    }
  };
  programs.sort_by(|a, b| {
    let larger_first = usage(b).partial_cmp(&usage(a)).unwrap_or(Ordering::Equal);
    larger_first.then_with(|| a.name.as_str().cmp(b.name.as_str()))
  });
  let program_count = count(programs.len());
  programs.truncate(query.limit() as usize);
  ProcessUsage {
    time,
    programs,
    program_count,
  }
}

#[cfg(test)]
pub mod tests {
  use chrono::TimeDelta;
  use hardviz_persistence::{
    archive_data::{ProcessGpuStatData, ProcessStatData},
    database::dispatch,
  };

  use super::*;

  fn process(pid: i32, name: &str, cpu_usage: f32, memory: i32) -> ProcessStatData {
    ProcessStatData {
      pid,
      process_name: name.to_owned(),
      cpu_usage,
      memory_usage: memory,
      execution_sec: 90,
    }
  }

  /// Ten busy minutes of a game, which a build overlaps at the end. Needs an open
  /// database.
  pub async fn what_was_recorded_is_answered(archive: &Archive, now: DateTime<Utc>) {
    let minutes_ago = |minutes| now - TimeDelta::minutes(minutes);
    let usage = |order_by, limit| ProcessUsageQuery {
      order_by,
      limit: Some(limit),
      ..Default::default()
    };
    let hour = (minutes_ago(60), now + TimeDelta::hours(1));
    let any = ProcessUsageQuery::default();
    let empty = archive.process_usage(&any, hour, now).await.unwrap();
    assert!(empty.programs.is_empty());
    let UsageTime::Recorded(range) = empty.time else {
      panic!("it is not about now");
    };
    assert_eq!((range.end, range.oldest_record), (now, None));

    for minute in 0..10 {
      let mut processes = vec![
        process(1, "game\n.exe", 30., 2_048),
        process(2, "quiet.exe", 1., 8_192),
      ];
      if minute < 2 {
        processes.push(process(3, "java.exe", 50., 1_024));
        processes.push(process(4, "java.exe", 30., 1_024));
      }
      let at = minutes_ago(minute + 1);
      dispatch::process_stats::insert(processes, at)
        .await
        .unwrap();
      let gpu = ProcessGpuStatData {
        pid: 1,
        process_name: "game\n.exe".to_owned(),
        gpu_usage: 75.,
        covered_seconds: 60.,
      };
      dispatch::process_gpu_stats::insert(vec![gpu], 60., at)
        .await
        .unwrap();
    }

    let names = async |order_by| {
      let answer = archive.process_usage(&usage(order_by, 2), hour, now).await;
      let answer = answer.unwrap();
      assert_eq!(answer.program_count, 3);
      let names = answer
        .programs
        .iter()
        .map(|app| app.name.as_str().to_owned());
      names.collect::<Vec<_>>()
    };
    assert_eq!(names(UsageOrder::Cpu).await, ["game.exe", "java.exe"]);
    assert_eq!(names(UsageOrder::Memory).await, ["quiet.exe", "game.exe"]);
    assert_eq!(names(UsageOrder::Gpu).await, ["game.exe", "java.exe"]);

    let java = ProcessUsageQuery {
      name: Some(Name::new("java.exe")),
      ..Default::default()
    };
    let java = archive.process_usage(&java, hour, now).await.unwrap();
    assert_eq!(java.program_count, 1);
    let java = &java.programs[0];
    assert!(java.is_shared_name);
    assert_eq!((java.cpu_percent, java.gpu_percent), (80., Some(0.)));
    assert_eq!(java.memory_bytes, 2 * 1_024 * 1_024);
    let recorded = java.recorded.as_ref().unwrap();
    assert_eq!((recorded.minutes, recorded.cpu_minutes), (2, 1.6));
    assert_eq!(recorded.last_seen, minutes_ago(1));

    let mut query = WorkloadPeriodsQuery {
      start: minutes_ago(60).into(),
      end: now.into(),
      name: None,
      limit: None,
    };
    let periods = archive.workload_periods(&query, 16, now).await.unwrap();
    assert!(periods.range.starts_before_oldest_record);
    assert_eq!(periods.range.oldest_record, Some(minutes_ago(10)));
    let [build, game] = &periods.periods[..] else {
      panic!("there are two: {periods:?}");
    };
    assert_eq!((game.name.as_str(), game.busy_minutes), ("game.exe", 10));
    assert_eq!((game.start, game.end), (minutes_ago(11), minutes_ago(1)));
    assert_eq!(game.cpu_percent.unwrap().average, 30.);
    assert_eq!(game.gpu_percent.unwrap().maximum, 75.);
    assert_eq!(game.overlaps_with, [Name::new("java.exe")]);
    assert!(game.gpu_fully_measured && build.is_shared_name);
    assert_eq!(build.gpu_percent, None);

    query.limit = Some(1);
    let latest = archive.workload_periods(&query, 16, now).await.unwrap();
    assert_eq!((latest.periods.len(), latest.period_count), (1, 2));
    query.name = Some(Name::new("game.exe"));
    let named = archive.workload_periods(&query, 16, now).await.unwrap();
    assert_eq!((named.periods.len(), named.period_count), (1, 1));
  }

  #[tokio::test]
  async fn without_a_database_it_is_unavailable_and_not_empty() {
    let now = crate::clock::now();
    let archive = Archive::new(false);
    let range = (now - TimeDelta::hours(1), now);
    let query = ProcessUsageQuery::default();
    let usage = archive.process_usage(&query, range, now).await;
    assert_eq!(usage, Err(QueryError::HistoryUnavailable));
  }
}
