//! The switch that lets AI clients read what the app knows, and what the user agrees
//! to with it (ADR 0039).

use gpui::{
  App, Context, IntoElement, ParentElement, Render, Styled, Task, Window, div, px,
};
use gpui_component::{Sizable, WindowExt, button::Button, dialog::DialogFooter};

use super::{mcp_setup, row, section};
use crate::{
  appearance::theme::Palette,
  backend::{AccessStatus, Backend, LastQuery},
  saved::settings::{ExternalAccessSettings, Settings},
  text::i18n::{Text, language, message, t},
  ui::{
    icon::Icon,
    label::{heading_label, label},
    parts::{failure_note, note, pill},
    switch::switch,
  },
};

pub struct ExternalAccessSetting {
  status: AccessStatus,
  _follow: Task<()>,
}

impl ExternalAccessSetting {
  pub fn new(cx: &mut Context<Self>) -> Self {
    let mut status = Backend::get(cx).external_access().status();
    let current = status.borrow_and_update().clone();
    let follow = cx.spawn(async move |view, cx| {
      while status.changed().await.is_ok() {
        let current = status.borrow_and_update().clone();
        let shown = view.update(cx, |view: &mut Self, cx| {
          view.status = current;
          cx.notify();
        });
        if shown.is_err() {
          break;
        }
      }
    });
    Self {
      status: current,
      _follow: follow,
    }
  }
}

fn turn_on(cx: &mut App) {
  Settings::update(cx, |values| {
    values.external_access = ExternalAccessSettings::confirmed();
  });
  // Not when it could not be saved.
  let is_on = Settings::get(cx).values().external_access.is_on();
  Backend::get(cx).external_access().set(is_on);
  cx.refresh_windows();
}

/// Also when that cannot be saved.
fn turn_off(cx: &mut App) {
  Settings::update(cx, |values| values.external_access.enabled = false);
  Backend::get(cx).external_access().set(false);
  cx.refresh_windows();
}

/// Nothing is on before the user has read this and agreed. A window that closes takes
/// the question with it, which is a no.
pub fn ask(window: &mut Window, cx: &mut App) {
  window.open_dialog(cx, |dialog, _, cx| {
    // Neither answer stands out. A key pressed without reading is a no.
    let keep_off = Button::new("keep-external-access-off")
      .outline()
      .label(t(cx, Text::AccessKeepOff))
      .on_click(|_, window, cx| window.close_dialog(cx));
    let turn_on = Button::new("turn-external-access-on")
      .outline()
      .label(t(cx, Text::AccessTurnOn))
      .on_click(|_, window, cx| {
        window.close_dialog(cx);
        turn_on(cx);
      });
    dialog
      .title(t(cx, Text::ExternalAccessTitle))
      .w(px(600.))
      .close_button(false)
      .overlay_closable(false)
      .on_ok(|_, _, _| false)
      .child(explanation(cx))
      .footer(DialogFooter::new().child(keep_off).child(turn_on))
  });
}

/// The same text, to read again.
fn explain(window: &mut Window, cx: &mut App) {
  window.open_dialog(cx, |dialog, _, cx| {
    dialog
      .title(t(cx, Text::AccessExplain))
      .w(px(600.))
      .close_button(false)
      .child(explanation(cx))
      .footer(
        DialogFooter::new().child(
          Button::new("close-explanation")
            .outline()
            .label(t(cx, Text::Close))
            .on_click(|_, window, cx| window.close_dialog(cx)),
        ),
      )
  });
}

/// A change of what it says needs a new version in [`ExternalAccessSettings`].
fn explanation(cx: &App) -> impl IntoElement + use<> {
  let palette = Palette::get(cx);
  let part = |title| {
    div().flex().flex_col().gap_1().child(
      div()
        .text_color(palette.foreground)
        .child(heading_label(t(cx, title), 2)),
    )
  };
  let content = [
    Text::AccessHardware,
    Text::AccessReadings,
    Text::AccessHistory,
    Text::AccessPrograms,
  ]
  .map(|kind| {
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
    .child(part(Text::AccessContentTitle).children(content))
    .child(part(Text::AccessReadersTitle).child(label(t(cx, Text::AccessReaders))))
    .child(
      part(Text::AccessDestinationTitle).child(label(t(cx, Text::AccessDestination))),
    )
}

fn last_query(query: Option<&LastQuery>, cx: &App) -> String {
  let Some(query) = query else {
    return t(cx, Text::AccessNotAsked).to_owned();
  };
  let pattern = format!("{} %H:%M:%S", language(cx).date_pattern());
  let time = query.at.with_timezone(&chrono::Local).format(&pattern);
  match &query.client {
    Some(client) => message::access_last_query(cx, time, client),
    None => message::access_last_query_unnamed(cx, time),
  }
}

impl Render for ExternalAccessSetting {
  fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
    let backend = Backend::get(cx);
    let access = backend.external_access();
    if !access.is_offered() {
      return div();
    }
    let is_on = access.is_on();
    let switch = switch("external-access", Text::ExternalAccess, is_on, cx).on_click(
      |enabled, window, cx| {
        if !*enabled {
          turn_off(cx);
        } else if Settings::get(cx).values().external_access.is_confirmed() {
          turn_on(cx);
        } else {
          ask(window, cx);
        }
      },
    );
    let control = div()
      .flex()
      .items_center()
      .gap_3()
      .child(pill(t(cx, Text::ExternalAccessPreview), cx))
      .child(switch);
    let state = if is_on && self.status.has_failed {
      let text = t(cx, Text::AccessFailed);
      failure_note("external-access-failure", text, cx).into_any_element()
    } else {
      note(last_query(self.status.last_query.as_ref(), cx), cx).into_any_element()
    };
    let explain = Button::new("explain-external-access")
      .small()
      .label(t(cx, Text::AccessExplain))
      .on_click(|_, window, cx| explain(window, cx));
    let set_up = is_on.then(|| {
      Button::new("set-up-ai-client")
        .small()
        .label(t(cx, Text::SetupOpen))
        .on_click(|_, window, cx| mcp_setup::open(window, cx))
    });
    section(Icon::PlugsConnected, Text::ExternalAccess, cx).child(
      row(
        Text::ExternalAccess,
        Some(Text::ExternalAccessHint),
        control,
        cx,
      )
      .child(
        div().w_full().flex().flex_col().gap_2().child(state).child(
          div()
            .flex()
            .flex_wrap()
            .gap_2()
            .children(set_up)
            .child(explain),
        ),
      ),
    )
  }
}
