//! Workload Periods (#3162): stretches of time in which one piece of
//! software kept this machine busy, derived from the Process Insight archive.
//!
//! Nothing new is collected or stored. A period is read out of the archived
//! `PROCESS_STATS` and `PROCESS_GPU_STATS` minutes each time it is asked for:
//!
//! - **A high-load minute** is an archive minute in which the processes of one
//!   name, summed, used about one logical processor's worth of CPU time
//!   ([`process_cpu_threshold_percent`]) or [`PROCESS_GPU_THRESHOLD_PERCENT`]
//!   GPU. The CPU part follows the processor count because a fixed share of
//!   the whole CPU hides a program bound to one thread: 25 % is one thread of
//!   four but four of sixteen. Summing by name is
//!   what lets a parallel compile (many `rustc` or `cl` processes) or a
//!   multi-process application count. Only the CPU can make a minute count
//!   when the minute's GPU use is unknown: before per-process GPU usage was
//!   first recorded, or, once the archive records collection coverage
//!   (`PROCESS_GPU_COVERAGE`, #3169), in a minute collection did not cover.
//! - **A period** joins one name's high-load minutes while each gap between
//!   them is at most [`MAX_GAP_MINUTES`], across process restarts, and keeps
//!   the run once it holds [`MIN_HIGH_LOAD_MINUTES`], or a single heavy minute:
//!   one at [`process_cpu_heavy_threshold_percent`] or
//!   [`PROCESS_GPU_HEAVY_THRESHOLD_PERCENT`]. A fast machine finishes a
//!   benchmark or a build in less than the minimum, however hard it works.
//!
//! A period is an observation of the archive, not a record of when a program
//! ran: ADR 0019 keeps process records as `(pid, process_name)` observations
//! and infers no process lifetime. The archive also keeps only the largest
//! processes of each minute's top names, so a summed usage can be lower than
//! what the machine really used. Both limits are the caller's to show.
//!
//! The Workload help in `hardviz/frontend/src/lang/` states the thresholds,
//! the gap and the minimum below as numbers: change them together.
//!
//! The family is native-only (ADR 0030): it reads `PROCESS_GPU_STATS`, which
//! has no SQLite counterpart, so while SQLite is authoritative the answer is
//! [`NativeOnly::NeedsNativeDatabase`].

use chrono::{DateTime, Utc};

use crate::database::dispatch::{self, DispatchError, NativeOnly};

/// The share of one logical processor's time, summed over every archived
/// process of one name, that makes a minute count. Just under a whole one,
/// because a program bound to one thread still waits now and then and would
/// miss an exact 100 % in some of its minutes.
const PROCESS_CPU_THRESHOLD_OF_ONE_PROCESSOR: f64 = 0.9;

/// The CPU threshold as a percentage of the whole CPU, the unit the archive
/// stores. It says how much CPU time a name used, not that it ran on a single
/// thread: the archive keeps no per-thread usage.
///
/// `logical_processors` is this machine's count now. The archive does not
/// record the count, so minutes archived before a CPU change are read with the
/// new one.
pub fn process_cpu_threshold_percent(logical_processors: usize) -> f64 {
  PROCESS_CPU_THRESHOLD_OF_ONE_PROCESSOR * 100.0 / logical_processors.max(1) as f64
}

/// The share of the whole CPU that makes a minute heavy on a CPU with many
/// logical processors.
const PROCESS_CPU_HEAVY_SHARE_PERCENT: f64 = 25.0;

/// How many logical processors a heavy minute keeps busy at least, each counted
/// at [`PROCESS_CPU_THRESHOLD_OF_ONE_PROCESSOR`]. On a CPU with few of them
/// 25 % is one or two, which an updater or a virus scan also uses for a minute
/// at a time.
const PROCESS_CPU_HEAVY_MIN_PROCESSORS: usize = 4;

/// The summed CPU usage, as a percentage of the whole CPU, that makes one
/// minute enough to keep a period: [`process_cpu_threshold_percent`] times the
/// processor count clamped to 1-4, and never less than 25 %. That is 90 % with
/// up to four logical processors, 45 % with eight and 25 % from fifteen.
///
/// Replayed on 70 days of a 16-thread machine's archive, this kept 18 more
/// periods, nearly all of them builds and test runs. Two processors' worth
/// kept about 200, mostly background downloads and scans.
pub fn process_cpu_heavy_threshold_percent(logical_processors: usize) -> f64 {
  let processors = logical_processors.clamp(1, PROCESS_CPU_HEAVY_MIN_PROCESSORS);
  PROCESS_CPU_HEAVY_SHARE_PERCENT
    .max(process_cpu_threshold_percent(logical_processors) * processors as f64)
}

/// The GPU usage, summed over every archived process of one name and every
/// GPU and engine, that makes a minute count. Provisional until real
/// recordings confirm it (#3162); video decode counts toward it.
pub const PROCESS_GPU_THRESHOLD_PERCENT: f64 = 20.0;

/// The GPU usage, summed the same way, that makes one minute enough to keep a
/// period. Provisional: no recording of short GPU loads was available to check
/// it against.
pub const PROCESS_GPU_HEAVY_THRESHOLD_PERCENT: f64 = 50.0;

/// The longest run of quiet minutes (a loading screen, a menu) that still
/// joins two stretches of high load into one period.
pub const MAX_GAP_MINUTES: i64 = 5;

/// The fewest high-load minutes a period without a heavy minute holds.
pub const MIN_HIGH_LOAD_MINUTES: u32 = 5;

/// Process names that host many unrelated programs, so the name alone cannot
/// say which program used the machine. Other tools that identify software by
/// its executable name keep this kind of list too, and none of them tells
/// these hosts apart without the command line or image path, which the
/// archive does not keep (#3162).
const GENERIC_RUNTIMES: [&str; 9] = [
  "java", "javaw", "python", "pythonw", "node", "dotnet", "svchost", "rundll32",
  "dllhost",
];

/// Whether `process_name` is a host such as `javaw.exe` or `python3.12` whose
/// name does not identify the program it ran. A trailing `.exe` and a version
/// suffix are ignored.
pub fn is_generic_runtime(process_name: &str) -> bool {
  let lowered = process_name.to_ascii_lowercase();
  let stem = lowered.strip_suffix(".exe").unwrap_or(&lowered);
  let unversioned = stem.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.');
  GENERIC_RUNTIMES
    .iter()
    .any(|runtime| *runtime == stem || *runtime == unversioned)
}

/// An average and a peak over a period's archive minutes. Either is `None`
/// when no minute of the period recorded the reading, which is "not
/// recorded", never zero.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct MetricSummary {
  pub avg: Option<f64>,
  pub max: Option<f64>,
  /// How many archive minutes recorded the reading `avg` averages. A caller
  /// combining several periods' averages weights each by this, not by the
  /// period's length: a reading can be missing from some of its minutes.
  pub recorded_minutes: u32,
}

/// The machine-wide `DATA_ARCHIVE` readings over a period: each minute's
/// average feeds `avg` and each minute's maximum feeds `max`.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct SystemSummary {
  pub cpu_usage: MetricSummary,
  pub memory_usage: MetricSummary,
  pub cpu_temperature: MetricSummary,
  pub cpu_power: MetricSummary,
  pub gpu_power: MetricSummary,
  pub ane_power: MetricSummary,
  pub package_power: MetricSummary,
}

/// One archived GPU subject's readings over a period. GPUs stay name-based,
/// the subject key `GPU_DATA_ARCHIVE` keeps (ADR 0019).
#[derive(Debug, Clone, PartialEq)]
pub struct GpuSummary {
  pub gpu_name: String,
  pub usage: MetricSummary,
  pub temperature: MetricSummary,
  pub dedicated_memory: MetricSummary,
}

/// One Workload Period.
#[derive(Debug, Clone, PartialEq)]
pub struct WorkloadPeriod {
  pub process_name: String,
  /// The name hosts unrelated programs ([`is_generic_runtime`]).
  pub generic_runtime: bool,
  /// When the first high-load minute began: its archive stamp less one
  /// archive interval.
  pub start: DateTime<Utc>,
  /// The archive stamp of the last high-load minute.
  pub end: DateTime<Utc>,
  pub high_load_minutes: u32,
  /// The name's own summed CPU usage over its high-load minutes, in percent
  /// of the whole CPU.
  pub process_cpu_usage: MetricSummary,
  /// The name's own summed GPU usage while GPU readings covered its
  /// high-load minutes, averaged over the covered seconds the way Process
  /// Insight averages a process's GPU usage. A minute without a GPU reading is
  /// left out, not counted as zero, and `recorded_minutes` counts the minutes
  /// that had one.
  pub process_gpu_usage: MetricSummary,
  /// The GPU use of every high-load minute in the period is known: GPU usage
  /// was being recorded, and per-process collection covered the minute
  /// (#3169). When it was not, CPU alone could make a minute count, and a
  /// minute without a GPU row may have used the GPU unseen.
  pub gpu_usage_recorded: bool,
  /// Names of other periods that overlap this one in time. Machine-wide
  /// readings in an overlap belong to no single name.
  pub overlapping_process_names: Vec<String>,
  pub system: SystemSummary,
  pub gpus: Vec<GpuSummary>,
}

/// The Workload Periods of a range, oldest first. Whether GPU usage was
/// recorded is carried per period (`gpu_usage_recorded`), as an instant
/// comparison Core makes, so no stored stamp text reaches a caller.
#[derive(Debug, Clone, PartialEq)]
pub struct WorkloadPeriods {
  /// The processor count the CPU thresholds were applied with
  /// ([`process_cpu_threshold_percent`],
  /// [`process_cpu_heavy_threshold_percent`]).
  pub logical_processors: usize,
  pub periods: Vec<WorkloadPeriod>,
}

/// The Workload Periods whose high-load minutes lie between `start` and
/// `end`. A period running across a bound is cut at it. `logical_processors`
/// is the count the collector normalizes process CPU usage with.
pub async fn workload_periods(
  start: String,
  end: String,
  logical_processors: usize,
) -> Result<NativeOnly<WorkloadPeriods>, DispatchError> {
  dispatch::workload_period::select_workload_periods(start, end, logical_processors).await
}

#[cfg(feature = "duckdb-archive")]
pub(crate) use detection::{
  DetectedPeriod, GpuMinute, GpuRecording, NameMinute, detect_periods,
};

/// Detection runs only where a native database can be read.
#[cfg(feature = "duckdb-archive")]
mod detection {
  use std::collections::BTreeMap;

  use chrono::{DateTime, Duration, Utc};

  use super::*;
  use crate::HARDWARE_ARCHIVE_INTERVAL_SECONDS;

  /// The archive writes one minute per interval, but a tick can land a little
  /// late. Half an interval of slack keeps a late tick from splitting a period
  /// without letting a whole extra quiet minute in.
  fn join_spacing() -> Duration {
    let interval = HARDWARE_ARCHIVE_INTERVAL_SECONDS as i64;
    Duration::seconds(interval * (MAX_GAP_MINUTES + 1) + interval / 2)
  }

  /// One name's archived usage in one archive minute, summed over every
  /// recorded process of that name.
  #[derive(Debug, Clone, PartialEq)]
  pub(crate) struct NameMinute {
    pub(crate) process_name: String,
    /// The stored archive stamp, kept as text so the machine-wide readings can
    /// be selected by the bytes the archive compares.
    pub(crate) stamp: String,
    pub(crate) at: DateTime<Utc>,
    /// Percent of the whole CPU.
    pub(crate) cpu_usage: f64,
    /// The name's GPU readings in the minute, `None` when it has no GPU row.
    pub(crate) gpu: Option<GpuMinute>,
    /// The minute has a `PROCESS_GPU_COVERAGE` row: per-process GPU collection
    /// read at least one process in it (#3169).
    pub(crate) gpu_collected: bool,
  }

  /// One name's GPU readings in one archive minute.
  #[derive(Debug, Clone, Copy, PartialEq)]
  pub(crate) struct GpuMinute {
    /// `SUM(gpu_usage * covered_seconds)` over the name's processes.
    pub(crate) weighted: f64,
    /// The longest coverage among them: the seconds the name had a reading,
    /// taking its processes as running side by side.
    pub(crate) covered_seconds: f64,
  }

  impl GpuMinute {
    /// Usage averaged over the whole archive minute, which is what makes a
    /// minute count: a few seconds of heavy use are not a busy minute.
    fn minute_usage(self) -> f64 {
      self.weighted / HARDWARE_ARCHIVE_INTERVAL_SECONDS as f64
    }

    /// Usage while the readings covered the minute, the figure Process Insight
    /// shows.
    fn covered_usage(self) -> f64 {
      self.weighted / self.covered_seconds
    }
  }

  /// A detected period before the machine-wide readings are added.
  #[derive(Debug, Clone, PartialEq)]
  pub(crate) struct DetectedPeriod {
    pub(crate) process_name: String,
    pub(crate) first_stamp: String,
    pub(crate) last_stamp: String,
    pub(crate) start: DateTime<Utc>,
    pub(crate) end: DateTime<Utc>,
    pub(crate) high_load_minutes: u32,
    pub(crate) process_cpu_usage: MetricSummary,
    pub(crate) process_gpu_usage: MetricSummary,
    pub(crate) gpu_usage_recorded: bool,
    pub(crate) overlapping_process_names: Vec<String>,
  }

  impl DetectedPeriod {
    pub(crate) fn into_period(
      self,
      system: SystemSummary,
      gpus: Vec<GpuSummary>,
    ) -> WorkloadPeriod {
      WorkloadPeriod {
        generic_runtime: is_generic_runtime(&self.process_name),
        process_name: self.process_name,
        start: self.start,
        end: self.end,
        high_load_minutes: self.high_load_minutes,
        process_cpu_usage: self.process_cpu_usage,
        process_gpu_usage: self.process_gpu_usage,
        gpu_usage_recorded: self.gpu_usage_recorded,
        overlapping_process_names: self.overlapping_process_names,
        system,
        gpus,
      }
    }
  }

  /// When per-process GPU usage was recorded, as the archive shows it.
  #[derive(Debug, Clone, Copy, Default, PartialEq)]
  pub(crate) struct GpuRecording {
    /// The earliest `PROCESS_GPU_STATS` row.
    pub(crate) rows_since: Option<DateTime<Utc>>,
    /// The earliest `PROCESS_GPU_COVERAGE` row (#3169).
    pub(crate) coverage_since: Option<DateTime<Utc>>,
  }

  impl GpuRecording {
    /// Whether the name's GPU use in the minute is known, so that a minute
    /// without a GPU row means it used none.
    ///
    /// From the first coverage row on, a minute is known only when collection
    /// covered it, so a collection outage stays unknown instead of reading as
    /// zero. Before it, the archive recorded no coverage, and every minute from
    /// the first GPU row on counts as known, the rule those minutes were
    /// always read by. A minute with a GPU row is known either way.
    pub(crate) fn known(&self, minute: &NameMinute) -> bool {
      if minute.gpu.is_some() {
        return true;
      }
      match self.coverage_since {
        Some(since) if minute.at >= since => minute.gpu_collected,
        _ => self.rows_since.is_some_and(|since| minute.at >= since),
      }
    }
  }

  /// Whether a name's summed usage makes its minute count.
  pub(crate) fn is_high_load(
    cpu_usage: f64,
    gpu_usage: Option<f64>,
    cpu_threshold: f64,
  ) -> bool {
    cpu_usage >= cpu_threshold
      || gpu_usage.is_some_and(|gpu| gpu >= PROCESS_GPU_THRESHOLD_PERCENT)
  }

  /// Whether a minute is enough to keep a period by itself. A minute whose GPU
  /// use is unknown has no GPU row, so only its CPU can make it heavy.
  fn is_heavy(minute: &NameMinute, logical_processors: usize) -> bool {
    minute.cpu_usage >= process_cpu_heavy_threshold_percent(logical_processors)
      || minute
        .gpu
        .is_some_and(|gpu| gpu.minute_usage() >= PROCESS_GPU_HEAVY_THRESHOLD_PERCENT)
  }

  /// Turn name-minutes into Workload Periods, oldest first, each carrying the
  /// names of the periods it overlaps. `logical_processors` sets the
  /// CPU thresholds.
  ///
  /// For the high-load test only, a minute whose GPU use is known
  /// ([`GpuRecording::known`]) and that has no GPU row for the name counts as
  /// zero GPU; in any other minute only the CPU counts. The GPU summary itself
  /// leaves minutes without a row out.
  pub(crate) fn detect_periods(
    minutes: Vec<NameMinute>,
    recording: GpuRecording,
    logical_processors: usize,
  ) -> Vec<DetectedPeriod> {
    let cpu_threshold = process_cpu_threshold_percent(logical_processors);
    let mut by_name: BTreeMap<String, Vec<NameMinute>> = BTreeMap::new();
    for minute in minutes {
      let gpu_usage = recording
        .known(&minute)
        .then(|| minute.gpu.map_or(0.0, GpuMinute::minute_usage));
      if is_high_load(minute.cpu_usage, gpu_usage, cpu_threshold) {
        by_name
          .entry(minute.process_name.clone())
          .or_default()
          .push(minute);
      }
    }

    let mut periods = Vec::new();
    for (process_name, mut minutes) in by_name {
      minutes.sort_by_key(|minute| minute.at);
      let mut run: Vec<NameMinute> = Vec::new();
      for minute in minutes {
        if run
          .last()
          .is_some_and(|last| minute.at - last.at > join_spacing())
        {
          periods.extend(close_run(
            &process_name,
            std::mem::take(&mut run),
            recording,
            logical_processors,
          ));
        }
        run.push(minute);
      }
      periods.extend(close_run(&process_name, run, recording, logical_processors));
    }

    periods.sort_by(|a, b| (a.start, &a.process_name).cmp(&(b.start, &b.process_name)));
    let overlaps: Vec<Vec<String>> = periods
      .iter()
      .map(|period| overlapping_names(period, &periods))
      .collect();
    for (period, names) in periods.iter_mut().zip(overlaps) {
      period.overlapping_process_names = names;
    }
    periods
  }

  fn close_run(
    process_name: &str,
    run: Vec<NameMinute>,
    recording: GpuRecording,
    logical_processors: usize,
  ) -> Option<DetectedPeriod> {
    let count = u32::try_from(run.len()).unwrap_or(u32::MAX);
    if count < MIN_HIGH_LOAD_MINUTES
      && !run
        .iter()
        .any(|minute| is_heavy(minute, logical_processors))
    {
      return None;
    }
    let first = run.first()?;
    let last = run.last()?;
    Some(DetectedPeriod {
      process_name: process_name.to_owned(),
      first_stamp: first.stamp.clone(),
      last_stamp: last.stamp.clone(),
      start: first.at - Duration::seconds(HARDWARE_ARCHIVE_INTERVAL_SECONDS as i64),
      end: last.at,
      high_load_minutes: count,
      process_cpu_usage: summarize(run.iter().map(|minute| Some(minute.cpu_usage))),
      process_gpu_usage: summarize_gpu(run.iter().filter_map(|minute| minute.gpu)),
      gpu_usage_recorded: run.iter().all(|minute| recording.known(minute)),
      overlapping_process_names: Vec::new(),
    })
  }

  fn summarize(values: impl Iterator<Item = Option<f64>>) -> MetricSummary {
    let (sum, count, max) =
      values
        .flatten()
        .fold((0.0, 0_u32, None::<f64>), |(sum, count, max), value| {
          (
            sum + value,
            count + 1,
            Some(max.map_or(value, |max| max.max(value))),
          )
        });
    MetricSummary {
      avg: (count > 0).then(|| sum / f64::from(count)),
      max,
      recorded_minutes: count,
    }
  }

  /// Process Insight's average: weighted usage over covered seconds, with only
  /// the minutes that had a reading counted.
  fn summarize_gpu(minutes: impl Iterator<Item = GpuMinute>) -> MetricSummary {
    let (weighted, covered, count, max) = minutes.fold(
      (0.0, 0.0, 0_u32, None::<f64>),
      |(weighted, covered, count, max), minute| {
        let usage = minute.covered_usage();
        (
          weighted + minute.weighted,
          covered + minute.covered_seconds,
          count + 1,
          Some(max.map_or(usage, |max: f64| max.max(usage))),
        )
      },
    );
    MetricSummary {
      avg: (covered > 0.0).then_some(weighted / covered),
      max,
      recorded_minutes: count,
    }
  }

  fn overlapping_names(
    period: &DetectedPeriod,
    periods: &[DetectedPeriod],
  ) -> Vec<String> {
    let mut names: Vec<String> = periods
      .iter()
      .filter(|other| {
        other.process_name != period.process_name
          && other.start < period.end
          && period.start < other.end
      })
      .map(|other| other.process_name.clone())
      .collect();
    names.sort();
    names.dedup();
    names
  }
}

#[cfg(all(test, feature = "duckdb-archive"))]
mod tests {
  use chrono::Duration;

  use super::detection::is_high_load;
  use super::*;

  /// A 16-thread CPU: a high-load minute is 5.625 % of the whole, a heavy one
  /// 25 %.
  const LOGICAL_PROCESSORS: usize = 16;

  /// [`super::detect_periods`] on a 16-thread CPU.
  fn detect_periods(
    minutes: Vec<NameMinute>,
    recording: GpuRecording,
  ) -> Vec<DetectedPeriod> {
    super::detect_periods(minutes, recording, LOGICAL_PROCESSORS)
  }

  const BASE: &str = "2026-12-01T20:00:00Z";

  fn at_minute(offset: i64) -> DateTime<Utc> {
    BASE.parse::<DateTime<Utc>>().unwrap() + Duration::minutes(offset)
  }

  /// A name-minute, `gpu` being `(usage while covered, covered seconds)`.
  fn minute(
    name: &str,
    offset: i64,
    cpu_usage: f64,
    gpu: Option<(f64, f64)>,
  ) -> NameMinute {
    let at = at_minute(offset);
    NameMinute {
      process_name: name.to_owned(),
      stamp: at.to_rfc3339(),
      at,
      cpu_usage,
      gpu: gpu.map(|(usage, covered_seconds)| GpuMinute {
        weighted: usage * covered_seconds,
        covered_seconds,
      }),
      gpu_collected: false,
    }
  }

  /// An archive written before GPU coverage was recorded, whose first GPU row
  /// is at `since`.
  fn rows_since(since: DateTime<Utc>) -> GpuRecording {
    GpuRecording {
      rows_since: Some(since),
      coverage_since: None,
    }
  }

  /// `count` consecutive minutes from `first`, each above the CPU threshold and
  /// under the heavy one.
  fn busy(name: &str, first: i64, count: i64) -> Vec<NameMinute> {
    (first..first + count)
      .map(|offset| minute(name, offset, 15.0, None))
      .collect()
  }

  #[test]
  fn either_threshold_makes_a_minute_count() {
    let cpu = process_cpu_threshold_percent(LOGICAL_PROCESSORS);
    assert!(is_high_load(cpu, None, cpu));
    assert!(is_high_load(0.0, Some(PROCESS_GPU_THRESHOLD_PERCENT), cpu));
    assert!(!is_high_load(cpu - 0.1, Some(19.9), cpu));
    assert!(!is_high_load(cpu - 0.1, None, cpu));
  }

  #[test]
  fn one_busy_thread_counts_whatever_the_processor_count() {
    for logical_processors in [1, 4, 16, 32, 128] {
      let threshold = process_cpu_threshold_percent(logical_processors);
      let one_thread = 100.0 / logical_processors as f64;
      assert!(
        is_high_load(one_thread, None, threshold),
        "{logical_processors} processors"
      );
      assert!(
        !is_high_load(one_thread * 0.8, None, threshold),
        "{logical_processors} processors"
      );
    }
    // An unknown count is read as one, as the collector's normalization does.
    assert_eq!(
      process_cpu_threshold_percent(0),
      process_cpu_threshold_percent(1)
    );
  }

  #[test]
  fn five_high_load_minutes_make_a_period_and_four_do_not() {
    let periods = detect_periods(busy("game.exe", 0, 5), GpuRecording::default());
    assert_eq!(periods.len(), 1);
    assert_eq!(periods[0].high_load_minutes, 5);
    assert_eq!(periods[0].start, at_minute(-1));
    assert_eq!(periods[0].end, at_minute(4));

    assert!(detect_periods(busy("game.exe", 0, 4), GpuRecording::default()).is_empty());
  }

  #[test]
  fn one_heavy_minute_makes_a_period() {
    let cpu = vec![minute("benchmark.exe", 0, 25.0, None)];
    let periods = detect_periods(cpu, GpuRecording::default());
    assert_eq!(periods.len(), 1);
    assert_eq!(periods[0].high_load_minutes, 1);
    assert_eq!(periods[0].start, at_minute(-1));
    assert_eq!(periods[0].end, at_minute(0));

    let gpu = |usage| vec![minute("benchmark.exe", 0, 1.0, Some((usage, 60.0)))];
    let recording = rows_since(at_minute(0));
    assert_eq!(detect_periods(gpu(50.0), recording).len(), 1);
    assert!(detect_periods(gpu(49.0), recording).is_empty());
    // 90 % for 30 s is a 45 % minute.
    let burst = vec![minute("benchmark.exe", 0, 1.0, Some((90.0, 30.0)))];
    assert!(detect_periods(burst, recording).is_empty());

    // The lighter minutes around it belong to the same period.
    let mut mixed = busy("compiler", 0, 2);
    mixed.push(minute("compiler", 2, 80.0, None));
    let periods = detect_periods(mixed, GpuRecording::default());
    assert_eq!(periods[0].high_load_minutes, 3);
  }

  #[test]
  fn a_heavy_minute_is_a_quarter_of_the_cpu_and_at_least_four_threads() {
    for (logical_processors, percent) in [
      (1, 90.0),
      (2, 90.0),
      (4, 90.0),
      (8, 45.0),
      (16, 25.0),
      (64, 25.0),
    ] {
      assert_eq!(
        process_cpu_heavy_threshold_percent(logical_processors),
        percent,
        "{logical_processors} processors"
      );
    }
  }

  #[test]
  fn a_gap_of_five_quiet_minutes_joins_and_six_splits() {
    // Minutes 0-4 busy, 5-9 quiet, 10-14 busy: one period.
    let mut joined = busy("game.exe", 0, 5);
    joined.extend(busy("game.exe", 10, 5));
    let periods = detect_periods(joined, GpuRecording::default());
    assert_eq!(periods.len(), 1);
    assert_eq!(periods[0].high_load_minutes, 10);
    assert_eq!(periods[0].end, at_minute(14));

    // One more quiet minute splits it.
    let mut split = busy("game.exe", 0, 5);
    split.extend(busy("game.exe", 11, 5));
    assert_eq!(detect_periods(split, GpuRecording::default()).len(), 2);
  }

  #[test]
  fn a_late_tick_does_not_split_a_period() {
    let mut minutes = busy("game.exe", 0, 5);
    let mut late = minute("game.exe", 10, 15.0, None);
    late.at += Duration::seconds(20);
    minutes.push(late);
    minutes.extend(busy("game.exe", 11, 4));
    assert_eq!(detect_periods(minutes, GpuRecording::default()).len(), 1);
  }

  #[test]
  fn quiet_minutes_neither_count_nor_extend_a_period() {
    let mut minutes = busy("game.exe", 0, 5);
    minutes.push(minute("game.exe", 5, 5.0, None));
    let periods = detect_periods(minutes, GpuRecording::default());
    assert_eq!(periods[0].high_load_minutes, 5);
    assert_eq!(periods[0].end, at_minute(4));
  }

  #[test]
  fn names_are_detected_apart_and_overlaps_are_named() {
    let mut minutes = busy("game.exe", 0, 10);
    minutes.extend(busy("obs64.exe", 5, 10));
    minutes.extend(busy("rustc", 60, 5));
    let periods = detect_periods(minutes, GpuRecording::default());

    let names: Vec<&str> = periods.iter().map(|p| p.process_name.as_str()).collect();
    assert_eq!(names, ["game.exe", "obs64.exe", "rustc"]);
    assert_eq!(periods[0].overlapping_process_names, ["obs64.exe"]);
    assert_eq!(periods[1].overlapping_process_names, ["game.exe"]);
    assert!(periods[2].overlapping_process_names.is_empty());
  }

  #[test]
  fn before_gpu_recording_only_the_cpu_counts() {
    let since = at_minute(100);
    // GPU-bound minutes before recording began carry no GPU row at all.
    let before: Vec<NameMinute> =
      (0..5).map(|m| minute("game.exe", m, 5.0, None)).collect();
    assert!(detect_periods(before, rows_since(since)).is_empty());

    let periods = detect_periods(busy("game.exe", 0, 5), rows_since(since));
    assert!(!periods[0].gpu_usage_recorded);
    assert_eq!(periods[0].process_gpu_usage, MetricSummary::default());
  }

  #[test]
  fn after_gpu_recording_gpu_usage_counts_and_a_minute_without_a_row_is_left_out() {
    let since = at_minute(0);
    let mut minutes: Vec<NameMinute> = (0..4)
      .map(|m| minute("game.exe", m, 5.0, Some((60.0, 60.0))))
      .collect();
    // CPU-bound minute without a GPU row: it counts by CPU, and the GPU
    // summary leaves it out rather than reading it as zero.
    minutes.push(minute("game.exe", 4, 40.0, None));
    let periods = detect_periods(minutes, rows_since(since));

    assert_eq!(periods.len(), 1);
    assert!(periods[0].gpu_usage_recorded);
    assert_eq!(
      periods[0].process_gpu_usage,
      MetricSummary {
        avg: Some(60.0),
        max: Some(60.0),
        recorded_minutes: 4,
      }
    );
    assert_eq!(
      periods[0].process_cpu_usage,
      MetricSummary {
        avg: Some(12.0),
        max: Some(40.0),
        recorded_minutes: 5,
      }
    );
  }

  #[test]
  fn gpu_counts_over_the_whole_minute_but_shows_over_its_covered_seconds() {
    let since = at_minute(0);
    // 80 % for 30 s is a 40 % minute: busy enough to count.
    let half_covered: Vec<NameMinute> = (0..5)
      .map(|m| minute("game.exe", m, 5.0, Some((80.0, 30.0))))
      .collect();
    let periods = detect_periods(half_covered, rows_since(since));
    assert_eq!(periods.len(), 1);
    // Shown the way Process Insight shows it: usage while covered.
    assert_eq!(
      periods[0].process_gpu_usage,
      MetricSummary {
        avg: Some(80.0),
        max: Some(80.0),
        recorded_minutes: 5,
      }
    );

    // 80 % for 10 s is a 13 % minute: a short burst does not count.
    let burst: Vec<NameMinute> = (0..5)
      .map(|m| minute("game.exe", m, 5.0, Some((80.0, 10.0))))
      .collect();
    assert!(detect_periods(burst, rows_since(since)).is_empty());
  }

  #[test]
  fn a_period_crossing_the_start_of_gpu_recording_is_not_wholly_recorded() {
    let periods = detect_periods(busy("game.exe", 0, 10), rows_since(at_minute(5)));
    assert_eq!(periods.len(), 1);
    assert!(!periods[0].gpu_usage_recorded);
  }

  /// `minute` with a `PROCESS_GPU_COVERAGE` row.
  fn collected(minute: NameMinute) -> NameMinute {
    NameMinute {
      gpu_collected: true,
      ..minute
    }
  }

  #[test]
  fn a_collected_minute_without_a_gpu_row_is_zero_gpu() {
    let recording = GpuRecording {
      rows_since: Some(at_minute(0)),
      coverage_since: Some(at_minute(0)),
    };
    let minutes = busy("compiler", 0, 5).into_iter().map(collected).collect();

    let periods = detect_periods(minutes, recording);

    assert_eq!(periods.len(), 1);
    assert!(periods[0].gpu_usage_recorded);
    assert_eq!(periods[0].process_gpu_usage, MetricSummary::default());
  }

  #[test]
  fn a_minute_collection_did_not_cover_is_unknown_not_zero() {
    let recording = GpuRecording {
      rows_since: Some(at_minute(0)),
      coverage_since: Some(at_minute(0)),
    };
    // A CPU-bound run in which GPU collection stopped for minute 2.
    let minutes = busy("compiler", 0, 5)
      .into_iter()
      .map(|minute| {
        if minute.at == at_minute(2) {
          minute
        } else {
          collected(minute)
        }
      })
      .collect();

    let periods = detect_periods(minutes, recording);

    assert_eq!(periods.len(), 1, "the CPU still makes every minute count");
    assert!(
      !periods[0].gpu_usage_recorded,
      "the outage minute must not read as measured zero GPU"
    );

    // A minute with a GPU row is known even if its coverage row is missing.
    let with_row = vec![minute("game.exe", 0, 5.0, Some((60.0, 60.0)))];
    let mut minutes: Vec<NameMinute> =
      busy("game.exe", 1, 4).into_iter().map(collected).collect();
    minutes.extend(with_row);
    assert!(detect_periods(minutes, recording)[0].gpu_usage_recorded);
  }

  #[test]
  fn minutes_before_coverage_was_recorded_keep_the_earlier_rule() {
    // GPU rows from minute 0, coverage rows only from minute 10: minutes 0-4
    // were archived before coverage existed, so a minute without a GPU row
    // there still reads as zero GPU.
    let recording = GpuRecording {
      rows_since: Some(at_minute(0)),
      coverage_since: Some(at_minute(10)),
    };
    let periods = detect_periods(busy("compiler", 0, 5), recording);
    assert!(periods[0].gpu_usage_recorded);

    // Before the first GPU row only the CPU counts, as before.
    let recording = GpuRecording {
      rows_since: Some(at_minute(3)),
      coverage_since: Some(at_minute(10)),
    };
    assert!(!detect_periods(busy("compiler", 0, 5), recording)[0].gpu_usage_recorded);
  }

  #[test]
  fn generic_runtimes_are_recognised_by_stem_and_version() {
    for name in [
      "javaw.exe",
      "JAVA",
      "python3.12",
      "python3",
      "node.exe",
      "svchost.exe",
    ] {
      assert!(is_generic_runtime(name), "{name}");
    }
    for name in ["game.exe", "javascript", "nodemon", "rustc"] {
      assert!(!is_generic_runtime(name), "{name}");
    }
  }
}
