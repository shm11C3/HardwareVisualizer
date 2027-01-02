//! Runs the pinned PresentMon executable with as few rights as it works with.

use std::ffi::c_void;
use std::fs::File;
use std::io::Read;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::Path;
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};
use windows::Win32::Foundation::{
  HANDLE, HANDLE_FLAG_INHERIT, HANDLE_FLAGS, SetHandleInformation, WAIT_OBJECT_0,
};
use windows::Win32::Security::{
  CreateRestrictedToken, DISABLE_MAX_PRIVILEGE, LOGON32_LOGON_SERVICE,
  LOGON32_PROVIDER_DEFAULT, LogonUserW, SECURITY_ATTRIBUTES,
};
use windows::Win32::System::Environment::{
  CreateEnvironmentBlock, DestroyEnvironmentBlock,
};
use windows::Win32::System::JobObjects::{
  CreateJobObjectW, JOB_OBJECT_LIMIT_ACTIVE_PROCESS, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
  JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
  SetInformationJobObject, TerminateJobObject,
};
use windows::Win32::System::Pipes::CreatePipe;
use windows::Win32::System::SystemInformation::GetSystemDirectoryW;
use windows::Win32::System::Threading::{
  CREATE_UNICODE_ENVIRONMENT, CreateProcessAsUserW, DETACHED_PROCESS,
  DeleteProcThreadAttributeList, EXTENDED_STARTUPINFO_PRESENT, GetExitCodeProcess,
  InitializeProcThreadAttributeList, LPPROC_THREAD_ATTRIBUTE_LIST,
  PROC_THREAD_ATTRIBUTE_HANDLE_LIST, PROC_THREAD_ATTRIBUTE_JOB_LIST, PROCESS_INFORMATION,
  STARTF_USESTDHANDLES, STARTUPINFOEXW, UpdateProcThreadAttribute, WaitForSingleObject,
};
use windows::core::{PCWSTR, PWSTR, w};

use super::super::security;
use super::Failure;
use super::session::TraceSession;
use crate::sensor_service::protocol::CaptureRefusal;

pub(super) const SESSION_NAME: &str = "HardwareVisualizerFrameCapture";
const FILE_NAME: &str = "PresentMon.exe";
/// The hash and the name of the pinned release. The installer is built from it.
const PIN: &str = include_str!("../../presentmon.sha256");
/// Every program that draws shares this buffer, so the default is too small.
const PRESENT_BUFFER: u32 = 8192;
const ACCESS_DENIED_EXIT_CODE: u32 = 6;
const START_TIMEOUT: Duration = Duration::from_secs(5);
const EXIT_TIMEOUT_MS: u32 = 3_000;
const OUTPUT_PIPE_BYTES: u32 = 1 << 20;
const MAX_ERROR_TEXT: u64 = 4096;

fn failed(step: &str) -> impl Fn(windows::core::Error) -> Failure {
  move |error| (CaptureRefusal::RecorderFailed, format!("{step}: {error}"))
}

pub(super) struct Recorder {
  process: OwnedHandle,
  /// Ends the process when the last handle closes, even if the service crashes.
  job: OwnedHandle,
  output: Option<File>,
}

impl Recorder {
  /// Returns once the trace session exists, so a refusal is known at the start.
  pub(super) fn start(session: &TraceSession) -> Result<Self, Failure> {
    let directory = std::env::current_exe()
      .ok()
      .and_then(|path| path.parent().map(Path::to_path_buf))
      .ok_or_else(|| {
        let reason = "The service has no folder".to_string();
        (CaptureRefusal::RecorderUnavailable, reason)
      })?;
    // Held until the process runs, so the checked file is the started one.
    let (path, mut file) = security::protected_file(&directory.join(FILE_NAME))
      .map_err(|reason| (CaptureRefusal::RecorderUnavailable, reason))?;
    verify(&mut file, PIN)
      .map_err(|reason| (CaptureRefusal::RecorderUnavailable, reason))?;

    let (recorder, mut errors) = unsafe { launch(&path) }?;
    let started = Instant::now();
    while session.loss().is_none() {
      if recorder.has_exited() || started.elapsed() > START_TIMEOUT {
        let refusal = if recorder.exit_code() == Some(ACCESS_DENIED_EXIT_CODE) {
          CaptureRefusal::SessionDenied
        } else {
          CaptureRefusal::RecorderFailed
        };
        recorder.terminate();
        let mut text = Vec::new();
        let _ = errors.by_ref().take(MAX_ERROR_TEXT).read_to_end(&mut text);
        let text = String::from_utf8_lossy(&text).trim().to_string();
        return Err((refusal, format!("The recorder did not start: {text}")));
      }
      std::thread::sleep(Duration::from_millis(5));
    }
    Ok(recorder)
  }

  pub(super) fn take_output(&mut self) -> File {
    self.output.take().expect("the output is read once")
  }

  fn wait(&self, milliseconds: u32) -> bool {
    let process = HANDLE(self.process.as_raw_handle());
    unsafe { WaitForSingleObject(process, milliseconds) == WAIT_OBJECT_0 }
  }

  pub(super) fn has_exited(&self) -> bool {
    self.wait(0)
  }

  fn exit_code(&self) -> Option<u32> {
    let mut code = 0;
    let process = HANDLE(self.process.as_raw_handle());
    (self.has_exited() && unsafe { GetExitCodeProcess(process, &mut code) }.is_ok())
      .then_some(code)
  }

  fn terminate(&self) {
    let _ = unsafe { TerminateJobObject(HANDLE(self.job.as_raw_handle()), 1) };
  }

  /// Lets the recorder exit by itself, and ends it if it does not. Returns whether
  /// it has written all its rows.
  pub(super) fn finish(&self) -> bool {
    if !self.wait(EXIT_TIMEOUT_MS) {
      self.terminate();
      self.wait(EXIT_TIMEOUT_MS);
      return false;
    }
    self.exit_code() == Some(0)
  }
}

/// `pin` starts with the expected SHA-256 in lower case.
fn verify(file: &mut impl Read, pin: &str) -> Result<(), String> {
  let mut hash = Sha256::new();
  let mut buffer = vec![0; 64 * 1024];
  loop {
    match file.read(&mut buffer).map_err(|e| e.to_string())? {
      0 => break,
      length => hash.update(&buffer[..length]),
    }
  }
  let hash = hash
    .finalize()
    .iter()
    .map(|byte| format!("{byte:02x}"))
    .collect::<String>();
  if pin.split_whitespace().next() != Some(hash.as_str()) {
    return Err("The recorder is not the pinned version".into());
  }
  Ok(())
}

struct Environment(*mut c_void);

impl Drop for Environment {
  fn drop(&mut self) {
    let _ = unsafe { DestroyEnvironmentBlock(self.0) };
  }
}

struct Attributes(Vec<usize>);

impl Attributes {
  unsafe fn new(count: u32) -> windows::core::Result<Self> {
    unsafe {
      let mut bytes = 0;
      // Reports the needed size through an expected error.
      let _ = InitializeProcThreadAttributeList(None, count, None, &mut bytes);
      let mut list = Self(vec![0; bytes.div_ceil(size_of::<usize>())]);
      InitializeProcThreadAttributeList(Some(list.list()), count, None, &mut bytes)?;
      Ok(list)
    }
  }

  fn list(&mut self) -> LPPROC_THREAD_ATTRIBUTE_LIST {
    LPPROC_THREAD_ATTRIBUTE_LIST(self.0.as_mut_ptr().cast())
  }

  /// `handles` must stay alive until the process has been created.
  unsafe fn set(&mut self, kind: u32, handles: &[HANDLE]) -> windows::core::Result<()> {
    unsafe {
      UpdateProcThreadAttribute(
        self.list(),
        0,
        kind as usize,
        Some(handles.as_ptr().cast()),
        size_of_val(handles),
        None,
        None,
      )
    }
  }
}

impl Drop for Attributes {
  fn drop(&mut self) {
    unsafe { DeleteProcThreadAttributeList(self.list()) };
  }
}

/// A pipe whose write end the child can inherit.
unsafe fn output_pipe(bytes: u32) -> windows::core::Result<(OwnedHandle, OwnedHandle)> {
  unsafe {
    let inheritable = SECURITY_ATTRIBUTES {
      nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
      bInheritHandle: true.into(),
      ..Default::default()
    };
    let (mut read, mut write) = (HANDLE::default(), HANDLE::default());
    CreatePipe(&mut read, &mut write, Some(&inheritable), bytes)?;
    let read = OwnedHandle::from_raw_handle(read.0);
    let write = OwnedHandle::from_raw_handle(write.0);
    SetHandleInformation(
      HANDLE(read.as_raw_handle()),
      HANDLE_FLAG_INHERIT.0,
      HANDLE_FLAGS(0),
    )?;
    Ok((read, write))
  }
}

/// LocalService without the privileges it normally has.
unsafe fn local_service_token() -> windows::core::Result<OwnedHandle> {
  unsafe {
    let mut token = HANDLE::default();
    LogonUserW(
      w!("LocalService"),
      w!("NT AUTHORITY"),
      PCWSTR::null(),
      LOGON32_LOGON_SERVICE,
      LOGON32_PROVIDER_DEFAULT,
      &mut token,
    )?;
    let token = OwnedHandle::from_raw_handle(token.0);
    let mut restricted = HANDLE::default();
    CreateRestrictedToken(
      HANDLE(token.as_raw_handle()),
      DISABLE_MAX_PRIVILEGE,
      None,
      None,
      None,
      &mut restricted,
    )?;
    Ok(OwnedHandle::from_raw_handle(restricted.0))
  }
}

unsafe fn single_process_job() -> windows::core::Result<OwnedHandle> {
  unsafe {
    let job = OwnedHandle::from_raw_handle(CreateJobObjectW(None, PCWSTR::null())?.0);
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags =
      JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_ACTIVE_PROCESS;
    limits.BasicLimitInformation.ActiveProcessLimit = 1;
    SetInformationJobObject(
      HANDLE(job.as_raw_handle()),
      JobObjectExtendedLimitInformation,
      (&raw const limits).cast(),
      size_of_val(&limits) as u32,
    )?;
    Ok(job)
  }
}

unsafe fn launch(path: &Path) -> Result<(Recorder, File), Failure> {
  unsafe {
    let token = local_service_token().map_err(failed("LocalService token"))?;
    let job = single_process_job().map_err(failed("job"))?;
    let (output, output_write) =
      output_pipe(OUTPUT_PIPE_BYTES).map_err(failed("output pipe"))?;
    let (errors, errors_write) = output_pipe(0).map_err(failed("error pipe"))?;

    let inherited = [&output_write, &errors_write].map(|h| HANDLE(h.as_raw_handle()));
    let jobs = [HANDLE(job.as_raw_handle())];
    let mut attributes = Attributes::new(2).map_err(failed("attribute list"))?;
    attributes
      .set(PROC_THREAD_ATTRIBUTE_HANDLE_LIST, &inherited)
      .and_then(|()| attributes.set(PROC_THREAD_ATTRIBUTE_JOB_LIST, &jobs))
      .map_err(failed("attributes"))?;

    let mut environment = std::ptr::null_mut();
    CreateEnvironmentBlock(&mut environment, Some(HANDLE(token.as_raw_handle())), false)
      .map_err(failed("environment"))?;
    let environment = Environment(environment);

    let mut system = [0u16; 261];
    let length = GetSystemDirectoryW(Some(&mut system)) as usize;
    if length == 0 || length >= system.len() {
      return Err((
        CaptureRefusal::RecorderFailed,
        "No system directory".to_string(),
      ));
    }

    // An empty desktop name gives the process its own, away from the user's.
    let mut desktop = [0u16];
    let mut startup = STARTUPINFOEXW::default();
    startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
    startup.StartupInfo.lpDesktop = PWSTR(desktop.as_mut_ptr());
    startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
    startup.StartupInfo.hStdOutput = inherited[0];
    startup.StartupInfo.hStdError = inherited[1];
    startup.lpAttributeList = attributes.list();

    let application = path
      .as_os_str()
      .encode_wide()
      .chain([0])
      .collect::<Vec<_>>();
    let mut command = format!(
      "{FILE_NAME} --output_stdout --v2_metrics --qpc_time --no_console_stats \
       --no_track_input --track_etw_status --set_circular_buffer_size {PRESENT_BUFFER} \
       --session_name {SESSION_NAME}"
    )
    .encode_utf16()
    .chain([0])
    .collect::<Vec<_>>();
    let mut process = PROCESS_INFORMATION::default();

    CreateProcessAsUserW(
      Some(HANDLE(token.as_raw_handle())),
      PCWSTR(application.as_ptr()),
      Some(PWSTR(command.as_mut_ptr())),
      None,
      None,
      true,
      EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT | DETACHED_PROCESS,
      Some(environment.0),
      PCWSTR(system.as_ptr()),
      &startup.StartupInfo,
      &mut process,
    )
    .map_err(failed("start"))?;
    drop(OwnedHandle::from_raw_handle(process.hThread.0));

    Ok((
      Recorder {
        process: OwnedHandle::from_raw_handle(process.hProcess.0),
        job,
        output: Some(File::from(output)),
      },
      File::from(errors),
    ))
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn only_the_exact_pinned_bytes_are_accepted() {
    // The SHA-256 of "abc" from FIPS 180-2, appendix B.1.
    let pin = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad  a.exe\n";
    assert!(verify(&mut b"abc".as_slice(), pin).is_ok());
    assert!(verify(&mut b"Abc".as_slice(), pin).is_err());
    assert!(verify(&mut b"abc ".as_slice(), pin).is_err());
    assert!(verify(&mut b"abc".as_slice(), "").is_err());
    assert!(verify(&mut b"abc".as_slice(), PIN).is_err());
  }

  #[test]
  fn only_a_recorder_that_ended_without_an_error_has_written_all_rows() {
    for (code, is_complete) in [("0", true), ("3", false)] {
      let child = std::process::Command::new("cmd")
        .args(["/c", "exit", code])
        .spawn()
        .unwrap();
      let recorder = Recorder {
        process: child.into(),
        job: unsafe { single_process_job() }.unwrap(),
        output: None,
      };
      assert_eq!(recorder.finish(), is_complete, "exit code {code}");
    }
  }
}
