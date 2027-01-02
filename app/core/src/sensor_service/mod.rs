//! Narrow read-only IPC; never exposes PawnIO handles or register operations.

#[cfg(any(target_os = "windows", test))]
mod frame_rows;
#[cfg(any(target_os = "windows", test))]
mod present_calls;
pub mod protocol;
#[cfg(any(target_os = "windows", test))]
mod thread_history;
#[cfg(target_os = "windows")]
pub mod windows;
