//! A real-time trace session that receives chosen events of chosen providers.
use std::{ffi::c_void, mem::{size_of, zeroed}, ptr::null};
use windows_sys::{core::GUID, Win32::System::Diagnostics::Etw::*};

#[repr(C)]
struct Props { p: EVENT_TRACE_PROPERTIES, name: [u16; 128] }

pub fn wide(s: &str) -> Vec<u16> { s.encode_utf16().chain([0]).collect() }

fn props(buffer_kb: u32, buffers: (u32, u32)) -> Props {
  unsafe {
    let mut p: Props = zeroed();
    p.p.Wnode.BufferSize = size_of::<Props>() as u32;
    p.p.Wnode.Flags = WNODE_FLAG_TRACED_GUID;
    p.p.Wnode.ClientContext = 1; // QPC
    p.p.BufferSize = buffer_kb;
    (p.p.MinimumBuffers, p.p.MaximumBuffers) = buffers;
    p.p.FlushTimer = 1;
    p.p.LogFileMode = EVENT_TRACE_REAL_TIME_MODE;
    p.p.LoggerNameOffset = size_of::<EVENT_TRACE_PROPERTIES>() as u32;
    p
  }
}

/// Returns the result code, and the lost events and lost buffers.
fn control(name: &str, code: u32) -> (u32, u32, u32) {
  let mut p = props(0, (0, 0));
  let rc = unsafe { ControlTraceW(zeroed(), wide(name).as_ptr(), &mut p.p, code) };
  (rc, p.p.EventsLost, p.p.RealTimeBuffersLost)
}
pub fn exists(name: &str) -> bool { control(name, EVENT_TRACE_CONTROL_QUERY).0 == 0 }
pub fn stop(name: &str) -> (u32, u32, u32) { control(name, EVENT_TRACE_CONTROL_STOP) }

#[derive(Clone)]
pub struct Provider<'a> { pub guid: GUID, pub level: u8, pub any: u64, pub ids: &'a [u16], pub pid: Option<u32>, pub capture_state: &'a [u16] }

pub struct Session { name: String, handle: CONTROLTRACE_HANDLE, stopped: bool }

impl Session {
  pub fn start(name: &str, buffer_kb: u32, buffers: (u32, u32)) -> Result<Session, String> {
    let mut handle: CONTROLTRACE_HANDLE = unsafe { zeroed() };
    match unsafe { StartTraceW(&mut handle, wide(name).as_ptr(), &mut props(buffer_kb, buffers).p) } {
      0 => Ok(Session { name: name.into(), handle, stopped: false }),
      5 => Err("no rights to start a trace session (5)".into()),
      183 => Err(format!("a session named {name} already exists, and it is left alone (183)")),
      rc => Err(format!("the session did not start ({rc})")),
    }
  }
  pub fn enable(&self, p: &Provider) -> Result<(), String> {
    for (code, ids) in [(EVENT_CONTROL_CODE_ENABLE_PROVIDER, p.ids), (EVENT_CONTROL_CODE_CAPTURE_STATE, p.capture_state)] {
      if code == EVENT_CONTROL_CODE_CAPTURE_STATE && ids.is_empty() { continue; }
      // EVENT_FILTER_EVENT_ID: FilterIn, Reserved, Count, Events
      let list: Vec<u16> = [1u16, ids.len() as u16].into_iter().chain(ids.iter().copied()).collect();
      let pid = p.pid.unwrap_or(0);
      let mut filters = Vec::new();
      if !ids.is_empty() { filters.push(EVENT_FILTER_DESCRIPTOR { Ptr: list.as_ptr() as u64, Size: (list.len() * 2) as u32, Type: EVENT_FILTER_TYPE_EVENT_ID }); }
      if p.pid.is_some() { filters.push(EVENT_FILTER_DESCRIPTOR { Ptr: &pid as *const u32 as u64, Size: 4, Type: EVENT_FILTER_TYPE_PID }); }
      let mut params: ENABLE_TRACE_PARAMETERS = unsafe { zeroed() };
      params.Version = ENABLE_TRACE_PARAMETERS_VERSION_2;
      params.EnableProperty = if ids.is_empty() { 0 } else { EVENT_ENABLE_PROPERTY_IGNORE_KEYWORD_0 };
      params.EnableFilterDesc = filters.as_mut_ptr();
      params.FilterDescCount = filters.len() as u32;
      let rc = unsafe { EnableTraceEx2(self.handle, &p.guid, code, p.level, p.any, 0, 0, if filters.is_empty() { null() } else { &params }) };
      if rc != 0 { return Err(format!("provider {:08x} was not enabled ({rc})", p.guid.data1)); }
    }
    Ok(())
  }
  /// Calls `on` for every event on its own thread until the session stops.
  pub fn read<T: Send + 'static>(&self, state: T, on: fn(&mut T, &EVENT_RECORD)) -> Result<std::thread::JoinHandle<T>, String> {
    struct Ctx<T> { state: T, on: fn(&mut T, &EVENT_RECORD) }
    unsafe extern "system" fn call<T>(r: *mut EVENT_RECORD) { let c = &mut *((*r).UserContext as *mut Ctx<T>); (c.on)(&mut c.state, &*r); }
    let mut name = wide(&self.name);
    let ctx = Box::into_raw(Box::new(Ctx { state, on })) as usize;
    let handle = unsafe {
      let mut log: EVENT_TRACE_LOGFILEW = zeroed();
      log.LoggerName = name.as_mut_ptr();
      log.Anonymous1.ProcessTraceMode = PROCESS_TRACE_MODE_REAL_TIME | PROCESS_TRACE_MODE_EVENT_RECORD | PROCESS_TRACE_MODE_RAW_TIMESTAMP;
      log.Anonymous2.EventRecordCallback = Some(call::<T>);
      log.Context = ctx as *mut c_void;
      OpenTraceW(&mut log).Value
    };
    if handle == u64::MAX { drop(unsafe { Box::from_raw(ctx as *mut Ctx<T>) }); return Err("the session could not be read".into()); }
    Ok(std::thread::spawn(move || unsafe {
      let h = PROCESSTRACE_HANDLE { Value: handle };
      ProcessTrace(&h, 1, null(), null());
      CloseTrace(h);
      Box::from_raw(ctx as *mut Ctx<T>).state
    }))
  }
  /// Lost events and lost buffers.
  pub fn finish(mut self) -> (u32, u32) { self.stopped = true; let r = stop(&self.name); (r.1, r.2) }
}
impl Drop for Session { fn drop(&mut self) { if !self.stopped { stop(&self.name); } } }
