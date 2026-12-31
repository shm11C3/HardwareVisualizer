//! A named pipe that only programs of the same user can open. The user's SID
//! is part of the name, and the endpoint makes that SID the owner, so a client
//! can tell the application from another user who took the name first.

use std::ffi::c_void;
use std::io;
use std::os::windows::io::AsRawHandle;
use std::time::Duration;

use tokio::net::windows::named_pipe::{
  ClientOptions, NamedPipeClient, NamedPipeServer, ServerOptions,
};
use tokio::time::{Instant, sleep};
use windows::Win32::Foundation::{
  CloseHandle, ERROR_PIPE_BUSY, HANDLE, HLOCAL, LocalFree,
};
use windows::Win32::Security::Authorization::{
  ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
  GetSecurityInfo, SDDL_REVISION_1, SE_KERNEL_OBJECT,
};
use windows::Win32::Security::{
  GetTokenInformation, OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID,
  SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER, TokenUser,
};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows::core::{PCWSTR, PWSTR};

/// How long a client waits for a free pipe instance before it reports `busy`.
const BUSY_TIME: Duration = Duration::from_secs(1);

/// Where the application of one user listens.
#[derive(Debug, Clone)]
pub struct Address {
  pipe: String,
  user: String,
}

impl Address {
  /// `identifier` is the application identifier, which differs between release
  /// and development builds.
  pub fn new(identifier: &str) -> io::Result<Self> {
    let user = current_user()?;
    Ok(Self {
      pipe: format!(r"\\.\pipe\{identifier}.api.{user}"),
      user,
    })
  }
}

pub struct Listener {
  address: Address,
  /// The instance the next client connects to. One always exists, so the name
  /// stays taken.
  next: NamedPipeServer,
}

impl Listener {
  #[expect(
    clippy::unused_async,
    reason = "the Unix listener has to wait, and both share one interface"
  )]
  pub async fn open(address: &Address) -> io::Result<Self> {
    Ok(Self {
      next: create_instance(address, true)?,
      address: address.clone(),
    })
  }

  pub async fn accept(&mut self) -> io::Result<NamedPipeServer> {
    loop {
      let connected = self.next.connect().await;
      let instance =
        std::mem::replace(&mut self.next, create_instance(&self.address, false)?);
      // An error means that the client left before it was accepted.
      if connected.is_ok() {
        return Ok(instance);
      }
    }
  }
}

struct LocalAllocation(*mut c_void);

impl Drop for LocalAllocation {
  fn drop(&mut self) {
    // SAFETY: the pointer came from a function that says to use `LocalFree`,
    // and nothing else frees it.
    unsafe {
      let _ = LocalFree(Some(HLOCAL(self.0)));
    }
  }
}

fn create_instance(address: &Address, first: bool) -> io::Result<NamedPipeServer> {
  // Owner and only allowed user: this user. Network logons are denied. The
  // medium label lets ordinary programs reach an elevated application and
  // refuses programs below that, such as sandboxed ones.
  let user = &address.user;
  let descriptor_text: Vec<u16> =
    format!("O:{user}D:P(D;;GA;;;NU)(D;;GA;;;AN)(A;;GA;;;{user})S:(ML;;NWNR;;;ME)")
      .encode_utf16()
      .chain([0])
      .collect();
  let mut descriptor = PSECURITY_DESCRIPTOR::default();

  // SAFETY: the text ends in a zero, and the descriptor outlives the call that
  // creates the pipe, which copies it.
  unsafe {
    ConvertStringSecurityDescriptorToSecurityDescriptorW(
      PCWSTR(descriptor_text.as_ptr()),
      SDDL_REVISION_1,
      &mut descriptor,
      None,
    )?;
    let _allocation = LocalAllocation(descriptor.0);
    let mut attributes = SECURITY_ATTRIBUTES {
      nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
      lpSecurityDescriptor: descriptor.0,
      bInheritHandle: false.into(),
    };
    ServerOptions::new()
      .first_pipe_instance(first)
      .reject_remote_clients(true)
      .create_with_security_attributes_raw(
        &address.pipe,
        (&raw mut attributes).cast::<c_void>(),
      )
  }
}

pub enum ConnectError {
  Busy,
  /// Nothing listens, or what listens belongs to another user.
  Unavailable,
}

pub async fn connect(address: &Address) -> Result<NamedPipeClient, ConnectError> {
  let deadline = Instant::now() + BUSY_TIME;
  let pipe = loop {
    match ClientOptions::new().open(&address.pipe) {
      Ok(pipe) => break pipe,
      Err(error) if error.raw_os_error() == Some(ERROR_PIPE_BUSY.0 as i32) => {
        if Instant::now() >= deadline {
          return Err(ConnectError::Busy);
        }
        sleep(Duration::from_millis(25)).await;
      }
      Err(_) => return Err(ConnectError::Unavailable),
    }
  };
  match owner(HANDLE(pipe.as_raw_handle())) {
    Ok(owner) if owner == address.user => Ok(pipe),
    _ => Err(ConnectError::Unavailable),
  }
}

fn owner(pipe: HANDLE) -> io::Result<String> {
  let mut owner = PSID::default();
  let mut descriptor = PSECURITY_DESCRIPTOR::default();
  // SAFETY: the handle is open for the whole call, and `owner` points into the
  // descriptor, which is freed after its last use.
  unsafe {
    GetSecurityInfo(
      pipe,
      SE_KERNEL_OBJECT,
      OWNER_SECURITY_INFORMATION,
      Some(&mut owner),
      None,
      None,
      None,
      Some(&mut descriptor),
    )
    .ok()?;
    let _allocation = LocalAllocation(descriptor.0);
    sid_text(owner)
  }
}

fn current_user() -> io::Result<String> {
  let mut token = HANDLE::default();
  // SAFETY: the buffer is as long as Windows asked for and aligned for
  // `TOKEN_USER`, whose SID points into the same buffer.
  unsafe {
    OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token)?;
    let mut length = 0;
    // This call only reports the length, as an error.
    let _ = GetTokenInformation(token, TokenUser, None, 0, &mut length);
    let mut buffer = vec![0_usize; (length as usize).div_ceil(size_of::<usize>())];
    let read = GetTokenInformation(
      token,
      TokenUser,
      Some(buffer.as_mut_ptr().cast()),
      length,
      &mut length,
    );
    let _ = CloseHandle(token);
    read?;
    if buffer.len() * size_of::<usize>() < size_of::<TOKEN_USER>() {
      return Err(io::Error::other("the user of this process is unknown"));
    }
    sid_text((*buffer.as_ptr().cast::<TOKEN_USER>()).User.Sid)
  }
}

/// # Safety
///
/// `sid` must point to a valid SID.
unsafe fn sid_text(sid: PSID) -> io::Result<String> {
  let mut text = PWSTR::null();
  // SAFETY: the caller vouches for `sid`; Windows returns a zero-terminated
  // text that is freed after it has been copied.
  unsafe {
    ConvertSidToStringSidW(sid, &mut text)?;
    let _allocation = LocalAllocation(text.0.cast());
    text.to_string().map_err(io::Error::other)
  }
}

#[cfg(test)]
mod tests {
  use windows::Win32::Security::{
    CreateWellKnownSid, DuplicateTokenEx, ImpersonateLoggedOnUser, RevertToSelf,
    SECURITY_MAX_SID_SIZE, SID_AND_ATTRIBUTES, SecurityImpersonation,
    SetTokenInformation, TOKEN_ALL_ACCESS, TOKEN_MANDATORY_LABEL, TokenImpersonation,
    TokenIntegrityLevel, WELL_KNOWN_SID_TYPE, WinLowLabelSid, WinMediumLabelSid,
  };

  use super::*;

  fn address(test: &str) -> Address {
    Address::new(&format!("HardvizTest{}{test}", std::process::id())).unwrap()
  }

  /// Runs `action` as this user with a lower integrity level. The CI runner is
  /// elevated, so medium stands for an ordinary program next to an elevated
  /// application.
  fn with_integrity<T>(level: WELL_KNOWN_SID_TYPE, action: impl FnOnce() -> T) -> T {
    let mut process = HANDLE::default();
    let mut token = HANDLE::default();
    let mut sid = [0_u32; (SECURITY_MAX_SID_SIZE as usize).div_ceil(4)];
    let mut sid_length = SECURITY_MAX_SID_SIZE;
    // SAFETY: every pointer refers to a local that outlives the calls, and the
    // thread returns to its own identity before anything else runs.
    unsafe {
      let psid = PSID(sid.as_mut_ptr().cast());
      CreateWellKnownSid(level, None, Some(psid), &mut sid_length).unwrap();
      OpenProcessToken(GetCurrentProcess(), TOKEN_ALL_ACCESS, &mut process).unwrap();
      DuplicateTokenEx(
        process,
        TOKEN_ALL_ACCESS,
        None,
        SecurityImpersonation,
        TokenImpersonation,
        &mut token,
      )
      .unwrap();
      let label = TOKEN_MANDATORY_LABEL {
        Label: SID_AND_ATTRIBUTES {
          Sid: psid,
          Attributes: 0x20, // SE_GROUP_INTEGRITY
        },
      };
      SetTokenInformation(
        token,
        TokenIntegrityLevel,
        (&raw const label).cast(),
        size_of::<TOKEN_MANDATORY_LABEL>() as u32 + sid_length,
      )
      .unwrap();
      ImpersonateLoggedOnUser(token).unwrap();
      let result = action();
      RevertToSelf().unwrap();
      let _ = CloseHandle(token);
      let _ = CloseHandle(process);
      result
    }
  }

  #[tokio::test]
  async fn an_ordinary_program_reaches_it_and_a_low_integrity_one_does_not() {
    let address = address("Integrity");
    let _listener = Listener::open(&address).await.unwrap();
    let low = with_integrity(WinLowLabelSid, || ClientOptions::new().open(&address.pipe));
    assert_eq!(
      low.unwrap_err().kind(),
      io::ErrorKind::PermissionDenied,
      "low integrity"
    );
    let medium = with_integrity(WinMediumLabelSid, || {
      ClientOptions::new().open(&address.pipe)
    });
    medium.unwrap();
  }

  #[tokio::test]
  async fn a_pipe_owned_by_someone_else_is_not_trusted() {
    let address = address("Owner");
    let mut listener = Listener::open(&address).await.unwrap();
    assert!(connect(&address).await.is_ok());
    // Leaves a free instance for the second client.
    listener.accept().await.unwrap();

    let someone_else = Address {
      user: "S-1-5-18".into(),
      ..address
    };
    assert!(matches!(
      connect(&someone_else).await,
      Err(ConnectError::Unavailable)
    ));
  }

  #[tokio::test]
  async fn the_name_cannot_be_taken_twice() {
    let address = address("First");
    let _listener = Listener::open(&address).await.unwrap();
    assert!(Listener::open(&address).await.is_err());
  }
}
