//! Frame capture for one client at a time.
//!
//! Each capture has its own threads and never takes the sensor provider gate,
//! so a slow or failed recorder cannot delay sensor readings.

mod recorder;
mod session;
mod target;

use std::collections::{HashMap, VecDeque};
use std::fs::File;
use std::io::Read;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use tokio::sync::{OwnedSemaphorePermit, Semaphore, oneshot, watch};

use super::security::Identity;
use crate::sensor_service::frame_rows::{Line, OutputReader};
use crate::sensor_service::protocol::*;
use crate::utils::sync::lock_unpoisoned;
use recorder::Recorder;
use session::{EtwLoss, TraceSession};
use target::{Selector, Verdict};

/// How often a capture checks for a stop, a suspend or a failed recorder.
const POLL: Duration = Duration::from_millis(100);
const MAX_DURATION: Duration = Duration::from_secs(30 * 60);
/// Several seconds of a very fast application between two reads.
const MAX_QUEUED_FRAMES: usize = 16_384;
/// PresentMon's rows join up to the tick. This leaves room for rounding only.
const ROW_JOIN_TOLERANCE: Duration = Duration::from_micros(2);
/// PresentMon prints its own loss once per second.
const RECORDER_STATUS_MAX_AGE: Duration = Duration::from_secs(5);

static SUSPENDS: AtomicU64 = AtomicU64::new(0);

/// Ends a running capture. Called from the service control handler, so it only
/// leaves a mark that the capture thread sees.
pub(super) fn suspend() {
  SUSPENDS.fetch_add(1, Ordering::AcqRel);
}

/// A trace session outlives the process that made it. This removes one that a
/// crashed service left behind.
pub(super) fn remove_leftover_session() {
  TraceSession::claim();
}

pub(super) struct CaptureSlot(Arc<Semaphore>);

impl CaptureSlot {
  pub(super) fn new() -> Self {
    Self(Arc::new(Semaphore::new(1)))
  }

  pub(super) async fn start(
    &self,
    caller: Identity,
    executable: String,
  ) -> Result<Capture, CaptureRefusal> {
    let permit = Arc::clone(&self.0)
      .try_acquire_owned()
      .map_err(|_| CaptureRefusal::Busy)?;
    let (stop, stop_requested) = mpsc::channel();
    let (started, start_result) = oneshot::channel();
    let (ended, has_ended) = watch::channel(false);
    let shared = Arc::new(Mutex::new(Shared::new(target::qpc_frequency())));

    let state = Arc::clone(&shared);
    thread::Builder::new()
      .name("frame-capture".into())
      .spawn(move || {
        // Dropped last, so the next capture starts only after this one is gone.
        let _permit: OwnedSemaphorePermit = permit;
        let _ended = ended;
        supervise(caller, &executable, &state, &stop_requested, started);
      })
      .map_err(|_| CaptureRefusal::RecorderFailed)?;

    start_result
      .await
      .unwrap_or(Err(CaptureRefusal::RecorderFailed))?;
    Ok(Capture {
      _stop: stop,
      shared,
      ended: has_ended,
    })
  }

  /// Waits until no capture is left, so the service does not stop before one
  /// has removed its trace session.
  pub(super) async fn wait_until_free(&self, limit: Duration) {
    let _ = tokio::time::timeout(limit, self.0.acquire()).await;
  }
}

/// A capture owned by one connection. Dropping it stops the capture.
pub(super) struct Capture {
  _stop: mpsc::Sender<()>,
  shared: Arc<Mutex<Shared>>,
  ended: watch::Receiver<bool>,
}

impl Capture {
  pub(super) fn read(&self) -> FrameBatch {
    lock_unpoisoned(&self.shared).batch()
  }

  /// Stops recording and waits for the last rows.
  pub(super) async fn stop(&mut self) {
    let _ = self._stop.send(());
    // The sender is dropped, which is an error here, when the thread ends.
    while self.ended.changed().await.is_ok() {}
  }
}

struct Shared {
  qpc_frequency: i64,
  end: Option<CaptureEnd>,
  ended_at: Option<Instant>,
  /// Each row, and whether it fails to join up with the one before it.
  frames: VecDeque<(FrameSample, bool)>,
  /// Where the last row of each process and swap chain ended. `None` when that
  /// row had no length.
  row_ends: HashMap<(u32, u64), Option<i64>>,
  etw: Option<EtwLoss>,
  overflowed: Option<(u64, Instant)>,
  unread: u64,
  unidentified: u64,
  malformed: u64,
  unknown_layout: bool,
}

impl Shared {
  fn new(qpc_frequency: i64) -> Self {
    Self {
      qpc_frequency,
      end: None,
      ended_at: None,
      frames: VecDeque::new(),
      row_ends: HashMap::new(),
      etw: None,
      overflowed: None,
      unread: 0,
      unidentified: 0,
      malformed: 0,
      unknown_layout: false,
    }
  }

  fn push(&mut self, frame: FrameSample) {
    if self.frames.len() >= MAX_QUEUED_FRAMES {
      self.unread += 1;
      return;
    }
    let ticks = |seconds: f64| (seconds * self.qpc_frequency as f64).round() as i64;
    let end = frame
      .frame_ms
      .map(|ms| frame.start_qpc + ticks(f64::from(ms) / 1e3));
    let previous = self
      .row_ends
      .insert((frame.process_id, frame.swap_chain), end);
    let is_break = previous.is_some_and(|end| {
      end.is_none_or(|end| {
        frame.start_qpc.abs_diff(end) > ticks(ROW_JOIN_TOLERANCE.as_secs_f64()) as u64
      })
    });
    self.frames.push_back((frame, is_break));
  }

  fn loss(&self) -> Option<FrameLoss> {
    let etw = self.etw?;
    let (overflowed_presents, reported) = self.overflowed?;
    let until = self.ended_at.unwrap_or_else(Instant::now);
    if until.saturating_duration_since(reported) > RECORDER_STATUS_MAX_AGE {
      return None;
    }
    Some(FrameLoss {
      etw_events: etw.events,
      etw_buffers: etw.buffers,
      overflowed_presents,
      unread_frames: self.unread,
    })
  }

  fn batch(&mut self) -> FrameBatch {
    let count = self.frames.len().min(MAX_BATCH_FRAMES);
    let (frames, is_break): (Vec<_>, Vec<_>) = self.frames.drain(..count).unzip();
    let breaks = is_break
      .iter()
      .enumerate()
      .filter_map(|(i, is_break)| is_break.then_some(i))
      .collect();
    FrameBatch {
      state: self
        .end
        .map_or(CaptureState::Recording, CaptureState::Ended),
      qpc_frequency: self.qpc_frequency,
      frames,
      breaks,
      remaining: self.frames.len(),
      loss: self.loss(),
      unidentified_rows: self.unidentified,
      malformed_rows: self.malformed,
    }
  }
}

fn supervise(
  caller: Identity,
  executable: &str,
  shared: &Arc<Mutex<Shared>>,
  stop: &mpsc::Receiver<()>,
  started: oneshot::Sender<Result<(), CaptureRefusal>>,
) {
  let suspends = SUSPENDS.load(Ordering::Acquire);
  // Declared before the recorder, so that it is stopped after it on a panic.
  let session = TraceSession::claim();
  let mut recorder = match Recorder::start(&session) {
    Ok(recorder) => recorder,
    Err((refusal, detail)) => {
      crate::log_warn!("frame_capture_refused", "capture::supervise", Some(detail));
      let _ = started.send(Err(refusal));
      return;
    }
  };

  let output = recorder.take_output();
  let rows = Arc::clone(shared);
  let selector = Selector::new(caller, executable);
  let reader = thread::Builder::new()
    .name("frame-capture-rows".into())
    .spawn(move || read_rows(output, selector, &rows));

  let end = match reader {
    // The client has gone if nobody waits for the result.
    Ok(_) if started.send(Ok(())).is_err() => CaptureEnd::Stopped,
    Ok(_) => wait_for_end(&recorder, &session, shared, stop, suspends),
    Err(_) => CaptureEnd::RecorderFailed,
  };

  lock_unpoisoned(shared).ended_at = Some(Instant::now());
  // Stopping the session makes the recorder write its last rows and exit.
  let last = session.stop();
  recorder.finish();
  if let Ok(reader) = reader {
    let _ = reader.join();
  }

  let mut shared = lock_unpoisoned(shared);
  if last.is_some() {
    shared.etw = last;
  } else if end == CaptureEnd::RecorderFailed {
    // The session is gone, and its final loss with it.
    shared.etw = None;
  }
  shared.end = Some(end);
}

fn wait_for_end(
  recorder: &Recorder,
  session: &TraceSession,
  shared: &Mutex<Shared>,
  stop: &mpsc::Receiver<()>,
  suspends: u64,
) -> CaptureEnd {
  let started = Instant::now();

  loop {
    match stop.recv_timeout(POLL) {
      Ok(()) | Err(mpsc::RecvTimeoutError::Disconnected) => return CaptureEnd::Stopped,
      Err(mpsc::RecvTimeoutError::Timeout) => {}
    }
    if SUSPENDS.load(Ordering::Acquire) != suspends {
      return CaptureEnd::SystemSuspended;
    }
    if started.elapsed() > MAX_DURATION {
      return CaptureEnd::TimeLimit;
    }

    let loss = session.loss();
    let mut shared = lock_unpoisoned(shared);
    if loss.is_none() || shared.unknown_layout || recorder.has_exited() {
      return CaptureEnd::RecorderFailed;
    }
    shared.etw = loss;
  }
}

fn read_rows(mut output: File, mut selector: Selector, shared: &Mutex<Shared>) {
  let mut reader = OutputReader::default();
  let mut buffer = vec![0; 64 * 1024];

  while let Ok(length @ 1..) = output.read(&mut buffer) {
    reader.feed(&buffer[..length], |line| match line {
      Line::Frame(frame) => match selector.check(&frame) {
        Verdict::Target => lock_unpoisoned(shared).push(frame),
        Verdict::Other => {}
        Verdict::Unidentified => lock_unpoisoned(shared).unidentified += 1,
      },
      Line::OverflowedPresents(count) => {
        lock_unpoisoned(shared).overflowed = Some((count, Instant::now()));
      }
      Line::Malformed => lock_unpoisoned(shared).malformed += 1,
      Line::UnknownLayout => lock_unpoisoned(shared).unknown_layout = true,
    });
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn frame(start_qpc: i64) -> FrameSample {
    FrameSample {
      process_id: 1,
      swap_chain: 1,
      start_qpc,
      runtime: GraphicsRuntime::Dxgi,
      sync_interval: 0,
      allows_tearing: false,
      present_mode: PresentMode::Other,
      frame_ms: None,
      cpu_busy_ms: None,
      cpu_wait_ms: None,
      gpu_latency_ms: None,
      gpu_time_ms: None,
      gpu_busy_ms: None,
      gpu_wait_ms: None,
      display_latency_ms: None,
      displayed_ms: None,
    }
  }

  #[test]
  fn frames_are_read_once_in_order_and_an_unread_queue_counts_as_loss() {
    let mut shared = Shared {
      etw: Some(EtwLoss::default()),
      overflowed: Some((0, Instant::now())),
      ..Shared::new(10_000_000)
    };
    let recorded = MAX_QUEUED_FRAMES + 3;
    for i in 0..recorded {
      shared.push(frame(i as i64));
    }

    let mut read = Vec::new();
    loop {
      let batch = shared.batch();
      assert_eq!(batch.loss.unwrap().unread_frames, 3);
      read.extend(batch.frames.iter().map(|f| f.start_qpc));
      if batch.remaining == 0 {
        break;
      }
      assert_eq!(batch.frames.len(), MAX_BATCH_FRAMES);
    }
    assert_eq!(read, (0..MAX_QUEUED_FRAMES as i64).collect::<Vec<_>>());
  }

  /// A row of `swap_chain` that starts at `start` and lasts `ms` milliseconds.
  fn row(swap_chain: u64, start: i64, ms: f32) -> FrameSample {
    FrameSample {
      swap_chain,
      frame_ms: Some(ms),
      ..frame(start)
    }
  }

  fn breaks_after(rows: &[FrameSample]) -> Vec<usize> {
    let mut shared = Shared::new(10_000_000);
    for row in rows {
      shared.push(*row);
    }
    shared.batch().breaks
  }

  #[test]
  fn rows_that_join_up_have_no_break() {
    let rows = [
      row(1, 0, 10.0),
      row(1, 100_000, 52.8724),
      row(1, 628_724, 9.0),
    ];
    assert_eq!(breaks_after(&rows), Vec::<usize>::new());
  }

  #[test]
  fn a_missing_or_repeated_row_is_a_break_at_the_next_row() {
    let missing = [
      row(1, 0, 10.0),
      row(1, 200_000, 10.0),
      row(1, 300_000, 10.0),
    ];
    assert_eq!(breaks_after(&missing), [1]);
    let repeated = [row(1, 0, 10.0), row(1, 2_000, 10.0), row(1, 102_000, 10.0)];
    assert_eq!(breaks_after(&repeated), [1]);
  }

  #[test]
  fn each_swap_chain_joins_up_on_its_own() {
    let rows = [
      row(1, 0, 10.0),
      row(2, 50_000, 10.0),
      row(1, 100_000, 10.0),
      row(2, 150_000, 10.0),
    ];
    assert_eq!(breaks_after(&rows), Vec::<usize>::new());
  }

  #[test]
  fn a_row_after_one_of_unknown_length_is_a_break() {
    let unknown = FrameSample {
      frame_ms: None,
      ..row(1, 0, 0.0)
    };
    assert_eq!(breaks_after(&[unknown, row(1, 100_000, 10.0)]), [1]);
  }

  #[test]
  fn a_break_keeps_its_place_across_replies() {
    let mut shared = Shared::new(10_000_000);
    let gap = MAX_BATCH_FRAMES as i64 + 2;
    for i in 0..gap + 3 {
      let start = if i < gap { i } else { i + 1 };
      shared.push(row(1, start * 100_000, 10.0));
    }
    assert_eq!(shared.batch().breaks, Vec::<usize>::new());
    assert_eq!(shared.batch().breaks, [2]);
  }

  #[test]
  fn a_row_after_dropped_ones_is_a_break() {
    let mut shared = Shared::new(10_000_000);
    for i in 0..MAX_QUEUED_FRAMES as i64 + 1 {
      shared.push(row(1, i * 100_000, 10.0));
    }
    while shared.batch().remaining > 0 {}
    shared.push(row(1, (MAX_QUEUED_FRAMES as i64 + 1) * 100_000, 10.0));
    assert_eq!(shared.batch().breaks, [0]);
  }

  #[test]
  fn loss_is_unknown_until_both_sources_reported_it() {
    let mut shared = Shared::new(10_000_000);
    assert_eq!(shared.batch().loss, None);
    shared.etw = Some(EtwLoss {
      events: 2,
      buffers: 1,
    });
    assert_eq!(shared.batch().loss, None);
    shared.overflowed = Some((4, Instant::now()));
    assert_eq!(
      shared.batch().loss,
      Some(FrameLoss {
        etw_events: 2,
        etw_buffers: 1,
        overflowed_presents: 4,
        unread_frames: 0,
      })
    );
  }

  #[test]
  fn loss_is_unknown_when_the_recorder_had_stopped_reporting_it() {
    let reported = Instant::now();
    let shared = |ended_after| Shared {
      end: Some(CaptureEnd::Stopped),
      ended_at: Some(reported + ended_after),
      etw: Some(EtwLoss::default()),
      overflowed: Some((0, reported)),
      ..Shared::new(10_000_000)
    };
    assert!(shared(RECORDER_STATUS_MAX_AGE).loss().is_some());
    assert!(shared(RECORDER_STATUS_MAX_AGE * 2).loss().is_none());
  }

  #[tokio::test]
  async fn a_second_capture_is_refused_while_one_holds_the_slot() {
    let slot = CaptureSlot::new();
    let _held = Arc::clone(&slot.0).try_acquire_owned().unwrap();
    let caller = super::super::security::current_process_identity().unwrap();
    assert_eq!(
      slot.start(caller, "game.exe".into()).await.err(),
      Some(CaptureRefusal::Busy)
    );
  }
}
