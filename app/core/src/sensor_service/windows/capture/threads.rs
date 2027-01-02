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
  CloseTrace, EVENT_HEADER_FLAG_32_BIT_HEADER, EVENT_RECORD, EVENT_TRACE_LOGFILEW,
  OpenTraceW, PROCESS_TRACE_MODE_EVENT_RECORD, PROCESS_TRACE_MODE_RAW_TIMESTAMP,
  PROCESS_TRACE_MODE_REAL_TIME, PROCESSTRACE_HANDLE, ProcessTrace,
};
use windows::Win32::System::Threading::{
  GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_TIME_CRITICAL,
};
use windows::core::PWSTR;

use super::session::{self, EtwLoss, TraceSession};
use super::target::{Selector, Verdict};
use super::{Failure, SharedSelector};
use crate::sensor_service::present_calls::{
  PresentCalls, PresentEvent, PresentEventKind,
};
use crate::sensor_service::protocol::*;
use crate::sensor_service::thread_history::{Event, EventKind, ReadKind, ThreadHistory};
use crate::utils::sync::lock_unpoisoned;

pub(super) const SESSION_NAME: &str = "HardwareVisualizerThreadCapture";
const BLOCK_EVENTS: usize = 4096;
/// About a million events, or 25 MB.
const MAX_QUEUED_BLOCKS: usize = 256;
/// Stands for every process that could not be checked. Windows has no such ID.
const UNCHECKED_PROCESS: u32 = u32::MAX;

pub(super) struct Shared {
  qpc_frequency: i64,
  history: ThreadHistory,
  etw: Option<EtwLoss>,
  dropped: Arc<AtomicU64>,
  unidentified: HashSet<u32>,
}

impl Shared {
  pub(super) fn new(qpc_frequency: i64) -> Self {
    Self {
      qpc_frequency,
      history: ThreadHistory::new(qpc_frequency),
      etw: None,
      dropped: Arc::default(),
      unidentified: HashSet::new(),
    }
  }

  pub(super) fn explain(
    &self,
    state: CaptureState,
    thread_id: u32,
    intervals: &[Interval],
  ) -> ThreadReport {
    let explain = |i: &Interval| self.history.explain(thread_id, i.from_qpc, i.to_qpc);
    ThreadReport {
      explanations: intervals.iter().map(explain).collect(),
      ..self.report(state)
    }
  }

  pub(super) fn active(&self, state: CaptureState, interval: Interval) -> ThreadReport {
    ThreadReport {
      active: self.history.active(interval.from_qpc, interval.to_qpc),
      ..self.report(state)
    }
  }

  fn report(&self, state: CaptureState) -> ThreadReport {
    ThreadReport {
      state,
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

pub(super) struct Recording {
  /// The thread that receives events and the one that reduces them.
  workers: [JoinHandle<()>; 2],
  session: TraceSession,
  shared: Arc<Mutex<Shared>>,
}

impl Recording {
  /// Also records the `Present` calls of the target into `calls`.
  pub(super) fn start(
    shared: &Arc<Mutex<Shared>>,
    calls: Option<&Arc<Mutex<PresentCalls>>>,
    selector: &SharedSelector,
  ) -> Result<Self, Failure> {
    let failed =
      |error: std::io::Error| (CaptureRefusal::RecorderFailed, error.to_string());
    let session = TraceSession::claim(SESSION_NAME);
    let trace = session.start_scheduler_events()?;
    if calls.is_some() {
      TraceSession::add_present_events(trace)?;
    }
    let (blocks, received) = mpsc::sync_channel::<Block>(MAX_QUEUED_BLOCKS);

    let (reduced, selector) = (Arc::clone(shared), Arc::clone(selector));
    let calls = calls.map(Arc::clone);
    let reduce = thread::Builder::new()
      .name("capture-reduce".into())
      .spawn(move || {
        for block in received {
          let mut selector = lock_unpoisoned(&selector);
          add(&mut lock_unpoisoned(&reduced), &mut selector, &block.events);
          if let Some(calls) = &calls {
            add_presents(&mut lock_unpoisoned(calls), &mut selector, &block);
          }
        }
      })
      .map_err(failed)?;

    let receiver = Receiver {
      block: Block::new(),
      blocks: Some(blocks),
      dropped: Arc::clone(&lock_unpoisoned(shared).dropped),
    };
    let (opened, is_open) = oneshot::channel();
    let receive = thread::Builder::new()
      .name("capture-events".into())
      .spawn(move || receive(receiver, opened))
      .map_err(failed)?;
    if is_open.blocking_recv() != Ok(true) {
      let reason = "The trace session could not be read".to_string();
      return Err((CaptureRefusal::RecorderFailed, reason));
    }

    Ok(Self {
      workers: [receive, reduce],
      session,
      shared: Arc::clone(shared),
    })
  }

  pub(super) fn is_running(&self) -> bool {
    let loss = self.session.loss();
    lock_unpoisoned(&self.shared).etw = loss;
    loss.is_some() && !self.workers.iter().any(JoinHandle::is_finished)
  }

  /// Stopping the session makes Windows deliver the last events.
  pub(super) fn finish(self) {
    let last = self.session.stop();
    for worker in self.workers {
      let _ = worker.join();
    }
    lock_unpoisoned(&self.shared).etw = last;
  }
}

fn add(shared: &mut Shared, selector: &mut Selector, events: &[Event]) {
  for &(mut event) in events {
    if let EventKind::Owner { process, .. } = &mut event.kind {
      match selector.check(*process, event.time) {
        Verdict::Target => shared.history.add_target(*process),
        Verdict::SameUser => shared.history.add_named(*process),
        Verdict::Other => {}
        Verdict::Unidentified => {
          shared.unidentified.insert(*process);
          // Windows can give the ID to another process, unlike the ID of a
          // checked one. The history must not take the two for the same.
          *process = UNCHECKED_PROCESS;
        }
      }
    }
    shared.history.add(event);
  }
}

fn add_presents(calls: &mut PresentCalls, selector: &mut Selector, block: &Block) {
  for event in &block.presents {
    if selector.check(event.process, event.time) == Verdict::Target {
      calls.add(*event);
    }
  }
  if let Some(event) = block.events.last() {
    calls.reach(event.time);
  }
}

/// Events in the order in which Windows delivered them.
struct Block {
  events: Vec<Event>,
  /// Apart from the others, because they are rare and larger.
  presents: Vec<PresentEvent>,
}

impl Block {
  fn new() -> Self {
    Self {
      events: Vec::with_capacity(BLOCK_EVENTS),
      presents: Vec::new(),
    }
  }

  fn len(&self) -> usize {
    self.events.len() + self.presents.len()
  }
}

struct Receiver {
  block: Block,
  /// `None` after the queue was full once.
  blocks: Option<mpsc::SyncSender<Block>>,
  dropped: Arc<AtomicU64>,
}

impl Receiver {
  fn push(&mut self, event: Event) {
    self.block.events.push(event);
    self.flush_if_full();
  }

  fn push_present(&mut self, event: PresentEvent) {
    self.block.presents.push(event);
    self.flush_if_full();
  }

  fn flush_if_full(&mut self) {
    if self.block.len() >= BLOCK_EVENTS {
      self.flush();
    }
  }

  /// Never waits. A wait here would make Windows lose events of every kind.
  fn flush(&mut self) {
    if self.block.len() == 0 {
      return;
    }
    let block = mem::replace(&mut self.block, Block::new());
    let events = block.len() as u64;
    let blocks = self.blocks.take();
    if blocks.as_ref().is_some_and(|b| b.try_send(block).is_ok()) {
      self.blocks = blocks;
    } else {
      // A lost event may have given a thread ID to another program, so nothing
      // after it is recorded. Without this sender, the recording ends.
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
    if provider == session::DXGI.data1 {
      let is_32_bit = u32::from(header.Flags) & EVENT_HEADER_FLAG_32_BIT_HEADER != 0;
      if let Some(kind) = decode_present(header.EventDescriptor.Id, is_32_bit, data) {
        receiver(record.UserContext).push_present(PresentEvent {
          time: header.TimeStamp,
          process: header.ProcessId,
          thread: header.ThreadId,
          kind,
        });
      }
    } else if let Some(kind) = decode(provider, header.EventDescriptor.Opcode, cpu, data)
    {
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

fn decode_present(id: u16, is_32_bit: bool, data: &[u8]) -> Option<PresentEventKind> {
  Some(match id {
    session::PRESENT_START | session::PRESENT_MULTIPLANE_START => {
      let swap_chain = if is_32_bit {
        u32::from_le_bytes(*data.first_chunk()?).into()
      } else {
        u64::from_le_bytes(*data.first_chunk()?)
      };
      PresentEventKind::Start { swap_chain }
    }
    session::PRESENT_STOP | session::PRESENT_MULTIPLANE_STOP => PresentEventKind::End,
    _ => return None,
  })
}

#[cfg(test)]
mod tests {
  use super::super::target::{self, qpc_frequency};
  use super::*;
  use crate::sensor_service::windows::capture::identity::current_process_identity;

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
  fn nothing_is_recorded_after_events_that_found_the_queue_full() {
    let (blocks, received) = mpsc::sync_channel(1);
    let shared = Shared {
      etw: Some(EtwLoss::default()),
      ..Shared::new(1)
    };
    let mut receiver = Receiver {
      block: Block::new(),
      blocks: Some(blocks),
      dropped: Arc::clone(&shared.dropped),
    };
    let mut push = |events| {
      for time in 0..events {
        receiver.push(event(time, run(0, 1, 2)));
      }
      receiver.flush();
    };
    push(BLOCK_EVENTS as i64 * 2);
    assert_eq!(received.try_recv().ok().unwrap().len(), BLOCK_EVENTS);
    // There is room again, but a lost event may have been a new owner.
    push(3);

    // This also ends the thread that reduces the events, and so the recording.
    assert_eq!(
      received.try_recv().err().unwrap(),
      mpsc::TryRecvError::Disconnected
    );
    let loss = shared.report(CaptureState::Recording).loss.unwrap();
    assert_eq!(loss.dropped_events, BLOCK_EVENTS as u64 + 3);
  }

  #[test]
  fn the_swap_chain_is_read_from_the_start_of_a_present_call() {
    // The first event of a probe on Windows 11 build 26300 had 24 bytes, and the
    // first eight were the swap chain that PresentMon reported.
    let mut data = vec![0; 24];
    data[..8].copy_from_slice(&0x213_C3FE_9650_u64.to_le_bytes());
    for id in [42, 55] {
      assert_eq!(
        decode_present(id, false, &data),
        Some(PresentEventKind::Start {
          swap_chain: 0x213_C3FE_9650
        })
      );
      assert_eq!(decode_present(id, false, &data[..7]), None);
    }
    for id in [43, 56] {
      assert_eq!(
        decode_present(id, false, &data[..4]),
        Some(PresentEventKind::End)
      );
    }
    assert_eq!(decode_present(44, false, &data), None);
  }

  /// Synthetic data. In a 32-bit program the address has 4 bytes, and the flags
  /// of the call follow it.
  #[test]
  fn the_swap_chain_of_a_32_bit_program_is_read_without_the_flags() {
    const ALLOW_TEARING: u32 = 0x200;
    let data = data(12, &[(0, 0x8123_4560), (4, ALLOW_TEARING)]);
    for id in [42, 55] {
      assert_eq!(
        decode_present(id, true, &data),
        Some(PresentEventKind::Start {
          swap_chain: 0x8123_4560
        })
      );
      assert_eq!(decode_present(id, true, &data[..3]), None);
    }
  }

  #[test]
  fn only_present_calls_of_the_callers_program_are_kept() {
    let own = std::env::current_exe().unwrap();
    let own = own.file_name().unwrap().to_str().unwrap().to_string();
    let process = std::process::id();
    let now = target::qpc();
    let present = |time, kind| PresentEvent {
      time,
      process,
      thread: 7,
      kind,
    };

    for (executable, thread) in [(own.as_str(), Some(7)), ("other.exe", None)] {
      let caller = current_process_identity().unwrap();
      let mut selector = Selector::new(caller, executable);
      let mut calls = PresentCalls::new(qpc_frequency());
      let block = Block {
        events: vec![event(now + qpc_frequency(), run(0, 1, 2))],
        presents: vec![
          present(now, PresentEventKind::Start { swap_chain: 5 }),
          present(now + 10, PresentEventKind::End),
        ],
      };
      add_presents(&mut calls, &mut selector, &block);
      assert!(calls.has_reached(now + 10));
      assert_eq!(calls.thread(process, 5, now + 10), thread);
    }
  }

  #[test]
  fn only_threads_of_the_callers_program_are_explained() {
    let own = std::env::current_exe().unwrap();
    let own = own.file_name().unwrap().to_str().unwrap().to_string();
    let now = target::qpc();
    let missing = u32::MAX - 3;
    let owner = |thread, process| event(now, EventKind::Owner { thread, process });

    for (executable, is_target) in [(own.as_str(), true), ("other.exe", false)] {
      let caller = current_process_identity().unwrap();
      let mut selector = Selector::new(caller, executable);
      let mut shared = Shared::new(qpc_frequency());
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
      assert_eq!(
        shared
          .report(CaptureState::Recording)
          .unidentified_processes,
        1
      );
    }
  }

  #[test]
  fn threads_of_an_earlier_process_do_not_pass_to_the_next_one_with_its_id() {
    let own = std::env::current_exe().unwrap();
    let own = own.file_name().unwrap().to_str().unwrap().to_string();
    let now = target::qpc();
    let owner = |time, thread| {
      let process = std::process::id();
      event(time, EventKind::Owner { thread, process })
    };

    for (executable, is_target) in [(own.as_str(), true), ("other.exe", false)] {
      let caller = current_process_identity().unwrap();
      let mut selector = Selector::new(caller, executable);
      let mut shared = Shared::new(qpc_frequency());
      // The first event is older than this process.
      let events = [
        owner(1, 1),
        owner(now, 2),
        event(now, run(0, 0, 1)),
        event(now, run(1, 0, 2)),
        event(now + 100, run(0, 1, 0)),
      ];
      add(&mut shared, &mut selector, &events);

      let work = |thread| shared.history.explain(thread, now, now + 100).parts[0].work;
      assert_eq!(work(1), ThreadWork::NotRecorded);
      assert_eq!(work(2) == ThreadWork::Running, is_target);
    }
  }

  #[test]
  fn a_program_of_the_caller_that_took_the_processor_is_identified() {
    let own = std::process::id();
    let caller = current_process_identity().unwrap();
    let another_session = caller.clone().in_session(u32::MAX);

    for (caller, named) in [(caller, true), (another_session, false)] {
      let mut selector = Selector::new(caller, "other.exe");
      let mut shared = Shared::new(qpc_frequency());
      // Stands for a process that the selector accepted as a target.
      const TARGET: u32 = u32::MAX - 7;
      shared.history.add_target(TARGET);
      let now = target::qpc();
      let owner = |thread, process| event(now, EventKind::Owner { thread, process });
      shared.history.add(owner(1, TARGET));
      let ready = EventKind::Switch {
        cpu: 0,
        old: 1,
        new: 2,
        old_state: 0,
        wait_reason: 0,
      };
      let events = [
        owner(2, own),
        event(now, ready),
        event(now + 100, run(0, 2, 1)),
      ];
      add(&mut shared, &mut selector, &events);

      let used = shared.history.explain(1, now, now + 100).while_ready;
      if named {
        assert_eq!((used.programs, used.others), (vec![(own, 100)], 0));
      } else {
        assert_eq!((used.programs, used.others), (Vec::new(), 100));
      }
    }
  }
}
