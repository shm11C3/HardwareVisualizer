//! What this machine is made of: one flat page of facts, as in the existing app.

use gpui::{
  AnyElement, App, ClipboardItem, Context, Div, Entity, FontWeight, Hsla, IntoElement,
  ParentElement, Render, SharedString, Styled, Task, Window, div, prelude::*, px,
  relative,
};
use gpui_component::{button::Button, scroll::ScrollableElement};
use hardviz_core::models::hardware::{
  NetworkInfo, StorageHealthRecord, StorageHealthStatus, StorageInfo,
};

use crate::{
  backend::{Backend, StorageHealth},
  format,
  i18n::{Text, t},
  live::{Inventory, Loadable},
  settings::Settings,
  theme::{Palette, color, metric},
  ui::{
    icon::{Icon, icon},
    layout::{columns, content_width},
    parts::{load_failure, note, numeric, pill, screen_title, skeleton},
  },
};

/// A Storage Health Record older than this no longer describes the drive.
const STALE_AFTER_DAYS: i64 = 2;
/// Narrowest column of facts.
const FACT_WIDTH: f32 = 400.;
const COPIED_FOR: std::time::Duration = std::time::Duration::from_secs(2);

type Fact = (Text, String);

pub struct Specifications {
  inventory: Entity<Inventory>,
  copied: Option<Task<()>>,
}

impl Specifications {
  pub fn new(inventory: Entity<Inventory>, cx: &mut Context<Self>) -> Self {
    cx.observe(&inventory, |_, _, cx| cx.notify()).detach();
    Self {
      inventory,
      copied: None,
    }
  }

  fn copy(&mut self, cx: &mut Context<Self>) {
    let text = report(self.inventory.read(cx), cx);
    cx.write_to_clipboard(ClipboardItem::new_string(text));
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
  vec![
    (Text::Name, cpu.info.name.clone()),
    (Text::Vendor, cpu.info.vendor.clone()),
    (Text::CoreCount, cpu.info.core_count.to_string()),
    (Text::ThreadCount, cpu.threads.to_string()),
    (
      Text::ClockSpeed,
      format!("{} {}", cpu.info.clock, cpu.info.clock_unit),
    ),
  ]
}

fn gpu_facts(inventory: &Inventory) -> Vec<Vec<Fact>> {
  let gpus = inventory
    .gpus
    .ready()
    .map(Vec::as_slice)
    .unwrap_or_default();
  gpus
    .iter()
    .map(|gpu| {
      vec![
        (Text::Name, gpu.name.clone()),
        (Text::Vendor, gpu.vendor_name.clone()),
        (Text::MemoryShared, gpu.memory_size.clone()),
        (Text::MemoryDedicated, gpu.memory_size_dedicated.clone()),
      ]
    })
    .collect()
}

fn memory_facts(inventory: &Inventory) -> Vec<Fact> {
  let Some(memory) = inventory.memory.ready() else {
    return Vec::new();
  };
  let mut facts = vec![
    (Text::MemoryType, memory.memory_type.clone()),
    (Text::TotalMemory, memory.size.clone()),
  ];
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
  facts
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

fn network_facts(adapter: &NetworkInfo, cx: &App) -> Vec<Fact> {
  let link = match (
    adapter.receive_link_speed_bps,
    adapter.transmit_link_speed_bps,
  ) {
    (Some(receive), Some(transmit)) if receive == transmit => format::link_speed(receive),
    (None, None) => t(cx, Text::NotReported).into(),
    (receive, transmit) => {
      let speed = |value: Option<u64>| {
        value.map_or_else(|| format::MISSING.into(), format::link_speed)
      };
      format!("↓ {} / ↑ {}", speed(receive), speed(transmit))
    }
  };
  let ipv6: Vec<String> = adapter
    .ipv6
    .iter()
    .chain(&adapter.link_local_ipv6)
    .cloned()
    .collect();
  [
    (Text::LinkSpeed, link),
    (
      Text::MacAddress,
      adapter.mac_address.clone().unwrap_or_default(),
    ),
    (Text::SubnetMask, adapter.ip_subnet.join(", ")),
    (Text::Gateway, adapter.default_ipv4_gateway.join(", ")),
  ]
  .into_iter()
  .filter(|(_, value)| !value.is_empty())
  .chain((!ipv6.is_empty()).then(|| (Text::Ipv6, ipv6.join("\n"))))
  .collect()
}

fn used(volume: &StorageInfo) -> f32 {
  (volume.size - volume.free).max(0.)
}

fn volume_line(volume: &StorageInfo) -> String {
  format!(
    "{} ({:.0} / {:.0} {}), {}, {}",
    volume.name,
    used(volume),
    volume.size,
    volume.size_unit,
    volume.file_system,
    volume.storage_type
  )
}

/// Everything on the page as plain text, one block per section.
fn report(inventory: &Inventory, cx: &App) -> String {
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
  blocks.extend(gpu_facts(inventory).iter().map(|facts| block("GPU", facts)));
  blocks.push(block(t(cx, Text::Memory), &memory_facts(inventory)));
  if let Some(volumes) = inventory.storage.ready() {
    let lines = volumes.iter().map(volume_line).collect::<Vec<_>>();
    blocks.push(format!("{}\n{}", t(cx, Text::Storage), lines.join("\n")));
  }
  blocks.push(block(
    t(cx, Text::Motherboard),
    &motherboard_facts(inventory),
  ));
  blocks.push(block(t(cx, Text::Platform), &platform_facts(inventory)));
  for adapter in inventory.network.ready().into_iter().flatten() {
    let title = format!(
      "{}: {} {}",
      t(cx, Text::Network),
      adapter.description.clone().unwrap_or_default(),
      adapter.ipv4.join(", ")
    );
    blocks.push(block(&title, &network_facts(adapter, cx)));
  }
  // A section whose read failed or has not finished has only its title.
  blocks.retain(|block| block.contains('\n'));
  blocks.join("\n\n")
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
            .child(title.into()),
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
    .children(facts.into_iter().map(|(label, value)| {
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
            .child(t(cx, label)),
        )
        .child(numeric(value).min_w_0().text_right())
    }))
}

fn health_look(status: StorageHealthStatus) -> (Icon, u32, Text) {
  match status {
    StorageHealthStatus::Good => (Icon::Good, metric::GOOD, Text::HealthGood),
    StorageHealthStatus::Warning => (Icon::Warning, metric::WARNING, Text::HealthWarning),
    StorageHealthStatus::Critical => {
      (Icon::Critical, metric::CRITICAL, Text::HealthCritical)
    }
    StorageHealthStatus::Unknown => (Icon::Unknown, metric::UNKNOWN, Text::HealthUnknown),
  }
}

fn is_stale(date: &str, today: chrono::NaiveDate) -> bool {
  // A date that cannot be read is not evidence of a recent record.
  chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d")
    .map_or(true, |date| (today - date).num_days() > STALE_AFTER_DAYS)
}

fn health(health: &StorageHealth, columns: u16, cx: &App) -> Div {
  let today = chrono::Local::now().date_naive();
  if health.records.is_empty() {
    return note(t(cx, Text::StorageHealthNone), cx);
  }
  div()
    .grid()
    .grid_cols(columns)
    .gap_3()
    .children(health.records.iter().map(|record| {
      let live = health
        .live
        .iter()
        .find(|live| live.device_id == record.device_id)
        .and_then(|live| live.temperature_celsius);
      drive(record, live, is_stale(&record.date, today), cx)
    }))
}

fn drive(
  record: &StorageHealthRecord,
  live_temperature: Option<f32>,
  is_stale: bool,
  cx: &App,
) -> Div {
  let palette = Palette::get(cx);
  let unit = Settings::get(cx).values().temperature_unit;
  let status = if is_stale {
    StorageHealthStatus::Unknown
  } else {
    record.health_status.clone()
  };
  let (symbol, hue, label) = health_look(status);
  let mut values: Vec<(Text, String)> = Vec::new();
  // A daily value must not pass for a current one.
  let recorded = record.temperature_celsius.filter(|_| !is_stale);
  if let Some((label, celsius)) = live_temperature
    .map(|celsius| (Text::Temperature, celsius))
    .or(recorded.map(|celsius| (Text::RecordedTemperature, celsius)))
  {
    values.push((label, format::temperature(Some(celsius), unit)));
  }
  if !is_stale {
    if let Some(wear) = record.percentage_used {
      values.push((Text::Wear, format!("{wear:.0}%")));
    }
    if let Some(spare) = record.available_spare_percent {
      values.push((Text::Spare, format!("{spare:.0}%")));
    }
    if let Some(hours) = record.power_on_hours {
      values.push((Text::PowerOn, format!("{hours} h")));
    }
    // Counters are news only once they are above zero.
    for (label, count) in [
      (Text::MediaErrors, record.media_errors),
      (Text::Reallocated, record.reallocated_sector_count),
      (Text::Pending, record.current_pending_sector_count),
      (Text::Uncorrectable, record.offline_uncorrectable_count),
      (Text::UnsafeShutdowns, record.unsafe_shutdown_count),
    ] {
      if let Some(count) = count.filter(|count| *count > 0) {
        values.push((label, count.to_string()));
      }
    }
  }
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
            .child(record.display_name.clone()),
        )
        .child(note(t(cx, label), cx))
        .child(if is_stale {
          pill(format!("{} {}", t(cx, Text::Stale), record.date), cx)
        } else {
          note(format!("{} {}", t(cx, Text::RecordedOn), record.date), cx).ml_auto()
        }),
    )
    .child(
      div()
        .flex()
        .flex_wrap()
        .gap_2()
        .children(values.into_iter().map(|(label, value)| {
          div()
            .min_w(px(76.))
            .px_2()
            .py_1()
            .rounded(px(8.))
            .bg(palette.muted.opacity(0.5))
            .child(
              note(t(cx, label), cx)
                .text_size(px(11.))
                .line_height(px(14.)),
            )
            .child(numeric(value).text_size(px(13.)).line_height(px(18.)))
        })),
    )
    .when(!is_stale, |card| {
      card.children(
        record
          .warning_reasons
          .iter()
          .map(|reason| note(reason.clone(), cx).text_color(palette.foreground)),
      )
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
            .justify_between()
            .child(
              div()
                .flex()
                .gap_2()
                // Japanese fonts draw the backslash of "C:\" as a yen sign.
                .child(volume.name.trim_end_matches('\\').to_owned())
                .child(note(
                  format!("{} · {}", volume.storage_type, volume.file_system),
                  cx,
                )),
            )
            .child(numeric(format!(
              "{used:.0} / {:.0} {}",
              volume.size, volume.size_unit
            ))),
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
            .child(adapter.description.clone().unwrap_or_default())
            .children(adapter.ipv4.iter().map(|address| pill(address.clone(), cx))),
        )
        .child(facts(network_facts(adapter, cx), columns, cx))
    }))
    .into_any_element()
}

impl Render for Specifications {
  fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
    let palette = Palette::get(cx);
    let columns = columns(content_width(window, cx), FACT_WIDTH);
    let copied = self.copied.is_some();
    let copy = Button::new("copy")
      .outline()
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
      .on_click(cx.listener(|this, _, _, cx| this.copy(cx)));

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
        let all = gpu_facts(inventory);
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
      |_| facts(memory_facts(inventory), columns, cx).into_any_element(),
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
          .child(copy),
      )
      .child(section(Icon::Cpu, color(metric::CPU), "CPU", cx).child(cpu))
      .child(section(Icon::GraphicsCard, color(metric::GPU), "GPU", cx).child(gpus))
      .child(
        section(Icon::Memory, color(metric::MEMORY), t(cx, Text::Memory), cx)
          .child(memory),
      )
      .child(
        section(Icon::HardDrives, palette.storage, t(cx, Text::Storage), cx)
          .child(storage)
          .child(note(t(cx, Text::StorageHealth), cx).mt_2())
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
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_record_goes_stale_after_two_days() {
    let today = chrono::NaiveDate::from_ymd_opt(2026, 12, 29).unwrap();
    assert!(!is_stale("2026-12-29", today));
    assert!(!is_stale("2026-12-27", today));
    assert!(is_stale("2026-12-26", today));
    assert!(is_stale("not a date", today));
  }
}
