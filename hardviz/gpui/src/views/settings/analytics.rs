//! The switch for Product Analytics, which stays there whatever was answered at
//! the start.

use gpui::{App, IntoElement, ParentElement, Styled, div};
use hardviz_product_analytics::settings::{
  CURRENT_PRODUCT_ANALYTICS_CONSENT_VERSION, ProductAnalyticsDecision,
};

use super::row;
use crate::{
  notices::consent::{self, Sharing},
  text::i18n::{Text, message, t},
  ui::{
    parts::{failure_note, note},
    switch::switch,
  },
};

pub fn rows(cx: &App) -> impl IntoElement + use<> {
  let sharing = Sharing::get(cx);
  let version = CURRENT_PRODUCT_ANALYTICS_CONSENT_VERSION;
  let switch = switch(
    "product-analytics",
    Text::ProductAnalytics,
    sharing == Sharing::On,
    cx,
  )
  .on_click(|enabled, _, cx| {
    let decision = if *enabled {
      ProductAnalyticsDecision::Granted
    } else {
      ProductAnalyticsDecision::Declined
    };
    consent::decide(decision, cx);
  });
  let state = match sharing {
    Sharing::On => message::sharing_usage(cx, version),
    Sharing::Off => t(cx, Text::NotSharingUsage).to_owned(),
    Sharing::Outdated => message::contract_changed(cx, version),
  };
  let failure = consent::has_failed(cx)
    .then(|| failure_note("share-failure", t(cx, Text::ShareChoiceNotSaved), cx));
  row(
    Text::ProductAnalytics,
    Some(Text::ProductAnalyticsHint),
    switch,
    cx,
  )
  .child(
    div()
      .w_full()
      .flex()
      .flex_col()
      .gap_2()
      .child(note(state, cx))
      .children(failure)
      .child(consent::links(cx)),
  )
}
