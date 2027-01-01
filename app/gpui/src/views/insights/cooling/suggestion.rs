//! Parts that were replaced as far as the PC itself can tell. Nothing is recorded
//! until the user saves it.

use chrono::NaiveDateTime;
use gpui::{App, Context, Div, ParentElement, SharedString, Styled, div, px};
use gpui_component::{
  Sizable,
  button::{Button, ButtonVariants},
};
use hardviz_persistence::{
  detected_hardware::DetectedChange,
  hardware_change::{HardwareChange, HardwareChangeParts},
};

use super::super::hardware_change::part_name;
use super::{
  CoolingView, Subject,
  hardware_change::{self, when},
};
use crate::{
  appearance::theme::Palette,
  backend::Backend,
  insights::hardware_changes::HardwareChanges,
  text::i18n::{Text, message, t},
  ui::{
    icon::Icon,
    label::label,
    parts::{card, heading, note},
  },
};

/// The record the user starts from.
fn draft(detected: &DetectedChange) -> Option<HardwareChange> {
  let parts = HardwareChangeParts::new(detected.parts.iter().map(|part| part.part))?;
  let names = detected.parts.iter();
  let names = names.map(|part| format!("{} → {}", part.before, part.after));
  let note = names.collect::<Vec<_>>().join("\n");
  let change = HardwareChange::new(detected.moment.date(), parts, Some(note));
  Some(change.at(Some(detected.moment.time())))
}

impl CoolingView {
  pub(super) fn suggestion(
    &self,
    detected: &DetectedChange,
    changes: &HardwareChanges,
    cx: &mut Context<Self>,
  ) -> Option<Div> {
    let draft = draft(detected)?;
    let moment = detected.moment;
    let changes = changes.clone();
    let view = cx.weak_entity();
    let parts = detected.parts.iter().map(|part| {
      let name = t(cx, part_name(part.part));
      div()
        .text_size(px(14.))
        .child(label(format!("{name}: {} → {}", part.before, part.after)))
    });
    let parts: Vec<_> = parts.collect();
    let hue = Palette::get(cx).primary;
    let text = message::change_detected(cx, when(&draft, cx));
    let id = |name| SharedString::from(format!("{name}-{moment}"));
    let review = Button::new(id("review-detected"))
      .primary()
      .small()
      .label(t(cx, Text::ChangeDetectedReview))
      .on_click(move |_, window, cx| {
        let view = view.clone();
        let on_saved = move |cx: &mut App| {
          let _ = view.update(cx, |view, cx| view.dismiss(moment, cx));
        };
        let subject = Subject::Suggested(draft.clone());
        hardware_change::open(changes.clone(), subject, on_saved, window, cx);
      });
    let dismiss = Button::new(id("dismiss-detected"))
      .outline()
      .small()
      .label(t(cx, Text::ChangeDetectedDismiss))
      .on_click(cx.listener(move |this, _, _, cx| this.dismiss(moment, cx)));
    Some(
      card(cx)
        .flex_none()
        .gap_2()
        .child(heading(
          Icon::Wrench,
          hue,
          t(cx, Text::ChangeDetectedTitle),
          cx,
        ))
        .children(parts)
        .child(note(text, cx))
        .child(
          div()
            .flex()
            .flex_wrap()
            .gap_2()
            .child(review)
            .child(dismiss),
        ),
    )
  }

  /// The user recorded it, or says that there was no change.
  fn dismiss(&self, moment: NaiveDateTime, cx: &mut Context<Self>) {
    let dismissed = Backend::get(cx).dismiss_detected_change(moment);
    cx.spawn(async move |this, cx| {
      if let Err(error) = dismissed.settle().await {
        tracing::error!(%error, "the detected change was not dismissed");
      }
      let _ = this.update(cx, |this, cx| this.read(cx));
    })
    .detach();
  }
}
