// Issue 3215: what a recording costs the recorded application. Usage: impact <out dir> <scratch dir> [dry]. dry: no recording at all, to see the noise.
use hardviz_core::sensor_service::{protocol::*, windows::{FrameCapture, PIPE_NAME, ThreadCapture}};
use std::{fmt::Write as _, process::{Command, Stdio}, time::{Duration, Instant}};
use tokio::{sync::watch, time::sleep};
const EXE: &str = "impact-load.exe"; const MS: Duration = Duration::from_millis(1);
#[link(name = "kernel32")] unsafe extern "system" { fn QueryPerformanceCounter(v: *mut i64) -> i32; }
fn qpc() -> i64 { let mut v = 0; unsafe { QueryPerformanceCounter(&mut v) }; v }
// Read at the pace of the product until told to stop, then report the loss.
async fn frames(mut c: FrameCapture, mut stop: watch::Receiver<bool>) -> String { let mut n = 0; loop { let b = c.read().await.unwrap(); n += b.frames.len(); if b.remaining == 0 { tokio::select! { _ = stop.changed() => break, _ = sleep(100 * MS) => {} } } if *stop.borrow() { break; } } let b = c.stop().await.unwrap(); format!("frames {} {:?} {:?} marks {}", n + b.frames.len() + b.remaining, b.state, b.loss, b.breaks.len()) }
async fn threads(mut c: ThreadCapture, mut stop: watch::Receiver<bool>) -> String { let (mut asked, mut slow) = (0, 0f64); loop { let t = Instant::now(); let r = c.explain(0, vec![]).await.unwrap(); if let Some(v) = r.covered { let from = v.from_qpc.max(v.to_qpc - r.qpc_frequency); if from < v.to_qpc { let a = c.active(Interval { from_qpc: from, to_qpc: v.to_qpc }).await.unwrap().active; if let Some(a) = a.first() { let step = ((v.to_qpc - from) / 64).max(1); let q = (0..64).map(|i| Interval { from_qpc: from + i * step, to_qpc: from + (i + 1) * step }).collect(); c.explain(a.thread_id, q).await.unwrap(); asked += 64; } } } slow = slow.max(t.elapsed().as_secs_f64()); tokio::select! { _ = stop.changed() => break, _ = sleep(100 * MS) => {} } } let r = c.stop().await.unwrap(); format!("threads {:?} {:?} history {:.1}s asked {asked} slowest round {:.0} ms", r.state, r.loss, r.covered.map_or(0., |c| (c.to_qpc - c.from_qpc) as f64 / r.qpc_frequency as f64), slow * 1e3) }
#[tokio::main]
async fn main() {
  let a: Vec<String> = std::env::args().collect(); let (o, s, dry) = (a[1].as_str(), a[2].as_str(), a.get(3).is_some()); println!("pipe {PIPE_NAME}"); let mut log = String::from("load,rep,condition,start,end,notes\n"); let t0 = Instant::now();
  for (load, n, reps, conds, secs) in [("game", 24, 6, &["off", "threads", "both"][..], 2.0), ("light", 0, 4, &["off", "threads", "both"], 2.0), ("handoff", 1, 3, &["off", "threads"], 2.0), ("handoff", 8, 1, &["off", "threads"], 3.0)] {
    let total = reps as f64 * conds.len() as f64 * (secs + 1.6) + 3.; println!("== {:.0}s {load} {n}", t0.elapsed().as_secs_f64()); let mut app = Command::new(format!("{s}/impact/target/release/{EXE}")).args([load, &format!("{o}/imp-{load}-{n}.csv"), &total.to_string(), &n.to_string()]).stdout(Stdio::null()).spawn().unwrap(); sleep(1500 * MS).await;
    for rep in 0..reps { for k in 0..conds.len() { let cond = conds[(k + rep) % conds.len()]; let begin = Instant::now(); let (stop, stopped) = watch::channel(false); let mut tasks = Vec::new();
      if !dry && cond == "both" { match FrameCapture::start(EXE.into()).await { Ok(Ok(c)) => tasks.push(tokio::spawn(frames(c, stopped.clone()))), e => println!("no frame capture: {:?}", e.map(|x| x.err())) } }
      if !dry && cond != "off" { match ThreadCapture::start(EXE.into()).await { Ok(Ok(c)) => tasks.push(tokio::spawn(threads(c, stopped.clone()))), e => println!("no thread capture: {:?}", e.map(|x| x.err())) } }
      sleep((1000 * MS).saturating_sub(begin.elapsed())).await; let from = qpc(); sleep(Duration::from_secs_f64(secs)).await; let to = qpc(); let _ = stop.send(true); let mut notes = Vec::new(); for t in tasks { notes.push(t.await.unwrap()); } writeln!(log, "{load} {n},{rep},{cond},{from},{to},{}", notes.join(" | ").replace(',', ";")).unwrap(); sleep(200 * MS).await; } }
    if app.try_wait().unwrap().is_some() { println!("the load ended too early"); } let _ = app.wait(); }
  std::fs::write(format!("{o}/windows.csv"), log).unwrap(); println!("finished {:.0}s", t0.elapsed().as_secs_f64());
}
