use std::time::Duration;

use chrono::NaiveTime;
use gpui::TestAppContext;

use super::*;

const SPECS: &str = "\
CPU
Name: AMD Ryzen 7 9700X 8-Core Processor
Vendor: AMD
Core Count: 8
Thread Count: 16
Default Clock Speed: 3800 MHz

GPU
Name: NVIDIA GeForce RTX 5070
Vendor: NVIDIA
Memory Size (Shared): 16253 MB
Memory Size (Dedicated): 12288 MB

GPU
Name: AMD Radeon Graphics
Vendor: AMD
Memory Size (Shared): 16253 MB
Memory Size (Dedicated): 512 MB

Memory
Memory Type: DDR5
Total Memory: 32.0 GB
Memory Count: 2/4
Memory Clock: 6000 MHz

Storage
C:\\ (564 / 953 GB, 388 GB free), NTFS, SSD
D:\\ (1648 / 1863 GB, 215 GB free), NTFS, SSD

Storage Health
Example SSD 2TB (NVMe): Warning, Recorded TODAY, Temp (recorded): 41°C, Wear: 83%, Spare: 100%, \
Power-on: 6312 h, Unsafe shutdowns: 14, Storage Wear is high (83%)

Motherboard
Manufacturer: Example Boards
Product: B850 DEMO
Version: 1.0
BIOS Vendor: Example BIOS
BIOS Version: 2.10
BIOS Release Date: 2026-09-01

Platform
Operating system: Windows 11 Pro
Version: 11 (26200)
Architecture: x86_64

Network: 2.5GbE Controller
Link speed: 2.5 Gb/s";

/// What is copied only when the user asks for it.
const IDENTIFIERS: [&str; 8] = [
  "Serial Number: DEMO-0000",
  "Network: 2.5GbE Controller 192.0.2.10",
  "MAC Address: 02:00:00:00:00:01",
  "Subnet Mask: 255.255.255.0",
  "Gateway: 192.0.2.1",
  "IPv6: 2001:db8::10",
  "fe80::10",
  "IPv6 Gateway: 2001:db8::1",
];

/// What the clipboard has, once the button no longer says so.
fn clipboard(app: &mut Interface) -> String {
  let item = app.window.read_from_clipboard();
  let text = item.and_then(|item| item.text());
  app.get("Button", "Copied");
  app.window.executor().advance_clock(Duration::from_secs(3));
  app.settle();
  text.unwrap()
}

fn copied(app: &mut Interface) -> String {
  app.activate("Button", "Copy specs");
  clipboard(app)
}

#[gpui::test]
fn identifiers_are_copied_only_when_asked_for(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  app.press("secondary-2");
  let has_none = |text: String| {
    for identifier in ["DEMO-0000", "192.0.2", "02:00:00", "2001:db8", "fe80"] {
      assert!(!text.contains(identifier), "{identifier}");
    }
  };
  has_none(copied(&mut app));
  app.activate("Button", "Copy options");
  app.get("MenuItem", "Copy with serial number and addresses");
  app.press("down enter");
  let text = clipboard(&mut app);
  for line in IDENTIFIERS {
    assert!(text.lines().any(|copied| copied == line), "{line}");
  }
  // It was asked for one copy, not for the next ones.
  has_none(copied(&mut app));
}

#[gpui::test]
fn the_compatibility_report_opens_from_the_facts_it_is_about(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  app.press("secondary-2");
  app.activate("Button", "Hardware Compatibility Report");
  app.get("Button", "Save Markdown…");
  assert_eq!(app.find("Button", "Copy specs"), None);
  app.activate("Button", "Back");
  app.get("Button", "Copy specs");

  app.activate("Button", "Hardware Compatibility Report");
  app.press("secondary-1");
  app.press("secondary-2");
  assert_eq!(app.find("Button", "Save Markdown…"), None);
  app.get("Button", "Copy specs");
}

#[gpui::test]
fn the_memory_modules_are_read_when_asked_for(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  app.press("secondary-2");
  let button = app.find("Button", "Refresh memory details");
  // Only Linux reads the temperature of a module.
  assert_eq!(button.is_some(), cfg!(target_os = "linux"));
  if button.is_none() {
    return;
  }
  app.activate("Button", "Refresh memory details");
  let text = copied(&mut app);
  let line = "DIMM temperature at last read: 41°C (DIMM_A2)";
  assert!(text.lines().any(|copied| copied == line));
}

#[gpui::test]
fn drives_are_looked_for_again_and_their_health_is_read(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  app.press("secondary-2");
  let backend = app.window.read(Backend::get);
  let reads = |read: &str| {
    let reads = backend.reads.lock().unwrap();
    reads.iter().filter(|name| name.contains(read)).count()
  };
  let (health, volumes) = (reads("storage_health"), reads("machine::storage()"));
  assert_eq!(reads("refresh_drives"), 0);
  app.activate("Button", "Re-detect storage devices");
  assert_eq!(reads("refresh_drives"), 1);
  assert_eq!(reads("storage_health"), health + 1);
  assert_eq!(reads("machine::storage()"), volumes + 1);
  assert!(app.get("Button", "Re-detect storage devices").is_enabled());
}

/// A search can end before anyone sees that it began.
#[gpui::test]
fn the_end_of_a_search_for_drives_is_shown_and_announced(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  app.press("secondary-2");
  let outcomes = |app: &mut Interface| {
    let names = app.names("Status").into_iter();
    names.filter(|name| !name.is_empty()).collect::<Vec<_>>()
  };
  assert!(outcomes(&mut app).is_empty());
  app.activate("Button", "Re-detect storage devices");
  let found = outcomes(&mut app);
  assert_eq!(found.len(), 1);
  let time = found[0].strip_prefix("2 drives found (").unwrap();
  let time = time.strip_suffix(')').unwrap();
  // With seconds, or a second search would change nothing on the screen.
  assert!(
    NaiveTime::parse_from_str(time, "%H:%M:%S").is_ok(),
    "{time}"
  );
}

#[gpui::test]
fn the_specs_are_copied_and_the_button_says_so_for_a_moment(cx: &mut TestAppContext) {
  let mut app = Interface::open(cx);
  app.press("secondary-2");
  app.activate("Button", "Copy specs");
  let copied = app
    .window
    .read_from_clipboard()
    .and_then(|item| item.text());
  // The day of the record, and the temperature a drive has now.
  let today = crate::clock::local_now().format("%Y-%m-%d").to_string();
  let copied = copied.unwrap().replace(&today, "TODAY");
  let is_live = |line: &&str| line.contains(", Temp: ");
  assert_eq!(copied.lines().filter(is_live).count(), 1);
  let lines: Vec<_> = copied.lines().filter(|line| !is_live(line)).collect();
  // Only Windows reports a base clock.
  let is_expected =
    |line: &&str| cfg!(windows) || !line.starts_with("Default Clock Speed");
  // Only there is the first size a part of the system memory.
  let specs = if cfg!(windows) {
    SPECS.to_owned()
  } else {
    SPECS.replace("Memory Size (Shared)", "Memory Size")
  };
  let expected: Vec<_> = specs.lines().filter(is_expected).collect();
  assert_eq!(lines, expected);
  app.get("Button", "Copied");
  app.window.executor().advance_clock(Duration::from_secs(3));
  app.settle();
  app.get("Button", "Copy specs");
}
