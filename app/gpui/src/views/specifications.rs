//! What this machine is made of: one flat page of facts, as in the existing app.

use chrono::{DateTime, Local};
use gpui::{
  Anchor, AnyElement, App, ClipboardItem, Context, DismissEvent, Div, Entity, FontWeight,
  Hsla, IntoElement, ParentElement, Render, Role, SharedString, Styled, Task, Window,
  div, prelude::*, px, relative,
};
use gpui_component::{
  Disableable, button::Button, scroll::ScrollableElement, tooltip::Tooltip,
};
use hardviz_core::{
  models::hardware::{
    DimmTemperature, GraphicInfo, LiveStorageHealth, NetworkInfo, SmartHealthStatus,
    StorageHealthRecord, StorageHealthStatus, StorageInfo, StorageWarningLevel,
  },
  storage_health::{StorageWarningReason, worst_level},
};
use hardviz_product_analytics::{Capability, ProductEvent};

use super::{
  drive_check, drive_warning::warning_text, network::link_speed,
  settings::report::ReportPage,
};
use crate::{
  appearance::theme::{Palette, color, metric},
  backend::{Backend, StorageHealth},
  monitoring::live::{Inventory, Live, Loadable, memory_type},
  saved::{
    settings::{Load, Settings, TemperatureUnit},
    view_state::ViewState,
  },
  text::{
    format,
    i18n::{Text, language, message, t},
  },
  ui::{
    icon::{Icon, icon},
    label::{heading_label, label, named},
    layout::{columns, content_width},
    parts::{
      announced_note, choice_menu, failure_note, load_failure, note, numeric, pill,
      screen_title, skeleton,
    },
  },
};

/// A Storage Health Record older than this no longer describes the drive.
const STALE_AFTER_DAYS: i64 = 2;
/// Narrowest column of facts.
const FACT_WIDTH: f32 = 400.;
const COPIED_FOR: std::time::Duration = std::time::Duration::from_secs(2);

type Fact = (Text, String);

pub struct Specifications {
  live: Entity<Live>,
  inventory: Entity<Inventory>,
  usage_sources: Vec<(String, Option<String>)>,
  copied: Option<Task<()>>,
  /// How many times in a row.
  failed_copies: usize,
  /// The compatibility report, which takes the place of the screen.
  report: Option<Entity<ReportPage>>,
}

/// Returns whether the clipboard has the text now. GPUI does not report a failure,
/// such as another app that keeps the clipboard of Windows open. Linux gives back
/// what this app holds itself, or on Wayland an older text, so it proves nothing.
fn write_to_clipboard(text: String, cx: &App) -> bool {
  cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
  if cfg!(target_os = "linux") {
    return true;
  }
  let held = cx.read_from_clipboard().and_then(|item| item.text());
  held.is_some_and(|held| is_same_text(&held, &text))
}

/// Windows can change the line ends.
fn is_same_text(held: &str, text: &str) -> bool {
  held.lines().eq(text.lines())
}

impl Specifications {
  pub fn new(
    live: &Entity<Live>,
    inventory: Entity<Inventory>,
    cx: &mut Context<Self>,
  ) -> Self {
    cx.observe(live, |this, live, cx| {
      let sources = live.read(cx).usage_sources();
      // The readings change every second, and none of them is on this screen.
      if this.usage_sources != sources {
        this.usage_sources = sources;
        cx.notify();
      }
    })
    .detach();
    cx.observe(&inventory, |_, _, cx| cx.notify()).detach();
    Self {
      live: live.clone(),
      inventory,
      usage_sources: live.read(cx).usage_sources(),
      copied: None,
      failed_copies: 0,
      report: None,
    }
  }

  pub fn show_report(&mut self, cx: &mut Context<Self>) {
    let page = ReportPage::new(&self.live, &self.inventory, cx);
    let page = cx.new(|_| page);
    cx.subscribe(&page, |this, _, _: &DismissEvent, cx| {
      this.report = None;
      cx.notify();
    })
    .detach();
    self.report = Some(page);
    cx.notify();
  }

  /// The screen opens on its own page again after another one was shown.
  pub fn leave(&mut self) {
    self.report = None;
  }

  fn copy(&mut self, with_identifiers: bool, cx: &mut Context<Self>) {
    let copied = Capability::HardwareReportExported;
    Backend::get(cx).record(ProductEvent::Capability(copied));
    let inventory = self.inventory.read(cx);
    let text = report(inventory, &self.usage_sources, with_identifiers, cx);
    if write_to_clipboard(text, cx) {
      self.failed_copies = 0;
    } else {
      self.failed_copies += 1;
      self.copied = None;
      cx.notify();
      return;
    }
    self.copied = Some(cx.spawn(async move |this, cx| {
      cx.background_executor().timer(COPIED_FOR).await;
      let _ = this.update(cx, |this, cx| {
        this.copied = None;
        cx.notify();
      });
    }));
    cx.notify();
  }

  /// Rows of one section, or what stands in for them.
  fn body<T>(
    &self,
    id: &'static str,
    part: &Loadable<T>,
    failed: Text,
    show: impl FnOnce(&T) -> AnyElement,
    cx: &App,
  ) -> AnyElement {
    match part {
      Loadable::Loading => skeleton(80.),
      Loadable::Ready(value) => show(value),
      Loadable::Failed => {
        let inventory = self.inventory.clone();
        load_failure(
          id,
          failed,
          move |_, _, cx| inventory.update(cx, |inventory, cx| inventory.refresh(cx)),
          cx,
        )
        .into_any_element()
      }
    }
  }
}

fn cpu_facts(inventory: &Inventory) -> Vec<Fact> {
  let Some(cpu) = inventory.cpu.ready() else {
    return Vec::new();
  };
  let mut facts = vec![
    (Text::Name, cpu.info.name.clone()),
    (Text::Vendor, cpu.info.vendor.clone()),
    (Text::CoreCount, cpu.info.core_count.to_string()),
    (Text::ThreadCount, cpu.threads.to_string()),
  ];
  if cpu.base_clock().is_some() {
    facts.push((
      Text::ClockSpeed,
      format!("{} {}", cpu.info.clock, cpu.info.clock_unit),
    ));
  }
  facts
}

fn gpu_facts(
  inventory: &Inventory,
  sources: &[(String, Option<String>)],
  cx: &App,
) -> Vec<Vec<Fact>> {
  let shows_source = ViewState::get(cx).gpu_source;
  let gpus = inventory
    .gpus
    .ready()
    .map(Vec::as_slice)
    .unwrap_or_default();
  gpus
    .iter()
    .map(|gpu| {
      let mut facts = vec![
        (Text::Name, gpu.name.clone()),
        (Text::Vendor, gpu.vendor_name.clone()),
      ];
      facts.extend(gpu_capacity(gpu, cfg!(windows)));
      if shows_source {
        let source = usage_source(&gpu.name, gpus, sources).unwrap_or("—");
        facts.push((Text::GpuUsageSource, source.to_owned()));
      }
      facts
    })
    .collect()
}

/// The memory of a card and, on a Mac, its cores. What Windows gives first is a
/// part of the system memory, which is the same for every card.
fn gpu_capacity(gpu: &GraphicInfo, is_windows: bool) -> Vec<Fact> {
  let size = if is_windows {
    Text::MemoryShared
  } else {
    Text::MemorySize
  };
  [
    (size, Some(&gpu.memory_size)),
    (Text::MemoryDedicated, Some(&gpu.memory_size_dedicated)),
    (Text::CoreCount, gpu.core_count.as_ref()),
  ]
  .into_iter()
  // Core says "N/A" for a size that it could not read.
  .filter_map(|(label, value)| Some((label, value.filter(|value| *value != "N/A")?)))
  .map(|(label, value)| (label, value.clone()))
  .collect()
}

/// `None` when it reports no usage, or when cards that cannot be told apart differ.
fn usage_source<'a>(
  name: &str,
  gpus: &[GraphicInfo],
  sources: &'a [(String, Option<String>)],
) -> Option<&'a str> {
  let mut same = sources.iter().filter(|(live, _)| live == name).peekable();
  if same.peek().is_some() {
    let (_, first) = same.next()?;
    return first
      .as_deref()
      .filter(|_| same.all(|(_, source)| source == first));
  }
  // Core has two names for an Intel GPU on Linux. As many left on both sides are
  // the same cards.
  let mut unmatched = sources
    .iter()
    .filter(|(live, _)| gpus.iter().all(|gpu| gpu.name != *live));
  let is_known = |gpu: &&GraphicInfo| sources.iter().any(|(live, _)| *live == gpu.name);
  let is_same_count =
    unmatched.clone().count() == gpus.iter().filter(|gpu| !is_known(gpu)).count();
  let (_, first) = unmatched.next()?;
  first
    .as_deref()
    .filter(|_| is_same_count && unmatched.all(|(_, source)| source == first))
}

fn memory_facts(inventory: &Inventory, unit: TemperatureUnit) -> Vec<Fact> {
  let Some(memory) = inventory.memory.ready() else {
    return Vec::new();
  };
  let mut facts = Vec::new();
  if let Some(kind) = memory_type(memory) {
    facts.push((Text::MemoryType, kind));
  }
  facts.push((Text::TotalMemory, memory.size.clone()));
  if memory.total_slots > 0 {
    facts.push((
      Text::MemoryCount,
      format!("{}/{}", memory.memory_count, memory.total_slots),
    ));
  }
  if memory.clock > 0 {
    facts.push((
      Text::MemoryClock,
      format!("{} {}", memory.clock, memory.clock_unit),
    ));
  }
  if let Loadable::Ready(Some(DimmTemperature::Available {
    locator,
    temperature_celsius,
  })) = &inventory.memory_details
  {
    let celsius = format::temperature(Some(*temperature_celsius), unit);
    facts.push((Text::DimmTemperature, format!("{celsius} ({locator})")));
  }
  facts
}

/// What a button for the memory modules says. `None` when there is no more to read.
/// On Linux the temperature of a module can only be read together with the rest.
fn memory_button(inventory: &Inventory, is_linux: bool, is_macos: bool) -> Option<Text> {
  let memory = inventory.memory.ready()?;
  if is_macos {
    None
  } else if !memory.is_detailed {
    Some(Text::LoadMemoryDetails)
  } else {
    let has_none = matches!(
      inventory.memory_details,
      Loadable::Ready(Some(DimmTemperature::Unsupported))
    );
    (is_linux && !has_none).then_some(Text::RefreshMemoryDetails)
  }
}

fn memory_details(inventory: &Entity<Inventory>, cx: &App) -> Option<Div> {
  let state = inventory.read(cx);
  let is_linux = cfg!(target_os = "linux");
  let label = memory_button(state, is_linux, cfg!(target_os = "macos"))?;
  let details = &state.memory_details;
  let is_running = matches!(details, Loadable::Loading);
  let inventory = inventory.clone();
  let problem = match details {
    Loadable::Failed => Some((Text::MemoryDetailsFailed, Palette::get(cx).danger)),
    Loadable::Ready(Some(DimmTemperature::Unavailable)) => Some((
      Text::DimmTemperatureUnavailable,
      Palette::get(cx).muted_foreground,
    )),
    Loadable::Loading | Loadable::Ready(_) => None,
  };
  Some(
    div()
      .flex()
      .flex_wrap()
      .items_center()
      .gap_3()
      .pt_3()
      .child(
        Button::new("memory-details")
          .outline()
          .label(t(cx, label))
          .disabled(is_running)
          .loading(is_running)
          .on_click(move |_, _, cx| {
            inventory.update(cx, |inventory, cx| inventory.read_memory_details(cx));
          }),
      )
      .children(problem.map(|(text, hue)| {
        announced_note("memory-details-outcome", t(cx, text), cx).text_color(hue)
      })),
  )
}

fn motherboard_facts(inventory: &Inventory) -> Vec<Fact> {
  let Some(board) = inventory.motherboard.ready() else {
    return Vec::new();
  };
  [
    (Text::Manufacturer, &board.manufacturer),
    (Text::Product, &board.product),
    (Text::Version, &board.version),
    (Text::SerialNumber, &board.serial_number),
    (Text::BiosVendor, &board.bios_vendor),
    (Text::BiosVersion, &board.bios_version),
    (Text::BiosReleaseDate, &board.bios_release_date),
  ]
  .into_iter()
  .filter(|(_, value)| !value.is_empty())
  .map(|(label, value)| (label, value.clone()))
  .collect()
}

fn platform_facts(inventory: &Inventory) -> Vec<Fact> {
  let Some(platform) = inventory.platform.ready() else {
    return Vec::new();
  };
  vec![
    (Text::OperatingSystem, platform.name.clone()),
    (Text::Version, platform.version.clone()),
    (Text::Architecture, platform.architecture.clone()),
  ]
}

fn network_facts(adapter: &NetworkInfo) -> Vec<Fact> {
  let ipv6: Vec<String> = adapter
    .ipv6
    .iter()
    .chain(&adapter.link_local_ipv6)
    .cloned()
    .collect();
  [
    (
      Text::MacAddress,
      adapter.mac_address.clone().unwrap_or_default(),
    ),
    (Text::SubnetMask, adapter.ip_subnet.join(", ")),
    (Text::Gateway, adapter.default_ipv4_gateway.join(", ")),
    (Text::Ipv6, ipv6.join("\n")),
    (Text::Ipv6Gateway, adapter.default_ipv6_gateway.join("\n")),
  ]
  .into_iter()
  .filter(|(_, value)| !value.is_empty())
  .collect()
}

fn used(volume: &StorageInfo) -> f32 {
  (volume.size - volume.free).max(0.)
}

fn free(volume: &StorageInfo, cx: &App) -> String {
  message::free_space(cx, format!("{:.0} {}", volume.free, volume.free_unit))
}

fn volume_line(volume: &StorageInfo, cx: &App) -> String {
  format!(
    "{} ({:.0} / {:.0} {}, {}), {}, {}",
    volume.name,
    used(volume),
    volume.size,
    volume.size_unit,
    free(volume, cx),
    volume.file_system,
    volume.storage_type
  )
}

/// Everything on the page as plain text, one block per section. What identifies the
/// machine or its network is left out unless `with_identifiers`, as the text is
/// often posted in public.
fn report(
  inventory: &Inventory,
  sources: &[(String, Option<String>)],
  with_identifiers: bool,
  cx: &App,
) -> String {
  let block = |title: &str, facts: &[Fact]| {
    let lines = facts
      .iter()
      .map(|(label, value)| format!("{}: {value}", t(cx, *label)));
    std::iter::once(title.to_owned())
      .chain(lines)
      .collect::<Vec<_>>()
      .join("\n")
  };
  let mut blocks = vec![block("CPU", &cpu_facts(inventory))];
  let gpus = gpu_facts(inventory, sources, cx);
  blocks.extend(gpus.iter().map(|facts| block("GPU", facts)));
  let unit = Settings::get(cx).values().temperature_unit;
  blocks.push(block(t(cx, Text::Memory), &memory_facts(inventory, unit)));
  if let Some(volumes) = inventory.storage.ready() {
    let lines = volumes.iter().map(|volume| volume_line(volume, cx));
    let lines = lines.collect::<Vec<_>>();
    blocks.push(format!("{}\n{}", t(cx, Text::Storage), lines.join("\n")));
  }
  if let Some(health) = inventory.storage_health.ready() {
    let drives = current_drives(health, cx);
    let unread = drive_check::unread(health);
    let unread = unread
      .iter()
      .map(|name| format!("{name}: {}", t(cx, Text::DriveNotRead)));
    let lines = drives
      .iter()
      .map(|drive| drive.text(cx))
      .chain(unread)
      .collect::<Vec<_>>();
    blocks.push(format!(
      "{}\n{}",
      t(cx, Text::StorageHealth),
      lines.join("\n")
    ));
  }
  let mut board = motherboard_facts(inventory);
  board.retain(|(label, _)| with_identifiers || *label != Text::SerialNumber);
  blocks.push(block(t(cx, Text::Motherboard), &board));
  blocks.push(block(t(cx, Text::Platform), &platform_facts(inventory)));
  for adapter in inventory.network.ready().into_iter().flatten() {
    let name = adapter.description.as_deref().unwrap_or_default();
    let name = match with_identifiers {
      true => name.to_owned(),
      false => without_address(name),
    };
    let mut title = format!("{}: {name}", t(cx, Text::Network));
    let mut facts = vec![(Text::LinkSpeed, link_speed(adapter, cx))];
    if with_identifiers {
      title = format!("{title} {}", adapter.ipv4.join(", "));
      facts.extend(network_facts(adapter));
    }
    blocks.push(block(&title, &facts));
  }
  // A section whose read failed or has not finished has only its title.
  blocks.retain(|block| block.lines().nth(1).is_some());
  blocks.join("\n\n")
}

/// The name of an adapter without the MAC address that Linux puts at the end of
/// some of them, such as `enx001122334455` for a USB adapter. It is found by its
/// form, because it can differ from the address the adapter uses now.
fn without_address(name: &str) -> String {
  let start = name.len().saturating_sub(12);
  match name.split_at_checked(start) {
    Some((kind, address))
      if address.len() == 12 && address.bytes().all(|byte| byte.is_ascii_hexdigit()) =>
    {
      format!("{kind}…")
    }
    _ => name.to_owned(),
  }
}

fn section(symbol: Icon, hue: Hsla, title: impl Into<SharedString>, cx: &App) -> Div {
  div()
    .flex()
    .flex_col()
    .flex_none()
    .gap_2()
    .py_5()
    .border_b_1()
    .border_color(Palette::get(cx).muted_foreground.opacity(0.25))
    .child(
      div()
        .flex()
        .items_center()
        .gap(px(10.))
        .child(icon(symbol, px(22.), hue))
        .child(
          div()
            .text_size(px(16.))
            .font_weight(FontWeight::BOLD)
            .child(heading_label(title, 2)),
        ),
    )
}

/// Label on the left, value on the right, in as many columns as fit.
fn facts(facts: Vec<Fact>, columns: u16, cx: &App) -> Div {
  let palette = Palette::get(cx);
  div()
    .grid()
    .grid_cols(columns)
    .gap_x(px(48.))
    .children(facts.into_iter().map(|(name, value)| {
      div()
        .flex()
        .justify_between()
        .gap_4()
        .py(px(6.))
        .border_b_1()
        .border_color(palette.muted_foreground.opacity(0.15))
        .text_size(px(14.))
        .child(
          div()
            .flex_none()
            .text_color(palette.muted_foreground)
            .child(label(t(cx, name))),
        )
        .child(numeric(value).min_w_0().text_right())
    }))
}

pub(super) fn health_look(status: StorageHealthStatus) -> (Icon, u32, Text) {
  match status {
    StorageHealthStatus::Good => (Icon::Good, metric::GOOD, Text::HealthGood),
    StorageHealthStatus::Warning => (Icon::Warning, metric::WARNING, Text::HealthWarning),
    StorageHealthStatus::Critical => {
      (Icon::Critical, metric::CRITICAL, Text::HealthCritical)
    }
    StorageHealthStatus::Unknown => (Icon::Unknown, metric::UNKNOWN, Text::HealthUnknown),
  }
}

fn record_date(date: &str) -> Option<chrono::NaiveDate> {
  chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d").ok()
}

fn is_stale(date: &str, today: chrono::NaiveDate) -> bool {
  // A date that cannot be read is not evidence of a recent record.
  record_date(date).is_none_or(|date| (today - date).num_days() > STALE_AFTER_DAYS)
}

/// What the page says about one drive, on screen and in the copied text.
#[derive(Debug, PartialEq)]
struct Drive {
  name: String,
  protocol: Option<&'static str>,
  status: StorageHealthStatus,
  date: String,
  is_stale: bool,
  facts: Vec<Fact>,
  /// When the temperature was read, in UTC.
  temperature_read: Option<String>,
  /// As they are stored.
  warnings: Vec<String>,
  /// The last check could not read the drive: what is shown is from an earlier one.
  is_unread: bool,
}

fn drives(
  health: &StorageHealth,
  today: chrono::NaiveDate,
  unit: TemperatureUnit,
) -> Vec<Drive> {
  health
    .records
    .iter()
    .map(|record| {
      let live = health
        .live
        .iter()
        .find(|live| live.device_id == record.device_id);
      let is_unread =
        live.is_none() && drive_check::was_missed(health, &record.device_id);
      Drive {
        is_unread,
        ..drive(record, live, is_stale(&record.date, today), unit)
      }
    })
    .collect()
}

/// How a drive is connected. Each source writes it differently.
fn protocol_label(protocol: &str) -> Option<&'static str> {
  let protocol = protocol.trim().to_ascii_lowercase();
  // The type "sat" of smartctl, which can have options, as in "sat,12".
  let kind = protocol.split(',').next().unwrap_or_default();
  match kind {
    "sat" => return Some("SATA"),
    "ata" => return Some("ATA"),
    _ => {}
  }
  let known = [
    ("nvme", "NVMe"),
    ("sata", "SATA"),
    ("scsi", "SCSI"),
    ("usb", "USB"),
    ("raid", "RAID"),
    ("mmc", "eMMC"),
  ];
  let mut known = known.iter();
  known
    .find(|(part, _)| protocol.contains(part))
    .map(|(_, label)| *label)
}

/// The state of a drive and its reasons. What was read just now, its temperature and
/// SMART status, takes the place of what the record says about them: a drive that is
/// hot now is not good, and one that has cooled down is no longer warned about.
fn state_now(
  record: &StorageHealthRecord,
  live: Option<&LiveStorageHealth>,
  is_stale: bool,
) -> (StorageHealthStatus, Vec<String>) {
  let recorded: &[String] = if is_stale {
    &[]
  } else {
    &record.warning_reasons
  };
  let Some(live) = live else {
    return if is_stale {
      (StorageHealthStatus::Unknown, Vec::new())
    } else {
      (record.health_status.clone(), recorded.to_vec())
    };
  };

  let mut reasons = Vec::new();
  // Of a later version. They cannot be weighed, so the recorded level stays.
  let mut others = Vec::new();
  for text in recorded {
    match text.parse::<StorageWarningReason>() {
      Ok(reason) => reasons.push(reason),
      Err(_) => others.push(text.clone()),
    }
  }
  if let Some(celsius) = live.temperature_celsius {
    reasons.retain(|reason| !reason.is_temperature());
    reasons.extend(StorageWarningReason::of_temperature(celsius));
  }
  let smart = &live.smart_health_status;
  let is_smart_known = *smart != SmartHealthStatus::Unknown;
  if is_smart_known {
    reasons.retain(|reason| *reason != StorageWarningReason::SmartFailed);
  }
  if *smart == SmartHealthStatus::Failed {
    reasons.insert(0, StorageWarningReason::SmartFailed);
  }

  let base = if is_stale {
    StorageWarningLevel::Unknown
  } else if !others.is_empty() || record.warning_level == StorageWarningLevel::None {
    record.warning_level.clone()
  } else if is_smart_known {
    StorageWarningLevel::None
  } else {
    // The record does not tell an unknown SMART status behind a warning.
    StorageWarningLevel::Unknown
  };
  let level = worst_level(base, reasons.iter().copied());
  let texts = reasons.iter().map(ToString::to_string).chain(others);
  (level.into(), texts.collect())
}

fn drive(
  record: &StorageHealthRecord,
  live: Option<&LiveStorageHealth>,
  is_stale: bool,
  unit: TemperatureUnit,
) -> Drive {
  let mut facts = Vec::new();
  // A daily value must not pass for a current one.
  let recorded = record.temperature_celsius.filter(|_| !is_stale);
  let temperature = live
    .and_then(|live| Some((live.temperature_celsius?, &live.collected_at)))
    .map(|(celsius, read)| (Text::Temperature, celsius, read))
    .or(
      recorded.map(|celsius| (Text::RecordedTemperature, celsius, &record.collected_at)),
    );
  if let Some((label, celsius, _)) = temperature {
    facts.push((label, format::temperature(Some(celsius), unit)));
  }
  if !is_stale {
    if let Some(wear) = record.percentage_used {
      facts.push((Text::Wear, format!("{wear:.0}%")));
    }
    if let Some(spare) = record.available_spare_percent {
      facts.push((Text::Spare, format!("{spare:.0}%")));
    }
    if let Some(hours) = record.power_on_hours {
      facts.push((Text::PowerOn, format!("{hours} h")));
    }
    // Counters are news only once they are above zero.
    for (label, count) in [
      (Text::MediaErrors, record.media_errors),
      (Text::ErrorLogEntries, record.error_log_entries),
      (Text::Reallocated, record.reallocated_sector_count),
      (Text::Pending, record.current_pending_sector_count),
      (Text::Uncorrectable, record.offline_uncorrectable_count),
      (Text::UnsafeShutdowns, record.unsafe_shutdown_count),
    ] {
      if let Some(count) = count.filter(|count| *count > 0) {
        facts.push((label, count.to_string()));
      }
    }
  }
  let (status, warnings) = state_now(record, live, is_stale);
  Drive {
    name: record.display_name.clone(),
    protocol: record.protocol.as_deref().and_then(protocol_label),
    status,
    date: record.date.clone(),
    is_stale,
    facts,
    temperature_read: temperature.map(|(_, _, read)| read.clone()),
    warnings,
    is_unread: false,
  }
}

impl Drive {
  /// When the record is from, such as "Recorded 12/29/2026".
  fn dated(&self, cx: &App) -> String {
    let label = if self.is_stale {
      Text::Stale
    } else {
      Text::RecordedOn
    };
    // A date that cannot be read is shown as it was recorded.
    let date = record_date(&self.date).map_or_else(
      || self.date.clone(),
      |date| date.format(language(cx).date_pattern()).to_string(),
    );
    format!("{} {date}", t(cx, label))
  }

  /// When a temperature was read. The other facts have only the day of the record.
  fn read_at(&self, label: Text, cx: &App) -> Option<String> {
    let say = match label {
      Text::Temperature => message::drive_read_live,
      Text::RecordedTemperature => message::drive_read_recorded,
      _ => return None,
    };
    let read = DateTime::parse_from_rfc3339(self.temperature_read.as_ref()?).ok()?;
    let pattern = format!("{} %H:%M", language(cx).date_pattern());
    let time = read.with_timezone(&Local).format(&pattern).to_string();
    Some(say(cx, time))
  }

  fn text(&self, cx: &App) -> String {
    let (_, _, status) = health_look(self.status.clone());
    let facts = self
      .facts
      .iter()
      .map(|(label, value)| format!("{}: {value}", t(cx, *label)));
    let line = [t(cx, status).to_owned(), self.dated(cx)]
      .into_iter()
      .chain(facts)
      .chain(self.warnings.iter().map(|text| warning_text(text, cx)))
      .chain(self.is_unread.then(|| t(cx, Text::DriveNotRead).to_owned()))
      .collect::<Vec<_>>()
      .join(", ");
    match self.protocol {
      Some(protocol) => format!("{} ({protocol}): {line}", self.name),
      None => format!("{}: {line}", self.name),
    }
  }
}

fn health(health: &StorageHealth, columns: u16, cx: &App) -> Div {
  let drives = current_drives(health, cx);
  let empty = drives
    .is_empty()
    .then(|| drive_check::no_records(&health.check));
  let cards = drives
    .iter()
    .enumerate()
    .map(|(index, drive)| drive_card(index, drive, cx));
  let unread = drive_check::unread(health);
  div()
    .flex()
    .flex_col()
    .gap_3()
    .children(empty.flatten().map(|text| note(t(cx, text), cx)))
    .child(
      div()
        .grid()
        .grid_cols(columns)
        .gap_3()
        .children(cards)
        .children(unread.iter().map(|name| drive_check::unread_card(name, cx))),
    )
    .children(drive_check::next_step(&health.check, cx))
}

fn current_drives(health: &StorageHealth, cx: &App) -> Vec<Drive> {
  let unit = Settings::get(cx).values().temperature_unit;
  drives(health, crate::clock::local_now().date_naive(), unit)
}

fn drive_card(index: usize, drive: &Drive, cx: &App) -> Div {
  let palette = Palette::get(cx);
  let (symbol, hue, label) = health_look(drive.status.clone());
  let dated = drive.dated(cx);
  div()
    .flex()
    .flex_col()
    .gap_2()
    .p_3()
    .rounded(px(12.))
    .bg(palette.card)
    .child(
      div()
        .flex()
        .items_center()
        .gap_2()
        .child(icon(symbol, px(18.), color(hue)))
        .child(
          div()
            .truncate()
            .text_size(px(14.))
            .font_weight(FontWeight::SEMIBOLD)
            .child(heading_label(drive.name.clone(), 3)),
        )
        .children(
          drive
            .protocol
            .map(|protocol| pill(protocol, cx).flex_none()),
        )
        .child(note(t(cx, label), cx).flex_none())
        .child(if drive.is_stale {
          pill(dated, cx)
        } else {
          note(dated, cx).ml_auto()
        }),
    )
    .child(
      div()
        .flex()
        .flex_wrap()
        .gap_2()
        .children(
          drive
            .facts
            .iter()
            .enumerate()
            .map(|(place, (label, value))| {
              let read = drive.read_at(*label, cx);
              let is_named = read.is_some();
              let tile = div()
                .id(SharedString::from(format!("drive-{index}-{place}")))
                .when_some(read, |tile, read| {
                  let label = format!("{}: {value}, {read}", t(cx, *label));
                  tile
                    .role(Role::Note)
                    .aria_label(label)
                    .tooltip(move |window, cx| {
                      Tooltip::new(read.clone()).build(window, cx)
                    })
                })
                .min_w(px(76.))
                .px_2()
                .py_1()
                .rounded(px(8.))
                .bg(palette.muted.opacity(0.5))
                .child(
                  note(t(cx, *label), cx)
                    .text_size(px(11.))
                    .line_height(px(14.)),
                )
                .child(
                  numeric(value.clone())
                    .text_size(px(13.))
                    .line_height(px(18.)),
                );
              if is_named {
                named(tile).into_any_element()
              } else {
                tile.into_any_element()
              }
            }),
        ),
    )
    .children(
      drive.warnings.iter().map(|warning| {
        note(warning_text(warning, cx), cx).text_color(palette.foreground)
      }),
    )
    .when(drive.is_unread, |card| {
      card.child(note(t(cx, Text::DriveNotRead), cx).text_color(palette.foreground))
    })
}

fn volumes(volumes: &[StorageInfo], columns: u16, cx: &App) -> Div {
  let palette = Palette::get(cx);
  div()
    .grid()
    .grid_cols(columns)
    .gap_x(px(48.))
    .children(volumes.iter().map(|volume| {
      let used = used(volume);
      let fraction = if volume.size > 0. {
        used / volume.size
      } else {
        0.
      };
      div()
        .flex()
        .flex_col()
        .gap_1p5()
        .py_2()
        .text_size(px(14.))
        .child(
          div()
            .flex()
            .items_center()
            .justify_between()
            .child(
              div()
                .flex()
                .items_center()
                .gap_2()
                // Japanese fonts draw the backslash of "C:\" as a yen sign.
                .child(label(volume.name.trim_end_matches('\\').to_owned()))
                .child(note(
                  format!("{} · {}", volume.storage_type, volume.file_system),
                  cx,
                )),
            )
            .child(
              div()
                .flex()
                .items_center()
                .gap_3()
                .child(note(free(volume, cx), cx))
                .child(numeric(format!(
                  "{used:.0} / {:.0} {}",
                  volume.size, volume.size_unit
                ))),
            ),
        )
        .child(
          div()
            .h(px(6.))
            .rounded_full()
            .overflow_hidden()
            .bg(palette.muted)
            .child(
              div()
                .h_full()
                .w(relative(fraction))
                .rounded_full()
                .bg(palette.storage),
            ),
        )
    }))
}

fn adapters(adapters: &[NetworkInfo], columns: u16, cx: &App) -> AnyElement {
  if adapters.is_empty() {
    return note(t(cx, Text::NetworkUnavailable), cx).into_any_element();
  }
  div()
    .flex()
    .flex_col()
    .gap_4()
    .children(adapters.iter().map(|adapter| {
      div()
        .flex()
        .flex_col()
        .child(
          div()
            .flex()
            .items_center()
            .gap_3()
            .text_size(px(14.))
            .font_weight(FontWeight::SEMIBOLD)
            .child(heading_label(
              adapter.description.clone().unwrap_or_default(),
              3,
            ))
            .children(adapter.ipv4.iter().map(|address| pill(address.clone(), cx))),
        )
        .child(facts(network_facts(adapter), columns, cx))
    }))
    .into_any_element()
}

impl Render for Specifications {
  fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
    if let Some(report) = &self.report {
      return report.clone().into_any_element();
    }
    let palette = Palette::get(cx);
    let columns = columns(content_width(window, cx), FACT_WIDTH);
    let copied = self.copied.is_some();
    let copy = Button::new("copy")
      .outline()
      .rounded_r(px(0.))
      .icon(gpui_component::Icon::default().path(if copied {
        Icon::Check.path()
      } else {
        Icon::Copy.path()
      }))
      .label(t(
        cx,
        if copied {
          Text::Copied
        } else {
          Text::CopySpecs
        },
      ))
      .on_click(cx.listener(|this, _, _, cx| this.copy(false, cx)));

    let report = Button::new("compatibility-report")
      .outline()
      .label(t(cx, Text::CompatibilityReport))
      .on_click(cx.listener(|this, _, _, cx| this.show_report(cx)));

    // Joined to the button, so that it is seen to be about the copy.
    let options = Button::new("copy-options")
      .outline()
      .accessibility_label(t(cx, Text::CopyOptions))
      .rounded_l(px(0.))
      .border_l_0();
    let this = cx.entity();
    let options = choice_menu(
      options,
      Anchor::TopRight,
      vec![(t(cx, Text::CopyWithIdentifiers).into(), false)],
      move |_, _, cx| this.update(cx, |this, cx| this.copy(true, cx)),
    );

    let inventory = self.inventory.read(cx);
    let failed = Text::InventoryFailed;
    let cpu = self.body(
      "retry-cpu",
      &inventory.cpu,
      failed,
      |_| facts(cpu_facts(inventory), columns, cx).into_any_element(),
      cx,
    );
    let gpus = self.body(
      "retry-gpu",
      &inventory.gpus,
      failed,
      |_| {
        let all = gpu_facts(inventory, &self.usage_sources, cx);
        div()
          .flex()
          .flex_col()
          .gap_4()
          .children(all.into_iter().map(|gpu| facts(gpu, columns, cx)))
          .into_any_element()
      },
      cx,
    );
    let memory = self.body(
      "retry-memory",
      &inventory.memory,
      failed,
      |_| {
        let unit = Settings::get(cx).values().temperature_unit;
        div()
          .child(facts(memory_facts(inventory, unit), columns, cx))
          .children(memory_details(&self.inventory, cx))
          .into_any_element()
      },
      cx,
    );
    let storage_health = self.body(
      "retry-storage-health",
      &inventory.storage_health,
      if Backend::get(cx).has_archive() {
        Text::StorageHealthFailed
      } else {
        Text::ArchiveUnavailable
      },
      |value| health(value, columns, cx).into_any_element(),
      cx,
    );
    let storage = self.body(
      "retry-storage",
      &inventory.storage,
      failed,
      |value| volumes(value, columns, cx).into_any_element(),
      cx,
    );
    let motherboard = self.body(
      "retry-motherboard",
      &inventory.motherboard,
      failed,
      |_| facts(motherboard_facts(inventory), columns, cx).into_any_element(),
      cx,
    );
    let platform = self.body(
      "retry-platform",
      &inventory.platform,
      failed,
      |_| facts(platform_facts(inventory), columns, cx).into_any_element(),
      cx,
    );
    let network = self.body(
      "retry-network",
      &inventory.network,
      Text::NetworkFailed,
      |value| adapters(value, columns, cx),
      cx,
    );

    div()
      .flex()
      .flex_col()
      .size_full()
      .px_8()
      .py_6()
      .child(
        div()
          .flex()
          .flex_none()
          .items_center()
          .justify_between()
          .child(screen_title(
            Icon::ComputerTower,
            Text::SystemSpecifications,
            cx,
          ))
          .child(
            div()
              .flex()
              .flex_wrap()
              .items_center()
              .justify_end()
              .gap_4()
              .child(div().flex().child(copy).child(options))
              .child(report),
          ),
      )
      .when(self.failed_copies > 0, |page| {
        let id = ("copy-failed", self.failed_copies);
        let failed = failure_note(id, t(cx, Text::CopyFailed), cx);
        page.child(failed.text_right())
      })
      .child(section(Icon::Cpu, Palette::get(cx).load(Load::Cpu), "CPU", cx).child(cpu))
      .child(
        section(
          Icon::GraphicsCard,
          Palette::get(cx).load(Load::Gpu),
          "GPU",
          cx,
        )
        .child(gpus),
      )
      .child(
        section(
          Icon::Memory,
          Palette::get(cx).load(Load::Memory),
          t(cx, Text::Memory),
          cx,
        )
        .child(memory),
      )
      .child(
        section(Icon::HardDrives, palette.storage, t(cx, Text::Storage), cx)
          .child(storage)
          .child(drive_check::heading(&self.inventory, cx))
          .child(storage_health),
      )
      .child(
        section(
          Icon::Circuitry,
          color(metric::MOTHERBOARD),
          t(cx, Text::Motherboard),
          cx,
        )
        .child(motherboard),
      )
      .child(
        section(
          Icon::Monitor,
          color(metric::PLATFORM),
          t(cx, Text::Platform),
          cx,
        )
        .child(platform),
      )
      .child(
        section(Icon::Wifi, color(metric::NETWORK), t(cx, Text::Network), cx)
          .child(network),
      )
      .overflow_y_scrollbar()
      .into_any_element()
  }
}

#[cfg(test)]
mod tests {
  use gpui::TestAppContext;

  use super::*;
  use crate::backend::demo;

  const CELSIUS: TemperatureUnit = TemperatureUnit::Celsius;

  #[test]
  fn a_record_goes_stale_after_two_days() {
    let today = chrono::NaiveDate::from_ymd_opt(2026, 12, 29).unwrap();
    assert!(!is_stale("2026-12-29", today));
    assert!(!is_stale("2026-12-27", today));
    assert!(is_stale("2026-12-26", today));
    assert!(is_stale("not a date", today));
  }

  fn named(name: &str) -> GraphicInfo {
    GraphicInfo {
      id: name.into(),
      name: name.into(),
      vendor_name: String::new(),
      clock: 0,
      memory_size: String::new(),
      memory_size_dedicated: String::new(),
      core_count: None,
    }
  }

  #[test]
  fn the_usage_source_belongs_to_the_card() {
    let source = |name: &str, gpus: &[&str], live: &[(&str, Option<&str>)]| {
      let gpus: Vec<_> = gpus.iter().map(|name| named(name)).collect();
      let live: Vec<_> = live
        .iter()
        .map(|(name, source)| ((*name).to_owned(), source.map(str::to_owned)))
        .collect();
      usage_source(name, &gpus, &live).map(str::to_owned)
    };
    let nvapi = Some("NVAPI".to_owned());
    assert_eq!(source("a", &["a"], &[("a", Some("NVAPI"))]), nvapi);
    assert_eq!(source("a", &["a"], &[("a", None)]), None);

    let twins = ["a", "a"];
    let equal = [("a", Some("NVAPI")), ("a", Some("NVAPI"))];
    assert_eq!(source("a", &twins, &equal), nvapi);
    let mixed = [("a", Some("ADL")), ("a", Some("PDH"))];
    assert_eq!(source("a", &twins, &mixed), None);
    assert_eq!(
      source("a", &twins, &[("a", Some("ADL")), ("a", None)]),
      None
    );

    let live = [("Intel GPU (card1)", Some("DRM")), ("a", Some("NVAPI"))];
    let intel = "Intel Integrated Graphics";
    assert_eq!(source(intel, &[intel, "a"], &live), Some("DRM".to_owned()));
    assert_eq!(source(intel, &[intel, "b"], &live), None);

    let pair = [
      "Intel Integrated Graphics (card0)",
      "Intel Integrated Graphics (card1)",
    ];
    let equal = [
      ("Intel GPU (card0)", Some("DRM")),
      ("Intel GPU (card1)", Some("DRM")),
    ];
    assert_eq!(source(pair[1], &pair, &equal), Some("DRM".to_owned()));
    assert_eq!(source(pair[1], &pair, &equal[..1]), None);
    let mixed = [equal[0], ("Intel GPU (card1)", None)];
    assert_eq!(source(pair[0], &pair, &mixed), None);
  }

  fn record() -> StorageHealthRecord {
    StorageHealthRecord {
      device_id: "a".into(),
      display_name: "Drive".into(),
      model: None,
      protocol: None,
      capacity_bytes: None,
      date: "2026-12-29".into(),
      health_status: StorageHealthStatus::Warning,
      warning_level: StorageWarningLevel::Warning,
      temperature_celsius: Some(41.),
      power_on_hours: None,
      percentage_used: Some(83.),
      available_spare_percent: None,
      reallocated_sector_count: None,
      current_pending_sector_count: None,
      offline_uncorrectable_count: None,
      media_errors: Some(0),
      error_log_entries: None,
      unsafe_shutdown_count: None,
      host_writes_bytes: None,
      warning_reasons: vec!["worn".into()],
      collected_at: String::new(),
    }
  }

  fn live(celsius: f32) -> LiveStorageHealth {
    LiveStorageHealth {
      temperature_celsius: Some(celsius),
      ..demo::storage_health().live.remove(0)
    }
  }

  #[test]
  fn the_state_of_a_drive_follows_what_was_read_just_now() {
    use SmartHealthStatus as Smart;
    use StorageHealthStatus::{Critical, Good, Unknown, Warning};
    use StorageWarningLevel as Level;
    const WEAR: &str = "NVMe percentage used is high (83%)";
    const HOT: &str = "Temperature is critical (72°C)";
    const WARM: &str = "Temperature is elevated (58°C)";
    const FAILED: &str = "SMART overall health check failed";
    const NEW: &str = "Something new";
    let ok = |celsius| Some((Smart::Passed, Some(celsius)));

    // What was recorded, what is read now, and what comes out.
    for (level, recorded, now, status, reasons) in [
      (Level::Warning, &[WARM][..], None, Warning, &[WARM][..]),
      (Level::Warning, &[WARM], ok(41.), Good, &[]),
      (Level::Warning, &[WARM], ok(72.), Critical, &[HOT]),
      (Level::Warning, &[WARM, WEAR], ok(41.), Warning, &[WEAR]),
      (Level::None, &[], ok(72.), Critical, &[HOT]),
      (Level::Unknown, &[], None, Unknown, &[]),
      (Level::Unknown, &[], ok(41.), Good, &[]),
      // An overheated drive also fails SMART until it has cooled down.
      (Level::Critical, &[FAILED, HOT], ok(41.), Good, &[]),
      (
        Level::None,
        &[],
        Some((Smart::Failed, None)),
        Critical,
        &[FAILED],
      ),
      (
        Level::Critical,
        &[FAILED],
        Some((Smart::Failed, Some(41.))),
        Critical,
        &[FAILED],
      ),
      // Without a SMART status now, the record has the last word on it, and a
      // warning hides whether it knew one.
      (
        Level::Critical,
        &[FAILED],
        Some((Smart::Unknown, Some(41.))),
        Critical,
        &[FAILED],
      ),
      (
        Level::Warning,
        &[WARM],
        Some((Smart::Unknown, Some(41.))),
        Unknown,
        &[],
      ),
      (
        Level::Warning,
        &[WARM],
        Some((Smart::Unknown, None)),
        Warning,
        &[WARM],
      ),
      (
        Level::None,
        &[],
        Some((Smart::Unknown, Some(41.))),
        Good,
        &[],
      ),
      (Level::Warning, &[NEW], ok(41.), Warning, &[NEW]),
      (Level::Warning, &[NEW], ok(72.), Critical, &[HOT, NEW]),
    ] {
      let record = StorageHealthRecord {
        health_status: level.clone().into(),
        warning_level: level,
        warning_reasons: recorded.iter().map(ToString::to_string).collect(),
        ..record()
      };
      let live = now.map(|(smart_health_status, temperature_celsius)| {
        let live = live(0.);
        LiveStorageHealth {
          smart_health_status,
          temperature_celsius,
          ..live
        }
      });
      let (actual, texts) = state_now(&record, live.as_ref(), false);
      assert_eq!(actual, status, "{recorded:?}");
      assert_eq!(texts, reasons, "{recorded:?}");
    }
  }

  #[test]
  fn a_drive_with_an_old_record_can_still_be_hot_now() {
    use StorageHealthStatus::{Critical, Unknown};
    let state =
      |celsius: Option<f32>| state_now(&record(), celsius.map(live).as_ref(), true);
    assert_eq!(state(None), (Unknown, Vec::new()));
    assert_eq!(state(Some(41.)), (Unknown, Vec::new()));
    let hot = "Temperature is critical (72°C)".to_owned();
    assert_eq!(state(Some(72.)), (Critical, vec![hot]));
  }

  #[test]
  fn every_source_names_the_same_connection() {
    let names = [
      ("NVMe", Some("NVMe")),
      ("sat,12", Some("SATA")),
      ("SATA", Some("SATA")),
      ("ATA", Some("ATA")),
      ("USB", Some("USB")),
      ("RAID", Some("RAID")),
      ("MMC", Some("eMMC")),
      ("Unknown", None),
      ("", None),
    ];
    for (protocol, label) in names {
      assert_eq!(protocol_label(protocol), label, "{protocol}");
    }
  }

  #[test]
  fn a_recorded_temperature_never_passes_for_a_current_one() {
    let live = live(44.);
    let temperature = |live, is_stale| {
      let drive = drive(&record(), live, is_stale, TemperatureUnit::Celsius);
      let label = drive.facts.first().map(|(label, _)| *label);
      assert_eq!(label.is_some(), drive.temperature_read.is_some());
      label
    };
    assert_eq!(temperature(Some(&live), false), Some(Text::Temperature));
    assert_eq!(temperature(None, false), Some(Text::RecordedTemperature));
    assert_eq!(temperature(None, true), None);
  }

  #[test]
  fn a_memory_size_that_core_could_not_read_is_left_out() {
    let mut gpu = demo::gpus().remove(0);
    let labels = |gpu: &GraphicInfo, is_windows| -> Vec<_> {
      let facts = gpu_capacity(gpu, is_windows);
      facts.into_iter().map(|(label, _)| label).collect()
    };
    assert_eq!(
      labels(&gpu, true),
      [Text::MemoryShared, Text::MemoryDedicated]
    );
    assert_eq!(
      labels(&gpu, false),
      [Text::MemorySize, Text::MemoryDedicated]
    );
    // As on a Mac with Apple silicon.
    gpu.memory_size = "N/A".into();
    gpu.memory_size_dedicated = "N/A".into();
    gpu.core_count = Some("40".into());
    assert_eq!(gpu_capacity(&gpu, false), [(Text::CoreCount, "40".into())]);
  }

  #[test]
  fn memory_details_are_offered_where_there_is_more_to_read() {
    const LINUX: (bool, bool) = (true, false);
    const MACOS: (bool, bool) = (false, true);
    const WINDOWS: (bool, bool) = (false, false);
    let mut inventory = Inventory::empty();
    let button = |inventory: &Inventory, (is_linux, is_macos)| {
      memory_button(inventory, is_linux, is_macos)
    };
    assert_eq!(button(&inventory, LINUX), None);

    let mut memory = demo::memory();
    inventory.memory = Loadable::Ready(memory.clone());
    assert_eq!(button(&inventory, WINDOWS), None);
    assert_eq!(button(&inventory, MACOS), None);
    let refresh = Some(Text::RefreshMemoryDetails);
    assert_eq!(button(&inventory, LINUX), refresh);
    inventory.memory_details = Loadable::Ready(Some(DimmTemperature::Unavailable));
    assert_eq!(button(&inventory, LINUX), refresh);
    inventory.memory_details = Loadable::Ready(Some(DimmTemperature::Unsupported));
    assert_eq!(button(&inventory, LINUX), None);

    memory.is_detailed = false;
    inventory.memory = Loadable::Ready(memory);
    let load = Some(Text::LoadMemoryDetails);
    assert_eq!(button(&inventory, LINUX), load);
    assert_eq!(button(&inventory, WINDOWS), load);
    assert_eq!(button(&inventory, MACOS), None);
  }

  #[test]
  fn an_adapter_name_is_copied_without_the_address_in_it() {
    for (name, copied) in [
      ("enx001122334455", "enx…"),
      ("wlx00aabbccddee", "wlx…"),
      ("enp5s0", "enp5s0"),
      ("Realtek 2.5GbE", "Realtek 2.5GbE"),
      ("イーサネット アダプター", "イーサネット アダプター"),
      ("", ""),
    ] {
      assert_eq!(without_address(name), copied);
    }
  }

  #[test]
  fn a_copy_is_recognized_with_the_line_ends_of_windows() {
    assert!(is_same_text("CPU\r\nName: x", "CPU\nName: x"));
    assert!(!is_same_text("something else", "CPU\nName: x"));
  }

  /// A zero from Core means that it could not read the value.
  #[test]
  fn what_could_not_be_read_is_left_out() {
    let mut inventory = Inventory::empty();
    let labels =
      |facts: Vec<Fact>| -> Vec<_> { facts.into_iter().map(|f| f.0).collect() };
    assert!(
      cpu_facts(&inventory).is_empty() && memory_facts(&inventory, CELSIUS).is_empty()
    );
    let mut cpu = demo::cpu();
    cpu.info.clock = 0;
    inventory.cpu = Loadable::Ready(cpu);
    let mut memory = demo::memory();
    (memory.clock, memory.total_slots) = (0, 0);
    memory.memory_type = "Unknown".into();
    inventory.memory = Loadable::Ready(memory);
    assert!(!labels(cpu_facts(&inventory)).contains(&Text::ClockSpeed));
    assert_eq!(
      labels(memory_facts(&inventory, CELSIUS)),
      [Text::TotalMemory]
    );
  }

  #[gpui::test]
  fn a_link_speed_is_given_once_unless_the_directions_differ(cx: &mut TestAppContext) {
    let mut adapter = demo::network().remove(0);
    cx.update(|cx| cx.set_global(Settings::in_memory()));
    let mut link = |receive, transmit| {
      adapter.receive_link_speed_bps = receive;
      adapter.transmit_link_speed_bps = transmit;
      cx.read(|cx| link_speed(&adapter, cx))
    };
    let unknown = cx.read(|cx| t(cx, Text::NotReported));
    let (fast, slow) = (Some(1_000_000_000), Some(100_000_000));
    assert_eq!(link(fast, fast), "1 Gb/s");
    assert_eq!(link(fast, slow), "↓ 1 Gb/s / ↑ 100 Mb/s");
    assert_eq!(
      link(fast, None),
      format!("↓ 1 Gb/s / ↑ {}", format::MISSING)
    );
    assert_eq!(link(None, None), unknown);
  }

  #[test]
  fn an_old_record_says_nothing_about_the_drive_now() {
    let current = drive(&record(), None, false, TemperatureUnit::Celsius);
    assert_eq!(current.status, StorageHealthStatus::Warning);
    assert_eq!(current.warnings, ["worn"]);
    let old = drive(&record(), None, true, TemperatureUnit::Celsius);
    assert_eq!(old.status, StorageHealthStatus::Unknown);
    assert!(old.facts.is_empty() && old.warnings.is_empty());
  }
}
