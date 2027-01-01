// Test client for issue 3215. Usage: capclient <tag> <executable> <seconds> <out dir> [stop|drop]
use hardviz_core::sensor_service::{protocol::*, windows::FrameCapture};
use std::{fmt::Write as _, io::Write as _, time::{Duration, Instant}};
#[tokio::main(flavor = "current_thread")]
async fn main() {
  let a: Vec<String> = std::env::args().collect();
  let (tag, exe, secs, out) = (&a[1], a[2].clone(), a[3].parse::<f64>().unwrap(), &a[4]);
  let t = Instant::now();
  let say = |m: String| { let mut f = std::fs::OpenOptions::new().create(true).append(true).open(format!("{out}/client.log")).unwrap(); writeln!(f, "[{tag}] +{:.2}s {m}", t.elapsed().as_secs_f64()).unwrap(); };
  let mut c = match FrameCapture::start(exe).await {
    Ok(Ok(c)) => { say("started".into()); std::fs::write(format!("{out}/{tag}.started"), "").unwrap(); c }
    Ok(Err(r)) => { say(format!("refused {r:?}")); return; }
    Err(e) => { say(format!("error {e:?}")); return; }
  };
  let mut csv = String::from("pid,start,frame,cpu_busy,cpu_wait,gpu_busy,gpu_wait,displayed,runtime,mode\n");
  let (mut n, mut worst, mut max_rem) = (0usize, 0f64, 0usize);
  let mut stopping = false;
  let last = loop {
    let q = Instant::now();
    let r = if !stopping && t.elapsed().as_secs_f64() > secs { stopping = true; c.stop().await } else { c.read().await };
    worst = worst.max(q.elapsed().as_secs_f64());
    let b = match r { Ok(b) => b, Err(e) => { say(format!("read error {e:?} after {n} frames")); std::fs::write(format!("{out}/{tag}.csv"), csv).unwrap(); return; } };
    n += b.frames.len(); max_rem = max_rem.max(b.remaining);
    let v = |x: Option<f32>| x.map_or("NA".into(), |x| format!("{x:.4}"));
    for f in &b.frames { writeln!(csv, "{},{},{},{},{},{},{},{},{:?},{:?}", f.process_id, f.start_qpc, v(f.frame_ms), v(f.cpu_busy_ms), v(f.cpu_wait_ms), v(f.gpu_busy_ms), v(f.gpu_wait_ms), v(f.displayed_ms), f.runtime, f.present_mode).unwrap(); }
    if b.remaining == 0 { if b.state != CaptureState::Recording { break b; } tokio::time::sleep(Duration::from_millis(100)).await; }
  };
  say(format!("ended {:?} frames={n} loss={:?} unidentified={} malformed={} max_waiting={max_rem} slowest_call={worst:.2}s", last.state, last.loss, last.unidentified_rows, last.malformed_rows));
  std::fs::write(format!("{out}/{tag}.csv"), csv).unwrap();
}
