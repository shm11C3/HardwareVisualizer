// Throwaway frame-timing fixture for issue 3215. Logs QPC around every Present.
use std::{fmt::Write as _, thread, time::Duration};
use windows::{core::*, Win32::{Foundation::*, Graphics::{Direct3D::*, Direct3D::Fxc::*, Direct3D11::*, Dxgi::{Common::*, *}}, System::{LibraryLoader::*, Performance::*, Threading::*}, UI::WindowsAndMessaging::*}};
fn qpc() -> i64 { let mut v = 0; unsafe { QueryPerformanceCounter(&mut v).unwrap() }; v }
extern "system" fn wndproc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT { unsafe { DefWindowProcW(h, m, w, l) } }
const HLSL: &str = "float4 vs(uint i:SV_VertexID):SV_Position{return float4(i==2?3:-1,i==1?3:-1,0,1);}
cbuffer C:register(b0){uint n;uint3 p;};
float4 ps(float4 q:SV_Position):SV_Target{float x=q.x*0.001;[loop]for(uint i=0;i<n;i++)x=sin(x*1.7+q.y*0.01);return float4(x,0.3,0.5,1);}";
unsafe fn compile(e: PCSTR, t: PCSTR) -> Result<Vec<u8>> { let mut b = None; D3DCompile(HLSL.as_ptr() as _, HLSL.len(), None, None, None, e, t, 0, 0, &mut b, None)?; let b = b.unwrap(); Ok(std::slice::from_raw_parts(b.GetBufferPointer() as *const u8, b.GetBufferSize()).to_vec()) }
#[inline(never)] fn work(n: u64) -> u64 { let mut x = 1u64; for i in 0..n { x = std::hint::black_box(x.wrapping_mul(6364136223846793005).wrapping_add(i)); } x }
fn main() -> Result<()> { unsafe {
  if std::env::args().nth(4).unwrap() == "burn" { let s: f64 = std::env::args().nth(3).unwrap().parse().unwrap(); let n = thread::available_parallelism().unwrap().get() * 2; let h: Vec<_> = (0..n).map(|_| thread::spawn(move || { let t = std::time::Instant::now(); while t.elapsed().as_secs_f64() < s { work(10000); } })).collect(); for x in h { x.join().unwrap(); } return Ok(()); }
  let out = std::env::args().nth(1).unwrap(); let gpu_n: u32 = std::env::args().nth(2).unwrap().parse().unwrap(); let secs: f64 = std::env::args().nth(3).unwrap().parse().unwrap();
  let mut f = 0; QueryPerformanceFrequency(&mut f)?; let ms = |x: f64| (x * f as f64 / 1e3) as i64;
  let hi = GetModuleHandleW(None)?; let cls = w!("HVFrameFixture");
  RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(wndproc), hInstance: hi.into(), lpszClassName: cls, ..Default::default() });
  let h = CreateWindowExW(WS_EX_NOACTIVATE | WS_EX_TOPMOST, cls, w!("HV frame fixture"), WS_POPUP | WS_VISIBLE, std::env::args().nth(5).unwrap().parse().unwrap(), 40, 480, 270, None, None, Some(hi.into()), None)?;
  let d = DXGI_SWAP_CHAIN_DESC { BufferDesc: DXGI_MODE_DESC { Width: 960, Height: 540, Format: DXGI_FORMAT_R8G8B8A8_UNORM, ..Default::default() }, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT, BufferCount: 2, OutputWindow: h, Windowed: true.into(), SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD, Flags: (DXGI_SWAP_CHAIN_FLAG_ALLOW_TEARING.0 | if std::env::args().nth(4).unwrap() == "gpu_waitable" { DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT.0 } else { 0 }) as u32 };
  let (mut sc, mut dev, mut ctx) = (None, None, None);
  D3D11CreateDeviceAndSwapChain(None, D3D_DRIVER_TYPE_HARDWARE, HMODULE::default(), D3D11_CREATE_DEVICE_FLAG(0), None, D3D11_SDK_VERSION, Some(&d), Some(&mut sc), Some(&mut dev), None, Some(&mut ctx))?;
  let (sc, dev, ctx) = (sc.unwrap(), dev.unwrap(), ctx.unwrap());
  let ad = dev.cast::<IDXGIDevice>()?.GetAdapter()?.GetDesc()?; println!("adapter {}", String::from_utf16_lossy(&ad.Description).trim_end_matches('\0'));
  let (v, p) = (compile(s!("vs"), s!("vs_5_0"))?, compile(s!("ps"), s!("ps_5_0"))?); let (mut vs, mut ps) = (None, None); dev.CreateVertexShader(&v, None, Some(&mut vs))?; dev.CreatePixelShader(&p, None, Some(&mut ps))?;
  let mut cb = None; dev.CreateBuffer(&D3D11_BUFFER_DESC { ByteWidth: 16, Usage: D3D11_USAGE_DEFAULT, BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32, ..Default::default() }, None, Some(&mut cb))?;
  let mut rtv = None; dev.CreateRenderTargetView(&sc.GetBuffer::<ID3D11Texture2D>(0)?, None, Some(&mut rtv))?;
  ctx.VSSetShader(vs.as_ref().unwrap(), None); ctx.PSSetShader(ps.as_ref().unwrap(), None); ctx.PSSetConstantBuffers(0, Some(&[cb.clone()])); ctx.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
  ctx.RSSetViewports(Some(&[D3D11_VIEWPORT { Width: 960., Height: 540., MaxDepth: 1., ..Default::default() }]));
  thread::sleep(Duration::from_millis(500));
  let mode = std::env::args().nth(4).unwrap(); let mut log = format!("mode,a,b,freq={f}\n");
  ctx.UpdateSubresource(cb.as_ref().unwrap(), 0, None, [gpu_n, 0, 0, 0].as_ptr() as _, 0, 0);
  let spin = |v: f64| { let t = qpc() + ms(v); while qpc() < t { std::hint::spin_loop(); } };
  let timer = CreateWaitableTimerExW(None, None, CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, TIMER_ALL_ACCESS.0)?;
  let latency = if mode == "gpu_waitable" { let s2: IDXGISwapChain2 = sc.cast()?; s2.SetMaximumFrameLatency(1)?; Some(s2.GetFrameLatencyWaitableObject()) } else { None };
  let (go, done) = (std::sync::mpsc::channel::<()>(), std::sync::mpsc::channel::<()>()); let (gtx, grx) = go; let (dtx, drx) = done;
  if mode == "cpu_other_thread" { thread::spawn(move || { let mut f = 0; QueryPerformanceFrequency(&mut f).unwrap(); while grx.recv().is_ok() { let t = qpc() + (8.0 * f as f64 / 1e3) as i64; while qpc() < t { std::hint::spin_loop(); } if dtx.send(()).is_err() { break; } } }); }
  let cpu = || { let (mut c, mut x, mut k, mut u) = Default::default(); GetThreadTimes(GetCurrentThread(), &mut c, &mut x, &mut k, &mut u).unwrap(); let q = |t: FILETIME| (t.dwHighDateTime as u64) << 32 | t.dwLowDateTime as u64; q(k) + q(u) };
  let per_ms = { let t = qpc(); work(20_000_000); 20_000_000. / ((qpc() - t) as f64 / f as f64 * 1e3) };
  let mut file = if mode == "io" { use std::os::windows::fs::OpenOptionsExt; let p = format!("{out}.bin"); std::fs::write(&p, vec![7u8; 256 << 20]).unwrap(); Some(std::fs::OpenOptions::new().read(true).custom_flags(0x2000_0000).open(p).unwrap()) } else { None };
  let mut raw = vec![0u8; (8 << 20) + 4096]; let off = raw.as_ptr().align_offset(4096); let buf = &mut raw[off..off + (8 << 20)];
  let worker = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0));
  let (c0, q0) = (cpu(), qpc()); let end = qpc() + ms(secs * 1e3); let mut next = qpc(); let mut n = 0;
  while qpc() < end { n += 1; let mut m = MSG::default(); while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() { DispatchMessageW(&m); }
    match mode.as_str() {
      "gpu_waitable" => { WaitForSingleObject(latency.unwrap(), 1000); }
      "cpu" => spin(8.0),
      "cpu_ready" => { work((per_ms * 4.0) as u64); }
      "io" => { use std::io::{Read, Seek}; let f = file.as_mut().unwrap(); f.seek(std::io::SeekFrom::Start((n as u64 * 37 % 30) * (8 << 20))).unwrap(); f.read_exact(buf).unwrap(); }
      "cpu_other_thread" => { gtx.send(()).unwrap(); drx.recv().unwrap(); }
      "cap_spin" => { next += ms(10.0); while qpc() < next { std::hint::spin_loop(); } }
      "cap_sleep" => { next += ms(10.0); let left = next - qpc(); if left > 0 { let due = -(left as f64 / f as f64 * 1e7) as i64; SetWaitableTimer(timer, &due, 0, None, None, false)?; WaitForSingleObject(timer, 1000); } }
      _ => {} }
    ctx.OMSetRenderTargets(Some(&[rtv.clone()]), None); ctx.Draw(3, 0);
    let sync = (mode == "vsync") as u32; let a = qpc(); let hr = sc.Present(sync, if sync == 0 { DXGI_PRESENT_ALLOW_TEARING } else { DXGI_PRESENT(0) }); let b = qpc(); hr.ok()?;
    writeln!(log, "{mode},{a},{b}").unwrap(); }
  let _ = worker; println!("tid={} pid={} frames={n} render thread running {:.1}%", GetCurrentThreadId(), std::process::id(), (cpu() - c0) as f64 / 1e7 / ((qpc() - q0) as f64 / f as f64) * 100.);
  drop(file); if mode == "io" { let _ = std::fs::remove_file(format!("{out}.bin")); }
  std::fs::write(out, log).unwrap(); let _ = DestroyWindow(h); Ok(()) } }
