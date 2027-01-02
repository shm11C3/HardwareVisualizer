//! Reads the [environment](crate::analysis_run::Recording::environment) of an Analysis Run.
//!
//! Identity contract: the texts are only compared with each other, so each part has one
//! source, and a part that its source did not fully tell is left out. An identical part that
//! was replaced is not noticed. Nothing that identifies the PC, such as a serial number, is
//! part of a text.

use std::collections::BTreeMap;

use hardviz_core::log_warn;
use hardviz_core::models::hardware::{GraphicsDriver, MemoryInfo, MotherboardInfo};
use hardviz_core::platform::traits::Platform;

use crate::analysis_run::{EnvironmentPart, filled};

/// Reads every part now, because a driver or a setting of the firmware can have changed
/// since the last run. Call it before the recording starts: a slow answer of the operating
/// system can take seconds.
///
/// `cpu` is the name from the processor itself, which the collector already holds.
pub async fn read(
  platform: &dyn Platform,
  cpu: Option<String>,
) -> BTreeMap<EnvironmentPart, String> {
  let (memory, motherboard, drivers) = tokio::join!(
    platform.get_memory_info(),
    platform.get_motherboard_info(),
    platform.graphics_drivers(),
  );
  let environment = describe(Answers {
    cpu,
    memory: memory.ok(),
    motherboard: motherboard.ok(),
    drivers,
    os_build: platform.os_build(),
  });
  let unread = EnvironmentPart::ALL
    .into_iter()
    .filter(|part| !environment.contains_key(part))
    .map(EnvironmentPart::key)
    .collect::<Vec<_>>();
  if !unread.is_empty() {
    log_warn!(
      "parts of the environment could not be read",
      "run_environment::read",
      Some(unread.join(", "))
    );
  }
  environment
}

struct Answers {
  cpu: Option<String>,
  memory: Option<MemoryInfo>,
  motherboard: Option<MotherboardInfo>,
  drivers: Vec<GraphicsDriver>,
  os_build: Option<String>,
}

fn describe(answers: Answers) -> BTreeMap<EnvironmentPart, String> {
  let (cards, drivers) = graphics(answers.drivers);
  [
    (EnvironmentPart::Cpu, answers.cpu),
    (EnvironmentPart::GraphicsCards, cards),
    (EnvironmentPart::Memory, answers.memory.and_then(memory)),
    (
      EnvironmentPart::Motherboard,
      answers.motherboard.and_then(motherboard),
    ),
    (EnvironmentPart::GraphicsDriver, drivers),
    (EnvironmentPart::OperatingSystem, answers.os_build),
  ]
  .into_iter()
  .filter_map(|(part, text)| Some((part, filled(&text?)?)))
  .collect()
}

/// With the clock, because an overclocking profile changes it. Without the type, which the
/// source can state as unknown and which no one changes on its own.
fn memory(memory: MemoryInfo) -> Option<String> {
  let size = filled(&memory.size)?;
  if memory.clock == 0 || memory.memory_count == 0 {
    return None;
  }
  Some(format!(
    "{size} ({}x), {} {}",
    memory.memory_count, memory.clock, memory.clock_unit
  ))
}

/// With the version of the firmware, because an update of it can change how fast the CPU and
/// the memory run.
fn motherboard(board: MotherboardInfo) -> Option<String> {
  Some(format!(
    "{} {}, BIOS {}",
    board.manufacturer.trim(),
    filled(&board.product)?,
    filled(&board.bios_version)?
  ))
}

/// The cards, and the cards with their drivers. The order in which the operating system
/// lists them means nothing.
fn graphics(mut drivers: Vec<GraphicsDriver>) -> (Option<String>, Option<String>) {
  if drivers.is_empty() {
    return (None, None);
  }
  drivers
    .sort_by(|a, b| (&a.adapter_name, &a.version).cmp(&(&b.adapter_name, &b.version)));
  let cards = drivers.iter().map(|card| card.adapter_name.as_str());
  let versions = drivers
    .iter()
    .map(|card| Some(format!("{} {}", card.adapter_name, card.version.as_ref()?)));
  (
    Some(cards.collect::<Vec<_>>().join(", ")),
    versions
      .collect::<Option<Vec<_>>>()
      .map(|all| all.join(", ")),
  )
}

#[cfg(test)]
mod tests {
  use super::*;

  // Synthetic parts.
  fn card(name: &str, version: Option<&str>) -> GraphicsDriver {
    GraphicsDriver {
      adapter_name: name.to_owned(),
      version: version.map(str::to_owned),
    }
  }

  fn answers() -> Answers {
    Answers {
      cpu: Some("Fixture CPU".to_owned()),
      memory: Some(MemoryInfo {
        size: "32.0 GB".to_owned(),
        clock: 6000,
        clock_unit: "MHz".to_owned(),
        memory_count: 2,
        total_slots: 4,
        memory_type: "DDR5".to_owned(),
        is_detailed: true,
      }),
      motherboard: Some(MotherboardInfo {
        manufacturer: "Fixture Inc.".to_owned(),
        product: "Board 1".to_owned(),
        version: "1.0".to_owned(),
        serial_number: "SERIAL".to_owned(),
        bios_vendor: "Vendor".to_owned(),
        bios_version: "2.10".to_owned(),
        bios_release_date: "2026-01-01".to_owned(),
      }),
      drivers: vec![card("Card B", Some("2.0")), card("Card A", Some("1.0"))],
      os_build: Some("26100.4351".to_owned()),
    }
  }

  #[test]
  fn every_part_has_a_text() {
    let expected = BTreeMap::from(
      [
        (EnvironmentPart::Cpu, "Fixture CPU"),
        (EnvironmentPart::GraphicsCards, "Card A, Card B"),
        (EnvironmentPart::Memory, "32.0 GB (2x), 6000 MHz"),
        (
          EnvironmentPart::Motherboard,
          "Fixture Inc. Board 1, BIOS 2.10",
        ),
        (EnvironmentPart::GraphicsDriver, "Card A 1.0, Card B 2.0"),
        (EnvironmentPart::OperatingSystem, "26100.4351"),
      ]
      .map(|(part, text)| (part, text.to_owned())),
    );
    assert_eq!(describe(answers()), expected);
  }

  #[test]
  fn the_order_of_the_cards_does_not_matter() {
    let mut reversed = answers();
    reversed.drivers.reverse();
    assert_eq!(describe(reversed), describe(answers()));
  }

  #[test]
  fn parts_that_did_not_answer_are_left_out() {
    let nothing = Answers {
      cpu: None,
      memory: None,
      motherboard: None,
      drivers: Vec::new(),
      os_build: None,
    };
    assert!(describe(nothing).is_empty());
  }

  #[test]
  fn a_part_that_is_only_partly_known_is_left_out() {
    let left_out = |change: fn(&mut Answers)| {
      let mut answers = answers();
      change(&mut answers);
      let read = describe(answers);
      EnvironmentPart::ALL
        .into_iter()
        .filter(|part| !read.contains_key(part))
        .collect::<Vec<_>>()
    };
    assert_eq!(
      left_out(|a| a.drivers[0].version = None),
      [EnvironmentPart::GraphicsDriver]
    );
    assert_eq!(
      left_out(|a| a.memory.as_mut().unwrap().clock = 0),
      [EnvironmentPart::Memory]
    );
    assert_eq!(
      left_out(|a| a.motherboard.as_mut().unwrap().bios_version.clear()),
      [EnvironmentPart::Motherboard]
    );
    assert_eq!(
      left_out(|a| a.cpu = Some(" ".to_owned())),
      [EnvironmentPart::Cpu]
    );
  }
}
