use windows::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_SUCCESS};
use windows::Win32::System::Diagnostics::Etw::{
  CONTROLTRACE_HANDLE, ControlTraceW, EVENT_TRACE_CONTROL, EVENT_TRACE_CONTROL_QUERY,
  EVENT_TRACE_CONTROL_STOP, EVENT_TRACE_FLAG_CSWITCH, EVENT_TRACE_FLAG_DISK_IO,
  EVENT_TRACE_FLAG_DISPATCHER, EVENT_TRACE_FLAG_MEMORY_HARD_FAULTS,
  EVENT_TRACE_FLAG_THREAD, EVENT_TRACE_PROPERTIES, EVENT_TRACE_REAL_TIME_MODE,
  EVENT_TRACE_SYSTEM_LOGGER_MODE, StartTraceW, WNODE_FLAG_TRACED_GUID,
};
use windows::core::PCWSTR;

use super::Failure;
use crate::sensor_service::protocol::CaptureRefusal;

// The sizes that lost no event in the recordings of #3215.
const BUFFER_KILOBYTES: u32 = 256;
const MIN_BUFFERS: u32 = 128;
const MAX_BUFFERS: u32 = 512;
/// How late the events of a quiet processor can arrive.
const FLUSH_SECONDS: u32 = 1;
const PERFORMANCE_COUNTER_CLOCK: u32 = 1;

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
  pub(super) fn start_scheduler_events(&self) -> Result<(), Failure> {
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
      ERROR_SUCCESS => Ok(()),
      ERROR_ACCESS_DENIED => Err((CaptureRefusal::SessionDenied, "Access denied".into())),
      error => Err((
        CaptureRefusal::RecorderFailed,
        format!("The trace session did not start: {}", error.0),
      )),
    }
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
