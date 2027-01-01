//! What a writer may bind for a reading that is not a number.
//!
//! Such a reading is a gap: `AVG`, `MIN` and `MAX` must skip it, `COUNT(column)`
//! must not count it, and a chart draws a break. DuckDB stores a bound NaN as an
//! ordinary DOUBLE: `AVG` would answer NaN and `COUNT(column)` would count it, so
//! the writers bind NULL instead.
//!
//! Only NaN is special. `±Infinity` is stored as it is: it is an out-of-range
//! reading, not an absent one.

use super::NativeDatabaseError;

/// `value`, or `None` for NaN.
pub(super) fn real_binding(value: f64) -> Option<f64> {
  if value.is_nan() { None } else { Some(value) }
}

/// [`real_binding`] for a column the schema declares `NOT NULL`.
///
/// The row is refused *before* the statement runs, so the caller is told which
/// column carried the NaN instead of reading it out of a DuckDB constraint
/// message.
pub(super) fn required_real(
  table: &'static str,
  column: &'static str,
  value: f64,
) -> Result<f64, NativeDatabaseError> {
  real_binding(value)
    .ok_or(NativeDatabaseError::NotANumberInRequiredColumn { table, column })
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn only_nan_becomes_absent() {
    assert_eq!(real_binding(0.0), Some(0.0));
    assert_eq!(real_binding(-0.0), Some(-0.0));
    assert_eq!(real_binding(f64::INFINITY), Some(f64::INFINITY));
    assert_eq!(real_binding(f64::NEG_INFINITY), Some(f64::NEG_INFINITY));
    assert_eq!(real_binding(f64::NAN), None);
    // A signalling NaN and a NaN that arrived by widening an `f32` are still
    // NaN, and every reading in these families arrives as an `f32`.
    assert_eq!(real_binding(f64::from(f32::NAN)), None);
    assert_eq!(real_binding(-f64::NAN), None);

    assert_eq!(required_real("T", "c", 1.5).unwrap(), 1.5);
    assert!(matches!(
      required_real("T", "c", f64::NAN),
      Err(NativeDatabaseError::NotANumberInRequiredColumn {
        table: "T",
        column: "c"
      })
    ));
  }
}
