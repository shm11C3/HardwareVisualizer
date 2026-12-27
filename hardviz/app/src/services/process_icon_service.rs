use std::collections::{HashMap, HashSet};
use std::io::Cursor;
use std::path::Path;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use hardviz_core::platform::process_executable::{IconPixels, executable_icon};
use hardviz_persistence::database::dispatch::{self, NativeOnly};
use image::{ImageFormat, RgbaImage};

use crate::log_warn;

/// The icon of each named process as a PNG data URL. A name whose executable
/// was never recorded, is gone, or carries no icon has no entry.
///
/// Paths are recorded only on the native database (ADR 0030). While SQLite is
/// authoritative the answer is empty: the views that show these icons already
/// say they need the native database.
pub async fn fetch_process_icons(
  names: Vec<String>,
) -> Result<HashMap<String, String>, String> {
  let executables = match dispatch::process_executables::select_all().await {
    Ok(NativeOnly::Available(executables)) => executables,
    Ok(NativeOnly::NeedsNativeDatabase) => return Ok(HashMap::new()),
    Err(error) => {
      log_warn!(
        format!("process executable read failed: {error}"),
        "process_icon_service::fetch_process_icons",
        None::<&str>
      );
      return Err(format!("Failed to fetch process icons: {error}"));
    }
  };

  let names: HashSet<String> = names.into_iter().collect();
  tokio::task::spawn_blocking(move || {
    executables
      .into_iter()
      .filter(|executable| names.contains(&executable.process_name))
      .filter_map(|executable| {
        let icon = png_data_url(executable_icon(Path::new(&executable.path))?)?;
        Some((executable.process_name, icon))
      })
      .collect()
  })
  .await
  .map_err(|error| format!("Failed to read process icons: {error}"))
}

fn png_data_url(icon: IconPixels) -> Option<String> {
  let image = RgbaImage::from_raw(icon.width, icon.height, icon.rgba)?;
  let mut png = Cursor::new(Vec::new());
  image.write_to(&mut png, ImageFormat::Png).ok()?;
  Some(format!(
    "data:image/png;base64,{}",
    STANDARD.encode(png.into_inner())
  ))
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn encodes_the_pixels_as_a_png_data_url() {
    let rgba = vec![10, 20, 30, 255, 40, 50, 60, 0];
    let url = png_data_url(IconPixels {
      width: 2,
      height: 1,
      rgba: rgba.clone(),
    })
    .unwrap();

    let png = STANDARD
      .decode(url.strip_prefix("data:image/png;base64,").unwrap())
      .unwrap();
    let decoded = image::load_from_memory(&png).unwrap().into_rgba8();
    assert_eq!(decoded.dimensions(), (2, 1));
    assert_eq!(decoded.into_raw(), rgba);
  }

  #[test]
  fn refuses_pixels_that_do_not_fill_the_image() {
    let icon = IconPixels {
      width: 2,
      height: 2,
      rgba: vec![0; 4],
    };
    assert_eq!(png_data_url(icon), None);
  }
}
