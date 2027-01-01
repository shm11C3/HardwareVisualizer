//! Issue 3215: what each part of recording frames costs a game.
//! light <session> <pid> <out.csv> <stop file> <max seconds>   records only the Present calls of one process
//! count <session> <pid> <out.txt> <seconds>                   counts the events PresentMon asks for, and whose they are
//! drive <pid> <folder> <PresentMon.exe> <rounds> <slot s> <window s> <lead s>   switches the recorders in a balanced order
//! args <PresentMon.exe>                                       checks that PresentMon accepts each set of options
mod etw;
use etw::{Provider, Session};
use std::{collections::HashMap, fmt::Write as _, io::{BufRead, BufReader, Read}, os::windows::process::CommandExt, path::Path, process::{Child, Command, Stdio}, time::{Duration, Instant}};
use windows_sys::{core::GUID, Win32::{System::{Diagnostics::Etw::EVENT_RECORD, Performance::*}, UI::WindowsAndMessaging::*}};

const DXGI: GUID = GUID::from_u128(0xCA11C036_0102_4A2D_A6AD_F03CFED5D3C9);
const DXGK: GUID = GUID::from_u128(0x802EC45A_1E99_4B83_9920_87C98277BA9D);
const PM_SESSION: &str = "HVCostPM3215";
const LIGHT_SESSION: &str = "HVLight3215";
const CONDITIONS: [&str; 6] = ["off", "pm", "pm-noinput", "pm-nogpu", "pm-present", "light"];
type Res<T> = Result<T, Box<dyn std::error::Error>>;

fn qpc() -> i64 { let mut v = 0; unsafe { QueryPerformanceCounter(&mut v) }; v }
fn freq() -> i64 { let mut v = 0; unsafe { QueryPerformanceFrequency(&mut v) }; v }
fn secs(s: f64) -> Duration { Duration::from_secs_f64(s) }
fn u64_at(r: &EVENT_RECORD, o: usize) -> Option<u64> { (o + 8 <= r.UserDataLength as usize).then(|| unsafe { std::ptr::read_unaligned((r.UserData as *const u8).add(o) as *const u64) }) }

// ---- light ----
struct Present { start: i64, stop: i64, thread: u32, process: u32, chain: u64 }
#[derive(Default)] struct Light { done: Vec<Present>, open: HashMap<u32, Vec<Present>>, orphans: u64 }
fn on_present(s: &mut Light, r: &EVENT_RECORD) {
  let (h, t) = (&r.EventHeader, r.EventHeader.TimeStamp);
  match h.EventDescriptor.Id {
    42 | 55 => s.open.entry(h.ThreadId).or_default().push(Present { start: t, stop: 0, thread: h.ThreadId, process: h.ProcessId, chain: u64_at(r, 0).unwrap_or(0) }),
    43 | 56 => match s.open.get_mut(&h.ThreadId).and_then(Vec::pop) { Some(mut p) => { p.stop = t; s.done.push(p) } None => s.orphans += 1 },
    _ => {}
  }
}
fn light(a: &[String]) -> Res<()> {
  let (name, pid, out, stop, max) = (&a[0], a[1].parse()?, &a[2], Path::new(&a[3]), a[4].parse::<f64>()?);
  let session = Session::start(name, 64, (8, 32))?;
  let reader = session.read(Light::default(), on_present)?;
  session.enable(&Provider { guid: DXGI, level: 0, any: 2, ids: &[42, 43, 55, 56], pid: Some(pid), capture_state: &[] })?;
  println!("started {name} at {}", qpc());
  let t = Instant::now();
  while !stop.exists() && t.elapsed().as_secs_f64() < max { std::thread::sleep(secs(0.02)); }
  let (events, buffers) = session.finish();
  let mut s = reader.join().map_err(|_| "the reader failed")?;
  s.done.sort_by_key(|p| p.start);
  let mut text = format!("# freq={} lost_events={events} lost_buffers={buffers} orphan_stops={} open={}\nstart,stop,thread,process,chain\n", freq(), s.orphans, s.open.values().map(Vec::len).sum::<usize>());
  for p in &s.done { writeln!(text, "{},{},{},{},{:#x}", p.start, p.stop, p.thread, p.process, p.chain)?; }
  std::fs::write(out, text)?;
  println!("stopped {name}: presents={} lost events={events} buffers={buffers}", s.done.len());
  Ok(())
}

// ---- count ----
// The events that PresentMon 2.6.1 enables (PresentData/PresentMonTraceSession.cpp), with the event layouts of this Windows build.
const DXGK_GPU: [u16; 10] = [0x20, 0x1e, 0x1f, 0x1d, 0x1b, 0x1c, 0x1a8, 0x1a6, 0xb1, 0xaf];
const DXGK_DISPLAY: [u16; 16] = [0xa6, 0x1f5, 0xa8, 0x10a, 0xfc, 0x17e, 0x111, 0x74, 0x103, 0xb8, 0xac, 0xd7, 0xb2, 0xf4, 0xb4, 0x11];
const DXGK_ALWAYS: [u16; 1] = [0xab];
const WIN32K_DISPLAY: [u16; 2] = [0xc9, 0x12d];
const WIN32K_INPUT: [u16; 3] = [0x49, 0x3f, 0xe1];
const DWM: [u16; 6] = [0x40, 0xf, 0xc4, 0x45, 0x46, 0x65];
fn event_name(id: u16) -> &'static str { match id { 0x20 => "Context_DCStart", 0x1e => "Context_Start", 0x1f => "Context_Stop", 0x1d => "Device_DCStart", 0x1b => "Device_Start", 0x1c => "Device_Stop", 0x1a8 => "HwQueue_DCStart", 0x1a6 => "HwQueue_Start", 0xb1 => "DmaPacket_Info", 0xaf => "DmaPacket_Start", 0xa6 => "Blit", 0x1f5 => "BlitCancel", 0xa8 => "Flip", 0x10a => "IndependentFlip", 0xfc => "FlipMultiPlaneOverlay", 0x17e => "HSyncDPCMultiPlane", 0x111 => "VSyncDPCMultiPlane", 0x74 => "MMIOFlip", 0x103 => "MMIOFlipMultiPlaneOverlay", 0xb8 => "Present", 0xac => "PresentHistory_Info", 0xd7 => "PresentHistoryDetailed", 0xb2 => "QueuePacket_Start", 0xf4 => "QueuePacket_Start_2", 0xb4 => "QueuePacket_Stop", 0x11 => "VSyncDPC", 0xab => "PresentHistory_Start", _ => "?" } }
#[derive(Default)] struct Count {
  from: i64, to: i64,
  /// Events in the window: provider, event, the process that logged it, and the context it belongs to (0 if none).
  n: HashMap<(u32, u16, u32, u64), u64>,
  bytes: HashMap<(u32, u16), u64>,
  by_queue: HashMap<u64, u32>, by_start: HashMap<u64, u32>, device_of: HashMap<u64, u64>, process_of: HashMap<u64, u32>, parent: HashMap<u64, u64>, conflicts: u64,
}
fn on_count(s: &mut Count, r: &EVENT_RECORD) {
  let h = &r.EventHeader; let (provider, id) = (h.ProviderId.data1, h.EventDescriptor.Id); let mut context = 0;
  if provider == DXGK.data1 {
    match id {
      0x1e | 0x20 | 0x1f => if let (Some(d), Some(c)) = (u64_at(r, 0), u64_at(r, 40)) { context = c; if id != 0x1f { s.device_of.insert(c, d); if id == 0x1e { s.by_start.insert(c, h.ProcessId); } } },
      0x1b | 0x1d => if let (Some(p), Some(d)) = (u64_at(r, 0), u64_at(r, 20)) { if let Ok(p) = u32::try_from(p) { s.process_of.insert(d, p); } },
      0x1a6 | 0x1a8 => if let (Some(c), Some(q)) = (u64_at(r, 0), u64_at(r, 16)) { context = c; s.parent.insert(q, c); },
      0xaf | 0xb1 | 0xb2 | 0xb4 | 0xf4 => { context = u64_at(r, 0).unwrap_or(0); if matches!(id, 0xb2 | 0xf4) && s.by_queue.insert(context, h.ProcessId).is_some_and(|p| p != h.ProcessId) { s.conflicts += 1; } }
      _ => {}
    }
  }
  if (s.from..s.to).contains(&h.TimeStamp) { *s.n.entry((provider, id, h.ProcessId, context)).or_default() += 1; *s.bytes.entry((provider, id)).or_default() += r.UserDataLength as u64 + 80; }
}
impl Count {
  /// The owner, and how it is known.
  fn owner(&self, context: u64) -> Option<(u32, &'static str)> {
    let of = |c: &u64| self.by_queue.get(c).map(|p| (*p, "queue packet")).or_else(|| self.by_start.get(c).map(|p| (*p, "context start"))).or_else(|| self.device_of.get(c).and_then(|d| self.process_of.get(d)).map(|p| (*p, "device")));
    of(&context).or_else(|| self.parent.get(&context).and_then(of))
  }
}
fn count(a: &[String]) -> Res<()> {
  let (name, pid, out, len): (_, u32, _, f64) = (&a[0], a[1].parse()?, &a[2], a[3].parse()?);
  let session = Session::start(name, 256, (64, 256))?;
  let f = freq() as f64; let from = qpc() + (1.5 * f) as i64; let to = from + (len * f) as i64;
  let reader = session.read(Count { from, to, ..Default::default() }, on_count)?;
  let all: Vec<u16> = DXGK_ALWAYS.iter().chain(&DXGK_DISPLAY).chain(&DXGK_GPU).copied().collect();
  let win32k: Vec<u16> = WIN32K_DISPLAY.iter().chain(&WIN32K_INPUT).copied().collect();
  let p = |guid: u128, level, any, ids| Provider { guid: GUID::from_u128(guid), level, any, ids, pid: None, capture_state: &[] };
  session.enable(&Provider { guid: DXGK, level: 4, any: 0x0800_0841, ids: &all, pid: None, capture_state: &[0x20, 0x1d] })?;
  session.enable(&p(0x65cd4c8a_0848_4583_92a0_31c0fbaf00c0, 4, 0, &[]))?; // DxgKrnl of Windows 7, unfiltered as in PresentMon
  session.enable(&p(0x8C416C79_D49B_4F01_A467_E56D3AA8234C, 4, 0x8400_0004_40C0_1000, &win32k))?;
  session.enable(&p(0x9E9BBA3C_2E38_40CB_99F4_9E8281425164, 5, 0x8000_0000_0000_0081, &DWM))?;
  session.enable(&p(0x8c9dd1ad_e6e5_4b07_b455_684a9d879900, 5, 0, &[]))?; // DWM of Windows 7, unfiltered as in PresentMon
  session.enable(&p(0xCA11C036_0102_4A2D_A6AD_F03CFED5D3C9, 0, 2, &[42, 43, 55, 56]))?;
  while qpc() < to { std::thread::sleep(secs(0.05)); } std::thread::sleep(secs(1.2));
  let (events, buffers) = session.finish();
  let s = reader.join().map_err(|_| "the reader failed")?;
  let mut t = format!("window {len} s, target {pid}, lost events={events} buffers={buffers}, contexts used by more than one process={}\n", s.conflicts);
  let mut how: HashMap<&str, u64> = HashMap::new();
  // group -> total, target, other, unknown
  let mut groups: HashMap<&str, [u64; 4]> = HashMap::new(); let mut events_of: HashMap<(u32, u16), [u64; 4]> = HashMap::new();
  for ((provider, id, logger, context), n) in &s.n {
    let group = if *provider == DXGK.data1 { if DXGK_GPU.contains(id) { "gpu" } else if DXGK_ALWAYS.contains(id) { "always" } else { "display" } } else { match provider { 0x65cd4c8a | 0x069f67f2 | 0x22412531 | 0xc19f763a | 0x295e0d8e | 0x5ccf1378 | 0x547820fe => "old dxgkrnl", 0x8C416C79 if WIN32K_INPUT.contains(id) => "input", 0x8C416C79 => "display (win32k)", 0x9E9BBA3C => "display (dwm)", 0x8c9dd1ad => "old dwm", 0xca11c036 => "present calls", _ => "other" } };
    let owner = if *context != 0 { s.owner(*context).inspect(|o| *how.entry(o.1).or_default() += n).map(|o| o.0) } else { Some(*logger) };
    let i = match owner { Some(p) if p == pid => 1, Some(_) => 2, None => 3 };
    for v in [groups.entry(group).or_default(), events_of.entry((*provider, *id)).or_default()] { v[0] += n; v[i] += n; }
  }
  writeln!(t, "events that name a context are given to its process, all others to the process that logged them (interrupts can name any process)\nowner of a context known from: {how:?}\n{:<34}{:>10}{:>10}{:>10}{:>10}", "events per second", "all", "target", "others", "unknown")?;
  let row = |t: &mut String, name: String, v: &[u64; 4]| writeln!(t, "{name:<34}{:>10.0}{:>10.0}{:>10.0}{:>10.0}", v[0] as f64 / len, v[1] as f64 / len, v[2] as f64 / len, v[3] as f64 / len);
  let mut g: Vec<_> = groups.iter().collect(); g.sort_by_key(|x| std::cmp::Reverse(x.1[0])); for (k, v) in g { row(&mut t, format!("group {k}"), v)?; }
  let mut e: Vec<_> = events_of.iter().collect(); e.sort_by_key(|x| std::cmp::Reverse(x.1[0])); for ((p, id), v) in e.into_iter().take(40) { row(&mut t, format!("  {p:08x} {id:#x} {}", if *p == DXGK.data1 { event_name(*id) } else { "" }), v)?; }
  writeln!(t, "data per second with headers: {:.1} MB", s.bytes.values().sum::<u64>() as f64 / len / 1e6)?;
  std::fs::write(out, &t)?; print!("{t}"); Ok(())
}

// ---- drive ----
fn pm_args(condition: &str) -> Vec<&'static str> {
  // As the service starts it (capture/recorder.rs), then one group less each time. PresentMon ignores --no_track_display while it tracks the GPU, so the GPU goes first.
  let mut v = vec!["--output_stdout", "--v2_metrics", "--qpc_time", "--no_console_stats", "--track_etw_status", "--set_circular_buffer_size", "8192", "--session_name", PM_SESSION];
  let less = CONDITIONS.iter().position(|c| *c == condition).unwrap() - 1;
  v.extend(&["--no_track_input", "--no_track_gpu", "--no_track_display"][..less]); v
}
struct Recorder { child: Child, reader: Option<std::thread::JoinHandle<(u64, String)>>, session: &'static str, stop: Option<String> }
impl Recorder {
  fn start(condition: &str, pm: &str, pid: u32, folder: &str) -> Res<Self> {
    let light = condition == "light"; let stop = format!("{folder}/light.stop"); let _ = std::fs::remove_file(&stop);
    let mut c = if light { let mut c = Command::new(std::env::current_exe()?); c.args(["light", LIGHT_SESSION, &pid.to_string(), &format!("{folder}/light.csv"), &stop, "20"]); c } else { let mut c = Command::new(pm); c.args(pm_args(condition)); c };
    let mut child = c.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).creation_flags(0x0800_0000).spawn()?;
    let out = child.stdout.take().unwrap(); let want = format!(",{pid},");
    let reader = std::thread::spawn(move || { let (mut n, mut last) = (0, String::new()); for l in BufReader::with_capacity(1 << 16, out).split(b'\n').map_while(Result::ok) { let l = String::from_utf8_lossy(&l).trim().to_string(); if l.contains(&want) { n += 1; } else if !l.is_empty() && !l.contains(".exe,") { last = l; } } (n, last) });
    Ok(Recorder { child, reader: Some(reader), session: if light { LIGHT_SESSION } else { PM_SESSION }, stop: light.then_some(stop) })
  }
  /// Rows of the target, the last other line, and a note.
  fn finish(mut self) -> (u64, String, String) {
    match &self.stop { Some(f) => { let _ = std::fs::write(f, "1"); } None => { etw::stop(self.session); } }
    let t = Instant::now(); let mut note = String::new();
    while self.child.try_wait().ok().flatten().is_none() { if t.elapsed() > secs(3.) { let _ = self.child.kill(); note = "killed".into(); break; } std::thread::sleep(secs(0.005)); }
    let code = self.child.wait().ok().and_then(|s| s.code()).unwrap_or(-1); let mut err = String::new(); if let Some(e) = self.child.stderr.as_mut() { let _ = e.take(2000).read_to_string(&mut err); }
    if etw::exists(self.session) { etw::stop(self.session); note += " session was left"; }
    let (n, last) = self.reader.take().unwrap().join().unwrap_or_default();
    (n, last, format!("{note} exit {code} in {:.2}s {}", t.elapsed().as_secs_f64(), err.trim()).replace([',', '\n', '\r'], ";"))
  }
}
impl Drop for Recorder { fn drop(&mut self) { let _ = self.child.kill(); if etw::exists(self.session) { etw::stop(self.session); } } }
/// Every condition once in each place per six rounds, and after every other condition equally often.
fn order(round: usize) -> [usize; 6] { let first = [0, 1, 5, 2, 4, 3]; first.map(|c| (c + round) % 6) }
fn in_front(pid: u32) -> bool { let mut p = 0; unsafe { GetWindowThreadProcessId(GetForegroundWindow(), &mut p) }; p == pid }
fn drive(a: &[String]) -> Res<()> {
  let (pid, folder, pm, rounds): (u32, _, _, usize) = (a[0].parse()?, &a[1], &a[2], a[3].parse()?); let (slot, window, lead): (f64, f64, f64) = (a[4].parse()?, a[5].parse()?, a[6].parse()?);
  if slot < window + 1. { return Err("a slot needs at least a second more than its window".into()); }
  for s in [PM_SESSION, LIGHT_SESSION] { if etw::exists(s) { return Err(format!("the session {s} already exists").into()); } }
  let f = freq() as f64; let t0 = Instant::now() + secs(lead); let wait = |at: f64| std::thread::sleep((t0 + secs(at)).saturating_duration_since(Instant::now())); let stop = Path::new(folder).join("finish"); let mut log = String::from("round,place,condition,from,to,session_s,rows,front,last,note\n"); wait(0.);
  'all: for round in 0..rounds { for (place, c) in order(round).into_iter().enumerate() {
    let begin = (round * 6 + place) as f64 * slot; wait(begin); if stop.exists() { break 'all; } let name = CONDITIONS[c];
    let mut note = String::new(); let mut ready = 0.; let t = Instant::now();
    let r = if name == "off" { None } else { match Recorder::start(name, pm, pid, folder) { Ok(r) => { while !etw::exists(r.session) && t.elapsed() < secs(slot - window) { std::thread::sleep(secs(0.005)); } ready = t.elapsed().as_secs_f64(); if !etw::exists(r.session) { note = "no session ".into(); } Some(r) } Err(e) => { note = format!("not started {e} "); None } } };
    let late = t0 + secs(begin + slot - window); // the window is the last part of the slot, minus the time to stop
    std::thread::sleep((late - secs(0.25)).saturating_duration_since(Instant::now())); let front = in_front(pid); let from = qpc(); std::thread::sleep(secs(window)); let to = qpc(); let front = front && in_front(pid);
    let (rows, last, n) = r.map_or_else(Default::default, Recorder::finish); note += &n;
    writeln!(log, "{round},{place},{name},{from},{to},{ready:.2},{rows},{front},{},{note}", last.replace(',', ";"))?; std::fs::write(Path::new(folder).join("windows.csv"), &log)?;
  } }
  println!("freq={f} finished after {:.0}s", t0.elapsed().as_secs_f64()); Ok(())
}
fn args(a: &[String]) -> Res<()> {
  for c in &CONDITIONS[1..5] { let r = Recorder::start(c, &a[0], 0, ".")?; std::thread::sleep(secs(1.)); let up = etw::exists(r.session); println!("{c}: session up {up}, {:?}", r.finish()); }
  for r in 0..6 { println!("round {r}: {:?}", order(r).map(|c| CONDITIONS[c])); } Ok(())
}
fn main() { let a: Vec<String> = std::env::args().skip(1).collect(); let r = match (a.first().map(String::as_str), a.len()) { (Some("light"), 6) => light(&a[1..]), (Some("count"), 5) => count(&a[1..]), (Some("drive"), 8) => drive(&a[1..]), (Some("args"), 2) => args(&a[1..]), _ => Err("usage: see the top of main.rs".into()) }; if let Err(e) = r { eprintln!("reccost: {e}"); std::process::exit(1); } }
