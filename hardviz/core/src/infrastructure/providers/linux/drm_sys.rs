use std::fs;
use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

const INTEL_GPU_TOP_TIMEOUT: Duration = Duration::from_millis(2500);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GpuVendor {
  Nvidia,
  Amd,
  Intel,
  Unknown,
}
#[derive(Debug, Clone)]
pub struct CardInfo {
  pub id: u32,
  pub vendor_id: String,
}

///
/// Enumerate all `card*` in `/sys/class/drm/` and return card IDs
///
pub async fn get_card_ids() -> Result<Vec<CardInfo>, String> {
  use tokio::task::JoinSet;

  let mut join_set = JoinSet::new();

  for card_id in 0..=9 {
    let vendor_path = format!("/sys/class/drm/card{card_id}/device/vendor");
    if std::path::Path::new(&vendor_path).exists() {
      join_set.spawn(async move {
        match tokio::fs::read_to_string(&vendor_path).await {
          Ok(content) => Ok(CardInfo {
            id: card_id,
            vendor_id: content.trim().to_string(),
          }),
          Err(e) => Err(format!("Failed to read vendor for card{card_id}: {e}")),
        }
      });
    }
  }

  let mut cards = Vec::new();
  while let Some(res) = join_set.join_next().await {
    match res {
      Ok(Ok(card)) => cards.push(card),
      Ok(Err(e)) => return Err(e),
      Err(e) => return Err(format!("Join error: {e}")),
    }
  }

  cards.sort_by_key(|c| c.id);
  Ok(cards)
}

pub async fn get_amd_gpu_usage(card_id: u32) -> Result<f64, String> {
  let path = format!("/sys/class/drm/card{card_id}/device/gpu_busy_percent");
  let content = tokio::fs::read_to_string(&path)
    .await
    .map_err(|e| format!("Failed to read AMD gpu_busy_percent: {e}"))?;

  let percent = content
    .trim()
    .parse::<f32>()
    .map_err(|e| format!("Failed to parse gpu_busy_percent: {e}"))?;

  Ok((percent / 100.0).into())
}

fn parse_percent_field(line: &str, key: &str) -> Option<f64> {
  let rest = line.split_once(key)?.1;
  let value_str = rest.split_once(':')?.1;
  let value = value_str
    .trim()
    .trim_end_matches([',', '}'])
    .trim()
    .parse::<f64>()
    .ok()?;
  value.is_finite().then_some(value / 100.0)
}

/// Incremental line parser for `intel_gpu_top -J` stdout.
///
/// Accepts both nested engine objects emitted by current `igt-gpu-tools`
/// (`"Render/3D/0": { "busy": 12.5, ... }`, ignoring non-render engines such as
/// `Blitter` or `Video`) and legacy flat `"render busy": 42.5,` lines.
#[derive(Default)]
struct IntelGpuTopParser {
  render_engine_brace_depth: usize,
}

impl IntelGpuTopParser {
  fn feed_line(&mut self, line: &str) -> Option<f64> {
    let trimmed = line.trim();
    if let Some(usage) = parse_percent_field(trimmed, "\"render busy\"") {
      return Some(usage);
    }

    if self.render_engine_brace_depth == 0 {
      if trimmed.starts_with("\"Render/3D") && trimmed.contains('{') {
        let opens = trimmed.bytes().filter(|&b| b == b'{').count();
        let closes = trimmed.bytes().filter(|&b| b == b'}').count();
        self.render_engine_brace_depth = opens.saturating_sub(closes);
        if let Some(usage) = parse_percent_field(trimmed, "\"busy\"") {
          return Some(usage);
        }
      }
      return None;
    }

    let usage = parse_percent_field(trimmed, "\"busy\"");
    let opens = trimmed.bytes().filter(|&b| b == b'{').count();
    let closes = trimmed.bytes().filter(|&b| b == b'}').count();
    self.render_engine_brace_depth = self
      .render_engine_brace_depth
      .saturating_add(opens)
      .saturating_sub(closes);
    usage
  }
}

pub async fn get_intel_gpu_usage() -> Result<f64, String> {
  tokio::task::spawn_blocking(read_intel_gpu_top_once)
    .await
    .map_err(|e| format!("intel_gpu_top worker failed: {e}"))?
}

/// Runs `intel_gpu_top -J -s 1000` with a piped stdout, reads until the first
/// render-engine busy sample arrives or [`INTEL_GPU_TOP_TIMEOUT`] elapses, and
/// always terminates and reaps the child process. (`-s` sets the sampling
/// interval in ms; `intel_gpu_top` otherwise streams indefinitely.)
fn read_intel_gpu_top_once() -> Result<f64, String> {
  let mut child = Command::new("intel_gpu_top")
    .args(["-J", "-s", "1000"])
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::null())
    .spawn()
    .map_err(|e| format!("Failed to run intel_gpu_top: {e}"))?;

  let stdout = match child.stdout.take() {
    Some(stdout) => stdout,
    None => {
      let _ = child.kill();
      let _ = child.wait();
      return Err("intel_gpu_top stdout was not piped".to_string());
    }
  };

  let (tx, rx) = mpsc::channel();
  let reader = std::thread::spawn(move || {
    let mut parser = IntelGpuTopParser::default();
    let mut lines = BufReader::new(stdout).lines();
    while let Some(Ok(line)) = lines.next() {
      if let Some(usage) = parser.feed_line(&line) {
        let _ = tx.send(usage);
        break;
      }
    }
  });

  let result = match rx.recv_timeout(INTEL_GPU_TOP_TIMEOUT) {
    Ok(usage) => Ok(usage),
    Err(mpsc::RecvTimeoutError::Timeout) => {
      Err("Timed out waiting for intel_gpu_top output".to_string())
    }
    Err(mpsc::RecvTimeoutError::Disconnected) => {
      Err("Could not parse intel_gpu_top output".to_string())
    }
  };

  let _ = child.kill();
  let _ = child.wait();
  let _ = reader.join();
  result
}

fn parse_drm_card_id(name: &str) -> Option<u8> {
  let suffix = name.strip_prefix("card")?;
  if suffix.is_empty() || !suffix.bytes().all(|b| b.is_ascii_digit()) {
    return None;
  }
  suffix.parse::<u8>().ok()
}

/// Enumerate all `card*` in `/sys/class/drm/` and return card IDs
pub fn get_all_card_ids() -> Vec<u8> {
  use std::path::Path;

  let path = Path::new("/sys/class/drm");
  let mut ids = vec![];

  if let Ok(entries) = fs::read_dir(path) {
    for entry in entries.flatten() {
      if let Some(name) = entry.file_name().to_str()
        && let Some(id) = parse_drm_card_id(name)
      {
        ids.push(id);
      }
    }
  }

  ids.sort();
  ids
}

pub fn read_vram_total_bytes(card_id: u8) -> Option<u64> {
  let path = format!("/sys/class/drm/card{card_id}/device/mem_info_vram_total");
  fs::read_to_string(path).ok()?.trim().parse::<u64>().ok()
}

pub fn detect_gpu_vendor(card_id: u8) -> GpuVendor {
  let path = format!("/sys/class/drm/card{card_id}/device/vendor");

  match fs::read_to_string(&path) {
    Ok(vendor_id) => match vendor_id.trim() {
      "0x10de" => GpuVendor::Nvidia, // NVIDIA
      "0x1002" => GpuVendor::Amd,    // AMD
      "0x8086" => GpuVendor::Intel,  // Intel
      _ => GpuVendor::Unknown,
    },
    Err(_) => GpuVendor::Unknown,
  }
}

/// Read a DRM card's full PCI address, including its domain, from its device link.
pub(crate) fn get_card_pci_address(card_id: u8) -> Option<String> {
  let link = fs::read_link(format!("/sys/class/drm/card{card_id}/device")).ok()?;
  parse_pci_address_from_device_link(link.to_str()?).map(str::to_ascii_lowercase)
}

/// Query the OS runtime state for a validated full PCI address.
pub(crate) fn pci_runtime_suspended(address: &str) -> bool {
  fs::read_to_string(format!(
    "/sys/bus/pci/devices/{address}/power/runtime_status"
  ))
  .is_ok_and(|status| runtime_suspended(&status))
}

fn runtime_suspended(status: &str) -> bool {
  matches!(status.trim(), "suspended" | "suspending")
}

pub(crate) fn parse_pci_address_from_device_link(symlink_target: &str) -> Option<&str> {
  let segment = symlink_target.rsplit('/').next()?;
  let (domain, bdf) = segment.split_once(':')?;
  let (bus, devfn) = bdf.split_once(':')?;
  let (device, function) = devfn.split_once('.')?;
  if !(4..=8).contains(&domain.len())
    || bus.len() != 2
    || device.len() != 2
    || function.len() != 1
    || ![domain, bus, device, function]
      .iter()
      .all(|field| field.bytes().all(|byte| byte.is_ascii_hexdigit()))
    || u8::from_str_radix(device, 16).ok()? > 31
    || u8::from_str_radix(function, 16).ok()? > 7
  {
    return None;
  }

  Some(segment)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn runtime_status_only_skips_confirmed_suspend_states() {
    for status in ["suspended\n", "suspending"] {
      assert!(runtime_suspended(status));
    }
    for status in ["active", "resuming", "unsupported", "error", ""] {
      assert!(!runtime_suspended(status));
    }
  }

  #[test]
  fn parse_bdf_standard_pci_address() {
    assert_eq!(
      parse_pci_address_from_device_link("../../0000:03:00.0"),
      Some("0000:03:00.0")
    );
  }

  #[test]
  fn parse_bdf_different_domain() {
    assert_eq!(
      parse_pci_address_from_device_link("../../0001:0a:00.0"),
      Some("0001:0a:00.0")
    );
  }

  #[test]
  fn parse_bdf_non_zero_function() {
    assert_eq!(
      parse_pci_address_from_device_link("../../0000:06:00.1"),
      Some("0000:06:00.1")
    );
  }

  #[test]
  fn parse_bdf_absolute_path() {
    assert_eq!(
      parse_pci_address_from_device_link(
        "/sys/devices/pci0000:00/0000:00:08.1/0000:0a:00.0"
      ),
      Some("0000:0a:00.0")
    );
  }

  #[test]
  fn parse_bdf_empty_string() {
    assert!(parse_pci_address_from_device_link("").is_none());
  }

  #[test]
  fn parse_bdf_invalid_format() {
    assert!(parse_pci_address_from_device_link("../../invalid").is_none());
  }

  #[test]
  fn vendor_lookup_keeps_domain_and_function_and_checks_slot_bounds() {
    assert_eq!(
      parse_pci_address_from_device_link("../../ffff:ff:1f.7"),
      Some("ffff:ff:1f.7")
    );
    assert_eq!(
      parse_pci_address_from_device_link("../../0001:03:00.1"),
      Some("0001:03:00.1")
    );
    for link in [
      "../../0000:01:20.0",
      "../../0000:01:00.8",
      "../../0000:gg:00.0",
      "../../01:00.0",
      "../../+000:01:00.0",
      "../../000000000:01:00.0",
      "../../0000:01:00.00",
      "../../0000:01:00.0:other",
    ] {
      assert_eq!(parse_pci_address_from_device_link(link), None, "{link}");
    }
  }

  #[test]
  fn parse_intel_gpu_top_extracts_render_busy_ratio() {
    let mut flat = IntelGpuTopParser::default();
    assert_eq!(flat.feed_line(r#"  "blitter busy": 10.0,"#), None);
    let ratio = flat
      .feed_line(r#"  "render busy": 42.5,"#)
      .expect("flat render busy line should parse");
    assert!((ratio - 0.425).abs() < 1e-9);

    let nested_json = r#"{
  "engines": {
    "Blitter/0": {
      "busy": 88.0,
      "sema": 0.0,
      "wait": 0.0,
      "unit": "%"
    },
    "Video/0": {
      "busy": 55.0,
      "unit": "%"
    },
    "Render/3D/0": {
      "busy": 12.5,
      "sema": 0.0,
      "wait": 0.0,
      "unit": "%"
    }
  }
}"#;
    let mut nested = IntelGpuTopParser::default();
    let parsed = nested_json.lines().find_map(|line| nested.feed_line(line));
    let nested_ratio = parsed.expect("nested Render/3D busy should parse");
    assert!((nested_ratio - 0.125).abs() < 1e-9);
  }

  #[test]
  fn parse_drm_card_id_matches_only_numeric_card_names() {
    assert_eq!(parse_drm_card_id("card0"), Some(0));
    assert_eq!(parse_drm_card_id("card12"), Some(12));
    assert_eq!(parse_drm_card_id("card0-DP-1"), None);
    assert_eq!(parse_drm_card_id("card"), None);
    assert_eq!(parse_drm_card_id("renderD128"), None);
  }
}
