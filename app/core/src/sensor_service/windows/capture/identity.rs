use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};

use tokio::net::windows::named_pipe::NamedPipeServer;
use windows::Win32::Foundation::HANDLE;

/// The user and Windows session a token belongs to.
#[derive(Clone, PartialEq, Eq)]
pub(in crate::sensor_service::windows) struct Identity {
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

/// Who opened this connection, from the token Windows recorded for the pipe. A
/// process ID could belong to another process by the time it is looked up.
/// Windows allows this only after the server has read from the pipe.
pub(in crate::sensor_service::windows) fn caller(
  pipe: &NamedPipeServer,
) -> Result<Identity, String> {
  use windows::Win32::Security::{RevertToSelf, TOKEN_QUERY};
  use windows::Win32::System::Pipes::ImpersonateNamedPipeClient;
  use windows::Win32::System::Threading::{GetCurrentThread, OpenThreadToken};

  unsafe {
    ImpersonateNamedPipeClient(HANDLE(pipe.as_raw_handle()))
      .map_err(|e| e.to_string())?;
    let mut token = HANDLE::default();
    let opened = OpenThreadToken(GetCurrentThread(), TOKEN_QUERY, true, &mut token);
    if RevertToSelf().is_err() {
      // This thread would keep running other clients' work as this caller.
      std::process::abort();
    }
    opened.map_err(|e| e.to_string())?;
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

#[cfg(test)]
mod tests {
  use tokio::net::windows::named_pipe::{ClientOptions, ServerOptions};
  use windows::Win32::Storage::FileSystem::{
    SECURITY_IDENTIFICATION, SECURITY_SQOS_PRESENT,
  };

  use super::*;

  #[tokio::test]
  async fn a_caller_is_identified_by_its_pipe_token_at_identification_level() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let name = format!(r"\\.\pipe\Hardviz.CallerTest.{}", std::process::id());
    let mut server = ServerOptions::new()
      .first_pipe_instance(true)
      .create(&name)
      .unwrap();
    let mut client = ClientOptions::new()
      .security_qos_flags((SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION).0)
      .open(&name)
      .unwrap();
    server.connect().await.unwrap();
    client.write_all(b"x").await.unwrap();
    server.read_u8().await.unwrap();

    let caller = caller(&server).unwrap();
    assert!(caller == current_process_identity().unwrap());
    assert!(caller != current_process_identity().unwrap().in_session(u32::MAX));
  }
}
