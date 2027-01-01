//! Keeps the page still for a moment after a list in it reached an end.

use std::{
  cell::Cell,
  rc::Rc,
  time::{Duration, Instant},
};

use gpui::{
  DispatchPhase, HitboxBehavior, IntoElement, ScrollEvent, Styled,
  UniformListScrollHandle, canvas, px,
};
use gpui_base::ScrollbarHandle;

/// How long the wheel has to rest before it scrolls the page. Longer than the gap
/// between two steps of a wheel that keeps turning or two events of a touchpad that
/// glides to a stop, so one movement never scrolls both.
const PAUSE: Duration = Duration::from_millis(300);

/// When the wheel last scrolled a list, or was kept from the page after that.
#[derive(Clone, Default)]
pub struct ScrollHold(Rc<Cell<Option<Instant>>>);

impl ScrollHold {
  /// Goes over the list, before its `ScrollableMask`, which scrolls the list and
  /// leaves the wheel to the page at either end.
  pub fn over(&self, list: &UniformListScrollHandle) -> impl IntoElement + use<> {
    let (hold, list) = (self.clone(), list.clone());
    canvas(
      |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
      move |_, hitbox, window, _| {
        window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
          // The page takes the wheel on the way down.
          if phase != DispatchPhase::Capture || !hitbox.should_handle_scroll(window) {
            return;
          }
          let delta = event.delta.pixel_delta(window.line_height());
          // The start and the end of a gesture do not move anything.
          if delta.y == px(0.) {
            return;
          }
          let now = cx.background_executor().now();
          let is_held = (hold.0.get())
            .is_some_and(|last| now.saturating_duration_since(last) < PAUSE);
          let hidden = list.content_size().height - list.viewport_bounds().size.height;
          let offset = list.offset().y;
          let can_scroll = if delta.y > px(0.) {
            offset < px(0.)
          } else {
            offset > -hidden.max(px(0.))
          };
          if can_scroll || is_held {
            hold.0.set(Some(now));
          }
          if is_held && !can_scroll {
            cx.stop_propagation();
          }
        });
      },
    )
    .absolute()
    .inset_0()
  }
}
