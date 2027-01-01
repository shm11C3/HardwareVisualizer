//! Narrow read-only IPC; never exposes PawnIO handles or register operations.

pub mod protocol;
// Only tests use it until the service records thread events.
#[cfg(test)]
mod thread_history;
#[cfg(target_os = "windows")]
pub mod windows;
