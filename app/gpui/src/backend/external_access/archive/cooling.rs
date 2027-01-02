//! The verdict of the Cooling tab, as other programs get it. Of a Hardware Change only
//! the date is answered, never the note of the user.

use hardviz_mcp::query::{
  CoolingComparison, CoolingInsight, CoolingLimit, CoolingReading, CoolingResult,
  CoolingVerdict, CoolingWindow, QueryError,
};
use hardviz_persistence::cooling_verdict::{self, Level, Reading, Window};

use super::{Archive, processes::rounded, unavailable};
use crate::backend::database::{CoolingAnswer, cooling_answer};

impl Archive {
  pub async fn cooling_insight(&self) -> Result<CoolingInsight, QueryError> {
    if !self.is_open {
      return Err(QueryError::HistoryUnavailable);
    }
    let _turn = self.turn.lock().await;
    let answer = cooling_answer().await.map_err(unavailable)?;
    Ok(CoolingInsight {
      result: result(&answer)?,
      recording: self.is_recording(),
      hardware_changed_on: answer.changes.last().map(|change| change.date),
    })
  }
}

fn result(answer: &CoolingAnswer) -> Result<CoolingResult, QueryError> {
  let verdict = &answer.verdict;
  let level = match verdict.level {
    Level::Establishing { .. } if answer.has_no_temperature => {
      return Ok(CoolingResult::NoCpuTemperature);
    }
    Level::Establishing {
      qualifying_days,
      required_days,
    } => {
      return Ok(CoolingResult::CollectingBaseline {
        qualifying_days,
        required_days,
      });
    }
    Level::NotComparable => {
      let baseline = verdict.baseline.ok_or(QueryError::Internal)?;
      return Ok(CoolingResult::TooLittleRecentData {
        baseline: window(baseline),
      });
    }
    Level::Steady => CoolingVerdict::Steady,
    Level::Seasonal => CoolingVerdict::Seasonal,
    Level::Rise => CoolingVerdict::Rise,
    Level::LargeRise => CoolingVerdict::LargeRise,
  };
  compared(level, verdict).ok_or(QueryError::Internal)
}

/// `None` never happens: a verdict has both windows.
fn compared(
  level: CoolingVerdict,
  verdict: &cooling_verdict::CoolingVerdict,
) -> Option<CoolingResult> {
  let (reading, room) = match verdict.reading {
    Reading::Idle => (
      CoolingReading::IdleTemperature,
      Some(CoolingLimit::RoomTemperatureUnknown),
    ),
    Reading::IdleAboveRoom => (CoolingReading::IdleAboveRoom, None),
  };
  let season = verdict.year_ago.is_none();
  let season = season.then_some(CoolingLimit::NoRecordsFromAYearAgo);
  Some(CoolingResult::Compared(CoolingComparison {
    verdict: level,
    reading,
    baseline: window(verdict.baseline?),
    recent: window(verdict.recent?),
    difference_celsius: rounded(verdict.difference()?.into()),
    year_ago: verdict.year_ago.map(window),
    days_above_baseline: verdict.days,
    limits: room.into_iter().chain(season).collect(),
  }))
}

fn window(window: Window) -> CoolingWindow {
  CoolingWindow {
    first_day: window.start,
    last_day: window.end,
    average_celsius: rounded(window.average.into()),
  }
}

#[cfg(test)]
pub mod tests {
  use hardviz_persistence::hardware_change::{
    self, HardwareChange, HardwareChangePart, HardwareChangeParts,
  };

  use super::*;
  use crate::backend::demo;

  fn answer(level: Level, reading: Reading) -> CoolingAnswer {
    let mut verdict = demo::cooling().verdict;
    verdict.level = level;
    verdict.reading = reading;
    CoolingAnswer {
      verdict,
      has_no_temperature: false,
      changes: Vec::new(),
    }
  }

  #[test]
  fn a_verdict_comes_with_what_it_cannot_rule_out() {
    let mut rise = answer(Level::Rise, Reading::Idle);
    rise.verdict.days = 4;
    rise.verdict.year_ago = None;
    let core = rise.verdict;
    let Ok(CoolingResult::Compared(compared)) = result(&rise) else {
      panic!("it is a verdict");
    };
    assert_eq!(compared.verdict, CoolingVerdict::Rise);
    assert_eq!(compared.reading, CoolingReading::IdleTemperature);
    assert_eq!(compared.days_above_baseline, 4);
    assert_eq!(compared.baseline, window(core.baseline.unwrap()));
    assert_eq!(compared.recent, window(core.recent.unwrap()));
    assert_eq!(
      compared.difference_celsius,
      rounded(core.difference().unwrap().into())
    );
    assert_eq!(
      compared.limits,
      [
        CoolingLimit::RoomTemperatureUnknown,
        CoolingLimit::NoRecordsFromAYearAgo
      ]
    );

    let mut large = answer(Level::LargeRise, Reading::IdleAboveRoom);
    large.verdict.year_ago = large.verdict.baseline;
    let Ok(CoolingResult::Compared(compared)) = result(&large) else {
      panic!("it is a verdict");
    };
    assert_eq!(compared.verdict, CoolingVerdict::LargeRise);
    assert_eq!(compared.reading, CoolingReading::IdleAboveRoom);
    assert!(compared.year_ago.is_some() && compared.limits.is_empty());
  }

  #[test]
  fn too_little_data_is_no_verdict() {
    let level = Level::Establishing {
      qualifying_days: 3,
      required_days: 14,
    };
    let mut early = answer(level, Reading::Idle);
    assert_eq!(
      result(&early),
      Ok(CoolingResult::CollectingBaseline {
        qualifying_days: 3,
        required_days: 14,
      })
    );
    early.has_no_temperature = true;
    assert_eq!(result(&early), Ok(CoolingResult::NoCpuTemperature));

    let idle_less = answer(Level::NotComparable, Reading::Idle);
    let baseline = window(idle_less.verdict.baseline.unwrap());
    assert_eq!(
      result(&idle_less),
      Ok(CoolingResult::TooLittleRecentData { baseline })
    );
  }

  /// Needs an open database without any day of cooling records.
  pub async fn a_hardware_change_has_only_its_date(archive: &Archive) {
    let before = archive.cooling_insight().await.unwrap();
    assert!(matches!(
      before.result,
      CoolingResult::CollectingBaseline {
        qualifying_days: 0,
        ..
      }
    ));
    assert_eq!(before.hardware_changed_on, None);

    let parts = HardwareChangeParts::new([HardwareChangePart::Cooler]).unwrap();
    let today = crate::clock::local_now().date_naive();
    let note = Some("private".to_owned());
    let change = HardwareChange::new(today, parts, note);
    hardware_change::record(change).await.unwrap();
    let after = archive.cooling_insight().await.unwrap();
    assert_eq!(after.hardware_changed_on, Some(today));
    assert!(!format!("{after:?}").contains("private"));
  }

  #[tokio::test]
  async fn without_a_database_it_is_unavailable_and_not_steady() {
    let answer = Archive::new(false).cooling_insight().await;
    assert_eq!(answer, Err(QueryError::HistoryUnavailable));
  }
}
