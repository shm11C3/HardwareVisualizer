//! Protects the screen from burn-in: moves everything in the window a little
//! from time to time. The settings are those of 1.x, which also has other ways
//! to move and values of one's own.

use std::time::{Duration, Instant};

use gpui::{
  AppContext, Context, Entity, Pixels, Point, ScrollEvent, Size, Subscription, Task,
  Window, point, px,
};
use serde::{Deserialize, Serialize};

use crate::{
  saved::settings::{Settings, Values},
  text::i18n::Text,
};

/// Without input for this long, nobody is using the window.
const IDLE: Duration = Duration::from_secs(10);
const MOVE: Duration = Duration::from_millis(200);

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Strength {
  Gentle,
  Balanced,
  #[default]
  Aggressive,
}

impl Strength {
  pub const ALL: [Self; 3] = [Self::Gentle, Self::Balanced, Self::Aggressive];

  pub fn label(self) -> Text {
    match self {
      Self::Gentle => Text::BurnInGentle,
      Self::Balanced => Text::BurnInBalanced,
      Self::Aggressive => Text::BurnInAggressive,
    }
  }

  /// The middle and the end of what 1.x picks from.
  fn interval(self) -> Duration {
    Duration::from_secs(match self {
      Self::Gentle => 450,
      Self::Balanced => 90,
      Self::Aggressive => 45,
    })
  }

  fn distance(self) -> f32 {
    match self {
      Self::Gentle => 2.,
      Self::Balanced => 8.,
      Self::Aggressive => 48.,
    }
  }
}

/// The room to move in on each side, which a small window has less of.
pub fn margin(values: &Values, window: Size<Pixels>) -> f32 {
  if !values.burn_in_shift {
    return 0.;
  }
  let room = match (window.width.as_f32(), window.height.as_f32()) {
    (..640., _) | (_, ..360.) => 8.,
    (..1024., _) | (_, ..640.) => 32.,
    _ => f32::INFINITY,
  };
  values.burn_in_shift_preset.distance().min(room)
}

/// The Halton sequence in `-1..1`. It comes to every part of the area equally
/// often, which chance does not.
fn position(step: u32) -> Point<f32> {
  let halton = |base: u32| {
    let (mut rest, mut fraction, mut value) = (step, 1., 0.);
    while rest > 0 {
      fraction /= base as f32;
      value += fraction * (rest % base) as f32;
      rest /= base;
    }
    value * 2. - 1.
  };
  if step == 0 {
    return point(0., 0.);
  }
  point(halton(2), halton(3))
}

pub struct BurnInShift {
  /// What it runs with.
  strength: Option<Strength>,
  step: u32,
  moved_at: Instant,
  last_input: Instant,
  moving: Option<Task<()>>,
  _keys: Subscription,
}

impl BurnInShift {
  pub fn new(cx: &mut impl AppContext) -> Entity<Self> {
    cx.new(|cx| {
      cx.observe_global::<Settings>(Self::sync).detach();
      let mut shift = Self {
        strength: None,
        step: 0,
        moved_at: Instant::now(),
        last_input: Instant::now(),
        moving: None,
        _keys: cx.observe_keystrokes(|shift, _, _, _| shift.touch()),
      };
      shift.sync(cx);
      shift
    })
  }

  fn sync(&mut self, cx: &mut Context<Self>) {
    let values = Settings::get(cx).values();
    let strength = values.burn_in_shift.then_some(values.burn_in_shift_preset);
    if self.strength == strength {
      return;
    }
    self.strength = strength;
    self.step = 0;
    self.moving = strength.map(|strength| {
      cx.spawn(async move |shift, cx| {
        loop {
          cx.background_executor().timer(strength.interval()).await;
          while let Ok(Some(rest)) = shift.read_with(cx, Self::in_use_for) {
            cx.background_executor().timer(rest).await;
          }
          let moved = shift.update(cx, |shift, cx| {
            shift.step = shift.step.wrapping_add(1);
            shift.moved_at = Instant::now();
            cx.notify();
          });
          if moved.is_err() {
            return;
          }
        }
      })
    });
    cx.notify();
  }

  /// How long to wait at least before it may move.
  fn in_use_for(&self, cx: &gpui::App) -> Option<Duration> {
    let rest = IDLE.saturating_sub(self.last_input.elapsed());
    let waits = Settings::get(cx).values().burn_in_shift_idle_only;
    (waits && !rest.is_zero()).then_some(rest)
  }

  pub fn touch(&mut self) {
    self.last_input = Instant::now();
  }

  /// Notices the pointer wherever it is, also over what keeps it to itself.
  pub fn watch_pointer(shift: &Entity<Self>, window: &mut Window) {
    let moved = shift.clone();
    window.on_mouse_event(move |_: &gpui::MouseMoveEvent, phase, _, cx| {
      if phase.capture() {
        moved.update(cx, |shift, _| shift.touch());
      }
    });
    let pressed = shift.clone();
    window.on_mouse_event(move |_: &gpui::MouseDownEvent, phase, _, cx| {
      if phase.capture() {
        pressed.update(cx, |shift, _| shift.touch());
      }
    });
    let scrolled = shift.clone();
    window.on_mouse_event(move |_: &ScrollEvent, phase, _, cx| {
      if phase.capture() {
        scrolled.update(cx, |shift, _| shift.touch());
      }
    });
  }

  /// Where the content is within its margin. Asks for the next frame while it
  /// moves.
  pub fn offset(&self, margin: f32, window: &Window, cx: &gpui::App) -> Point<Pixels> {
    let progress = self.moved_at.elapsed().div_duration_f32(MOVE).min(1.);
    let progress = if cx.reduce_motion() { 1. } else { progress };
    if progress < 1. {
      window.request_animation_frame();
    }
    let (from, to) = (position(self.step.saturating_sub(1)), position(self.step));
    let at = |from: f32, to: f32| px(((from + (to - from) * progress) * margin).round());
    point(at(from.x, to.x), at(from.y, to.y))
  }
}

#[cfg(test)]
mod tests {
  use gpui::{
    Modifiers, MouseButton, Render, TestAppContext, VisualTestContext, canvas,
    prelude::*, size,
  };

  use super::*;

  /// A window with nothing in it.
  struct Area(Entity<BurnInShift>);

  impl Render for Area {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
      let shift = self.0.clone();
      canvas(
        |_, _, _| (),
        move |_, (), window, _| BurnInShift::watch_pointer(&shift, window),
      )
      .size_full()
    }
  }

  fn open(
    idle_only: bool,
    cx: &mut TestAppContext,
  ) -> (Entity<BurnInShift>, &mut VisualTestContext) {
    cx.update(|cx| {
      cx.set_global(Settings::in_memory());
      cx.set_reduce_motion(true);
      Settings::update(cx, |values| {
        values.burn_in_shift = true;
        values.burn_in_shift_preset = Strength::Balanced;
        values.burn_in_shift_idle_only = idle_only;
      });
    });
    let (area, cx) = cx.add_window_view(|_, cx| Area(BurnInShift::new(cx)));
    (area.read_with(cx, |area, _| area.0.clone()), cx)
  }

  fn pass(seconds: u64, cx: &mut VisualTestContext) {
    cx.executor().advance_clock(Duration::from_secs(seconds));
    cx.run_until_parked();
  }

  #[gpui::test]
  fn it_moves_after_each_interval_until_it_is_turned_off(cx: &mut TestAppContext) {
    let (shift, cx) = open(false, cx);
    let offset = |cx: &mut VisualTestContext| {
      cx.update(|window, cx| shift.read(cx).offset(48., window, cx))
    };
    pass(89, cx);
    assert_eq!(offset(cx), point(px(0.), px(0.)));
    pass(1, cx);
    assert_eq!(offset(cx), point(px(0.), px(-16.)));
    pass(90, cx);
    assert_eq!(offset(cx), point(px(-24.), px(16.)));

    // Another setting does not start it over, another strength does.
    cx.update(|_, cx| Settings::update(cx, |values| values.close_to_tray = true));
    pass(90, cx);
    assert_eq!(shift.read_with(cx, |shift, _| shift.step), 3);
    cx.update(|_, cx| {
      Settings::update(cx, |values| {
        values.burn_in_shift_preset = Strength::Aggressive;
      })
    });
    assert_eq!(offset(cx), point(px(0.), px(0.)));
    pass(45, cx);
    assert_eq!(shift.read_with(cx, |shift, _| shift.step), 1);

    cx.update(|_, cx| Settings::update(cx, |values| values.burn_in_shift = false));
    pass(900, cx);
    assert_eq!(offset(cx), point(px(0.), px(0.)));
  }

  #[gpui::test]
  fn it_waits_while_someone_uses_the_window(cx: &mut TestAppContext) {
    let (shift, cx) = open(true, cx);
    let long_ago = Instant::now() - 2 * IDLE;
    let step = |cx: &mut VisualTestContext| shift.read_with(cx, |shift, _| shift.step);
    let at = point(px(9.), px(9.));
    let inputs: [&dyn Fn(&mut VisualTestContext); 4] = [
      &|cx| cx.simulate_keystrokes("a"),
      &|cx| cx.simulate_mouse_move(at, None, Modifiers::none()),
      &|cx| cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::none()),
      &|cx| {
        cx.simulate_event(ScrollEvent {
          position: at,
          ..ScrollEvent::default()
        })
      },
    ];
    for (moves, input) in (0..).zip(inputs) {
      input(cx);
      pass(90, cx);
      assert_eq!(step(cx), moves, "it moved during input");
      shift.update(cx, |shift, _| shift.last_input = long_ago);
      pass(IDLE.as_secs(), cx);
      assert_eq!(step(cx), moves + 1, "it did not move without input");
    }
  }

  #[test]
  fn it_uses_the_whole_area_and_stays_in_it() {
    assert_eq!(position(0), point(0., 0.));
    let mut quarters = [0; 4];
    for step in 1..=400 {
      let at = position(step);
      assert!(at.x.abs() <= 1. && at.y.abs() <= 1.);
      quarters[usize::from(at.x >= 0.) * 2 + usize::from(at.y >= 0.)] += 1;
    }
    assert!(quarters.iter().all(|count| (85..=115).contains(count)));
  }

  #[test]
  fn it_moves_every_time() {
    for step in 0..1_000 {
      assert_ne!(position(step), position(step + 1), "step {step}");
    }
  }

  #[test]
  fn a_small_window_keeps_its_room() {
    let mut values = Values {
      burn_in_shift_preset: Strength::Aggressive,
      ..Values::default()
    };
    let margin =
      |values: &Values, width, height| margin(values, size(px(width), px(height)));
    assert_eq!(margin(&values, 1_920., 1_080.), 0.);
    values.burn_in_shift = true;
    assert_eq!(margin(&values, 1_920., 1_080.), 48.);
    assert_eq!(margin(&values, 800., 1_080.), 32.);
    assert_eq!(margin(&values, 1_920., 170.), 8.);
    assert_eq!(margin(&values, 320., 1_080.), 8.);
    values.burn_in_shift_preset = Strength::Gentle;
    assert_eq!(margin(&values, 320., 1_080.), 2.);
  }
}
