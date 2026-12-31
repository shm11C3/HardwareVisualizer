//! Beside the drives: a button that looks for them again, and why the health of
//! some could not be read.

use gpui::{App, Div, Entity, FontWeight, ParentElement, Styled, div, prelude::*, px};
use gpui_component::{Disableable, button::Button, live_region::LiveRegion};
use hardviz_core::models::{ExternalComponentReasonKind, hardware::StorageHealthStatus};

use super::{
  settings::{Guide, guide_button},
  specifications::health_look,
};
use crate::{
  appearance::theme::{Palette, color},
  backend::{Backend, StorageCheck, StorageHealth},
  monitoring::live::{DrivesFound, Inventory, Loadable},
  text::i18n::{Text, message, t},
  ui::{
    icon::icon,
    label::heading_label,
    parts::{announced_note, note},
  },
};

pub fn heading(inventory: &Entity<Inventory>, cx: &App) -> Div {
  let state = inventory.read(cx);
  let health = state.storage_health.ready();
  let is_off = !Backend::get(cx).has_archive()
    || health.is_some_and(|health| health.check == StorageCheck::Off);
  let refresh = &state.drive_refresh;
  let inventory = inventory.clone();
  div().mt_2().child(
    div()
      .flex()
      .flex_wrap()
      .items_center()
      .justify_between()
      .gap_2()
      .child(note(t(cx, Text::StorageHealth), cx))
      .when(!is_off, |row| {
        let is_running = matches!(refresh, Loadable::Loading);
        let button = Button::new("redetect-drives")
          .outline()
          .label(t(cx, Text::RedetectDrives))
          .disabled(is_running)
          .loading(is_running)
          .on_click(move |_, _, cx| {
            inventory.update(cx, |inventory, cx| inventory.refresh_drives(cx));
          });
        row.child(
          div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_end()
            .gap_3()
            .child(outcome(refresh, cx))
            .child(button),
        )
      }),
  )
}

/// How the search ended. A search can end before anyone sees that it began, and
/// find what it found before, so the time tells one from the next.
fn outcome(refresh: &Loadable<Option<DrivesFound>>, cx: &App) -> LiveRegion {
  let palette = Palette::get(cx);
  let (text, hue) = match refresh {
    Loadable::Ready(Some(found)) => (found_text(found, cx), palette.muted_foreground),
    Loadable::Failed => (t(cx, Text::RedetectDrivesFailed).to_owned(), palette.danger),
    Loadable::Loading | Loadable::Ready(None) => (String::new(), palette.danger),
  };
  announced_note("redetect-outcome", text, cx).text_color(hue)
}

fn found_text(found: &DrivesFound, cx: &App) -> String {
  let time = found.at.format("%H:%M:%S").to_string();
  match found.count {
    // None can also mean that nothing could look for them.
    0 => message::drive_search_ended(cx, time),
    count => message::drives_found(cx, count as i64, time),
  }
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

/// The names of the drives that the last check found but could not read, without
/// those that are listed by an earlier record.
///
/// Where the system does not tell which drive an unread one is, it is taken for one
/// of the recorded drives that this check did not read either, if there are enough.
pub fn unread(health: &StorageHealth) -> Vec<&str> {
  let StorageCheck::Done { unread, .. } = &health.check else {
    return Vec::new();
  };
  let is_named = |id: &str| unread.iter().any(|d| d.device_ids.iter().any(|i| i == id));
  let records = health
    .records
    .iter()
    .map(|record| record.device_id.as_str());
  let missed = records.clone().filter(|id| was_missed(health, id));
  let candidates = missed.filter(|id| !is_named(id)).count();
  let strangers = unread
    .iter()
    .filter(|drive| drive.device_ids.is_empty())
    .count();
  let listed = unread.iter().filter(|drive| {
    if drive.device_ids.is_empty() {
      return strangers > candidates;
    }
    !records
      .clone()
      .any(|record| drive.device_ids.iter().any(|id| id == record))
  });
  listed.map(|drive| drive.name.as_str()).collect()
}

/// Whether the last check could not read a drive that has an earlier record.
pub fn was_missed(health: &StorageHealth, device_id: &str) -> bool {
  match &health.check {
    StorageCheck::Done { read, .. } => !read.iter().any(|id| id == device_id),
    StorageCheck::Off | StorageCheck::Running => false,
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
            .child(heading_label(name.to_owned(), 3)),
        )
        .child(note(t(cx, label), cx).flex_none()),
    )
    .child(note(t(cx, Text::DriveNotRead), cx).text_color(palette.foreground))
}

/// Why something could not be read and what helps.
fn reason(check: &StorageCheck) -> Option<Text> {
  let StorageCheck::Done {
    smartctl, unread, ..
  } = check
  else {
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
  use crate::backend::{Unread, demo};

  fn done(
    smartctl: Option<ExternalComponentReasonKind>,
    unread: &[&str],
  ) -> StorageCheck {
    let unread = unread.iter().map(|name| drive(name, &[])).collect();
    StorageCheck::Done {
      smartctl,
      read: Vec::new(),
      unread,
    }
  }

  fn drive(name: &str, device_ids: &[&str]) -> Unread {
    Unread {
      name: name.to_owned(),
      device_ids: device_ids.iter().map(ToString::to_string).collect(),
    }
  }

  #[gpui::test]
  fn a_search_that_read_no_drive_does_not_say_there_is_none(
    cx: &mut gpui::TestAppContext,
  ) {
    cx.update(|cx| {
      cx.set_global(crate::saved::settings::Settings::in_memory());
      let at = crate::clock::local_now();
      let text = |count| found_text(&DrivesFound { count, at }, cx);
      assert!(text(0).starts_with("Search finished, no drive read ("));
      assert!(text(1).starts_with("1 drive found ("));
    });
  }

  #[test]
  fn a_drive_with_an_earlier_record_is_listed_once() {
    let mut health = demo::storage_health();
    let ids: Vec<_> = health.records.iter().map(|r| r.device_id.clone()).collect();
    let [first, second] = [ids[0].as_str(), ids[1].as_str()];
    let new = drive("New", &["storage:new"]);
    let known = drive("Known", &["storage:other", second]);
    let (sda, sdb) = (drive("/dev/sda", &[]), drive("/dev/sdb", &[]));
    let cases: [(&[&str], Vec<Unread>, &[&str]); 6] = [
      (&[first], vec![known.clone()], &[]),
      (&[first], vec![known.clone(), new], &["New"]),
      (&[first], vec![sda.clone()], &[]),
      (&[first, second], vec![sda.clone()], &["/dev/sda"]),
      // The recorded drive is the known one, so the other is new.
      (&[first], vec![known, sda.clone()], &["/dev/sda"]),
      (&[], vec![sda, sdb], &[]),
    ];
    for (read, drives, listed) in cases {
      health.check = StorageCheck::Done {
        smartctl: None,
        read: read.iter().map(ToString::to_string).collect(),
        unread: drives,
      };
      assert_eq!(unread(&health), listed, "{:?}", health.check);
      assert_eq!(was_missed(&health, second), !read.contains(&second));
    }
  }

  #[test]
  fn a_search_that_found_only_unreadable_drives_did_not_fail() {
    let missing = Some(ExternalComponentReasonKind::Missing);
    assert!(done(None, &["Example HDD"]).explains_nothing_read());
    assert!(done(missing, &[]).explains_nothing_read());
    for check in [StorageCheck::Off, StorageCheck::Running, done(None, &[])] {
      assert!(!check.explains_nothing_read());
    }
    // Then a failure is one of saving what was read.
    let read = StorageCheck::Done {
      smartctl: missing,
      read: vec!["storage:one".to_owned()],
      unread: vec![drive("Example HDD", &[])],
    };
    assert!(!read.explains_nothing_read());
  }

  #[test]
  fn a_drive_that_could_not_be_read_was_found_too() {
    let mut check = demo::storage_health().check;
    assert_eq!(check.drives_found(), 2);
    if let StorageCheck::Done { unread, .. } = &mut check {
      unread.push(drive("Example HDD", &[]));
    }
    assert_eq!(check.drives_found(), 3);
    assert_eq!(StorageCheck::Running.drives_found(), 0);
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
