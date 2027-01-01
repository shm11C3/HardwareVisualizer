//! What each Insights tab is for and how to read it.

use gpui::{
  App, Div, FontWeight, ParentElement, Role, SharedString, Styled, Window, div,
  prelude::*, px,
};
use gpui_component::{
  WindowExt,
  button::{Button, ButtonVariants},
};

use super::Tab;
use crate::{
  appearance::theme::Palette,
  text::i18n::{Text, message, t},
  ui::icon::Icon,
};

/// The texts about one tab. The lists have one entry per line.
struct Topic {
  about: Text,
  uses: Text,
  steps: Text,
  /// `term: meaning`
  terms: Text,
  limits: Text,
}

impl Topic {
  fn of(tab: Tab) -> Self {
    match tab {
      Tab::History => Self {
        about: Text::HelpHistoryAbout,
        uses: Text::HelpHistoryUses,
        steps: Text::HelpHistorySteps,
        terms: Text::HelpHistoryTerms,
        limits: Text::HelpHistoryLimits,
      },
      Tab::Cooling => Self {
        about: Text::HelpCoolingAbout,
        uses: Text::HelpCoolingUses,
        steps: Text::HelpCoolingSteps,
        terms: Text::HelpCoolingTerms,
        limits: Text::HelpCoolingLimits,
      },
      Tab::Activity => Self {
        about: Text::HelpActivityAbout,
        uses: Text::HelpActivityUses,
        steps: Text::HelpActivitySteps,
        terms: Text::HelpActivityTerms,
        limits: Text::HelpActivityLimits,
      },
      Tab::Storage => Self {
        about: Text::HelpStorageAbout,
        uses: Text::HelpStorageUses,
        steps: Text::HelpStorageSteps,
        terms: Text::HelpStorageTerms,
        limits: Text::HelpStorageLimits,
      },
    }
  }
}

/// Opens the help of the tab on screen.
pub fn button(tab: Tab, cx: &App) -> Button {
  Button::new("insights-help")
    .ghost()
    .icon(gpui_component::Icon::default().path(Icon::Unknown.path()))
    .label(t(cx, Text::Help))
    .on_click(move |_, window, cx| open(tab, window, cx))
}

fn open(tab: Tab, window: &mut Window, cx: &mut App) {
  window.open_dialog(cx, move |dialog, _, cx| {
    dialog
      .title(message::help_title(cx, t(cx, tab.label())))
      .w(px(560.))
      .child(content(&Topic::of(tab), cx))
  });
}

fn content(topic: &Topic, cx: &App) -> Div {
  let numbered = |(index, line): (usize, &str)| (format!("{}.", index + 1), line.into());
  let dotted = |line: &str| ("•".to_owned(), line.into());
  let steps = t(cx, topic.steps).lines().enumerate().map(numbered);
  div()
    .flex()
    .flex_col()
    .gap_4()
    .text_size(px(13.))
    .line_height(px(20.))
    .child(paragraph("help-about", t(cx, topic.about)))
    .child(list(
      Text::HelpUses,
      t(cx, topic.uses).lines().map(dotted),
      cx,
    ))
    .child(list(Text::HelpSteps, steps, cx))
    .child(terms(topic, cx))
    .child(list(
      Text::HelpLimits,
      t(cx, topic.limits).lines().map(dotted),
      cx,
    ))
}

/// Text a screen reader finds by itself.
fn paragraph(
  id: impl Into<gpui::ElementId>,
  text: impl Into<SharedString>,
) -> impl IntoElement {
  let text = text.into();
  div()
    .id(id)
    .role(Role::Paragraph)
    .aria_label(text.clone())
    .min_w_0()
    .child(text)
}

fn section(title: Text, cx: &App) -> Div {
  let title = t(cx, title);
  div().flex().flex_col().gap_1().child(
    div()
      .id(title)
      .role(Role::Heading)
      .aria_label(title)
      .font_weight(FontWeight::SEMIBOLD)
      .child(title),
  )
}

fn list(
  title: Text,
  lines: impl Iterator<Item = (String, SharedString)>,
  cx: &App,
) -> Div {
  let muted = Palette::get(cx).muted_foreground;
  section(title, cx).children(lines.map(|(mark, line)| {
    div()
      .flex()
      .gap_2()
      .child(div().flex_none().w(px(16.)).text_color(muted).child(mark))
      .child(
        div()
          .flex_1()
          .min_w_0()
          .child(paragraph(line.clone(), line)),
      )
  }))
}

fn terms(topic: &Topic, cx: &App) -> Div {
  let muted = Palette::get(cx).muted_foreground;
  let lines = t(cx, topic.terms).lines();
  section(Text::HelpTerms, cx).children(lines.filter_map(|line| {
    let (term, meaning) = line.split_once(": ")?;
    let row = div().id(line).role(Role::Paragraph).aria_label(line);
    Some(
      row
        .flex()
        .flex_col()
        .child(div().font_weight(FontWeight::MEDIUM).child(term))
        .child(div().text_color(muted).child(meaning)),
    )
  }))
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::text::i18n::Language;

  #[test]
  fn every_language_has_the_same_lists_and_explains_every_term() {
    for tab in Tab::ALL {
      let topic = Topic::of(tab);
      for language in Language::ALL {
        for text in [topic.uses, topic.steps, topic.terms, topic.limits] {
          let lines = |language: Language| text.in_language(language).lines().count();
          assert_eq!(lines(*language), lines(Language::En), "{text:?}");
        }
        for line in topic.terms.in_language(*language).lines() {
          assert!(line.contains(": "), "{line}");
        }
      }
    }
  }
}
