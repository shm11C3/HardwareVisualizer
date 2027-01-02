//! Whether two sides of a Run Comparison differ (#3221).
//!
//! Each run gives one value, because the frames of one run resemble each other.
//! Whether the runs can be compared at all is decided in [`crate::run_comparison`],
//! and whether a difference is confirmed also depends on how the runs were recorded.

/// Runs that each side needs before there is a verdict.
pub const MIN_RUNS: usize = 4;

/// A difference within this share of the baseline does not matter. Provisional.
const MARGIN: f64 = 0.03;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Confidence {
  /// For the first series of runs.
  Percent95,
  /// For a repeated series. Each further look at the runs is another chance to find
  /// a difference that does not exist.
  Percent99,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
  Better,
  Worse,
  /// A difference that matters is ruled out.
  NoDifferenceThatMatters,
  /// The runs vary too much to tell.
  Undecided,
}

/// The change from the baseline, in the unit of the result.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Difference {
  pub baseline_mean: f64,
  pub changed_mean: f64,
  /// The confidence interval of the difference between the means.
  pub low: f64,
  pub high: f64,
  pub verdict: Verdict,
}

/// Compares the values of the runs on both sides. `None` when a side has fewer than
/// [`MIN_RUNS`].
///
/// The interval is Welch's, which does not assume that both sides vary equally.
pub fn compare(
  baseline: &[f64],
  changed: &[f64],
  higher_is_better: bool,
  confidence: Confidence,
) -> Option<Difference> {
  if baseline.len().min(changed.len()) < MIN_RUNS {
    return None;
  }
  let (baseline_mean, baseline_error) = mean_and_squared_error(baseline);
  let (changed_mean, changed_error) = mean_and_squared_error(changed);

  let squared_error = baseline_error + changed_error;
  let half_width = if squared_error > 0.0 {
    let freedom = squared_error.powi(2)
      / (baseline_error.powi(2) / (baseline.len() - 1) as f64
        + changed_error.powi(2) / (changed.len() - 1) as f64);
    t_value(freedom, confidence) * squared_error.sqrt()
  } else {
    0.0
  };
  let difference = changed_mean - baseline_mean;
  let (low, high) = (difference - half_width, difference + half_width);

  let margin = MARGIN * baseline_mean.abs();
  let verdict = if low > 0.0 || high < 0.0 {
    if (difference > 0.0) == higher_is_better {
      Verdict::Better
    } else {
      Verdict::Worse
    }
  } else if low >= -margin && high <= margin {
    Verdict::NoDifferenceThatMatters
  } else {
    Verdict::Undecided
  };
  Some(Difference {
    baseline_mean,
    changed_mean,
    low,
    high,
    verdict,
  })
}

/// The mean, and the square of its standard error.
fn mean_and_squared_error(values: &[f64]) -> (f64, f64) {
  let count = values.len() as f64;
  // Adding up the distances from one value keeps the mean of equal values exact.
  let first = values[0];
  let mean = first + values.iter().map(|value| value - first).sum::<f64>() / count;
  let squares: f64 = values.iter().map(|value| (value - mean).powi(2)).sum();
  (mean, squares / (count - 1.0) / count)
}

/// The two-sided critical value of Student's t-distribution.
///
/// Between two whole degrees of freedom and above the last one, the result is
/// slightly too large, so the interval is never too narrow.
fn t_value(freedom: f64, confidence: Confidence) -> f64 {
  /// Welch's degrees of freedom are never fewer than those of the smaller side.
  const FIRST: f64 = (MIN_RUNS - 1) as f64;
  // For 3 to 30 degrees of freedom.
  const PERCENT_95: [f64; 28] = [
    3.182, 2.776, 2.571, 2.447, 2.365, 2.306, 2.262, 2.228, 2.201, 2.179, 2.160, 2.145,
    2.131, 2.120, 2.110, 2.101, 2.093, 2.086, 2.080, 2.074, 2.069, 2.064, 2.060, 2.056,
    2.052, 2.048, 2.045, 2.042,
  ];
  const PERCENT_99: [f64; 28] = [
    5.841, 4.604, 4.032, 3.707, 3.499, 3.355, 3.250, 3.169, 3.106, 3.055, 3.012, 2.977,
    2.947, 2.921, 2.898, 2.878, 2.861, 2.845, 2.831, 2.819, 2.807, 2.797, 2.787, 2.779,
    2.771, 2.763, 2.756, 2.750,
  ];
  let values = match confidence {
    Confidence::Percent95 => PERCENT_95,
    Confidence::Percent99 => PERCENT_99,
  };
  let position = (freedom - FIRST).clamp(0.0, (values.len() - 1) as f64);
  let (below, above) = (position.floor(), position.ceil());
  let (from, to) = (values[below as usize], values[above as usize]);
  from + (to - from) * (position - below)
}

#[cfg(test)]
mod tests {
  use super::Confidence::{Percent95, Percent99};
  use super::*;

  const BASELINE: [f64; 4] = [98.0, 99.0, 101.0, 102.0];

  fn plus(values: [f64; 4], change: f64) -> [f64; 4] {
    values.map(|value| value + change)
  }

  #[track_caller]
  fn assert_interval(difference: Difference, low: f64, high: f64) {
    assert!((difference.low - low).abs() < 0.001, "{difference:?}");
    assert!((difference.high - high).abs() < 0.001, "{difference:?}");
  }

  #[test]
  fn the_interval_uses_the_variation_of_both_sides() {
    // Both sides have a variance of 10/3, so the standard error is 1.29099, with six
    // degrees of freedom.
    let changed = plus(BASELINE, 5.0);

    let found = compare(&BASELINE, &changed, true, Percent95).unwrap();
    assert_eq!((found.baseline_mean, found.changed_mean), (100.0, 105.0));
    assert_interval(found, 5.0 - 2.447 * 1.29099, 5.0 + 2.447 * 1.29099);

    let wider = compare(&BASELINE, &changed, true, Percent99).unwrap();
    assert_interval(wider, 5.0 - 3.707 * 1.29099, 5.0 + 3.707 * 1.29099);
  }

  #[test]
  fn a_side_that_does_not_vary_adds_no_certainty() {
    // Only the baseline varies: a standard error of 0.91287 with three degrees of
    // freedom. Counting both sides alike would give six and a narrower interval.
    let found = compare(&BASELINE, &[105.0; 4], true, Percent95).unwrap();

    assert_interval(found, 5.0 - 3.182 * 0.91287, 5.0 + 3.182 * 0.91287);
  }

  #[test]
  fn the_direction_of_the_result_decides_what_is_better() {
    for (change, higher_is_better, expected) in [
      (5.0, true, Verdict::Better),
      (5.0, false, Verdict::Worse),
      (-5.0, true, Verdict::Worse),
      (-5.0, false, Verdict::Better),
    ] {
      let changed = plus(BASELINE, change);
      let found = compare(&BASELINE, &changed, higher_is_better, Percent95).unwrap();

      assert_eq!(found.verdict, expected, "{change} {higher_is_better}");
    }
  }

  #[test]
  fn runs_that_vary_too_much_leave_it_undecided() {
    // The same mean, but the interval reaches beyond 3%.
    let found = compare(&BASELINE, &BASELINE, true, Percent95).unwrap();

    assert_eq!(found.verdict, Verdict::Undecided);
  }

  #[test]
  fn steady_runs_rule_out_a_difference_that_matters() {
    let steady = [99.8, 99.9, 100.1, 100.2];
    let found = compare(&steady, &plus(steady, 0.1), true, Percent95).unwrap();
    assert_eq!(found.verdict, Verdict::NoDifferenceThatMatters);

    // A small difference that is certain is still one. Its size is shown.
    let found = compare(&steady, &plus(steady, 1.0), true, Percent95).unwrap();
    assert_eq!(found.verdict, Verdict::Better);
  }

  #[test]
  fn a_repeated_series_needs_stronger_evidence() {
    let changed = plus(BASELINE, 4.0);

    let first = compare(&BASELINE, &changed, true, Percent95).unwrap();
    let repeated = compare(&BASELINE, &changed, true, Percent99).unwrap();

    assert_eq!(first.verdict, Verdict::Better);
    assert_eq!(repeated.verdict, Verdict::Undecided);
  }

  #[test]
  fn values_that_never_vary_are_compared_as_they_are() {
    let compare = |changed| compare(&[10.0; 4], &[changed; 4], false, Percent95).unwrap();

    assert_eq!(compare(9.0).verdict, Verdict::Better);
    assert_eq!(compare(10.0).verdict, Verdict::NoDifferenceThatMatters);
  }

  #[test]
  fn rounding_does_not_make_equal_values_differ() {
    // Ten times 0.1 adds up to slightly less than 1.
    let found = super::compare(&[0.1; 4], &[0.1; 10], true, Percent95).unwrap();

    assert_eq!((found.low, found.high), (0.0, 0.0));
    assert_eq!(found.verdict, Verdict::NoDifferenceThatMatters);
  }

  #[test]
  fn a_baseline_of_zero_has_no_margin() {
    let baseline = [-0.2, -0.1, 0.1, 0.2];

    let found = compare(&baseline, &baseline, true, Percent95).unwrap();
    assert_eq!(found.verdict, Verdict::Undecided);
  }

  #[test]
  fn each_side_needs_four_runs() {
    assert_eq!(compare(&BASELINE[..3], &BASELINE, true, Percent95), None);
    assert_eq!(compare(&BASELINE, &BASELINE[..3], true, Percent95), None);
  }

  #[test]
  fn the_critical_value_lies_between_the_whole_degrees_of_freedom() {
    assert_eq!(t_value(3.0, Percent95), 3.182);
    assert!((t_value(3.5, Percent95) - 2.979).abs() < 1e-9);
    assert_eq!(t_value(30.0, Percent95), 2.042);
    assert_eq!(t_value(500.0, Percent99), 2.750);
    // Rounding can put the value just below the smallest possible one.
    assert_eq!(t_value(2.999_999, Percent95), 3.182);
  }
}
