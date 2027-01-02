//! Captures of frames and threads, for one client at a time.
//!
//! A capture has its own threads and never takes the sensor provider gate,
//! so a slow or failed recorder cannot delay sensor readings.

mod frames;
mod identity;
mod recorder;
mod session;
mod target;
mod threads;

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use tokio::sync::{OwnedSemaphorePermit, Semaphore, oneshot, watch};

use crate::sensor_service::present_calls::PresentCalls;
use crate::sensor_service::protocol::*;
use crate::utils::sync::lock_unpoisoned;
use identity::Identity;
pub(super) use identity::caller;
use session::TraceSession;
use target::Selector;

/// How often a capture checks for a stop, a suspend or a failed recorder.
const POLL: Duration = Duration::from_millis(100);
const MAX_DURATION: Duration = Duration::from_secs(30 * 60);

static SUSPENDS: AtomicU64 = AtomicU64::new(0);

/// Ends a running capture. Called from the service control handler, so it only
/// leaves a mark that the capture thread sees.
pub(super) fn suspend() {
  SUSPENDS.fetch_add(1, Ordering::AcqRel);
}

/// A trace session outlives the process that made it. This removes those that a
/// crashed service left behind.
pub(super) fn remove_leftover_sessions() {
  TraceSession::claim(recorder::SESSION_NAME);
  TraceSession::claim(threads::SESSION_NAME);
}

type Started = oneshot::Sender<Result<(), CaptureRefusal>>;
/// The reason for the client, and details for the log.
type Failure = (CaptureRefusal, String);
/// Frames and threads share it, so both belong to the same processes.
type SharedSelector = Arc<Mutex<Selector>>;

/// Allows one capture at a time.
pub(super) struct CaptureSlot(Arc<Semaphore>);

impl CaptureSlot {
  pub(super) fn new() -> Self {
    Self(Arc::new(Semaphore::new(1)))
  }

  pub(super) async fn start(
    &self,
    caller: Identity,
    executable: &str,
    evidence: Evidence,
  ) -> Result<Capture, CaptureRefusal> {
    let permit = Arc::clone(&self.0)
      .try_acquire_owned()
      .map_err(|_| CaptureRefusal::Busy)?;
    let (stop, stop_requested) = mpsc::channel();
    let (started, start_result) = oneshot::channel();
    let (ended, end) = watch::channel(None);
    let records = Records::new(evidence);

    let recorded = records.clone();
    let selector = Arc::new(Mutex::new(Selector::new(caller, executable)));
    thread::Builder::new()
      .name("capture".into())
      .spawn(move || {
        // Dropped last, so the next capture starts only after this one is gone.
        let _permit: OwnedSemaphorePermit = permit;
        let ended = ended;
        if let Some(end) = supervise(&recorded, &selector, &stop_requested, started) {
          ended.send_replace(Some(end));
        }
      })
      .map_err(|_| CaptureRefusal::RecorderFailed)?;

    start_result
      .await
      .unwrap_or(Err(CaptureRefusal::RecorderFailed))?;
    Ok(Capture { stop, records, end })
  }

  /// Waits until no capture is left, so the service does not stop before one
  /// has removed its trace sessions.
  pub(super) async fn wait_until_free(&self, limit: Duration) {
    let _ = tokio::time::timeout(limit, self.0.acquire()).await;
  }
}

/// What was recorded. Evidence that was not asked for is `None`.
#[derive(Clone)]
struct Records {
  frames: Option<Arc<Mutex<frames::Shared>>>,
  threads: Option<Arc<Mutex<threads::Shared>>>,
  /// Connects the two, so it exists only with both.
  calls: Option<Arc<Mutex<PresentCalls>>>,
}

impl Records {
  fn new(evidence: Evidence) -> Self {
    let frequency = target::qpc_frequency();
    Self {
      frames: evidence
        .frames
        .then(|| Arc::new(Mutex::new(frames::Shared::new(frequency)))),
      threads: evidence
        .threads
        .then(|| Arc::new(Mutex::new(threads::Shared::new(frequency)))),
      calls: (evidence.frames && evidence.threads)
        .then(|| Arc::new(Mutex::new(PresentCalls::new(frequency)))),
    }
  }
}

/// A capture owned by one connection. Dropping it stops the capture.
pub(super) struct Capture {
  stop: mpsc::Sender<()>,
  records: Records,
  /// Set once the last events were recorded. The sender is gone after that.
  end: watch::Receiver<Option<CaptureEnd>>,
}

impl Capture {
  fn state(&self) -> CaptureState {
    let end = *self.end.borrow();
    match end {
      Some(end) => CaptureState::Ended(end),
      // The thread of the capture panicked.
      None if self.end.has_changed().is_err() => {
        CaptureState::Ended(CaptureEnd::RecorderFailed)
      }
      None => CaptureState::Recording,
    }
  }

  /// Takes the next frames.
  pub(super) fn read_frames(&self) -> Option<FrameBatch> {
    // Asked first. An end that is set after this is reported with the next batch,
    // so that no client stops reading before it has the last frames.
    let state = self.state();
    let frames = self.records.frames.as_ref()?;
    let calls = self.records.calls.as_deref().map(lock_unpoisoned);
    Some(lock_unpoisoned(frames).batch(state, calls.as_deref()))
  }

  /// Explains intervals of one thread. Without any, this only returns the state.
  pub(super) async fn explain(
    &self,
    thread_id: u32,
    intervals: Vec<Interval>,
  ) -> Result<Option<ThreadReport>, String> {
    self
      .ask_threads(move |threads, state| threads.explain(state, thread_id, &intervals))
      .await
  }

  pub(super) async fn active_threads(
    &self,
    interval: Interval,
  ) -> Result<Option<ThreadReport>, String> {
    self
      .ask_threads(move |threads, state| threads.active(state, interval))
      .await
  }

  /// Long intervals take milliseconds, which must not delay sensor requests.
  async fn ask_threads(
    &self,
    question: impl FnOnce(&threads::Shared, CaptureState) -> ThreadReport + Send + 'static,
  ) -> Result<Option<ThreadReport>, String> {
    let state = self.state();
    let Some(threads) = self.records.threads.clone() else {
      return Ok(None);
    };
    tokio::task::spawn_blocking(move || question(&lock_unpoisoned(&threads), state))
      .await
      .map(Some)
      .map_err(|e| e.to_string())
  }

  /// Stops recording and waits for the last events.
  pub(super) async fn stop(&mut self) -> CaptureEnd {
    let _ = self.stop.send(());
    // The sender is dropped, which is an error here, when the thread ends.
    while self.end.changed().await.is_ok() {}
    self.end.borrow().unwrap_or(CaptureEnd::RecorderFailed)
  }
}

/// Records until something ends the capture. `None` if it did not start.
fn supervise(
  records: &Records,
  selector: &SharedSelector,
  stop: &mpsc::Receiver<()>,
  started: Started,
) -> Option<CaptureEnd> {
  let signals = EndSignals::new(stop);
  let recordings = match Recordings::start(records, selector) {
    Ok(recordings) => recordings,
    Err((refusal, detail)) => {
      crate::log_warn!("capture_refused", "capture::supervise", Some(detail));
      let _ = started.send(Err(refusal));
      return None;
    }
  };

  let end = if started.send(Ok(())).is_err() {
    // The client has gone.
    CaptureEnd::Stopped
  } else {
    signals.wait(|| recordings.are_running())
  };
  Some(recordings.finish(end))
}

struct Recordings {
  frames: Option<frames::Recording>,
  threads: Option<threads::Recording>,
}

impl Recordings {
  /// Starts with the threads, so that they are known for every frame.
  fn start(records: &Records, selector: &SharedSelector) -> Result<Self, Failure> {
    let mut recordings = Self {
      frames: None,
      threads: None,
    };
    if let Some(threads) = &records.threads {
      recordings.threads = Some(threads::Recording::start(
        threads,
        records.calls.as_ref(),
        selector,
      )?);
    }
    if let Some(frames) = &records.frames {
      match frames::Recording::start(frames, selector) {
        Ok(recording) => recordings.frames = Some(recording),
        Err(failure) => {
          recordings.finish(CaptureEnd::RecorderFailed);
          return Err(failure);
        }
      }
    }
    Ok(recordings)
  }

  /// One that fails ends the whole capture, so that no analysis mistakes half of
  /// the evidence for all of it.
  fn are_running(&self) -> bool {
    self.threads.as_ref().is_none_or(|r| r.is_running())
      && self.frames.as_ref().is_none_or(|r| r.is_running())
  }

  /// Frames stop first, and threads before the recorder of the frames has exited.
  /// Returns how the capture ended.
  fn finish(self, end: CaptureEnd) -> CaptureEnd {
    let frames = self.frames.map(|recording| recording.stop());
    if let Some(threads) = self.threads {
      threads.finish();
    }
    match frames {
      Some(frames) => frames.finish(end),
      None => end,
    }
  }
}

/// What ends a capture from outside. Made before the recorder starts, so that a
/// suspend during the start is not missed.
struct EndSignals<'a> {
  stop: &'a mpsc::Receiver<()>,
  suspends: u64,
}

impl<'a> EndSignals<'a> {
  fn new(stop: &'a mpsc::Receiver<()>) -> Self {
    Self {
      stop,
      suspends: SUSPENDS.load(Ordering::Acquire),
    }
  }

  /// Waits for the end, or until `is_recording` says that the recorder failed.
  fn wait(&self, mut is_recording: impl FnMut() -> bool) -> CaptureEnd {
    let started = Instant::now();

    loop {
      match self.stop.recv_timeout(POLL) {
        Ok(()) | Err(mpsc::RecvTimeoutError::Disconnected) => {
          return CaptureEnd::Stopped;
        }
        Err(mpsc::RecvTimeoutError::Timeout) => {}
      }
      if SUSPENDS.load(Ordering::Acquire) != self.suspends {
        return CaptureEnd::SystemSuspended;
      }
      if started.elapsed() > MAX_DURATION {
        return CaptureEnd::TimeLimit;
      }
      if !is_recording() {
        return CaptureEnd::RecorderFailed;
      }
    }
  }
}

#[cfg(test)]
mod tests {
  use super::identity::current_process_identity;
  use super::*;

  const EVERYTHING: Evidence = Evidence {
    frames: true,
    threads: true,
  };

  fn capture(evidence: Evidence) -> (Capture, watch::Sender<Option<CaptureEnd>>) {
    let (ended, end) = watch::channel(None);
    let capture = Capture {
      stop: mpsc::channel().0,
      records: Records::new(evidence),
      end,
    };
    (capture, ended)
  }

  #[tokio::test]
  async fn a_second_capture_is_refused_whatever_it_would_record() {
    let slot = CaptureSlot::new();
    let _held = Arc::clone(&slot.0).try_acquire_owned().unwrap();
    for (frames, threads) in [(true, false), (false, true), (true, true)] {
      let caller = current_process_identity().unwrap();
      let evidence = Evidence { frames, threads };
      assert_eq!(
        slot.start(caller, "game.exe", evidence).await.err(),
        Some(CaptureRefusal::Busy)
      );
    }
  }

  #[tokio::test]
  async fn frames_and_threads_report_the_same_end() {
    let (mut capture, ended) = capture(EVERYTHING);
    let states = async |capture: &Capture| {
      let threads = capture.explain(1, Vec::new()).await.unwrap().unwrap();
      (capture.read_frames().unwrap().state, threads.state)
    };
    assert_eq!(
      states(&capture).await,
      (CaptureState::Recording, CaptureState::Recording)
    );

    ended.send_replace(Some(CaptureEnd::SystemSuspended));
    drop(ended);
    assert_eq!(capture.stop().await, CaptureEnd::SystemSuspended);
    let end = CaptureState::Ended(CaptureEnd::SystemSuspended);
    assert_eq!(states(&capture).await, (end, end));
  }

  #[tokio::test]
  async fn a_capture_that_ended_without_a_reason_has_failed() {
    let (mut capture, ended) = capture(EVERYTHING);
    drop(ended);
    assert_eq!(
      capture.read_frames().unwrap().state,
      CaptureState::Ended(CaptureEnd::RecorderFailed)
    );
    assert_eq!(capture.stop().await, CaptureEnd::RecorderFailed);
  }

  #[tokio::test]
  async fn evidence_that_was_not_asked_for_is_absent_and_not_empty() {
    let (frames_only, _ended) = capture(Evidence {
      threads: false,
      ..EVERYTHING
    });
    assert!(frames_only.read_frames().is_some());
    assert!(frames_only.explain(1, Vec::new()).await.unwrap().is_none());

    let (threads_only, _ended) = capture(Evidence {
      frames: false,
      ..EVERYTHING
    });
    assert!(threads_only.read_frames().is_none());
    assert!(threads_only.explain(1, Vec::new()).await.unwrap().is_some());
  }

  #[test]
  fn a_capture_ends_when_its_owner_leaves_the_system_suspends_or_the_recorder_fails() {
    let (stop, requested) = mpsc::channel();
    let signals = EndSignals::new(&requested);
    assert_eq!(signals.wait(|| false), CaptureEnd::RecorderFailed);

    suspend();
    assert_eq!(signals.wait(|| true), CaptureEnd::SystemSuspended);

    drop(stop);
    assert_eq!(
      EndSignals::new(&requested).wait(|| true),
      CaptureEnd::Stopped
    );
  }
}
