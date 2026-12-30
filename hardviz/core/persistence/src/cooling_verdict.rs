//! Whether the cooling of this machine has become worse, for example because of
//! dust or old thermal paste, without blaming the machine for a warmer room.
//!
//! The baselines are those of [`crate::cooling_baseline`] and
//! [`crate::cooling_delta_baseline`], established per Baseline Period
//! (ADR 0034). This module decides what a difference to them means:
//!
//! - With a room temperature sensor the reading is the idle temperature above
//!   the room. Without one a warmer room cannot be ruled out, so the verdict is
//!   never worse than [`Level::Rise`].
//! - A rise is counted in recorded days. A day without a record, or one that is
//!   not summarized yet, neither ends nor extends it.
//! - With a year of records the same weeks a year ago are compared as well. A
//!   rise that was there a year ago too, and went away in between, comes with the
//!   season.

use chrono::{Duration, NaiveDate};

use crate::cooling_band_comparison::{
  COOLING_AMBIENT_ADJUSTED_MINIMUM_SAMPLE_MINUTES, dominant_delta_source,
};
use crate::cooling_baseline::{
  BaselineState, COOLING_BASELINE_COMPARABLE_IDLE_MINUTES,
  COOLING_BASELINE_RECENT_WINDOW_MAX_CALENDAR_DAYS, DailyBaselineSample,
  recent_window_start, weighted_average,
};
use crate::cooling_baseline_delta::{
  COOLING_DELTA_LARGE_RISE_THRESHOLD, COOLING_DELTA_MILD_RISE_THRESHOLD,
  COOLING_DELTA_SUSTAIN_DAYS,
};
use crate::cooling_delta_baseline::{
  DeltaBaselineState, resolve_delta_baseline_for_window,
};
use crate::cooling_rollup::DailyCoolingSummary;
use crate::cooling_thermal_delta_rollup::ThermalDeltaDailySummary;

/// 52 weeks, so that a window holds the same weekdays.
const YEAR_DAYS: i64 = 364;

/// The weather of one week varies from year to year, so a week more on each side
/// is compared.
const YEAR_MARGIN_DAYS: i64 = 7;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
  /// There is no baseline yet.
  Establishing {
    qualifying_days: u32,
    required_days: u32,
  },
  /// There is a baseline, but too little idle time was recorded lately.
  NotComparable,
  Steady,
  /// Above the baseline, but not above the same weeks a year ago.
  Seasonal,
  /// The cooling may have become worse. Without a room temperature sensor, a
  /// warmer room can be the reason as well.
  Rise,
  /// The cooling has become much worse. Only a room temperature sensor shows
  /// this.
  LargeRise,
}

/// What the temperatures of a [`CoolingVerdict`] are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reading {
  Idle,
  /// How far the idle temperature is above the room.
  IdleAboveRoom,
}

/// The average reading over some days, both ends included, in degrees Celsius.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Window {
  pub start: NaiveDate,
  pub end: NaiveDate,
  pub average: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CoolingVerdict {
  pub level: Level,
  pub reading: Reading,
  pub baseline: Option<Window>,
  pub recent: Option<Window>,
  pub year_ago: Option<Window>,
  /// How many recorded days in a row were above the baseline. Zero unless the
  /// level is a rise.
  pub days: u32,
}

impl CoolingVerdict {
  /// How far the recent days are above the baseline.
  pub fn difference(&self) -> Option<f32> {
    Some(self.recent?.average - self.baseline?.average)
  }

  /// How far the recent days are above the same weeks a year ago.
  pub fn difference_to_year_ago(&self) -> Option<f32> {
    Some(self.recent?.average - self.year_ago?.average)
  }
}

/// One reading of every recorded day of the current Baseline Period.
struct History {
  days: Vec<DailyBaselineSample>,
  minimum_minutes: u32,
}

impl History {
  fn window(&self, start: NaiveDate, end: NaiveDate) -> Option<Window> {
    let days = self.days.iter();
    let days = days.filter(|day| (start..=end).contains(&day.date));
    let (average, minutes) = weighted_average(days)?;
    (minutes >= self.minimum_minutes).then_some(Window {
      start,
      end,
      average,
    })
  }

  fn year_ago(&self, recent: Window) -> Option<Window> {
    let back = |date: NaiveDate, margin| date - Duration::days(YEAR_DAYS + margin);
    self.window(
      back(recent.start, YEAR_MARGIN_DAYS),
      back(recent.end, -YEAR_MARGIN_DAYS),
    )
  }

  /// Whether the days after `after` and before `before` were ever less than the
  /// mild threshold above the baseline.
  fn was_cool_between(
    &self,
    recorded: &[NaiveDate],
    baseline: f32,
    after: NaiveDate,
    before: NaiveDate,
  ) -> bool {
    let between = recorded
      .iter()
      .filter(|date| **date > after && **date < before);
    between.into_iter().any(|date| {
      let start = recent_window_start(recorded.iter().copied(), *date);
      let window = self.window(start, *date);
      window.is_some_and(|window| {
        window.average - baseline < COOLING_DELTA_MILD_RISE_THRESHOLD
      })
    })
  }

  /// How many recorded days in a row, up to `end`, were at least `threshold`
  /// above the baseline. Each is judged by the recent window that ends on it.
  fn rise(
    &self,
    recorded: &[NaiveDate],
    baseline: f32,
    threshold: f32,
    end: NaiveDate,
  ) -> u32 {
    // Only a day with a reading of its own counts. The windows overlap, so one
    // hot day would otherwise count several times.
    let mut dates: Vec<_> = self
      .days
      .iter()
      .filter(|day| day.date <= end && day.value.is_some() && day.sample_minutes > 0)
      .map(|day| day.date)
      .collect();
    dates.sort_unstable();
    let mut last = end;
    let mut count = 0;
    for date in dates.into_iter().rev() {
      if (last - date).num_days() >= MAX_GAP_DAYS {
        break;
      }
      let start = recent_window_start(recorded.iter().copied(), date);
      let above = self
        .window(start, date)
        .is_some_and(|window| window.average - baseline >= threshold);
      if !above {
        break;
      }
      count += 1;
      last = date;
    }
    count
  }
}

/// What was recorded before a longer break is not recent, as for the recent
/// window.
const MAX_GAP_DAYS: i64 = COOLING_BASELINE_RECENT_WINDOW_MAX_CALENDAR_DAYS as i64;

/// The rows are those of the current Baseline Period. `yesterday` is the last day
/// that can be summarized.
fn derive(
  summaries: &[DailyCoolingSummary],
  delta_days: &[ThermalDeltaDailySummary],
  baseline: BaselineState,
  delta_baseline: DeltaBaselineState,
  yesterday: NaiveDate,
) -> CoolingVerdict {
  let recorded: Vec<_> = summaries.iter().map(|day| day.date).collect();
  let last = recorded.iter().copied().filter(|date| *date <= yesterday);
  let last = last
    .max()
    .filter(|date| (yesterday - *date).num_days() < MAX_GAP_DAYS);
  let end = last.unwrap_or(yesterday);
  let start = recent_window_start(recorded.iter().copied(), end);

  let above_room = {
    let source = dominant_delta_source(delta_days, start, end);
    let days = delta_days
      .iter()
      .filter(|day| Some(day.source.as_str()) == source)
      .map(|day| DailyBaselineSample {
        date: day.date,
        value: day.idle.avg,
        sample_minutes: day.idle.sample_minutes,
      });
    let history = History {
      days: days.collect(),
      minimum_minutes: COOLING_AMBIENT_ADJUSTED_MINIMUM_SAMPLE_MINUTES,
    };
    let state =
      resolve_delta_baseline_for_window(delta_days, delta_baseline, start, end).baseline;
    match state {
      DeltaBaselineState::Established {
        delta_temperature_avg,
        window_start_date,
        window_end_date,
        ..
      } => history.window(start, end).map(|recent| {
        let baseline = Window {
          start: window_start_date,
          end: window_end_date,
          average: delta_temperature_avg,
        };
        judge(
          &history,
          &recorded,
          Reading::IdleAboveRoom,
          baseline,
          recent,
        )
      }),
      DeltaBaselineState::Establishing { .. } => None,
    }
  };
  if let Some(verdict) = above_room {
    return verdict;
  }

  let undecided = |level, baseline| CoolingVerdict {
    level,
    reading: Reading::Idle,
    baseline,
    recent: None,
    year_ago: None,
    days: 0,
  };
  let baseline = match baseline {
    BaselineState::Establishing {
      qualifying_days,
      required_days,
    } => {
      let level = Level::Establishing {
        qualifying_days,
        required_days,
      };
      return undecided(level, None);
    }
    BaselineState::Established {
      idle_temperature_avg,
      window_start_date,
      window_end_date,
      ..
    } => Window {
      start: window_start_date,
      end: window_end_date,
      average: idle_temperature_avg,
    },
  };
  let days = summaries.iter().map(|day| DailyBaselineSample {
    date: day.date,
    value: day.idle.avg,
    sample_minutes: day.idle.sample_minutes,
  });
  let history = History {
    days: days.collect(),
    minimum_minutes: COOLING_BASELINE_COMPARABLE_IDLE_MINUTES,
  };
  match history.window(start, end) {
    Some(recent) => judge(&history, &recorded, Reading::Idle, baseline, recent),
    None => undecided(Level::NotComparable, Some(baseline)),
  }
}

fn judge(
  history: &History,
  recorded: &[NaiveDate],
  reading: Reading,
  baseline: Window,
  recent: Window,
) -> CoolingVerdict {
  let rise = |threshold| history.rise(recorded, baseline.average, threshold, recent.end);
  let year_ago = history.year_ago(recent);
  let mild = rise(COOLING_DELTA_MILD_RISE_THRESHOLD);
  let large = rise(COOLING_DELTA_LARGE_RISE_THRESHOLD);
  let is_seasonal = year_ago.is_some_and(|year_ago| {
    recent.average - year_ago.average < COOLING_DELTA_MILD_RISE_THRESHOLD
      // Dust that stayed for a year is as warm as a year ago as well.
      && history.was_cool_between(
        recorded,
        baseline.average,
        year_ago.end,
        recent.start,
      )
  });
  let (level, days) = match reading {
    _ if mild < COOLING_DELTA_SUSTAIN_DAYS => (Level::Steady, 0),
    Reading::Idle if is_seasonal => (Level::Seasonal, mild),
    Reading::IdleAboveRoom if large >= COOLING_DELTA_SUSTAIN_DAYS => {
      (Level::LargeRise, large)
    }
    _ => (Level::Rise, mild),
  };
  CoolingVerdict {
    level,
    reading,
    baseline: Some(baseline),
    recent: Some(recent),
    year_ago,
    days,
  }
}

/// The verdict on the current Baseline Period: nothing from before the latest
/// Hardware Change is compared (ADR 0034).
pub async fn load_cooling_verdict()
-> Result<CoolingVerdict, crate::database::dispatch::DispatchError> {
  use crate::cooling_baseline::{DailyIdleSample, resolve_baseline_state};
  use crate::cooling_delta_baseline::resolve_delta_baseline_state;
  use crate::database::dispatch;

  let current = crate::baseline_period::load_current_period().await?;
  let summaries = current.rows(
    dispatch::cooling_daily_summary::select_all_daily_cooling_summaries().await?,
    |day| day.date,
    |own| own.summary.iter().cloned().collect(),
  );
  let idle: Vec<_> = summaries
    .iter()
    .map(|day| DailyIdleSample {
      date: day.date,
      idle_temperature_avg: day.idle.avg,
      idle_sample_minutes: day.idle.sample_minutes,
    })
    .collect();
  let baseline = resolve_baseline_state(current.period, &idle).await?;
  let delta_days = current.rows(
    dispatch::cooling_thermal_delta_daily_summary::select_all_thermal_delta_daily_summaries()
      .await?,
    |day| day.date,
    |own| own.thermal_deltas.clone(),
  );
  let delta_baseline = resolve_delta_baseline_state(current.period, &delta_days).await?;
  let yesterday = chrono::Local::now().date_naive() - Duration::days(1);
  Ok(derive(
    &summaries,
    &delta_days,
    baseline,
    delta_baseline,
    yesterday,
  ))
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::cooling_rollup::{BandSummary, PowerSummary};

  const BASELINE: f32 = 30.;
  const ROOM_BASELINE: f32 = 10.;

  fn date(day: i64) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 8, 1).unwrap() + Duration::days(day)
  }

  fn band(average: f32) -> BandSummary {
    BandSummary {
      avg: Some(average),
      max: Some(average),
      min: Some(average),
      sample_minutes: 60,
    }
  }

  fn idle(day: i64, average: f32) -> DailyCoolingSummary {
    DailyCoolingSummary {
      date: date(day),
      coverage_minutes: 600,
      idle: band(average),
      low: BandSummary::default(),
      mid: BandSummary::default(),
      high: BandSummary::default(),
      power: PowerSummary::default(),
    }
  }

  fn above_room(day: i64, average: f32) -> ThermalDeltaDailySummary {
    ThermalDeltaDailySummary {
      date: date(day),
      source: "Desk".into(),
      coverage_minutes: 600,
      idle: band(average),
      low: BandSummary::default(),
      mid: BandSummary::default(),
      high: BandSummary::default(),
    }
  }

  fn established() -> BaselineState {
    BaselineState::Established {
      idle_temperature_avg: BASELINE,
      window_start_date: date(-100),
      window_end_date: date(-94),
      sample_minutes: 420,
    }
  }

  fn no_room_baseline() -> DeltaBaselineState {
    DeltaBaselineState::Establishing {
      qualifying_days: 0,
      required_days: 7,
    }
  }

  fn room_baseline() -> DeltaBaselineState {
    DeltaBaselineState::Established {
      source: "Desk".into(),
      delta_temperature_avg: ROOM_BASELINE,
      window_start_date: date(-100),
      window_end_date: date(-94),
      sample_minutes: 420,
    }
  }

  fn without_room(days: &[DailyCoolingSummary], yesterday: i64) -> CoolingVerdict {
    derive(
      days,
      &[],
      established(),
      no_room_baseline(),
      date(yesterday),
    )
  }

  #[test]
  fn a_day_without_a_record_does_not_end_a_rise() {
    let days: Vec<_> = [0, 1, 2, 3, 6, 7]
      .map(|day| idle(day, BASELINE + 7.))
      .to_vec();
    let verdict = without_room(&days, 7);
    assert_eq!((verdict.level, verdict.days), (Level::Rise, 6));
    // Nor does yesterday before it is summarized, or a weekend away.
    let later = without_room(&days, 10);
    assert_eq!((later.level, later.days), (Level::Rise, 6));
    assert_eq!(later.recent.map(|recent| recent.end), Some(date(7)));
  }

  #[test]
  fn what_was_recorded_long_ago_says_nothing_about_now() {
    let days: Vec<_> = (0..8).map(|day| idle(day, BASELINE + 7.)).collect();
    assert_eq!(without_room(&days, 36).level, Level::Rise);
    assert_eq!(without_room(&days, 37).level, Level::NotComparable);
  }

  #[test]
  fn a_few_warm_days_are_not_a_rise() {
    let warm = |count| {
      let days: Vec<_> = (0..count).map(|day| idle(day, BASELINE + 7.)).collect();
      without_room(&days, count - 1).level
    };
    assert_eq!((warm(2), warm(3)), (Level::Steady, Level::Rise));
    let cool: Vec<_> = (0..9).map(|day| idle(day, BASELINE + 4.)).collect();
    assert_eq!(without_room(&cool, 8).level, Level::Steady);
  }

  #[test]
  fn only_the_room_temperature_shows_that_the_cooling_is_much_worse() {
    let days: Vec<_> = (0..9).map(|day| idle(day, BASELINE + 15.)).collect();
    assert_eq!(without_room(&days, 8).level, Level::Rise);

    let with_room = |rise| {
      let room: Vec<_> = (0..9)
        .map(|day| above_room(day, ROOM_BASELINE + rise))
        .collect();
      derive(&days, &room, established(), room_baseline(), date(8))
    };
    let worse = with_room(12.);
    assert_eq!((worse.level, worse.days), (Level::LargeRise, 9));
    assert_eq!(worse.reading, Reading::IdleAboveRoom);
    assert_eq!(worse.difference(), Some(12.));
    assert_eq!(with_room(7.).level, Level::Rise);
    // Hotter than ever, because the room is.
    assert_eq!(with_room(1.).level, Level::Steady);
  }

  #[test]
  fn a_new_room_sensor_does_not_hide_the_idle_temperature() {
    let days: Vec<_> = (0..9).map(|day| idle(day, BASELINE + 7.)).collect();
    let room = [above_room(8, ROOM_BASELINE)];
    let verdict = derive(&days, &room, established(), no_room_baseline(), date(8));
    assert_eq!(
      (verdict.level, verdict.reading),
      (Level::Rise, Reading::Idle)
    );
  }

  #[test]
  fn a_rise_that_comes_every_year_is_the_season() {
    let year = |last_year, winter| {
      let mut days: Vec<_> = (-364..-355).map(|day| idle(day, last_year)).collect();
      days.extend((-200..-190).map(|day| idle(day, winter)));
      days.extend((0..9).map(|day| idle(day, BASELINE + 7.)));
      without_room(&days, 8)
    };
    let same = year(BASELINE + 6., BASELINE);
    assert_eq!((same.level, same.days), (Level::Seasonal, 9));
    assert_eq!(same.difference_to_year_ago(), Some(1.));
    assert_eq!(year(BASELINE, BASELINE).level, Level::Rise);
    // It never went away, so it is not the season.
    let stayed = year(BASELINE + 6., BASELINE + 6.);
    assert_eq!(stayed.level, Level::Rise);
  }

  #[test]
  fn without_a_baseline_there_is_no_verdict() {
    let state = BaselineState::Establishing {
      qualifying_days: 3,
      required_days: 7,
    };
    let days = [idle(0, 40.)];
    let verdict = derive(&days, &[], state, no_room_baseline(), date(0));
    let expected = Level::Establishing {
      qualifying_days: 3,
      required_days: 7,
    };
    assert_eq!((verdict.level, verdict.difference()), (expected, None));
  }
}
