//! Wire DTOs for Hardware Change records (#2543). The rules live in
//! `hardviz_persistence::hardware_change`; these types only carry its answers.

use std::ops::RangeInclusive;

use chrono::NaiveDate;
use hardviz_persistence::database::dispatch::NativeOnly;
use hardviz_persistence::hardware_change::{
  HardwareChange as CoreHardwareChange, HardwareChangePart as CoreHardwareChangePart,
  HardwareChangeParts as CoreHardwareChangeParts, HardwareChangeRejection,
};
use serde::{Deserialize, Serialize};
use specta::Type;

/// A part of the machine a Hardware Change can name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum HardwareChangePart {
  Cpu,
  Motherboard,
  Cooler,
  ThermalPaste,
  Fan,
  Case,
  Other,
}

impl From<CoreHardwareChangePart> for HardwareChangePart {
  fn from(part: CoreHardwareChangePart) -> Self {
    match part {
      CoreHardwareChangePart::Cpu => Self::Cpu,
      CoreHardwareChangePart::Motherboard => Self::Motherboard,
      CoreHardwareChangePart::Cooler => Self::Cooler,
      CoreHardwareChangePart::ThermalPaste => Self::ThermalPaste,
      CoreHardwareChangePart::Fan => Self::Fan,
      CoreHardwareChangePart::Case => Self::Case,
      CoreHardwareChangePart::Other => Self::Other,
    }
  }
}

impl From<HardwareChangePart> for CoreHardwareChangePart {
  fn from(part: HardwareChangePart) -> Self {
    match part {
      HardwareChangePart::Cpu => Self::Cpu,
      HardwareChangePart::Motherboard => Self::Motherboard,
      HardwareChangePart::Cooler => Self::Cooler,
      HardwareChangePart::ThermalPaste => Self::ThermalPaste,
      HardwareChangePart::Fan => Self::Fan,
      HardwareChangePart::Case => Self::Case,
      HardwareChangePart::Other => Self::Other,
    }
  }
}

/// One Hardware Change: the local date as `YYYY-MM-DD`, the changed parts in display order (at least one), and the user's note, or null when they wrote none.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct HardwareChange {
  pub date: String,
  pub parts: Vec<HardwareChangePart>,
  pub note: Option<String>,
}

impl From<CoreHardwareChange> for HardwareChange {
  fn from(change: CoreHardwareChange) -> Self {
    Self {
      date: date_text(change.date),
      parts: change.parts.iter().map(Into::into).collect(),
      note: change.note,
    }
  }
}

impl TryFrom<HardwareChange> for CoreHardwareChange {
  type Error = String;

  fn try_from(change: HardwareChange) -> Result<Self, String> {
    let parts = CoreHardwareChangeParts::new(change.parts.into_iter().map(Into::into))
      .ok_or_else(|| "a Hardware Change names at least one part".to_owned())?;
    Ok(Self::new(parse_date(&change.date)?, parts, change.note))
  }
}

/// Cooling Insight's Hardware Changes. `earliestDate` and `latestDate` bound the dates a change can be recorded for (today is the latest). Hardware Changes exist only on the native database (ADR 0030), so `needsNativeDatabase` is its own answer, distinct from having no records and from a read failure.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum HardwareChanges {
  #[serde(rename_all = "camelCase")]
  Available {
    earliest_date: String,
    latest_date: String,
    changes: Vec<HardwareChange>,
  },
  NeedsNativeDatabase,
}

impl HardwareChanges {
  pub fn new(
    changes: NativeOnly<Vec<CoreHardwareChange>>,
    recordable: RangeInclusive<NaiveDate>,
  ) -> Self {
    match changes {
      NativeOnly::Available(changes) => Self::Available {
        earliest_date: date_text(*recordable.start()),
        latest_date: date_text(*recordable.end()),
        changes: changes.into_iter().map(Into::into).collect(),
      },
      NativeOnly::NeedsNativeDatabase => Self::NeedsNativeDatabase,
    }
  }
}

/// What a Hardware Change write did. Every answer but `saved` is a rule the user can act on: `dateOutOfRange` (before the oldest kept cooling day or after today), `dateTaken` (an edit onto another record's date), `notFound` (the record is gone), or `needsNativeDatabase`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum HardwareChangeWriteOutcome {
  Saved,
  DateOutOfRange,
  DateTaken,
  NotFound,
  NeedsNativeDatabase,
}

impl From<NativeOnly<()>> for HardwareChangeWriteOutcome {
  fn from(write: NativeOnly<()>) -> Self {
    match write {
      NativeOnly::Available(()) => Self::Saved,
      NativeOnly::NeedsNativeDatabase => Self::NeedsNativeDatabase,
    }
  }
}

impl From<HardwareChangeRejection> for HardwareChangeWriteOutcome {
  fn from(rejection: HardwareChangeRejection) -> Self {
    match rejection {
      HardwareChangeRejection::DateOutOfRange => Self::DateOutOfRange,
      HardwareChangeRejection::DateTaken => Self::DateTaken,
      HardwareChangeRejection::NotFound => Self::NotFound,
    }
  }
}

fn date_text(date: NaiveDate) -> String {
  date.format("%Y-%m-%d").to_string()
}

/// A `YYYY-MM-DD` local date.
pub fn parse_date(text: &str) -> Result<NaiveDate, String> {
  NaiveDate::parse_from_str(text, "%Y-%m-%d")
    .map_err(|_| format!("not a YYYY-MM-DD date: {text}"))
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_change_crosses_the_wire_in_display_order() {
    let wire = HardwareChange {
      date: "2026-10-24".to_owned(),
      parts: vec![HardwareChangePart::Fan, HardwareChangePart::Cooler],
      note: Some(" new AIO ".to_owned()),
    };

    let core = CoreHardwareChange::try_from(wire).unwrap();

    assert_eq!(
      HardwareChange::from(core),
      HardwareChange {
        date: "2026-10-24".to_owned(),
        parts: vec![HardwareChangePart::Cooler, HardwareChangePart::Fan],
        note: Some("new AIO".to_owned()),
      }
    );
  }

  #[test]
  fn a_change_without_parts_or_with_a_malformed_date_is_refused() {
    let no_parts = HardwareChange {
      date: "2026-10-24".to_owned(),
      parts: Vec::new(),
      note: None,
    };
    let bad_date = HardwareChange {
      date: "10/24/2026".to_owned(),
      parts: vec![HardwareChangePart::Case],
      note: None,
    };

    assert!(CoreHardwareChange::try_from(no_parts).is_err());
    assert!(CoreHardwareChange::try_from(bad_date).is_err());
  }

  #[test]
  fn every_part_maps_to_core_and_back() {
    for part in CoreHardwareChangePart::ALL {
      assert_eq!(
        CoreHardwareChangePart::from(HardwareChangePart::from(part)),
        part
      );
    }
  }

  #[test]
  fn the_list_carries_the_recordable_range() {
    let today: NaiveDate = "2026-12-06".parse().unwrap();
    let earliest: NaiveDate = "2025-11-01".parse().unwrap();

    assert_eq!(
      HardwareChanges::new(NativeOnly::Available(Vec::new()), earliest..=today),
      HardwareChanges::Available {
        earliest_date: "2025-11-01".to_owned(),
        latest_date: "2026-12-06".to_owned(),
        changes: Vec::new(),
      }
    );
    assert_eq!(
      HardwareChanges::new(NativeOnly::NeedsNativeDatabase, earliest..=today),
      HardwareChanges::NeedsNativeDatabase
    );
  }
}
