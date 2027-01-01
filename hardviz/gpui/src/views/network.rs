//! The network adapters and the speed of their links.
//!
//! A link changes while the app runs: a cable is moved, Wi-Fi roams. So its speed
//! is here and not among the facts of System Specifications.

use gpui::{
  App, Div, Entity, ParentElement, Role, SharedString, Styled, div, prelude::*, px,
};
use hardviz_core::models::hardware::NetworkInfo;

use super::panel_editor::panel_header;
use crate::{
  appearance::theme::Palette,
  monitoring::{
    live::{Inventory, Loadable},
    panels::Panel,
  },
  text::{
    format,
    i18n::{Text, t},
  },
  ui::{
    label::named,
    layout::columns,
    parts::{card, load_failure, note, numeric, skeleton},
  },
};

/// Narrowest column of adapters.
const ADAPTER_WIDTH: f32 = 380.;

/// What the system negotiated, which is not how much is being transferred.
pub fn link_speed(adapter: &NetworkInfo, cx: &App) -> String {
  let speed =
    |value: Option<u64>| value.map_or_else(|| format::MISSING.into(), format::link_speed);
  match (
    adapter.receive_link_speed_bps,
    adapter.transmit_link_speed_bps,
  ) {
    (None, None) => t(cx, Text::NotReported).into(),
    (receive, transmit) if receive == transmit => speed(receive),
    (receive, transmit) => format!("↓ {} / ↑ {}", speed(receive), speed(transmit)),
  }
}

pub fn panel(inventory: &Entity<Inventory>, width: f32, cx: &App) -> Div {
  let body = match &inventory.read(cx).network {
    Loadable::Loading => div().child(skeleton(40.)),
    Loadable::Failed => {
      let inventory = inventory.clone();
      load_failure(
        "retry-network-panel",
        Text::NetworkFailed,
        move |_, _, cx| inventory.update(cx, |inventory, cx| inventory.read_network(cx)),
        cx,
      )
    }
    Loadable::Ready(adapters) if adapters.is_empty() => {
      note(t(cx, Text::NetworkUnavailable), cx)
    }
    Loadable::Ready(adapters) => {
      let columns = columns(width, ADAPTER_WIDTH).min(adapters.len() as u16);
      div()
        .id("adapters")
        .role(Role::List)
        .aria_label(t(cx, Text::Network))
        .grid()
        .grid_cols(columns)
        .gap_x(px(48.))
        .gap_y_3()
        .children(
          adapters
            .iter()
            .enumerate()
            .map(|(index, adapter)| named(row(index, adapter, cx))),
        )
        .map(|list| div().child(list))
    }
  };
  card(cx)
    .flex_grow_1()
    .child(panel_header(Panel::Network, None, cx))
    .child(body.mt_3())
}

fn row(index: usize, adapter: &NetworkInfo, cx: &App) -> impl IntoElement {
  let muted = Palette::get(cx).muted_foreground;
  let name = adapter.description.clone().unwrap_or_default();
  let address = adapter.ipv4.first().or(adapter.ipv6.first()).cloned();
  let speed = link_speed(adapter, cx);
  let spoken_speed = format!("{}: {speed}", t(cx, Text::LinkSpeed));
  let spoken: Vec<_> = [Some(&name), address.as_ref(), Some(&spoken_speed)]
    .into_iter()
    .flatten()
    .map(String::as_str)
    .collect();
  div()
    .id(("adapter", index))
    .role(Role::ListItem)
    .aria_label(SharedString::from(spoken.join(", ")))
    .flex()
    .justify_between()
    .gap_4()
    .min_w_0()
    .child(
      div()
        .min_w_0()
        .child(div().text_size(px(14.)).truncate().child(name))
        .children(address.map(|address| {
          numeric(address)
            .text_size(px(12.))
            .text_color(muted)
            .truncate()
        })),
    )
    .child(
      div()
        .flex_none()
        .text_right()
        .child(numeric(speed).text_size(px(14.)))
        .child(note(t(cx, Text::LinkSpeed), cx)),
    )
}
