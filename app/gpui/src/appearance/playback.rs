//! Draws the background picture of one window and plays it when it moves.
//!
//! GPUI's own playback of a GIF draws at the rate of the screen and stops in a window
//! without focus, where this app is often left on a second screen.

use std::time::Duration;

use gpui::{
  Context, Empty, IntoElement, ObjectFit, Render, Task, Window, img, prelude::*,
};
use uuid::Uuid;

use super::pictures;

/// A GIF that is faster than this skips steps.
const SHORTEST_WAIT: Duration = Duration::from_millis(33);

/// The step to show after `elapsed`, and how long until the next one. It starts over
/// after the last one.
fn step_at(
  lasts: impl Iterator<Item = Duration> + Clone,
  elapsed: Duration,
) -> (usize, Duration) {
  let round: Duration = lasts.clone().sum();
  let into_round = elapsed.as_nanos() % round.as_nanos().max(1);
  let mut left = Duration::from_nanos(into_round as u64);
  for (step, lasts) in lasts.enumerate() {
    if left < lasts {
      return (step, lasts - left);
    }
    left -= lasts;
  }
  // Nothing lasts at all.
  (0, Duration::ZERO)
}

struct Playing {
  id: Uuid,
  _task: Task<()>,
}

pub struct Background {
  /// `None` while nothing has to move.
  playing: Option<Playing>,
  step: usize,
}

impl Background {
  pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
    // A hidden window is not drawn, so rendering cannot stop it.
    cx.observe_window_visibility(window, |this, _, window, cx| this.sync(window, cx))
      .detach();
    Self {
      playing: None,
      step: 0,
    }
  }

  /// Starts or stops playing. Whatever else decides this draws the windows again.
  fn sync(&mut self, window: &Window, cx: &mut Context<Self>) {
    let plays = pictures::shown(cx)
      .filter(|(_, steps)| {
        steps.len() > 1
          && window.is_visible()
          && !cx.reduce_motion()
          && pictures::opacity(cx) > 0.
      })
      .map(|(id, _)| id);
    if self.playing.as_ref().map(|playing| playing.id) == plays {
      return;
    }
    self.step = 0;
    self.playing = plays.map(|id| {
      let since = cx.background_executor().now();
      let task = cx.spawn(async move |this, cx| {
        loop {
          let elapsed = cx.background_executor().now() - since;
          let Ok(wait) = this.update(cx, |this, cx| this.turn_to(elapsed, cx)) else {
            return;
          };
          cx.background_executor()
            .timer(wait.max(SHORTEST_WAIT))
            .await;
        }
      });
      Playing { id, _task: task }
    });
  }

  /// Shows the step for `elapsed` and says how long it stays.
  fn turn_to(&mut self, elapsed: Duration, cx: &mut Context<Self>) -> Duration {
    let Some((_, steps)) = pictures::shown(cx) else {
      return Duration::ZERO;
    };
    let (step, wait) = step_at(steps.iter().map(|step| step.lasts), elapsed);
    if self.step != step {
      let previous = steps.get(self.step).map(|step| step.picture.clone());
      self.step = step;
      cx.notify();
      // GPUI would keep a second copy of every step on the GPU. Copying one there
      // again in the next round costs little.
      if let Some(previous) = previous {
        cx.drop_image(previous, None);
      }
    }
    wait
  }
}

impl Render for Background {
  /// Fills the main window, over the background of the theme.
  fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
    self.sync(window, cx);
    let step = pictures::shown(cx).and_then(|(_, steps)| steps.get(self.step));
    let Some(step) = step else {
      return Empty.into_any_element();
    };
    let (level, is_fading) = pictures::fading(cx);
    if is_fading {
      window.request_animation_frame();
    }
    img(step.picture.clone())
      .absolute()
      .inset_0()
      .size_full()
      .object_fit(ObjectFit::Cover)
      .opacity(pictures::opacity(cx) * level)
      .into_any_element()
  }
}

#[cfg(test)]
mod tests {
  use gpui::{TestAppContext, VisualTestContext, WindowVisibility};

  use super::{super::pictures::tests::moving_gif, *};
  use crate::saved::settings::Settings;

  #[test]
  fn the_steps_follow_the_time_and_start_over() {
    let milliseconds = Duration::from_millis;
    let lasts = [100, 20, 300].map(milliseconds);
    for (elapsed, step, wait) in [
      (0, 0, 100),
      (99, 0, 1),
      (100, 1, 20),
      // A late wake-up skips what is over.
      (130, 2, 290),
      (419, 2, 1),
      (420, 0, 100),
      (4_300, 1, 20),
    ] {
      assert_eq!(
        step_at(lasts.into_iter(), milliseconds(elapsed)),
        (step, milliseconds(wait)),
        "after {elapsed} ms"
      );
    }
  }

  fn pass(milliseconds: u64, cx: &mut VisualTestContext) {
    let time = Duration::from_millis(milliseconds);
    cx.executor().advance_clock(time);
    cx.run_until_parked();
  }

  #[gpui::test]
  fn a_picture_goes_before_the_next_one_comes(cx: &mut TestAppContext) {
    let folder = tempfile::tempdir().unwrap();
    std::fs::create_dir(folder.path().join("BgImages")).unwrap();
    let [first, second] = [1, 2].map(|number| {
      let id = Uuid::from_u128(number);
      let file = folder.path().join(format!("BgImages/bg-img-{id}.png"));
      image::RgbImage::new(4, 4).save(file).unwrap();
      id
    });
    cx.update(|cx| {
      cx.set_global(Settings::in_memory());
      pictures::start(Some(folder.path().into()), cx);
    });
    let (_, cx) = cx.add_window_view(Background::new);
    let choose = |id, cx: &mut VisualTestContext| {
      cx.update(|_, cx| pictures::choose(id, cx));
      cx.run_until_parked();
    };
    let state = |cx: &mut VisualTestContext| {
      cx.update(|_, cx| {
        let id = pictures::shown(cx).map(|(id, _)| id);
        (id, pictures::fading(cx).0)
      })
    };
    let half = pictures::FADE.as_millis() as u64 / 2;

    choose(Some(first), cx);
    assert_eq!(state(cx), (Some(first), 0.));
    pass(half, cx);
    assert_eq!(state(cx), (Some(first), 0.5));
    pass(half, cx);
    assert_eq!(state(cx), (Some(first), 1.));

    choose(Some(second), cx);
    pass(half, cx);
    assert_eq!(state(cx), (Some(first), 0.5));
    // The one before comes back from where it is, in the time that it took to go.
    choose(Some(first), cx);
    assert_eq!(state(cx), (Some(first), 0.5));
    pass(half, cx);
    assert_eq!(state(cx), (Some(first), 1.));

    choose(Some(second), cx);
    pass(2 * half, cx);
    assert_eq!(state(cx), (Some(second), 0.));
    pass(2 * half, cx);
    assert_eq!(state(cx), (Some(second), 1.));

    choose(None, cx);
    pass(half, cx);
    assert_eq!(state(cx), (Some(second), 0.5));
    pass(half, cx);
    assert_eq!(state(cx).0, None);

    cx.update(|_, cx| cx.set_reduce_motion(true));
    choose(Some(first), cx);
    assert_eq!(state(cx), (Some(first), 1.), "reduced motion");
    choose(Some(second), cx);
    assert_eq!(state(cx), (Some(second), 1.), "reduced motion");
  }

  #[gpui::test]
  fn an_added_picture_is_shown_and_listed(cx: &mut TestAppContext) {
    let folder = tempfile::tempdir().unwrap();
    let original = folder.path().join("photo.png");
    image::RgbImage::new(4, 4).save(&original).unwrap();
    cx.update(|cx| {
      cx.set_global(Settings::in_memory());
      pictures::start(Some(folder.path().into()), cx);
      pictures::add(original.clone(), cx);
    });
    cx.run_until_parked();
    let listed = |cx: &mut TestAppContext| {
      cx.update(|cx| {
        let list = cx.global::<pictures::Pictures>().list.iter();
        let made =
          list.map(|picture| (picture.id, picture.thumbnail.clone().unwrap().id));
        made.collect::<Vec<_>>()
      })
    };
    let first = listed(cx);
    assert_eq!(first.len(), 1);
    let shown = |cx: &mut TestAppContext| {
      cx.update(|cx| pictures::shown(cx).map(|(id, steps)| (id, steps.len())))
    };
    assert_eq!(shown(cx), Some((first[0].0, 1)));

    cx.update(|cx| pictures::add(original, cx));
    cx.run_until_parked();
    let both = listed(cx);
    assert_eq!(both.len(), 2);
    assert_eq!(both[1], first[0], "its thumbnail is not made again");
    cx.executor().advance_clock(pictures::FADE);
    cx.run_until_parked();
    assert_eq!(shown(cx), Some((both[0].0, 1)));
  }

  #[gpui::test]
  fn a_gif_plays_only_while_it_can_be_seen(cx: &mut TestAppContext) {
    let folder = tempfile::tempdir().unwrap();
    std::fs::create_dir(folder.path().join("BgImages")).unwrap();
    let [first, second] = [1, 2].map(|number| {
      let id = Uuid::from_u128(number);
      let file = folder.path().join(format!("BgImages/bg-img-{id}.gif"));
      std::fs::write(file, moving_gif(&[100, 100, 100])).unwrap();
      id
    });
    cx.update(|cx| {
      cx.set_global(Settings::in_memory());
      Settings::update(cx, |values| {
        values.selected_background_img = Some(first.to_string());
      });
      pictures::start(Some(folder.path().into()), cx);
    });
    let (background, cx) = cx.add_window_view(Background::new);
    cx.run_until_parked();
    let state = |cx: &mut VisualTestContext| {
      background.read_with(cx, |view, _| (view.playing.is_some(), view.step))
    };
    assert_eq!(state(cx), (true, 0));
    pass(100, cx);
    assert_eq!(state(cx), (true, 1));
    pass(200, cx);
    assert_eq!(state(cx), (true, 0));

    pass(100, cx);
    cx.update(|_, cx| pictures::choose(Some(second), cx));
    cx.run_until_parked();
    pass(pictures::FADE.as_millis() as u64, cx);
    assert_eq!(
      state(cx),
      (true, 0),
      "another picture starts at its first step"
    );

    pass(100, cx);
    cx.simulate_visibility_change(WindowVisibility::Hidden);
    cx.run_until_parked();
    assert_eq!(state(cx), (false, 0), "a hidden window");
    cx.simulate_visibility_change(WindowVisibility::Visible);
    cx.run_until_parked();
    assert_eq!(state(cx), (true, 0));

    cx.update(|_, cx| cx.set_reduce_motion(true));
    pass(100, cx);
    assert_eq!(state(cx), (false, 0), "reduced motion");
    cx.update(|_, cx| cx.set_reduce_motion(false));
    cx.run_until_parked();
    assert_eq!(state(cx), (true, 0));

    cx.update(|_, cx| pictures::preview_opacity(Some(0), cx));
    cx.run_until_parked();
    assert_eq!(state(cx), (false, 0), "nothing of it shows");
  }
}
