//! The license of the app and those of the libraries in it.

use std::{path::PathBuf, rc::Rc};

use gpui::{
  Context, DismissEvent, EventEmitter, FontWeight, IntoElement,
  ListHorizontalSizingBehavior, ParentElement, Render, SharedString, Styled, Task,
  UniformListScrollHandle, Window, div, px, uniform_list,
};
use gpui_component::{
  ActiveTheme,
  button::{Button, ButtonVariants},
  scroll::{ScrollableElement, ScrollbarAxis},
};

use crate::{
  folders,
  i18n::{Text, t},
  live::Loadable,
  ui::parts::{card, load_failure, segmented, skeleton},
};

const APPLICATION: &str = include_str!("../../../../../LICENSE");
/// Written by the release workflow, because it lists what that build contains.
const THIRD_PARTY: &str = "THIRD_PARTY_NOTICES.md";
/// In characters. The list needs rows of one height, so it cannot wrap them.
const LONGEST_LINE: usize = 100;

type Lines = Rc<[SharedString]>;

pub struct LicensePage {
  tab: usize,
  application: Lines,
  third_party: Loadable<Lines>,
  reading: Option<Task<()>>,
  scroll: UniformListScrollHandle,
}

impl EventEmitter<DismissEvent> for LicensePage {}

impl LicensePage {
  const TABS: [Text; 2] = [Text::ApplicationLicense, Text::ThirdPartyLicenses];

  pub fn new(cx: &mut Context<Self>) -> Self {
    let mut page = Self {
      tab: 0,
      application: lines(APPLICATION).into(),
      third_party: Loadable::Loading,
      reading: None,
      scroll: UniformListScrollHandle::new(),
    };
    page.read(cx);
    page
  }

  fn read(&mut self, cx: &mut Context<Self>) {
    self.third_party = Loadable::Loading;
    let read = cx.background_executor().spawn(async {
      let file = third_party_file().ok_or("the app is not installed")?;
      let text = std::fs::read_to_string(&file)
        .map_err(|error| format!("{}: {error}", file.display()))?;
      Ok::<_, String>(lines(&text))
    });
    self.reading = Some(cx.spawn(async move |this, cx| {
      let read = read.await;
      let _ = this.update(cx, |this, cx| {
        this.third_party = match read {
          Ok(lines) => Loadable::Ready(lines.into()),
          Err(error) => {
            tracing::warn!(%error, "could not read the third-party licenses");
            Loadable::Failed
          }
        };
        cx.notify();
      });
    }));
    cx.notify();
  }
}

fn third_party_file() -> Option<PathBuf> {
  Some(folders::resources()?.join(THIRD_PARTY))
}

/// The lines of `text`, with long ones broken at a space where there is one.
fn lines(text: &str) -> Vec<SharedString> {
  let mut lines = Vec::new();
  for mut line in text.lines() {
    while let Some((limit, _)) = line.char_indices().nth(LONGEST_LINE) {
      // Not in the indentation, which would leave an empty line.
      let start = line.len() - line.trim_start().len();
      let (longest, _) = line.split_at(limit);
      let end = longest
        .rfind(' ')
        .filter(|space| *space > start)
        .unwrap_or(limit);
      let (first, rest) = line.split_at(end);
      lines.push(first.to_owned().into());
      line = rest.trim_start();
    }
    lines.push(line.to_owned().into());
  }
  lines
}

impl Render for LicensePage {
  fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
    let title = t(cx, Text::License);
    let tabs = segmented(
      "license-tabs",
      Self::TABS.map(|tab| t(cx, tab).into()),
      self.tab,
      cx.listener(|page, tab, _, cx| {
        page.tab = *tab;
        page.scroll = UniformListScrollHandle::new();
        cx.notify();
      }),
    );
    let text = if self.tab == 0 {
      &Loadable::Ready(self.application.clone())
    } else {
      &self.third_party
    };
    let content = match text {
      Loadable::Loading => skeleton(120.),
      Loadable::Failed => load_failure(
        "retry-license",
        Text::LicenseLoadFailed,
        cx.listener(|page, _, _, cx| page.read(cx)),
        cx,
      )
      .into_any_element(),
      Loadable::Ready(lines) => {
        let lines = lines.clone();
        let widest = (0..lines.len()).max_by_key(|index| lines[*index].chars().count());
        uniform_list(
          ("license-text", self.tab),
          lines.len(),
          move |shown, _, _| {
            shown
              .map(|index| {
                div()
                  .h(px(20.))
                  .whitespace_nowrap()
                  .child(lines[index].clone())
              })
              .collect::<Vec<_>>()
          },
        )
        // For a window that is narrower than the longest line.
        .with_width_from_item(widest)
        .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
        .track_scroll(&self.scroll)
        .size_full()
        .into_any_element()
      }
    };
    let folder = third_party_file()
      .filter(|file| self.tab == 1 && file.exists())
      .map(|file| {
        Button::new("license-folder")
          .secondary()
          .label(t(cx, Text::OpenFolder))
          .on_click(move |_, _, cx| cx.reveal_path(&file))
      });
    div()
      .flex()
      .flex_col()
      .size_full()
      .gap_4()
      .px_8()
      .py_6()
      .child(
        div()
          .flex()
          .items_center()
          .gap_3()
          .child(
            Button::new("close-license")
              .ghost()
              .icon(gpui_component::Icon::default().path("icons/arrow-left.svg"))
              .tooltip(t(cx, Text::Back))
              .accessibility_label(t(cx, Text::Back))
              .on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent))),
          )
          .child(
            div()
              .text_size(px(26.))
              .line_height(px(34.))
              .font_weight(FontWeight::BOLD)
              .child(title),
          ),
      )
      .child(
        div()
          .flex()
          .flex_wrap()
          .justify_between()
          .gap_3()
          .child(tabs)
          .children(folder),
      )
      .child(
        card(cx)
          .flex_1()
          .min_h_0()
          .font_family(cx.theme().mono_font_family.clone())
          .text_size(px(13.))
          .child(
            div()
              .relative()
              .flex_1()
              .min_h_0()
              .child(content)
              .scrollbar(&self.scroll, ScrollbarAxis::Both),
          ),
      )
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_long_line_is_broken_at_a_space() {
    let text = format!("  {} end\n\nnext", "word ".repeat(20).trim_end());
    let lines = lines(&text);
    assert_eq!(lines.len(), 4);
    assert!(lines[0].starts_with("  word"));
    assert!(lines[0].chars().count() <= LONGEST_LINE);
    assert_eq!(&lines[1..], ["word end", "", "next"]);
  }

  #[test]
  fn a_long_word_is_broken_between_characters() {
    let lines = lines(&"あ".repeat(LONGEST_LINE + 1));
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[1], "あ");
  }
}
