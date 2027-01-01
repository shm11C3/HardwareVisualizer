//! Records what the threads of the caller's programs do, for one client at a time.
//!
//! A capture has its own threads and never takes the sensor provider gate,
//! so a slow or failed recorder cannot delay sensor readings.

mod identity;
mod session;
mod target;
mod threads;

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use tokio::sync::{OwnedSemaphorePermit, Semaphore, oneshot, watch};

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

/// A trace session outlives the process that made it. This removes the one that a
/// crashed service left behind.
pub(super) fn remove_leftover_session() {
  TraceSession::claim(threads::SESSION_NAME);
}

type Started = oneshot::Sender<Result<(), CaptureRefusal>>;
/// The reason for the client, and details for the log.
type Failure = (CaptureRefusal, String);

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
  ) -> Result<Capture, CaptureRefusal> {
    let permit = Arc::clone(&self.0)
      .try_acquire_owned()
      .map_err(|_| CaptureRefusal::Busy)?;
    let (stop, stop_requested) = mpsc::channel();
    let (started, start_result) = oneshot::channel();
    let (ended, end) = watch::channel(None);
    let threads = Arc::new(Mutex::new(threads::Shared::new(target::qpc_frequency())));

    let recorded = Arc::clone(&threads);
    let selector = Selector::new(caller, executable);
    thread::Builder::new()
      .name("capture".into())
      .spawn(move || {
        // Dropped last, so the next capture starts only after this one is gone.
        let _permit: OwnedSemaphorePermit = permit;
        let ended = ended;
        if let Some(end) = supervise(&recorded, selector, &stop_requested, started) {
          ended.send_replace(Some(end));
        }
      })
      .map_err(|_| CaptureRefusal::RecorderFailed)?;

    start_result
      .await
      .unwrap_or(Err(CaptureRefusal::RecorderFailed))?;
    Ok(Capture { stop, threads, end })
  }

  /// Waits until no capture is left, so the service does not stop before one
  /// has removed its trace session.
  pub(super) async fn wait_until_free(&self, limit: Duration) {
    let _ = tokio::time::timeout(limit, self.0.acquire()).await;
  }
}

/// A capture owned by one connection. Dropping it stops the capture.
pub(super) struct Capture {
  stop: mpsc::Sender<()>,
  threads: Arc<Mutex<threads::Shared>>,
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

  /// Explains intervals of one thread. Without any, this only returns the state.
  pub(super) async fn explain(
    &self,
    thread_id: u32,
    intervals: Vec<Interval>,
  ) -> Result<ThreadReport, String> {
    self
      .ask(move |threads, state| threads.explain(state, thread_id, &intervals))
      .await
  }

  pub(super) async fn active_threads(
    &self,
    interval: Interval,
  ) -> Result<ThreadReport, String> {
    self
      .ask(move |threads, state| threads.active(state, interval))
      .await
  }

  /// Long intervals take milliseconds, which must not delay sensor requests.
  async fn ask(
    &self,
    question: impl FnOnce(&threads::Shared, CaptureState) -> ThreadReport + Send + 'static,
  ) -> Result<ThreadReport, String> {
    let state = self.state();
    let threads = Arc::clone(&self.threads);
    tokio::task::spawn_blocking(move || question(&lock_unpoisoned(&threads), state))
      .await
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
  threads: &Arc<Mutex<threads::Shared>>,
  selector: Selector,
  stop: &mpsc::Receiver<()>,
  started: Started,
) -> Option<CaptureEnd> {
  let signals = EndSignals::new(stop);
  let recording = match threads::Recording::start(threads, selector) {
    Ok(recording) => recording,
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
    signals.wait(|| recording.is_running())
  };
  recording.finish();
  Some(end)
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

  fn capture() -> (Capture, watch::Sender<Option<CaptureEnd>>) {
    let (ended, end) = watch::channel(None);
    let capture = Capture {
      stop: mpsc::channel().0,
      threads: Arc::new(Mutex::new(threads::Shared::new(1))),
      end,
    };
    (capture, ended)
  }

  async fn state(capture: &Capture) -> CaptureState {
    capture.explain(1, Vec::new()).await.unwrap().state
  }

  #[tokio::test]
  async fn a_second_capture_is_refused() {
    let slot = CaptureSlot::new();
    let _held = Arc::clone(&slot.0).try_acquire_owned().unwrap();
    let caller = current_process_identity().unwrap();
    assert_eq!(
      slot.start(caller, "game.exe").await.err(),
      Some(CaptureRefusal::Busy)
    );
  }

  #[tokio::test]
  async fn a_capture_reports_how_it_ended() {
    let (mut capture, ended) = capture();
    assert_eq!(state(&capture).await, CaptureState::Recording);

    ended.send_replace(Some(CaptureEnd::SystemSuspended));
    drop(ended);
    assert_eq!(capture.stop().await, CaptureEnd::SystemSuspended);
    assert_eq!(
      state(&capture).await,
      CaptureState::Ended(CaptureEnd::SystemSuspended)
    );
  }

  #[tokio::test]
  async fn a_capture_that_ended_without_a_reason_has_failed() {
    let (mut capture, ended) = capture();
    drop(ended);
    assert_eq!(
      state(&capture).await,
      CaptureState::Ended(CaptureEnd::RecorderFailed)
    );
    assert_eq!(capture.stop().await, CaptureEnd::RecorderFailed);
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
