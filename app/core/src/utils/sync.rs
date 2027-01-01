use std::sync::{Mutex, MutexGuard, PoisonError};

/// Lock `mutex` even when an earlier holder panicked, and take over the value
/// as that holder left it.
///
/// `lock().unwrap()` would turn one panic under the lock into a panic in every
/// later caller until the process restarts.
#[expect(
  clippy::disallowed_methods,
  reason = "the one place that handles a poisoned lock"
)]
pub fn lock_unpoisoned<T: ?Sized>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
  mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_panic_under_the_lock_does_not_reach_later_callers() {
    let mutex = Mutex::new(1);
    let panicked = std::thread::scope(|scope| {
      scope
        .spawn(|| {
          let mut value = lock_unpoisoned(&mutex);
          *value = 2;
          panic!("holder panics");
        })
        .join()
        .is_err()
    });

    assert!(panicked && mutex.is_poisoned());
    assert_eq!(*lock_unpoisoned(&mutex), 2);
  }
}
