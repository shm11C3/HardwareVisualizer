//! The user's pictures behind the main window, in the folder and under the names
//! 1.x uses.

use std::{
  borrow::Cow,
  collections::HashMap,
  io::Cursor,
  path::{Path, PathBuf},
  sync::{Arc, Mutex},
  time::{Duration, Instant},
};

use gpui::{App, Global, RenderImage, Task, ease_in_out};
use hardviz_core::utils::sync::lock_unpoisoned;
use image::{
  AnimationDecoder, DynamicImage, Frame, ImageDecoder, ImageFormat, ImageReader, Limits,
  codecs::gif::GifDecoder, imageops::FilterType,
};
use uuid::Uuid;

use crate::{appearance::transparency, saved::settings::Settings};

/// No screen needs more, and a photo can be many times larger.
const LARGEST: u32 = 3840;
/// Twice the size it is shown in, for screens with a high density.
const THUMBNAIL: u32 = 160;
/// Every step of a GIF stays decoded while it is chosen, so this bounds its memory.
const ANIMATION_BYTES: u64 = 64 * 1024 * 1024;
/// Browsers show a delay up to `TOO_FAST` as `SLOWED`, and GIFs are made for that.
const TOO_FAST: Duration = Duration::from_millis(10);
const SLOWED: Duration = Duration::from_millis(100);
/// How long a picture takes to go or to come, as in 1.x.
pub(super) const FADE: Duration = Duration::from_millis(500);
/// A GIF that moves is kept as `gif`, everything else as `png`.
const EXTENSIONS: [&str; 2] = ["png", "gif"];

/// A picture as it is kept.
#[derive(Clone)]
enum Original {
  Still(DynamicImage),
  /// The bytes of a GIF with more than one frame.
  Moving(Vec<u8>),
}

impl Original {
  fn of(bytes: Vec<u8>) -> Result<Self, String> {
    // Also tells that a GIF which cannot be shown at all is no picture.
    let first = decode(&bytes)?;
    Ok(if frame_count(&bytes) > 1 {
      Self::Moving(bytes)
    } else {
      Self::Still(first)
    })
  }

  /// Nothing shows more of a picture than this, and writing and reading a photo of
  /// the full size takes seconds.
  fn reduced(self) -> Self {
    match self {
      Self::Still(picture) => Self::Still(at_most(picture, LARGEST)),
      moving @ Self::Moving(_) => moving,
    }
  }

  /// The picture, or the first frame of it.
  fn still(self) -> Result<DynamicImage, String> {
    match self {
      Self::Still(picture) => Ok(picture),
      Self::Moving(bytes) => decode(&bytes),
    }
  }
}

/// One picture on the screen and how long it stays.
pub(super) struct Step {
  pub picture: Arc<RenderImage>,
  pub lasts: Duration,
}

/// Where the pictures are kept. A demo saves nothing.
#[derive(Clone)]
enum Store {
  Folder(PathBuf),
  Memory(Arc<Mutex<Vec<(Uuid, Original)>>>),
}

fn file(folder: &Path, id: Uuid, extension: &str) -> PathBuf {
  folder.join(format!("bg-img-{id}.{extension}"))
}

/// `None` for other files in the folder.
fn id_of(name: &str) -> Option<Uuid> {
  let (id, extension) = name.strip_prefix("bg-img-")?.rsplit_once('.')?;
  if !EXTENSIONS.contains(&extension) {
    return None;
  }
  Uuid::parse_str(id).ok()
}

/// JPEG, PNG or the first frame of a GIF, turned the way the camera was held.
fn decode(bytes: &[u8]) -> Result<DynamicImage, String> {
  let reader = ImageReader::new(Cursor::new(bytes))
    .with_guessed_format()
    .map_err(|e| e.to_string())?;
  let mut decoder = reader.into_decoder().map_err(|e| e.to_string())?;
  // Unlike `ImageReader::decode`, this path does not check the size of the result,
  // which a small file can claim to be many gigabytes.
  let mut limits = Limits::default();
  limits
    .reserve(decoder.total_bytes())
    .and_then(|()| decoder.set_limits(limits))
    .map_err(|e| e.to_string())?;
  let orientation = decoder.orientation().map_err(|e| e.to_string())?;
  let mut picture = DynamicImage::from_decoder(decoder).map_err(|e| e.to_string())?;
  picture.apply_orientation(orientation);
  Ok(picture)
}

fn at_most(picture: DynamicImage, size: u32) -> DynamicImage {
  if picture.width().max(picture.height()) <= size {
    return picture;
  }
  picture.resize(size, size, FilterType::Triangle)
}

/// The middle of the picture. It is cut out first: a long and narrow picture that is
/// made to fill the square would take gigabytes on the way.
fn thumbnail(picture: &DynamicImage) -> DynamicImage {
  let (width, height) = (picture.width(), picture.height());
  let side = width.min(height);
  picture
    .crop_imm((width - side) / 2, (height - side) / 2, side, side)
    .resize_exact(THUMBNAIL, THUMBNAIL, FilterType::Triangle)
}

fn for_the_screen(picture: DynamicImage) -> Arc<RenderImage> {
  let mut picture = picture.into_rgba8();
  // GPUI wants blue first.
  // `pixels_mut` takes most of a second for a large picture in a development build.
  let bytes: &mut [u8] = &mut picture;
  for pixel in bytes.as_chunks_mut().0 {
    let [red, green, blue, alpha] = *pixel;
    *pixel = [blue, green, red, alpha];
  }
  Arc::new(RenderImage::new(vec![Frame::new(picture)]))
}

/// The frames of a GIF, counted without decoding them. 0 for any other file.
fn frame_count(bytes: &[u8]) -> u64 {
  let mut options = gif::DecodeOptions::new();
  options.skip_frame_decoding(true);
  let Ok(mut decoder) = options.read_info(bytes) else {
    return 0;
  };
  let mut count = 0;
  while let Ok(Some(_)) = decoder.next_frame_info() {
    count += 1;
  }
  count
}

/// One size for all frames, so that together they take at most `budget` bytes.
fn frame_size(width: u32, height: u32, frames: u64, budget: u64) -> (u32, u32) {
  let full = f64::from(width) * f64::from(height) * 4. * frames as f64;
  let scale = (budget as f64 / full)
    .sqrt()
    .min(f64::from(LARGEST) / f64::from(width.max(height)))
    .min(1.);
  let reduced = |side: u32| ((f64::from(side) * scale) as u32).max(1);
  (reduced(width), reduced(height))
}

/// The steps of a GIF. A broken frame ends it, as long as there is one before.
fn animation(bytes: &[u8], budget: u64) -> Result<Vec<Step>, String> {
  let mut decoder = GifDecoder::new(Cursor::new(bytes)).map_err(|e| e.to_string())?;
  // Without limits a made-up canvas size is allocated as asked.
  decoder
    .set_limits(Limits::default())
    .map_err(|e| e.to_string())?;
  let (width, height) = decoder.dimensions();
  let (width, height) = frame_size(width, height, frame_count(bytes), budget);
  // A side cannot go below 1, so very many frames may still not all fit.
  let room = budget / (u64::from(width) * u64::from(height) * 4);
  let mut steps = Vec::new();
  // One at a time, so that frames of the full size do not pile up.
  for frame in decoder.into_frames().take(room as usize) {
    let frame = match frame {
      Ok(frame) => frame,
      Err(error) if steps.is_empty() => return Err(error.to_string()),
      Err(error) => {
        tracing::warn!(%error, "the background picture ends early");
        break;
      }
    };
    let delay = Duration::from(frame.delay());
    let mut picture = DynamicImage::from(frame.into_buffer());
    if (picture.width(), picture.height()) != (width, height) {
      picture = picture.resize_exact(width, height, FilterType::Triangle);
    }
    steps.push(Step {
      picture: for_the_screen(picture),
      lasts: if delay <= TOO_FAST { SLOWED } else { delay },
    });
  }
  if steps.is_empty() {
    return Err("no frame".to_owned());
  }
  Ok(steps)
}

fn steps(original: Original) -> Result<Vec<Step>, String> {
  match original {
    Original::Still(picture) => Ok(vec![Step {
      picture: for_the_screen(at_most(picture, LARGEST)),
      lasts: Duration::ZERO,
    }]),
    Original::Moving(bytes) => animation(&bytes, ANIMATION_BYTES),
  }
}

/// None of these may run on the thread that draws.
impl Store {
  /// The latest one first: the ids begin with the time.
  fn ids(&self) -> Result<Vec<Uuid>, String> {
    let mut ids: Vec<Uuid> = match self {
      Self::Folder(folder) => match std::fs::read_dir(folder) {
        Ok(files) => files
          .filter_map(|file| id_of(file.ok()?.file_name().to_str()?))
          .collect(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(error) => return Err(format!("{}: {error}", folder.display())),
      },
      Self::Memory(kept) => {
        let kept = lock_unpoisoned(kept);
        kept.iter().map(|(id, _)| *id).collect()
      }
    };
    ids.sort_unstable_by(|a, b| b.cmp(a));
    Ok(ids)
  }

  fn read(&self, id: Uuid) -> Result<Original, String> {
    match self {
      Self::Folder(folder) => {
        let [png, gif] = EXTENSIONS.map(|extension| file(folder, id, extension));
        let failed = |file: &Path, error: String| format!("{}: {error}", file.display());
        match std::fs::read(&png) {
          Ok(bytes) => decode(&bytes)
            .map(Original::Still)
            .map_err(|error| failed(&png, error)),
          Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            std::fs::read(&gif)
              .map(Original::Moving)
              .map_err(|error| failed(&gif, error.to_string()))
          }
          Err(error) => Err(failed(&png, error.to_string())),
        }
      }
      Self::Memory(kept) => {
        let kept = lock_unpoisoned(kept);
        let found = kept.iter().find(|(kept, _)| *kept == id);
        found
          .map(|(_, original)| original.clone())
          .ok_or_else(|| format!("no picture {id}"))
      }
    }
  }

  /// Copies the picture, so that the original can go away. Also returns the copy, so
  /// that it does not have to be read again.
  fn add(&self, original: &Path) -> Result<(Uuid, Original), String> {
    let picture = std::fs::read(original)
      .map_err(|e| e.to_string())
      .and_then(Original::of)
      .map_err(|error| format!("{}: {error}", original.display()))?
      .reduced();
    let id = Uuid::now_v7();
    match self {
      Self::Folder(folder) => {
        let (extension, bytes) = match &picture {
          Original::Still(picture) => {
            let mut png = Vec::new();
            picture
              .write_to(&mut Cursor::new(&mut png), ImageFormat::Png)
              .map_err(|e| e.to_string())?;
            ("png", Cow::Owned(png))
          }
          Original::Moving(gif) => ("gif", Cow::Borrowed(gif.as_slice())),
        };
        let target = file(folder, id, extension);
        std::fs::create_dir_all(folder)
          .and_then(|()| std::fs::write(&target, bytes))
          .map_err(|error| {
            // A part of it would be listed as a picture.
            let _ = std::fs::remove_file(&target);
            format!("{}: {error}", target.display())
          })?;
      }
      Self::Memory(kept) => {
        let mut kept = lock_unpoisoned(kept);
        kept.push((id, picture.clone()));
      }
    }
    Ok((id, picture))
  }

  fn remove(&self, id: Uuid) -> Result<(), String> {
    match self {
      Self::Folder(folder) => {
        for extension in EXTENSIONS {
          let file = file(folder, id, extension);
          match std::fs::remove_file(&file) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
              return Err(format!("{}: {error}", file.display()));
            }
            _ => {}
          }
        }
        Ok(())
      }
      Self::Memory(kept) => {
        let mut kept = lock_unpoisoned(kept);
        kept.retain(|(kept, _)| *kept != id);
        Ok(())
      }
    }
  }
}

pub struct Picture {
  pub id: Uuid,
  /// `None` when the file cannot be read. It can still be deleted.
  pub thumbnail: Option<Arc<RenderImage>>,
}

/// How much of the shown picture is there while it comes or goes.
struct Fade {
  from: f32,
  to: f32,
  since: Instant,
  lasts: Duration,
}

impl Fade {
  fn is_over(&self, now: Instant) -> bool {
    now.saturating_duration_since(self.since) >= self.lasts
  }

  fn level(&self, now: Instant) -> f32 {
    if self.is_over(now) {
      return self.to;
    }
    let passed = now.saturating_duration_since(self.since);
    let progress = ease_in_out(passed.div_duration_f32(self.lasts));
    self.from + (self.to - self.from) * progress
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
  Add,
  Remove,
}

pub struct Pictures {
  store: Store,
  pub list: Vec<Picture>,
  pub is_adding: bool,
  pub failure: Option<Failure>,
  /// While the slider moves, before it is saved.
  opacity: Option<u8>,
  /// The chosen picture, with no steps when it cannot be read.
  shown: Option<(Uuid, Vec<Step>)>,
  fade: Fade,
  /// The picture that comes next, `None` for no picture, until it is shown.
  switching: Option<(Option<Uuid>, Task<()>)>,
  listing: Option<Task<()>>,
}

impl Global for Pictures {}

/// Without a `folder` it is a demo, with a picture of its own.
pub fn start(folder: Option<PathBuf>, cx: &mut App) {
  let store = folder.map_or_else(
    || {
      Store::Memory(Arc::new(Mutex::new(vec![(
        Uuid::now_v7(),
        Original::Still(hills()),
      )])))
    },
    |folder| Store::Folder(folder.join("BgImages")),
  );
  cx.set_global(Pictures {
    store,
    list: Vec::new(),
    is_adding: false,
    failure: None,
    opacity: None,
    shown: None,
    fade: Fade {
      from: 0.,
      to: 0.,
      since: cx.background_executor().now(),
      lasts: Duration::ZERO,
    },
    switching: None,
    listing: None,
  });
  cx.observe_global::<Settings>(follow).detach();
  follow(cx);
}

fn chosen(cx: &App) -> Option<Uuid> {
  let id = Settings::get(cx)
    .values()
    .selected_background_img
    .as_ref()?;
  Uuid::parse_str(id).ok()
}

/// Reads the chosen picture when it is another one than before.
fn follow(cx: &mut App) {
  let chosen = chosen(cx);
  let pictures = cx.global::<Pictures>();
  if pictures.shown.as_ref().map(|(id, _)| *id) == chosen {
    if pictures.switching.is_some() {
      // The one before was chosen again.
      cx.global_mut::<Pictures>().switching = None;
      fade(1., cx);
    }
    return;
  }
  if pictures
    .switching
    .as_ref()
    .is_some_and(|(next, _)| *next == chosen)
  {
    return;
  }
  let steps = chosen.map_or_else(
    || Task::ready(Vec::new()),
    |id| {
      let store = pictures.store.clone();
      cx.background_executor()
        .spawn(async move { steps_or_none(store.read(id)) })
    },
  );
  switch(chosen, steps, cx);
}

/// A picture that cannot be read shows nothing.
fn steps_or_none(original: Result<Original, String>) -> Vec<Step> {
  original
    .and_then(steps)
    .inspect_err(|error| tracing::warn!(%error, "no background picture"))
    .unwrap_or_default()
}

/// Lets the shown picture go once the next one is there, and then shows that one.
fn switch(next: Option<Uuid>, steps: Task<Vec<Step>>, cx: &mut App) {
  let switching = cx.spawn(async move |cx| {
    let steps = steps.await;
    let gone = cx.update(|cx| fade(0., cx));
    if !gone.is_zero() {
      cx.background_executor().timer(gone).await;
    }
    cx.update(|cx| show(next.map(|id| (id, steps)), cx));
  });
  cx.global_mut::<Pictures>().switching = Some((next, switching));
}

/// Starts from what shows now and says how long it takes.
fn fade(to: f32, cx: &mut App) -> Duration {
  let now = cx.background_executor().now();
  let is_still = cx.reduce_motion();
  let pictures = cx.global_mut::<Pictures>();
  let from = pictures.fade.level(now);
  let is_empty = pictures
    .shown
    .as_ref()
    .is_none_or(|(_, steps)| steps.is_empty());
  let lasts = if is_still || is_empty {
    Duration::ZERO
  } else {
    FADE.mul_f32((to - from).abs())
  };
  pictures.fade = Fade {
    from,
    to,
    since: now,
    lasts,
  };
  cx.refresh_windows();
  lasts
}

fn show(next: Option<(Uuid, Vec<Step>)>, cx: &mut App) {
  let pictures = cx.global_mut::<Pictures>();
  pictures.switching = None;
  let previous = std::mem::replace(&mut pictures.shown, next);
  for step in previous.into_iter().flat_map(|(_, steps)| steps) {
    cx.drop_image(step.picture, None);
  }
  fade(1., cx);
}

/// Reads the list again, for what 1.x or the user did to the folder.
pub fn list(cx: &mut App) {
  let pictures = cx.global::<Pictures>();
  let store = pictures.store.clone();
  // A file never changes under its id, so a thumbnail is made only once.
  let made = pictures.list.iter();
  let mut made: HashMap<_, _> = made
    .filter_map(|picture| Some((picture.id, picture.thumbnail.clone()?)))
    .collect();
  let read = cx.background_executor().spawn(async move {
    let ids = store.ids()?;
    let pictures = ids.into_iter().map(|id| Picture {
      id,
      thumbnail: made.remove(&id).or_else(|| {
        store
          .read(id)
          .and_then(Original::still)
          .inspect_err(|error| tracing::warn!(%error, "no thumbnail"))
          .ok()
          .map(|picture| for_the_screen(thumbnail(&picture)))
      }),
    });
    Ok::<_, String>(pictures.collect::<Vec<_>>())
  });
  let listing = cx.spawn(async move |cx| {
    let read = read.await;
    cx.update(|cx| {
      let list = match read {
        Ok(list) => list,
        Err(error) => {
          tracing::warn!(%error, "could not list the background pictures");
          return;
        }
      };
      let pictures = cx.global_mut::<Pictures>();
      pictures.listing = None;
      let mut previous = std::mem::replace(&mut pictures.list, list);
      previous.retain(|old| pictures.list.iter().all(|new| new.id != old.id));
      for thumbnail in previous.into_iter().filter_map(|p| p.thumbnail) {
        cx.drop_image(thumbnail, None);
      }
    });
  });
  cx.global_mut::<Pictures>().listing = Some(listing);
}

/// Copies `original` and shows it.
pub fn add(original: PathBuf, cx: &mut App) {
  let pictures = cx.global_mut::<Pictures>();
  if pictures.is_adding {
    return;
  }
  pictures.is_adding = true;
  pictures.failure = None;
  let store = pictures.store.clone();
  let adding = cx.background_executor().spawn(async move {
    let (id, original) = store.add(&original)?;
    let small = original.clone().still().ok();
    let thumbnail = small.map(|picture| for_the_screen(thumbnail(&picture)));
    let steps = steps_or_none(Ok(original));
    Ok::<_, String>((Picture { id, thumbnail }, steps))
  });
  cx.spawn(async move |cx| {
    let added = adding.await;
    cx.update(|cx| {
      let pictures = cx.global_mut::<Pictures>();
      pictures.is_adding = false;
      match added {
        Ok((picture, steps)) => {
          let id = picture.id;
          pictures.list.insert(0, picture);
          choose(Some(id), cx);
          // The choice may not have been saved.
          if chosen(cx) == Some(id) {
            switch(Some(id), Task::ready(steps), cx);
          }
          // For the thumbnails that were still being made.
          list(cx);
        }
        Err(error) => {
          tracing::error!(%error, "the picture was not added");
          pictures.failure = Some(Failure::Add);
        }
      }
    });
  })
  .detach();
}

/// Deletes the copy. The original is not touched.
pub fn remove(id: Uuid, cx: &mut App) {
  let pictures = cx.global_mut::<Pictures>();
  pictures.failure = None;
  let store = pictures.store.clone();
  let removing = cx
    .background_executor()
    .spawn(async move { store.remove(id) });
  cx.spawn(async move |cx| {
    let removed = removing.await;
    cx.update(|cx| {
      if let Err(error) = removed {
        tracing::error!(%error, "the picture was not deleted");
        cx.global_mut::<Pictures>().failure = Some(Failure::Remove);
        return;
      }
      if chosen(cx) == Some(id) {
        choose(None, cx);
      }
      // It is gone even when the choice could not be saved.
      if chosen(cx) == Some(id) {
        show(Some((id, Vec::new())), cx);
      }
      list(cx);
    });
  })
  .detach();
}

pub fn choose(id: Option<Uuid>, cx: &mut App) {
  Settings::update(cx, |values| {
    values.selected_background_img = id.map(|id| id.to_string());
  });
  // The slider goes away with the last choice and can still be held.
  preview_opacity(None, cx);
}

/// Shows an opacity that is not saved yet. `None` shows the saved one.
pub fn preview_opacity(opacity: Option<u8>, cx: &mut App) {
  cx.global_mut::<Pictures>().opacity = opacity;
  cx.refresh_windows();
}

pub fn is_previewing(cx: &App) -> bool {
  cx.global::<Pictures>().opacity.is_some()
}

pub(super) fn shown(cx: &App) -> Option<(Uuid, &[Step])> {
  let (id, steps) = cx.global::<Pictures>().shown.as_ref()?;
  Some((*id, steps))
}

/// How much of the picture shows, from 0 to 1.
pub(super) fn opacity(cx: &App) -> f32 {
  let saved = Settings::get(cx).values().background_img_opacity.0;
  let opacity = cx.global::<Pictures>().opacity.unwrap_or(saved).min(100);
  f32::from(opacity) / 100. * transparency::window(cx)
}

/// How much of the picture is there while it comes or goes, from 0 to 1, and whether
/// that still changes.
pub(super) fn fading(cx: &App) -> (f32, bool) {
  let now = cx.background_executor().now();
  let fade = &cx.global::<Pictures>().fade;
  (fade.level(now), !fade.is_over(now))
}

/// Something to look at in the demo.
fn hills() -> DynamicImage {
  let (width, height) = (1600_u32, 1000_u32);
  let picture = image::RgbImage::from_fn(width, height, |x, y| {
    let (x, y) = (x as f32 / width as f32, y as f32 / height as f32);
    let hills = [
      (0.5, 0.1, 5., 0.4, [122., 150., 190.]),
      (0.65, 0.08, 8., 2.1, [78., 110., 150.]),
      (0.8, 0.06, 6., 4.2, [40., 66., 98.]),
    ];
    let front = hills
      .iter()
      .rev()
      .find(|(base, tall, waves, shift, _)| y > base + tall * (x * waves + shift).sin());
    let color = front.map_or(
      [250. - 90. * y, 190. - 10. * y, 150. + 110. * y],
      |(.., color)| *color,
    );
    image::Rgb(color.map(|value| value as u8))
  });
  picture.into()
}

#[cfg(test)]
pub(super) mod tests {
  use image::{Delay, codecs::gif::GifEncoder};

  use super::*;

  /// A GIF of 40 by 20 with one frame for each delay, in milliseconds.
  pub(in super::super) fn moving_gif(delays: &[u32]) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut encoder = GifEncoder::new(&mut bytes);
    for (number, delay) in (0..).zip(delays) {
      let picture = image::RgbaImage::from_fn(40, 20, |x, y| {
        image::Rgba([(x * 6) as u8, (y * 12) as u8, number * 40, 255])
      });
      let delay = Delay::from_numer_denom_ms(*delay, 1);
      encoder
        .encode_frame(Frame::from_parts(picture, 0, 0, delay))
        .unwrap();
    }
    drop(encoder);
    bytes
  }

  #[test]
  fn the_thumbnail_is_the_middle_of_the_picture() {
    let picture = image::RgbImage::from_fn(1, 16_384, |_, y| {
      image::Rgb(if y == 8_191 { [9, 8, 7] } else { [0; 3] })
    });
    let small = thumbnail(&picture.into());
    assert_eq!((small.width(), small.height()), (THUMBNAIL, THUMBNAIL));
    assert!(small.into_rgb8().pixels().all(|pixel| pixel.0 == [9, 8, 7]));
  }

  #[test]
  fn a_picture_is_copied_listed_and_deleted() {
    let folder = tempfile::tempdir().unwrap();
    let original = folder.path().join("photo.jpg");
    let photo = image::RgbImage::from_pixel(40, 20, image::Rgb([200, 100, 50]));
    photo.save(&original).unwrap();
    let store = Store::Folder(folder.path().join("BgImages"));
    assert_eq!(store.ids(), Ok(Vec::new()));

    let (first, _) = store.add(&original).unwrap();
    let (second, _) = store.add(&original).unwrap();
    std::fs::remove_file(&original).unwrap();
    std::fs::write(folder.path().join("BgImages/notes.txt"), "").unwrap();
    assert_eq!(store.ids(), Ok(vec![second, first]));
    assert_eq!(store.read(first).unwrap().still().unwrap().width(), 40);

    store.remove(first).unwrap();
    assert_eq!(store.ids(), Ok(vec![second]));
    assert!(store.read(first).is_err());
  }

  #[test]
  fn a_moving_gif_is_kept_as_it_is() {
    let folder = tempfile::tempdir().unwrap();
    let original = folder.path().join("cat.gif");
    let bytes = moving_gif(&[100, 100]);
    std::fs::write(&original, &bytes).unwrap();
    let pictures = folder.path().join("BgImages");
    let store = Store::Folder(pictures.clone());

    let (id, _) = store.add(&original).unwrap();
    let kept = file(&pictures, id, "gif");
    assert_eq!(std::fs::read(&kept).unwrap(), bytes);
    assert_eq!(store.ids(), Ok(vec![id]));
    assert!(matches!(store.read(id), Ok(Original::Moving(read)) if read == bytes));

    store.remove(id).unwrap();
    assert!(!kept.exists());
    assert_eq!(store.ids(), Ok(Vec::new()));
  }

  #[test]
  fn a_gif_with_one_frame_becomes_a_png() {
    let folder = tempfile::tempdir().unwrap();
    let original = folder.path().join("still.gif");
    std::fs::write(&original, moving_gif(&[100])).unwrap();
    let pictures = folder.path().join("BgImages");
    let store = Store::Folder(pictures.clone());

    let (id, _) = store.add(&original).unwrap();
    assert!(file(&pictures, id, "png").exists());
    assert!(!file(&pictures, id, "gif").exists());
  }

  #[test]
  fn all_frames_together_stay_within_the_budget() {
    for (width, height, frames) in [
      (1920, 1080, 200),
      (800, 600, 5_000),
      (3840, 2160, 3),
      (65_535, 1, 100_000),
    ] {
      let (reduced_width, reduced_height) =
        frame_size(width, height, frames, ANIMATION_BYTES);
      let frame = u64::from(reduced_width) * u64::from(reduced_height) * 4;
      assert!(reduced_width >= 1 && reduced_height >= 1);
      assert!(reduced_width <= width.min(LARGEST) && reduced_height <= height);
      // A side that is already 1 leaves the rest to how many frames are kept.
      assert!(frame * frames <= ANIMATION_BYTES || reduced_height == 1);
    }
    let size = |width, height, frames| frame_size(width, height, frames, ANIMATION_BYTES);
    assert_eq!(size(320, 240, 20), (320, 240));
    assert_eq!(size(8000, 4000, 1), (3840, 1920));
  }

  #[test]
  fn a_gif_over_the_budget_is_reduced_and_keeps_every_frame() {
    let gif = moving_gif(&[100, 100, 100]);
    let size = |budget| {
      let steps = animation(&gif, budget).unwrap();
      assert_eq!(steps.len(), 3);
      let bytes = |step: &Step| step.picture.as_bytes(0).unwrap().len();
      steps.iter().map(bytes).sum::<usize>()
    };
    let whole = 40 * 20 * 4 * 3;
    assert_eq!(size(whole), whole as usize);
    // Half of each side.
    assert_eq!(size(whole / 4), whole as usize / 4);
  }

  #[test]
  fn delays_that_are_too_fast_are_slowed_as_in_browsers() {
    let steps = animation(&moving_gif(&[0, 10, 20]), ANIMATION_BYTES).unwrap();
    let lasts: Vec<_> = steps.iter().map(|step| step.lasts.as_millis()).collect();
    assert_eq!(lasts, [100, 100, 20]);
  }

  #[test]
  fn a_gif_that_is_cut_off_keeps_its_first_frames() {
    let whole = moving_gif(&[100, 100, 100]);
    // In the middle of the third frame.
    let cut = (moving_gif(&[100, 100]).len() + whole.len()) / 2;
    let steps = animation(&whole[..cut], ANIMATION_BYTES).unwrap();
    assert_eq!(steps.len(), 2);
  }

  #[test]
  fn a_small_gif_that_claims_a_huge_size_is_refused() {
    let mut gif = moving_gif(&[100, 100]);
    // The size of the canvas follows the six bytes of the signature.
    gif[6..10].fill(0xff);
    let limit = image::ImageError::Limits(image::error::LimitError::from_kind(
      image::error::LimitErrorKind::InsufficientMemory,
    ));
    assert_eq!(decode(&gif).err(), Some(limit.to_string()));
    assert!(animation(&gif, ANIMATION_BYTES).is_err());
  }

  #[test]
  fn a_large_photo_is_kept_in_the_size_that_is_shown() {
    let folder = tempfile::tempdir().unwrap();
    let original = folder.path().join("photo.png");
    DynamicImage::new_rgb8(LARGEST * 2, 10)
      .save(&original)
      .unwrap();
    let store = Store::Folder(folder.path().join("BgImages"));
    let (id, _) = store.add(&original).unwrap();
    let kept = store.read(id).unwrap().still().unwrap();
    assert_eq!((kept.width(), kept.height()), (LARGEST, 5));
  }

  #[test]
  fn the_screen_gets_blue_first() {
    let picture = image::RgbaImage::from_pixel(2, 1, image::Rgba([1, 2, 3, 4]));
    let shown = for_the_screen(picture.into());
    assert_eq!(shown.as_bytes(0).unwrap(), [3, 2, 1, 4, 3, 2, 1, 4]);
  }

  #[test]
  fn what_is_no_picture_leaves_nothing_behind() {
    let folder = tempfile::tempdir().unwrap();
    let original = folder.path().join("notes.png");
    std::fs::write(&original, "not a picture").unwrap();
    let store = Store::Folder(folder.path().join("BgImages"));
    assert!(store.add(&original).is_err());
    assert_eq!(store.ids(), Ok(Vec::new()));
  }

  #[test]
  fn only_names_that_1_x_gives_are_pictures() {
    let id = Uuid::now_v7();
    assert_eq!(id_of(&format!("bg-img-{id}.png")), Some(id));
    assert_eq!(id_of(&format!("bg-img-{id}.gif")), Some(id));
    assert_eq!(id_of(&format!("bg-img-{id}.txt")), None);
    for name in ["bg-img-.png", "bg-img-../../secret.png", "photo.png"] {
      assert_eq!(id_of(name), None);
    }
  }

  #[test]
  fn a_large_photo_is_reduced_and_keeps_its_shape() {
    let photo = DynamicImage::new_rgb8(8000, 4000);
    let reduced = at_most(photo, LARGEST);
    assert_eq!((reduced.width(), reduced.height()), (3840, 1920));
    let small = at_most(DynamicImage::new_rgb8(20, 10), LARGEST);
    assert_eq!(small.width(), 20);
  }
}
