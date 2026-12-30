//! Finds the program that keeps the sensor service from waiting on the shared
//! ISA mutex.
//!
//! It runs in the app with the rights of the user, not in the service, so that
//! no information about processes crosses the service pipe
//! (`docs/design/windows-sensor-service.md`).

use std::collections::HashMap;
use std::ffi::c_void;
use std::path::Path;

use windows::Wdk::System::SystemInformation::{
  NtQuerySystemInformation, SYSTEM_INFORMATION_CLASS,
};
use windows::Win32::Foundation::{
  CompareObjectHandles, DUPLICATE_SAME_ACCESS, DuplicateHandle, E_ACCESSDENIED, HANDLE,
  STATUS_INFO_LENGTH_MISMATCH,
};
use windows::Win32::System::SystemServices::MAXIMUM_ALLOWED;
use windows::Win32::System::Threading::{
  GetCurrentProcess, GetCurrentProcessId, MUTEX_MODIFY_STATE, OpenMutexW, OpenProcess,
  PROCESS_DUP_HANDLE, SYNCHRONIZATION_ACCESS_RIGHTS, SYNCHRONIZATION_SYNCHRONIZE,
};
use windows::core::{HSTRING, Owned};

use crate::models::MotherboardSensorBlocker;
use crate::providers::windows::pawn_io::client::ACCESS_ISABUS_MUTEX;

/// `SystemExtendedHandleInformation`, which the `windows` crate does not name.
const EXTENDED_HANDLE_INFORMATION: SYSTEM_INFORMATION_CLASS =
  SYSTEM_INFORMATION_CLASS(64);
/// More than any real handle table needs. A PC with 200,000 handles needs 8 MB.
const MAX_TABLE_BYTES: usize = 256 * 1024 * 1024;

/// `SYSTEM_HANDLE_TABLE_ENTRY_INFO_EX`.
#[repr(C)]
#[derive(Clone, Copy)]
struct HandleEntry {
  object: *mut c_void,
  process_id: usize,
  handle: usize,
  granted_access: u32,
  creator_back_trace_index: u16,
  object_type_index: u16,
  attributes: u32,
  reserved: u32,
}

/// `None` when this user may wait on the mutex, when it does not exist, and when
/// it gives this user no right at all. The last is the default of a program that
/// runs as a service: the sensor service can still wait on such a mutex.
pub(super) fn find() -> Option<MotherboardSensorBlocker> {
  find_for(ACCESS_ISABUS_MUTEX)
}

fn find_for(mutex: &str) -> Option<MotherboardSensorBlocker> {
  let name = HSTRING::from(mutex);
  let access = MUTEX_MODIFY_STATE | SYNCHRONIZATION_SYNCHRONIZE;
  // SAFETY: `name` is NUL-terminated and outlives both calls, and `Owned` closes
  // each handle once.
  let any_access = SYNCHRONIZATION_ACCESS_RIGHTS(MAXIMUM_ALLOWED);
  let mutex = unsafe {
    match OpenMutexW(access, false, &name) {
      Ok(handle) => {
        drop(Owned::new(handle));
        return None;
      }
      Err(error) if error.code() == E_ACCESSDENIED => {}
      Err(_) => return None,
    }
    // Any right at all is enough to compare it with the handles of others.
    Owned::new(OpenMutexW(any_access, false, &name).ok()?)
  };
  Some(MotherboardSensorBlocker {
    program: program_holding(*mutex),
  })
}

/// The file name without `.exe`, such as `NZXT CAM`. `None` when the program
/// runs with more rights than this one, which hides its handles.
fn program_holding(mutex: HANDLE) -> Option<String> {
  let process_id = process_holding(mutex, &handle_table()?)?;
  let path = super::process_executable::image_path(process_id)?;
  Some(Path::new(&path).file_stem()?.to_string_lossy().into_owned())
}

fn process_holding(mutex: HANDLE, table: &[HandleEntry]) -> Option<u32> {
  // SAFETY: neither call has preconditions.
  let (this_process, this_id) = unsafe { (GetCurrentProcess(), GetCurrentProcessId()) };
  let own = table.iter().find(|entry| {
    entry.process_id == this_id as usize && entry.handle == mutex.0 as usize
  })?;
  let mut processes = HashMap::new();
  table
    .iter()
    .filter(|entry| {
      entry.object_type_index == own.object_type_index
        && entry.process_id != this_id as usize
        // Nobody can open the mutex with this right, so only its creator has it.
        && entry.granted_access & SYNCHRONIZATION_SYNCHRONIZE.0 != 0
    })
    .find_map(|entry| {
      let id = u32::try_from(entry.process_id).ok()?;
      let process = processes
        .entry(id)
        .or_insert_with(|| {
          // SAFETY: `Owned` closes the handle once.
          unsafe {
            OpenProcess(PROCESS_DUP_HANDLE, false, id).map(|handle| Owned::new(handle))
          }
          .ok()
        })
        .as_ref()?;
      let mut copy = HANDLE::default();
      // SAFETY: `copy` outlives the call, and `Owned` closes it once. The handle
      // may be gone since the table was read; the call then fails, or copies
      // another object that does not compare equal.
      unsafe {
        DuplicateHandle(
          **process,
          HANDLE(entry.handle as *mut c_void),
          this_process,
          &mut copy,
          0,
          false,
          DUPLICATE_SAME_ACCESS,
        )
        .ok()?;
        let copy = Owned::new(copy);
        CompareObjectHandles(*copy, mutex).as_bool().then_some(id)
      }
    })
}

/// Every open handle of the PC.
fn handle_table() -> Option<Vec<HandleEntry>> {
  /// `NumberOfHandles` and a reserved field come before the entries.
  const HEADER_WORDS: usize = 2;

  let mut bytes = 16 * 1024 * 1024;
  while bytes <= MAX_TABLE_BYTES {
    // Words, because the entries hold pointers and need their alignment.
    let mut buffer = vec![0_usize; bytes / size_of::<usize>()];
    // SAFETY: `bytes` is the size of `buffer`.
    let status = unsafe {
      NtQuerySystemInformation(
        EXTENDED_HANDLE_INFORMATION,
        buffer.as_mut_ptr().cast(),
        bytes as u32,
        std::ptr::null_mut(),
      )
    };
    if status == STATUS_INFO_LENGTH_MISMATCH {
      bytes *= 2;
      continue;
    }
    status.ok().ok()?;
    let entries = &buffer[HEADER_WORDS..];
    let count = buffer[0].min(size_of_val(entries) / size_of::<HandleEntry>());
    // SAFETY: `count` entries fit in `entries`, which the call filled, and any
    // bit pattern is a valid entry.
    return Some(
      unsafe { std::slice::from_raw_parts(entries.as_ptr().cast(), count) }.to_vec(),
    );
  }
  None
}

#[cfg(test)]
mod tests {
  use std::io::{BufRead, BufReader};
  use std::process::{Command, Stdio};

  use super::*;

  #[test]
  fn a_mutex_that_is_free_or_missing_has_no_blocker() {
    use windows::Win32::System::Threading::CreateMutexW;

    let name = "Local\\HardwareVisualizer.Test.Free";
    assert_eq!(find_for(name), None);
    // SAFETY: `Owned` closes the handle once.
    let _free =
      unsafe { Owned::new(CreateMutexW(None, false, &HSTRING::from(name)).unwrap()) };
    assert_eq!(find_for(name), None);
  }

  /// Set for the copy of this test binary that plays the other program.
  const HELD_MUTEX: &str = "HARDVIZ_TEST_HELD_MUTEX";
  const HELD_ACCESS: &str = "HARDVIZ_TEST_HELD_ACCESS";
  const HELD: &str = "the mutex is held";

  /// Does nothing in a normal run.
  #[test]
  fn play_the_other_program() {
    use windows::Win32::Security::Authorization::{
      ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
    };
    use windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
    use windows::Win32::System::Threading::CreateMutexW;

    let Ok(name) = std::env::var(HELD_MUTEX) else {
      return;
    };
    let access = HSTRING::from(std::env::var(HELD_ACCESS).unwrap());
    let mut descriptor = PSECURITY_DESCRIPTOR::default();
    // SAFETY: the descriptor stays allocated until this process ends.
    let _held = unsafe {
      ConvertStringSecurityDescriptorToSecurityDescriptorW(
        &access,
        SDDL_REVISION_1,
        &mut descriptor,
        None,
      )
      .unwrap();
      let attributes = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor.0,
        bInheritHandle: false.into(),
      };
      Owned::new(CreateMutexW(Some(&attributes), false, &HSTRING::from(name)).unwrap())
    };
    println!("\n{HELD}");
    std::io::stdin().read_line(&mut String::new()).unwrap();
  }

  /// What is found while another program holds `name` with `access`.
  fn find_while_held(name: &str, access: &str) -> Option<MotherboardSensorBlocker> {
    let mut other = Command::new(std::env::current_exe().unwrap())
      .args(["play_the_other_program", "--nocapture"])
      .env(HELD_MUTEX, name)
      .env(HELD_ACCESS, access)
      .stdin(Stdio::piped())
      .stdout(Stdio::piped())
      .spawn()
      .unwrap();
    let output = BufReader::new(other.stdout.take().unwrap());
    let mut lines = output.lines().map(Result::unwrap);
    assert!(lines.any(|line| line == HELD));

    let blocker = find_for(name);

    // The end of its input lets it exit.
    drop(other.stdin.take());
    lines.for_each(drop);
    assert!(other.wait().unwrap().success());
    blocker
  }

  #[test]
  fn the_program_that_denies_the_wait_is_named() {
    let name = "Local\\HardwareVisualizer.Test.Blocked";
    // Everyone may do anything except wait, as read on a PC running NZXT CAM.
    let blocker = find_while_held(name, "D:(A;;CCSDRCWDWO;;;WD)");
    let this_program = std::env::current_exe().unwrap();
    let program = this_program.file_stem().unwrap().to_str().unwrap();
    assert_eq!(blocker.unwrap().program.as_deref(), Some(program));
    assert_eq!(find_for(name), None);
  }

  #[test]
  fn a_mutex_that_only_the_system_may_use_blames_nobody() {
    let name = "Local\\HardwareVisualizer.Test.SystemOnly";
    // The owner is this user here, and has rights unless they are denied.
    let access = "D:(D;;RCWD;;;OW)(A;;0x1f0001;;;SY)";
    assert_eq!(find_while_held(name, access), None);
  }
}
