//! What this PC says it is made of, compared with the last time it was asked, so
//! that a Hardware Change the user forgot to record can be suggested.
//!
//! A suggestion is never a [`HardwareChange`]: only the user makes one, because a
//! record starts the baselines over (ADR 0034). The suggestion waits until the
//! user records the change or says that there was none.
//!
//! Identity contract: a part is compared with itself only, by the name its one
//! source reports. The CPU is the processor brand string, the same on every OS,
//! and the motherboard is the manufacturer and product of the baseboard on
//! Windows and the model name on macOS; Linux reports none. An identical part
//! that was replaced keeps its name and is not noticed. A part that could not be
//! read must be left out by the caller: a missing answer is not another part.

use chrono::NaiveDateTime;

use crate::database::dispatch::{self, DispatchError, NativeOnly};
use crate::hardware_change::{self, HardwareChange, HardwareChangePart};

/// One part and the name it reports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReportedPart {
  pub part: HardwareChangePart,
  pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReplacedPart {
  pub part: HardwareChangePart,
  pub before: String,
  pub after: String,
}

/// Parts that were different when the application started than the time before.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetectedChange {
  /// The local time of that start, to the minute. Nothing was recorded between
  /// the last run with the old parts and this one, so it divides the records
  /// exactly, whenever the parts were replaced.
  pub moment: NaiveDateTime,
  pub parts: Vec<ReplacedPart>,
}

impl DetectedChange {
  /// The user recorded it on that day, without the suggestion.
  fn is_recorded_in(&self, changes: &[HardwareChange]) -> bool {
    let on_that_day = changes
      .iter()
      .find(|change| change.date == self.moment.date());
    on_that_day.is_some_and(|change| {
      let mut parts = self.parts.iter();
      parts.all(|replaced| change.parts.iter().any(|part| part == replaced.part))
    })
  }
}

/// Compares the parts with what they were the last time. The first time there is
/// nothing to compare with.
///
/// A change that was recorded by hand is settled first. Otherwise a later return
/// to the former part, a change of its own, would only withdraw it.
pub async fn observe(
  parts: Vec<ReportedPart>,
  now: NaiveDateTime,
) -> Result<NativeOnly<()>, DispatchError> {
  if let NativeOnly::Available(changes) = hardware_change::list().await?
    && let NativeOnly::Available(detected) = dispatch::detected_hardware::list().await?
  {
    for change in detected.iter().filter(|c| c.is_recorded_in(&changes)) {
      dismiss(change.moment).await?;
    }
  }
  dispatch::detected_hardware::observe(parts, now).await
}

/// The changes the user has neither recorded nor dismissed, oldest first.
pub async fn detected_changes() -> Result<NativeOnly<Vec<DetectedChange>>, DispatchError>
{
  let NativeOnly::Available(changes) = hardware_change::list().await? else {
    return Ok(NativeOnly::NeedsNativeDatabase);
  };
  let detected = dispatch::detected_hardware::list().await?;
  Ok(match detected {
    NativeOnly::Available(mut detected) => {
      detected.retain(|change| !change.is_recorded_in(&changes));
      NativeOnly::Available(detected)
    }
    NativeOnly::NeedsNativeDatabase => NativeOnly::NeedsNativeDatabase,
  })
}

/// Stops suggesting the change that was detected at `moment`.
pub async fn dismiss(moment: NaiveDateTime) -> Result<NativeOnly<()>, DispatchError> {
  dispatch::detected_hardware::dismiss(moment).await
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::hardware_change::HardwareChangeParts;
  use HardwareChangePart::*;

  #[test]
  fn a_change_recorded_by_hand_is_not_suggested() {
    let replaced = |part| ReplacedPart {
      part,
      before: "old".to_owned(),
      after: "new".to_owned(),
    };
    let detected = DetectedChange {
      moment: "2026-12-06T18:20:00".parse().unwrap(),
      parts: vec![replaced(Cpu), replaced(Motherboard)],
    };
    let recorded = |date: &str, parts: &[HardwareChangePart]| {
      let parts = HardwareChangeParts::new(parts.iter().copied()).unwrap();
      vec![HardwareChange::new(date.parse().unwrap(), parts, None)]
    };
    let all = [Cpu, Motherboard, Cooler];
    assert!(detected.is_recorded_in(&recorded("2026-12-06", &all)));
    assert!(!detected.is_recorded_in(&recorded("2026-12-06", &[Cpu])));
    assert!(!detected.is_recorded_in(&recorded("2026-12-05", &all)));
    assert!(!detected.is_recorded_in(&[]));
  }
}
