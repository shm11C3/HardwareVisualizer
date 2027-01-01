//! Finds text that is drawn but that assistive technology is not told about. GPUI
//! leaves such a text out without a word.

use std::{
  borrow::Cow,
  collections::BTreeSet,
  sync::{Arc, Mutex},
};

use gpui::{
  Bounds, DevicePixels, Font, FontId, FontMetrics, FontRun, Global, GlyphId, LineLayout,
  NoopTextSystem, Pixels, PlatformTextSystem, RenderGlyphParams, Result, Size,
  TestAppContext, TextRenderingMode,
};

use super::*;

/// Keeps every text that the app lays out to draw it.
#[derive(Default)]
struct Recorder(Mutex<BTreeSet<String>>);

impl PlatformTextSystem for Recorder {
  fn layout_line(&self, text: &str, font_size: Pixels, runs: &[FontRun]) -> LineLayout {
    self.0.lock().unwrap().insert(text.to_owned());
    NoopTextSystem.layout_line(text, font_size, runs)
  }

  fn add_fonts(&self, fonts: Vec<Cow<'static, [u8]>>) -> Result<()> {
    NoopTextSystem.add_fonts(fonts)
  }

  fn all_font_names(&self) -> Vec<String> {
    NoopTextSystem.all_font_names()
  }

  fn font_id(&self, font: &Font) -> Result<FontId> {
    NoopTextSystem.font_id(font)
  }

  fn font_metrics(&self, font: FontId) -> FontMetrics {
    NoopTextSystem.font_metrics(font)
  }

  fn typographic_bounds(&self, font: FontId, glyph: GlyphId) -> Result<Bounds<f32>> {
    NoopTextSystem.typographic_bounds(font, glyph)
  }

  fn advance(&self, font: FontId, glyph: GlyphId) -> Result<Size<f32>> {
    NoopTextSystem.advance(font, glyph)
  }

  fn glyph_for_char(&self, font: FontId, character: char) -> Option<GlyphId> {
    NoopTextSystem.glyph_for_char(font, character)
  }

  fn glyph_raster_bounds(
    &self,
    params: &RenderGlyphParams,
  ) -> Result<Bounds<DevicePixels>> {
    NoopTextSystem.glyph_raster_bounds(params)
  }

  fn rasterize_glyph(
    &self,
    params: &RenderGlyphParams,
    bounds: Bounds<DevicePixels>,
  ) -> Result<(Size<DevicePixels>, Vec<u8>)> {
    NoopTextSystem.rasterize_glyph(params, bounds)
  }

  fn recommended_rendering_mode(&self, font: FontId, size: Pixels) -> TextRenderingMode {
    NoopTextSystem.recommended_rendering_mode(font, size)
  }
}

struct Drawn(Arc<Recorder>);

impl Global for Drawn {}

/// An app that tells which texts it draws, in place of the one a test is given.
pub fn recorded(cx: &mut TestAppContext) -> TestAppContext {
  let recorder = Arc::new(Recorder::default());
  let dispatcher = cx.dispatcher.clone();
  let mut app =
    TestAppContext::build_with_text_system(dispatcher, None, recorder.clone());
  app.set_global(Drawn(recorder));
  let ended = app.clone();
  cx.on_quit(move || ended.quit());
  app
}

/// The marks along the axes of a chart, and a bullet or a dash. The chart has a name
/// that says what it shows.
fn is_mark(text: &str) -> bool {
  let words = text.split(|character: char| !character.is_alphabetic());
  words.map(str::len).max() < Some(3)
}

impl Interface {
  /// The texts on screen that no node of the accessibility tree has.
  pub fn unread(&mut self) -> Vec<String> {
    let recorder = self.window.update(|_, cx| {
      // Or a text that was on screen before would not be laid out again.
      cx.text_system().add_fonts(Vec::new()).unwrap();
      cx.global::<Drawn>().0.clone()
    });
    recorder.0.lock().unwrap().clear();
    let tree = self.tree();
    let nodes = tree["nodes"].as_object().unwrap().values();
    let said: Vec<_> = nodes
      .flat_map(|node| {
        ["label", "value", "description", "placeholder"].map(|said| &node["aria"][said])
      })
      .filter_map(Value::as_str)
      .collect();
    let drawn = std::mem::take(&mut *recorder.0.lock().unwrap());
    let is_read = |text: &String| {
      // What does not fit is cut off on the screen only.
      let text = text.trim_end_matches('…');
      said.iter().any(|said| said.contains(text))
    };
    drawn
      .into_iter()
      .filter(|text| !is_mark(text) && !is_read(text))
      .collect()
  }
}
