use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};

use windows::Win32::Foundation::HANDLE;

/// The user and Windows session a token belongs to.
#[derive(Clone, PartialEq, Eq)]
pub(super) struct Identity {
  user: Vec<u8>,
  session: u32,
}

fn token_identity(token: HANDLE) -> Result<Identity, String> {
  use windows::Win32::Security::{
    GetLengthSid, GetTokenInformation, TOKEN_USER, TokenSessionId, TokenUser,
  };

  unsafe {
    // Larger than a TOKEN_USER with the longest possible SID.
    let mut user = [0u64; 32];
    let mut length = 0;
    GetTokenInformation(
      token,
      TokenUser,
      Some(user.as_mut_ptr().cast()),
      size_of_val(&user) as u32,
      &mut length,
    )
    .map_err(|e| e.to_string())?;
    let sid = (*user.as_ptr().cast::<TOKEN_USER>()).User.Sid;
    let user =
      std::slice::from_raw_parts(sid.0.cast::<u8>(), GetLengthSid(sid) as usize).to_vec();

    let mut session = 0u32;
    GetTokenInformation(
      token,
      TokenSessionId,
      Some((&raw mut session).cast()),
      size_of::<u32>() as u32,
      &mut length,
    )
    .map_err(|e| e.to_string())?;

    Ok(Identity { user, session })
  }
}

pub(super) fn process_identity(process: HANDLE) -> Result<Identity, String> {
  use windows::Win32::Security::TOKEN_QUERY;
  use windows::Win32::System::Threading::OpenProcessToken;

  unsafe {
    let mut token = HANDLE::default();
    OpenProcessToken(process, TOKEN_QUERY, &mut token).map_err(|e| e.to_string())?;
    let token = OwnedHandle::from_raw_handle(token.0);
    token_identity(HANDLE(token.as_raw_handle()))
  }
}

#[cfg(test)]
pub(super) fn current_process_identity() -> Result<Identity, String> {
  use windows::Win32::System::Threading::GetCurrentProcess;

  process_identity(unsafe { GetCurrentProcess() })
}

#[cfg(test)]
impl Identity {
  pub(super) fn in_session(self, session: u32) -> Self {
    Self { session, ..self }
  }

  pub(super) fn of_user(self, sid: &[u8]) -> Self {
    Self {
      user: sid.to_vec(),
      ..self
    }
  }
}
