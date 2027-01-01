//! Scheduler, page read and drive read events, kept as a short history.
//!
//! The service reads these events itself. The thread that receives them only
//! copies them, so that a slow reduction does not make Windows drop any.

use std::collections::HashSet;
use std::ffi::c_void;
use std::mem;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::{self, JoinHandle};

use tokio::sync::oneshot;
use windows::Win32::System::Diagnostics::Etw::{
  CloseTrace, EVENT_RECORD, EVENT_TRACE_LOGFILEW, OpenTraceW,
  PROCESS_TRACE_MODE_EVENT_RECORD, PROCESS_TRACE_MODE_RAW_TIMESTAMP,
  PROCESS_TRACE_MODE_REAL_TIME, PROCESSTRACE_HANDLE, ProcessTrace,
};
use windows::Win32::System::Threading::{
  GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_TIME_CRITICAL,
};
use windows::core::PWSTR;

use super::session::{EtwLoss, TraceSession};
use super::target::{self, Selector, Verdict};
use super::{Capture, CaptureSlot, EndSignals, Started};
use crate::sensor_service::protocol::*;
use crate::sensor_service::thread_history::{Event, EventKind, ReadKind, ThreadHistory};
use crate::sensor_service::windows::security::Identity;
use crate::utils::sync::lock_unpoisoned;

pub(super) const SESSION_NAME: &str = "HardwareVisualizerThreadCapture";
const BLOCK_EVENTS: usize = 4096;
/// About a million events, or 25 MB.
const MAX_QUEUED_BLOCKS: usize = 256;

pub(in super::super) type ThreadCapture = Capture<Shared>;

impl CaptureSlot {
  pub(in super::super) async fn start_threads(
    &self,
    caller: Identity,
    executable: String,
  ) -> Result<ThreadCapture, CaptureRefusal> {
    let shared = Shared::new(target::qpc_frequency());
    self
      .start("thread-capture", shared, move |shared, stop, started| {
        supervise(caller, &executable, shared, stop, started);
      })
      .await
  }
}

impl ThreadCapture {
  pub(in super::super) async fn status(&self) -> Result<ThreadReport, String> {
    self.answer(|_, _| {}).await
  }

  pub(in super::super) async fn explain(
    &self,
    thread_id: u32,
    intervals: Vec<Interval>,
  ) -> Result<ThreadReport, String> {
    self
      .answer(move |history, report| {
        report.explanations = intervals
          .iter()
          .map(|i| history.explain(thread_id, i.from_qpc, i.to_qpc))
          .collect();
      })
      .await
  }

  pub(in super::super) async fn active(
    &self,
    interval: Interval,
  ) -> Result<ThreadReport, String> {
    self
      .answer(move |history, report| {
        report.active = history.active(interval.from_qpc, interval.to_qpc);
      })
      .await
  }

  /// Long intervals take milliseconds, which must not delay sensor requests.
  async fn answer(
    &self,
    question: impl FnOnce(&ThreadHistory, &mut ThreadReport) + Send + 'static,
  ) -> Result<ThreadReport, String> {
    let shared = Arc::clone(&self.shared);
    tokio::task::spawn_blocking(move || {
      let shared = lock_unpoisoned(&shared);
      let mut report = shared.report();
      question(&shared.history, &mut report);
      report
    })
    .await
    .map_err(|e| e.to_string())
  }
}

pub(in super::super) struct Shared {
  qpc_frequency: i64,
  end: Option<CaptureEnd>,
  history: ThreadHistory,
  etw: Option<EtwLoss>,
  dropped: Arc<AtomicU64>,
  unidentified: HashSet<u32>,
}

impl Shared {
  fn new(qpc_frequency: i64) -> Self {
    Self {
      qpc_frequency,
      end: None,
      history: ThreadHistory::new(qpc_frequency),
      etw: None,
      dropped: Arc::default(),
      unidentified: HashSet::new(),
    }
  }

  fn report(&self) -> ThreadReport {
    ThreadReport {
      state: self
        .end
        .map_or(CaptureState::Recording, CaptureState::Ended),
      qpc_frequency: self.qpc_frequency,
      covered: self
        .history
        .covered()
        .map(|(from_qpc, to_qpc)| Interval { from_qpc, to_qpc }),
      loss: self.etw.map(|etw| ThreadLoss {
        etw_events: etw.events,
        etw_buffers: etw.buffers,
        dropped_events: self.dropped.load(Ordering::Relaxed),
      }),
      unidentified_processes: self.unidentified.len() as u64,
      explanations: Vec::new(),
      active: Vec::new(),
    }
  }
}

fn supervise(
  caller: Identity,
  executable: &str,
  shared: &Arc<Mutex<Shared>>,
  stop: &mpsc::Receiver<()>,
  started: Started,
) {
  let signals = EndSignals::new(stop);
  // Declared before the recording, so that it is stopped after it on a panic.
  let session = TraceSession::claim(SESSION_NAME);
  let selector = Selector::new(caller, executable);
  let recording = match record(&session, selector, shared) {
    Ok(recording) => recording,
    Err((refusal, detail)) => {
      crate::log_warn!("thread_capture_refused", "threads::supervise", Some(detail));
      let _ = started.send(Err(refusal));
      return;
    }
  };

  let end = if started.send(Ok(())).is_err() {
    // The client has gone.
    CaptureEnd::Stopped
  } else {
    signals.wait(|| {
      let loss = session.loss();
      lock_unpoisoned(shared).etw = loss;
      loss.is_some() && !recording.iter().any(JoinHandle::is_finished)
    })
  };

  // Stopping the session makes Windows deliver the last events.
  let last = session.stop();
  for thread in recording {
    let _ = thread.join();
  }

  let mut shared = lock_unpoisoned(shared);
  shared.etw = last;
  shared.end = Some(end);
}

/// Starts the thread that receives events and the one that reduces them.
fn record(
  session: &TraceSession,
  mut selector: Selector,
  shared: &Arc<Mutex<Shared>>,
) -> Result<[JoinHandle<()>; 2], (CaptureRefusal, String)> {
  let failed =
    |error: std::io::Error| (CaptureRefusal::RecorderFailed, error.to_string());
  session.start_scheduler_events()?;
  let (blocks, received) = mpsc::sync_channel::<Vec<Event>>(MAX_QUEUED_BLOCKS);

  let reduced = Arc::clone(shared);
  let reduce = thread::Builder::new()
    .name("thread-capture-reduce".into())
    .spawn(move || {
      for block in received {
        add(&mut lock_unpoisoned(&reduced), &mut selector, &block);
      }
    })
    .map_err(failed)?;

  let receiver = Receiver {
    block: Vec::with_capacity(BLOCK_EVENTS),
    blocks,
    dropped: Arc::clone(&lock_unpoisoned(shared).dropped),
  };
  let (opened, is_open) = oneshot::channel();
  let receive = thread::Builder::new()
    .name("thread-capture-events".into())
    .spawn(move || receive(receiver, opened))
    .map_err(failed)?;
  if is_open.blocking_recv() != Ok(true) {
    let reason = "The trace session could not be read".to_string();
    return Err((CaptureRefusal::RecorderFailed, reason));
  }

  Ok([receive, reduce])
}

fn add(shared: &mut Shared, selector: &mut Selector, events: &[Event]) {
  for event in events {
    if let EventKind::Owner { process, .. } = event.kind {
      match selector.check(process, event.time) {
        Verdict::Target => shared.history.add_target(process),
        Verdict::Other => {}
        Verdict::Unidentified => {
          shared.unidentified.insert(process);
        }
      }
    }
    shared.history.add(*event);
  }
}

struct Receiver {
  block: Vec<Event>,
  blocks: mpsc::SyncSender<Vec<Event>>,
  dropped: Arc<AtomicU64>,
}

impl Receiver {
  fn push(&mut self, event: Event) {
    self.block.push(event);
    if self.block.len() >= BLOCK_EVENTS {
      self.flush();
    }
  }

  /// Never waits. A wait here would make Windows lose events of every kind.
  fn flush(&mut self) {
    if self.block.is_empty() {
      return;
    }
    let block = mem::replace(&mut self.block, Vec::with_capacity(BLOCK_EVENTS));
    let events = block.len() as u64;
    if self.blocks.try_send(block).is_err() {
      self.dropped.fetch_add(events, Ordering::Relaxed);
    }
  }
}

/// Returns when the session has ended and every event was handed over.
fn receive(mut receiver: Receiver, opened: oneshot::Sender<bool>) {
  let mut name = SESSION_NAME.encode_utf16().chain([0]).collect::<Vec<_>>();
  let mut source = EVENT_TRACE_LOGFILEW {
    LoggerName: PWSTR(name.as_mut_ptr()),
    BufferCallback: Some(on_buffer),
    Context: (&raw mut receiver).cast(),
    ..Default::default()
  };
  source.Anonymous1.ProcessTraceMode = PROCESS_TRACE_MODE_REAL_TIME
    | PROCESS_TRACE_MODE_EVENT_RECORD
    | PROCESS_TRACE_MODE_RAW_TIMESTAMP;
  source.Anonymous2.EventRecordCallback = Some(on_event);

  unsafe {
    let trace = OpenTraceW(&mut source);
    let is_open = trace.Value != INVALID_TRACE.Value;
    let _ = opened.send(is_open);
    if !is_open {
      return;
    }
    // Under full load, this thread must run before the buffers are full.
    let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL);
    let _ = ProcessTrace(&[trace], None, None);
    let _ = CloseTrace(trace);
  }
  receiver.flush();
}

const INVALID_TRACE: PROCESSTRACE_HANDLE = PROCESSTRACE_HANDLE { Value: u64::MAX };

// The callbacks run on the thread of `receive`, one at a time, while `receiver`
// is alive and not used elsewhere.

unsafe extern "system" fn on_event(record: *mut EVENT_RECORD) {
  unsafe {
    let record = &*record;
    let data = if record.UserData.is_null() {
      &[]
    } else {
      std::slice::from_raw_parts(
        record.UserData.cast::<u8>(),
        record.UserDataLength.into(),
      )
    };
    let header = &record.EventHeader;
    let cpu = record.BufferContext.Anonymous.ProcessorIndex;
    let provider = header.ProviderId.data1;
    if let Some(kind) = decode(provider, header.EventDescriptor.Opcode, cpu, data) {
      receiver(record.UserContext).push(Event {
        time: header.TimeStamp,
        kind,
      });
    }
  }
}

/// Hands over what a buffer of Windows held, so that a quiet PC does not delay
/// events until a block is full.
unsafe extern "system" fn on_buffer(source: *mut EVENT_TRACE_LOGFILEW) -> u32 {
  unsafe { receiver((*source).Context).flush() };
  const CONTINUE: u32 = 1;
  CONTINUE
}

unsafe fn receiver<'a>(context: *mut c_void) -> &'a mut Receiver {
  unsafe { &mut *context.cast() }
}

// The first part of the class GUID and the event types that Microsoft documents
// for the kernel's Thread, DiskIo and PageFault events.
const THREAD: u32 = 0x3d6f_a8d1;
const PAGE_FAULT: u32 = 0x3d6f_a8d3;
const DISK_IO: u32 = 0x3d6f_a8d4;

/// Reads the fields this needs. The layouts are those of 64-bit Windows.
fn decode(provider: u32, opcode: u8, cpu: u16, data: &[u8]) -> Option<EventKind> {
  let number = |at: usize| {
    let bytes = data.get(at..at + 4)?;
    Some(u32::from_le_bytes(bytes.try_into().ok()?))
  };

  Some(match (provider, opcode) {
    // A start, or a thread that existed before the recording.
    (THREAD, 1 | 3) => EventKind::Owner {
      process: number(0)?,
      thread: number(4)?,
    },
    (THREAD, 36) => EventKind::Switch {
      cpu,
      new: number(0)?,
      old: number(4)?,
      wait_reason: *data.get(12)?,
      old_state: *data.get(14)?,
    },
    (THREAD, 50) => EventKind::Ready {
      cpu,
      thread: number(0)?,
      by_interrupt: data.get(6)? & 1 != 0,
    },
    (DISK_IO, 10) => EventKind::Read {
      thread: number(48)?,
      kind: ReadKind::Storage,
    },
    (PAGE_FAULT, 32) => EventKind::Read {
      thread: number(32)?,
      kind: ReadKind::Page,
    },
    _ => return None,
  })
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::sensor_service::windows::security::current_process_identity;

  /// Synthetic data. Each field has its position in Microsoft's documentation of
  /// the CSwitch, ReadyThread, Thread_TypeGroup1, DiskIo_TypeGroup1 and
  /// PageFault_HardFault classes, with 64-bit pointers.
  fn data(length: usize, fields: &[(usize, u32)]) -> Vec<u8> {
    let mut data = vec![0; length];
    for &(at, value) in fields {
      data[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }
    data
  }

  #[test]
  fn fields_are_read_at_their_documented_positions() {
    let mut switch = data(24, &[(0, 11), (4, 22)]);
    switch[12] = 6;
    switch[14] = 5;
    let mut ready = data(8, &[(0, 33)]);
    ready[6] = 1;

    let text = |provider, opcode, data: &[u8]| {
      format!("{:?}", decode(provider, opcode, 7, data).unwrap())
    };
    assert_eq!(
      text(THREAD, 36, &switch),
      "Switch { cpu: 7, old: 22, new: 11, old_state: 5, wait_reason: 6 }"
    );
    assert_eq!(
      text(THREAD, 50, &ready),
      "Ready { cpu: 7, thread: 33, by_interrupt: true }"
    );
    for start in [1, 3] {
      assert_eq!(
        text(THREAD, start, &data(8, &[(0, 44), (4, 55)])),
        "Owner { thread: 55, process: 44 }"
      );
    }
    assert_eq!(
      text(DISK_IO, 10, &data(52, &[(48, 66)])),
      "Read { thread: 66, kind: Storage }"
    );
    assert_eq!(
      text(PAGE_FAULT, 32, &data(40, &[(32, 77)])),
      "Read { thread: 77, kind: Page }"
    );
    assert!(decode(DISK_IO, 11, 0, &data(52, &[])).is_none(), "a write");
  }

  #[test]
  fn an_event_that_is_too_short_is_skipped() {
    for (provider, opcode, needed) in [
      (THREAD, 1, 8),
      (THREAD, 36, 15),
      (THREAD, 50, 7),
      (DISK_IO, 10, 52),
      (PAGE_FAULT, 32, 36),
    ] {
      for length in 0..needed {
        assert!(decode(provider, opcode, 0, &vec![0; length]).is_none());
      }
      assert!(decode(provider, opcode, 0, &vec![0; needed]).is_some());
    }
  }

  fn event(time: i64, kind: EventKind) -> Event {
    Event { time, kind }
  }

  fn run(cpu: u16, old: u32, new: u32) -> EventKind {
    EventKind::Switch {
      cpu,
      old,
      new,
      old_state: 5,
      wait_reason: 0,
    }
  }

  #[test]
  fn events_that_find_the_queue_full_are_counted_as_loss() {
    let (blocks, received) = mpsc::sync_channel(1);
    let shared = Shared {
      etw: Some(EtwLoss::default()),
      ..Shared::new(1)
    };
    let mut receiver = Receiver {
      block: Vec::new(),
      blocks,
      dropped: Arc::clone(&shared.dropped),
    };
    for time in 0..BLOCK_EVENTS as i64 * 2 + 3 {
      receiver.push(event(time, run(0, 1, 2)));
    }
    receiver.flush();
    receiver.flush();

    assert_eq!(received.try_recv().unwrap().len(), BLOCK_EVENTS);
    assert!(received.try_recv().is_err());
    let loss = shared.report().loss.unwrap();
    assert_eq!(loss.dropped_events, BLOCK_EVENTS as u64 + 3);
  }

  #[test]
  fn only_threads_of_the_callers_program_are_explained() {
    let own = std::env::current_exe().unwrap();
    let own = own.file_name().unwrap().to_str().unwrap().to_string();
    let now = {
      let mut now = 0;
      unsafe {
        windows::Win32::System::Performance::QueryPerformanceCounter(&mut now).unwrap();
      }
      now
    };
    let missing = u32::MAX - 3;
    let owner = |thread, process| event(now, EventKind::Owner { thread, process });

    for (executable, is_target) in [(own.as_str(), true), ("other.exe", false)] {
      let mut selector = Selector::new(current_process_identity().unwrap(), executable);
      let mut shared = Shared::new(target::qpc_frequency());
      let events = [
        owner(1, std::process::id()),
        owner(2, missing),
        owner(3, missing),
        event(now, run(0, 0, 1)),
        event(now, run(1, 0, 2)),
        event(now + 100, run(0, 1, 0)),
      ];
      add(&mut shared, &mut selector, &events);

      let work = |thread| shared.history.explain(thread, now, now + 100).parts[0].work;
      assert_eq!(work(1) == ThreadWork::Running, is_target);
      assert_eq!(work(2), ThreadWork::NotRecorded);
      assert_eq!(shared.report().unidentified_processes, 1);
    }
  }
}
