//! Narrow read-only IPC; never exposes PawnIO handles or register operations.

// Nothing starts PresentMon yet.
#[cfg(test)]
mod frame_rows;
pub mod protocol;
#[cfg(any(target_os = "windows", test))]
mod thread_history;
#[cfg(target_os = "windows")]
pub mod windows;
