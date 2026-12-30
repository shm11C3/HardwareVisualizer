//! The old database that a conversion in 1.x left behind.

use gpui::{
  Context, IntoElement, ParentElement, Render, Styled, Task, WeakEntity, Window, div,
  prelude::*,
};
use gpui_component::{
  Disableable, WindowExt,
  button::{Button, ButtonVariants},
  dialog::DialogFooter,
};

use super::row;
use crate::{
  backend::{Backend, OldCopy},
  format,
  i18n::{Text, language, message, t},
  live::Loadable,
  theme::Palette,
  ui::parts::{load_failure, note},
};

/// Shown only while there is one.
pub struct OldCopySetting {
  copy: Loadable<Option<OldCopy>>,
  is_removing: bool,
  has_failed: bool,
  reading: Option<Task<()>>,
}

impl OldCopySetting {
  pub fn new() -> Self {
    Self {
      copy: Loadable::Loading,
      is_removing: false,
      has_failed: false,
      reading: None,
    }
  }

  pub fn read(&mut self, cx: &mut Context<Self>) {
    let fetch = Backend::get(cx).old_copy();
    self.reading = Some(cx.spawn(async move |this, cx| {
      let copy = fetch.settle().await;
      let _ = this.update(cx, |this, cx| {
        this.copy = copy.map_or_else(
          |error| {
            tracing::warn!(%error, "could not look for the old database copy");
            Loadable::Failed
          },
          Loadable::Ready,
        );
        cx.notify();
      });
    }));
  }

  fn remove(&mut self, cx: &mut Context<Self>) {
    if self.is_removing {
      return;
    }
    self.is_removing = true;
    self.has_failed = false;
    cx.notify();
    let removal = Backend::get(cx).remove_old_copy();
    cx.spawn(async move |this, cx| {
      let result = removal.settle().await;
      let _ = this.update(cx, |this, cx| {
        this.is_removing = false;
        if let Err(error) = result {
          tracing::error!(%error, "the old database copy was not removed");
          this.has_failed = true;
        }
        // A part of it may be gone even then.
        this.read(cx);
        cx.notify();
      });
    })
    .detach();
  }
}

fn confirm(
  view: WeakEntity<OldCopySetting>,
  size: String,
  window: &mut Window,
  cx: &mut gpui::App,
) {
  window.open_alert_dialog(cx, move |dialog, _, cx| {
    let view = view.clone();
    dialog
      .title(t(cx, Text::OldCopyConfirm))
      .description(message::old_copy_consequence(cx, &size))
      .footer(
        DialogFooter::new()
          .child(
            Button::new("keep-old-copy")
              .outline()
              .label(t(cx, Text::Cancel))
              .on_click(|_, window, cx| window.close_dialog(cx)),
          )
          .child(
            Button::new("remove-old-copy-now")
              .danger()
              .label(t(cx, Text::Remove))
              .on_click(move |_, window, cx| {
                window.close_dialog(cx);
                let _ = view.update(cx, |view, cx| view.remove(cx));
              }),
          ),
      )
  });
}

impl Render for OldCopySetting {
  fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
    let copy = match self.copy {
      Loadable::Ready(Some(copy)) => copy,
      Loadable::Loading | Loadable::Ready(None) => return div(),
      Loadable::Failed => {
        return row(Text::OldCopy, None, gpui::Empty, cx).child(load_failure(
          "retry-old-copy",
          Text::OldCopyUnknown,
          cx.listener(|this, _, _, cx| this.read(cx)),
          cx,
        ));
      }
    };
    let size = format::file_size(copy.bytes);
    let mut facts = message::old_copy_size(cx, &size);
    if let Some(last_used) = copy.last_used {
      let date = last_used.format(language(cx).date_pattern());
      facts = format!("{facts}  ·  {}", message::old_copy_last_used(cx, date));
    }
    let label = if self.is_removing {
      Text::Removing
    } else {
      Text::OldCopyRemove
    };
    let view = cx.weak_entity();
    let button = Button::new("remove-old-copy")
      .outline()
      .label(t(cx, label))
      .disabled(self.is_removing)
      .on_click(move |_, window, cx| confirm(view.clone(), size.clone(), window, cx));
    row(Text::OldCopy, Some(Text::OldCopyHint), button, cx)
      .child(note(facts, cx).w_full())
      .when(self.has_failed, |row| {
        row.child(
          note(t(cx, Text::OldCopyRemoveFailed), cx)
            .w_full()
            .text_color(Palette::get(cx).danger),
        )
      })
  }
}

#[cfg(test)]
mod tests {
  use gpui::TestAppContext;

  use super::*;
  use crate::{
    settings::Settings,
    views::tests::{launch, settle},
  };

  #[gpui::test]
  fn a_removed_copy_is_looked_for_again(cx: &mut TestAppContext) {
    let runtime = launch(Settings::in_memory(), None, false, cx);
    let view = cx.new(|_| OldCopySetting::new());
    view.update(cx, |view, cx| {
      view.copy = Loadable::Ready(Some(OldCopy {
        bytes: 1,
        last_used: None,
      }));
      view.remove(cx);
      assert!(view.is_removing);
    });
    settle(&runtime, cx);
    view.read_with(cx, |view, _| {
      assert!(!view.is_removing && !view.has_failed);
      assert!(matches!(view.copy, Loadable::Ready(None)));
    });
  }
}
