use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Diagnostics::Etw::{
  CONTROLTRACE_HANDLE, ControlTraceW, EVENT_TRACE_CONTROL, EVENT_TRACE_CONTROL_QUERY,
  EVENT_TRACE_CONTROL_STOP, EVENT_TRACE_PROPERTIES,
};
use windows::core::PCWSTR;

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

fn control(name: &str, code: EVENT_TRACE_CONTROL) -> Option<EtwLoss> {
  let name = name.encode_utf16().chain([0]).collect::<Vec<_>>();
  let mut properties = Box::new(Properties {
    trace: EVENT_TRACE_PROPERTIES::default(),
    names: [[0; 1024]; 2],
  });
  let names = std::mem::offset_of!(Properties, names);
  properties.trace.Wnode.BufferSize = size_of::<Properties>() as u32;
  properties.trace.LoggerNameOffset = names as u32;
  properties.trace.LogFileNameOffset = (names + size_of::<[u16; 1024]>()) as u32;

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
