//! Wire DTOs for Hardware Change records and their before/after comparisons
//! (#2543). The rules live in `hardviz_persistence::hardware_change` and
//! `hardviz_persistence::hardware_change_comparison`; these types only carry
//! their answers.

use std::ops::RangeInclusive;

use chrono::NaiveDate;
use hardviz_persistence::cooling_band_comparison::{
  COOLING_AMBIENT_ADJUSTED_MINIMUM_SAMPLE_MINUTES,
  COOLING_BAND_COMPARISON_MINIMUM_SAMPLE_MINUTES,
};
use hardviz_persistence::database::dispatch::NativeOnly;
use hardviz_persistence::hardware_change::{
  HardwareChange as CoreHardwareChange, HardwareChangePart as CoreHardwareChangePart,
  HardwareChangeParts as CoreHardwareChangeParts, HardwareChangeRejection,
};
use hardviz_persistence::hardware_change_comparison::{
  ChangeAmbientReading, ChangeBandComparison, ChangeBandDeltaComparison,
  ChangeComparisonState, ChangeWindow, HARDWARE_CHANGE_COMPARISON_WINDOW_DAYS,
  HardwareChangeComparison as CoreHardwareChangeComparison,
};
use serde::{Deserialize, Serialize};
use specta::Type;

use crate::models::cooling_insight::{
  CoolingBandComparability, CoolingBandDeltaWindowSummary, CoolingBandWindowSummary,
  CoolingLoadBand,
};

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

/// One side of a before/after comparison (#2543). `dates` is null when no day was recorded on that side of the change; `recordedDays` counts the recorded days in it, at most the comparison's `windowDays`; `cutBy` is the `YYYY-MM-DD` date of the neighbouring Hardware Change that stopped the window short, or null when it is full or short for another reason.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct HardwareChangeComparisonWindow {
  pub dates: Option<HardwareChangeWindowDates>,
  pub recorded_days: u32,
  pub cut_by: Option<String>,
}

/// The first and last recorded day of a comparison window, `YYYY-MM-DD`, inclusive.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct HardwareChangeWindowDates {
  pub start_date: String,
  pub end_date: String,
}

impl From<ChangeWindow> for HardwareChangeComparisonWindow {
  fn from(window: ChangeWindow) -> Self {
    Self {
      dates: window.dates.map(|(start, end)| HardwareChangeWindowDates {
        start_date: date_text(start),
        end_date: date_text(end),
      }),
      recorded_days: window.recorded_days,
      cut_by: window.cut_by.map(date_text),
    }
  }
}

/// One band's absolute CPU temperature before and after a change. `comparability` is `tooFewSampleMinutes` when either side has fewer than the comparison's `requiredSampleMinutes`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct HardwareChangeBandComparison {
  pub band: CoolingLoadBand,
  pub before: CoolingBandWindowSummary,
  pub after: CoolingBandWindowSummary,
  pub comparability: CoolingBandComparability,
}

impl From<ChangeBandComparison> for HardwareChangeBandComparison {
  fn from(value: ChangeBandComparison) -> Self {
    Self {
      band: value.band.into(),
      before: value.before.into(),
      after: value.after.into(),
      comparability: value.comparability.into(),
    }
  }
}

/// One band's Thermal Delta before and after a change, both sides from the same ambient source.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct HardwareChangeBandDeltaComparison {
  pub band: CoolingLoadBand,
  pub before: CoolingBandDeltaWindowSummary,
  pub after: CoolingBandDeltaWindowSummary,
  pub comparability: CoolingBandComparability,
}

impl From<ChangeBandDeltaComparison> for HardwareChangeBandDeltaComparison {
  fn from(value: ChangeBandDeltaComparison) -> Self {
    Self {
      band: value.band.into(),
      before: value.before.into(),
      after: value.after.into(),
      comparability: value.comparability.into(),
    }
  }
}

/// What the ambient sensor adds to one comparison: `noAmbientReading` when neither window paired an ambient minute; `sameSource` when one source dominates both windows, with its per-band Thermal Delta and Core's paired-minute minimum; `sourceDiffers` when the windows are dominated by different sources or only one has any, naming each side's source (null for none) and comparing no Thermal Delta.
#[derive(Debug, Clone, PartialEq, Serialize, Type)]
#[serde(
  tag = "kind",
  rename_all = "camelCase",
  rename_all_fields = "camelCase"
)]
pub enum HardwareChangeAmbientReading {
  NoAmbientReading,
  SameSource {
    source: String,
    bands: Vec<HardwareChangeBandDeltaComparison>,
    required_sample_minutes: u32,
  },
  SourceDiffers {
    before: Option<String>,
    after: Option<String>,
  },
}

impl From<ChangeAmbientReading> for HardwareChangeAmbientReading {
  fn from(value: ChangeAmbientReading) -> Self {
    match value {
      ChangeAmbientReading::NoAmbientReading => Self::NoAmbientReading,
      ChangeAmbientReading::SameSource { source, bands } => Self::SameSource {
        source,
        bands: bands.into_iter().map(Into::into).collect(),
        required_sample_minutes: COOLING_AMBIENT_ADJUSTED_MINIMUM_SAMPLE_MINUTES,
      },
      ChangeAmbientReading::SourceDiffers { before, after } => {
        Self::SourceDiffers { before, after }
      }
    }
  }
}

/// Whether a comparison has its numbers yet: `evidenceExpired` when the day after the change is older than the oldest day the daily rollup keeps, so its first days after the change may be gone and nothing is compared; `collecting` while the after window is still filling (no delta exists; the after window's `recordedDays` against `windowDays` is the progress); `compared` once both windows are final.
#[derive(Debug, Clone, PartialEq, Serialize, Type)]
#[serde(
  tag = "status",
  rename_all = "camelCase",
  rename_all_fields = "camelCase"
)]
pub enum HardwareChangeComparisonState {
  EvidenceExpired,
  Collecting {
    before: HardwareChangeComparisonWindow,
    after: HardwareChangeComparisonWindow,
  },
  Compared {
    before: HardwareChangeComparisonWindow,
    after: HardwareChangeComparisonWindow,
    bands: Vec<HardwareChangeBandComparison>,
    required_sample_minutes: u32,
    ambient: HardwareChangeAmbientReading,
  },
}

impl From<ChangeComparisonState> for HardwareChangeComparisonState {
  fn from(value: ChangeComparisonState) -> Self {
    match value {
      ChangeComparisonState::EvidenceExpired => Self::EvidenceExpired,
      ChangeComparisonState::Collecting { before, after } => Self::Collecting {
        before: before.into(),
        after: after.into(),
      },
      ChangeComparisonState::Compared {
        before,
        after,
        bands,
        ambient,
      } => Self::Compared {
        before: before.into(),
        after: after.into(),
        bands: bands.into_iter().map(Into::into).collect(),
        required_sample_minutes: COOLING_BAND_COMPARISON_MINIMUM_SAMPLE_MINUTES,
        ambient: ambient.into(),
      },
    }
  }
}

/// The before/after comparison of the Hardware Change on `changeDate` (`YYYY-MM-DD`), which belongs to neither window. `windowDays` is the length of a full window in recorded days.
#[derive(Debug, Clone, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct HardwareChangeComparison {
  pub change_date: String,
  pub window_days: u32,
  pub state: HardwareChangeComparisonState,
}

impl From<CoreHardwareChangeComparison> for HardwareChangeComparison {
  fn from(value: CoreHardwareChangeComparison) -> Self {
    Self {
      change_date: date_text(value.change_date),
      window_days: HARDWARE_CHANGE_COMPARISON_WINDOW_DAYS,
      state: value.state.into(),
    }
  }
}

/// Every Hardware Change's before/after comparison, oldest change first, or `needsNativeDatabase` while the native database is not in use (ADR 0030).
#[derive(Debug, Clone, PartialEq, Serialize, Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum HardwareChangeComparisons {
  Available {
    comparisons: Vec<HardwareChangeComparison>,
  },
  NeedsNativeDatabase,
}

impl From<NativeOnly<Vec<CoreHardwareChangeComparison>>> for HardwareChangeComparisons {
  fn from(value: NativeOnly<Vec<CoreHardwareChangeComparison>>) -> Self {
    match value {
      NativeOnly::Available(comparisons) => Self::Available {
        comparisons: comparisons.into_iter().map(Into::into).collect(),
      },
      NativeOnly::NeedsNativeDatabase => Self::NeedsNativeDatabase,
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
  mod comparison {
    use hardviz_persistence::cooling_band_comparison::{
      BandComparability, BandDeltaWindowSummary, BandWindowSummary,
    };
    use hardviz_persistence::cooling_rollup::CpuLoadBand;
    use serde_json::json;

    use super::*;

    fn day(text: &str) -> NaiveDate {
      text.parse().unwrap()
    }

    fn core_bands() -> Box<[ChangeBandComparison; 4]> {
      Box::new(
        [
          CpuLoadBand::Idle,
          CpuLoadBand::Low,
          CpuLoadBand::Mid,
          CpuLoadBand::High,
        ]
        .map(|band| ChangeBandComparison {
          band,
          before: BandWindowSummary {
            temperature_avg: Some(40.0),
            sample_minutes: 210,
          },
          after: BandWindowSummary {
            temperature_avg: Some(35.0),
            sample_minutes: 210,
          },
          comparability: BandComparability::Comparable,
        }),
      )
    }

    #[test]
    fn a_collecting_comparison_carries_its_windows_and_no_bands() {
      let collecting = CoreHardwareChangeComparison {
        change_date: day("2026-10-24"),
        state: ChangeComparisonState::Collecting {
          before: ChangeWindow {
            dates: Some((day("2026-10-21"), day("2026-10-23"))),
            recorded_days: 3,
            cut_by: Some(day("2026-10-20")),
          },
          after: ChangeWindow {
            dates: None,
            recorded_days: 0,
            cut_by: None,
          },
        },
      };
      let expired = CoreHardwareChangeComparison {
        change_date: day("2025-09-01"),
        state: ChangeComparisonState::EvidenceExpired,
      };

      let wire =
        HardwareChangeComparisons::from(NativeOnly::Available(vec![expired, collecting]));

      assert_eq!(
        serde_json::to_value(&wire).unwrap(),
        json!({
          "kind": "available",
          "comparisons": [
            {
              "changeDate": "2025-09-01",
              "windowDays": HARDWARE_CHANGE_COMPARISON_WINDOW_DAYS,
              "state": { "status": "evidenceExpired" },
            },
            {
              "changeDate": "2026-10-24",
              "windowDays": HARDWARE_CHANGE_COMPARISON_WINDOW_DAYS,
              "state": {
                "status": "collecting",
                "before": {
                  "dates": { "startDate": "2026-10-21", "endDate": "2026-10-23" },
                  "recordedDays": 3,
                  "cutBy": "2026-10-20",
                },
                "after": { "dates": null, "recordedDays": 0, "cutBy": null },
              },
            },
          ],
        })
      );
    }

    #[test]
    fn a_compared_comparison_carries_core_minimums_and_the_ambient_reading() {
      let ambient = ChangeAmbientReading::SameSource {
        source: "Room".to_owned(),
        bands: Box::new(
          [
            CpuLoadBand::Idle,
            CpuLoadBand::Low,
            CpuLoadBand::Mid,
            CpuLoadBand::High,
          ]
          .map(|band| ChangeBandDeltaComparison {
            band,
            before: BandDeltaWindowSummary {
              delta_avg: Some(15.0),
              sample_minutes: 210,
            },
            after: BandDeltaWindowSummary::default(),
            comparability: BandComparability::TooFewSampleMinutes,
          }),
        ),
      };

      let full = ChangeWindow {
        dates: Some((day("2026-10-25"), day("2026-10-31"))),
        recorded_days: HARDWARE_CHANGE_COMPARISON_WINDOW_DAYS,
        cut_by: None,
      };
      let wire = HardwareChangeComparisonState::from(ChangeComparisonState::Compared {
        before: full,
        after: full,
        bands: core_bands(),
        ambient,
      });

      let HardwareChangeComparisonState::Compared {
        after,
        bands,
        required_sample_minutes,
        ambient,
        ..
      } = wire
      else {
        panic!("expected a compared state");
      };
      assert_eq!(after, HardwareChangeComparisonWindow::from(full));
      assert_eq!(bands.len(), 4);
      assert_eq!(bands[0].band, CoolingLoadBand::Idle);
      assert_eq!(bands[0].after.temperature_avg, Some(35.0));
      assert_eq!(
        required_sample_minutes,
        COOLING_BAND_COMPARISON_MINIMUM_SAMPLE_MINUTES
      );
      let HardwareChangeAmbientReading::SameSource {
        source,
        bands,
        required_sample_minutes,
      } = ambient
      else {
        panic!("expected a same-source reading");
      };
      assert_eq!(source, "Room");
      assert_eq!(bands[3].band, CoolingLoadBand::High);
      assert_eq!(
        bands[3].comparability,
        CoolingBandComparability::TooFewSampleMinutes
      );
      assert_eq!(
        required_sample_minutes,
        COOLING_AMBIENT_ADJUSTED_MINIMUM_SAMPLE_MINUTES
      );
    }

    #[test]
    fn differing_sources_and_no_native_database_cross_as_their_own_answers() {
      assert_eq!(
        serde_json::to_value(HardwareChangeAmbientReading::from(
          ChangeAmbientReading::SourceDiffers {
            before: None,
            after: Some("Room".to_owned()),
          }
        ))
        .unwrap(),
        json!({ "kind": "sourceDiffers", "before": null, "after": "Room" })
      );
      assert_eq!(
        serde_json::to_value(HardwareChangeComparisons::from(
          NativeOnly::NeedsNativeDatabase
        ))
        .unwrap(),
        json!({ "kind": "needsNativeDatabase" })
      );
    }
  }
}
