//! The histories that a restore or an update replaced, to go back to or to delete.

use gpui::{
  App, Context, Entity, IntoElement, ParentElement, Render, Styled, Subscription, Task,
  WeakEntity, Window, div, prelude::*,
};
use gpui_component::{
  Disableable, WindowExt,
  button::{Button, ButtonVariants},
  dialog::DialogFooter,
};
use hardviz_persistence::backup::{KeptHistory, KeptReason};

use super::{backups::BackupSettings, row};
use crate::{
  backend::Backend,
  format,
  i18n::{Text, language, message, t},
  live::Loadable,
  theme::Palette,
  ui::parts::{load_failure, note},
};

/// Shown only while there is one.
pub struct KeptHistories {
  kept: Loadable<Vec<KeptHistory>>,
  /// Does the restore, and one at a time.
  backups: Entity<BackupSettings>,
  is_removing: bool,
  has_failed: bool,
  reading: Option<Task<()>>,
  _backups_changed: Subscription,
}

impl KeptHistories {
  pub fn new(backups: Entity<BackupSettings>, cx: &mut Context<Self>) -> Self {
    let mut view = Self {
      kept: Loadable::Loading,
      _backups_changed: cx.observe(&backups, |_, _, cx| cx.notify()),
      backups,
      is_removing: false,
      has_failed: false,
      reading: None,
    };
    // New ones appear only with a restart. Rows that appear while Settings is shown
    // would push away the part that a link has opened.
    view.read(cx);
    view
  }

  fn read(&mut self, cx: &mut Context<Self>) {
    let fetch = Backend::get(cx).kept_histories();
    self.reading = Some(cx.spawn(async move |this, cx| {
      let kept = fetch.settle().await;
      let _ = this.update(cx, |this, cx| {
        this.kept = kept.map_or_else(
          |error| {
            tracing::warn!(%error, "could not look for earlier histories");
            Loadable::Failed
          },
          Loadable::Ready,
        );
        cx.notify();
      });
    }));
  }

  fn remove(&mut self, removed: KeptHistory, cx: &mut Context<Self>) {
    if self.is_removing {
      return;
    }
    self.is_removing = true;
    self.has_failed = false;
    cx.notify();
    let removal = Backend::get(cx).remove_kept_history(removed.path.clone());
    cx.spawn(async move |this, cx| {
      let result = removal.settle().await;
      let _ = this.update(cx, |this, cx| {
        this.is_removing = false;
        match result {
          Ok(()) => {
            if let Loadable::Ready(kept) = &mut this.kept {
              kept.retain(|kept| *kept != removed);
            }
          }
          Err(error) => {
            tracing::error!(%error, "an earlier history was not removed");
            this.has_failed = true;
            // A part of it may be gone.
            this.read(cx);
          }
        }
        cx.notify();
      });
    })
    .detach();
  }
}

fn describe(kept: &KeptHistory, cx: &App) -> String {
  let at = kept.at.with_timezone(&chrono::Local);
  let date = at.format(language(cx).date_pattern());
  let (date, size) = (
    format!("{date} {}", at.format("%H:%M")),
    format::file_size(kept.bytes),
  );
  match kept.reason {
    KeptReason::Restore => message::kept_restore(cx, date, size),
    KeptReason::Upgrade => message::kept_upgrade(cx, date, size),
    KeptReason::Unopened => message::kept_unopened(cx, date, size),
  }
}

fn confirm(
  view: WeakEntity<KeptHistories>,
  kept: KeptHistory,
  window: &mut Window,
  cx: &mut App,
) {
  let consequence = t(cx, Text::KeptRemoveConsequence);
  let description = format!("{}\n\n{consequence}", describe(&kept, cx));
  window.open_alert_dialog(cx, move |dialog, _, cx| {
    let (view, kept) = (view.clone(), kept.clone());
    dialog
      .title(t(cx, Text::KeptRemoveConfirm))
      .description(description.clone())
      .footer(
        DialogFooter::new()
          .child(
            Button::new("keep-kept-history")
              .outline()
              .label(t(cx, Text::Cancel))
              .on_click(|_, window, cx| window.close_dialog(cx)),
          )
          .child(
            Button::new("remove-kept-history-now")
              .danger()
              .label(t(cx, Text::Delete))
              .on_click(move |_, window, cx| {
                window.close_dialog(cx);
                let kept = kept.clone();
                let _ = view.update(cx, |view, cx| view.remove(kept, cx));
              }),
          ),
      )
  });
}

impl Render for KeptHistories {
  fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
    let kept = match &self.kept {
      Loadable::Loading => return div(),
      Loadable::Ready(kept) if kept.is_empty() => return div(),
      Loadable::Ready(kept) => kept,
      Loadable::Failed => {
        return row(Text::KeptHistories, None, gpui::Empty, cx).child(load_failure(
          "retry-kept-histories",
          Text::KeptUnknown,
          cx.listener(|this, _, _, cx| this.read(cx)),
          cx,
        ));
      }
    };
    let can_restore = !self.is_removing && self.backups.read(cx).can_restore(cx);
    let can_remove = !self.is_removing && Backend::get(cx).has_archive();
    let rows = kept.iter().enumerate().map(|(index, kept)| {
      let description = describe(kept, cx);
      let button = |id, text| {
        let text = t(cx, text);
        Button::new((id, index))
          .outline()
          .label(text)
          .accessibility_label(format!("{text} {description}"))
      };
      let restore = (kept.reason != KeptReason::Unopened).then(|| {
        let file = kept.path.clone();
        button("restore-kept-history", Text::Restore)
          .disabled(!can_restore)
          .on_click(cx.listener(move |view, _, window, cx| {
            let file = file.clone();
            view
              .backups
              .update(cx, |backups, cx| backups.open(file, window, cx));
          }))
      });
      let (view, removed) = (cx.weak_entity(), kept.clone());
      let remove = button("remove-kept-history", Text::KeptRemove)
        .disabled(!can_remove)
        .on_click(move |_, window, cx| {
          confirm(view.clone(), removed.clone(), window, cx);
        });
      div()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap_3()
        .child(note(description.clone(), cx))
        .child(div().flex().gap_3().children(restore).child(remove))
    });
    row(
      Text::KeptHistories,
      Some(Text::KeptHistoriesHint),
      gpui::Empty,
      cx,
    )
    .child(div().w_full().flex().flex_col().gap_3().children(rows))
    .when(self.has_failed, |row| {
      row.child(
        note(t(cx, Text::KeptRemoveFailed), cx)
          .w_full()
          .text_color(Palette::get(cx).danger),
      )
    })
  }
}
