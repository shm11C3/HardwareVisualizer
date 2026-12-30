//! Which app this is, and where to find out more.

use gpui::{App, ClickEvent, Div, ParentElement, Styled, Window, div};
use gpui_component::{
  button::{Button, ButtonVariants},
  clipboard::Clipboard,
};

use crate::{
  i18n::{Language, Text, language, message, t},
  ui::parts::note,
};

const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const REPOSITORY: &str = "https://github.com/shm11C3/HardwareVisualizer";

pub fn facts(cx: &App) -> Div {
  div()
    .child(note(t(cx, Text::AboutUnfinished), cx).py_2())
    .child(
      div()
        .flex()
        .items_center()
        .gap_1()
        .child(note(format!("{}: {VERSION}", t(cx, Text::Version)), cx))
        .child(
          Clipboard::new("copy-version")
            .value(version())
            .tooltip(t(cx, Text::CopyVersion))
            .accessibility_label(t(cx, Text::CopyVersion)),
        ),
    )
    .child(note(message::author(cx, "shm11C3"), cx))
}

/// What a report of a problem has to say.
fn version() -> String {
  let (os, arch) = (std::env::consts::OS, std::env::consts::ARCH);
  format!("HardwareVisualizer {VERSION} ({os} {arch})")
}

pub fn links(
  show_license: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
  show_report: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
  cx: &App,
) -> Div {
  let link = |id: &'static str, label: Text, url: String| {
    Button::new(id)
      .secondary()
      .label(t(cx, label))
      .icon(gpui_component::Icon::default().path("icons/external-link.svg"))
      .on_click(move |_, _, cx| cx.open_url(&url))
  };
  div()
    .flex()
    .flex_wrap()
    .gap_3()
    .py_4()
    .child(link("github", Text::ViewOnGitHub, REPOSITORY.into()))
    .child(link(
      "latest-version",
      Text::LatestVersion,
      format!("{REPOSITORY}/releases/latest"),
    ))
    .child(link("survey", Text::AnswerSurvey, survey(language(cx))))
    .child(
      Button::new("license")
        .secondary()
        .label(t(cx, Text::License))
        .on_click(show_license),
    )
    .child(
      Button::new("compatibility-report")
        .secondary()
        .label(t(cx, Text::CompatibilityReport))
        .on_click(show_report),
    )
}

/// The site has the survey in English and Japanese. It hands these values to the
/// form, so that answers can be told apart by version and system.
fn survey(language: Language) -> String {
  let folder = if language.code() == "ja" { "ja/" } else { "" };
  format!(
    "https://hardviz.com/{folder}survey/?source=app&app_version={VERSION}&os={}",
    std::env::consts::OS
  )
}

#[cfg(test)]
mod tests {
  use super::*;

  fn survey_in(code: &str) -> String {
    let language = Language::ALL.iter().find(|l| l.code() == code).unwrap();
    survey(*language)
  }

  #[test]
  fn the_survey_opens_in_a_language_the_site_has() {
    assert!(survey_in("ja").starts_with("https://hardviz.com/ja/survey/?source=app&"));
    assert!(survey_in("ru").starts_with("https://hardviz.com/survey/?source=app&"));
  }
}
