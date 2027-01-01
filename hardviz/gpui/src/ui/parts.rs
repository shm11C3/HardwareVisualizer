//! Cards, headings and the messages every screen shares.

use gpui::{
  Anchor, AnyElement, App, ClickEvent, Div, ElementId, FontWeight, Hsla, IntoElement,
  ParentElement, ScrollHandle, SharedString, Stateful, Styled, Window, accesskit::Action,
  div, prelude::*, px,
};
use gpui_component::{
  button::Button,
  live_region::LiveRegion,
  menu::DropdownMenu,
  scroll::{Scrollbar, ScrollbarMode},
  skeleton::Skeleton,
  tab::{Tab, TabBar},
};

use super::{
  icon::{Icon, icon},
  label::{heading_label, label},
};
use crate::{
  appearance::theme::{CARD_RADIUS, Palette, numeric_font},
  backend::Backend,
  saved::settings::shows_screen_titles,
  text::i18n::{Text, t},
};

/// On every side of a card.
pub const CARD_PADDING: f32 = 16.;
/// Below content that scrolls sideways.
const SCROLLBAR_ROOM: f32 = 12.;

pub fn card(cx: &App) -> Div {
  div()
    .flex()
    .flex_col()
    .rounded(px(CARD_RADIUS))
    .bg(Palette::get(cx).card)
    .p(px(CARD_PADDING))
}

/// Content that can be wider than its place. The scrollbar stays visible while a
/// part is out of sight, because nothing else tells that there is more.
pub fn sideways(
  id: &'static str,
  scroll: &ScrollHandle,
  content: impl IntoElement,
) -> Div {
  let bar = Scrollbar::horizontal(scroll).mode(ScrollbarMode::Always);
  // The scrollbar is outside of what scrolls, or it would move along.
  div()
    .relative()
    .child(
      div()
        .id(id)
        .overflow_x_scroll()
        .restrict_scroll_to_axis()
        .track_scroll(scroll)
        .pb(px(SCROLLBAR_ROOM))
        .child(content),
    )
    .child(div().absolute().inset_0().child(bar))
}

/// Icon and small heading at the top of a card.
#[track_caller]
pub fn heading(
  symbol: Icon,
  color: Hsla,
  text: impl Into<SharedString>,
  cx: &App,
) -> Div {
  div()
    .flex()
    .items_center()
    .gap_2()
    .min_w_0()
    .child(icon(symbol, px(18.), color))
    .child(
      div()
        .text_size(px(12.))
        .line_height(px(18.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(Palette::get(cx).muted_foreground)
        .whitespace_nowrap()
        .child(heading_label(text, 2)),
    )
}

/// Large title with its icon at the top of a screen. Empty when the user hides the
/// titles, so that what is beside it stays in its place.
#[track_caller]
pub fn screen_title(symbol: Icon, text: Text, cx: &App) -> Div {
  let palette = Palette::get(cx);
  div()
    .flex()
    .items_center()
    .gap_3()
    .when(shows_screen_titles(cx), |title| {
      title
        .child(icon(symbol, px(28.), palette.foreground))
        .child(
          div()
            .text_size(px(26.))
            .line_height(px(34.))
            .font_weight(FontWeight::BOLD)
            .child(heading_label(t(cx, text), 1)),
        )
    })
    .when(Backend::get(cx).is_demo(), |title| {
      title.child(pill(t(cx, Text::Demo), cx))
    })
}

/// Digits that line up from one update to the next.
#[track_caller]
pub fn numeric(text: impl Into<SharedString>) -> Div {
  div().font_family(numeric_font()).child(label(text))
}

#[track_caller]
pub fn pill(text: impl Into<SharedString>, cx: &App) -> Div {
  numeric(text)
    .px_2()
    .py(px(2.))
    .rounded_full()
    .bg(Palette::get(cx).muted)
    .text_size(px(12.))
    .line_height(px(16.))
    .whitespace_nowrap()
}

#[track_caller]
pub fn note(text: impl Into<SharedString>, cx: &App) -> Div {
  div()
    .text_size(px(12.))
    .line_height(px(18.))
    .text_color(Palette::get(cx).muted_foreground)
    .child(label(text))
}

/// What came of a press, such as a failure. A screen reader reads it out when it
/// appears and when its words change, so readings must not use it. The same words
/// again need another id to be read out.
pub fn announced_note(
  id: impl Into<ElementId>,
  text: impl Into<SharedString>,
  cx: &App,
) -> LiveRegion {
  LiveRegion::new(id, text)
    .text_size(px(12.))
    .line_height(px(18.))
    .text_color(Palette::get(cx).muted_foreground)
}

/// An [`announced_note`] about something that failed.
pub fn failure_note(
  id: impl Into<ElementId>,
  text: impl Into<SharedString>,
  cx: &App,
) -> LiveRegion {
  announced_note(id, text, cx).text_color(Palette::get(cx).danger)
}

/// Centered message where content would be.
#[track_caller]
pub fn placeholder(text: impl Into<SharedString>, cx: &App) -> Div {
  centered(cx).child(label(text))
}

/// A [`placeholder`] for a failed read, which a screen reader reads out.
pub fn failure_placeholder(id: impl Into<ElementId>, text: Text, cx: &App) -> Div {
  centered(cx)
    .text_color(Palette::get(cx).danger)
    .child(LiveRegion::new(id, t(cx, text)))
}

fn centered(cx: &App) -> Div {
  div()
    .flex()
    .flex_col()
    .flex_1()
    .items_center()
    .justify_center()
    .gap_2()
    .p_4()
    .text_size(px(14.))
    .text_color(Palette::get(cx).muted_foreground)
    .text_center()
}

/// A failed read, with a way to try again.
pub fn load_failure(
  id: impl Into<ElementId>,
  text: Text,
  retry: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
  cx: &App,
) -> Div {
  let id = id.into();
  let message = ElementId::NamedChild(id.clone().into(), "failure".into());
  failure_placeholder(message, text, cx).child(
    Button::new(id)
      .outline()
      .label(t(cx, Text::Retry))
      .on_click(retry),
  )
}

/// Makes `button` open and close something. A screen reader asks for that by name
/// instead of clicking, which GPUI does not turn into a click.
pub fn expander(
  button: Stateful<Div>,
  is_open: bool,
  toggle: impl Fn(&mut Window, &mut App) + Clone + 'static,
) -> Stateful<Div> {
  let (expand, collapse) = (toggle.clone(), toggle.clone());
  button
    .aria_expanded(is_open)
    .on_click(move |_, window, cx| toggle(window, cx))
    .on_a11y_action(Action::Expand, move |_, window, cx| expand(window, cx))
    .on_a11y_action(Action::Collapse, move |_, window, cx| collapse(window, cx))
}

/// Lets assistive technology press a button that opens a popover. GPUI offers it only
/// what handles clicks, and carries out its request with a press of the mouse, to
/// which the popover reacts by itself.
pub fn opener(button: Button) -> Button {
  button.on_click(|_, _, _| {})
}

#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = hardviz, no_json)]
struct Choose(usize);

/// A button with a menu of choices, of which one is active. The menu reports a choice
/// that is not active as such only when it stands for an action.
pub fn choice_menu(
  button: Button,
  anchor: Anchor,
  choices: Vec<(SharedString, bool)>,
  on_choose: impl Fn(usize, &mut Window, &mut App) + 'static,
) -> Div {
  let menu = opener(button)
    .dropdown_caret(true)
    .dropdown_menu_with_anchor(anchor, move |menu, _, _| {
      let choices = choices.iter().enumerate();
      choices.fold(menu, |menu, (index, (label, is_active))| {
        menu.menu_with_check(label.clone(), *is_active, Box::new(Choose(index)))
      })
    });
  div()
    .on_action(move |choice: &Choose, window, cx| on_choose(choice.0, window, cx))
    .child(menu)
}

/// A reading in the row of a table. It names its column, because Windows does not
/// tell which header a cell belongs to. The name of the row stays free of readings:
/// a screen reader would say it again each time one changes.
pub fn reading_cell(cell: Stateful<Div>, column: &str, reading: &str) -> Stateful<Div> {
  cell
    .role(gpui::Role::Cell)
    .aria_label(format!("{column}: {reading}"))
}

/// Says how a table is sorted by a column, if it is. As the selected state, it would
/// keep Windows from offering a press of the header.
pub fn sorted_header(
  header: Stateful<Div>,
  descending: Option<bool>,
  cx: &App,
) -> Stateful<Div> {
  header.when_some(descending, |header, descending| {
    header.aria_description(t(
      cx,
      if descending {
        Text::SortedDescending
      } else {
        Text::SortedAscending
      },
    ))
  })
}

pub fn skeleton(height: f32) -> AnyElement {
  Skeleton::new()
    .w_full()
    .h(px(height))
    .rounded(px(12.))
    .into_any_element()
}

/// Pill-shaped choice between a few options, one of which is always active.
pub fn segmented(
  id: &'static str,
  labels: impl IntoIterator<Item = SharedString>,
  selected: usize,
  on_select: impl Fn(&usize, &mut Window, &mut App) + 'static,
) -> TabBar {
  TabBar::new(id)
    .segmented()
    .selected_index(selected)
    .on_click(on_select)
    .children(labels.into_iter().map(|label| Tab::new().label(label)))
}
