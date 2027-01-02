//! `cooling_insight`: the verdict of the application's Cooling tab, so that an AI
//! client repeats it with its limits instead of making up its own.

use chrono::NaiveDate;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CoolingInsight {
  pub result: CoolingResult,
  /// False when the user turned recording off. Then nothing newer is recorded.
  pub recording: bool,
  /// The last hardware change, such as new thermal paste, that the user recorded.
  /// Nothing from before it is compared. Null when none is recorded.
  pub hardware_changed_on: Option<NaiveDate>,
}

/// Only `compared` has a verdict. The others say why there is none, and do not
/// mean that the cooling is fine.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[schemars(inline)]
pub enum CoolingResult {
  Compared(CoolingComparison),
  /// There is no baseline yet. It needs days with enough idle time.
  CollectingBaseline {
    qualifying_days: u32,
    required_days: u32,
  },
  /// There is a baseline, but too little idle time was recorded lately.
  TooLittleRecentData {
    baseline: CoolingWindow,
  },
  /// The records have no CPU temperature.
  NoCpuTemperature,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct CoolingComparison {
  pub verdict: CoolingVerdict,
  /// What the temperatures here are.
  pub reading: CoolingReading,
  /// The first days with enough records, which the recent days are compared with.
  pub baseline: CoolingWindow,
  pub recent: CoolingWindow,
  /// How far `recent` is above `baseline`, in degrees Celsius. Negative when it
  /// is below.
  pub difference_celsius: f64,
  /// The same weeks a year ago. Null without records from then.
  pub year_ago: Option<CoolingWindow>,
  /// How many recorded days in a row were above the baseline by what the
  /// verdict needs. Zero when it is `steady`.
  pub days_above_baseline: u32,
  /// What the verdict cannot rule out. Mention it together with the verdict.
  pub limits: Vec<CoolingLimit>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(inline)]
pub enum CoolingVerdict {
  /// Not above the baseline by 5 degrees for 3 recorded days in a row.
  Steady,
  /// Above the baseline, but not above the same weeks a year ago.
  Seasonal,
  /// At least 5 degrees above the baseline. The cooling may have become worse.
  Rise,
  /// At least 10 degrees above the baseline, compared with the room. The cooling
  /// has become much worse.
  LargeRise,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(inline)]
pub enum CoolingReading {
  /// The CPU temperature while the CPU is idle.
  IdleTemperature,
  /// How far the idle CPU temperature is above the room temperature.
  IdleAboveRoom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(inline)]
pub enum CoolingLimit {
  /// No room temperature was compared, so a warmer room can be the reason for a
  /// rise and a colder one can hide it. A large rise is never reported then.
  RoomTemperatureUnknown,
  /// Neither a room temperature nor records from a year ago were there to
  /// compare with, so the season can be the reason.
  NoRecordsFromAYearAgo,
}

/// The mean over some days, both included, in the PC's time zone.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct CoolingWindow {
  pub first_day: NaiveDate,
  pub last_day: NaiveDate,
  pub average_celsius: f64,
}
