//! The user's pictures behind the main window, in the folder and under the names
//! 1.x uses.

use std::{
  io::Cursor,
  path::{Path, PathBuf},
  sync::{Arc, Mutex},
};

use gpui::{App, Global, IntoElement, ObjectFit, RenderImage, Task, img, prelude::*};
use hardviz_core::utils::sync::lock_unpoisoned;
use image::{
  DynamicImage, Frame, ImageDecoder, ImageFormat, ImageReader, imageops::FilterType,
};
use uuid::Uuid;

use crate::{appearance::transparency, saved::settings::Settings};

/// No screen needs more, and a photo can be many times larger.
const LARGEST: u32 = 3840;
/// Twice the size it is shown in, for screens with a high density.
const THUMBNAIL: u32 = 160;

/// Where the pictures are kept. A demo saves nothing.
#[derive(Clone)]
enum Store {
  Folder(PathBuf),
  Memory(Arc<Mutex<Vec<(Uuid, DynamicImage)>>>),
}

fn file(folder: &Path, id: Uuid) -> PathBuf {
  folder.join(format!("bg-img-{id}.png"))
}

/// `None` for other files in the folder.
fn id_of(name: &str) -> Option<Uuid> {
  let id = name.strip_prefix("bg-img-")?.strip_suffix(".png")?;
  Uuid::parse_str(id).ok()
}

/// JPEG or PNG, turned the way the camera was held.
fn decode(bytes: Vec<u8>) -> Result<DynamicImage, String> {
  let reader = ImageReader::new(Cursor::new(bytes))
    .with_guessed_format()
    .map_err(|e| e.to_string())?;
  let mut decoder = reader.into_decoder().map_err(|e| e.to_string())?;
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
  for pixel in picture.pixels_mut() {
    pixel.0.swap(0, 2);
  }
  Arc::new(RenderImage::new(vec![Frame::new(picture)]))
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

  fn read(&self, id: Uuid) -> Result<DynamicImage, String> {
    match self {
      Self::Folder(folder) => {
        let file = file(folder, id);
        std::fs::read(&file)
          .map_err(|e| e.to_string())
          .and_then(decode)
          .map_err(|error| format!("{}: {error}", file.display()))
      }
      Self::Memory(kept) => {
        let kept = lock_unpoisoned(kept);
        let found = kept.iter().find(|(kept, _)| *kept == id);
        found
          .map(|(_, picture)| picture.clone())
          .ok_or_else(|| format!("no picture {id}"))
      }
    }
  }

  /// Copies the picture, so that the original can go away.
  fn add(&self, original: &Path) -> Result<Uuid, String> {
    let picture = std::fs::read(original)
      .map_err(|e| e.to_string())
      .and_then(decode)
      .map_err(|error| format!("{}: {error}", original.display()))?;
    let id = Uuid::now_v7();
    match self {
      Self::Folder(folder) => {
        let mut png = Vec::new();
        picture
          .write_to(&mut Cursor::new(&mut png), ImageFormat::Png)
          .map_err(|e| e.to_string())?;
        let target = file(folder, id);
        std::fs::create_dir_all(folder)
          .and_then(|()| std::fs::write(&target, png))
          .map_err(|error| {
            // A part of it would be listed as a picture.
            let _ = std::fs::remove_file(&target);
            format!("{}: {error}", target.display())
          })?;
      }
      Self::Memory(kept) => {
        let mut kept = lock_unpoisoned(kept);
        kept.push((id, picture));
      }
    }
    Ok(id)
  }

  fn remove(&self, id: Uuid) -> Result<(), String> {
    match self {
      Self::Folder(folder) => {
        let file = file(folder, id);
        match std::fs::remove_file(&file) {
          Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
            Err(format!("{}: {error}", file.display()))
          }
          _ => Ok(()),
        }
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
  shown: Option<(Uuid, Option<Arc<RenderImage>>)>,
  reading: Option<(Uuid, Task<()>)>,
  listing: Option<Task<()>>,
}

impl Global for Pictures {}

/// Without a `folder` it is a demo, with a picture of its own.
pub fn start(folder: Option<PathBuf>, cx: &mut App) {
  let store = folder.map_or_else(
    || Store::Memory(Arc::new(Mutex::new(vec![(Uuid::now_v7(), hills())]))),
    |folder| Store::Folder(folder.join("BgImages")),
  );
  cx.set_global(Pictures {
    store,
    list: Vec::new(),
    is_adding: false,
    failure: None,
    opacity: None,
    shown: None,
    reading: None,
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
    if pictures.reading.is_some() {
      // The one before was chosen again.
      cx.global_mut::<Pictures>().reading = None;
    }
    return;
  }
  let store = pictures.store.clone();
  let Some(id) = chosen else {
    show(None, cx);
    return;
  };
  if pictures
    .reading
    .as_ref()
    .is_some_and(|(read, _)| *read == id)
  {
    return;
  }
  let read = cx.background_executor().spawn(async move {
    store
      .read(id)
      .map(|picture| for_the_screen(at_most(picture, LARGEST)))
  });
  let reading = cx.spawn(async move |cx| {
    let picture = read
      .await
      .inspect_err(|error| tracing::warn!(%error, "no background picture"));
    cx.update(|cx| show(Some((id, picture.ok())), cx));
  });
  cx.global_mut::<Pictures>().reading = Some((id, reading));
}

fn show(next: Option<(Uuid, Option<Arc<RenderImage>>)>, cx: &mut App) {
  let pictures = cx.global_mut::<Pictures>();
  pictures.reading = None;
  let previous = std::mem::replace(&mut pictures.shown, next);
  if let Some((_, Some(previous))) = previous {
    cx.drop_image(previous, None);
  }
  cx.refresh_windows();
}

/// Reads the list again, for what 1.x or the user did to the folder.
pub fn list(cx: &mut App) {
  let store = cx.global::<Pictures>().store.clone();
  let read = cx.background_executor().spawn(async move {
    let ids = store.ids()?;
    let pictures = ids.into_iter().map(|id| Picture {
      id,
      thumbnail: store
        .read(id)
        .inspect_err(|error| tracing::warn!(%error, "no thumbnail"))
        .ok()
        .map(|picture| for_the_screen(thumbnail(&picture))),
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
      let previous = std::mem::replace(&mut pictures.list, list);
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
  let adding = cx
    .background_executor()
    .spawn(async move { store.add(&original) });
  cx.spawn(async move |cx| {
    let added = adding.await;
    cx.update(|cx| {
      let pictures = cx.global_mut::<Pictures>();
      pictures.is_adding = false;
      match added {
        Ok(id) => {
          choose(Some(id), cx);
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
        show(Some((id, None)), cx);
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

/// Fills the main window, over the background of the theme.
pub fn background(cx: &App) -> Option<impl IntoElement + use<>> {
  let pictures = cx.global::<Pictures>();
  let (_, picture) = pictures.shown.as_ref()?;
  let saved = Settings::get(cx).values().background_img_opacity.0;
  let opacity = pictures.opacity.unwrap_or(saved).min(100);
  Some(
    img(picture.clone()?)
      .absolute()
      .inset_0()
      .size_full()
      .object_fit(ObjectFit::Cover)
      .opacity(f32::from(opacity) / 100. * transparency::window(cx)),
  )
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
mod tests {
  use super::*;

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

    let first = store.add(&original).unwrap();
    let second = store.add(&original).unwrap();
    std::fs::remove_file(&original).unwrap();
    std::fs::write(folder.path().join("BgImages/notes.txt"), "").unwrap();
    assert_eq!(store.ids(), Ok(vec![second, first]));
    assert_eq!(store.read(first).unwrap().width(), 40);

    store.remove(first).unwrap();
    assert_eq!(store.ids(), Ok(vec![second]));
    assert!(store.read(first).is_err());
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
