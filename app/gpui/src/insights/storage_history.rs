//! The Storage Health Records of every drive over a period.

use std::{cmp::Reverse, collections::HashMap};

use chrono::{DateTime, Days, Local, NaiveDate};
use gpui::App;
use hardviz_core::models::hardware::{
  StorageHealthDeviceHistory, StorageHealthRecord, StorageHealthStatus,
  StorageWarningLevel,
};
use serde::{Deserialize, Serialize};

use crate::{
  insights::{history::Period, trend},
  text::i18n::{Text, t},
};

/// How many of the newest days a projection follows.
const TREND_DAYS: usize = 30;
/// The rated endurance is used up.
const WORN_OUT: f64 = 100.;
/// Percent points around the wear, which moves only a few points a year.
const WEAR_ROOM: f64 = 2.;

/// Saved under the names 1.x uses. A few daily records do not make a trend, so
/// there is no shorter one.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum HealthPeriod {
  #[serde(rename = "30d")]
  Month,
  #[serde(rename = "90d")]
  Quarter,
  #[default]
  #[serde(rename = "1y")]
  Year,
  #[serde(rename = "all")]
  All,
}

impl HealthPeriod {
  pub const ALL: [Self; 4] = [Self::Month, Self::Quarter, Self::Year, Self::All];

  /// `retention` is how many days the records are kept.
  pub fn days(self, retention: u32) -> u32 {
    match self {
      Self::Month => 30,
      Self::Quarter => 90,
      Self::Year => 365,
      Self::All => retention.max(1),
    }
  }

  /// How it is called on the screen.
  pub fn name(self, cx: &App) -> String {
    match self {
      Self::Month => Period::Month.name(cx),
      Self::Quarter => Period::Quarter.name(cx),
      Self::Year => Period::Year.name(cx),
      Self::All => t(cx, Text::AllRecords).into(),
    }
  }
}

/// What a drive can report, in the order it is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Signal {
  Wear,
  Written,
  Spare,
  PowerOnHours,
  MediaErrors,
  ErrorLogEntries,
  UnsafeShutdowns,
  ReallocatedSectors,
  PendingSectors,
  UncorrectableSectors,
}

impl Signal {
  const ALL: [Self; 10] = [
    Self::Wear,
    Self::Written,
    Self::Spare,
    Self::PowerOnHours,
    Self::MediaErrors,
    Self::ErrorLogEntries,
    Self::UnsafeShutdowns,
    Self::ReallocatedSectors,
    Self::PendingSectors,
    Self::UncorrectableSectors,
  ];
  const COUNTERS: [Self; 6] = [
    Self::MediaErrors,
    Self::ErrorLogEntries,
    Self::UnsafeShutdowns,
    Self::ReallocatedSectors,
    Self::PendingSectors,
    Self::UncorrectableSectors,
  ];

  pub fn label(self) -> Text {
    match self {
      Self::Wear => Text::StorageWear,
      Self::Written => Text::TotalWritten,
      Self::Spare => Text::Spare,
      Self::PowerOnHours => Text::PowerOn,
      Self::MediaErrors => Text::MediaErrors,
      Self::ErrorLogEntries => Text::ErrorLogEntries,
      Self::UnsafeShutdowns => Text::UnsafeShutdowns,
      Self::ReallocatedSectors => Text::ReallocatedSectors,
      Self::PendingSectors => Text::PendingSectors,
      Self::UncorrectableSectors => Text::UncorrectableSectors,
    }
  }

  fn of(self, record: &StorageHealthRecord) -> Option<f64> {
    let count = |value: Option<u64>| value.map(|value| value as f64);
    match self {
      Self::Wear => record.percentage_used.map(f64::from),
      Self::Written => count(record.host_writes_bytes),
      Self::Spare => record.available_spare_percent.map(f64::from),
      Self::PowerOnHours => count(record.power_on_hours),
      Self::MediaErrors => count(record.media_errors),
      Self::ErrorLogEntries => count(record.error_log_entries),
      Self::UnsafeShutdowns => count(record.unsafe_shutdown_count),
      Self::ReallocatedSectors => count(record.reallocated_sector_count),
      Self::PendingSectors => count(record.current_pending_sector_count),
      Self::UncorrectableSectors => count(record.offline_uncorrectable_count),
    }
  }
}

#[derive(Debug, Clone, PartialEq)]
pub struct StorageHistory {
  /// The day of the first point of every series.
  pub since: NaiveDate,
  /// Up to and with today.
  pub days: usize,
  pub drives: Vec<Drive>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Drive {
  pub id: String,
  pub name: String,
  pub protocol: Option<String>,
  pub status: StorageHealthStatus,
  /// Only for a drive that is no longer there.
  pub last_seen: Option<NaiveDate>,
  /// `None` for a day the app did not run on.
  pub days: Vec<Option<StorageWarningLevel>>,
  pub warning: Option<Warning>,
  pub wear: Option<Wear>,
  pub writes: Option<Writes>,
  /// The newest values of what is not drawn.
  pub values: Vec<(Signal, f64)>,
  pub counters: Vec<Counter>,
  pub not_reported: Vec<Signal>,
}

/// What the newest record warns about.
#[derive(Debug, Clone, PartialEq)]
pub struct Warning {
  /// `None` when the state is unknown rather than bad.
  pub since: Option<NaiveDate>,
  pub reasons: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Wear {
  pub newest: f64,
  pub recorded: Vec<Option<f64>>,
  /// From the newest recorded day on, and past today. Empty without a trend.
  pub projected: Vec<Option<f64>>,
  pub wears_out: bool,
  /// Even, so that the middle is a whole number as well.
  pub scale: (f64, f64),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Writes {
  /// Bytes per day.
  pub days: Vec<Option<f64>>,
  pub average: Option<f64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Counter {
  pub signal: Signal,
  pub first: f64,
  pub newest: f64,
  /// Every rise added up: a count of pending sectors can go down again.
  pub rise: f64,
  pub rose_on: Option<NaiveDate>,
}

/// The state of all counters of a drive in one line.
#[derive(Debug, PartialEq)]
pub enum CounterSummary {
  NotReported,
  Unchanged,
  Rose(Vec<(Signal, f64)>),
}

impl StorageHistory {
  /// `days` days, of which `today` is the last.
  pub fn new(
    mut devices: Vec<StorageHealthDeviceHistory>,
    days: u32,
    today: NaiveDate,
  ) -> Self {
    let first = |device: &StorageHealthDeviceHistory| date(device.records.first()?);
    let first = devices.iter().filter_map(first);
    let days = trend::days_to_show(days, first, today) as usize;
    let since = today - Days::new(days as u64 - 1);
    devices.retain(|device| !device.records.is_empty());
    let newest = |device: &StorageHealthDeviceHistory| device.records.last().cloned();
    let latest = devices
      .iter()
      .filter(|device| device.is_active)
      .filter_map(|device| Some(newest(device)?.date))
      .max();
    // The drives there now, the ones in trouble first, then the missing ones.
    devices.sort_by_cached_key(|device| {
      let record = newest(device);
      let severity = record.as_ref().map(|record| match record.health_status {
        StorageHealthStatus::Good => 0,
        StorageHealthStatus::Unknown => 1,
        StorageHealthStatus::Warning => 2,
        StorageHealthStatus::Critical => 3,
      });
      let is_recent = record.as_ref().map(|record| &record.date) == latest.as_ref();
      (
        Reverse(device.is_active && is_recent),
        Reverse(device.is_active),
        Reverse(severity),
        record.map(|record| record.display_name),
      )
    });
    let drives = devices
      .into_iter()
      .filter_map(|device| Drive::new(device, since, days))
      .collect();
    Self {
      since,
      days,
      drives,
    }
  }

  pub fn date(&self, index: usize) -> NaiveDate {
    self.since + Days::new(index as u64)
  }
}

impl Drive {
  fn new(
    device: StorageHealthDeviceHistory,
    since: NaiveDate,
    days: usize,
  ) -> Option<Self> {
    let records = &device.records;
    let newest = records.last()?;
    let by_day: HashMap<NaiveDate, &StorageHealthRecord> = records
      .iter()
      .filter_map(|record| Some((date(record)?, record)))
      .collect();
    let on = |day: usize| by_day.get(&(since + Days::new(day as u64))).copied();
    let series = |signal: Signal| -> Vec<Option<f64>> {
      (0..days).map(|day| signal.of(on(day)?)).collect()
    };
    let last = |signal: Signal| {
      records
        .iter()
        .rev()
        .find_map(|record| signal.of(record))
        .map(|value| (signal, value))
    };
    let last_seen = device
      .last_seen_at
      .as_deref()
      .and_then(local_date)
      .or_else(|| date(newest));
    Some(Self {
      days: (0..days)
        .map(|day| on(day).map(|record| record.warning_level.clone()))
        .collect(),
      warning: Warning::new(records),
      wear: last(Signal::Wear).map(|(_, newest)| {
        Wear::new(newest, series(Signal::Wear), device.is_active, since)
      }),
      writes: last(Signal::Written).map(|_| Writes::new(&series(Signal::Written))),
      values: [Signal::Written, Signal::Spare, Signal::PowerOnHours]
        .into_iter()
        .filter_map(last)
        .collect(),
      counters: Signal::COUNTERS
        .into_iter()
        .filter_map(|signal| Counter::new(signal, records))
        .collect(),
      not_reported: Signal::ALL
        .into_iter()
        .filter(|signal| last(*signal).is_none())
        .collect(),
      name: newest.display_name.clone(),
      protocol: newest.protocol.clone(),
      status: newest.health_status.clone(),
      last_seen: last_seen.filter(|_| !device.is_active),
      id: device.device_id,
    })
  }

  pub fn counter_summary(&self) -> CounterSummary {
    if self.counters.is_empty() {
      return CounterSummary::NotReported;
    }
    let rises: Vec<_> = self
      .counters
      .iter()
      .filter(|counter| counter.rise > 0.)
      .map(|counter| (counter.signal, counter.rise))
      .collect();
    if rises.is_empty() {
      CounterSummary::Unchanged
    } else {
      CounterSummary::Rose(rises)
    }
  }
}

fn date(record: &StorageHealthRecord) -> Option<NaiveDate> {
  record.date.parse().ok()
}

impl Warning {
  fn new(records: &[StorageHealthRecord]) -> Option<Self> {
    let reasons = records.last()?.warning_reasons.clone();
    if records.last()?.warning_level == StorageWarningLevel::None || reasons.is_empty() {
      return None;
    }
    // A day in an unknown state is no evidence that it had already started.
    let since = records
      .iter()
      .rev()
      .take_while(|record| {
        matches!(
          record.warning_level,
          StorageWarningLevel::Warning | StorageWarningLevel::Critical
        )
      })
      .last()
      .and_then(date);
    Some(Self { since, reasons })
  }
}

impl Wear {
  fn new(
    newest: f64,
    recorded: Vec<Option<f64>>,
    is_active: bool,
    since: NaiveDate,
  ) -> Self {
    let count = recorded.len();
    let recent: Vec<_> = recorded
      .iter()
      .enumerate()
      .skip(count.saturating_sub(TREND_DAYS))
      .filter_map(|(day, value)| Some((since + Days::new(day as u64), (*value)?)))
      .collect();
    let ahead = (count as f64 * trend::HORIZON).ceil() as usize;
    let (projected, wears_out) = trend::growth_per_day(&recent)
      .filter(|_| is_active)
      .and_then(|growth| trend::project(&recorded, growth, WORN_OUT, count + ahead))
      .unwrap_or_default();
    let values = || recorded.iter().chain(&projected).flatten().copied();
    let lowest = values().reduce(f64::min).unwrap_or(newest);
    let highest = values().reduce(f64::max).unwrap_or(newest);
    let from = (lowest.floor() - WEAR_ROOM).max(0.);
    // No ceiling: a drive past its rated endurance reports more than 100.
    let height = highest.ceil() + WEAR_ROOM - from;
    let scale = (from, from + (height / 2.).ceil() * 2.);
    Self {
      newest,
      recorded,
      projected,
      wears_out,
      scale,
    }
  }
}

impl Writes {
  /// What was written on a day is known only when the total of the day before
  /// is: otherwise the rise is of several days.
  fn new(totals: &[Option<f64>]) -> Self {
    let rises = totals
      .windows(2)
      .map(|pair| Some(pair[1]? - pair[0]?).filter(|rise| *rise >= 0.));
    let days: Vec<_> = std::iter::once(None).chain(rises).collect();
    let known = days.iter().flatten().count();
    let average = (known > 0).then(|| days.iter().flatten().sum::<f64>() / known as f64);
    Self { days, average }
  }
}

impl Counter {
  fn new(signal: Signal, records: &[StorageHealthRecord]) -> Option<Self> {
    let mut values = records
      .iter()
      .filter_map(|record| Some((record, signal.of(record)?)));
    let (_, first) = values.next()?;
    let mut counter = Self {
      signal,
      first,
      newest: first,
      rise: 0.,
      rose_on: None,
    };
    for (record, value) in values {
      if value > counter.newest {
        counter.rise += value - counter.newest;
        counter.rose_on = date(record);
      }
      counter.newest = value;
    }
    Some(counter)
  }
}

/// The records have local dates, but this time is stored in UTC.
fn local_date(time: &str) -> Option<NaiveDate> {
  let time = DateTime::parse_from_rfc3339(time).ok()?;
  Some(time.with_timezone(&Local).date_naive())
}

#[cfg(test)]
mod tests {
  use super::*;

  const TODAY: &str = "2026-12-30";

  fn day(back: u64) -> NaiveDate {
    TODAY.parse::<NaiveDate>().unwrap() - Days::new(back)
  }

  fn record(back: u64) -> StorageHealthRecord {
    StorageHealthRecord {
      device_id: "a".into(),
      display_name: "Drive".into(),
      model: None,
      protocol: None,
      capacity_bytes: None,
      date: day(back).to_string(),
      health_status: StorageHealthStatus::Good,
      warning_level: StorageWarningLevel::None,
      temperature_celsius: None,
      power_on_hours: None,
      percentage_used: None,
      available_spare_percent: None,
      reallocated_sector_count: None,
      current_pending_sector_count: None,
      offline_uncorrectable_count: None,
      media_errors: None,
      error_log_entries: None,
      unsafe_shutdown_count: None,
      host_writes_bytes: None,
      warning_reasons: Vec::new(),
      collected_at: String::new(),
    }
  }

  fn device(records: Vec<StorageHealthRecord>) -> StorageHealthDeviceHistory {
    StorageHealthDeviceHistory {
      device_id: "a".into(),
      is_active: true,
      last_seen_at: None,
      records,
    }
  }

  /// The only drive of a history of `days` days.
  fn drive(days: u32, records: Vec<StorageHealthRecord>) -> Drive {
    let mut history = StorageHistory::new(vec![device(records)], days, day(0));
    history.drives.remove(0)
  }

  #[test]
  fn a_day_without_a_record_is_no_state() {
    let drive = drive(4, vec![record(3), record(0)]);
    let known: Vec<_> = drive.days.iter().map(Option::is_some).collect();
    assert_eq!(known, [true, false, false, true]);
    assert_eq!(drive.counter_summary(), CounterSummary::NotReported);
    assert_eq!(drive.not_reported.len(), Signal::ALL.len());
  }

  #[test]
  fn all_records_start_with_the_first_one() {
    assert_eq!(drive(100_000, vec![record(3), record(0)]).days.len(), 365);
  }

  #[test]
  fn writes_are_known_only_from_one_day_to_the_next() {
    let total = |back, bytes| StorageHealthRecord {
      host_writes_bytes: Some(bytes),
      ..record(back)
    };
    let records = vec![total(4, 100), total(3, 130), total(1, 500), total(0, 510)];
    let writes = drive(5, records).writes.unwrap();
    assert_eq!(writes.days, [None, Some(30.), None, None, Some(10.)]);
    assert_eq!(writes.average, Some(20.));
  }

  #[test]
  fn wear_goes_on_to_the_end_of_the_chart_or_to_a_hundred() {
    let worn = |from: f32| {
      let records = (0..30).rev().map(|back| StorageHealthRecord {
        percentage_used: Some(from - back as f32),
        ..record(back)
      });
      records.collect::<Vec<_>>()
    };
    let wear = drive(30, worn(50.)).wear.unwrap();
    assert_eq!((wear.newest, wear.wears_out), (50., false));
    assert_eq!(wear.projected.len(), 30 + 8);
    assert!((wear.projected[37].unwrap() - 58.).abs() < 1e-6);
    let (from, to) = wear.scale;
    assert_eq!((from, (to - from) % 2.), (19., 0.));

    let wear = drive(30, worn(97.)).wear.unwrap();
    assert!(wear.wears_out);
    assert_eq!(wear.projected[32], Some(100.));
    assert_eq!(wear.projected[33], None);
    // Past its rated endurance there is nothing left to reach.
    let wear = drive(30, worn(130.)).wear.unwrap();
    assert!(wear.projected.is_empty());
    assert!(wear.scale.1 > 130.);

    let mut gone = device(worn(50.));
    gone.is_active = false;
    let gone = StorageHistory::new(vec![gone], 30, day(0)).drives.remove(0);
    assert!(gone.wear.unwrap().projected.is_empty());
    assert_eq!(gone.last_seen, Some(day(0)));
  }

  #[test]
  fn a_counter_that_fell_again_still_says_that_it_rose() {
    let pending = |back, count| StorageHealthRecord {
      current_pending_sector_count: Some(count),
      ..record(back)
    };
    let records = vec![pending(5, 0), pending(3, 8), pending(2, 0), pending(0, 0)];
    let drive = drive(30, records);
    let counter = &drive.counters[0];
    assert_eq!((counter.first, counter.newest), (0., 0.));
    assert_eq!((counter.rise, counter.rose_on), (8., Some(day(3))));
    let rose = CounterSummary::Rose(vec![(Signal::PendingSectors, 8.)]);
    assert_eq!(drive.counter_summary(), rose);
  }

  #[test]
  fn a_warning_starts_after_the_last_day_without_one() {
    use StorageWarningLevel::{Critical, None as Fine, Unknown, Warning as Warn};
    let since = |levels: [StorageWarningLevel; 4]| {
      let records = levels.into_iter().zip([3, 2, 1, 0]);
      let records = records.map(|(warning_level, back)| StorageHealthRecord {
        warning_level,
        warning_reasons: vec!["reason".into()],
        ..record(back)
      });
      drive(30, records.collect())
        .warning
        .map(|warning| warning.since)
    };
    assert_eq!(since([Fine, Warn, Critical, Warn]), Some(Some(day(2))));
    assert_eq!(since([Warn, Unknown, Warn, Warn]), Some(Some(day(1))));
    assert_eq!(since([Warn, Warn, Warn, Unknown]), Some(None));
    assert_eq!(since([Warn, Warn, Warn, Fine]), None);
  }

  #[test]
  fn drives_in_trouble_come_first_and_missing_ones_last() {
    let named = |name: &str, health_status, back, is_active| {
      let record = StorageHealthRecord {
        display_name: name.into(),
        health_status,
        ..record(back)
      };
      StorageHealthDeviceHistory {
        is_active,
        ..device(vec![record])
      }
    };
    let devices = vec![
      named("gone", StorageHealthStatus::Critical, 0, false),
      named("old record", StorageHealthStatus::Critical, 9, true),
      named("b", StorageHealthStatus::Good, 0, true),
      named("a", StorageHealthStatus::Good, 0, true),
      named("bad", StorageHealthStatus::Warning, 0, true),
      device(Vec::new()),
    ];
    let names: Vec<_> = StorageHistory::new(devices, 30, day(0))
      .drives
      .into_iter()
      .map(|drive| drive.name)
      .collect();
    assert_eq!(names, ["bad", "a", "b", "old record", "gone"]);
  }

  #[test]
  fn a_drive_was_last_seen_on_the_local_day() {
    let early = day(0).and_hms_opt(0, 30, 0).unwrap();
    let time = early.and_local_timezone(Local).unwrap().to_utc();
    assert_eq!(local_date(&time.to_rfc3339()), Some(day(0)));
    assert_eq!(local_date("yesterday"), None);
  }
}
