//! A named event, as in `hardviz/app/src/windows_activation.rs` (ADR 0007).
//! Versions before 1.11.1 do not have it. Their history is still SQLite, which
//! this app never opens.

use std::{mem::size_of, slice};

use windows::{
  Win32::{
    Foundation::{
      CloseHandle, ERROR_ALREADY_EXISTS, ERROR_SUCCESS, GetLastError, HANDLE, HLOCAL,
      LocalFree, SetLastError, WAIT_OBJECT_0,
    },
    Security::{
      Authorization::{
        ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
        SDDL_REVISION_1,
      },
      GetTokenInformation, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, TOKEN_QUERY,
      TOKEN_USER, TokenUser,
    },
    System::Threading::{
      CREATE_EVENT, CreateEventExW, EVENT_MODIFY_STATE, GetCurrentProcess, INFINITE,
      OpenProcessToken, SYNCHRONIZATION_SYNCHRONIZE, SetEvent, WaitForSingleObject,
    },
    UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow},
  },
  core::{HSTRING, PWSTR, Result},
};

pub fn claim(
  identifier: &str,
  open: impl Fn() + Send + 'static,
) -> std::result::Result<bool, String> {
  claim_event(identifier, open).map_err(|error| error.to_string())
}

fn claim_event(identifier: &str, open: impl Fn() + Send + 'static) -> Result<bool> {
  let user = user_sid()?;
  let name = HSTRING::from(event_name(identifier, &user));
  let rules = HSTRING::from(event_rules(&user));
  let mut descriptor = PSECURITY_DESCRIPTOR::default();
  // SAFETY: the strings and `descriptor` outlive the call. The memory Windows
  // allocates for the descriptor is freed below.
  unsafe {
    ConvertStringSecurityDescriptorToSecurityDescriptorW(
      &rules,
      SDDL_REVISION_1,
      &mut descriptor,
      None,
    )?;
  }
  let attributes = SECURITY_ATTRIBUTES {
    nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
    lpSecurityDescriptor: descriptor.0,
    bInheritHandle: false.into(),
  };
  // SAFETY: `attributes` and the descriptor it points to are valid until after
  // the call. The last error says whether the event was already there, so nothing
  // may come between.
  let (event, exists) = unsafe {
    SetLastError(ERROR_SUCCESS);
    let event = CreateEventExW(
      Some(&raw const attributes),
      &name,
      CREATE_EVENT(0),
      SYNCHRONIZATION_SYNCHRONIZE.0 | EVENT_MODIFY_STATE.0,
    );
    let exists = GetLastError() == ERROR_ALREADY_EXISTS;
    let _ = LocalFree(Some(HLOCAL(descriptor.0)));
    (event?, exists)
  };

  if exists {
    // SAFETY: `event` is open and not used after it is closed.
    unsafe {
      // The user started this process, so it may take the foreground. Without
      // passing that on, the window of the other one would only flash.
      let _ = AllowSetForegroundWindow(ASFW_ANY);
      let signaled = SetEvent(event);
      let _ = CloseHandle(event);
      signaled?;
    }
    return Ok(false);
  }

  let event = Event(event);
  std::thread::Builder::new()
    .name("instance".into())
    .spawn(move || {
      // Takes the whole struct. The handle by itself could not change threads.
      let event = event;
      // SAFETY: the handle stays open, because this loop runs until the process
      // ends. That also keeps the claim until then.
      while unsafe { WaitForSingleObject(event.0, INFINITE) } == WAIT_OBJECT_0 {
        open();
      }
    })?;
  Ok(true)
}

struct Event(HANDLE);

// SAFETY: an event handle can be waited on from any thread.
unsafe impl Send for Event {}

fn event_name(identifier: &str, user: &str) -> String {
  format!(r"Local\{identifier}-activate-{user}")
}

/// Only this user may wait and signal, also from a process that is not elevated
/// when this one is.
fn event_rules(user: &str) -> String {
  format!("D:P(A;;0x00100002;;;{user})S:(ML;;NW;;;ME)")
}

fn user_sid() -> Result<String> {
  let mut token = HANDLE::default();
  // SAFETY: `token` outlives the call and is closed once, after its last use.
  unsafe {
    OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token)?;
    let sid = sid_of(token);
    let _ = CloseHandle(token);
    sid
  }
}

/// # Safety
/// `token` must be open for queries.
unsafe fn sid_of(token: HANDLE) -> Result<String> {
  // Aligned for `TOKEN_USER`, with room for the longest SID (68 bytes).
  let mut buffer = [0_u64; 16];
  let mut length = 0;
  let mut text = PWSTR::null();
  // SAFETY: the buffer is as long as stated, and holds a `TOKEN_USER` after the
  // first call succeeds. `text` is read before it is freed.
  unsafe {
    GetTokenInformation(
      token,
      TokenUser,
      Some(buffer.as_mut_ptr().cast()),
      size_of_val(&buffer) as u32,
      &mut length,
    )?;
    let user = &*buffer.as_ptr().cast::<TOKEN_USER>();
    ConvertSidToStringSidW(user.User.Sid, &mut text)?;
    let sid = String::from_utf16_lossy(slice::from_raw_parts(text.0, text.len()));
    let _ = LocalFree(Some(HLOCAL(text.0.cast())));
    Ok(sid)
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  /// 1.x tests its own side for the same strings.
  #[test]
  fn the_event_is_the_one_1_x_uses() {
    assert_eq!(
      event_name("HardwareVisualizer", "S-1-5-21-42"),
      r"Local\HardwareVisualizer-activate-S-1-5-21-42"
    );
    assert_eq!(
      event_rules("S-1-5-21-42"),
      "D:P(A;;0x00100002;;;S-1-5-21-42)S:(ML;;NW;;;ME)"
    );
  }
}
