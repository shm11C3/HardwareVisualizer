//! What the window shows when the app cannot start.

use gpui::{
  Context, FontWeight, IntoElement, ParentElement, Render, Styled, Window, div,
  prelude::*, px,
};
use gpui_component::button::{Button, ButtonVariants};

use crate::{
  i18n::{Text, message, t},
  theme::Palette,
};

pub struct Notice(pub String);

impl Render for Notice {
  fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
    let palette = Palette::get(cx);
    div()
      .flex()
      .size_full()
      .items_center()
      .justify_center()
      .p_8()
      .bg(palette.background)
      .text_color(palette.foreground)
      .text_size(px(15.))
      .child(self.0.clone())
  }
}

/// The last 1.x version, the only kind that can still convert (ADR 0025).
/// Until that one is out, the newest that converts.
const CONVERTING_VERSION: &str = "1.14.0";

/// The one file to install. `None` on Linux, where it has to be the package type
/// that is installed, which this version does not know yet.
fn installer() -> Option<String> {
  let ending = if cfg!(windows) {
    "x64_en-US.msi"
  } else if cfg!(target_os = "macos") {
    "aarch64.dmg"
  } else {
    return None;
  };
  Some(format!("HardwareVisualizer_{CONVERTING_VERSION}_{ending}"))
}

/// Leads to the version that converts the SQLite history of 1.x. The release
/// page lists more than twenty files, so the notice names the right one.
pub struct Unconverted;

impl Render for Unconverted {
  fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
    const RELEASES: &str = "https://github.com/shm11C3/HardwareVisualizer/releases";
    let palette = Palette::get(cx);
    let all_files = format!("{RELEASES}/tag/v{CONVERTING_VERSION}");
    let file = installer();
    let (install, button, url) = match &file {
      Some(file) => (
        t(cx, Text::ConvertDownload).to_owned(),
        t(cx, Text::Download),
        format!("{RELEASES}/download/v{CONVERTING_VERSION}/{file}"),
      ),
      None => (
        message::convert_download_any(cx, CONVERTING_VERSION),
        t(cx, Text::OpenDownloads),
        all_files.clone(),
      ),
    };
    let download = Button::new("download")
      .primary()
      .label(button)
      .on_click(move |_, _, cx| cx.open_url(&url));
    let direct = file.is_some();
    let step = |number: &'static str| {
      div()
        .flex()
        .gap_3()
        .child(div().w_4().font_weight(FontWeight::SEMIBOLD).child(number))
    };
    div()
      .flex()
      .flex_col()
      .size_full()
      .justify_center()
      .gap_4()
      .p_8()
      .bg(palette.background)
      .text_color(palette.foreground)
      .text_size(px(14.))
      .child(
        div()
          .text_size(px(18.))
          .font_weight(FontWeight::SEMIBOLD)
          .child(t(cx, Text::UnconvertedTitle)),
      )
      .child(message::unconverted_body(cx, CONVERTING_VERSION))
      .child(
        step("1.").child(
          div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .gap_2()
            .child(install)
            .child(
              div()
                .flex()
                .items_center()
                .gap_3()
                .when_some(file, |row, file| {
                  row.child(
                    div()
                      .px_3()
                      .py_1()
                      .rounded_md()
                      .bg(palette.muted)
                      .font_weight(FontWeight::SEMIBOLD)
                      .child(file),
                  )
                })
                .child(download),
            ),
        ),
      )
      .child(
        step("2.").child(
          div()
            .flex_1()
            .min_w_0()
            .child(message::convert_in_app(cx, CONVERTING_VERSION)),
        ),
      )
      .child(step("3.").child(t(cx, Text::ConvertReturn)))
      .when(direct, |notice| {
        notice.child(
          div().flex().child(
            Button::new("all-files")
              .link()
              .label(message::all_files(cx, CONVERTING_VERSION))
              .on_click(move |_, _, cx| cx.open_url(&all_files)),
          ),
        )
      })
  }
}
