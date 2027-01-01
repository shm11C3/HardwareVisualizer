// Issue 3215: does the service mark rows that do not join up? Usage: rows <out dir> <scratch dir>
use hardviz_core::sensor_service::{protocol::*, windows::{FrameCapture, PIPE_NAME}};
use std::{collections::{BTreeSet, HashMap, HashSet}, fmt::Write as _, process::{Child, Command, Stdio}, time::{Duration, Instant}};
use tokio::time::sleep;
struct Kill(Child); impl Drop for Kill { fn drop(&mut self) { let _ = self.0.kill(); let _ = self.0.wait(); } }
fn window(out: &str, s: &str, exe: &str, tag: &str, mode: &str, gpu: u32, secs: u32, x: u32) -> Kill { Kill(Command::new(format!("{s}/capwin/{exe}")).args([format!("{out}/{tag}.truth.csv"), gpu.to_string(), secs.to_string(), mode.into(), x.to_string()]).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap()) }
/// Reads for `secs`; `silent` is (from, for) in seconds: no reads in that time.
async fn record(out: &str, tag: &str, exe: &str, secs: f64, silent: Option<(f64, f64)>) {
  let t = Instant::now(); let mut c = match FrameCapture::start(exe.into()).await { Ok(Ok(c)) => c, Ok(Err(r)) => return println!("{tag}: refused {r:?}"), Err(e) => return println!("{tag}: error {e:?}") };
  let (mut rows, mut marked, mut stopping, mut silent) = (Vec::new(), BTreeSet::new(), false, silent); let mut freq = 0;
  let last = loop {
    if let Some((_, d)) = silent.filter(|s| t.elapsed().as_secs_f64() > s.0) { silent = None; sleep(Duration::from_secs_f64(d)).await; }
    let r = if !stopping && t.elapsed().as_secs_f64() > secs { stopping = true; c.stop().await } else { c.read().await };
    let b = match r { Ok(b) => b, Err(e) => return println!("{tag}: read error {e:?} after {} rows", rows.len()) };
    marked.extend(b.breaks.iter().map(|i| rows.len() + i)); rows.extend(b.frames.iter().copied()); freq = b.qpc_frequency;
    if b.remaining == 0 { if b.state != CaptureState::Recording { break b; } sleep(Duration::from_millis(100)).await; } };
  // The same rule, computed here from the received rows alone.
  let mut ends: HashMap<(u32, u64), Option<f64>> = HashMap::new(); let mut own = BTreeSet::new(); let mut sizes = Vec::new(); let mut worst = 0f64;
  let mut csv = String::from("pid,chain,start,frame_ms,marked\n");
  for (i, f) in rows.iter().enumerate() { let end = f.frame_ms.map(|m| f.start_qpc as f64 + m as f64 * freq as f64 / 1e3);
    if let Some(p) = ends.insert((f.process_id, f.swap_chain), end) { let us = p.map(|p| (f.start_qpc as f64 - p) * 1e6 / freq as f64); if us.is_none_or(|u| u.abs() > 2.0) { own.insert(i); sizes.push(us.map_or("unknown".into(), |u| format!("{:.2}ms", u / 1e3))); } else { worst = worst.max(us.unwrap().abs()); } }
    writeln!(csv, "{},{},{},{},{}", f.process_id, f.swap_chain, f.start_qpc, f.frame_ms.map_or("NA".into(), |m| m.to_string()), marked.contains(&i) as u8).unwrap(); }
  std::fs::write(format!("{out}/{tag}.csv"), csv).unwrap();
  let pids: HashSet<_> = rows.iter().map(|f| f.process_id).collect(); let chains: HashSet<_> = rows.iter().map(|f| (f.process_id, f.swap_chain)).collect();
  println!("{tag}: {:?} rows={} processes={} chains={} marked={} own={} same={} gaps={:?} largest_join_error={worst:.2}us loss={:?} malformed={} unidentified={}", last.state, rows.len(), pids.len(), chains.len(), marked.len(), own.len(), marked == own, sizes.iter().take(6).collect::<Vec<_>>(), last.loss, last.malformed_rows, last.unidentified_rows);
}
#[tokio::main]
async fn main() {
  let a: Vec<String> = std::env::args().collect(); let (o, s) = (a[1].as_str(), a[2].as_str()); println!("pipe {PIPE_NAME}"); let w1 = Duration::from_secs(1);
  { let mut w = window(o, s, "frame-fixture.exe", "capped", "cap", 1, 12, 40); sleep(w1).await; record(o, "capped", "frame-fixture.exe", 8., None).await; let _ = w.0.wait(); }
  { let mut w = window(o, s, "frame-fixture.exe", "pair-a", "cap", 1, 12, 40); let mut v = window(o, s, "frame-fixture.exe", "pair-b", "cap", 1, 12, 560); sleep(w1).await; record(o, "pair", "frame-fixture.exe", 8., None).await; let _ = (w.0.wait(), v.0.wait()); }
  { let mut w = window(o, s, "uncapped.exe", "fast", "uncapped", 1000, 12, 40); sleep(w1).await; record(o, "fast", "uncapped.exe", 8., None).await; let _ = w.0.wait(); }
  { let mut w = window(o, s, "uncapped.exe", "silent", "uncapped", 1000, 18, 40); sleep(w1).await; record(o, "silent", "uncapped.exe", 14., Some((2., 8.))).await; let _ = w.0.wait(); }
  { let mut w = window(o, s, "uncapped.exe", "load", "uncapped", 1000, 14, 40); sleep(w1).await; let _b = Kill(Command::new(format!("{s}/thr/fix/target/release/thrfix.exe")).args(["x", "1", "12", "burn"]).spawn().unwrap()); record(o, "load", "uncapped.exe", 9., None).await; let _ = w.0.wait(); }
  println!("finished");
}
