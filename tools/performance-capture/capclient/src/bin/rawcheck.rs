#![allow(dead_code)]
mod s { pub use hardviz_core::sensor_service::protocol; #[path = "../../../../../../hardviz/core/src/sensor_service/frame_rows.rs"] pub mod frame_rows; }
use s::frame_rows::{Line, OutputReader};
fn main() { for f in std::env::args().skip(1) {
  let raw = std::fs::read(&f).unwrap(); let (mut r, mut frames, mut status, mut bad) = (OutputReader::default(), Vec::new(), 0, 0);
  for c in raw.chunks(65536) { r.feed(c, |l| match l { Line::Frame(x) => frames.push(x), Line::OverflowedPresents(_) => status += 1, _ => bad += 1 }); }
  let crlf = raw.split(|b| *b == b'\n').count() - 1; let text = String::from_utf8_lossy(&raw); let printed = text.matches("[ETW Status] ").count();
  let mut last = std::collections::HashMap::new(); let (mut gaps, mut pairs) = (0, 0);
  for x in &frames { if let Some((start, ms)) = last.insert((x.process_id, x.swap_chain), (x.start_qpc, x.frame_ms.unwrap_or(0.) as f64)) { pairs += 1; if ((x.start_qpc - start) as f64 / 1e4 - ms).abs() > 0.001 { gaps += 1; } } }
  println!("line ends {crlf} = header 1 + status {status} (printed {printed}) + frames {} => unaccounted {}; unreadable {bad}; frames that do not follow the previous one {gaps} of {pairs}", frames.len(), crlf as i64 - 1 - status - frames.len() as i64); } }
