//! The question whether to share usage statistics, and what the user answered.
//! Asked once, after everything else, as ADR 0028 has it.

use gpui::{App, Global, IntoElement, ParentElement, Styled, Window, div, px};
use gpui_component::{
  Sizable, WindowExt,
  button::{Button, ButtonVariants},
  dialog::DialogFooter,
};
use hardviz_product_analytics::settings::{
  CURRENT_PRODUCT_ANALYTICS_CONSENT_VERSION, ProductAnalyticsConsent,
  ProductAnalyticsDecision, ProductAnalyticsSettings,
};

use crate::{
  appearance::theme::Palette,
  backend::Backend,
  saved::view_state::ViewState,
  text::i18n::{Language, Text, language, t},
  ui::label::{heading_label, label},
  update,
  views::shell::Screen,
};

const REPOSITORY: &str = "https://github.com/shm11C3/HardwareVisualizer";

#[derive(Default)]
struct Question {
  /// Whether this start of the app has asked, or decided not to.
  is_settled: bool,
  /// Shown and not answered. A window that closes to the tray takes the dialog
  /// with it, and the next window shows it again.
  is_open: bool,
  has_failed: bool,
}

impl Global for Question {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sharing {
  Off,
  On,
  /// Agreed to an earlier version of the contract, which shares nothing now.
  Outdated,
}

impl Sharing {
  fn of(choice: &ProductAnalyticsSettings) -> Self {
    if choice.consent != ProductAnalyticsConsent::Granted {
      Self::Off
    } else if choice.consent_version >= CURRENT_PRODUCT_ANALYTICS_CONSENT_VERSION {
      Self::On
    } else {
      Self::Outdated
    }
  }

  pub fn get(cx: &App) -> Self {
    Self::of(&Backend::get(cx).analytics().choice())
  }
}

/// A no is never asked about again, whatever the contract becomes.
fn needs_answer(choice: &ProductAnalyticsSettings) -> bool {
  choice.consent == ProductAnalyticsConsent::Undecided
    || Sharing::of(choice) == Sharing::Outdated
}

/// Whether the last choice could not be saved.
pub fn has_failed(cx: &App) -> bool {
  cx.try_global::<Question>().is_some_and(|it| it.has_failed)
}

/// Asks when the first window has opened, or not at all until the next start. Who
/// is in Settings then has the switch there. The mini monitor has no room for the
/// question, so it waits for the full window.
pub fn offer(window: &mut Window, cx: &mut App) {
  if ViewState::get(cx).is_mini() {
    return;
  }
  let question = cx.default_global::<Question>();
  let was_open = question.is_open;
  let was_settled = std::mem::replace(&mut question.is_settled, true);
  let backend = Backend::get(cx);
  let is_wanted = !was_settled
    && backend.analytics().can_keep_choice()
    && needs_answer(&backend.analytics().choice())
    && ViewState::get(cx).screen != Screen::Settings;
  if was_open || is_wanted {
    ask(window, cx);
  } else {
    update::offer(window, cx);
  }
}

fn set_open(is_open: bool, cx: &mut App) {
  cx.default_global::<Question>().is_open = is_open;
  let backend = Backend::get(cx);
  backend.analytics().service.set_prompt_open(is_open);
}

pub fn ask(window: &mut Window, cx: &mut App) {
  set_open(true, cx);
  window.open_dialog(cx, |dialog, _, cx| {
    // Neither answer stands out or has the focus.
    let answer = |id, label: Text, decision| {
      Button::new(id)
        .outline()
        .label(t(cx, label))
        .on_click(move |_, window, cx| {
          window.close_dialog(cx);
          decide(decision, cx);
          window.defer(cx, update::offer);
        })
    };
    dialog
      .title(t(cx, Text::ShareUsageTitle))
      .w(px(640.))
      .close_button(false)
      .overlay_closable(false)
      .on_ok(|_, _, _| false)
      .on_cancel(|_, window, cx| {
        decide(ProductAnalyticsDecision::Declined, cx);
        // The dialog closes only when this has returned.
        window.defer(cx, update::offer);
        true
      })
      .child(explanation(cx))
      .footer(
        DialogFooter::new()
          .child(answer(
            "do-not-share",
            Text::DoNotShare,
            ProductAnalyticsDecision::Declined,
          ))
          .child(answer(
            "share",
            Text::Share,
            ProductAnalyticsDecision::Granted,
          )),
      )
  });
}

/// The window closes and has a question of its own. Leaving this one is a no.
pub fn dismiss(window: &mut Window, cx: &mut App) {
  if cx.default_global::<Question>().is_open {
    window.close_dialog(cx);
    decide(ProductAnalyticsDecision::Declined, cx);
  }
}

pub fn decide(decision: ProductAnalyticsDecision, cx: &mut App) {
  // Quitting while a yes is written must not make it a no.
  set_open(false, cx);
  let decided = Backend::get(cx).decide_on_analytics(decision);
  cx.spawn(async move |cx| {
    let decided = decided.settle().await;
    cx.update(|cx| {
      if let Err(error) = &decided {
        tracing::error!(%error, "could not save the choice about product analytics");
      }
      cx.default_global::<Question>().has_failed = decided.is_err();
      cx.refresh_windows();
    });
  })
  .detach();
}

fn explanation(cx: &App) -> impl IntoElement + use<> {
  let palette = Palette::get(cx);
  let kinds = [
    Text::SharedUsage,
    Text::SharedSettings,
    Text::SharedHardware,
    Text::SharedSensors,
    Text::SharedDatabase,
    Text::SharedInstallation,
  ];
  let list = kinds.map(|kind| {
    div()
      .flex()
      .gap_2()
      .child("•")
      .child(div().flex_1().min_w_0().child(label(t(cx, kind))))
  });
  div()
    .flex()
    .flex_col()
    .gap_3()
    .text_size(px(14.))
    .text_color(palette.muted_foreground)
    .child(label(t(cx, Text::ShareUsageIntro)))
    .child(
      div()
        .flex()
        .flex_col()
        .gap_1()
        .child(
          div()
            .text_color(palette.foreground)
            .child(heading_label(t(cx, Text::SharedTitle), 2)),
        )
        .children(list),
    )
    .child(label(t(cx, Text::ShareUsageScope)))
    .child(label(t(cx, Text::NeverShared)))
    .child(links(cx))
}

/// What the claims can be checked against.
pub fn links(cx: &App) -> impl IntoElement + use<> {
  let language = language(cx);
  let links = [
    (Text::DataContract, contract(language)),
    (Text::PrivacyNotice, notice(language)),
    (
      Text::ClientSource,
      format!("{REPOSITORY}/tree/main/hardviz/core/product-analytics"),
    ),
    (
      Text::ServiceSource,
      "https://github.com/shm11C3/hardviz-product-analytics".to_owned(),
    ),
  ];
  let links = links.map(|(label, url)| {
    Button::new(t(cx, label))
      .link()
      .small()
      .label(t(cx, label))
      .icon(gpui_component::Icon::default().path("icons/external-link.svg"))
      .on_click(move |_, _, cx| cx.open_url(&url))
  });
  div().flex().flex_wrap().gap_3().children(links)
}

/// Written in English and Japanese.
fn notice(language: Language) -> String {
  let file = if language.code() == "ja" {
    "product-analytics.ja.md"
  } else {
    "product-analytics.md"
  };
  format!("{REPOSITORY}/blob/main/docs/user/{file}")
}

fn contract(language: Language) -> String {
  let notice = notice(language);
  if language.code() == "ja" {
    return notice;
  }
  format!("{notice}#contract-version-{CURRENT_PRODUCT_ANALYTICS_CONSENT_VERSION}")
}

#[cfg(test)]
mod tests {
  use super::*;

  fn choice(consent: ProductAnalyticsConsent, version: u32) -> ProductAnalyticsSettings {
    ProductAnalyticsSettings {
      consent,
      consent_version: version,
      ..ProductAnalyticsSettings::default()
    }
  }

  #[test]
  fn only_who_has_not_answered_this_contract_is_asked() {
    use ProductAnalyticsConsent::{Declined, Granted, Undecided};

    let now = CURRENT_PRODUCT_ANALYTICS_CONSENT_VERSION;
    assert!(needs_answer(&choice(Undecided, 0)));
    assert!(needs_answer(&choice(Granted, now - 1)));
    assert!(!needs_answer(&choice(Granted, now)));
    assert!(!needs_answer(&choice(Declined, now - 1)));
    assert_eq!(Sharing::of(&choice(Granted, now - 1)), Sharing::Outdated);
    assert_eq!(Sharing::of(&choice(Granted, now)), Sharing::On);
    assert_eq!(Sharing::of(&choice(Declined, now)), Sharing::Off);
  }

  #[test]
  fn the_contract_opens_at_a_heading_it_has() {
    let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/user/");
    for language in Language::ALL {
      let url = contract(*language);
      let (_, page) = url.rsplit_once('/').unwrap();
      let (file, heading) = page.split_once('#').unwrap_or((page, ""));
      let text = std::fs::read_to_string(format!("{folder}{file}")).unwrap();
      let mut anchors = text
        .lines()
        .filter_map(|line| line.strip_prefix("## "))
        .map(|title| title.to_lowercase().replace(' ', "-"));
      assert!(heading.is_empty() || anchors.any(|anchor| anchor == heading));
    }
  }
}
