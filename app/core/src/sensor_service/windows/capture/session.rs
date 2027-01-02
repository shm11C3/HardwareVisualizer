use windows::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_SUCCESS};
use windows::Win32::System::Diagnostics::Etw::{
  CONTROLTRACE_HANDLE, ControlTraceW, ENABLE_TRACE_PARAMETERS,
  ENABLE_TRACE_PARAMETERS_VERSION_2, EVENT_CONTROL_CODE_ENABLE_PROVIDER,
  EVENT_FILTER_DESCRIPTOR, EVENT_FILTER_TYPE_EVENT_ID, EVENT_TRACE_CONTROL,
  EVENT_TRACE_CONTROL_QUERY, EVENT_TRACE_CONTROL_STOP, EVENT_TRACE_FLAG_CSWITCH,
  EVENT_TRACE_FLAG_DISK_IO, EVENT_TRACE_FLAG_DISPATCHER,
  EVENT_TRACE_FLAG_MEMORY_HARD_FAULTS, EVENT_TRACE_FLAG_THREAD, EVENT_TRACE_PROPERTIES,
  EVENT_TRACE_REAL_TIME_MODE, EVENT_TRACE_SYSTEM_LOGGER_MODE, EnableTraceEx2,
  StartTraceW, WNODE_FLAG_TRACED_GUID,
};
use windows::core::{GUID, PCWSTR};

use super::Failure;
use crate::sensor_service::protocol::CaptureRefusal;

// The sizes that lost no event in the recordings of #3215.
const BUFFER_KILOBYTES: u32 = 256;
const MIN_BUFFERS: u32 = 128;
const MAX_BUFFERS: u32 = 512;
/// How late the events of a quiet processor can arrive.
const FLUSH_SECONDS: u32 = 1;
const PERFORMANCE_COUNTER_CLOCK: u32 = 1;

/// Microsoft-Windows-DXGI.
pub(super) const DXGI: GUID = GUID::from_u128(0xca11c036_0102_4a2d_a6ad_f03cfed5d3c9);
pub(super) const PRESENT_START: u16 = 42;
pub(super) const PRESENT_STOP: u16 = 43;
pub(super) const PRESENT_MULTIPLANE_START: u16 = 55;
pub(super) const PRESENT_MULTIPLANE_STOP: u16 = 56;
/// The keyword of these events.
const PRESENT_KEYWORD: u64 = 2;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct EtwLoss {
  pub(super) events: u64,
  pub(super) buffers: u64,
}

/// The right to use a fixed session name. Dropping it stops the session.
pub(super) struct TraceSession(&'static str);

impl TraceSession {
  /// Only this service uses `name`, so a session that has it is a leftover of
  /// an earlier process, and is stopped.
  pub(super) fn claim(name: &'static str) -> Self {
    control(name, EVENT_TRACE_CONTROL_STOP);
    Self(name)
  }

  /// Starts the session with the scheduler and read events of every process.
  pub(super) fn start_scheduler_events(&self) -> Result<CONTROLTRACE_HANDLE, Failure> {
    let (name, mut properties) = properties(self.0);
    let trace = &mut properties.trace;
    trace.Wnode.Flags = WNODE_FLAG_TRACED_GUID;
    trace.Wnode.ClientContext = PERFORMANCE_COUNTER_CLOCK;
    trace.BufferSize = BUFFER_KILOBYTES;
    trace.MinimumBuffers = MIN_BUFFERS;
    trace.MaximumBuffers = MAX_BUFFERS;
    trace.FlushTimer = FLUSH_SECONDS;
    trace.LogFileMode = EVENT_TRACE_REAL_TIME_MODE | EVENT_TRACE_SYSTEM_LOGGER_MODE;
    trace.EnableFlags = EVENT_TRACE_FLAG_THREAD
      | EVENT_TRACE_FLAG_CSWITCH
      | EVENT_TRACE_FLAG_DISPATCHER
      | EVENT_TRACE_FLAG_DISK_IO
      | EVENT_TRACE_FLAG_MEMORY_HARD_FAULTS;

    let mut handle = CONTROLTRACE_HANDLE::default();
    let result = unsafe {
      StartTraceW(
        &mut handle,
        PCWSTR(name.as_ptr()),
        (&raw mut *properties).cast(),
      )
    };
    match result {
      ERROR_SUCCESS => Ok(handle),
      ERROR_ACCESS_DENIED => Err((CaptureRefusal::SessionDenied, "Access denied".into())),
      error => Err((
        CaptureRefusal::RecorderFailed,
        format!("The trace session did not start: {}", error.0),
      )),
    }
  }

  /// Adds the `Present` calls of every process to a started session.
  pub(super) fn add_present_events(handle: CONTROLTRACE_HANDLE) -> Result<(), Failure> {
    // An EVENT_FILTER_EVENT_ID: whether to include the events, their number, and
    // their IDs.
    let events = [
      1u16,
      4,
      PRESENT_START,
      PRESENT_STOP,
      PRESENT_MULTIPLANE_START,
      PRESENT_MULTIPLANE_STOP,
    ];
    let mut filter = EVENT_FILTER_DESCRIPTOR {
      Ptr: events.as_ptr() as u64,
      Size: size_of_val(&events) as u32,
      Type: EVENT_FILTER_TYPE_EVENT_ID,
    };
    let parameters = ENABLE_TRACE_PARAMETERS {
      Version: ENABLE_TRACE_PARAMETERS_VERSION_2,
      EnableFilterDesc: &raw mut filter,
      FilterDescCount: 1,
      ..Default::default()
    };
    let result = unsafe {
      EnableTraceEx2(
        handle,
        &DXGI,
        EVENT_CONTROL_CODE_ENABLE_PROVIDER.0,
        0,
        PRESENT_KEYWORD,
        0,
        0,
        Some(&parameters),
      )
    };
    if result != ERROR_SUCCESS {
      let reason = format!("The Present events were not enabled: {}", result.0);
      return Err((CaptureRefusal::RecorderFailed, reason));
    }
    Ok(())
  }

  /// The loss so far, or `None` when there is no session.
  pub(super) fn loss(&self) -> Option<EtwLoss> {
    control(self.0, EVENT_TRACE_CONTROL_QUERY)
  }

  /// Stops the session and returns its final loss.
  pub(super) fn stop(&self) -> Option<EtwLoss> {
    control(self.0, EVENT_TRACE_CONTROL_STOP)
  }
}

impl Drop for TraceSession {
  fn drop(&mut self) {
    self.stop();
  }
}

#[repr(C)]
struct Properties {
  trace: EVENT_TRACE_PROPERTIES,
  // Windows writes the session and log file names here.
  names: [[u16; 1024]; 2],
}

/// The name as Windows reads it, and properties with room for its answer.
fn properties(name: &str) -> (Vec<u16>, Box<Properties>) {
  let mut properties = Box::new(Properties {
    trace: EVENT_TRACE_PROPERTIES::default(),
    names: [[0; 1024]; 2],
  });
  let names = std::mem::offset_of!(Properties, names);
  properties.trace.Wnode.BufferSize = size_of::<Properties>() as u32;
  properties.trace.LoggerNameOffset = names as u32;
  properties.trace.LogFileNameOffset = (names + size_of::<[u16; 1024]>()) as u32;
  (name.encode_utf16().chain([0]).collect(), properties)
}

fn control(name: &str, code: EVENT_TRACE_CONTROL) -> Option<EtwLoss> {
  let (name, mut properties) = properties(name);

  let result = unsafe {
    ControlTraceW(
      CONTROLTRACE_HANDLE::default(),
      PCWSTR(name.as_ptr()),
      &mut *(&raw mut *properties).cast::<EVENT_TRACE_PROPERTIES>(),
      code,
    )
  };
  (result == ERROR_SUCCESS).then(|| EtwLoss {
    events: properties.trace.EventsLost.into(),
    buffers: u64::from(properties.trace.LogBuffersLost)
      + u64::from(properties.trace.RealTimeBuffersLost),
  })
}
