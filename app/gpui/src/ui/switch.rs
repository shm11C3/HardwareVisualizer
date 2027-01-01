//! The switch. gpui-component's has one color for the thumb of both states and a
//! filled track when it is off, which reads as a control that cannot be used.

use std::rc::Rc;

use gpui::{App, ElementId, SharedString, Window, prelude::*, px, transparent_black};
use gpui_base::{Switch as BaseSwitch, SwitchThumb, SwitchTrack, spring};
use gpui_component::{ActiveTheme, Disableable, ThemeStyled};

use crate::{
  appearance::theme::Palette,
  text::i18n::{Text, t},
};

const WIDTH: f32 = 44.;
const HEIGHT: f32 = 24.;
const EDGE: f32 = 1.5;
/// Of the thumb when the switch is off, and when it is on.
const THUMB: [f32; 2] = [14., 20.];

type OnClick = Rc<dyn Fn(&bool, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct Switch {
  id: ElementId,
  name: SharedString,
  is_on: bool,
  is_disabled: bool,
  on_click: Option<OnClick>,
}

pub fn switch(id: impl Into<ElementId>, name: Text, is_on: bool, cx: &App) -> Switch {
  Switch {
    id: id.into(),
    name: t(cx, name).into(),
    is_on,
    is_disabled: false,
    on_click: None,
  }
}

impl Switch {
  /// The handler gets the state that the user asks for.
  pub fn on_click(
    mut self,
    handler: impl Fn(&bool, &mut Window, &mut App) + 'static,
  ) -> Self {
    self.on_click = Some(Rc::new(handler));
    self
  }
}

impl Disableable for Switch {
  fn disabled(mut self, disabled: bool) -> Self {
    self.is_disabled = disabled;
    self
  }
}

impl RenderOnce for Switch {
  fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
    let palette = Palette::get(cx);
    let fade = if self.is_disabled { 0.4 } else { 1. };
    let (track, edge, thumb) = if self.is_on {
      let track = palette.primary.opacity(fade);
      (track, track, palette.primary_foreground)
    } else {
      let line = palette.muted_foreground.opacity(fade);
      (transparent_black(), line, line)
    };

    let size = THUMB[usize::from(self.is_on)];
    let margin = (HEIGHT - size) / 2. - EDGE;
    let left = if self.is_on {
      WIDTH - 2. * EDGE - margin - size
    } else {
      margin
    };
    let motion = cx
      .theme()
      .motion_tokens()
      .spring_move
      .with_travel(!self.is_disabled);
    let left = spring((self.id.clone(), "thumb"), px(left), motion, window, cx);

    let focus = window
      .use_keyed_state(self.id.clone(), cx, |_, cx| cx.focus_handle())
      .read(cx)
      .clone();
    let has_focus_ring = focus.is_focused(window) && window.last_input_was_keyboard();

    BaseSwitch::new(self.id.clone())
      .accessibility_label(self.name)
      .checked(self.is_on)
      .disabled(self.is_disabled)
      .track_focus(&focus)
      .when_some(self.on_click, |switch, on_click| {
        switch.on_change(move |is_on, _, window, cx| on_click(&is_on, window, cx))
      })
      .child(
        SwitchTrack::new((self.id, "track"))
          .checked(self.is_on)
          .disabled(self.is_disabled)
          .flex()
          .items_center()
          .flex_none()
          .w(px(WIDTH))
          .h(px(HEIGHT))
          .rounded_full()
          .border(px(EDGE))
          .border_color(edge)
          .bg(track)
          .when(has_focus_ring, |track| track.focus_ring_style(window, cx))
          .child(
            SwitchThumb::new(self.is_on)
              .left(left)
              .size(px(size))
              .rounded_full()
              .bg(thumb),
          ),
      )
  }
}
