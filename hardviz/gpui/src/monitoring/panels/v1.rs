//! The panels as HardwareVisualizer 1.x saved them. This app only reads that, so
//! 1.x finds its own layout again.

use serde::{Deserialize, Serialize};

use super::{Known, Panel};
use crate::{saved::document::or_default, views::sensors::Group};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Old {
  UsageGraphs,
  ProcessTable,
  /// With the temperature of each core below the usage.
  PerCore,
  MotherboardSensors,
  Power,
  ExternalSensorDevices,
  Network,
  GpuClocks,
}

impl Panel {
  /// Where the content of a panel was. The first of them that the user had on
  /// screen decides its place.
  fn sources(self) -> &'static [Old] {
    match self {
      Self::Usage => &[Old::UsageGraphs],
      Self::Processes => &[Old::ProcessTable],
      Self::Power => &[Old::Power],
      Self::Cores => &[Old::PerCore],
      Self::GpuClocks => &[Old::GpuClocks],
      Self::Network => &[Old::Network],
      Self::Sensors => &[
        Old::MotherboardSensors,
        Old::ExternalSensorDevices,
        Old::PerCore,
      ],
    }
  }
}

/// `performanceCustomLayout`
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Layout {
  #[serde(deserialize_with = "or_default")]
  order: Known<Old>,
  #[serde(deserialize_with = "or_default")]
  visible: Option<Known<Old>>,
}

/// `performanceDiscoveredPanels`: the hidden panels that the user has seen in the
/// list of 1.x.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Discovered(Known<Old>);

impl Layout {
  /// 1.x shows everything when it cannot tell.
  fn is_visible(&self, panel: Old) -> bool {
    let visible = self.visible.as_ref();
    visible.is_none_or(|visible| visible.0.contains(&panel))
  }

  /// The same panels in the same order. A hidden one that the user never saw in the
  /// list counts as new, as it did in 1.x.
  pub fn convert(&self, discovered: &Discovered) -> super::Layout {
    let place = |source: Old| {
      let place = self.order.0.iter().position(|panel| *panel == source);
      place.unwrap_or(self.order.0.len())
    };
    let mut panels: Vec<_> = Panel::ALL
      .into_iter()
      .filter_map(|panel| {
        let sources = panel.sources().iter().copied();
        let shown = sources.clone().find(|source| self.is_visible(*source));
        let mut seen = sources.filter(|source| discovered.0.0.contains(source));
        let source = shown.or_else(|| seen.next())?;
        Some((place(source), panel, shown.is_some()))
      })
      .collect();
    // Keeps the sensors behind the cores when both were one panel.
    panels.sort_by_key(|(place, ..)| *place);
    super::Layout {
      order: Known(panels.iter().map(|(_, panel, _)| *panel).collect()),
      hidden: Known(
        panels
          .iter()
          .filter(|(.., is_shown)| !is_shown)
          .map(|(_, panel, _)| *panel)
          .collect(),
      ),
    }
  }

  /// The groups of sensors that the user did not have on screen. An open one reads
  /// its devices.
  pub fn folded_sensors(&self) -> Vec<Group> {
    [
      (Old::PerCore, Group::Cpu),
      (Old::MotherboardSensors, Group::Motherboard),
      (Old::ExternalSensorDevices, Group::Devices),
    ]
    .into_iter()
    .filter(|(panel, _)| !self.is_visible(*panel))
    .map(|(_, group)| group)
    .collect()
  }
}

#[cfg(test)]
mod tests {
  use serde_json::{Value, json};

  use super::*;

  fn convert(layout: Value, discovered: Value) -> super::super::Layout {
    let layout: Layout = serde_json::from_value(layout).unwrap();
    layout.convert(&serde_json::from_value(discovered).unwrap())
  }

  #[test]
  fn the_order_and_the_hidden_panels_of_1_x_carry_over() {
    let layout = convert(
      json!({
        "order": [
          "processTable", "motherboardSensors", "usageGraphs", "gpuClocks", "power",
          "perCore", "network", "externalSensorDevices",
        ],
        "visible": ["usageGraphs", "motherboardSensors", "processTable", "gpuClocks"],
      }),
      json!(["perCore"]),
    );
    assert_eq!(
      layout.order(),
      [
        Panel::Processes,
        Panel::Sensors,
        Panel::Usage,
        Panel::GpuClocks,
        Panel::Cores,
        Panel::Power,
        Panel::Network,
      ]
    );
    assert!(layout.is_visible(Panel::Processes));
    assert!(layout.is_visible(Panel::Sensors));
    assert!(!layout.is_visible(Panel::Cores));
    assert!(!layout.is_new(Panel::Cores));
    // Hidden without the user having seen it.
    assert!(layout.is_new(Panel::Power));
    assert!(layout.is_visible(Panel::GpuClocks));
    assert!(layout.is_new(Panel::Network));
  }

  #[test]
  fn the_sensors_are_where_the_user_had_some_of_them() {
    let order = json!([
      "externalSensorDevices",
      "perCore",
      "usageGraphs",
      "motherboardSensors"
    ]);
    let sensors_after = |visible: Value| {
      let layout = json!({ "order": order, "visible": visible });
      let order = convert(layout, json!([])).order.0;
      let place = order.iter().position(|panel| *panel == Panel::Sensors);
      place.map(|place| order[..place].last().copied())
    };
    assert_eq!(sensors_after(json!(["usageGraphs"])), None);
    assert_eq!(sensors_after(json!(["externalSensorDevices"])), Some(None));
    let cores = json!(["usageGraphs", "perCore"]);
    assert_eq!(sensors_after(cores), Some(Some(Panel::Cores)));
    let both = json!(["usageGraphs", "perCore", "motherboardSensors"]);
    assert_eq!(sensors_after(both), Some(Some(Panel::Usage)));
  }

  #[test]
  fn sensors_that_were_hidden_stay_unread() {
    let folded = |layout| {
      let layout: Layout = serde_json::from_value(layout).unwrap();
      layout.folded_sensors()
    };
    let visible = json!({ "visible": ["perCore", "motherboardSensors"] });
    assert_eq!(folded(visible), [Group::Devices]);
    let none = json!({ "visible": [] });
    let all = [Group::Cpu, Group::Motherboard, Group::Devices];
    assert_eq!(folded(none), all);
    assert_eq!(folded(json!({ "visible": "broken" })), []);
  }

  #[test]
  fn everything_is_shown_when_1_x_could_not_tell() {
    let layout = convert(json!({ "order": ["power"], "visible": null }), json!([]));
    assert_eq!(layout.order.0[0], Panel::Power);
    assert!(Panel::ALL.into_iter().all(|panel| layout.is_visible(panel)));
  }
}
