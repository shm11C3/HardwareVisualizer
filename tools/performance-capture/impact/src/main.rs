// Issue 3215: loads whose speed shows what a recording costs the recorded application.
// impact-load handoff <out> <secs> <pairs> | game <out> <secs> <batches> | light <out> <secs> 0
// handoff: each pair shares one processor and passes a turn through events, so every pass is a thread switch. Log: qpc,total passes, every 10 ms.
// game: each frame runs batches of 16 jobs of about 80 us on 8 workers, one batch after another, then draws and presents. light: only draws. Log: qpc of each Present's start.
use std::{fmt::Write as _, sync::{Arc, atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering::*}}, thread, time::Duration};
use windows::{core::*, Win32::{Foundation::*, Graphics::{Direct3D::*, Direct3D11::*, Dxgi::{Common::*, *}}, System::{LibraryLoader::*, Performance::*, Threading::*}, UI::WindowsAndMessaging::*}};
fn qpc() -> i64 { let mut v = 0; unsafe { QueryPerformanceCounter(&mut v).unwrap() }; v }
fn spin(n: u64) -> u64 { let mut x = n | 1; for _ in 0..n { x ^= x << 13; x ^= x >> 7; x ^= x << 17; } std::hint::black_box(x) }
#[derive(Clone, Copy)] struct H(HANDLE); unsafe impl Send for H {} unsafe impl Sync for H {} impl H { fn event() -> H { H(unsafe { CreateEventW(None, false, false, None).unwrap() }) } fn set(self) { unsafe { SetEvent(self.0).unwrap() } } fn wait(self) { unsafe { WaitForSingleObject(self.0, INFINITE); } } }
fn pin(cpu: usize) { unsafe { SetThreadAffinityMask(GetCurrentThread(), 1usize << cpu); } }
extern "system" fn wndproc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT { unsafe { DefWindowProcW(h, m, w, l) } }
fn main() -> Result<()> { unsafe {
  let a: Vec<String> = std::env::args().collect(); let (mode, out, secs, n) = (a[1].as_str(), &a[2], a[3].parse::<f64>().unwrap(), a[4].parse::<usize>().unwrap()); let mut f = 0; QueryPerformanceFrequency(&mut f)?; let end = qpc() + (secs * f as f64) as i64; let mut log = format!("freq={f}\n");
  if mode == "handoff" { let stop = Arc::new(AtomicBool::new(false)); let counts: Vec<_> = (0..n).map(|_| Arc::new(AtomicU64::new(0))).collect(); let cpus = thread::available_parallelism().unwrap().get(); let mut t = Vec::new();
    for (i, c) in counts.iter().enumerate() { let (x, y) = (H::event(), H::event()); let cpu = (2 + i * 2 + i * 2 / cpus) % cpus; let (s1, s2, c) = (stop.clone(), stop.clone(), c.clone()); t.push(thread::spawn(move || { pin(cpu); while !s1.load(Relaxed) { x.set(); y.wait(); c.fetch_add(2, Relaxed); } x.set(); })); t.push(thread::spawn(move || { pin(cpu); loop { x.wait(); if s2.load(Relaxed) { y.set(); return; } y.set(); } })); }
    while qpc() < end { writeln!(log, "{},{}", qpc(), counts.iter().map(|c| c.load(Relaxed)).sum::<u64>()).unwrap(); thread::sleep(Duration::from_millis(10)); } stop.store(true, Relaxed); for x in t { x.join().unwrap(); } std::fs::write(out, log).unwrap(); return Ok(()); }
  let per_us = { spin(50_000_000); let t = qpc(); spin(50_000_000); 50_000_000. / ((qpc() - t) as f64 * 1e6 / f as f64) };
  const WORKERS: i32 = 8; const JOBS: i64 = 16; static LEFT: AtomicI64 = AtomicI64::new(0); static NEXT: AtomicI64 = AtomicI64::new(0); let go = H(CreateSemaphoreW(None, 0, i32::MAX, None)?); let done = H::event(); let job = (per_us * 80.) as u64;
  if mode == "game" { for _ in 0..WORKERS { thread::spawn(move || { loop { go.wait(); while NEXT.fetch_sub(1, AcqRel) > 0 { spin(job); if LEFT.fetch_sub(1, AcqRel) == 1 { done.set(); } } } }); } }
  let hi = GetModuleHandleW(None)?; RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(wndproc), hInstance: hi.into(), lpszClassName: w!("HVImpactLoad"), ..Default::default() });
  let h = CreateWindowExW(WS_EX_NOACTIVATE | WS_EX_TOPMOST, w!("HVImpactLoad"), w!("HV impact load"), WS_POPUP | WS_VISIBLE, 40, 40, 960, 540, None, None, Some(hi.into()), None)?;
  let d = DXGI_SWAP_CHAIN_DESC { BufferDesc: DXGI_MODE_DESC { Width: 960, Height: 540, Format: DXGI_FORMAT_R8G8B8A8_UNORM, ..Default::default() }, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT, BufferCount: 2, OutputWindow: h, Windowed: true.into(), SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD, Flags: DXGI_SWAP_CHAIN_FLAG_ALLOW_TEARING.0 as u32 };
  let (mut sc, mut dev, mut ctx) = (None, None, None); D3D11CreateDeviceAndSwapChain(None, D3D_DRIVER_TYPE_HARDWARE, HMODULE::default(), D3D11_CREATE_DEVICE_FLAG(0), None, D3D11_SDK_VERSION, Some(&d), Some(&mut sc), Some(&mut dev), None, Some(&mut ctx))?; let (sc, dev, ctx) = (sc.unwrap(), dev.unwrap(), ctx.unwrap());
  let mut rtv = None; dev.CreateRenderTargetView(&sc.GetBuffer::<ID3D11Texture2D>(0)?, None, Some(&mut rtv))?; let mut i = 0u32; let mut v: Vec<i64> = Vec::with_capacity(4_000_000);
  while qpc() < end { i += 1; let mut m = MSG::default(); while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() { DispatchMessageW(&m); }
    if mode == "game" { for _ in 0..n { LEFT.store(JOBS, Release); NEXT.store(JOBS, Release); ReleaseSemaphore(go.0, WORKERS, None)?; done.wait(); spin(job); } }
    ctx.ClearRenderTargetView(rtv.as_ref().unwrap(), &[(i % 64) as f32 / 64., 0.3, 0.5, 1.]); v.push(qpc()); sc.Present(0, DXGI_PRESENT_ALLOW_TEARING).ok()?; }
  for x in v { writeln!(log, "{x}").unwrap(); } std::fs::write(out, log).unwrap(); let _ = DestroyWindow(h); Ok(()) } }
