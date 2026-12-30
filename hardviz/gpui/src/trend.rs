//! Where a value that was recorded once per day is heading.

use chrono::NaiveDate;

/// How far a chart reaches past now for the line, as a share of its period.
pub const HORIZON: f64 = 0.25;
/// With fewer days a line would say more than is known.
const FEWEST_DAYS: usize = 14;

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
