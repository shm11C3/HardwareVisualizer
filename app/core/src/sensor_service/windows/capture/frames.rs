//! Frames of the target, recorded by a PresentMon child process.

use std::collections::{HashMap, VecDeque};
use std::fs::File;
use std::io::Read;
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use super::recorder::{self, Recorder};
use super::session::{EtwLoss, TraceSession};
use super::target::Verdict;
use super::{Failure, SharedSelector};
use crate::sensor_service::frame_rows::{Line, OutputReader};
use crate::sensor_service::present_calls::PresentCalls;
use crate::sensor_service::protocol::*;
use crate::utils::sync::lock_unpoisoned;

/// Several seconds of a very fast application between two reads.
const MAX_QUEUED_FRAMES: usize = 16_384;
/// PresentMon's rows join up to the tick. This leaves room for rounding only.
const ROW_JOIN_TOLERANCE: Duration = Duration::from_micros(2);
/// PresentMon prints its own loss once per second.
const RECORDER_STATUS_MAX_AGE: Duration = Duration::from_secs(5);

pub(super) struct Shared {
  qpc_frequency: i64,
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
  pub(super) fn new(qpc_frequency: i64) -> Self {
    Self {
      qpc_frequency,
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
    let end = self.row_end(&frame);
    let tolerance = self.ticks(ROW_JOIN_TOLERANCE.as_secs_f64()) as u64;
    let previous = self
      .row_ends
      .insert((frame.process_id, frame.swap_chain), end);
    let is_break = previous
      .is_some_and(|end| end.is_none_or(|end| frame.start_qpc.abs_diff(end) > tolerance));
    self.frames.push_back((frame, is_break));
  }

  fn ticks(&self, seconds: f64) -> i64 {
    (seconds * self.qpc_frequency as f64).round() as i64
  }

  fn row_end(&self, frame: &FrameSample) -> Option<i64> {
    let length = self.ticks(f64::from(frame.frame_ms?) / 1e3);
    Some(frame.start_qpc.saturating_add(length))
  }

  /// How many rows can be handed over. While the capture runs, a row waits for
  /// the `Present` call that it ended with.
  fn ready(&self, state: CaptureState, calls: Option<&PresentCalls>) -> usize {
    match calls {
      Some(calls) if state == CaptureState::Recording => self
        .frames
        .iter()
        .take_while(|(frame, _)| {
          calls.has_reached(self.row_end(frame).unwrap_or(frame.start_qpc))
        })
        .count(),
      _ => self.frames.len(),
    }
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

  /// Takes the next frames, with their threads when `calls` were recorded too.
  pub(super) fn batch(
    &mut self,
    state: CaptureState,
    calls: Option<&PresentCalls>,
  ) -> FrameBatch {
    let ready = self.ready(state, calls);
    let count = ready.min(MAX_BATCH_FRAMES);
    let (mut frames, is_break): (Vec<_>, Vec<_>) = self.frames.drain(..count).unzip();
    if let Some(calls) = calls {
      for frame in &mut frames {
        frame.thread_id = self
          .row_end(frame)
          .and_then(|end| calls.thread(frame.process_id, frame.swap_chain, end));
      }
    }
    let breaks = is_break
      .iter()
      .enumerate()
      .filter_map(|(i, is_break)| is_break.then_some(i))
      .collect();
    FrameBatch {
      state,
      qpc_frequency: self.qpc_frequency,
      frames,
      breaks,
      remaining: ready - count,
      loss: self.loss(),
      unidentified_rows: self.unidentified,
      malformed_rows: self.malformed,
    }
  }
}

pub(super) struct Recording {
  // Dropped before the session, because a session outlives its recorder.
  recorder: Recorder,
  reader: JoinHandle<()>,
  session: TraceSession,
  shared: Arc<Mutex<Shared>>,
}

impl Recording {
  pub(super) fn start(
    shared: &Arc<Mutex<Shared>>,
    selector: &SharedSelector,
  ) -> Result<Self, Failure> {
    let session = TraceSession::claim(recorder::SESSION_NAME);
    let mut recorder = Recorder::start(&session)?;
    let output = recorder.take_output();
    let (rows, selector) = (Arc::clone(shared), Arc::clone(selector));
    let reader = thread::Builder::new()
      .name("capture-rows".into())
      .spawn(move || read_rows(output, &selector, &rows))
      .map_err(|e| (CaptureRefusal::RecorderFailed, e.to_string()))?;

    Ok(Self {
      recorder,
      reader,
      session,
      shared: Arc::clone(shared),
    })
  }

  pub(super) fn is_running(&self) -> bool {
    let loss = self.session.loss();
    let mut shared = lock_unpoisoned(&self.shared);
    if loss.is_none() || shared.unknown_layout || self.recorder.has_exited() {
      return false;
    }
    shared.etw = loss;
    true
  }

  /// Ends the session, which makes the recorder write its last rows and exit.
  pub(super) fn stop(self) -> Stopped {
    lock_unpoisoned(&self.shared).ended_at = Some(Instant::now());
    Stopped {
      had_exited: self.recorder.has_exited(),
      loss: self.session.stop(),
      recording: self,
    }
  }
}

pub(super) struct Stopped {
  /// The recorder ended before it was asked to, so later rows are missing.
  had_exited: bool,
  loss: Option<EtwLoss>,
  recording: Recording,
}

impl Stopped {
  /// Waits for the last rows. Returns how the capture ended, which is a failure
  /// when some of them were not written.
  pub(super) fn finish(self, end: CaptureEnd) -> CaptureEnd {
    let is_complete = self.recording.recorder.finish() && !self.had_exited;
    let _ = self.recording.reader.join();

    let (loss, end) = outcome(self.loss, is_complete, end);
    lock_unpoisoned(&self.recording.shared).etw = loss;
    end
  }
}

/// The final loss and end. Rows that the recorder did not write are in no count,
/// so the loss is then unknown.
fn outcome(
  loss: Option<EtwLoss>,
  is_complete: bool,
  end: CaptureEnd,
) -> (Option<EtwLoss>, CaptureEnd) {
  let end = match end {
    CaptureEnd::Stopped if !is_complete => CaptureEnd::RecorderFailed,
    end => end,
  };
  let is_known = is_complete && end != CaptureEnd::RecorderFailed;
  (loss.filter(|_| is_known), end)
}

fn read_rows(mut output: File, selector: &SharedSelector, shared: &Mutex<Shared>) {
  let mut reader = OutputReader::default();
  let mut buffer = vec![0; 64 * 1024];

  while let Ok(length @ 1..) = output.read(&mut buffer) {
    reader.feed(&buffer[..length], |line| match line {
      Line::Frame(frame) => {
        let verdict = lock_unpoisoned(selector).check(frame.process_id, frame.start_qpc);
        match verdict {
          Verdict::Target => lock_unpoisoned(shared).push(frame),
          Verdict::SameUser | Verdict::Other => {}
          Verdict::Unidentified => lock_unpoisoned(shared).unidentified += 1,
        }
      }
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
  use crate::sensor_service::present_calls::{PresentEvent, PresentEventKind};

  fn frame(start_qpc: i64) -> FrameSample {
    FrameSample {
      process_id: 1,
      thread_id: None,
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
      let batch = shared.batch(CaptureState::Recording, None);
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
    shared.batch(CaptureState::Recording, None).breaks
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
    assert_eq!(
      shared.batch(CaptureState::Recording, None).breaks,
      Vec::<usize>::new()
    );
    assert_eq!(shared.batch(CaptureState::Recording, None).breaks, [2]);
  }

  #[test]
  fn a_row_after_dropped_ones_is_a_break() {
    let mut shared = Shared::new(10_000_000);
    for i in 0..MAX_QUEUED_FRAMES as i64 + 1 {
      shared.push(row(1, i * 100_000, 10.0));
    }
    while shared.batch(CaptureState::Recording, None).remaining > 0 {}
    shared.push(row(1, (MAX_QUEUED_FRAMES as i64 + 1) * 100_000, 10.0));
    assert_eq!(shared.batch(CaptureState::Recording, None).breaks, [0]);
  }

  #[test]
  fn a_row_waits_for_its_thread_until_the_capture_has_ended() {
    let present = |calls: &mut PresentCalls, time, kind| {
      calls.add(PresentEvent {
        time,
        process: 1,
        thread: 7,
        kind,
      });
    };
    let mut calls = PresentCalls::new(10_000_000);
    let mut shared = Shared::new(10_000_000);
    for i in 0..3 {
      shared.push(row(1, i * 100_000, 10.0));
    }
    present(
      &mut calls,
      90_000,
      PresentEventKind::Start { swap_chain: 1 },
    );
    present(&mut calls, 100_010, PresentEventKind::End);

    let batch = shared.batch(CaptureState::Recording, Some(&calls));
    assert_eq!((batch.frames.len(), batch.remaining), (0, 0));

    // The second row had no call, and the third one may still get one.
    calls.reach(250_000);
    let batch = shared.batch(CaptureState::Recording, Some(&calls));
    let threads = batch.frames.iter().map(|f| f.thread_id);
    assert_eq!(threads.collect::<Vec<_>>(), [Some(7), None]);
    assert_eq!(batch.remaining, 0);

    let ended = CaptureState::Ended(CaptureEnd::Stopped);
    let batch = shared.batch(ended, Some(&calls));
    assert_eq!(batch.frames.len(), 1);
    assert_eq!(batch.frames[0].thread_id, None);
  }

  #[test]
  fn loss_is_unknown_until_both_sources_reported_it() {
    let mut shared = Shared::new(10_000_000);
    assert_eq!(shared.batch(CaptureState::Recording, None).loss, None);
    shared.etw = Some(EtwLoss {
      events: 2,
      buffers: 1,
    });
    assert_eq!(shared.batch(CaptureState::Recording, None).loss, None);
    shared.overflowed = Some((4, Instant::now()));
    assert_eq!(
      shared.batch(CaptureState::Recording, None).loss,
      Some(FrameLoss {
        etw_events: 2,
        etw_buffers: 1,
        overflowed_presents: 4,
        unread_frames: 0,
      })
    );
  }

  #[test]
  fn a_capture_without_its_last_rows_has_failed_and_its_loss_is_unknown() {
    use CaptureEnd::{RecorderFailed, Stopped, SystemSuspended};
    let loss = Some(EtwLoss::default());
    assert_eq!(outcome(loss, true, Stopped), (loss, Stopped));
    assert_eq!(outcome(loss, false, Stopped), (None, RecorderFailed));
    assert_eq!(
      outcome(loss, true, SystemSuspended),
      (loss, SystemSuspended)
    );
    assert_eq!(
      outcome(loss, false, SystemSuspended),
      (None, SystemSuspended)
    );
    assert_eq!(outcome(loss, true, RecorderFailed), (None, RecorderFailed));
    assert_eq!(outcome(None, true, Stopped), (None, Stopped));
  }

  #[test]
  fn loss_is_unknown_when_the_recorder_had_stopped_reporting_it() {
    let reported = Instant::now();
    let shared = |ended_after| Shared {
      ended_at: Some(reported + ended_after),
      etw: Some(EtwLoss::default()),
      overflowed: Some((0, reported)),
      ..Shared::new(10_000_000)
    };
    assert!(shared(RECORDER_STATUS_MAX_AGE).loss().is_some());
    assert!(shared(RECORDER_STATUS_MAX_AGE * 2).loss().is_none());
  }
}
