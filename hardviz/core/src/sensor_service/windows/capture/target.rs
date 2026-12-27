//! Decides whose rows a client may see. PresentMon reports every program.

use std::collections::HashMap;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::sync::OnceLock;

use windows::Win32::Foundation::{FILETIME, HANDLE};
use windows::Win32::System::Performance::{
  QueryPerformanceCounter, QueryPerformanceFrequency,
};
use windows::Win32::System::SystemInformation::GetSystemTimePreciseAsFileTime;
use windows::Win32::System::Threading::{
  GetProcessTimes, OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
  QueryFullProcessImageNameW,
};
use windows::core::PWSTR;

use super::super::security::{Identity, process_identity};
use crate::sensor_service::protocol::FrameSample;

/// Each checked process keeps a handle open, so this also bounds handles.
const MAX_PROCESSES: usize = 4096;
const FILETIME_TICKS_PER_SECOND: i128 = 10_000_000;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Verdict {
  Target,
  Other,
  /// The process ended before it could be checked, or an earlier process with
  /// the same ID made the frame.
  Unidentified,
}

struct Process {
  identity: Identity,
  executable: String,
  created_qpc: i64,
  /// Keeps Windows from giving the process ID to another process.
  _handle: Option<OwnedHandle>,
}

struct Checked {
  target: bool,
  process: Process,
}

pub(super) struct Selector {
  caller: Identity,
  executable: String,
  checked: HashMap<u32, Checked>,
  inspect: fn(u32) -> Option<Process>,
}

impl Selector {
  pub(super) fn new(caller: Identity, executable: &str) -> Self {
    Self {
      caller,
      executable: executable.to_lowercase(),
      checked: HashMap::new(),
      inspect,
    }
  }

  pub(super) fn check(&mut self, frame: &FrameSample) -> Verdict {
    if !self.checked.contains_key(&frame.process_id) {
      if self.checked.len() >= MAX_PROCESSES {
        return Verdict::Unidentified;
      }
      let Some(process) = (self.inspect)(frame.process_id) else {
        return Verdict::Unidentified;
      };
      let target = process.identity == self.caller
        && process.executable.to_lowercase() == self.executable;
      self
        .checked
        .insert(frame.process_id, Checked { target, process });
    }

    match &self.checked[&frame.process_id] {
      checked if frame.start_qpc < checked.process.created_qpc => Verdict::Unidentified,
      checked if checked.target => Verdict::Target,
      _ => Verdict::Other,
    }
  }
}

fn inspect(process_id: u32) -> Option<Process> {
  unsafe {
    let handle =
      OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, process_id).ok()?;
    let handle = OwnedHandle::from_raw_handle(handle.0);
    let raw = HANDLE(handle.as_raw_handle());

    let mut path = vec![0u16; 32_768];
    let mut length = path.len() as u32;
    QueryFullProcessImageNameW(
      raw,
      PROCESS_NAME_WIN32,
      PWSTR(path.as_mut_ptr()),
      &mut length,
    )
    .ok()?;
    let path = String::from_utf16_lossy(&path[..length as usize]);

    let mut created = FILETIME::default();
    let mut unused = [FILETIME::default(); 3];
    let [exited, kernel, user] = &mut unused;
    GetProcessTimes(raw, &mut created, exited, kernel, user).ok()?;

    // Comparing ages needs no fixed relation between the two clocks, which a
    // change of the system time during a recording would break.
    let age = ticks(GetSystemTimePreciseAsFileTime()) - ticks(created);
    let age = i128::from(age) * i128::from(qpc_frequency()) / FILETIME_TICKS_PER_SECOND;

    Some(Process {
      identity: process_identity(raw).ok()?,
      executable: path.rsplit('\\').next()?.to_string(),
      created_qpc: qpc() - i64::try_from(age).ok()?,
      _handle: Some(handle),
    })
  }
}

fn ticks(time: FILETIME) -> i64 {
  i64::from(time.dwHighDateTime) << 32 | i64::from(time.dwLowDateTime)
}

fn qpc() -> i64 {
  let mut value = 0;
  // Documented to succeed on every supported Windows version.
  let _ = unsafe { QueryPerformanceCounter(&mut value) };
  value
}

pub(super) fn qpc_frequency() -> i64 {
  static FREQUENCY: OnceLock<i64> = OnceLock::new();
  *FREQUENCY.get_or_init(|| {
    let mut value = 0;
    let _ = unsafe { QueryPerformanceFrequency(&mut value) };
    value.max(1)
  })
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::sensor_service::protocol::{GraphicsRuntime, PresentMode};
  use crate::sensor_service::windows::security::current_process_identity;

  fn frame(process_id: u32, start_qpc: i64) -> FrameSample {
    FrameSample {
      process_id,
      swap_chain: 1,
      start_qpc,
      runtime: GraphicsRuntime::Dxgi,
      sync_interval: 0,
      allows_tearing: false,
      present_mode: PresentMode::Other,
      frame_ms: None,
      cpu_busy_ms: None,
      cpu_wait_ms: None,
      gpu_latency_ms: None,
      gpu_time_ms: None,
      gpu_busy_ms: None,
      gpu_wait_ms: None,
      display_latency_ms: None,
      displayed_ms: None,
    }
  }

  fn selector(inspect: fn(u32) -> Option<Process>) -> Selector {
    Selector {
      inspect,
      ..Selector::new(current_process_identity().unwrap(), "Game.exe")
    }
  }

  fn process(identity: Identity, executable: &str) -> Option<Process> {
    Some(Process {
      identity,
      executable: executable.into(),
      created_qpc: 100,
      _handle: None,
    })
  }

  #[test]
  fn only_the_named_program_of_the_same_user_and_session_is_the_target() {
    let mut selector = selector(|id| {
      let own = current_process_identity().unwrap();
      match id {
        1 => process(own, "GAME.EXE"),
        2 => process(own, "other.exe"),
        3 => process(own.in_session(u32::MAX), "game.exe"),
        4 => process(
          own.of_user(&[1, 1, 0, 0, 0, 0, 0, 5, 18, 0, 0, 0]),
          "game.exe",
        ),
        _ => None,
      }
    });

    assert_eq!(selector.check(&frame(1, 100)), Verdict::Target);
    for id in [2, 3, 4] {
      assert_eq!(selector.check(&frame(id, 100)), Verdict::Other, "{id}");
    }
    assert_eq!(selector.check(&frame(5, 100)), Verdict::Unidentified);
  }

  #[test]
  fn a_frame_older_than_the_process_belongs_to_an_earlier_one() {
    let mut selector =
      selector(|_| process(current_process_identity().unwrap(), "game.exe"));
    assert_eq!(selector.check(&frame(1, 99)), Verdict::Unidentified);
    assert_eq!(selector.check(&frame(1, 100)), Verdict::Target);
  }

  #[test]
  fn windows_reports_this_process_with_its_name_owner_and_age() {
    let before = qpc();
    let own = inspect(std::process::id()).unwrap();
    let path = std::env::current_exe().unwrap();

    assert_eq!(own.executable, path.file_name().unwrap().to_str().unwrap());
    assert!(own.identity == current_process_identity().unwrap());
    assert!(own.created_qpc < before);
    assert!(before - own.created_qpc < 600 * qpc_frequency());
  }
}
