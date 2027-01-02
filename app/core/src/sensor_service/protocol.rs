use serde::{Deserialize, Serialize};

use crate::models::hardware::SuperIoChipIdDiagnostics;
use crate::models::{
  AttemptResult, CpuCcdTemperature, CpuCoreTemperature, CpuTemperatureNotAnswered,
  MotherboardNotAnswered, MotherboardSensorCollection, SensorSupport, TemperatureSample,
};

/// Version 3 adds the typed attempt results to `Snapshot`.
pub const VERSION: u32 = 3;
pub const MAX_FRAME: usize = 64 * 1024;
pub const FRESHNESS_MS: u64 = 5_000;

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
  pub version: u32,
  pub operation: Operation,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Operation {
  Hello,
  Sample,
  Diagnostics,
  // Additive v2 operation. Clients request it over a separate connection,
  // so a service predating it can keep serving ordinary sample batches.
  CpuCoreTemperatures,
  CpuCcdTemperatures,
  /// Record the caller's own processes with this executable name, including ones
  /// that start later. The capture belongs to the connection.
  StartCapture {
    executable: String,
  },
  /// Explain intervals of one thread of the target. Without intervals, this only
  /// keeps the capture alive and returns its state.
  ExplainThread {
    thread_id: u32,
    intervals: Vec<Interval>,
  },
  /// List the threads of the target that were active in the interval.
  ListActiveThreads {
    interval: Interval,
  },
  /// What was recorded can still be asked about afterwards.
  StopCapture,
}

impl Request {
  pub fn validate(&self) -> Result<(), &'static str> {
    if self.version != VERSION {
      return Err("Sensor service protocol mismatch");
    }

    match &self.operation {
      Operation::StartCapture { executable } if !is_plain_file_name(executable) => {
        Err("The capture target must be a plain file name")
      }
      Operation::ExplainThread { intervals, .. }
        if intervals.len() > MAX_INTERVALS
          || !intervals.iter().all(Interval::is_valid) =>
      {
        Err("Invalid capture intervals")
      }
      Operation::ListActiveThreads { interval } if !interval.is_valid() => {
        Err("Invalid capture interval")
      }
      _ => Ok(()),
    }
  }
}

fn is_plain_file_name(name: &str) -> bool {
  const MAX_UTF16_UNITS: usize = 255;

  !name.trim_matches([' ', '.']).is_empty()
    && name.encode_utf16().count() <= MAX_UTF16_UNITS
    && !name.contains(|c: char| c.is_control() || r#"\/:*?"<>|"#.contains(c))
}

/// A provider result timed on the monotonic clock shared by both processes.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reading<T> {
  pub acquired_at_ms: u64,
  pub value: T,
}

impl<T> Reading<T> {
  pub fn is_fresh(&self, now_ms: u64) -> bool {
    now_ms >= self.acquired_at_ms && now_ms - self.acquired_at_ms <= FRESHNESS_MS
  }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CpuPower {
  pub watts: Option<f32>,
  pub support: SensorSupport,
}

/// A complete batch whose provider results can be unavailable independently.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Snapshot {
  pub temperature: Reading<TemperatureSample>,
  pub power: Reading<CpuPower>,
  pub motherboard: Reading<MotherboardSensorCollection>,
  /// Whether each attempt answered, and why not, taken from the same attempt
  /// as the reading of the same name and stamped with its acquisition time.
  pub temperature_result: Reading<AttemptResult<CpuTemperatureNotAnswered>>,
  pub motherboard_result: Reading<AttemptResult<MotherboardNotAnswered>>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reply {
  pub version: u32,
  pub generation: u64,
  pub payload: Payload,
}

#[derive(Debug, Serialize, Deserialize)]
pub enum Payload {
  Hello {
    service_version: String,
  },
  Snapshot(Box<Snapshot>),
  Diagnostics(SuperIoChipIdDiagnostics),
  CpuCoreTemperatures(Option<Reading<Vec<CpuCoreTemperature>>>),
  CpuCcdTemperatures(Option<Reading<Vec<CpuCcdTemperature>>>),
  CaptureStarted(Result<(), CaptureRefusal>),
  /// `None` when this connection has not started a capture. The same goes for
  /// `CaptureEnded`.
  Threads(Option<Box<ThreadReport>>),
  CaptureEnded(Option<CaptureEnd>),
  Failure(String),
}

/// Why a capture did not start.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CaptureRefusal {
  /// Another capture is running on this machine.
  Busy,
  /// Windows did not identify the user and session of the caller.
  CallerUnknown,
  /// Windows denied the trace session.
  SessionDenied,
  RecorderFailed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CaptureEnd {
  Stopped,
  SystemSuspended,
  TimeLimit,
  /// The recorder or its trace session ended without being asked to.
  RecorderFailed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CaptureState {
  Recording,
  Ended(CaptureEnd),
}

/// Performance counter ticks, without the end.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Interval {
  pub from_qpc: i64,
  pub to_qpc: i64,
}

impl Interval {
  fn is_valid(&self) -> bool {
    0 <= self.from_qpc && self.from_qpc < self.to_qpc
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum GraphicsRuntime {
  Dxgi,
  D3d9,
  /// Includes OpenGL and Vulkan, which the recorder does not tell apart.
  Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PresentMode {
  HardwareLegacyFlip,
  HardwareLegacyCopy,
  HardwareIndependentFlip,
  HardwareComposedIndependentFlip,
  ComposedFlip,
  ComposedCopyGpu,
  ComposedCopyCpu,
  Other,
}

/// One row of PresentMon. With frame generation, an application frame can have more
/// than one row, so a row count is not an application frame rate.
///
/// Durations are milliseconds. `None` means the recorder had no value, which is
/// different from a measured zero.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct FrameSample {
  pub process_id: u32,
  pub swap_chain: u64,
  /// When the CPU started the frame, in performance counter ticks.
  pub start_qpc: i64,
  pub runtime: GraphicsRuntime,
  pub sync_interval: i32,
  pub allows_tearing: bool,
  pub present_mode: PresentMode,
  pub frame_ms: Option<f32>,
  pub cpu_busy_ms: Option<f32>,
  pub cpu_wait_ms: Option<f32>,
  pub gpu_latency_ms: Option<f32>,
  pub gpu_time_ms: Option<f32>,
  pub gpu_busy_ms: Option<f32>,
  pub gpu_wait_ms: Option<f32>,
  pub display_latency_ms: Option<f32>,
  pub displayed_ms: Option<f32>,
}

/// What a thread did in a part of an interval.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ThreadWork {
  Running,
  /// It could run, but no processor was given to it.
  Ready,
  /// A read from a drive ended when the wait did. That does not prove a link.
  StorageRead,
  /// The same for a read of memory that was not loaded.
  PageRead,
  Sleeping,
  /// Only for the explained thread, which then had nothing to do.
  WaitingForMessages,
  WaitingUnknown,
  /// Outside the history, or not a thread of the target at that time.
  NotRecorded,
}

/// The thread that did the work of a part.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Actor {
  Itself,
  /// Another thread of the target, by its ID.
  Application(u32),
  /// A thread of a program that is not the target, by the ID of its process.
  /// Without one for programs that the caller may not identify.
  OtherProgram(Option<u32>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "(ThreadWork, Actor, i64)", into = "(ThreadWork, Actor, i64)")]
pub struct ThreadPart {
  pub work: ThreadWork,
  pub actor: Actor,
  pub ticks: i64,
}

impl From<ThreadPart> for (ThreadWork, Actor, i64) {
  fn from(part: ThreadPart) -> Self {
    (part.work, part.actor, part.ticks)
  }
}

impl From<(ThreadWork, Actor, i64)> for ThreadPart {
  fn from((work, actor, ticks): (ThreadWork, Actor, i64)) -> Self {
    Self { work, actor, ticks }
  }
}

/// Who used the processors while a thread was ready. The ticks of all logical
/// processors are added up.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProcessorUse {
  /// Other threads of the target.
  pub application: i64,
  /// Programs by the ID of their process, largest first.
  pub programs: Vec<(u32, i64)>,
  /// Every other program together.
  pub others: i64,
}

/// Where the time of one interval went. Waits for another thread are replaced by
/// what that thread did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ThreadExplanation {
  /// Largest first.
  pub parts: Vec<ThreadPart>,
  /// Ticks of the parts that did not fit.
  pub omitted_ticks: i64,
  /// How many sleeps the parts contain. Many short ones can be a check for
  /// something that is not ready yet.
  pub sleeps: u32,
  pub while_ready: ProcessorUse,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActiveThread {
  pub thread_id: u32,
  pub running_ticks: i64,
  pub ready_ticks: i64,
  pub read_ticks: i64,
}

/// Totals since the capture started. With any loss, a wait can have the wrong
/// reason.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ThreadLoss {
  pub etw_events: u64,
  pub etw_buffers: u64,
  /// Events the service could not process in time. The capture ends with the first
  /// of them, and no answer contains anything after it.
  pub dropped_events: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ThreadReport {
  pub state: CaptureState,
  pub qpc_frequency: i64,
  /// The time that can be asked about. Events arrive up to about a second late.
  pub covered: Option<Interval>,
  /// `None` while the loss is unknown, which is not the same as no loss.
  pub loss: Option<ThreadLoss>,
  /// Processes that could not be checked and are not part of the target.
  pub unidentified_processes: u64,
  /// One for each requested interval, in the same order.
  pub explanations: Vec<ThreadExplanation>,
  pub active: Vec<ActiveThread>,
}

// The most one request asks for and one reply carries, so that it always fits
// `MAX_FRAME`.
pub const MAX_INTERVALS: usize = 50;
pub const MAX_THREAD_PARTS: usize = 12;
pub const MAX_NAMED_PROGRAMS: usize = 4;
pub const MAX_ACTIVE_THREADS: usize = 64;

#[cfg(test)]
fn decode_request(bytes: &[u8]) -> Result<Request, String> {
  if bytes.len() > MAX_FRAME {
    return Err("Sensor service frame exceeds limit".to_string());
  }

  let request: Request = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
  request.validate().map_err(str::to_string)?;

  Ok(request)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn rejects_unversioned_unknown_and_privileged_operations() {
    for bytes in [
      br#"{"operation":"Hello"}"#.as_slice(),
      br#"{"version":1,"operation":"Hello"}"#,
      br#"{"version":3,"operation":{"Sample":{"families":7}}}"#,
      br#"{"version":3,"operation":"Sample","path":"x.dll"}"#,
      br#"{"version":3,"operation":{"Execute":{"register":0}}}"#,
    ] {
      assert!(decode_request(bytes).is_err());
    }
    assert!(decode_request(&vec![b' '; MAX_FRAME + 1]).is_err());
    let sample = decode_request(br#"{"version":3,"operation":"Sample"}"#).unwrap();
    assert!(matches!(sample.operation, Operation::Sample));
  }

  #[test]
  fn cpu_core_request_is_typed_and_preserves_unavailable_siblings() {
    assert!(matches!(
      decode_request(br#"{"version":3,"operation":"CpuCoreTemperatures"}"#)
        .unwrap()
        .operation,
      Operation::CpuCoreTemperatures
    ));
    assert!(
      decode_request(
        br#"{"version":3,"operation":{"CpuCoreTemperatures":{"register":412}}}"#,
      )
      .is_err()
    );

    let values = vec![
      CpuCoreTemperature {
        processor_group: 0,
        logical_processor: 0,
        temperature_celsius: Some(53.0),
      },
      CpuCoreTemperature {
        processor_group: 0,
        logical_processor: 2,
        temperature_celsius: None,
      },
    ];
    let payload = Payload::CpuCoreTemperatures(Some(Reading {
      acquired_at_ms: 100,
      value: values.clone(),
    }));
    let bytes = serde_json::to_vec(&payload).unwrap();
    let decoded: Payload = serde_json::from_slice(&bytes).unwrap();
    let Payload::CpuCoreTemperatures(Some(decoded)) = decoded else {
      panic!("wrong payload");
    };
    assert_eq!(decoded.acquired_at_ms, 100);
    assert_eq!(decoded.value, values);
  }

  #[test]
  fn ccd_request_keeps_slot_and_package_readings_independent() {
    assert!(matches!(
      decode_request(br#"{"version":3,"operation":"CpuCcdTemperatures"}"#)
        .unwrap()
        .operation,
      Operation::CpuCcdTemperatures
    ));
    assert!(
      decode_request(
        br#"{"version":3,"operation":{"CpuCcdTemperatures":{"register":366932}}}"#,
      )
      .is_err()
    );
    let slots = vec![
      CpuCcdTemperature {
        package_index: 0,
        ccd_slot: 1,
        temperature_celsius: None,
      },
      CpuCcdTemperature {
        package_index: 0,
        ccd_slot: 2,
        temperature_celsius: Some(54.0),
      },
    ];
    let payload = Payload::CpuCcdTemperatures(Some(Reading {
      acquired_at_ms: 100,
      value: slots.clone(),
    }));
    let bytes = serde_json::to_vec(&payload).unwrap();
    let Payload::CpuCcdTemperatures(Some(decoded)) =
      serde_json::from_slice(&bytes).unwrap()
    else {
      panic!("wrong payload");
    };
    assert_eq!(decoded.value, slots);
    assert_eq!(decoded.acquired_at_ms, 100);

    let package = TemperatureSample {
      cpu_temperature: Some(63.0),
      ..Default::default()
    };
    let encoded = serde_json::to_value(&package).unwrap();
    assert_eq!(encoded["cpu_temperature"], 63.0);
    assert_eq!(encoded["sensor_temperatures"], serde_json::json!([]));
  }

  fn accepts(operation: &str) -> bool {
    let request = format!(r#"{{"version":{VERSION},"operation":{operation}}}"#);
    decode_request(request.as_bytes()).is_ok()
  }

  #[test]
  fn capture_requests_carry_only_a_plain_file_name() {
    let start = |executable: &str| {
      let executable = serde_json::to_string(executable).unwrap();
      accepts(&format!(
        r#"{{"StartCapture":{{"executable":{executable}}}}}"#
      ))
    };
    for name in ["game.exe", "テスト窓.exe", "My Game.exe", "a,b.exe"] {
      assert!(start(name), "{name}");
    }
    for name in [
      "",
      " ",
      "..",
      r"C:\game.exe",
      r"..\game.exe",
      "a/b.exe",
      "game.exe:stream",
      "*.exe",
      "game\n.exe",
      "game\" --x.exe",
      &"a".repeat(256),
    ] {
      assert!(!start(name), "{name:?}");
    }
    assert!(!accepts(
      r#"{"StartCapture":{"executable":"a.exe","arguments":"--x"}}"#
    ));
  }

  #[test]
  fn capture_requests_carry_a_limited_number_of_ordered_intervals() {
    let list = |from: i64, to: i64| {
      accepts(&format!(
        r#"{{"ListActiveThreads":{{"interval":{{"from_qpc":{from},"to_qpc":{to}}}}}}}"#
      ))
    };
    assert!(list(0, 1));
    for (from, to) in [(1, 1), (2, 1), (-1, 1), (i64::MIN, i64::MAX)] {
      assert!(!list(from, to), "{from} {to}");
    }

    let explain = |count: usize, interval: &str| {
      let intervals = vec![interval; count].join(",");
      accepts(&format!(
        r#"{{"ExplainThread":{{"thread_id":1,"intervals":[{intervals}]}}}}"#
      ))
    };
    let valid = r#"{"from_qpc":0,"to_qpc":1}"#;
    assert!(explain(0, valid));
    assert!(explain(MAX_INTERVALS, valid));
    assert!(!explain(MAX_INTERVALS + 1, valid));
    assert!(!explain(1, r#"{"from_qpc":1,"to_qpc":0}"#));
  }

  #[test]
  fn the_largest_thread_report_fits_one_reply() {
    let explanation = ThreadExplanation {
      parts: vec![
        ThreadPart {
          work: ThreadWork::WaitingForMessages,
          actor: Actor::OtherProgram(Some(u32::MAX)),
          ticks: i64::MAX,
        };
        MAX_THREAD_PARTS
      ],
      omitted_ticks: i64::MAX,
      sleeps: u32::MAX,
      while_ready: ProcessorUse {
        application: i64::MAX,
        programs: vec![(u32::MAX, i64::MAX); MAX_NAMED_PROGRAMS],
        others: i64::MAX,
      },
    };
    let active = ActiveThread {
      thread_id: u32::MAX,
      running_ticks: i64::MAX,
      ready_ticks: i64::MAX,
      read_ticks: i64::MAX,
    };
    // One reply carries only one of the lists.
    for (explanations, active) in [
      (vec![explanation; MAX_INTERVALS], Vec::new()),
      (Vec::new(), vec![active; MAX_ACTIVE_THREADS]),
    ] {
      let reply = Reply {
        version: VERSION,
        generation: u64::MAX,
        payload: Payload::Threads(Some(Box::new(ThreadReport {
          state: CaptureState::Ended(CaptureEnd::SystemSuspended),
          qpc_frequency: i64::MAX,
          covered: Some(Interval {
            from_qpc: i64::MAX,
            to_qpc: i64::MAX,
          }),
          loss: Some(ThreadLoss {
            etw_events: u64::MAX,
            etw_buffers: u64::MAX,
            dropped_events: u64::MAX,
          }),
          unidentified_processes: u64::MAX,
          explanations,
          active,
        }))),
      };

      let bytes = serde_json::to_vec(&reply).unwrap();
      assert!(bytes.len() <= MAX_FRAME, "{}", bytes.len());
      let decoded: Reply = serde_json::from_slice(&bytes).unwrap();
      assert!(matches!(decoded.payload, Payload::Threads(Some(_))));
    }
  }

  #[test]
  fn cached_values_expire_and_future_timestamps_are_rejected() {
    let reading = Reading {
      acquired_at_ms: 100,
      value: (),
    };
    assert!(!reading.is_fresh(99));
    assert!(reading.is_fresh(100 + FRESHNESS_MS));
    assert!(!reading.is_fresh(101 + FRESHNESS_MS));
  }

  #[test]
  fn snapshot_preserves_partial_availability_and_channel_identity() {
    use crate::models::{FanSpeedStatus, MotherboardFanSpeed, MotherboardSensorSample};

    let sample = MotherboardSensorCollection {
      sample: MotherboardSensorSample {
        temperatures: Vec::new(),
        fan_speeds: vec![MotherboardFanSpeed {
          name: "Fan 2".into(),
          rpm: None,
          status: FanSpeedStatus::Invalid,
          source: "NCT6799D / Super I/O".into(),
        }],
        voltages: Vec::new(),
        super_io_identification: None,
      },
      availability: crate::models::SensorAvailability::Available,
      fan_support: SensorSupport::Supported,
      guidance_candidates: Vec::new(),
    };

    let snapshot = Snapshot {
      temperature: Reading {
        acquired_at_ms: 100,
        value: TemperatureSample::unavailable("no temperature provider"),
      },
      power: Reading {
        acquired_at_ms: 100,
        value: CpuPower {
          watts: None,
          support: SensorSupport::Unknown,
        },
      },
      motherboard: Reading {
        acquired_at_ms: 120,
        value: sample.clone(),
      },
      temperature_result: Reading {
        acquired_at_ms: 100,
        value: AttemptResult::NotAnswered(CpuTemperatureNotAnswered::UnsupportedCpu),
      },
      motherboard_result: Reading {
        acquired_at_ms: 120,
        value: AttemptResult::NotAnswered(MotherboardNotAnswered::UnrecognizedChip(
          crate::models::ConfigurationSequence::Ite,
        )),
      },
    };

    let bytes = serde_json::to_vec(&snapshot).unwrap();
    let decoded: Snapshot = serde_json::from_slice(&bytes).unwrap();
    assert!(decoded.temperature.value.cpu_temperature.is_none());
    assert!(decoded.power.value.watts.is_none());
    assert_eq!(decoded.motherboard.acquired_at_ms, 120);
    assert_eq!(decoded.motherboard.value, sample);
    assert_eq!(decoded.motherboard.value.sample.fan_speeds[0].rpm, None);
    assert_eq!(
      decoded.temperature_result.value,
      AttemptResult::NotAnswered(CpuTemperatureNotAnswered::UnsupportedCpu)
    );
    assert_eq!(
      decoded.motherboard_result.value,
      AttemptResult::NotAnswered(MotherboardNotAnswered::UnrecognizedChip(
        crate::models::ConfigurationSequence::Ite
      ))
    );
    assert_eq!(decoded.motherboard_result.acquired_at_ms, 120);
  }

  #[test]
  fn motherboard_voltages_keep_unavailable_slots_and_their_reasons() {
    use crate::models::{MotherboardSensorSample, MotherboardVoltage};

    let sample = MotherboardSensorSample {
      voltages: vec![
        MotherboardVoltage::measured("AVSB", 3296, "Nuvoton / Super I/O"),
        MotherboardVoltage::unavailable(
          "VBAT",
          "battery monitor disabled",
          "Nuvoton / Super I/O",
        ),
      ],
      ..MotherboardSensorSample::default()
    };

    let decoded: MotherboardSensorSample =
      serde_json::from_slice(&serde_json::to_vec(&sample).unwrap()).unwrap();

    assert_eq!(decoded, sample);
    assert_eq!(decoded.voltages[1].millivolts, None);
  }

  #[test]
  fn a_sample_from_a_service_without_voltages_decodes_with_none() {
    let decoded: crate::models::MotherboardSensorSample =
      serde_json::from_str(r#"{"temperatures":[],"fan_speeds":[]}"#).unwrap();

    assert!(decoded.voltages.is_empty());
  }
}
