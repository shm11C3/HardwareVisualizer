//! How the user left the app, in the `store.json` of HardwareVisualizer 1.x.

use std::path::{Path, PathBuf};

use gpui::{App, Context, Global};
use hardviz_product_analytics::PerformanceView;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
  insights::{
    activity::Reach, cooling_timeline::CoolingPeriod, history::Period,
    storage_history::HealthPeriod, volume_capacity::CapacityPeriod,
  },
  monitoring::panels,
  saved::document::{self, or_default},
  views::{
    insights::Tab, monitor::PowerMode, performance::View, process_table::Sort,
    sensors::Group, shell::Screen,
  },
};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ViewState {
  #[serde(rename = "display", deserialize_with = "or_default")]
  pub screen: Screen,
  /// The cards of the Dashboard of 1.x, and `title` unless the titles are hidden.
  #[serde(rename = "dashboardVisibleItems", deserialize_with = "or_default")]
  dashboard_items: Option<Vec<String>>,
  #[serde(rename = "sideMenuOpen", deserialize_with = "or_default")]
  pub menu_open: bool,
  /// Core's id of the GPU the live screen shows.
  #[serde(rename = "selectedGpuId", deserialize_with = "or_default")]
  pub selected_gpu: Option<String>,
  /// Shows where the usage of each GPU comes from.
  #[serde(rename = "showGpuUsageSource", deserialize_with = "or_default")]
  pub gpu_source: bool,
  /// 1.x also has tabs this app shows as part of History.
  #[serde(rename = "insightDisplayTarget", deserialize_with = "or_default")]
  pub insights_tab: Tab,
  /// 1.x has a period of its own for each chart instead.
  #[serde(rename = "insightHistoryPeriod", deserialize_with = "or_default")]
  pub history_period: Period,
  #[serde(rename = "periodWorkload", deserialize_with = "or_default")]
  pub activity_reach: Reach,
  /// Whose readings Activity shows, by name because the history has no other id.
  #[serde(rename = "workloadGpuName", deserialize_with = "or_default")]
  pub activity_gpu: Option<String>,
  #[serde(rename = "coolingInsightPeriod", deserialize_with = "or_default")]
  pub cooling_period: CoolingPeriod,
  /// Core's id of the drive that is open on the Storage tab.
  #[serde(rename = "selectedStorageDeviceId", deserialize_with = "or_default")]
  pub selected_drive: Option<String>,
  #[serde(rename = "storageInsightPeriod", deserialize_with = "or_default")]
  pub health_period: HealthPeriod,
  #[serde(rename = "storageCapacityPeriod", deserialize_with = "or_default")]
  pub capacity_period: CapacityPeriod,
  /// Shows the load of each logical processor over the last minute.
  #[serde(rename = "perCoreGraphs", deserialize_with = "or_default")]
  pub core_graphs: bool,
  /// 1.x also has a compact view, which is the mini monitor here.
  #[serde(rename = "performanceLayoutPreset", deserialize_with = "or_default")]
  pub performance_view: View,
  #[serde(
    rename = "performanceMonitorPowerMode",
    deserialize_with = "or_default"
  )]
  pub monitor_power: PowerMode,
  /// `None` until the user sorts the live processes.
  #[serde(rename = "processSort", deserialize_with = "or_default")]
  pub process_sort: Option<Sort>,
  /// Adds up the live processes of the same name.
  #[serde(rename = "processesByApp", deserialize_with = "or_default")]
  pub processes_by_app: bool,
  /// `None` until the user folds or opens one.
  #[serde(rename = "foldedSensorGroups", deserialize_with = "or_default")]
  folded_sensors: Option<Vec<Group>>,
  /// `None` until the user changes something about the panels.
  #[serde(rename = "performancePanels", deserialize_with = "or_default")]
  panels: Option<panels::Layout>,
  #[serde(rename = "performanceCustomLayout", deserialize_with = "or_default")]
  panels_of_1_x: Option<panels::LayoutV1>,
  #[serde(
    rename = "performanceDiscoveredPanels",
    deserialize_with = "or_default"
  )]
  seen_in_1_x: panels::Discovered,
  /// 1.x keeps this in physical pixels in a file of its own, see
  /// [`crate::window::placement::take_over`].
  #[serde(rename = "windowPlacement", deserialize_with = "or_default")]
  pub window: Option<Placement>,
  /// `Some(false)` in full screen, which 1.x saves this way.
  #[serde(rename = "window_decorated", deserialize_with = "or_default")]
  is_decorated: Option<bool>,
  /// Whether the mini monitor is open instead of the usual window.
  #[serde(rename = "performanceCompactExpanded", deserialize_with = "or_default")]
  is_mini: bool,
  #[serde(rename = "miniMonitorPlacement", deserialize_with = "or_default")]
  pub mini_window: Option<Placement>,
  /// The tag of the newer version that the user has been told of.
  #[serde(rename = "announcedUpdate", deserialize_with = "or_default")]
  pub announced_update: Option<String>,
}

/// Where the window was when it was closed, in logical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Placement {
  pub x: f32,
  pub y: f32,
  pub width: f32,
  pub height: f32,
  pub maximized: bool,
  /// The display that the position is on.
  #[serde(default)]
  pub display: Option<Uuid>,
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
    let state = path.as_deref().map_or_else(Self::default, Self::read);
    cx.set_global(Saved { state, path });
  }

  pub fn read(path: &Path) -> Self {
    document::read(path).unwrap_or_else(|error| {
      tracing::error!(%error, "could not read the view state");
      Self::default()
    })
  }

  /// Calls `follow` now and after every change.
  pub fn follow(cx: &mut App, follow: fn(&mut App)) {
    follow(cx);
    cx.observe_global::<Saved>(follow).detach();
  }

  /// Calls `changed` after every change.
  pub fn observe<T: 'static>(
    cx: &mut Context<T>,
    mut changed: impl FnMut(&mut T, &mut Context<T>) + 'static,
  ) {
    cx.observe_global::<Saved>(move |this, cx| changed(this, cx))
      .detach();
  }

  pub fn get(cx: &App) -> &Self {
    &cx.global::<Saved>().state
  }

  /// 1.x opens it only on its Performance screen.
  pub fn is_mini(&self) -> bool {
    self.is_mini && self.screen == Screen::Performance
  }

  pub fn is_full_screen(&self) -> bool {
    self.is_decorated == Some(false)
  }

  pub fn set_full_screen(&mut self, is_full_screen: bool) {
    if self.is_full_screen() != is_full_screen {
      self.is_decorated = Some(!is_full_screen);
    }
  }

  /// The mini monitor counts as the compact view of 1.x, which it replaces.
  pub fn reported_view(&self) -> PerformanceView {
    if self.is_mini() {
      return PerformanceView::Compact;
    }
    match self.performance_view {
      View::Panels => PerformanceView::Panels,
      View::Monitor => PerformanceView::Monitor,
    }
  }

  /// 1.x has the switch on its Dashboard. It also hides the titles of Performance and
  /// System Specifications.
  pub fn hid_titles_in_1_x(&self) -> bool {
    let items = self.dashboard_items.as_ref();
    items.is_some_and(|items| !items.iter().any(|item| item == "title"))
  }

  pub fn set_mini(&mut self, is_mini: bool) {
    self.is_mini = is_mini;
    if is_mini {
      self.screen = Screen::Performance;
    }
  }

  /// Until the user changes something, they are as 1.x left them.
  pub fn panels(&self) -> panels::Layout {
    self.panels.clone().unwrap_or_else(|| {
      let old = self.panels_of_1_x.as_ref();
      old.map_or_else(panels::Layout::default, |old| {
        old.convert(&self.seen_in_1_x)
      })
    })
  }

  pub fn change_panels(cx: &mut App, change: impl FnOnce(&mut panels::Layout)) {
    Self::update(cx, |state| {
      let mut panels = state.panels();
      change(&mut panels);
      state.panels = Some(panels);
    });
  }

  /// The panels of a backup.
  pub fn restore_panels(panels: serde_json::Value, cx: &mut App) {
    match serde_json::from_value(panels) {
      Ok(panels) => Self::update(cx, |state| state.panels = Some(panels)),
      Err(error) => tracing::warn!(%error, "could not use the panels of a backup"),
    }
  }

  pub fn folded_sensors(&self) -> Vec<Group> {
    self.folded_sensors.clone().unwrap_or_else(|| {
      let old = self.panels_of_1_x.as_ref();
      old.map_or_else(Vec::new, panels::LayoutV1::folded_sensors)
    })
  }

  pub fn fold_sensors(cx: &mut App, group: Group, is_folded: bool) {
    Self::update(cx, |state| {
      let mut folded = state.folded_sensors();
      folded.retain(|other| *other != group);
      if is_folded {
        folded.push(group);
      }
      state.folded_sensors = Some(folded);
    });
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
  use crate::monitoring::panels::Panel;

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

  #[test]
  fn the_panels_of_1_x_are_used_until_the_user_changes_them() {
    let saved = json!({
      "performanceCustomLayout": {
        "order": ["power", "usageGraphs"],
        "visible": ["power"],
      },
      "performanceDiscoveredPanels": ["usageGraphs"],
    });
    let mut state: ViewState = serde_json::from_value(saved).unwrap();
    let panels = state.panels();
    assert_eq!(panels.order()[..2], [Panel::Power, Panel::Usage]);
    assert!(!panels.is_visible(Panel::Usage));
    let all = [Group::Cpu, Group::Motherboard, Group::Devices];
    assert_eq!(state.folded_sensors(), all);

    state.panels = Some(panels::Layout::default());
    state.folded_sensors = Some(Vec::new());
    assert!(state.panels().is_visible(Panel::Usage));
    assert_eq!(state.folded_sensors(), []);
  }

  #[test]
  fn the_titles_are_hidden_when_they_were_in_1_x() {
    let hid_titles = |saved| {
      let state: ViewState = serde_json::from_value(saved).unwrap();
      state.hid_titles_in_1_x()
    };
    assert!(!hid_titles(json!({})));
    let shown = json!({ "dashboardVisibleItems": ["cpu", "title"] });
    assert!(!hid_titles(shown));
    assert!(hid_titles(
      json!({ "dashboardVisibleItems": ["cpu", "gpu"] })
    ));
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
    assert_eq!(tab("storage"), Tab::Storage);
    assert_eq!(tab("main"), Tab::History);
    // A GPU has a tab of its own in 1.x, saved under the name of the GPU.
    assert_eq!(tab("NVIDIA GeForce RTX 5080"), Tab::History);
  }
}
