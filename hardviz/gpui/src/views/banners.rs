//! Bars above a screen that say what does not work and where to change it.

use gpui::{
  AnyElement, App, Div, FontWeight, Global, IntoElement, ParentElement, Role,
  SharedString, Stateful, Styled, div, prelude::*, px,
};
use gpui_component::{
  Sizable,
  button::{Button, ButtonVariants},
};
use hardviz_core::models::{
  ExternalComponent, ExternalComponentGuidanceCandidate, ExternalComponentUsage,
};

use super::{
  performance::View,
  sensors::Group,
  shell::{ShowCompatibilityReport, ShowSensorSettings},
};
use crate::{
  appearance::theme::Palette,
  monitoring::{
    live::Live,
    panels::Panel,
    sensor_setup::{Run, SensorSetup},
  },
  saved::{settings::Settings, view_state::ViewState},
  text::i18n::{Text, message, t},
  ui::icon::{Icon, icon},
};

/// Hidden until the next start.
#[derive(Default)]
struct SensorNotice {
  is_dismissed: bool,
}

impl Global for SensorNotice {}

fn banner(
  id: &'static str,
  title: Text,
  body: SharedString,
  buttons: impl IntoIterator<Item = Button>,
  dismiss: Button,
  cx: &App,
) -> Stateful<Div> {
  let palette = Palette::get(cx);
  let title = t(cx, title);
  let close = t(cx, Text::Close);
  div()
    .id(id)
    .role(Role::Status)
    .aria_label(title)
    .aria_description(body.clone())
    .flex()
    .flex_none()
    .items_start()
    .gap_3()
    .px_6()
    .py_3()
    .bg(palette.muted)
    .child(icon(Icon::Warning, px(20.), palette.foreground))
    .child(
      div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .gap_1()
        .text_size(px(14.))
        .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
        .child(body)
        .child(
          div()
            .flex()
            .flex_wrap()
            .gap_2()
            .pt_1()
            .children(buttons.into_iter().map(Sizable::small)),
        ),
    )
    .child(
      dismiss
        .ghost()
        .small()
        .icon(gpui_component::Icon::default().path("icons/close.svg"))
        .tooltip(close)
        .accessibility_label(close),
    )
}

/// Says that the app does not run as administrator although the user wants it to.
#[cfg(windows)]
pub fn elevation(cx: &App) -> Option<AnyElement> {
  use crate::startup::elevation;

  let turn_off = Button::new("elevation-off")
    .outline()
    .label(t(cx, Text::TurnOffSetting))
    .on_click(|_, _, cx| {
      Settings::update(cx, |values| values.elevated_startup_mode = false);
    });
  elevation::has_notice(cx).then(|| {
    banner(
      "elevation-notice",
      Text::ElevationNotApplied,
      t(cx, Text::ElevatedStartupRefused).into(),
      [turn_off],
      Button::new("dismiss-elevation").on_click(|_, _, cx| elevation::dismiss_notice(cx)),
      cx,
    )
    .into_any_element()
  })
}

#[cfg(not(windows))]
pub fn elevation(_: &App) -> Option<AnyElement> {
  None
}

fn hide(cx: &mut App) {
  cx.default_global::<SensorNotice>().is_dismissed = true;
  cx.refresh_windows();
}

fn needs_pawnio(candidate: &ExternalComponentGuidanceCandidate) -> bool {
  candidate.component == ExternalComponent::Pawnio
}

/// Says on Performance which of its readings need the sensor service or PawnIO. Core
/// names them only while nothing else provides the reading.
pub fn sensors(live: &Live, cx: &App) -> Option<AnyElement> {
  let state = ViewState::get(cx);
  let is_dismissed = cx
    .try_global::<SensorNotice>()
    .is_some_and(|notice| notice.is_dismissed);
  // The settings say how a setup goes on, and that the app has to start again.
  let was_set_up = cx
    .try_global::<SensorSetup>()
    .is_some_and(|setup| setup.run != Run::NotStarted);
  if is_dismissed || was_set_up || state.performance_view != View::Panels {
    return None;
  }
  let shows_motherboard = state.panels().is_visible(Panel::Sensors)
    && !state.folded_sensors().contains(&Group::Motherboard);
  let acknowledged = &Settings::get(cx).values().external_component_guidance;
  let candidates = &live.latest.as_ref()?.external_component_guidance_candidates;
  let missing: Vec<_> = candidates
    .iter()
    .filter(|candidate| needs_pawnio(candidate))
    .filter(|candidate| !acknowledged.acknowledged_keys.contains(&candidate.key))
    .filter_map(|candidate| {
      let name = match candidate.usage {
        ExternalComponentUsage::CpuPackageTemperature => Text::MissingCpuTemperature,
        ExternalComponentUsage::MotherboardSensors if shows_motherboard => {
          Text::MissingMotherboardSensors
        }
        _ => return None,
      };
      Some((candidate.key.clone(), t(cx, name)))
    })
    .collect();
  if missing.is_empty() {
    return None;
  }
  let (keys, names): (Vec<_>, Vec<_>) = missing.into_iter().unzip();
  let open = Button::new("open-sensor-settings")
    .outline()
    .label(t(cx, Text::OpenSensorSettings))
    .on_click(|_, window, cx| {
      window.dispatch_action(Box::new(ShowSensorSettings), cx);
    });
  let report = Button::new("open-compatibility-report")
    .outline()
    .label(t(cx, Text::CompatibilityReport))
    .on_click(|_, window, cx| {
      window.dispatch_action(Box::new(ShowCompatibilityReport), cx);
    });
  let never = Button::new("never-show-sensor-notice")
    .ghost()
    .label(t(cx, Text::NeverShowAgain))
    .on_click(move |_, _, cx| {
      Settings::update(cx, |values| {
        let guidance = &mut values.external_component_guidance;
        guidance.acknowledged_keys.extend(keys.iter().cloned());
      });
      // Showing more readings would bring it back at once.
      hide(cx);
    });
  let detail = message::sensors_missing_detail(cx, names.join(" / "));
  let banner = banner(
    "sensor-notice",
    Text::SensorsMissing,
    format!("{detail}\n{}", t(cx, Text::SensorsMissingReport)).into(),
    [open, report, never],
    Button::new("dismiss-sensor-notice").on_click(|_, _, cx| hide(cx)),
    cx,
  );
  Some(banner.into_any_element())
}
