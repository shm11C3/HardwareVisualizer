//! Beside the drives: a button that looks for them again, and why the health of
//! some could not be read.

use gpui::{
  App, Div, Entity, FontWeight, ParentElement, SharedString, Styled, div, prelude::*, px,
};
use gpui_component::{Disableable, button::Button};
use hardviz_core::models::{ExternalComponentReasonKind, hardware::StorageHealthStatus};

use super::{
  settings::{Guide, guide_button},
  specifications::health_look,
};
use crate::{
  backend::{Backend, StorageCheck, StorageHealth},
  i18n::{Text, t},
  live::{Inventory, Loadable},
  theme::{Palette, color},
  ui::{icon::icon, parts::note},
};

pub fn heading(inventory: &Entity<Inventory>, cx: &App) -> Div {
  let state = inventory.read(cx);
  let health = state.storage_health.ready();
  let is_off = !Backend::get(cx).has_archive()
    || health.is_some_and(|health| health.check == StorageCheck::Off);
  let refresh = &state.drive_refresh;
  let inventory = inventory.clone();
  div()
    .mt_2()
    .child(
      div()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap_2()
        .child(note(t(cx, Text::StorageHealth), cx))
        .when(!is_off, |row| {
          let is_running = matches!(refresh, Loadable::Loading);
          row.child(
            Button::new("redetect-drives")
              .outline()
              .label(t(cx, Text::RedetectDrives))
              .disabled(is_running)
              .loading(is_running)
              .on_click(move |_, _, cx| {
                inventory.update(cx, |inventory, cx| inventory.refresh_drives(cx));
              }),
          )
        }),
    )
    .when(refresh.is_failed(), |part| {
      let failed = t(cx, Text::RedetectDrivesFailed);
      part.child(note(failed, cx).text_color(Palette::get(cx).danger))
    })
}

/// What stands in for the drives when none has a record. `None` when the unread
/// drives already say why.
pub fn no_records(check: &StorageCheck) -> Option<Text> {
  match check {
    StorageCheck::Off => Some(Text::DriveCheckOff),
    StorageCheck::Running => Some(Text::DriveCheckRunning),
    StorageCheck::Done { unread, .. } if unread.is_empty() => {
      Some(Text::StorageHealthNone)
    }
    StorageCheck::Done { .. } => None,
  }
}

/// The drives that the last check found but could not read.
pub fn unread(health: &StorageHealth) -> &[String] {
  match &health.check {
    StorageCheck::Done { unread, .. } => unread,
    StorageCheck::Off | StorageCheck::Running => &[],
  }
}

pub fn unread_card(name: &str, cx: &App) -> Div {
  let (symbol, hue, label) = health_look(StorageHealthStatus::Unknown);
  let palette = Palette::get(cx);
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
            .child(SharedString::from(name.to_owned())),
        )
        .child(note(t(cx, label), cx).flex_none()),
    )
    .child(note(t(cx, Text::DriveNotRead), cx).text_color(palette.foreground))
}

/// Why something could not be read and what helps.
fn reason(check: &StorageCheck) -> Option<Text> {
  let StorageCheck::Done { smartctl, unread } = check else {
    return None;
  };
  match smartctl {
    Some(ExternalComponentReasonKind::Missing) => Some(Text::SmartctlMissing),
    Some(ExternalComponentReasonKind::Permission) => Some(Text::SmartctlPermission),
    Some(
      ExternalComponentReasonKind::Misconfigured | ExternalComponentReasonKind::Failed,
    ) => Some(Text::SmartctlFailed),
    None => (!unread.is_empty()).then_some(Text::DriveNoSource),
  }
}

pub fn next_step(check: &StorageCheck, cx: &App) -> Option<Div> {
  let reason = reason(check)?;
  Some(
    div()
      .flex()
      .flex_wrap()
      .items_center()
      .gap_3()
      .child(note(t(cx, reason), cx).max_w(px(640.)))
      .child(guide_button(
        "smartctl-guide",
        Text::SmartctlGuide,
        Guide::Smartctl,
        cx,
      )),
  )
}

#[cfg(test)]
mod tests {
  use super::*;

  fn done(
    smartctl: Option<ExternalComponentReasonKind>,
    unread: &[&str],
  ) -> StorageCheck {
    let unread = unread.iter().map(ToString::to_string).collect();
    StorageCheck::Done { smartctl, unread }
  }

  #[test]
  fn a_drive_that_could_not_be_read_has_a_reason_and_a_next_step() {
    use ExternalComponentReasonKind::{Failed, Misconfigured, Missing, Permission};
    for (smartctl, text) in [
      (Some(Missing), Text::SmartctlMissing),
      (Some(Permission), Text::SmartctlPermission),
      (Some(Misconfigured), Text::SmartctlFailed),
      (Some(Failed), Text::SmartctlFailed),
      (None, Text::DriveNoSource),
    ] {
      let check = done(smartctl, &["Example HDD"]);
      assert_eq!(reason(&check), Some(text));
      assert_eq!(no_records(&check), None);
    }
    // Some values of a drive that was read are missing.
    let partly = done(Some(Missing), &[]);
    assert_eq!(reason(&partly), Some(Text::SmartctlMissing));
  }

  #[test]
  fn no_drives_is_told_apart_from_not_looked_yet() {
    for (check, text) in [
      (StorageCheck::Off, Text::DriveCheckOff),
      (StorageCheck::Running, Text::DriveCheckRunning),
      (done(None, &[]), Text::StorageHealthNone),
    ] {
      assert_eq!(no_records(&check), Some(text));
      assert_eq!(reason(&check), None);
    }
  }
}
