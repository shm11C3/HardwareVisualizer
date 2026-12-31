//! The day of a Hardware Change, divided at the time of the change (ADR 0034).
//!
//! A daily rollup row covers a whole local day, so the row of a change day mixes
//! both configurations. When the time of the change is known, the two parts of
//! the day are folded from the archived minutes on every read, by the same fold
//! that writes the rows ([`crate::cooling_rollup::fold_day`]). Nothing is stored
//! for them: correcting the time needs no repair, and the row of the whole day
//! stays what the timeline shows. In exchange the retention cleanup keeps the
//! minutes of every change day ([`minutes_to_keep`]).
//!
//! A change day whose minutes had already expired when it was recorded has two
//! empty parts, so it counts for neither configuration, as a day without a time.

use chrono::{DateTime, Local, NaiveDate, NaiveDateTime, TimeDelta, TimeZone, Utc};

use crate::cooling_rollup::{
  DayRollup, fold_day, local_day_utc_bounds, local_naive_to_utc,
};
use crate::database::dispatch::DispatchError;
use crate::hardware_change::HardwareChange;

/// What was recorded on one change day, before and after the change.
#[derive(Debug, Clone, Default)]
pub struct ChangeDay {
  pub date: NaiveDate,
  pub before: DayRollup,
  pub after: DayRollup,
}

impl ChangeDay {
  /// `None` when the time of the change is not known.
  pub(crate) async fn load(
    change: &HardwareChange,
  ) -> Result<Option<Self>, DispatchError> {
    let Some(moment) = moment_utc(change) else {
      return Ok(None);
    };
    let (start, _) = local_day_utc_bounds(change.date);
    Ok(Some(Self {
      date: change.date,
      before: fold_day(change.date, start, moment).await?,
      after: load_after(change).await?,
    }))
  }
}

/// The part of the change day that belongs to the new configuration. It is empty
/// without a time, and until the day is over: a day is summarized when it is
/// complete.
pub(crate) async fn load_after(
  change: &HardwareChange,
) -> Result<DayRollup, DispatchError> {
  match moment_utc(change) {
    Some(moment) if change.date < Local::now().date_naive() => {
      let (_, end) = local_day_utc_bounds(change.date);
      fold_day(change.date, moment, end).await
    }
    _ => Ok(DayRollup::default()),
  }
}

fn moment_utc(change: &HardwareChange) -> Option<DateTime<Utc>> {
  let (start, end) = local_day_utc_bounds(change.date);
  Some(to_utc(change.moment()?, &Local).clamp(start, end))
}

/// A time that the clock skipped, because it was put forward by an hour, is the
/// instant it would have been without that.
fn to_utc<Tz: TimeZone>(moment: NaiveDateTime, zone: &Tz) -> DateTime<Utc> {
  let is_skipped = zone.from_local_datetime(&moment).earliest().is_none();
  let shift = TimeDelta::hours(is_skipped.into());
  local_naive_to_utc(moment + shift, zone)
}

/// The archived minutes that outlive the Retention Period: those of every change
/// day, also of one without a time, which the user can still add.
pub(crate) fn minutes_to_keep(
  change_dates: &[NaiveDate],
) -> Vec<(DateTime<Utc>, DateTime<Utc>)> {
  change_dates
    .iter()
    .map(|date| local_day_utc_bounds(*date))
    .collect()
}

#[cfg(test)]
mod tests {
  use chrono::{FixedOffset, LocalResult};

  use super::*;

  /// The clock of New York, put forward from 02:00 to 03:00 on 2026-03-08.
  #[derive(Clone)]
  struct NewYork;

  impl NewYork {
    fn offset(hours: i32) -> FixedOffset {
      FixedOffset::west_opt(hours * 3_600).unwrap()
    }
  }

  impl TimeZone for NewYork {
    type Offset = FixedOffset;

    fn from_offset(_: &FixedOffset) -> Self {
      Self
    }

    fn offset_from_local_date(&self, date: &NaiveDate) -> LocalResult<FixedOffset> {
      self.offset_from_local_datetime(&date.and_time(Default::default()))
    }

    fn offset_from_local_datetime(
      &self,
      local: &NaiveDateTime,
    ) -> LocalResult<FixedOffset> {
      if *local < time("02:00") {
        LocalResult::Single(Self::offset(5))
      } else if *local < time("03:00") {
        LocalResult::None
      } else {
        LocalResult::Single(Self::offset(4))
      }
    }

    fn offset_from_utc_date(&self, date: &NaiveDate) -> FixedOffset {
      self.offset_from_utc_datetime(&date.and_time(Default::default()))
    }

    fn offset_from_utc_datetime(&self, utc: &NaiveDateTime) -> FixedOffset {
      Self::offset(if *utc < time("07:00") { 5 } else { 4 })
    }
  }

  fn time(text: &str) -> NaiveDateTime {
    format!("2026-03-08T{text}:00").parse().unwrap()
  }

  #[test]
  fn a_time_that_the_clock_skipped_divides_the_day_where_it_was_put_forward() {
    for (local, utc) in [("01:59", "06:59"), ("02:30", "07:30"), ("03:30", "07:30")] {
      assert_eq!(
        to_utc(time(local), &NewYork),
        time(utc).and_utc(),
        "{local}"
      );
    }
  }
}
