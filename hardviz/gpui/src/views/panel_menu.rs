//! The menu that shows, hides and orders the panels of the live screen.

use gpui::{
  Anchor, AnyElement, App, Context, IntoElement, ParentElement, Render, Styled, Window,
  div, px,
};
use gpui_component::{
  Disableable, Sizable,
  button::{Button, ButtonVariants},
  checkbox::Checkbox,
  popover::Popover,
};

use crate::{
  appearance::theme::Palette,
  monitoring::panels::{Layout, Panel},
  saved::view_state::ViewState,
  text::i18n::{Text, message, t},
  ui::{
    icon::Icon,
    parts::{opener, pill},
  },
};

pub struct PanelMenu {
  /// The panels there is something to show in.
  available: Vec<Panel>,
  /// Came with an update. Opening the menu counts as seeing them, but the mark
  /// stays until it closes.
  new: Vec<Panel>,
  is_open: bool,
}

impl PanelMenu {
  pub fn new() -> Self {
    Self {
      available: Panel::ALL.to_vec(),
      new: Vec::new(),
      is_open: false,
    }
  }

  pub fn set_available(&mut self, available: Vec<Panel>, cx: &mut Context<Self>) {
    if self.available != available {
      self.available = available;
      if self.is_open {
        self.see(cx);
      }
      cx.notify();
    }
  }

  fn unseen(&self, cx: &App) -> Vec<Panel> {
    let panels = ViewState::get(cx).panels();
    let mut unseen = self.available.clone();
    unseen.retain(|panel| panels.is_new(*panel));
    unseen
  }

  fn open_changed(&mut self, is_open: bool, cx: &mut Context<Self>) {
    self.is_open = is_open;
    if is_open {
      self.new.clear();
      self.see(cx);
    }
    cx.notify();
  }

  /// Marks what the open menu lists for the first time.
  fn see(&mut self, cx: &mut App) {
    let unseen = self.unseen(cx);
    if !unseen.is_empty() {
      ViewState::change_panels(cx, |panels| panels.acknowledge(&unseen));
      self.new.extend(unseen);
    }
  }

  fn rows(&self, cx: &App) -> Vec<AnyElement> {
    let panels = ViewState::get(cx).panels();
    let mut order = panels.order();
    order.retain(|panel| self.available.contains(panel));
    let place = |index: Option<usize>| index.and_then(|index| order.get(index)).copied();
    let rows = order.iter().enumerate().map(|(index, panel)| {
      let panel = *panel;
      let name = t(cx, panel.title());
      let is_new = self.new.contains(&panel);
      let step = |id, label, icon: Icon, target: Option<Panel>| {
        // The focus stays on the panel when it moves.
        Button::new((id, panel as usize))
          .ghost()
          .small()
          .icon(gpui_component::Icon::default().path(icon.path()))
          .tooltip(t(cx, label))
          .accessibility_label(format!("{}: {name}", t(cx, label)))
          .disabled(target.is_none())
          .on_click(move |_, _, cx| {
            if let Some(target) = target {
              ViewState::change_panels(cx, |panels| panels.move_to(panel, target));
            }
          })
      };
      let label = if is_new {
        message::new_panel(cx, name)
      } else {
        name.to_owned()
      };
      div()
        .flex()
        .items_center()
        .gap_1()
        .child(
          div()
            .flex()
            .flex_1()
            .items_center()
            .gap_2()
            .pr_4()
            .child(
              Checkbox::new(("panel", panel as usize))
                .accessibility_label(label)
                // Its own label cuts off the lower part of a "g".
                .child(div().mt(px(-1.)).line_height(px(20.)).child(name))
                .checked(panels.is_visible(panel))
                .on_click(move |checked, _, cx| {
                  let checked = *checked;
                  ViewState::change_panels(cx, |panels| {
                    panels.set_visible(panel, checked);
                  });
                }),
            )
            .children(is_new.then(|| pill(t(cx, Text::New), cx))),
        )
        .child(step(
          "panel-up",
          Text::MoveUp,
          Icon::CaretUp,
          place(index.checked_sub(1)),
        ))
        .child(step(
          "panel-down",
          Text::MoveDown,
          Icon::CaretDown,
          place(index.checked_add(1)),
        ))
        .into_any_element()
    });
    rows.collect()
  }
}

impl Render for PanelMenu {
  fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
    let title = t(cx, Text::Panels);
    let unseen = self.unseen(cx);
    let label = if unseen.is_empty() {
      title.to_owned()
    } else {
      let names: Vec<_> = unseen.iter().map(|panel| t(cx, panel.title())).collect();
      message::panels_with_new(cx, names.join(", "))
    };
    let mark = (!unseen.is_empty()).then(|| {
      div()
        .flex_none()
        .size(px(8.))
        .rounded_full()
        .bg(Palette::get(cx).primary)
    });
    let button = Button::new("panels")
      .outline()
      .icon(gpui_component::Icon::default().path(Icon::Sliders.path()))
      .tooltip(title)
      .accessibility_label(label)
      .children(mark);
    let (this, menu) = (cx.weak_entity(), cx.weak_entity());
    Popover::new("panel-menu")
      .anchor(Anchor::TopRight)
      .open(self.is_open)
      .on_open_change(move |is_open, _, cx| {
        let _ = this.update(cx, |this, cx| this.open_changed(*is_open, cx));
      })
      .trigger(opener(button))
      .content(move |_, _, cx| {
        let rows = menu.upgrade().map(|menu| menu.read(cx).rows(cx));
        let is_default = ViewState::get(cx).panels() == Layout::default();
        div()
          .flex()
          .flex_col()
          .gap_1()
          .min_w(px(280.))
          .text_size(px(14.))
          .children(rows.into_iter().flatten())
          .child(
            div()
              .flex()
              .mt_1()
              .pt_2()
              .border_t_1()
              .border_color(Palette::get(cx).muted_foreground.opacity(0.2))
              .child(
                Button::new("restore-panels")
                  .ghost()
                  .small()
                  .label(t(cx, Text::RestoreDefaultPanels))
                  .disabled(is_default)
                  .on_click(|_, _, cx| {
                    ViewState::change_panels(cx, |panels| *panels = Layout::default());
                  }),
              ),
          )
      })
  }
}

#[cfg(test)]
mod tests {
  use gpui::{AppContext, TestAppContext};

  use super::*;

  #[gpui::test]
  fn a_panel_that_comes_while_the_menu_is_open_is_marked_and_can_be_moved(
    cx: &mut TestAppContext,
  ) {
    cx.update(|cx| {
      ViewState::load(None, cx);
      ViewState::change_panels(cx, |panels| {
        let order = serde_json::json!({ "order": ["usage", "processes", "cores"] });
        *panels = serde_json::from_value(order).unwrap();
      });
      let menu = cx.new(|_| PanelMenu::new());
      menu.update(cx, |menu, cx| {
        let mut available = Panel::ALL.to_vec();
        available.retain(|panel| *panel != Panel::Power);
        menu.set_available(available, cx);
        assert!(ViewState::get(cx).panels().is_new(Panel::Sensors));

        menu.open_changed(true, cx);
        assert!(!menu.new.contains(&Panel::Power));
        let panels = ViewState::get(cx).panels();
        assert!(!panels.is_new(Panel::Sensors));
        assert!(panels.is_new(Panel::Power));

        menu.set_available(Panel::ALL.to_vec(), cx);
        assert!(menu.new.contains(&Panel::Sensors));
        assert!(menu.new.contains(&Panel::Power));
        ViewState::change_panels(cx, |panels| panels.move_to(Panel::Power, Panel::Usage));
        assert_eq!(ViewState::get(cx).panels().order()[0], Panel::Power);
      });
    });
  }
}
