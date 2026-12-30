//! Product Analytics as the frontend sees it (ADR 0028). The crate that owns the
//! contract is part of Core and does not know Specta (ADR 0033), so the types that
//! cross the IPC boundary are repeated here. The conversions are exhaustive matches:
//! a name on one side only does not compile, or cannot be sent.

use hardviz_product_analytics as product;
use hardviz_product_analytics::settings;
use serde::{Deserialize, Serialize};
use specta::Type;

/// Analytics Consent state persisted in `settings.json` (ADR 0028).
#[derive(Debug, Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Type)]
#[serde(rename_all = "camelCase")]
pub enum ProductAnalyticsConsent {
  Undecided,
  Granted,
  Declined,
}

impl From<settings::ProductAnalyticsConsent> for ProductAnalyticsConsent {
  fn from(consent: settings::ProductAnalyticsConsent) -> Self {
    match consent {
      settings::ProductAnalyticsConsent::Undecided => Self::Undecided,
      settings::ProductAnalyticsConsent::Granted => Self::Granted,
      settings::ProductAnalyticsConsent::Declined => Self::Declined,
    }
  }
}

/// The choice a user makes on the consent dialog or the Settings switch.
#[derive(Debug, Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Type)]
#[serde(rename_all = "camelCase")]
pub enum ProductAnalyticsDecision {
  Granted,
  Declined,
}

impl From<ProductAnalyticsDecision> for settings::ProductAnalyticsDecision {
  fn from(decision: ProductAnalyticsDecision) -> Self {
    match decision {
      ProductAnalyticsDecision::Granted => Self::Granted,
      ProductAnalyticsDecision::Declined => Self::Declined,
    }
  }
}

/// One enumerated screen view or capability use. It carries no payload
/// beyond its name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum ProductEvent {
  ScreenView(Screen),
  Capability(Capability),
}

impl From<ProductEvent> for product::ProductEvent {
  fn from(event: ProductEvent) -> Self {
    match event {
      ProductEvent::ScreenView(screen) => Self::ScreenView(screen.into()),
      ProductEvent::Capability(capability) => Self::Capability(capability.into()),
    }
  }
}

/// Mirrors the frontend `SelectedDisplayType`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum Screen {
  Dashboard,
  Performance,
  SystemSpecifications,
  Usage,
  CpuDetail,
  Insights,
  Settings,
}

impl From<Screen> for product::Screen {
  fn from(screen: Screen) -> Self {
    match screen {
      Screen::Dashboard => Self::Dashboard,
      Screen::Performance => Self::Performance,
      Screen::SystemSpecifications => Self::SystemSpecifications,
      Screen::Usage => Self::Usage,
      Screen::CpuDetail => Self::CpuDetail,
      Screen::Insights => Self::Insights,
      Screen::Settings => Self::Settings,
    }
  }
}

/// A user-started action, counted when it starts rather than when it
/// succeeds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum Capability {
  HardwareReportExported,
  TrayWidgetOpened,
  ExternalComponentSetupStarted,
  InsightOpened(Insight),
}

impl From<Capability> for product::Capability {
  fn from(capability: Capability) -> Self {
    match capability {
      Capability::HardwareReportExported => Self::HardwareReportExported,
      Capability::TrayWidgetOpened => Self::TrayWidgetOpened,
      Capability::ExternalComponentSetupStarted => Self::ExternalComponentSetupStarted,
      Capability::InsightOpened(insight) => Self::InsightOpened(insight.into()),
    }
  }
}

/// Mirrors the frontend `InsightType`; its `main` tab is `Hardware`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum Insight {
  Hardware,
  Cooling,
  Gpu,
  Process,
  Snapshot,
  Storage,
  Workload,
}

impl From<Insight> for product::Insight {
  fn from(insight: Insight) -> Self {
    match insight {
      Insight::Hardware => Self::Hardware,
      Insight::Cooling => Self::Cooling,
      Insight::Gpu => Self::Gpu,
      Insight::Process => Self::Process,
      Insight::Snapshot => Self::Snapshot,
      Insight::Storage => Self::Storage,
      Insight::Workload => Self::Workload,
    }
  }
}

#[cfg(test)]
mod tests {
  use serde_json::{Value, from_value, json};

  use super::*;

  fn wire_name(event: Value) -> &'static str {
    let event: ProductEvent = from_value(event).unwrap();
    product::ProductEvent::from(event).wire_name()
  }

  #[test]
  fn every_event_of_the_frontend_has_the_name_of_the_contract() {
    for (screen, name) in [
      ("dashboard", "screen_view.dashboard"),
      ("performance", "screen_view.performance"),
      ("systemSpecifications", "screen_view.system_specifications"),
      ("usage", "screen_view.usage"),
      ("cpuDetail", "screen_view.cpu_detail"),
      ("insights", "screen_view.insights"),
      ("settings", "screen_view.settings"),
    ] {
      assert_eq!(wire_name(json!({ "screenView": screen })), name);
    }
    for (capability, name) in [
      (
        "hardwareReportExported",
        "capability.hardware_report_exported",
      ),
      ("trayWidgetOpened", "capability.tray_widget_opened"),
      (
        "externalComponentSetupStarted",
        "capability.external_component_setup_started",
      ),
    ] {
      assert_eq!(wire_name(json!({ "capability": capability })), name);
    }
    for insight in [
      "hardware", "cooling", "gpu", "process", "snapshot", "storage", "workload",
    ] {
      assert_eq!(
        wire_name(json!({ "capability": { "insightOpened": insight } })),
        format!("capability.insight_opened.{insight}")
      );
    }
  }

  #[test]
  fn an_unlisted_event_name_is_rejected_at_the_ipc_boundary() {
    assert!(from_value::<ProductEvent>(json!({ "screenView": "secretScreen" })).is_err());
    assert!(from_value::<ProductEvent>(json!("screen_view.usage")).is_err());
  }

  #[test]
  fn the_choice_keeps_its_meaning() {
    use settings::ProductAnalyticsConsent as Consent;
    use settings::ProductAnalyticsDecision as Decision;

    for (name, decision) in [
      ("granted", Decision::Granted),
      ("declined", Decision::Declined),
    ] {
      let wire: ProductAnalyticsDecision = from_value(json!(name)).unwrap();
      assert_eq!(Decision::from(wire), decision);
    }
    for (consent, name) in [
      (Consent::Undecided, "undecided"),
      (Consent::Granted, "granted"),
      (Consent::Declined, "declined"),
    ] {
      let wire = ProductAnalyticsConsent::from(consent);
      assert_eq!(serde_json::to_value(wire).unwrap(), name);
    }
  }
}
