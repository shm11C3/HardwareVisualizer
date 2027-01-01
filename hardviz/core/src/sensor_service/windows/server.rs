use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Serialize, de::DeserializeOwned};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::windows::named_pipe::NamedPipeServer;
use tokio::sync::{OwnedSemaphorePermit, Semaphore, watch};

use super::{
  MAX_CLIENTS,
  capture::{self, CaptureSlot, FrameCapture, ThreadCapture},
  core_temperatures::CoreTemperatures,
  providers::Providers,
  security,
};
use crate::sensor_service::protocol::*;

static INVALIDATE: AtomicBool = AtomicBool::new(false);
const ACCEPT_BACKOFF: Duration = Duration::from_millis(50);
const PROVIDER_GATE_TIMEOUT: Duration = Duration::from_secs(5);
/// Within the time the service asks Windows for when it stops.
const CAPTURE_STOP_TIMEOUT: Duration = Duration::from_secs(7);

/// Frames and threads can be captured at the same time.
struct Captures {
  frames: CaptureSlot,
  threads: CaptureSlot,
}

pub(super) fn invalidate() {
  INVALIDATE.store(true, Ordering::Release);
  super::core_temperatures::invalidate();
}

pub(super) async fn read_frame<T: DeserializeOwned>(
  stream: &mut (impl AsyncRead + Unpin),
) -> Result<T, String> {
  let length = stream.read_u32_le().await.map_err(|e| e.to_string())? as usize;

  if length == 0 || length > MAX_FRAME {
    return Err("Invalid sensor service frame length".into());
  }

  let mut bytes = vec![0; length];
  stream
    .read_exact(&mut bytes)
    .await
    .map_err(|e| e.to_string())?;

  serde_json::from_slice(&bytes).map_err(|e| e.to_string())
}

pub(super) async fn write_frame<T: Serialize>(
  stream: &mut (impl AsyncWrite + Unpin),
  value: &T,
) -> Result<(), String> {
  let bytes = serde_json::to_vec(value).map_err(|e| e.to_string())?;

  if bytes.is_empty() || bytes.len() > MAX_FRAME {
    return Err("Sensor service response exceeds frame limit".into());
  }

  stream
    .write_u32_le(bytes.len() as u32)
    .await
    .map_err(|e| e.to_string())?;
  stream.write_all(&bytes).await.map_err(|e| e.to_string())
}

pub(super) async fn serve(
  mut stop: watch::Receiver<bool>,
  on_ready: impl FnOnce(),
) -> Result<(), String> {
  let mut random = [0u8; 8];
  getrandom::fill(&mut random).map_err(|e| e.to_string())?;

  let generation = u64::from_le_bytes(random).max(1);
  let providers = Arc::new(Mutex::new(Providers::new()));
  // Single-flight async gate so slow/hung hardware calls never pile up multiple
  // `spawn_blocking` threads against `Mutex<Providers>`.
  let providers_gate = Arc::new(Semaphore::new(1));
  let core_temperatures = Arc::new(CoreTemperatures::default());
  let clients = Arc::new(Semaphore::new(MAX_CLIENTS));
  let captures = Arc::new(Captures {
    frames: CaptureSlot::new(),
    threads: CaptureSlot::new(),
  });
  capture::remove_leftover_sessions();
  let mut pipe = security::server_pipe(true)?;
  // Only report SERVICE_RUNNING after the initial named pipe exists.
  on_ready();
  let mut housekeeping = tokio::time::interval(Duration::from_secs(1));

  while !*stop.borrow() {
    tokio::select! {
      biased;

      changed = stop.changed() => {
        if changed.is_err() || *stop.borrow() {
          break;
        }
      }

      connected = pipe.connect() => {
        if let Err(error) = connected {
          crate::log_warn!(
            "sensor_service_pipe_connect_failed",
            "sensor_service::serve",
            Some(error.to_string())
          );
          let _ = pipe.disconnect();
          backoff_or_stop(&mut stop, ACCEPT_BACKOFF).await;
          continue;
        }

        let Some(permit) = admit_client(&mut pipe, &clients) else {
          backoff_or_stop(&mut stop, ACCEPT_BACKOFF).await;
          continue;
        };

        // Keep an instance alive while creating the next one so a caller
        // cannot squat the name between connections. If creating the next
        // instance transiently fails, disconnect this client and keep the
        // existing listener owning the endpoint name.
        let next = match security::server_pipe(false) {
          Ok(next) => next,
          Err(error) => {
            crate::log_warn!(
              "sensor_service_next_pipe_failed",
              "sensor_service::serve",
              Some(error)
            );
            let _ = pipe.disconnect();
            drop(permit);
            backoff_or_stop(&mut stop, ACCEPT_BACKOFF).await;
            continue;
          }
        };
        let connected = std::mem::replace(&mut pipe, next);

        let providers = Arc::clone(&providers);
        let providers_gate = Arc::clone(&providers_gate);
        let core_temperatures = Arc::clone(&core_temperatures);
        let captures = Arc::clone(&captures);
        let client_stop = stop.clone();
        tokio::spawn(async move {
          let _permit = permit;

          if let Err(error) = connection(
            connected,
            generation,
            providers,
            providers_gate,
            core_temperatures,
            captures,
            client_stop,
          )
          .await
          {
            crate::log_debug!("sensor_service_client_disconnected", "sensor_service::serve", Some(error));
          }
        });
      }

      _ = housekeeping.tick() => {
        if let Ok(mut state) = providers.try_lock() { state.expire_idle(); }
        core_temperatures.reap_stale_worker();
      }
    }
  }

  tokio::join!(
    captures.frames.wait_until_free(CAPTURE_STOP_TIMEOUT),
    captures.threads.wait_until_free(CAPTURE_STOP_TIMEOUT),
  );
  Ok(())
}

fn capture_caller(pipe: &NamedPipeServer) -> Result<security::Identity, CaptureRefusal> {
  security::caller(pipe).map_err(|error| {
    crate::log_warn!(
      "capture_caller_unknown",
      "sensor_service::capture_caller",
      Some(error)
    );
    CaptureRefusal::CallerUnknown
  })
}

fn has_waiting_frames(payload: &Payload) -> bool {
  matches!(payload, Payload::FrameCapture(Some(batch)) if batch.remaining > 0)
}

async fn backoff_or_stop(stop: &mut watch::Receiver<bool>, duration: Duration) {
  if *stop.borrow_and_update() {
    return;
  }
  tokio::select! {
    biased;
    _ = stop.changed() => {}
    _ = tokio::time::sleep(duration) => {}
  }
}

fn admit_client(
  pipe: &mut NamedPipeServer,
  clients: &Arc<Semaphore>,
) -> Option<OwnedSemaphorePermit> {
  match Arc::clone(clients).try_acquire_owned() {
    Ok(permit) => Some(permit),
    Err(_) => {
      // Reuse the listening instance at capacity instead of creating an
      // eighteenth instance or releasing ownership of the endpoint name.
      let _ = pipe.disconnect();
      None
    }
  }
}

async fn wait_or_stop<T>(
  stop: &mut watch::Receiver<bool>,
  fut: impl std::future::Future<Output = T>,
) -> Option<T> {
  if *stop.borrow_and_update() {
    return None;
  }
  tokio::select! {
    biased;
    _ = stop.changed() => None,
    result = fut => Some(result),
  }
}

async fn connection(
  mut pipe: NamedPipeServer,
  generation: u64,
  providers: Arc<Mutex<Providers>>,
  providers_gate: Arc<Semaphore>,
  core_temperatures: Arc<CoreTemperatures>,
  captures: Arc<Captures>,
  mut stop: watch::Receiver<bool>,
) -> Result<(), String> {
  let Some(hello_result) = wait_or_stop(
    &mut stop,
    tokio::time::timeout(Duration::from_secs(3), read_frame::<Request>(&mut pipe)),
  )
  .await
  else {
    return Ok(());
  };
  let hello = hello_result.map_err(|_| "Sensor handshake timed out")??;
  hello.validate()?;

  if !matches!(hello.operation, Operation::Hello) {
    return Err("Hello must precede sensor requests".into());
  }

  let response = Reply {
    version: VERSION,
    generation,
    payload: Payload::Hello {
      service_version: super::host::build_version().to_string(),
    },
  };
  let Some(write_result) = wait_or_stop(
    &mut stop,
    tokio::time::timeout(Duration::from_secs(2), write_frame(&mut pipe, &response)),
  )
  .await
  else {
    return Ok(());
  };
  write_result.map_err(|_| "Sensor handshake write timed out")??;

  // Ends with the connection, however that ends.
  let mut capture: Option<FrameCapture> = None;
  let mut thread_capture: Option<ThreadCapture> = None;

  loop {
    let Some(request_result) = wait_or_stop(
      &mut stop,
      tokio::time::timeout(Duration::from_secs(15), read_frame::<Request>(&mut pipe)),
    )
    .await
    else {
      return Ok(());
    };
    let request = request_result.map_err(|_| "Sensor pipe read timed out")??;
    request.validate()?;

    let payload = match request.operation {
      Operation::Hello => return Err("Duplicate Hello".into()),
      Operation::CpuCoreTemperatures => {
        let Some(reading) = wait_or_stop(&mut stop, core_temperatures.request()).await
        else {
          return Ok(());
        };
        Payload::CpuCoreTemperatures(reading)
      }
      Operation::StartFrameCapture { executable } => {
        let started = match capture_caller(&pipe) {
          Ok(caller) => {
            let start = captures.frames.start_frames(caller, executable);
            let Some(started) = wait_or_stop(&mut stop, start).await else {
              return Ok(());
            };
            started
          }
          Err(refusal) => Err(refusal),
        };
        Payload::FrameCaptureStarted(started.map(|started| capture = Some(started)))
      }
      Operation::ReadFrameCapture => {
        Payload::FrameCapture(capture.as_ref().map(|capture| Box::new(capture.read())))
      }
      Operation::StopFrameCapture => {
        if let Some(capture) = &mut capture
          && wait_or_stop(&mut stop, capture.stop()).await.is_none()
        {
          return Ok(());
        }
        Payload::FrameCapture(capture.as_ref().map(|capture| Box::new(capture.read())))
      }
      Operation::StartThreadCapture { executable } => {
        let started = match capture_caller(&pipe) {
          Ok(caller) => {
            let start = captures.threads.start_threads(caller, executable);
            let Some(started) = wait_or_stop(&mut stop, start).await else {
              return Ok(());
            };
            started
          }
          Err(refusal) => Err(refusal),
        };
        Payload::ThreadCaptureStarted(
          started.map(|started| thread_capture = Some(started)),
        )
      }
      operation @ (Operation::ExplainThread { .. }
      | Operation::ListActiveThreads { .. }
      | Operation::StopThreadCapture) => {
        let report = match &mut thread_capture {
          None => None,
          Some(capture) => {
            let answer = async {
              match operation {
                Operation::ExplainThread {
                  thread_id,
                  intervals,
                } => capture.explain(thread_id, intervals).await,
                Operation::ListActiveThreads { interval } => {
                  capture.active(interval).await
                }
                _ => {
                  capture.stop().await;
                  capture.status().await
                }
              }
            };
            let Some(report) = wait_or_stop(&mut stop, answer).await else {
              return Ok(());
            };
            Some(Box::new(report?))
          }
        };
        Payload::ThreadCapture(report)
      }
      operation @ (Operation::Sample
      | Operation::Diagnostics
      | Operation::CpuCcdTemperatures) => {
        let Some(gate_result) = wait_or_stop(
          &mut stop,
          tokio::time::timeout(
            PROVIDER_GATE_TIMEOUT,
            Arc::clone(&providers_gate).acquire_owned(),
          ),
        )
        .await
        else {
          return Ok(());
        };
        let gate_permit = gate_result
          .map_err(|_| "Sensor sampler busy")?
          .map_err(|_| "Sensor sampler closed")?;

        let owner = Arc::clone(&providers);
        tokio::task::spawn_blocking(move || {
          let _gate_permit = gate_permit;
          #[expect(
            clippy::disallowed_methods,
            reason = "a panic may have interrupted a device or driver session, so poisoned providers are no longer sampled"
          )]
          let mut providers = owner.lock().map_err(|_| "Sensor sampler unavailable")?;

          if INVALIDATE.swap(false, Ordering::AcqRel) {
            providers.reset();
          }

          Ok::<_, String>(match operation {
            Operation::Sample => Payload::Snapshot(Box::new(providers.sample())),
            Operation::Diagnostics => Payload::Diagnostics(providers.diagnostics()),
            Operation::CpuCcdTemperatures => {
              Payload::CpuCcdTemperatures(providers.cpu_ccd_temperatures())
            }
            _ => unreachable!("handled without the provider gate"),
          })
        })
        .await
        .map_err(|e| e.to_string())??
      }
    };

    let more_frames = has_waiting_frames(&payload);
    let reply = Reply {
      version: VERSION,
      generation,
      payload,
    };
    let Some(write_result) = wait_or_stop(
      &mut stop,
      tokio::time::timeout(Duration::from_secs(2), write_frame(&mut pipe, &reply)),
    )
    .await
    else {
      return Ok(());
    };
    write_result.map_err(|_| "Slow sensor client")??;

    // A client cannot turn IPC requests into unbounded hardware work. Frames
    // that are already recorded need none, and can outnumber one reply per pause.
    if !more_frames {
      backoff_or_stop(&mut stop, Duration::from_millis(250)).await;
    }
    if *stop.borrow() {
      return Ok(());
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn only_waiting_frames_skip_the_pause_after_a_reply() {
    let batch = |remaining| {
      Payload::FrameCapture(Some(Box::new(FrameBatch {
        state: CaptureState::Recording,
        qpc_frequency: 1,
        frames: Vec::new(),
        breaks: Vec::new(),
        remaining,
        loss: None,
        unidentified_rows: 0,
        malformed_rows: 0,
      })))
    };
    assert!(has_waiting_frames(&batch(1)));
    assert!(!has_waiting_frames(&batch(0)));
    assert!(!has_waiting_frames(&Payload::FrameCapture(None)));
    assert!(!has_waiting_frames(&Payload::CpuCcdTemperatures(None)));
  }

  #[tokio::test]
  async fn excess_clients_leave_the_listener_available_and_its_name_owned() {
    use tokio::net::windows::named_pipe::{ClientOptions, ServerOptions};

    let name = format!(r"\\.\pipe\Hardviz.CapacityTest.{}", std::process::id());
    let mut listener = ServerOptions::new()
      .first_pipe_instance(true)
      .max_instances(1)
      .create(&name)
      .unwrap();
    let clients = Arc::new(Semaphore::new(1));
    let held = Arc::clone(&clients).acquire_owned().await.unwrap();

    for _ in 0..3 {
      let (connected, client) = tokio::join!(listener.connect(), async {
        tokio::task::yield_now().await;
        ClientOptions::new().open(&name).unwrap()
      });
      connected.unwrap();
      let busy = ClientOptions::new().open(&name).unwrap_err();
      assert_eq!(
        busy.raw_os_error(),
        Some(windows::Win32::Foundation::ERROR_PIPE_BUSY.0 as i32)
      );

      assert!(admit_client(&mut listener, &clients).is_none());
      assert!(
        ServerOptions::new()
          .first_pipe_instance(true)
          .create(&name)
          .is_err()
      );
      drop(client);
    }

    drop(held);
    let (connected, _client) = tokio::join!(listener.connect(), async {
      tokio::task::yield_now().await;
      ClientOptions::new().open(&name).unwrap()
    });
    connected.unwrap();
    assert!(admit_client(&mut listener, &clients).is_some());
  }

  #[tokio::test]
  async fn framing_rejects_length_before_payload_allocation() {
    let (mut writer, mut reader) = tokio::io::duplex(16);
    writer.write_u32_le(MAX_FRAME as u32 + 1).await.unwrap();
    assert!(
      read_frame::<Request>(&mut reader)
        .await
        .unwrap_err()
        .contains("length")
    );
  }

  #[tokio::test]
  async fn fragmented_sample_request_is_decoded() {
    let (mut writer, mut reader) = tokio::io::duplex(8);
    let request = Request {
      version: VERSION,
      operation: Operation::Sample,
    };

    let send = tokio::spawn(async move {
      write_frame(&mut writer, &request).await.unwrap();
    });

    let parsed: Request = read_frame(&mut reader).await.unwrap();
    parsed.validate().unwrap();
    assert!(matches!(parsed.operation, Operation::Sample));
    send.await.unwrap();
  }

  #[tokio::test]
  async fn stop_signal_cancels_waiting_and_backoff_immediately() {
    let (stop_tx, mut stop_rx) = watch::channel(false);
    let wait_task = tokio::spawn(async move {
      wait_or_stop(&mut stop_rx, std::future::pending::<()>()).await
    });
    tokio::task::yield_now().await;
    stop_tx.send(true).unwrap();

    let result = tokio::time::timeout(Duration::from_millis(200), wait_task)
      .await
      .expect("stop signal must cancel wait immediately")
      .unwrap();
    assert!(result.is_none());
  }
}
