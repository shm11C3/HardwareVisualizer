//! Reads the console output of the pinned PresentMon version.
//!
//! Every program on the machine can put text into this output, because its rows
//! start with an unquoted executable name. A name can contain commas, and can
//! even look like a status line, so columns are found by counting from the end.

use super::protocol::{FrameSample, GraphicsRuntime, PresentMode};

/// Longer than any real row: a file name has at most 255 characters.
const MAX_LINE: usize = 4096;
const STATUS_PREFIX: &str = "[ETW Status] ";
const OVERFLOWED: &str = "OverflowedPresents=";

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Line {
  Frame(FrameSample),
  /// Total presents that did not fit PresentMon's buffer.
  OverflowedPresents(u64),
  Malformed,
  /// The columns are not the ones this version is known to write.
  UnknownLayout,
}

#[derive(Default)]
pub(crate) struct OutputReader {
  pending: Vec<u8>,
  too_long: bool,
  /// The start of a row that a status line interrupted.
  interrupted: String,
  layout: Option<Layout>,
}

impl OutputReader {
  /// Splits `bytes` into lines, which can end in a later call.
  pub(crate) fn feed(&mut self, bytes: &[u8], mut each: impl FnMut(Line)) {
    for part in bytes.split_inclusive(|&b| b == b'\n') {
      let (text, ended) = match part.split_last() {
        Some((b'\n', text)) => (text, true),
        _ => (part, false),
      };

      if self.pending.len() + text.len() > MAX_LINE {
        self.too_long = true;
        self.pending.clear();
      }
      if !self.too_long {
        self.pending.extend_from_slice(text);
      }

      if ended {
        let line = std::mem::take(&mut self.pending);
        if std::mem::take(&mut self.too_long) {
          self.interrupted.clear();
          each(Line::Malformed);
        } else if let Some(line) = self.line(&line) {
          each(line);
        }
      }
    }
  }

  fn line(&mut self, bytes: &[u8]) -> Option<Line> {
    // A name can hold bytes that are not UTF-8; the name itself is not used.
    let text = String::from_utf8_lossy(bytes);
    let text = text.trim_end_matches('\r');

    if let Some((before, overflowed)) = split_status(text) {
      self.interrupted.push_str(before);
      return Some(Line::OverflowedPresents(overflowed));
    }

    let text = std::mem::take(&mut self.interrupted) + text;
    if text.is_empty() {
      return None;
    }
    let columns = text.split(',').collect::<Vec<_>>();
    if columns.len() < Layout::MIN_COLUMNS {
      return Some(Line::Malformed);
    }

    let Some(layout) = &self.layout else {
      self.layout = Layout::from_header(&columns);
      return self.layout.is_none().then_some(Line::UnknownLayout);
    };
    Some(layout.frame(&columns).map_or(Line::Malformed, Line::Frame))
  }
}

/// Splits a line that ends in a status into the text before it and the number of
/// overflowed presents. PresentMon can print a status in the middle of a row.
///
/// A program's name cannot look like this: PresentMon writes it together with
/// the columns after it, so the line would not end in the status.
fn split_status(line: &str) -> Option<(&str, u64)> {
  let (before, status) = line.rsplit_once(STATUS_PREFIX)?;
  let (_, overflowed) = status.rsplit_once(OVERFLOWED)?;
  Some((before, overflowed.parse().ok()?))
}

/// Where each needed column is, counted from the end of a row.
struct Layout {
  columns: usize,
  from_end: [usize; Self::NEEDED.len()],
}

impl Layout {
  const MIN_COLUMNS: usize = 17;
  const NEEDED: [&'static str; 16] = [
    "ProcessID",
    "SwapChainAddress",
    "CPUStartQPC",
    "PresentRuntime",
    "SyncInterval",
    "AllowsTearing",
    "PresentMode",
    "FrameTime",
    "CPUBusy",
    "CPUWait",
    "GPULatency",
    "GPUTime",
    "GPUBusy",
    "GPUWait",
    "DisplayLatency",
    "DisplayedTime",
  ];

  fn from_header(header: &[&str]) -> Option<Self> {
    if header.first() != Some(&"Application") {
      return None;
    }

    let mut from_end = [0; Self::NEEDED.len()];
    for (slot, name) in from_end.iter_mut().zip(Self::NEEDED) {
      let mut found = header.iter().rev().enumerate().filter(|(_, c)| **c == name);
      *slot = found.next()?.0;
      if found.next().is_some() {
        return None;
      }
    }

    Some(Self {
      columns: header.len(),
      from_end,
    })
  }

  fn frame(&self, row: &[&str]) -> Option<FrameSample> {
    if row.len() < self.columns {
      return None;
    }
    let text = |needed: usize| row[row.len() - 1 - self.from_end[needed]];
    // PresentMon writes zeros, not "NA", when it saw no GPU work for a frame.
    let gpu_time = milliseconds(text(11))?.filter(|time| *time > 0.0);
    let gpu = |needed| Some(milliseconds(text(needed))?.filter(|_| gpu_time.is_some()));

    Some(FrameSample {
      process_id: text(0).parse().ok()?,
      swap_chain: u64::from_str_radix(text(1).strip_prefix("0x")?, 16).ok()?,
      start_qpc: text(2).parse().ok()?,
      runtime: match text(3) {
        "DXGI" => GraphicsRuntime::Dxgi,
        "D3D9" => GraphicsRuntime::D3d9,
        "Other" => GraphicsRuntime::Other,
        _ => return None,
      },
      sync_interval: text(4).parse().ok()?,
      allows_tearing: match text(5) {
        "0" => false,
        "1" => true,
        _ => return None,
      },
      present_mode: present_mode(text(6))?,
      frame_ms: milliseconds(text(7))?,
      cpu_busy_ms: milliseconds(text(8))?,
      cpu_wait_ms: milliseconds(text(9))?,
      gpu_latency_ms: gpu(10)?,
      gpu_time_ms: gpu_time,
      gpu_busy_ms: gpu(12)?,
      gpu_wait_ms: gpu(13)?,
      display_latency_ms: milliseconds(text(14))?,
      displayed_ms: milliseconds(text(15))?,
    })
  }
}

fn present_mode(text: &str) -> Option<PresentMode> {
  Some(match text {
    "Hardware: Legacy Flip" => PresentMode::HardwareLegacyFlip,
    "Hardware: Legacy Copy to front buffer" => PresentMode::HardwareLegacyCopy,
    "Hardware: Independent Flip" => PresentMode::HardwareIndependentFlip,
    "Hardware Composed: Independent Flip" => PresentMode::HardwareComposedIndependentFlip,
    "Composed: Flip" => PresentMode::ComposedFlip,
    "Composed: Copy with GPU GDI" => PresentMode::ComposedCopyGpu,
    "Composed: Copy with CPU GDI" => PresentMode::ComposedCopyCpu,
    "Other" => PresentMode::Other,
    _ => return None,
  })
}

/// The outer `None` is unreadable text; `Some(None)` is PresentMon's "NA".
fn milliseconds(text: &str) -> Option<Option<f32>> {
  if text == "NA" {
    return Some(None);
  }
  text
    .parse::<f32>()
    .ok()
    .filter(|value| value.is_finite())
    .map(Some)
}

#[cfg(test)]
mod tests {
  use super::*;

  // Captured from PresentMon 2.6.1 (Windows 11 build 26300, RTX 5080) through a
  // pipe, with --output_stdout --v2_metrics --qpc_time --no_console_stats
  // --track_etw_status. The windows belonged to a test program.
  const HEADER: &str = "Application,ProcessID,SwapChainAddress,PresentRuntime,SyncInterval,PresentFlags,AllowsTearing,PresentMode,CPUStartQPC,FrameTime,CPUBusy,CPUWait,GPULatency,GPUTime,GPUBusy,GPUWait,DisplayLatency,DisplayedTime,AnimationError,AnimationTime,MsFlipDelay,AllInputToPhotonLatency,ClickToPhotonLatency\r\n";
  const ROW: &str = "hvplain.exe,30496,0x1AD843D79A0,DXGI,1,0,0,Composed: Flip,739427512156,3.9450,3.3944,0.5506,3.7464,0.1461,0.1092,0.0369,43.6130,20.1777,NA,2517.7647,NA,NA,NA\r\n";
  const STATUS: &str = "[ETW Status] BufferFillPct=3.1% BuffersInUse=8 TotalBuffers=256 EventsLost=0 BuffersLost=0, OverflowedPresents=0\r\n";

  fn read(chunks: &[&[u8]]) -> Vec<Line> {
    let mut reader = OutputReader::default();
    let mut lines = Vec::new();
    for chunk in chunks {
      reader.feed(chunk, |line| lines.push(line));
    }
    lines
  }

  fn row(line: &str) -> Line {
    let mut lines = read(&[HEADER.as_bytes(), line.as_bytes()]);
    assert_eq!(lines.len(), 1, "{lines:?}");
    lines.remove(0)
  }

  fn expected() -> FrameSample {
    FrameSample {
      process_id: 30496,
      swap_chain: 0x1AD_843D_79A0,
      start_qpc: 739_427_512_156,
      runtime: GraphicsRuntime::Dxgi,
      sync_interval: 1,
      allows_tearing: false,
      present_mode: PresentMode::ComposedFlip,
      frame_ms: Some(3.945),
      cpu_busy_ms: Some(3.3944),
      cpu_wait_ms: Some(0.5506),
      gpu_latency_ms: Some(3.7464),
      gpu_time_ms: Some(0.1461),
      gpu_busy_ms: Some(0.1092),
      gpu_wait_ms: Some(0.0369),
      display_latency_ms: Some(43.613),
      displayed_ms: Some(20.1777),
    }
  }

  #[test]
  fn reads_a_row_and_a_status_line() {
    assert_eq!(
      read(&[STATUS.as_bytes(), HEADER.as_bytes(), ROW.as_bytes()]),
      [Line::OverflowedPresents(0), Line::Frame(expected())]
    );
  }

  #[test]
  fn lines_can_arrive_in_any_pieces() {
    let all = [HEADER, ROW, STATUS, ROW].concat();
    let whole = read(&[all.as_bytes()]);
    assert_eq!(whole.len(), 3);
    for size in [1, 7, 1000] {
      assert_eq!(
        read(&all.as_bytes().chunks(size).collect::<Vec<_>>()),
        whole
      );
    }
  }

  #[test]
  fn an_executable_name_cannot_change_the_process_id_or_any_other_column() {
    for name in [
      "hv,4242,test.exe",
      "a,1,0x0,DXGI,1,0,0,Composed: Flip,1,1,1,1,1,1,1,1,1,1,NA,1,NA,NA,NA.exe",
      "[ETW Status] OverflowedPresents=9.exe",
      "[ETW Status] a, OverflowedPresents=9",
      "Application,ProcessID.exe",
      "",
    ] {
      assert_eq!(
        row(&ROW.replace("hvplain.exe", name)),
        Line::Frame(expected()),
        "{name}"
      );
    }
  }

  #[test]
  fn a_name_that_is_not_utf8_keeps_the_row() {
    let mut line = vec![0x83, 0x65, 0x83];
    line.extend_from_slice(ROW.as_bytes());
    assert_eq!(read(&[HEADER.as_bytes(), &line]), [Line::Frame(expected())]);
  }

  #[test]
  fn a_missing_value_is_not_zero() {
    let Line::Frame(frame) = row(&ROW.replace("43.6130,20.1777", "NA,NA")) else {
      panic!("not a frame");
    };
    assert_eq!(frame.display_latency_ms, None);
    assert_eq!(frame.displayed_ms, None);
    assert_eq!(frame.gpu_wait_ms, Some(0.0369));
  }

  #[test]
  fn zero_gpu_time_means_the_gpu_work_was_not_seen() {
    let zero = ROW.replace("3.7464,0.1461,0.1092,0.0369", "0.0000,0.0000,0.0000,0.0000");
    let Line::Frame(frame) = row(&zero) else {
      panic!("not a frame");
    };
    assert_eq!(
      [
        frame.gpu_latency_ms,
        frame.gpu_time_ms,
        frame.gpu_busy_ms,
        frame.gpu_wait_ms
      ],
      [None; 4]
    );
    assert_eq!(frame.cpu_busy_ms, Some(3.3944));
  }

  #[test]
  fn unreadable_lines_are_counted_and_do_not_affect_the_next_one() {
    let long = format!("{}\n", "a".repeat(MAX_LINE + 1));
    for bad in [
      "text\n",
      &long,
      &ROW.replace("30496", "-1"),
      &ROW.replace("Composed: Flip", "Something new"),
      &ROW.replace("3.9450", "inf"),
      "[ETW Status] EventsLost=0\n",
    ] {
      assert_eq!(
        read(&[HEADER.as_bytes(), bad.as_bytes(), ROW.as_bytes()]),
        [Line::Malformed, Line::Frame(expected())],
        "{bad}"
      );
    }
  }

  #[test]
  fn a_status_line_printed_inside_a_row_loses_neither() {
    // PresentMon writes a row in several calls, and its status from another
    // thread. Seen up to seven times in 45 seconds at 3,700 rows per second.
    let row = ROW.trim_end();
    let written_at_once = row.find(",0,Composed").unwrap();
    let status = STATUS.replace("Presents=0", "Presents=7");
    let mut checked = 0;
    for (at, _) in row
      .match_indices(',')
      .filter(|(at, _)| *at >= written_at_once)
    {
      let (start, rest) = row.split_at(at);
      let text = format!("{HEADER}{start}{status}{rest}\r\n{ROW}");
      assert_eq!(
        read(&[text.as_bytes()]),
        [
          Line::OverflowedPresents(7),
          Line::Frame(expected()),
          Line::Frame(expected())
        ],
        "{start}"
      );
      checked += 1;
    }
    assert_eq!(checked, 17);

    let text = format!("{HEADER}{row}{status}\r\n{ROW}");
    assert_eq!(read(&[text.as_bytes()]).len(), 3, "before the line end");
  }

  #[test]
  fn a_different_column_layout_is_reported_instead_of_guessed() {
    for header in [
      HEADER.replace("CPUStartQPC", "CPUStartTime"),
      HEADER.replace("MsFlipDelay", "FrameTime"),
      HEADER.replace("Application", "Process"),
    ] {
      assert_eq!(read(&[header.as_bytes()]), [Line::UnknownLayout]);
    }
  }
}
