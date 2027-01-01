// Issue 3215: sensor reply times with and without a recording, then repeated recordings.
// Usage: senslat <out dir> <block seconds> <cycles>
use hardviz_core::sensor_service::{protocol::*, windows::{FrameCapture, PIPE_NAME}};
use std::os::windows::{fs::OpenOptionsExt, io::{FromRawHandle, IntoRawHandle}};
use std::{fmt::Write as _, sync::{Arc, Mutex}, time::{Duration, Instant}};
use tokio::{io::{AsyncReadExt, AsyncWriteExt}, net::windows::named_pipe::NamedPipeClient, time::sleep};
// FILE_READ_DATA | FILE_WRITE_DATA | READ/WRITE attributes | READ_CONTROL | SYNCHRONIZE, without CREATE_PIPE_INSTANCE
const ACCESS: u32 = 0x1 | 0x2 | 0x80 | 0x100 | 0x20000 | 0x100000;
async fn ask(p: &mut NamedPipeClient, op: Operation) -> (f64, Payload) {
  let bytes = serde_json::to_vec(&Request { version: VERSION, operation: op }).unwrap();
  let t = Instant::now(); p.write_u32_le(bytes.len() as u32).await.unwrap(); p.write_all(&bytes).await.unwrap();
  let n = p.read_u32_le().await.unwrap(); let mut b = vec![0; n as usize]; p.read_exact(&mut b).await.unwrap();
  let ms = t.elapsed().as_secs_f64() * 1e3; (ms, serde_json::from_slice::<Reply>(&b).unwrap().payload)
}
async fn record(exe: &str, secs: f64) -> String {
  let t = Instant::now(); let mut c = match FrameCapture::start(exe.into()).await { Ok(Ok(c)) => c, Ok(Err(r)) => return format!("refused {r:?}"), Err(e) => return format!("error {e:?}") };
  let started = t.elapsed().as_secs_f64() * 1e3; let (mut n, mut rem) = (0, 0); let mut stopping = false;
  loop { let r = if !stopping && t.elapsed().as_secs_f64() > secs { stopping = true; c.stop().await } else { c.read().await };
    let b = match r { Ok(b) => b, Err(e) => return format!("read error {e:?}") }; n += b.frames.len(); rem = rem.max(b.remaining);
    if b.remaining == 0 { if b.state != CaptureState::Recording { return format!("{:?} start_ms={started:.0} frames={n} max_waiting={rem} loss={:?} unidentified={} malformed={}", b.state, b.loss, b.unidentified_rows, b.malformed_rows); } sleep(Duration::from_millis(100)).await; } }
}
#[tokio::main]
async fn main() {
  let a: Vec<String> = std::env::args().collect(); let (out, block, cycles) = (a[1].clone(), a[2].parse::<f64>().unwrap(), a[3].parse::<u32>().unwrap());
  let f = std::fs::OpenOptions::new().access_mode(ACCESS).custom_flags(0x4000_0000).security_qos_flags(0x0011_0000).open(PIPE_NAME).expect("pipe");
  let mut p = unsafe { NamedPipeClient::from_raw_handle(f.into_raw_handle()) }.unwrap();
  assert!(matches!(ask(&mut p, Operation::Hello).await.1, Payload::Hello { .. })); sleep(Duration::from_millis(300)).await;
  let csv = Arc::new(Mutex::new(String::from("t,phase,op,ms,acquired,ok\n"))); let phase = Arc::new(Mutex::new("warm".to_string())); let t0 = Instant::now();
  let (c2, p2) = (csv.clone(), phase.clone());
  let sampler = tokio::spawn(async move { let mut first = true; let mut next = tokio::time::Instant::now(); loop {
    for (name, op) in [("sample", Operation::Sample), ("core", Operation::CpuCoreTemperatures), ("ccd", Operation::CpuCcdTemperatures)] {
      let ph = p2.lock().unwrap().clone(); let at = t0.elapsed().as_secs_f64(); let (ms, pl) = ask(&mut p, op).await;
      if first { println!("{name}: {}", format!("{pl:?}").chars().take(700).collect::<String>()); }
      let (acq, ok) = match &pl { Payload::Snapshot(s) => (format!("{}/{}/{}", s.temperature.acquired_at_ms, s.power.acquired_at_ms, s.motherboard.acquired_at_ms), s.temperature.value.cpu_temperature.is_some() && s.power.value.watts.is_some()),
        Payload::CpuCoreTemperatures(r) => (r.as_ref().map_or("none".into(), |r| r.acquired_at_ms.to_string()), r.is_some()), Payload::CpuCcdTemperatures(r) => (r.as_ref().map_or("none".into(), |r| r.acquired_at_ms.to_string()), r.is_some()), _ => ("?".into(), false) };
      writeln!(c2.lock().unwrap(), "{at:.3},{ph},{name},{ms:.3},{acq},{}", ok as u8).unwrap(); sleep(Duration::from_millis(280)).await; }
    first = false; next += Duration::from_millis(1050); if next > tokio::time::Instant::now() { tokio::time::sleep_until(next).await; } else { next = tokio::time::Instant::now(); } } });
  sleep(Duration::from_secs(4)).await;
  let set = |s: &str| { *phase.lock().unwrap() = s.into(); };
  for on in [false, true, true, false, true, false, false, true] {
    if on { set("on"); println!("recording: {}", record("frame-fixture.exe", block).await); } else { set("off"); sleep(Duration::from_secs_f64(block)).await; } }
  set("cycles"); println!("cycles begin t={:.1}", t0.elapsed().as_secs_f64()); let mut bad = 0; for _ in 0..cycles { let r = record("frame-fixture.exe", 0.05).await; if !r.starts_with("Ended(Stopped)") { bad += 1; println!("{r}"); } } println!("cycles={cycles} bad={bad} end t={:.1}", t0.elapsed().as_secs_f64());
  set("fast"); println!("fast window: {}", record("uncapped.exe", 6.0).await);
  set("cool"); sleep(Duration::from_secs(3)).await; sampler.abort();
  std::fs::write(format!("{out}/lat.csv"), csv.lock().unwrap().as_str()).unwrap();
}
