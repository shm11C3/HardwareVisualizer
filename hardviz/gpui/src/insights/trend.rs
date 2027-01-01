//! Values that are recorded once per day, and where they are heading.

use chrono::NaiveDate;

/// How far a chart reaches past now for the line, as a share of its period.
pub const HORIZON: f64 = 0.25;
/// With fewer days a line would say more than is known.
const FEWEST_DAYS: usize = 14;
const YEAR: u32 = 365;

/// How many of `days` days a chart needs. Records can be kept for centuries, which
/// would leave the few years that have some no room.
pub fn days_to_show(
  days: u32,
  oldest: impl Iterator<Item = NaiveDate>,
  today: NaiveDate,
) -> u32 {
  let recorded = oldest.min().map_or(0, |date| (today - date).num_days() + 1);
  days.clamp(1, YEAR.max(u32::try_from(recorded).unwrap_or(0)))
}

/// The growth per day, fitted by least squares. `None` when too little was
/// recorded or when nothing grew: such a line would never arrive anywhere.
pub fn growth_per_day(days: &[(NaiveDate, f64)]) -> Option<f64> {
  if days.len() < FEWEST_DAYS {
    return None;
  }
  let first = days[0].0;
  let points = days
    .iter()
    .map(|(date, value)| ((*date - first).num_days() as f64, *value));
  let count = days.len() as f64;
  let (days, values) = points
    .clone()
    .fold((0., 0.), |(days, values), (day, value)| {
      (days + day / count, values + value / count)
    });
  let (covariance, variance) =
    points.fold((0., 0.), |(covariance, variance), (day, value)| {
      (
        covariance + (day - days) * (value - values),
        variance + (day - days).powi(2),
      )
    });
  let slope = covariance / variance;
  // Not a number when every value is of the same day.
  (slope > 0.).then_some(slope)
}

/// The line from the newest point to the end of the chart, or to `limit`, and
/// whether it is the latter. `growth` is per point.
pub fn project(
  points: &[Option<f64>],
  growth: f64,
  limit: f64,
  count: usize,
) -> Option<(Vec<Option<f64>>, bool)> {
  let from = points.iter().rposition(Option::is_some)?;
  let newest = points[from].filter(|value| *value < limit)?;
  let mut line = vec![None; count];
  for (steps, point) in line[from..].iter_mut().enumerate() {
    let value = newest + growth * steps as f64;
    *point = Some(value.min(limit));
    if value >= limit {
      return Some((line, true));
    }
  }
  Some((line, false))
}

#[cfg(test)]
mod tests {
  use super::*;

  fn days(values: impl IntoIterator<Item = f64>) -> Vec<(NaiveDate, f64)> {
    let first: NaiveDate = "2026-12-01".parse().unwrap();
    (0..)
      .map(|day| first + chrono::Days::new(day))
      .zip(values)
      .collect()
  }

  #[test]
  fn a_long_retention_shows_only_the_years_with_records() {
    let today: NaiveDate = "2026-12-30".parse().unwrap();
    let shown = |days, ago: &[u64]| {
      let dates = ago.iter().map(|ago| today - chrono::Days::new(*ago));
      days_to_show(days, dates, today)
    };
    assert_eq!(shown(100_000, &[10, 799]), 800);
    assert_eq!(shown(100_000, &[10]), 365);
    assert_eq!(shown(100_000, &[]), 365);
    assert_eq!(shown(500, &[799]), 500);
    assert_eq!(shown(90, &[10]), 90);
    assert_eq!(shown(0, &[]), 1);
  }

  #[test]
  fn steady_growth_is_found() {
    let growth = growth_per_day(&days((0..20).map(|day| 5. + 2. * f64::from(day))));
    assert!((growth.unwrap() - 2.).abs() < 1e-9);
  }

  #[test]
  fn a_missing_day_does_not_bend_the_line() {
    let mut days = days((0..20).map(f64::from));
    days.remove(7);
    assert!((growth_per_day(&days).unwrap() - 1.).abs() < 1e-9);
  }

  #[test]
  fn too_few_days_and_no_growth_give_no_line() {
    assert_eq!(growth_per_day(&days((0..13).map(f64::from))), None);
    assert_eq!(growth_per_day(&days([4.; 20])), None);
    assert_eq!(growth_per_day(&days((0..20).map(|d| -f64::from(d)))), None);
    assert_eq!(growth_per_day(&[]), None);
  }
}
