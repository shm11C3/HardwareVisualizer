//! What each app used over a period, read from the Process Insight archive
//! (#3312): which app was slowing this PC down during that time?
//!
//! An app here is the processes of one exact name, as the archive ranks them.
//! A name such as `javaw.exe` can cover several programs
//! ([`crate::workload_period::is_generic_runtime`]).
//!
//! Each archive minute is added up first and then the minutes of the period, so
//! an app of many small or short processes counts as a whole. All values are "at
//! least": the archive keeps only the top apps of a minute, and of those the
//! processes that hold most of their use. A minute in which an app was not
//! recorded is not a minute in which it used nothing.
//!
//! The reads are native-only: they need `PROCESS_GPU_STATS`, which has no SQLite
//! counterpart (ADR 0030).

use std::collections::HashMap;
use std::hash::Hash;

use chrono::{DateTime, Utc};

use crate::archive_export::{ArchiveExportKind, read_windows, stamp_bound};
use crate::database::dispatch::{self, DispatchError, NativeOnly};

/// Use over a period, of an app or of one of its processes.
#[derive(Debug, Clone, PartialEq)]
pub struct PeriodUsage {
  /// CPU use added up over the period, in minutes of the whole CPU: 30 minutes
  /// at 50 % are 15. This, not the average, says what kept the PC busy.
  pub cpu_minutes: f64,
  /// Percent of the whole CPU, averaged over [`Self::recorded_minutes`].
  pub avg_cpu_usage: f64,
  /// The archive minutes that hold a record.
  pub recorded_minutes: u32,
  /// Averaged over [`Self::recorded_minutes`]. For an app, a minute counts only
  /// memory its processes held at the same time.
  pub avg_memory_kib: f64,
  /// `None` when GPU use is unknown in every recorded minute, never zero.
  pub gpu: Option<PeriodGpuUsage>,
  /// The end of the last recorded minute.
  pub last_seen: DateTime<Utc>,
}

/// GPU use in the recorded minutes in which it is known. A minute that GPU
/// collection covered without a reading for the process is known to be 0 (#3169).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PeriodGpuUsage {
  /// GPU use added up over the period, in minutes of one full GPU engine.
  pub gpu_minutes: f64,
  /// Percent, summed over GPUs and engines, so it can be above 100. Averaged
  /// over the time GPU collection worked, not only over the time the process ran.
  pub avg_usage: f64,
  /// How many of the recorded minutes have a known GPU use.
  pub known_minutes: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AppUsage {
  pub process_name: String,
  pub usage: PeriodUsage,
}

/// The records of one PID under an app's name. The system reuses PIDs, so over a
/// long period this can be more than one process (ADR 0019).
#[derive(Debug, Clone, PartialEq)]
pub struct AppProcessUsage {
  pub pid: i64,
  pub usage: PeriodUsage,
}

/// Every app recorded from `start` up to, but not including, `end`, the largest
/// CPU use over the period first. To cancel, drop the future.
pub async fn app_usage(
  start: DateTime<Utc>,
  end: DateTime<Utc>,
) -> Result<NativeOnly<Vec<AppUsage>>, DispatchError> {
  let usage = period_usage(start, end, async |from, to| {
    dispatch::process_usage::select_app_totals(from, to).await
  })
  .await?;
  Ok(match usage {
    NativeOnly::NeedsNativeDatabase => NativeOnly::NeedsNativeDatabase,
    NativeOnly::Available(usage) => NativeOnly::Available(
      usage
        .into_iter()
        .map(|(process_name, usage)| AppUsage {
          process_name,
          usage,
        })
        .collect(),
    ),
  })
}

/// The recorded processes of the app `process_name` in the same period and order
/// as [`app_usage`]. A build can have many thousands of them.
pub async fn app_process_usage(
  process_name: &str,
  start: DateTime<Utc>,
  end: DateTime<Utc>,
) -> Result<NativeOnly<Vec<AppProcessUsage>>, DispatchError> {
  // Borrowing the name here would keep the future on one thread.
  let name = process_name.to_owned();
  let usage = period_usage(start, end, move |from, to| {
    dispatch::process_usage::select_process_totals(name.clone(), from, to)
  })
  .await?;
  Ok(match usage {
    NativeOnly::NeedsNativeDatabase => NativeOnly::NeedsNativeDatabase,
    NativeOnly::Available(usage) => NativeOnly::Available(
      usage
        .into_iter()
        .map(|(pid, usage)| AppProcessUsage { pid, usage })
        .collect(),
    ),
  })
}

/// Sums over some archive minutes of one app or process, which can be added to
/// the sums over other minutes.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct UsageTotals {
  pub(crate) cpu_usage: f64,
  pub(crate) minutes: u32,
  pub(crate) memory_kib: f64,
  /// `SUM(gpu_usage * covered_seconds)`.
  pub(crate) gpu_weighted: f64,
  pub(crate) gpu_known_seconds: f64,
  pub(crate) gpu_known_minutes: u32,
  pub(crate) last_seen: DateTime<Utc>,
}

impl UsageTotals {
  fn add(&mut self, other: &Self) {
    self.cpu_usage += other.cpu_usage;
    self.minutes += other.minutes;
    self.memory_kib += other.memory_kib;
    self.gpu_weighted += other.gpu_weighted;
    self.gpu_known_seconds += other.gpu_known_seconds;
    self.gpu_known_minutes += other.gpu_known_minutes;
    self.last_seen = self.last_seen.max(other.last_seen);
  }

  fn into_usage(self) -> PeriodUsage {
    let minutes = f64::from(self.minutes);
    PeriodUsage {
      cpu_minutes: self.cpu_usage / 100.0,
      avg_cpu_usage: self.cpu_usage / minutes,
      recorded_minutes: self.minutes,
      avg_memory_kib: self.memory_kib / minutes,
      gpu: (self.gpu_known_minutes > 0).then_some(PeriodGpuUsage {
        gpu_minutes: self.gpu_weighted / 100.0 / 60.0,
        avg_usage: self.gpu_weighted / self.gpu_known_seconds,
        known_minutes: self.gpu_known_minutes,
      }),
      last_seen: self.last_seen,
    }
  }
}

/// Reads the period a day at a time and adds the days up. The database adds up
/// each app in each minute first, and a year of that at once needs more memory
/// than it may use. It also lets the screens read in between.
async fn period_usage<K: Eq + Hash + Ord>(
  start: DateTime<Utc>,
  end: DateTime<Utc>,
  read: impl AsyncFn(
    String,
    String,
  ) -> Result<NativeOnly<Vec<(K, UsageTotals)>>, DispatchError>,
) -> Result<NativeOnly<Vec<(K, PeriodUsage)>>, DispatchError> {
  let end = stamp_bound(&end);
  let recorded = match dispatch::archive_export::recorded_stamps(
    ArchiveExportKind::Process,
    stamp_bound(&start),
    end.clone(),
  )
  .await?
  {
    NativeOnly::NeedsNativeDatabase => return Ok(NativeOnly::NeedsNativeDatabase),
    NativeOnly::Available(recorded) => recorded,
  };

  let mut totals: HashMap<K, UsageTotals> = HashMap::new();
  for (from, to) in recorded
    .into_iter()
    .flat_map(|recorded| read_windows(recorded, end.clone()))
  {
    let window = match read(from, to).await? {
      NativeOnly::NeedsNativeDatabase => return Ok(NativeOnly::NeedsNativeDatabase),
      NativeOnly::Available(window) => window,
    };
    for (key, day) in window {
      totals
        .entry(key)
        .and_modify(|sum| sum.add(&day))
        .or_insert(day);
    }
  }

  let mut usage: Vec<(K, PeriodUsage)> = totals
    .into_iter()
    .map(|(key, totals)| (key, totals.into_usage()))
    .collect();
  usage.sort_by(|(a_key, a), (b_key, b)| {
    b.cpu_minutes
      .total_cmp(&a.cpu_minutes)
      .then_with(|| a_key.cmp(b_key))
  });
  Ok(NativeOnly::Available(usage))
}

#[cfg(test)]
mod tests {
  use super::*;

  /// Nothing in this crate's unit tests selects a native database, so SQLite
  /// answers in both builds and the reads need the native database.
  #[tokio::test]
  async fn while_sqlite_answers_the_reads_need_the_native_database() {
    let start = "2026-12-01T00:00:00Z".parse().unwrap();
    let end = "2026-12-02T00:00:00Z".parse().unwrap();

    assert_eq!(
      app_usage(start, end).await.unwrap(),
      NativeOnly::NeedsNativeDatabase
    );
    assert_eq!(
      app_process_usage("game.exe", start, end).await.unwrap(),
      NativeOnly::NeedsNativeDatabase
    );
  }
}
