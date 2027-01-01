//! Which panels the live screen shows below its cards, and in which order.

mod v1;

use gpui::{App, Hsla};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;

use crate::{
  appearance::theme::{Palette, color, metric},
  saved::{document::or_default, settings::Load},
  text::i18n::Text,
  ui::icon::Icon,
};

pub use v1::{Discovered, Layout as LayoutV1};

/// In the order of a new installation, where two of similar height are side by side.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Panel {
  Usage,
  Processes,
  Power,
  GpuClocks,
  Cores,
  Network,
  Sensors,
}

impl Panel {
  pub const ALL: [Self; 7] = [
    Self::Usage,
    Self::Processes,
    Self::Power,
    Self::GpuClocks,
    Self::Cores,
    Self::Network,
    Self::Sensors,
  ];

  pub fn title(self) -> Text {
    match self {
      Self::Usage => Text::UsageGraph,
      Self::Processes => Text::LiveProcesses,
      Self::Power => Text::PowerDraw,
      Self::Cores => Text::PerCoreUsage,
      Self::Sensors => Text::Sensors,
      Self::GpuClocks => Text::GpuClocks,
      Self::Network => Text::Network,
    }
  }

  pub fn symbol(self) -> Icon {
    match self {
      Self::Usage => Icon::ChartLine,
      Self::Processes => Icon::List,
      Self::Power => Icon::Lightning,
      Self::Cores => Icon::Grid,
      Self::Sensors => Icon::ThermometerLine,
      Self::GpuClocks => Icon::GraphicsCard,
      Self::Network => Icon::Wifi,
    }
  }

  pub fn hue(self, cx: &App) -> Hsla {
    match self {
      Self::Usage | Self::Cores => Palette::get(cx).load(Load::Cpu),
      Self::Processes => Palette::get(cx).process,
      Self::Power => color(metric::PACKAGE),
      Self::Sensors => color(metric::MOTHERBOARD),
      Self::GpuClocks => Palette::get(cx).load(Load::Gpu),
      Self::Network => color(metric::NETWORK),
    }
  }
}

/// What the user made of the panels. One that is not in the order came with an
/// update: it is hidden and counted as new until the user has seen the hidden panels.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Layout {
  #[serde(deserialize_with = "or_default")]
  order: Known<Panel>,
  #[serde(deserialize_with = "or_default")]
  hidden: Known<Panel>,
}

impl Default for Layout {
  fn default() -> Self {
    Self {
      order: Known(Panel::ALL.to_vec()),
      hidden: Known::default(),
    }
  }
}

/// A saved list without the names of a later version and without repetitions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
  from = "Vec<Value>",
  bound(deserialize = "T: DeserializeOwned + PartialEq")
)]
struct Known<T>(Vec<T>);

impl<T> Default for Known<T> {
  fn default() -> Self {
    Self(Vec::new())
  }
}

impl<T: DeserializeOwned + PartialEq> From<Vec<Value>> for Known<T> {
  fn from(values: Vec<Value>) -> Self {
    let mut known = Vec::new();
    for value in values {
      if let Ok(value) = serde_json::from_value(value)
        && !known.contains(&value)
      {
        known.push(value);
      }
    }
    Self(known)
  }
}

impl Layout {
  /// Every panel once, also the hidden ones.
  pub fn order(&self) -> Vec<Panel> {
    let new = Panel::ALL.into_iter().filter(|panel| self.is_new(*panel));
    self.order.0.iter().copied().chain(new).collect()
  }

  pub fn is_visible(&self, panel: Panel) -> bool {
    self.order.0.contains(&panel) && !self.hidden.0.contains(&panel)
  }

  pub fn is_new(&self, panel: Panel) -> bool {
    !self.order.0.contains(&panel)
  }

  /// The user has seen that these panels exist.
  pub fn acknowledge(&mut self, seen: &[Panel]) {
    for panel in seen {
      if self.is_new(*panel) {
        self.order.0.push(*panel);
        self.hidden.0.push(*panel);
      }
    }
  }

  pub fn set_visible(&mut self, panel: Panel, is_visible: bool) {
    self.acknowledge(&[panel]);
    self.hidden.0.retain(|other| *other != panel);
    if !is_visible {
      self.hidden.0.push(panel);
    }
  }

  /// Puts `panels`, which are visible, in this order. The others keep their places.
  pub fn reorder(&mut self, panels: &[Panel]) {
    let mut ordered = panels.iter();
    for place in &mut self.order.0 {
      if panels.contains(place)
        && let Some(panel) = ordered.next()
      {
        *place = *panel;
      }
    }
  }
}

#[cfg(test)]
mod tests {
  use serde_json::json;

  use super::*;

  fn layout(value: Value) -> Layout {
    serde_json::from_value(value).unwrap()
  }

  #[test]
  fn a_new_installation_shows_every_panel() {
    let layout = Layout::default();
    assert_eq!(layout.order(), Panel::ALL);
    assert!(Panel::ALL.into_iter().all(|panel| layout.is_visible(panel)));
    assert!(!Panel::ALL.into_iter().any(|panel| layout.is_new(panel)));
  }

  #[test]
  fn a_panel_of_an_update_is_new_and_hidden_until_the_user_has_seen_it() {
    let mut layout = layout(json!({
      "order": ["power", "sensors", "usage", "processes"],
      "hidden": ["usage"],
    }));
    let new = [Panel::GpuClocks, Panel::Cores, Panel::Network];
    assert_eq!(layout.order()[4..], new);
    assert!(layout.is_new(Panel::Cores));
    assert!(!layout.is_visible(Panel::Cores));
    assert!(!layout.is_new(Panel::Usage));

    // The strip does not list what this computer has no readings for.
    layout.acknowledge(&[Panel::Cores, Panel::Usage]);
    assert!(layout.is_new(Panel::GpuClocks));
    layout.set_visible(Panel::Power, true);
    assert!(layout.is_new(Panel::GpuClocks));
    assert!(!layout.is_new(Panel::Cores));
    assert!(!layout.is_visible(Panel::Cores));
    assert!(!layout.is_visible(Panel::Usage));
    assert!(layout.is_visible(Panel::Power));
  }

  #[test]
  fn hiding_a_panel_keeps_its_place() {
    let mut layout = Layout::default();
    layout.set_visible(Panel::Processes, false);
    layout.set_visible(Panel::Processes, false);
    assert!(!layout.is_visible(Panel::Processes));
    assert_eq!(layout.order(), Panel::ALL);
    layout.set_visible(Panel::Processes, true);
    assert_eq!(layout, Layout::default());
  }

  #[test]
  fn the_hidden_and_the_new_panels_keep_their_places() {
    use Panel::*;
    let saved = json!({ "order": ["power", "usage", "cores"], "hidden": ["usage"] });
    let mut layout = layout(saved);
    layout.reorder(&[Cores, Power]);
    assert_eq!(layout.order()[..3], [Cores, Usage, Power]);
    assert!(!layout.is_visible(Usage));
    assert!(layout.is_new(Sensors));
  }

  #[test]
  fn what_cannot_be_used_does_not_take_the_rest_with_it() {
    let layout = layout(json!({
      "order": ["power", "laterPanel", 3, "power", "usage"],
      "hidden": "none",
    }));
    assert_eq!(layout.order()[..2], [Panel::Power, Panel::Usage]);
    assert!(layout.is_visible(Panel::Power));
  }
}
