//! Narrow read-only IPC; never exposes PawnIO handles or register operations.

pub mod protocol;
#[cfg(any(target_os = "windows", test))]
#[cfg_attr(
  not(test),
  expect(dead_code, reason = "no operation of the service starts a capture yet")
)]
mod thread_history;
#[cfg(target_os = "windows")]
pub mod windows;
