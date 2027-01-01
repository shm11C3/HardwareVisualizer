// Issue 3215: suspend/resume, a very fast window, sensor replies under full CPU load, and a long recording.
// Usage: combo <out dir> <scratch dir> <long seconds> [nosleep]
use hardviz_core::sensor_service::{protocol::*, windows::{FrameCapture, PIPE_NAME}};
use std::os::windows::{fs::OpenOptionsExt, io::IntoRawHandle};
use std::{fmt::Write as _, io::Write as _, path::Path, process::{Child, Command, Stdio}, sync::{Arc, Mutex}, time::{Duration, Instant, SystemTime, UNIX_EPOCH}};
use tokio::{io::{AsyncReadExt, AsyncWriteExt}, net::windows::named_pipe::NamedPipeClient, time::sleep};
const ACCESS: u32 = 0x1 | 0x2 | 0x80 | 0x100 | 0x20000 | 0x100000;
#[link(name = "powrprof")] unsafe extern "system" { fn SetSuspendState(h: u8, f: u8, w: u8) -> u8; }
#[link(name = "kernel32")] unsafe extern "system" {
  fn CreateWaitableTimerW(a: *const u8, m: i32, n: *const u16) -> isize;
  fn SetWaitableTimer(h: isize, due: *const i64, p: i32, f: *const u8, a: *const u8, resume: i32) -> i32;
  fn SetThreadExecutionState(f: u32) -> u32; fn QueryPerformanceCounter(v: *mut i64) -> i32; }
fn qpc() -> i64 { let mut v = 0; unsafe { QueryPerformanceCounter(&mut v) }; v }
#[link(name = "user32")] unsafe extern "system" { fn OpenInputDesktop(f: u32, i: i32, a: u32) -> isize; fn CloseDesktop(h: isize) -> i32; }
fn unlocked() -> bool { let h = unsafe { OpenInputDesktop(0, 0, 0x100) }; if h != 0 { unsafe { CloseDesktop(h) }; } h != 0 }
struct Kill(Child); impl Drop for Kill { fn drop(&mut self) { let _ = self.0.kill(); let _ = self.0.wait(); } }
struct Ctx { out: String, s: String, t: Instant }
impl Ctx {
  fn say(&self, m: String) { let mut f = std::fs::OpenOptions::new().create(true).append(true).open(format!("{}/combo.log", self.out)).unwrap(); let _ = writeln!(f, "{} +{:.1}s {m}", SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis(), self.t.elapsed().as_secs_f64()); println!("+{:.1}s {m}", self.t.elapsed().as_secs_f64()); }
  async fn ask_helper(&self, what: &str, secs: u64) -> bool { std::fs::write(format!("{}/req-{what}", self.out), "1").unwrap(); let t = Instant::now(); while t.elapsed().as_secs() < secs { if Path::new(&format!("{}/ack-{what}", self.out)).exists() { return true; } if Path::new(&format!("{}/done", self.out)).exists() { break; } sleep(Duration::from_millis(100)).await; } self.say(format!("helper did not answer {what}")); false }
  fn window(&self, exe: &str, tag: &str, mode: &str, gpu: u32, secs: u32, x: u32) -> Kill { let c = Command::new(format!("{}/capwin/{exe}", self.s)).args([format!("{}/{tag}.truth.csv", self.out), gpu.to_string(), secs.to_string(), mode.into(), x.to_string()]).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap(); self.say(format!("window {tag} pid={}", c.id())); Kill(c) }
  async fn record(&self, tag: &str, exe: &str, secs: f64, suspend_at: Option<f64>) {
    let t = Instant::now(); let mut c = match FrameCapture::start(exe.into()).await { Ok(Ok(c)) => c, Ok(Err(r)) => return self.say(format!("{tag}: refused {r:?}")), Err(e) => return self.say(format!("{tag}: error {e:?}")) };
    let start_ms = t.elapsed().as_secs_f64() * 1e3; let q0 = qpc(); let (mut n, mut rem, mut slow, mut worst) = (0usize, 0usize, 0usize, 0f64); let mut last_start = 0i64; let mut stopping = false; let mut susp = suspend_at; let mut join = None;
    let mut csv = std::io::BufWriter::new(std::fs::File::create(format!("{}/{tag}.csv", self.out)).unwrap()); let _ = writeln!(csv, "pid,start,frame,cpu_busy,cpu_wait,gpu_busy");
    loop {
      if susp.is_some_and(|s| t.elapsed().as_secs_f64() > s) { susp = None; self.say(format!("{tag}: suspending, frames so far {n}")); join = Some(std::thread::spawn(|| unsafe { let h = CreateWaitableTimerW(std::ptr::null(), 1, std::ptr::null()); let due = -30i64 * 10_000_000; let ok = SetWaitableTimer(h, &due, 0, std::ptr::null(), std::ptr::null(), 1); let e = std::io::Error::last_os_error(); let r = SetSuspendState(0, 0, 0); let e2 = std::io::Error::last_os_error(); format!("timer={ok} ({e}) suspend={r} ({e2})") })); }
      let q = Instant::now(); let r = if !stopping && t.elapsed().as_secs_f64() > secs && join.is_none() { stopping = true; c.stop().await } else { c.read().await }; worst = worst.max(q.elapsed().as_secs_f64());
      let b = match r { Ok(b) => b, Err(e) => { self.say(format!("{tag}: read error {e:?} after {n} frames")); break; } };
      n += b.frames.len(); rem = rem.max(b.remaining); let v = |x: Option<f32>| x.map_or("NA".into(), |x| format!("{x:.4}"));
      for f in &b.frames { last_start = f.start_qpc; if f.frame_ms.is_some_and(|m| m > 1000.) { slow += 1; } let _ = writeln!(csv, "{},{},{},{},{},{}", f.process_id, f.start_qpc, v(f.frame_ms), v(f.cpu_busy_ms), v(f.cpu_wait_ms), v(f.gpu_busy_ms)); }
      if b.remaining == 0 { if b.state != CaptureState::Recording { self.say(format!("{tag}: {:?} start_ms={start_ms:.0} frames={n} max_waiting={rem} loss={:?} unidentified={} malformed={} frames_over_1s={slow} last_frame_at={:.1}s ended_at={:.1}s slowest_call={worst:.2}s", b.state, b.loss, b.unidentified_rows, b.malformed_rows, (last_start - q0) as f64 / 1e7, (qpc() - q0) as f64 / 1e7)); break; } sleep(Duration::from_millis(100)).await; } }
    if let Some(j) = join { self.say(format!("{tag}: suspend call returned: {}", j.join().unwrap())); }
  }
}
async fn ask(p: &mut NamedPipeClient, op: Operation) -> std::io::Result<(f64, Payload)> { let bytes = serde_json::to_vec(&Request { version: VERSION, operation: op }).unwrap(); let t = Instant::now(); p.write_u32_le(bytes.len() as u32).await?; p.write_all(&bytes).await?; let n = p.read_u32_le().await?; let mut b = vec![0; n as usize]; p.read_exact(&mut b).await?; let ms = t.elapsed().as_secs_f64() * 1e3; Ok((ms, serde_json::from_slice::<Reply>(&b).map_err(std::io::Error::other)?.payload)) }
#[tokio::main]
async fn main() {
  let a: Vec<String> = std::env::args().collect(); let c = Arc::new(Ctx { out: a[1].clone(), s: a[2].clone(), t: Instant::now() }); let long: f64 = a[3].parse().unwrap(); let nosleep = a.get(4).is_some_and(|x| x == "nosleep");
  unsafe { SetThreadExecutionState(0x8000_0000 | 1 | 2) }; c.say(format!("pipe {PIPE_NAME}"));
  if !nosleep { let _w = c.window("frame-fixture.exe", "sleep", "cap", 1, 600, 40); sleep(Duration::from_secs(1)).await; c.record("sleep", "frame-fixture.exe", 60., Some(4.)).await; unsafe { SetThreadExecutionState(0x8000_0000 | 1 | 2) };
    c.record("resumed-now", "frame-fixture.exe", 4., None).await; { let t = Instant::now(); while !unlocked() && t.elapsed().as_secs() < 240 { sleep(Duration::from_millis(500)).await; } c.say(format!("unlocked={} after {:.0}s", unlocked(), t.elapsed().as_secs_f64())); } sleep(Duration::from_secs(8)).await; c.record("resumed-later", "frame-fixture.exe", 4., None).await; c.ask_helper("state-after-sleep", 10).await; }
  { let mut w = c.window("uncapped.exe", "fast", "uncapped", 1000, 9, 560); sleep(Duration::from_secs(1)).await; c.record("fast", "uncapped.exe", 6., None).await; let _ = w.0.wait(); }
  if c.ask_helper("stopeveryday", 30).await { match std::fs::OpenOptions::new().access_mode(ACCESS).custom_flags(0x4000_0000).security_qos_flags(0x0011_0000).open(PIPE_NAME) { Err(e) => c.say(format!("sensor pipe: {e}")), Ok(f) => {
    let mut p = unsafe { NamedPipeClient::from_raw_handle(f.into_raw_handle()) }.unwrap(); let hello = ask(&mut p, Operation::Hello).await.is_ok(); c.say(format!("sensor client ready {hello}")); sleep(Duration::from_millis(300)).await;
    let csv = Arc::new(Mutex::new(String::from("t,phase,op,ms,acquired,ok\n"))); let phase = Arc::new(Mutex::new("warm".to_string())); let (c2, p2, x2) = (csv.clone(), phase.clone(), c.clone()); let t0 = Instant::now();
    let sampler = tokio::spawn(async move { let mut next = tokio::time::Instant::now(); loop { for (name, op) in [("sample", Operation::Sample), ("core", Operation::CpuCoreTemperatures), ("ccd", Operation::CpuCcdTemperatures)] { let ph = p2.lock().unwrap().clone(); let at = t0.elapsed().as_secs_f64(); let (ms, pl) = match ask(&mut p, op).await { Ok(x) => x, Err(e) => { x2.say(format!("sensor {name} error in {ph}: {e}")); return; } };
        let (acq, ok) = match &pl { Payload::Snapshot(s) => (format!("{}/{}/{}", s.temperature.acquired_at_ms, s.power.acquired_at_ms, s.motherboard.acquired_at_ms), s.temperature.value.cpu_temperature.is_some() && s.power.value.watts.is_some()), Payload::CpuCoreTemperatures(r) => (r.as_ref().map_or("none".into(), |r| r.acquired_at_ms.to_string()), r.is_some()), Payload::CpuCcdTemperatures(r) => (r.as_ref().map_or("none".into(), |r| r.acquired_at_ms.to_string()), r.is_some()), _ => ("?".into(), false) };
        writeln!(c2.lock().unwrap(), "{at:.3},{ph},{name},{ms:.3},{acq},{}", ok as u8).unwrap(); sleep(Duration::from_millis(280)).await; } next += Duration::from_millis(1050); if next > tokio::time::Instant::now() { tokio::time::sleep_until(next).await; } else { next = tokio::time::Instant::now(); } } });
    let mut w = c.window("frame-fixture.exe", "load", "cap", 1, 125, 40); sleep(Duration::from_secs(4)).await;
    for (i, (load, on)) in [(false, false), (true, false), (true, true), (false, true), (false, true), (true, true), (true, false), (false, false)].into_iter().enumerate() { let _b = load.then(|| Kill(Command::new(format!("{}/thr/fix/target/release/thrfix.exe", c.s)).args(["x", "1", "60", "burn"]).spawn().unwrap())); if load { sleep(Duration::from_secs(1)).await; }
      *phase.lock().unwrap() = format!("{}-{}", if load { "load" } else { "idle" }, if on { "on" } else { "off" }); if on { c.record(&format!("load{i}"), "frame-fixture.exe", 12., None).await } else { sleep(Duration::from_secs(12)).await }; *phase.lock().unwrap() = "gap".into(); }
    sampler.abort(); std::fs::write(format!("{}/lat.csv", c.out), csv.lock().unwrap().as_str()).unwrap(); let _ = w.0.wait(); } } }
  c.ask_helper("starteveryday", 60).await;
  if long > 0. { let mut w = c.window("frame-fixture.exe", "long", "cap", 1, long as u32 + 8, 40); sleep(Duration::from_secs(2)).await; c.record("long", "frame-fixture.exe", long, None).await; let _ = w.0.wait(); }
  c.say("finished".into());
}
