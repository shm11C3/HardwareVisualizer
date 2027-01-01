//! Captures of frames and of threads, each for one client at a time.
//!
//! Each capture has its own threads and never takes the sensor provider gate,
//! so a slow or failed recorder cannot delay sensor readings.

mod frames;
mod recorder;
mod session;
mod target;
mod threads;

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use tokio::sync::{OwnedSemaphorePermit, Semaphore, oneshot, watch};

use crate::sensor_service::protocol::{CaptureEnd, CaptureRefusal};
pub(super) use frames::FrameCapture;
use session::TraceSession;
pub(super) use threads::ThreadCapture;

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

/// Allows one capture of a kind at a time.
pub(super) struct CaptureSlot(Arc<Semaphore>);

impl CaptureSlot {
  pub(super) fn new() -> Self {
    Self(Arc::new(Semaphore::new(1)))
  }

  /// Runs `supervise` on its own thread until it returns, and waits until it
  /// reports whether the capture started.
  async fn start<S: Send + 'static>(
    &self,
    name: &str,
    shared: S,
    supervise: impl FnOnce(&Arc<Mutex<S>>, &mpsc::Receiver<()>, Started) + Send + 'static,
  ) -> Result<Capture<S>, CaptureRefusal> {
    let permit = Arc::clone(&self.0)
      .try_acquire_owned()
      .map_err(|_| CaptureRefusal::Busy)?;
    let (stop, stop_requested) = mpsc::channel();
    let (started, start_result) = oneshot::channel();
    let (ended, has_ended) = watch::channel(false);
    let shared = Arc::new(Mutex::new(shared));

    let state = Arc::clone(&shared);
    thread::Builder::new()
      .name(name.into())
      .spawn(move || {
        // Dropped last, so the next capture starts only after this one is gone.
        let _permit: OwnedSemaphorePermit = permit;
        let _ended = ended;
        supervise(&state, &stop_requested, started);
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
pub(super) struct Capture<S> {
  _stop: mpsc::Sender<()>,
  shared: Arc<Mutex<S>>,
  ended: watch::Receiver<bool>,
}

impl<S> Capture<S> {
  /// Stops recording and waits for the last events.
  pub(super) async fn stop(&mut self) {
    let _ = self._stop.send(());
    // The sender is dropped, which is an error here, when the thread ends.
    while self.ended.changed().await.is_ok() {}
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
