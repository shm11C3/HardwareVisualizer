//! How the user left the app, in the `store.json` of HardwareVisualizer 1.x.

use std::path::PathBuf;

use gpui::{App, Global};
use serde::{Deserialize, Serialize};

use crate::{
  cooling_timeline::CoolingPeriod,
  document::{self, or_default},
  history::Period,
  views::{insights::Tab, sensors::Group, shell::Screen},
};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ViewState {
  #[serde(rename = "display", deserialize_with = "or_default")]
  pub screen: Screen,
  #[serde(rename = "sideMenuOpen", deserialize_with = "or_default")]
  pub menu_open: bool,
  /// Core's id of the GPU the live screen shows.
  #[serde(rename = "selectedGpuId", deserialize_with = "or_default")]
  pub selected_gpu: Option<String>,
  /// 1.x also has tabs this app shows as part of History.
  #[serde(rename = "insightDisplayTarget", deserialize_with = "or_default")]
  pub insights_tab: Tab,
  /// 1.x has a period of its own for each chart instead.
  #[serde(rename = "insightHistoryPeriod", deserialize_with = "or_default")]
  pub history_period: Period,
  #[serde(rename = "coolingInsightPeriod", deserialize_with = "or_default")]
  pub cooling_period: CoolingPeriod,
  /// Shows the load of each logical processor over the last minute.
  #[serde(rename = "perCoreGraphs", deserialize_with = "or_default")]
  pub core_graphs: bool,
  #[serde(rename = "foldedSensorGroups", deserialize_with = "or_default")]
  pub folded_sensors: Vec<Group>,
  /// 1.x keeps this in physical pixels in a file of its own.
  #[serde(rename = "windowPlacement", deserialize_with = "or_default")]
  pub window: Option<Placement>,
}

/// Where the window was when it was closed, in logical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Placement {
  pub x: f32,
  pub y: f32,
  pub width: f32,
  pub height: f32,
  pub maximized: bool,
}

/// What a view showed when the window was closed to the tray, for the next
/// window. It is not saved: the app starts with the usual view.
struct Left<T>(T);

impl<T: 'static> Global for Left<T> {}

pub fn leave<T: 'static>(view: T, cx: &mut App) {
  cx.set_global(Left(view));
}

pub fn left<T: Clone + 'static>(cx: &App) -> Option<T> {
  cx.try_global::<Left<T>>().map(|left| left.0.clone())
}

struct Saved {
  state: ViewState,
  /// `None` in demo mode, which saves nothing.
  path: Option<PathBuf>,
}

impl Global for Saved {}

impl ViewState {
  pub fn load(path: Option<PathBuf>, cx: &mut App) {
    let state = path.as_deref().map_or_else(Self::default, |path| {
      document::read(path).unwrap_or_else(|error| {
        tracing::error!(%error, "could not read the view state");
        Self::default()
      })
    });
    cx.set_global(Saved { state, path });
  }

  pub fn get(cx: &App) -> &Self {
    &cx.global::<Saved>().state
  }

  /// Applies even when it cannot be saved: the user wants to see the other
  /// screen or GPU now. An unreadable file is not overwritten.
  pub fn update(cx: &mut App, change: impl FnOnce(&mut Self)) {
    let saved = cx.global_mut::<Saved>();
    let mut next = saved.state.clone();
    change(&mut next);
    if next == saved.state {
      return;
    }
    let written = saved.path.as_deref().map_or(Ok(()), |path| {
      document::update(path, |document| {
        document::merge_changes(document, &saved.state, &next)
      })
    });
    if let Err(error) = written {
      tracing::error!(%error, "could not save the view state");
    }
    saved.state = next;
    cx.refresh_windows();
  }
}

#[cfg(test)]
mod tests {
  use serde_json::{Value, json};

  use super::*;

  #[test]
  fn the_view_state_of_1_x_is_used_and_the_rest_of_it_kept() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("store.json");
    let saved_by_1_x = json!({
      "display": "systemSpecifications",
      "sideMenuOpen": true,
      "selectedGpuId": "pci:0000:01:00.0",
      "performancePanelColumns": 3,
    });
    std::fs::write(&path, saved_by_1_x.to_string()).unwrap();

    let state: ViewState = document::read(&path).unwrap();
    assert_eq!(state.screen, Screen::Specifications);
    assert!(state.menu_open);
    assert_eq!(state.selected_gpu.as_deref(), Some("pci:0000:01:00.0"));

    let next = ViewState {
      menu_open: false,
      ..state.clone()
    };
    document::update(&path, |document| {
      document::merge_changes(document, &state, &next)
    })
    .unwrap();
    let mut expected = saved_by_1_x;
    expected["sideMenuOpen"] = false.into();
    let written: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(written, expected);
  }

  /// 1.x starts with `dashboard`, a screen this app does not have.
  #[test]
  fn an_unknown_screen_opens_the_first_one() {
    let state: ViewState =
      serde_json::from_value(json!({ "display": "dashboard" })).unwrap();
    assert_eq!(state, ViewState::default());
  }

  #[test]
  fn the_insights_tab_of_1_x_is_opened_or_history() {
    let tab = |name: &str| {
      let saved = json!({ "insightDisplayTarget": name });
      serde_json::from_value::<ViewState>(saved)
        .unwrap()
        .insights_tab
    };
    assert_eq!(tab("cooling"), Tab::Cooling);
    assert_eq!(tab("main"), Tab::History);
    // A GPU has a tab of its own in 1.x, saved under the name of the GPU.
    assert_eq!(tab("NVIDIA GeForce RTX 5080"), Tab::History);
  }
}
