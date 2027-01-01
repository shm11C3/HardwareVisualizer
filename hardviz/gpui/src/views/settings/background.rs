//! The picture behind the window: choosing, adding and deleting one, and how much
//! of it shows.

use gpui::{
  App, Context, Div, Entity, IntoElement, ObjectFit, ParentElement, PathPromptOptions,
  Render, SharedString, Styled, Window, accesskit::Toggled, div, img, prelude::*, px,
};
use gpui_component::{
  Disableable, Sizable,
  button::{Button, ButtonVariants},
  slider::{SliderEvent, SliderState},
};
use uuid::Uuid;

use super::{percent, percent_slider, row};
use crate::{
  appearance::{
    pictures::{self, Failure, Picture, Pictures},
    theme::Palette,
  },
  saved::settings::{ImageOpacity, Settings},
  text::i18n::{Text, message, t},
  ui::{
    icon::{Icon, icon},
    label::named,
    parts::{failure_note, note},
  },
};

const TILE: f32 = 80.;

pub struct BackgroundSettings {
  opacity: Entity<SliderState>,
}

impl BackgroundSettings {
  pub fn new(cx: &mut Context<Self>) -> Self {
    // The window can close while the slider is held.
    pictures::preview_opacity(None, cx);
    cx.observe_global::<Pictures>(|_, cx| cx.notify()).detach();
    cx.observe_global::<Settings>(|_, cx| cx.notify()).detach();
    let saved = Settings::get(cx).values().background_img_opacity.0;
    let opacity = percent_slider::state(0, saved, cx);
    cx.subscribe(&opacity, |_, _, event: &SliderEvent, cx| match event {
      SliderEvent::Change(value) => {
        pictures::preview_opacity(Some(percent(*value)), cx);
      }
      SliderEvent::Release(value) => {
        let opacity = ImageOpacity(percent(*value));
        Settings::update(cx, |values| values.background_img_opacity = opacity);
        pictures::preview_opacity(None, cx);
      }
    })
    .detach();
    Self { opacity }
  }
}

fn pick(cx: &mut App) {
  let picked = cx.prompt_for_paths(PathPromptOptions {
    files: true,
    directories: false,
    multiple: false,
    prompt: Some(t(cx, Text::AddPicture).into()),
  });
  cx.spawn(async move |cx| match picked.await {
    Ok(Ok(Some(files))) => {
      if let Some(file) = files.into_iter().next() {
        cx.update(|cx| pictures::add(file, cx));
      }
    }
    Ok(Err(error)) => tracing::error!(%error, "could not ask for a file"),
    // Cancelled.
    Ok(Ok(None)) | Err(_) => {}
  })
  .detach();
}

/// A choice in the list. The first one is no picture.
fn tile(
  id: impl Into<SharedString>,
  label: SharedString,
  chosen: Option<Uuid>,
  is_chosen: bool,
  cx: &App,
) -> gpui::Stateful<Div> {
  let palette = Palette::get(cx);
  div()
    .id(id.into())
    .role(gpui::Role::RadioButton)
    .aria_label(label)
    // Windows offers a radio button to assistive technology only with this state.
    .aria_toggled(if is_chosen {
      Toggled::True
    } else {
      Toggled::False
    })
    .tab_index(0)
    .flex()
    .items_center()
    .justify_center()
    .size(px(TILE))
    .rounded(px(12.))
    .overflow_hidden()
    .cursor_pointer()
    .border_2()
    .border_color(if is_chosen {
      palette.foreground
    } else {
      palette.muted_foreground.opacity(0.3)
    })
    .focus_visible(|style| style.border_color(palette.primary))
    .bg(palette.muted)
    .on_click(move |_, _, cx| pictures::choose(chosen, cx))
}

/// Stands where the first picture goes, and asks for it.
fn empty_tile(is_adding: bool, cx: &App) -> impl IntoElement + use<> {
  let palette = Palette::get(cx);
  let label = t(cx, Text::ChoosePicture);
  Button::new("choose-picture")
    .secondary()
    .size(px(TILE))
    .rounded(px(12.))
    .border_2()
    .border_color(palette.muted_foreground.opacity(0.3))
    .tooltip(label)
    .accessibility_label(label)
    .disabled(is_adding)
    .child(icon(Icon::Image, px(28.), palette.muted_foreground))
    .on_click(|_, _, cx| pick(cx))
}

fn picture_tile(
  index: usize,
  picture: &Picture,
  chosen: Option<Uuid>,
  cx: &App,
) -> impl IntoElement + use<> {
  let id = picture.id;
  let number = index + 1;
  let thumbnail = picture.thumbnail.clone().map(|thumbnail| {
    img(thumbnail)
      .size_full()
      .rounded(px(10.))
      .object_fit(ObjectFit::Cover)
  });
  let label = message::picture_number(cx, number);
  let delete = message::delete_picture(cx, number);
  div()
    .relative()
    .child(
      tile(
        format!("picture-{id}"),
        label.into(),
        Some(id),
        chosen == Some(id),
        cx,
      )
      .children(thumbnail),
    )
    .child(
      div().absolute().top(px(-8.)).right(px(-8.)).child(
        Button::new(SharedString::from(format!("delete-picture-{id}")))
          .secondary()
          .xsmall()
          .icon(gpui_component::Icon::default().path("icons/close.svg"))
          .tooltip(delete.clone())
          .accessibility_label(delete)
          .on_click(move |_, _, cx| pictures::remove(id, cx)),
      ),
    )
}

impl Render for BackgroundSettings {
  fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
    let saved = Settings::get(cx).values().background_img_opacity.0.min(100);
    if !pictures::is_previewing(cx) {
      percent_slider::follow(&self.opacity, saved, window, cx);
    }
    let pictures = cx.global::<Pictures>();
    let chosen = Settings::get(cx).values().selected_background_img.clone();
    let chosen = chosen.and_then(|id| Uuid::parse_str(&id).ok());
    let add = Button::new("add-picture")
      .secondary()
      .label(t(
        cx,
        if pictures.is_adding {
          Text::AddingPicture
        } else {
          Text::AddPicture
        },
      ))
      .disabled(pictures.is_adding)
      .on_click(|_, _, cx| pick(cx));
    let none = tile(
      "no-picture",
      t(cx, Text::NoPicture).into(),
      None,
      chosen.is_none(),
      cx,
    )
    .child(named(note(t(cx, Text::NoPicture), cx)));
    // The chosen picture can be gone from the folder.
    let tiles = if chosen.is_none() && pictures.list.is_empty() {
      div()
        .w_full()
        .child(empty_tile(pictures.is_adding, cx))
        .into_any_element()
    } else {
      let list = pictures.list.iter().enumerate();
      div()
        .id("pictures")
        .role(gpui::Role::RadioGroup)
        .aria_label(t(cx, Text::BackgroundPicture))
        .w_full()
        .flex()
        .flex_wrap()
        .gap_4()
        .child(none)
        .children(list.map(|(index, picture)| picture_tile(index, picture, chosen, cx)))
        .into_any_element()
    };
    let failure = pictures.failure.map(|failure| {
      let text = match failure {
        Failure::Add => Text::PictureNotAdded,
        Failure::Remove => Text::PictureNotDeleted,
      };
      failure_note("picture-failure", t(cx, text), cx).w_full()
    });
    let opacity = chosen.is_some().then(|| {
      let slider = percent_slider::view(&self.opacity, Text::PictureOpacity, cx);
      div()
        .pl_6()
        .child(row(Text::PictureOpacity, None, slider, cx))
    });
    div()
      .child(
        row(
          Text::BackgroundPicture,
          Some(Text::BackgroundPictureHint),
          add,
          cx,
        )
        .child(tiles)
        .children(failure),
      )
      .children(opacity)
  }
}
