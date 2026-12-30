//! Where HardwareVisualizer 1.x keeps its files, so an update finds them.

use std::path::{Path, PathBuf};

/// Names the folders, the window and the running instance, as in 1.x. A debug
/// build has its own, so that it never opens the data of the installed app.
pub const IDENTIFIER: &str = if cfg!(debug_assertions) {
  "HardwareVisualizerDev"
} else {
  "HardwareVisualizer"
};

/// The files that an installer puts beside the app, where 1.x has them.
pub fn resources() -> Option<PathBuf> {
  let executable = std::env::current_exe().ok()?;
  resources_of(executable.parent()?)
}

fn resources_of(folder: &Path) -> Option<PathBuf> {
  if cfg!(target_os = "macos") {
    // In an app bundle. `cargo run` has none.
    let contents = folder.parent()?;
    return folder
      .ends_with("Contents/MacOS")
      .then(|| contents.join("Resources"));
  }
  if cfg!(target_os = "linux") && folder.ends_with("bin") {
    return Some(folder.parent()?.join("lib/HardwareVisualizer"));
  }
  Some(folder.to_owned())
}

#[derive(Debug, PartialEq)]
pub struct Folders {
  /// `settings.json` and the history.
  pub data: PathBuf,
  /// `store.json`. The same folder, except on Linux.
  pub view_state: PathBuf,
  pub logs: PathBuf,
}

impl Folders {
  /// Everything in one folder, given by hand.
  pub fn at(folder: PathBuf) -> Self {
    Self {
      view_state: folder.clone(),
      logs: folder.join("logs"),
      data: folder,
    }
  }

  pub fn of_this_user() -> Option<Self> {
    let folder = |name| std::env::var_os(name).map(PathBuf::from);
    if cfg!(windows) {
      return Some(Self {
        logs: folder("LOCALAPPDATA")?.join(IDENTIFIER).join("logs"),
        ..Self::at(folder("APPDATA")?.join(IDENTIFIER))
      });
    }
    let home = folder("HOME")?;
    if cfg!(target_os = "macos") {
      let support = home.join("Library/Application Support");
      return Some(Self {
        logs: home.join("Library/Logs").join(IDENTIFIER),
        ..Self::at(support.join(IDENTIFIER))
      });
    }
    Some(Self::linux(
      &home,
      folder("XDG_CONFIG_HOME"),
      folder("XDG_DATA_HOME"),
    ))
  }

  /// Early versions of 1.x ignored `XDG_CONFIG_HOME`. A folder from then is still
  /// the one in use, also when it cannot be looked at right now.
  fn linux(home: &Path, config: Option<PathBuf>, data: Option<PathBuf>) -> Self {
    let absolute = |folder: Option<PathBuf>| folder.filter(|folder| folder.is_absolute());
    let default = home.join(".config").join(IDENTIFIER);
    let is_absent = matches!(default.try_exists(), Ok(false));
    let view_state = absolute(data)
      .unwrap_or_else(|| home.join(".local/share"))
      .join(IDENTIFIER);
    Self {
      data: absolute(config)
        .filter(|_| is_absent)
        .map_or(default, |config| config.join(IDENTIFIER)),
      logs: view_state.join("logs"),
      view_state,
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn the_files_of_an_installer_are_found() {
    let found = |folder: &str| resources_of(Path::new(folder));
    if cfg!(target_os = "macos") {
      assert_eq!(
        found("/Applications/A.app/Contents/MacOS"),
        Some("/Applications/A.app/Contents/Resources".into())
      );
      assert_eq!(found("/project/target/debug"), None);
    } else if cfg!(target_os = "linux") {
      assert_eq!(
        found("/usr/bin"),
        Some("/usr/lib/HardwareVisualizer".into())
      );
    } else {
      assert_eq!(found("C:/App"), Some("C:/App".into()));
    }
  }

  #[cfg(debug_assertions)]
  #[test]
  fn a_debug_build_stays_away_from_the_installed_app() {
    let folders = Folders::of_this_user().unwrap();
    assert!(folders.data.ends_with("HardwareVisualizerDev"));
    assert!(folders.view_state.ends_with("HardwareVisualizerDev"));
  }

  #[test]
  fn linux_follows_xdg_unless_the_older_folder_is_there() {
    let home =
      std::env::temp_dir().join(format!("hardviz-gpui-home-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    let (config, data) = (home.join("config"), home.join("data"));
    let older = home.join(".config").join(IDENTIFIER);
    let usual_state = home.join(".local/share").join(IDENTIFIER);

    let folders = Folders::linux(&home, Some(config.clone()), Some(data.clone()));
    assert_eq!(folders.data, config.join(IDENTIFIER));
    assert_eq!(folders.view_state, data.join(IDENTIFIER));
    assert_eq!(folders.logs, data.join(IDENTIFIER).join("logs"));

    for folders in [
      Folders::linux(&home, None, None),
      Folders::linux(&home, Some("relative".into()), Some("relative".into())),
    ] {
      assert_eq!(folders.data, older);
      assert_eq!(folders.view_state, usual_state);
    }

    std::fs::create_dir_all(&older).unwrap();
    assert_eq!(Folders::linux(&home, Some(config), None).data, older);
  }
}
