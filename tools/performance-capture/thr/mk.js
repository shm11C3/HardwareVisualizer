const fs=require('fs');const [,,a,b]=process.argv;let t=fs.readFileSync(a,'utf8');const e=(x,y)=>{if(t.split(x).length!==2)throw 'x '+t.split(x).length+x.slice(0,80);t=t.replace(x,()=>y)};
e('fn main() -> Result<()> { unsafe {',`#[inline(never)] fn work(n: u64) -> u64 { let mut x = 1u64; for i in 0..n { x = std::hint::black_box(x.wrapping_mul(6364136223846793005).wrapping_add(i)); } x }
fn main() -> Result<()> { unsafe {
  if std::env::args().nth(4).unwrap() == "burn" { let s: f64 = std::env::args().nth(3).unwrap().parse().unwrap(); let n = thread::available_parallelism().unwrap().get() * 2; let h: Vec<_> = (0..n).map(|_| thread::spawn(move || { let t = std::time::Instant::now(); while t.elapsed().as_secs_f64() < s { work(10000); } })).collect(); for x in h { x.join().unwrap(); } return Ok(()); }`);
e('  let (c0, q0) = (cpu(), qpc());',`  let per_ms = { let t = qpc(); work(20_000_000); 20_000_000. / ((qpc() - t) as f64 / f as f64 * 1e3) };
  let mut file = if mode == "io" { use std::os::windows::fs::OpenOptionsExt; let p = format!("{out}.bin"); std::fs::write(&p, vec![7u8; 256 << 20]).unwrap(); Some(std::fs::OpenOptions::new().read(true).custom_flags(0x2000_0000).open(p).unwrap()) } else { None };
  let mut raw = vec![0u8; (8 << 20) + 4096]; let off = raw.as_ptr().align_offset(4096); let buf = &mut raw[off..off + (8 << 20)];
  let worker = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0));
  let (c0, q0) = (cpu(), qpc());`);
e('      "cpu" => spin(8.0),',`      "cpu" => spin(8.0),
      "cpu_ready" => { work((per_ms * 4.0) as u64); }
      "io" => { use std::io::{Read, Seek}; let f = file.as_mut().unwrap(); f.seek(std::io::SeekFrom::Start((n as u64 * 37 % 30) * (8 << 20))).unwrap(); f.read_exact(buf).unwrap(); }`);
e('  println!("pid={} frames','  let _ = worker; println!("tid={} pid={} frames');e('", std::process::id(), (cpu()','", GetCurrentThreadId(), std::process::id(), (cpu()');
e('  std::fs::write(out, log).unwrap();','  drop(file); if mode == "io" { let _ = std::fs::remove_file(format!("{out}.bin")); }\n  std::fs::write(out, log).unwrap();');
fs.writeFileSync(b,t);
