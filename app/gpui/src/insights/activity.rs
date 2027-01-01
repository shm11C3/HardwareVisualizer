//! What the periods in which an app kept the CPU or GPU busy say. Core finds the
//! periods; this groups them by day and names what each mainly used.

use std::collections::{BTreeMap, BTreeSet};

use chrono::{DateTime, Duration, Local, NaiveDate, Timelike, Utc};
use hardviz_persistence::workload_period::{
  GpuSummary, MAX_GAP_MINUTES, MIN_HIGH_LOAD_MINUTES,
  PROCESS_GPU_HEAVY_THRESHOLD_PERCENT, PROCESS_GPU_THRESHOLD_PERCENT, WorkloadPeriod,
  process_cpu_heavy_threshold_percent, process_cpu_threshold_percent,
};
use serde::{Deserialize, Serialize};

use crate::insights::history::{Period, Range, Selection};

/// How far back the list goes. Shorter periods would rarely hold an activity,
/// and longer ones take long to read. Saved in minutes, as 1.x does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(into = "i64", try_from = "i64")]
pub struct Reach(Period);

impl Reach {
  pub const ALL: [Self; 4] = [
    Self(Period::Day),
    Self(Period::Week),
    Self(Period::TwoWeeks),
    Self(Period::Month),
  ];

  pub fn length(self) -> Duration {
    self.0.length()
  }
}

impl Default for Reach {
  fn default() -> Self {
    Self(Period::Week)
  }
}

impl From<Reach> for i64 {
  fn from(reach: Reach) -> Self {
    reach.0.into()
  }
}

impl TryFrom<i64> for Reach {
  type Error = String;

  fn try_from(minutes: i64) -> Result<Self, Self::Error> {
    let reach = Self(Period::try_from(minutes)?);
    let is_offered = Self::ALL.contains(&reach);
    is_offered
      .then_some(reach)
      .ok_or_else(|| format!("activity cannot go back {minutes} minutes"))
  }
}

/// The rule Core used, to tell the user why an app is in the list.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rule {
  pub threads: usize,
  /// All in percent.
  pub cpu: f64,
  pub gpu: f64,
  pub heavy_cpu: f64,
  pub heavy_gpu: f64,
  pub minutes: u32,
  pub gap: i64,
}

impl Rule {
  pub fn new(threads: usize) -> Self {
    Self {
      threads,
      cpu: process_cpu_threshold_percent(threads),
      gpu: PROCESS_GPU_THRESHOLD_PERCENT,
      heavy_cpu: process_cpu_heavy_threshold_percent(threads),
      heavy_gpu: PROCESS_GPU_HEAVY_THRESHOLD_PERCENT,
      minutes: MIN_HIGH_LOAD_MINUTES,
      gap: MAX_GAP_MINUTES,
    }
  }
}

/// What an activity mainly used, which is why it is in the list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Driver {
  Cpu,
  Gpu,
}

impl Driver {
  pub fn of(period: &WorkloadPeriod, rule: Rule) -> Self {
    let cpu = period.process_cpu_usage;
    if cpu.max.unwrap_or(0.) < rule.cpu {
      return Self::Gpu;
    }
    // The average leaves out the minutes without a reading. Over the whole
    // period, one busy GPU minute does not outweigh an hour of CPU work.
    let gpu = period.process_gpu_usage;
    let gpu = gpu.avg.unwrap_or(0.) * f64::from(gpu.recorded_minutes)
      / f64::from(period.high_load_minutes.max(1));
    let cpu = cpu.avg.unwrap_or(0.);
    // One busy thread is a few percent of a CPU with many, so a light GPU load
    // must not hide that the CPU is the reason.
    let is_only_cpu = cpu >= rule.cpu && gpu < rule.gpu;
    if is_only_cpu || gpu <= cpu {
      Self::Cpu
    } else {
      Self::Gpu
    }
  }
}

/// The CPU use as a number of fully used threads. It is an amount of time: how
/// many threads shared it is not recorded.
pub fn average_threads(period: &WorkloadPeriod, rule: Rule) -> Option<f64> {
  Some(period.process_cpu_usage.avg? / 100. * rule.threads as f64)
}

/// The time the graphs of an activity cover: the activity, or a little around a
/// short one. One reading a minute draws no curve of a minute.
pub fn graph_range(period: &WorkloadPeriod, now: DateTime<Utc>) -> Range {
  let short = Duration::minutes(5);
  let (mut start, mut end) = (period.start, period.end);
  if end - start < short {
    start -= short;
    // The time after now would count as not recorded.
    end = (end + short).min(now);
  }
  Selection::Fixed { start, end }.resolve(end)
}

/// Tells one activity from the others: an app has one at a time.
pub type Key = (String, DateTime<Utc>);

pub fn key(period: &WorkloadPeriod) -> Key {
  (period.process_name.clone(), period.start)
}

/// The activities that started on one local day, the latest first.
#[derive(Debug, Clone)]
pub struct Day {
  pub date: NaiveDate,
  pub periods: Vec<WorkloadPeriod>,
}

impl Day {
  /// Each app once, the latest first.
  pub fn names(&self) -> Vec<&str> {
    let mut seen = BTreeSet::new();
    let names = self.periods.iter().map(|p| p.process_name.as_str());
    names.filter(|name| seen.insert(*name)).collect()
  }
}

/// The whole local hours that hold every activity of a day, so that short ones
/// are wide enough to see. They reach past midnight when an activity does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hours {
  start: DateTime<Utc>,
  count: i64,
}

impl Hours {
  pub fn around(periods: &[WorkloadPeriod]) -> Self {
    let start = periods.iter().map(|period| period.start).min();
    let start = start.unwrap_or_default();
    let local = start.with_timezone(&Local);
    let into_hour = Duration::seconds((local.minute() * 60 + local.second()).into());
    let start = start - into_hour;
    let end = periods.iter().map(|period| period.end).max();
    let seconds = (end.unwrap_or(start) - start).num_seconds().max(1) as u64;
    Self {
      start,
      count: seconds.div_ceil(3_600) as i64,
    }
  }

  /// In buckets that are narrow enough for a small chart.
  pub fn range(self) -> Range {
    let (start, end) = (self.start, self.start + Duration::hours(self.count));
    Selection::Fixed { start, end }.resolve(end)
  }

  /// Where `time` is, from 0 at the start to 1 at the end.
  pub fn share(self, time: DateTime<Utc>) -> f32 {
    let seconds = (time - self.start).num_seconds() as f32;
    (seconds / (self.count * 3_600) as f32).clamp(0., 1.)
  }

  /// The hours to label, few enough to stay readable.
  pub fn ticks(self) -> Vec<DateTime<Utc>> {
    let steps = [1, 2, 3, 6, 12, 24];
    let fits = |step: &i64| self.count / step < 8;
    let step = steps.into_iter().find(fits).unwrap_or(self.count);
    (0..=self.count / step)
      .map(|index| self.start + Duration::hours(index * step))
      .collect()
  }
}

/// The latest day first.
pub fn by_day(periods: Vec<WorkloadPeriod>) -> Vec<Day> {
  let mut days = BTreeMap::<NaiveDate, Vec<WorkloadPeriod>>::new();
  for period in periods {
    let date = period.start.with_timezone(&Local).date_naive();
    days.entry(date).or_default().push(period);
  }
  days
    .into_iter()
    .rev()
    .map(|(date, mut periods)| {
      periods.sort_by_key(|period| std::cmp::Reverse(period.start));
      Day { date, periods }
    })
    .collect()
}

/// The readings of one GPU during an activity.
pub fn gpu<'a>(period: &'a WorkloadPeriod, name: Option<&str>) -> Option<&'a GpuSummary> {
  let mut gpus = period.gpus.iter();
  gpus.find(|gpu| Some(gpu.gpu_name.as_str()) == name)
}

/// Every GPU recorded during the activities, by name.
pub fn gpu_names(periods: &[WorkloadPeriod]) -> Vec<String> {
  let gpus = periods.iter().flat_map(|period| &period.gpus);
  let names: BTreeSet<_> = gpus.map(|gpu| gpu.gpu_name.clone()).collect();
  names.into_iter().collect()
}

/// The GPU that did most of the work during the activities.
pub fn busiest_gpu(periods: &[WorkloadPeriod]) -> Option<String> {
  let work = |name: &str| -> f64 {
    let work = periods.iter().map(|period| {
      let usage = gpu(period, Some(name)).map(|gpu| &gpu.usage);
      usage.map_or(0., |usage| {
        usage.avg.unwrap_or(0.) * f64::from(usage.recorded_minutes)
      })
    });
    work.sum()
  };
  let mut busiest: Option<(String, f64)> = None;
  for name in gpu_names(periods) {
    let work = work(&name);
    if busiest.as_ref().is_none_or(|(_, most)| work > *most) {
      busiest = Some((name, work));
    }
  }
  busiest.map(|(name, _)| name)
}

#[cfg(test)]
mod tests {
  use chrono::{DateTime, TimeZone, Utc};
  use hardviz_persistence::workload_period::{MetricSummary, SystemSummary};

  use super::*;

  const RULE: fn() -> Rule = || Rule::new(16);

  fn summary(avg: f64, max: f64, recorded_minutes: u32) -> MetricSummary {
    MetricSummary {
      avg: Some(avg),
      max: Some(max),
      recorded_minutes,
    }
  }

  fn period(name: &str, start: DateTime<Utc>) -> WorkloadPeriod {
    WorkloadPeriod {
      process_name: name.into(),
      generic_runtime: false,
      start,
      end: start + Duration::minutes(60),
      high_load_minutes: 60,
      process_cpu_usage: summary(20., 40., 60),
      process_gpu_usage: MetricSummary::default(),
      gpu_usage_recorded: true,
      overlapping_process_names: Vec::new(),
      system: SystemSummary::default(),
      gpus: Vec::new(),
    }
  }

  fn with_usage(cpu: MetricSummary, gpu: MetricSummary) -> WorkloadPeriod {
    WorkloadPeriod {
      process_cpu_usage: cpu,
      process_gpu_usage: gpu,
      ..period("app", crate::clock::now())
    }
  }

  #[test]
  fn an_activity_is_named_after_what_put_it_in_the_list() {
    let driver = |cpu, gpu| Driver::of(&with_usage(cpu, gpu), RULE());
    let none = MetricSummary::default();
    assert_eq!(driver(summary(20., 40., 60), none), Driver::Cpu);
    // The CPU never reached the rule, however low the GPU average is.
    assert_eq!(
      driver(summary(2., 4., 60), summary(1., 90., 60)),
      Driver::Gpu
    );
    assert_eq!(
      driver(summary(8., 12., 60), summary(70., 90., 60)),
      Driver::Gpu
    );
    // One thread of sixteen, next to a GPU load too light for the rule.
    assert_eq!(
      driver(summary(6., 7., 60), summary(15., 18., 60)),
      Driver::Cpu
    );
    // One busy GPU minute in an hour of CPU work.
    assert_eq!(
      driver(summary(5., 40., 60), summary(100., 100., 1)),
      Driver::Cpu
    );
  }

  #[test]
  fn days_and_their_activities_start_with_the_latest() {
    let at = |day, hour| {
      let time = Local.with_ymd_and_hms(2026, 6, day, hour, 30, 0);
      time.unwrap().with_timezone(&Utc)
    };
    let days = by_day(vec![
      period("a", at(1, 9)),
      period("b", at(2, 0)),
      period("a", at(2, 23)),
      period("a", at(2, 12)),
    ]);
    let dates: Vec<_> = days.iter().map(|day| day.date.to_string()).collect();
    assert_eq!(dates, ["2026-06-02", "2026-06-01"]);
    // It belongs to the day it started on, also when it ends on the next.
    assert_eq!(days[0].periods[0].start, at(2, 23));
    assert_eq!(days[0].names(), ["a", "b"]);
  }

  #[test]
  fn a_timeline_covers_whole_hours() {
    let at = |day, hour, minute| {
      let time = Local.with_ymd_and_hms(2026, 6, day, hour, minute, 0);
      time.unwrap().with_timezone(&Utc)
    };
    let lasting = |start, end| WorkloadPeriod {
      end,
      ..period("app", start)
    };
    let short = Hours::around(&[lasting(at(1, 9, 40), at(1, 10, 0))]);
    assert_eq!(short.ticks(), [at(1, 9, 0), at(1, 10, 0)]);
    assert_eq!(short.share(at(1, 9, 30)), 0.5);

    let late = lasting(at(1, 22, 5), at(2, 1, 20));
    let long = Hours::around(&[late, lasting(at(1, 9, 40), at(1, 10, 0))]);
    let range = long.range();
    assert_eq!((range.start, range.end), (at(1, 9, 0), at(2, 2, 0)));
    let hours = long.ticks().len();
    assert_eq!((long.ticks()[1], hours), (at(1, 12, 0), 6));
  }

  #[test]
  fn the_gpu_with_the_most_work_is_shown_first() {
    let with = |minutes, gpus: &[(&str, f64)]| WorkloadPeriod {
      high_load_minutes: minutes,
      gpus: gpus
        .iter()
        .map(|(name, usage)| GpuSummary {
          gpu_name: (*name).into(),
          usage: summary(*usage, *usage, minutes),
          temperature: MetricSummary::default(),
          dedicated_memory: MetricSummary::default(),
        })
        .collect(),
      ..period("app", crate::clock::now())
    };
    let mut periods = [
      with(100, &[("integrated", 5.), ("card", 60.)]),
      with(10, &[("integrated", 90.)]),
    ];
    assert_eq!(gpu_names(&periods), ["card", "integrated"]);
    assert_eq!(busiest_gpu(&periods).as_deref(), Some("card"));
    // One recorded minute is one minute of work, however long the activity is.
    periods[0].gpus[0].usage = summary(100., 100., 1);
    periods[1].gpus.clear();
    assert_eq!(busiest_gpu(&periods).as_deref(), Some("card"));
    assert_eq!(busiest_gpu(&[]), None);
  }

  #[test]
  fn only_the_offered_reaches_are_read() {
    let read = |minutes: i64| serde_json::from_value::<Reach>(minutes.into());
    assert_eq!(read(43_200).unwrap(), Reach::ALL[3]);
    assert!(read(60).is_err());
    assert_eq!(serde_json::to_value(Reach::default()).unwrap(), 10_080);
  }

  #[test]
  fn the_graphs_of_a_short_activity_start_before_it() {
    let lasting = |minutes, since| {
      let start = Utc.with_ymd_and_hms(2026, 6, 1, 12, 0, 0).unwrap();
      let end = start + Duration::minutes(minutes);
      let period = WorkloadPeriod {
        end,
        ..period("app", start)
      };
      let range = graph_range(&period, end + Duration::minutes(since));
      (
        (start - range.start).num_minutes(),
        (range.end - end).num_minutes(),
      )
    };
    assert_eq!(lasting(1, 60), (5, 5));
    assert_eq!(lasting(1, 2), (5, 2));
    assert_eq!(lasting(5, 60), (0, 0));
  }

  #[test]
  fn cpu_use_is_also_told_in_threads() {
    let period = with_usage(summary(12.5, 20., 60), MetricSummary::default());
    assert_eq!(average_threads(&period, RULE()), Some(2.));
  }
}
