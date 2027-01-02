use std::sync::Mutex;
use std::time::Duration;

use tokio::net::windows::named_pipe::NamedPipeClient;
use tokio::sync::mpsc;
use tokio::time::Instant;

use super::{
  security,
  server::{read_frame, write_frame},
  uptime_ms,
};
use crate::enums::error::PlatformError;
use crate::models::{
  AttemptResult, CpuCcdTemperature, CpuCoreTemperature, CpuTemperatureNotAnswered,
  MotherboardNotAnswered, MotherboardSensorCollection, SensorAvailability,
  TemperatureSample, hardware::SuperIoChipIdDiagnostics,
};
use crate::sensor_service::protocol::*;
use crate::utils::sync::lock_unpoisoned;

enum State {
  Connecting,
  Connected(Box<Snapshot>),
  Unavailable(String),
}

static CLIENT: Mutex<State> = Mutex::new(State::Connecting);

#[derive(Debug)]
pub enum SampleError {
  Connecting,
  Unavailable(String),
}

impl std::fmt::Display for SampleError {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      Self::Connecting => f.write_str("Connecting to the Windows sensor service"),
      Self::Unavailable(reason) => f.write_str(reason),
    }
  }
}

fn sample<T: Clone>(
  select: impl FnOnce(&Snapshot) -> &Reading<T>,
) -> Result<T, SampleError> {
  let state = lock_unpoisoned(&CLIENT);

  match &*state {
    State::Connecting => Err(SampleError::Connecting),
    State::Unavailable(error) => Err(SampleError::Unavailable(error.clone())),
    State::Connected(snapshot) => {
      let reading = select(snapshot);

      if reading.is_fresh(uptime_ms()) {
        Ok(reading.value.clone())
      } else {
        Err(SampleError::Connecting)
      }
    }
  }
}

pub fn temperature() -> Result<TemperatureSample, SampleError> {
  sample(|v| &v.temperature)
}

pub fn power() -> Result<CpuPower, SampleError> {
  sample(|v| &v.power)
}

pub fn motherboard() -> Result<MotherboardSensorCollection, SampleError> {
  sample(|v| &v.motherboard)
}

/// Whether the latest CPU temperature attempt answered, and why not.
pub fn temperature_result()
-> Result<AttemptResult<CpuTemperatureNotAnswered>, SampleError> {
  sample(|v| &v.temperature_result)
}

/// Whether the latest Super I/O attempt answered, and why not.
pub fn motherboard_result() -> Result<AttemptResult<MotherboardNotAnswered>, SampleError>
{
  sample(|v| &v.motherboard_result)
}

pub async fn cpu_core_temperatures() -> Result<Vec<CpuCoreTemperature>, PlatformError> {
  use crate::providers::windows::pawn_io::cpu::core_temperature::supported_profile;

  if supported_profile().is_none() {
    return Ok(Vec::new());
  }

  let response = async {
    let mut connection = handshake().await?;
    connection.request(Operation::CpuCoreTemperatures).await
  }
  .await;
  decode_cpu_core_temperature_response(response, uptime_ms())
}

fn decode_cpu_core_temperature_response(
  response: Result<Payload, String>,
  now: u64,
) -> Result<Vec<CpuCoreTemperature>, PlatformError> {
  match response.map_err(PlatformError::unavailable)? {
    Payload::CpuCoreTemperatures(reading) => decode_cpu_temperature_sample(reading, now),
    _ => Err(PlatformError::fault(
      "Unexpected CPU core temperature response from the Windows sensor service",
    )),
  }
}

pub async fn cpu_ccd_temperatures() -> Result<Vec<CpuCcdTemperature>, PlatformError> {
  use crate::providers::windows::pawn_io::cpu::ccd_temperature::is_supported_processor;

  if !is_supported_processor() {
    return Ok(Vec::new());
  }

  let response = async {
    let mut connection = handshake().await?;
    connection.request(Operation::CpuCcdTemperatures).await
  }
  .await;
  decode_cpu_ccd_temperature_response(response, uptime_ms())
}

fn decode_cpu_ccd_temperature_response(
  response: Result<Payload, String>,
  now: u64,
) -> Result<Vec<CpuCcdTemperature>, PlatformError> {
  match response.map_err(PlatformError::unavailable)? {
    Payload::CpuCcdTemperatures(reading) => decode_cpu_temperature_sample(reading, now),
    _ => Err(PlatformError::fault(
      "Unexpected CPU CCD temperature response from the Windows sensor service",
    )),
  }
}

fn decode_cpu_temperature_sample<T>(
  reading: Option<Reading<Vec<T>>>,
  now: u64,
) -> Result<Vec<T>, PlatformError> {
  let Some(reading) = reading else {
    // An explicit no-sample reply can represent an excluded topology.
    return Ok(Vec::new());
  };
  if !reading.is_fresh(now) {
    return Err(PlatformError::unavailable(
      "Windows sensor service returned an out-of-date CPU temperature sample",
    ));
  }
  if reading.value.is_empty() {
    return Err(PlatformError::fault(
      "Windows sensor service returned a CPU temperature sample without slots",
    ));
  }
  Ok(reading.value)
}

pub async fn status() -> bool {
  handshake().await.is_ok()
}

pub async fn diagnostics() -> SuperIoChipIdDiagnostics {
  let result = async {
    let mut connection = handshake().await?;
    match connection.request(Operation::Diagnostics).await? {
      Payload::Diagnostics(value) => Ok(value),
      _ => Err("Unexpected sensor diagnostics response".into()),
    }
  }
  .await;

  result.unwrap_or_else(|error| SuperIoChipIdDiagnostics {
    platform_supported: true,
    pawnio: None,
    slots: Vec::new(),
    error: Some(error),
  })
}

pub(super) struct Connection {
  pipe: NamedPipeClient,
  generation: u64,
}

impl Connection {
  async fn request(&mut self, operation: Operation) -> Result<Payload, String> {
    let reply = exchange(&mut self.pipe, operation).await?;

    if reply.generation != self.generation {
      return Err("Sensor service generation changed".into());
    }

    Ok(reply.payload)
  }
}

/// A capture that ends when this is dropped. The service also ends it when it is
/// not asked anything for 15 seconds.
///
/// A request that fails or is cancelled ends it too. Its answer could still
/// arrive, and would be taken for the answer to the next request.
pub struct PerformanceCapture(Option<Connection>);

impl PerformanceCapture {
  fn new(connection: Connection) -> Self {
    Self(Some(connection))
  }

  pub async fn start(
    executable: String,
    evidence: Evidence,
  ) -> Result<Result<Self, CaptureRefusal>, PlatformError> {
    let mut connection = handshake().await.map_err(PlatformError::unavailable)?;
    let operation = Operation::StartCapture {
      executable,
      evidence,
    };
    let reply = connection.request(operation).await;
    match reply.map_err(PlatformError::unavailable)? {
      Payload::CaptureStarted(started) => Ok(started.map(|()| Self::new(connection))),
      _ => Err(unexpected_capture_response()),
    }
  }

  /// Takes the next frames. Read again while `remaining` is not zero.
  pub async fn read_frames(&mut self) -> Result<FrameBatch, PlatformError> {
    match self.request(Operation::ReadFrames).await? {
      Payload::Frames(Some(batch)) => Ok(*batch),
      _ => Err(unexpected_capture_response()),
    }
  }

  /// Explains up to `MAX_INTERVALS` intervals of one thread. Without any, this
  /// only returns the state of the capture.
  pub async fn explain(
    &mut self,
    thread_id: u32,
    intervals: Vec<Interval>,
  ) -> Result<ThreadReport, PlatformError> {
    let operation = Operation::ExplainThread {
      thread_id,
      intervals,
    };
    self.threads(operation).await
  }

  pub async fn active_threads(
    &mut self,
    interval: Interval,
  ) -> Result<ThreadReport, PlatformError> {
    self
      .threads(Operation::ListActiveThreads { interval })
      .await
  }

  /// Stops recording. What was recorded can still be read and asked about.
  pub async fn stop(&mut self) -> Result<CaptureEnd, PlatformError> {
    match self.request(Operation::StopCapture).await? {
      Payload::CaptureEnded(Some(end)) => Ok(end),
      _ => Err(unexpected_capture_response()),
    }
  }

  async fn threads(
    &mut self,
    operation: Operation,
  ) -> Result<ThreadReport, PlatformError> {
    match self.request(operation).await? {
      Payload::Threads(Some(report)) => Ok(*report),
      _ => Err(unexpected_capture_response()),
    }
  }

  async fn request(&mut self, operation: Operation) -> Result<Payload, PlatformError> {
    let mut connection = self
      .0
      .take()
      .ok_or_else(|| PlatformError::unavailable("The capture has ended"))?;
    let reply = connection.request(operation).await;
    let payload = reply.map_err(PlatformError::unavailable)?;
    self.0 = Some(connection);
    Ok(payload)
  }
}

fn unexpected_capture_response() -> PlatformError {
  PlatformError::fault("Unexpected capture response from the Windows sensor service")
}

pub(super) async fn handshake() -> Result<Connection, String> {
  let mut pipe = security::connect().await?;
  let reply = exchange(&mut pipe, Operation::Hello).await?;

  if reply.generation == 0 || !matches!(reply.payload, Payload::Hello { .. }) {
    return Err("Invalid sensor service handshake".into());
  }

  Ok(Connection {
    pipe,
    generation: reply.generation,
  })
}

async fn exchange(
  pipe: &mut NamedPipeClient,
  operation: Operation,
) -> Result<Reply, String> {
  let limit = match operation {
    // The service answers once the recorder has started or fully stopped.
    Operation::StartCapture { .. } | Operation::StopCapture => Duration::from_secs(10),
    _ => Duration::from_secs(2),
  };
  tokio::time::timeout(limit, async {
    write_frame(
      pipe,
      &Request {
        version: VERSION,
        operation,
      },
    )
    .await?;

    let reply: Reply = read_frame(pipe).await?;

    if reply.version != VERSION {
      return Err("Sensor service protocol mismatch".into());
    }

    if let Payload::Failure(error) = &reply.payload {
      return Err(error.clone());
    }

    Ok(reply)
  })
  .await
  .map_err(|_| "Sensor service request timed out".to_string())?
}

/// Why the motherboard sensors are unavailable, when that differs from the last
/// reason logged. The service keeps no log, so only this client can record it. A
/// PC without a supported chip is not a failure.
fn new_motherboard_failure(
  logged: &mut Option<String>,
  result: &AttemptResult<MotherboardNotAnswered>,
  availability: &SensorAvailability,
) -> Option<String> {
  let AttemptResult::NotAnswered(_) = result else {
    return None;
  };
  let SensorAvailability::Unavailable { reason } = availability else {
    return None;
  };
  if logged.as_ref() == Some(reason) {
    return None;
  }
  *logged = Some(reason.clone());
  logged.clone()
}

/// Only collector ticks trigger sampling. The one-slot channel coalesces
/// ticks while a request is in flight without delaying other monitor data.
pub(crate) async fn collect(mut ticks: mpsc::Receiver<()>) {
  let mut connection = None;
  let mut retry_at = Instant::now();
  let mut backoff = Duration::from_secs(1);
  let mut logged_failure = None;

  while ticks.recv().await.is_some() && !ticks.is_closed() {
    if Instant::now() < retry_at {
      continue;
    }

    let result = async {
      let pipe = match &mut connection {
        Some(pipe) => pipe,
        None => connection.insert(handshake().await?),
      };
      match pipe.request(Operation::Sample).await? {
        Payload::Snapshot(snapshot) => Ok(snapshot),
        _ => Err("Unexpected sensor response".to_string()),
      }
    }
    .await;

    let mut state = lock_unpoisoned(&CLIENT);
    match result {
      Ok(snapshot) => {
        if let Some(reason) = new_motherboard_failure(
          &mut logged_failure,
          &snapshot.motherboard_result.value,
          &snapshot.motherboard.value.availability,
        ) {
          crate::log_warn!(
            "motherboard_sensors_not_answered",
            "sensor_service::client",
            Some(reason)
          );
        }
        *state = State::Connected(snapshot);
        backoff = Duration::from_secs(1);
      }
      Err(error) => {
        connection = None;
        retry_at = Instant::now() + backoff;
        backoff = (backoff * 2).min(Duration::from_secs(30));

        if !matches!(&*state, State::Unavailable(previous) if previous == &error) {
          crate::log_warn!(
            "sensor_service_unavailable",
            "sensor_service::client",
            Some(error.clone())
          );
        }

        *state = State::Unavailable(error);
      }
    }
  }

  *lock_unpoisoned(&CLIENT) = State::Connecting;
}

#[cfg(test)]
mod tests {
  use super::*;

  #[tokio::test]
  async fn a_late_answer_is_not_taken_for_the_next_one() {
    use tokio::net::windows::named_pipe::{ClientOptions, ServerOptions};

    let name = format!(r"\\.\pipe\hardviz-late-answer-{}", std::process::id());
    let mut server = ServerOptions::new().create(&name).unwrap();
    let pipe = ClientOptions::new().open(&name).unwrap();
    server.connect().await.unwrap();
    let mut capture = PerformanceCapture::new(Connection {
      pipe,
      generation: 1,
    });

    let cancelled =
      tokio::time::timeout(Duration::from_millis(50), capture.explain(10, Vec::new()));
    assert!(cancelled.await.is_err());

    let _: Request = read_frame(&mut server).await.unwrap();
    let late = Reply {
      version: VERSION,
      generation: 1,
      payload: Payload::CaptureEnded(Some(CaptureEnd::Stopped)),
    };
    let _ = write_frame(&mut server, &late).await;

    assert!(capture.stop().await.is_err());
    // The service ends the capture when the pipe closes.
    assert!(read_frame::<Request>(&mut server).await.is_err());
  }

  #[test]
  fn a_motherboard_failure_is_logged_once_per_reason() {
    let failed = AttemptResult::NotAnswered(MotherboardNotAnswered::AccessFailed);
    let denied = SensorAvailability::unavailable("access denied".to_string());
    let timeout = SensorAvailability::unavailable("timed out".to_string());
    let no_chip = AttemptResult::NotAnswered(MotherboardNotAnswered::NoChip);
    let unsupported = SensorAvailability::unsupported("no chip".to_string());
    let mut logged = None;
    let mut next = |result: &_, availability: &_| {
      new_motherboard_failure(&mut logged, result, availability)
    };

    assert_eq!(next(&no_chip, &unsupported), None);
    assert_eq!(next(&failed, &denied).as_deref(), Some("access denied"));
    assert_eq!(next(&failed, &denied), None);
    assert_eq!(next(&AttemptResult::Pending, &timeout), None);
    assert_eq!(
      next(&AttemptResult::Answered, &SensorAvailability::Available),
      None
    );
    assert_eq!(next(&failed, &denied), None);
    assert_eq!(next(&failed, &timeout).as_deref(), Some("timed out"));
  }

  fn core_response(acquired_at_ms: u64, value: Vec<CpuCoreTemperature>) -> Payload {
    Payload::CpuCoreTemperatures(Some(Reading {
      acquired_at_ms,
      value,
    }))
  }

  #[test]
  fn cpu_core_temperature_transport_failures_are_distinct_from_no_sample() {
    for reason in [
      "Windows sensor service is not installed",
      "Invalid sensor service handshake",
      "Sensor service request timed out",
    ] {
      assert_eq!(
        decode_cpu_core_temperature_response(Err(reason.into()), 100),
        Err(PlatformError::unavailable(reason))
      );
    }
    assert_eq!(
      decode_cpu_core_temperature_response(Ok(Payload::CpuCoreTemperatures(None)), 100),
      Ok(Vec::new())
    );
  }

  #[test]
  fn cpu_ccd_temperature_keeps_transport_failure_separate_from_empty() {
    assert_eq!(
      decode_cpu_ccd_temperature_response(Err("timed out".into()), 100),
      Err(PlatformError::unavailable("timed out")),
    );
    assert_eq!(
      decode_cpu_ccd_temperature_response(Ok(Payload::CpuCcdTemperatures(None)), 100),
      Ok(Vec::new()),
    );
    assert!(matches!(
      decode_cpu_ccd_temperature_response(Ok(Payload::CpuCoreTemperatures(None)), 100),
      Err(PlatformError::Fault { .. }),
    ));
  }

  #[test]
  fn cpu_core_temperature_requires_a_fresh_sample_with_slots() {
    let readings = vec![
      CpuCoreTemperature {
        processor_group: 0,
        logical_processor: 0,
        temperature_celsius: Some(54.0),
      },
      CpuCoreTemperature {
        processor_group: 0,
        logical_processor: 2,
        temperature_celsius: None,
      },
    ];
    let acquisition = 100;

    assert_eq!(
      decode_cpu_core_temperature_response(
        Ok(core_response(acquisition, readings.clone())),
        acquisition + FRESHNESS_MS,
      ),
      Ok(readings.clone())
    );
    for now in [acquisition - 1, acquisition + FRESHNESS_MS + 1] {
      assert!(matches!(
        decode_cpu_core_temperature_response(
          Ok(core_response(acquisition, readings.clone())),
          now,
        ),
        Err(PlatformError::Unavailable { .. })
      ));
    }

    for invalid in [
      core_response(acquisition, Vec::new()),
      Payload::Hello {
        service_version: "synthetic".into(),
      },
    ] {
      assert!(matches!(
        decode_cpu_core_temperature_response(Ok(invalid), acquisition),
        Err(PlatformError::Fault { .. })
      ));
    }
  }
}
