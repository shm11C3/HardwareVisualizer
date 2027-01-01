//! Decides whose threads a client may see. Windows reports every program.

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

use super::identity::{Identity, process_identity};

/// Each checked process keeps a handle open, so this also bounds handles.
const MAX_PROCESSES: usize = 4096;
const FILETIME_TICKS_PER_SECOND: i128 = 10_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Verdict {
  Target,
  /// Another program with the user and Windows session of the caller.
  SameUser,
  Other,
  /// The process ended before it could be checked, or the event belongs to an
  /// earlier process with the same ID.
  Unidentified,
}

struct Process {
  /// `None` when Windows did not tell, as for some system processes.
  identity: Option<Identity>,
  executable: String,
  created_qpc: i64,
  /// Keeps Windows from giving the process ID to another process.
  _handle: Option<OwnedHandle>,
}

struct Checked {
  verdict: Verdict,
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

  /// `qpc` is when the process made the event.
  pub(super) fn check(&mut self, process_id: u32, qpc: i64) -> Verdict {
    if !self.checked.contains_key(&process_id) {
      if self.checked.len() >= MAX_PROCESSES {
        return Verdict::Unidentified;
      }
      let Some(process) = (self.inspect)(process_id) else {
        return Verdict::Unidentified;
      };
      let is_named = process.executable.to_lowercase() == self.executable;
      let verdict = match &process.identity {
        Some(identity) if *identity != self.caller => Verdict::Other,
        Some(_) if is_named => Verdict::Target,
        Some(_) => Verdict::SameUser,
        None if is_named => return Verdict::Unidentified,
        None => Verdict::Other,
      };
      self
        .checked
        .insert(process_id, Checked { verdict, process });
    }

    let checked = &self.checked[&process_id];
    if qpc < checked.process.created_qpc {
      return Verdict::Unidentified;
    }
    checked.verdict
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

    // Windows gives the start only in system time. If that was changed since the
    // process started, the result is wrong by as much.
    let (now, system_time) = clocks();
    let age = system_time - ticks(created);
    let age = i128::from(age) * i128::from(qpc_frequency()) / FILETIME_TICKS_PER_SECOND;

    Some(Process {
      identity: process_identity(raw).ok(),
      executable: path.rsplit('\\').next()?.to_string(),
      created_qpc: now - i64::try_from(age).ok()?,
      _handle: Some(handle),
    })
  }
}

/// The counter and the system time of the same moment. An interruption between the
/// two would move the start of a process, so the closest of a few pairs counts.
fn clocks() -> (i64, i64) {
  let pairs = [(); 5].map(|()| {
    let counter = qpc();
    let system_time = ticks(unsafe { GetSystemTimePreciseAsFileTime() });
    (qpc() - counter, counter, system_time)
  });
  let (_, counter, system_time) = pairs.into_iter().min().unwrap_or_default();
  (counter, system_time)
}

fn ticks(time: FILETIME) -> i64 {
  i64::from(time.dwHighDateTime) << 32 | i64::from(time.dwLowDateTime)
}

pub(super) fn qpc() -> i64 {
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
  use crate::sensor_service::windows::capture::identity::current_process_identity;

  fn selector(inspect: fn(u32) -> Option<Process>) -> Selector {
    Selector {
      inspect,
      ..Selector::new(current_process_identity().unwrap(), "Game.exe")
    }
  }

  fn process(identity: Identity, executable: &str) -> Option<Process> {
    Some(Process {
      identity: Some(identity),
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

    assert_eq!(selector.check(1, 100), Verdict::Target);
    assert_eq!(selector.check(2, 100), Verdict::SameUser);
    for id in [3, 4] {
      assert_eq!(selector.check(id, 100), Verdict::Other, "{id}");
    }
    assert_eq!(selector.check(5, 100), Verdict::Unidentified);
  }

  #[test]
  fn an_unknown_owner_matters_only_for_a_process_with_the_name_of_the_target() {
    let mut selector = selector(|id| {
      Some(Process {
        identity: None,
        ..process(
          current_process_identity().unwrap(),
          if id == 1 { "game.exe" } else { "system.exe" },
        )?
      })
    });
    assert_eq!(selector.check(1, 100), Verdict::Unidentified);
    assert_eq!(selector.check(2, 100), Verdict::Other);
  }

  #[test]
  fn an_event_older_than_the_process_belongs_to_an_earlier_one() {
    let mut selector =
      selector(|_| process(current_process_identity().unwrap(), "game.exe"));
    assert_eq!(selector.check(1, 99), Verdict::Unidentified);
    assert_eq!(selector.check(1, 100), Verdict::Target);
  }

  #[test]
  fn windows_reports_this_process_with_its_name_owner_and_age() {
    let before = qpc();
    let own = inspect(std::process::id()).unwrap();
    let path = std::env::current_exe().unwrap();

    assert_eq!(own.executable, path.file_name().unwrap().to_str().unwrap());
    assert!(own.identity == current_process_identity().ok());
    assert!(own.created_qpc < before);
    assert!(before - own.created_qpc < 600 * qpc_frequency());
  }

  #[test]
  fn the_start_of_a_process_is_known_in_the_time_of_the_events() {
    use std::os::windows::process::CommandExt;
    use windows::Win32::System::Threading::CREATE_SUSPENDED;

    for _ in 0..20 {
      let before = qpc();
      let mut child = std::process::Command::new(std::env::current_exe().unwrap())
        .creation_flags(CREATE_SUSPENDED.0)
        .spawn()
        .unwrap();
      let after = qpc();
      let created = inspect(child.id()).map(|process| process.created_qpc);
      child.kill().unwrap();
      child.wait().unwrap();

      let created = created.unwrap();
      assert!(before <= created && created <= after);
    }
  }
}
