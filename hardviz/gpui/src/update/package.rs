//! Which package installed the app, because an update has to be of the same kind.

use std::path::Path;
#[cfg(target_os = "linux")]
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Package {
  #[cfg(windows)]
  Msi,
  #[cfg(windows)]
  Setup,
  #[cfg(target_os = "macos")]
  App,
  #[cfg(target_os = "linux")]
  AppImage,
  #[cfg(target_os = "linux")]
  Deb,
  #[cfg(target_os = "linux")]
  Rpm,
}

impl Package {
  #[cfg(all(test, windows))]
  pub const ANY: Self = Self::Msi;
  #[cfg(all(test, target_os = "macos"))]
  pub const ANY: Self = Self::App;
  #[cfg(all(test, target_os = "linux"))]
  pub const ANY: Self = Self::Deb;

  /// Its key in `latest-v2.json`.
  pub fn key(self) -> &'static str {
    match self {
      #[cfg(windows)]
      Self::Msi => "windows-x86_64-msi",
      #[cfg(windows)]
      Self::Setup => "windows-x86_64-nsis",
      #[cfg(target_os = "macos")]
      Self::App => "darwin-aarch64-app",
      #[cfg(target_os = "linux")]
      Self::AppImage => "linux-x86_64-appimage",
      #[cfg(target_os = "linux")]
      Self::Deb => "linux-x86_64-deb",
      #[cfg(target_os = "linux")]
      Self::Rpm => "linux-x86_64-rpm",
    }
  }

  /// `None` when the app is not updated by itself: pacman has its own updates, and an
  /// app that was only unpacked belongs to nobody. Can take a moment.
  pub fn of_this_app() -> Option<Self> {
    let app = std::env::current_exe().ok()?;
    Self::of(&app)
  }

  #[cfg(windows)]
  fn of(app: &Path) -> Option<Self> {
    if crate::msi_notice::is_from_setup(app) {
      Some(Self::Setup)
    } else {
      is_msi_installed().then_some(Self::Msi)
    }
  }

  #[cfg(target_os = "macos")]
  fn of(app: &Path) -> Option<Self> {
    Self::bundle(app).map(|_| Self::App)
  }

  #[cfg(target_os = "macos")]
  pub fn bundle(app: &Path) -> Option<&Path> {
    let bundle = app.ancestors().nth(3)?;
    let is_bundle = bundle.extension().is_some_and(|name| name == "app");
    is_bundle.then_some(bundle)
  }

  #[cfg(target_os = "linux")]
  fn of(app: &Path) -> Option<Self> {
    if app_image(app).is_some() {
      return Some(Self::AppImage);
    }
    let knows = |program: &str, question: &str| {
      std::process::Command::new(program)
        .arg(question)
        .arg(app)
        .output()
        .is_ok_and(|answer| answer.status.success())
    };
    if knows("dpkg", "-S") {
      Some(Self::Deb)
    } else if knows("rpm", "-qf") {
      Some(Self::Rpm)
    } else {
      None
    }
  }
}

/// The file that holds the running app.
#[cfg(target_os = "linux")]
pub fn app_image(app: &Path) -> Option<PathBuf> {
  let variable = |name| std::env::var_os(name).map(PathBuf::from);
  app_image_of(app, &variable("APPDIR")?, variable("APPIMAGE")?)
}

/// An app that was started from another AppImage, such as a terminal, has the variables
/// of that one.
#[cfg(target_os = "linux")]
fn app_image_of(app: &Path, contents: &Path, file: PathBuf) -> Option<PathBuf> {
  app.starts_with(contents).then_some(file)
}

#[cfg(windows)]
fn is_msi_installed() -> bool {
  msi_product().is_some()
}

/// Where the MSI has put the app. The same for every user of the PC.
#[cfg(windows)]
pub fn msi_folder() -> Option<std::path::PathBuf> {
  use windows::{
    Win32::{
      Foundation::ERROR_SUCCESS,
      System::ApplicationInstallationAndServicing::{
        INSTALLPROPERTY_INSTALLLOCATION, MsiGetProductInfoW,
      },
    },
    core::{HSTRING, PWSTR},
  };

  let product = HSTRING::from(msi_product()?);
  let mut folder = [0; 1024];
  let mut length = folder.len() as u32;
  // SAFETY: the call writes at most `length` characters and changes it to their number.
  let answer = unsafe {
    MsiGetProductInfoW(
      &product,
      INSTALLPROPERTY_INSTALLLOCATION,
      Some(PWSTR(folder.as_mut_ptr())),
      Some(&mut length),
    )
  };
  let folder = String::from_utf16_lossy(folder.get(..length as usize)?);
  (answer == ERROR_SUCCESS.0 && !folder.is_empty()).then(|| folder.into())
}

/// The code of the installed version.
#[cfg(windows)]
fn msi_product() -> Option<String> {
  use windows::{
    Win32::{
      Foundation::ERROR_SUCCESS,
      System::ApplicationInstallationAndServicing::MsiEnumRelatedProductsW,
    },
    core::{PWSTR, w},
  };

  // Every MSI since 1.x has it. `tauri-bundler` derives it from the name of the app.
  let upgrade_code = w!("{A0A00AB1-C865-5819-98C8-8DE58296157A}");
  // The length of a product code with the zero at its end.
  let mut product = [0; 39];
  // SAFETY: the call writes at most that many characters.
  let answer = unsafe {
    MsiEnumRelatedProductsW(upgrade_code, None, 0, PWSTR(product.as_mut_ptr()))
  };
  (answer == ERROR_SUCCESS.0).then(|| String::from_utf16_lossy(&product[..38]))
}

#[cfg(test)]
mod tests {
  use super::*;

  /// Changes nothing, and nobody installed the test.
  #[cfg(not(windows))]
  #[test]
  fn an_app_that_nobody_installed_has_no_package() {
    assert_eq!(Package::of_this_app(), None);
  }

  #[cfg(target_os = "linux")]
  #[test]
  fn the_app_image_is_the_one_that_holds_the_app() {
    let of = |app: &str| {
      app_image_of(Path::new(app), Path::new("/tmp/.mount_a"), "/home/a".into())
    };
    let inside = of("/tmp/.mount_a/usr/bin/hardware-visualizer");
    assert_eq!(inside.as_deref(), Some(Path::new("/home/a")));
    assert_eq!(of("/usr/bin/hardware-visualizer"), None);
    assert_eq!(of("/tmp/.mount_ab/usr/bin/hardware-visualizer"), None);
  }

  #[cfg(target_os = "macos")]
  #[test]
  fn a_mac_updates_the_bundle() {
    let of = |app: &str| Package::of(Path::new(app));
    let inside = "Contents/MacOS/hardware-visualizer";
    let bundle = format!("/Applications/HardwareVisualizer.app/{inside}");
    assert_eq!(of(&bundle), Some(Package::App));
    assert_eq!(of("/usr/local/bin/hardware-visualizer"), None);
  }

  #[cfg(windows)]
  #[test]
  fn setup_leaves_its_uninstaller_beside_the_app() {
    let folder = tempfile::tempdir().unwrap();
    let app = folder.path().join("hardware-visualizer.exe");
    assert_ne!(Package::of(&app), Some(Package::Setup));
    std::fs::write(folder.path().join("uninstall.exe"), "").unwrap();
    assert_eq!(Package::of(&app), Some(Package::Setup));
  }

  /// `release/files.ts` writes them, and an update is found only by the same key.
  #[test]
  fn a_release_has_a_file_for_each_package() {
    let script = include_str!("../../../../packager/release/files.ts");
    #[cfg(windows)]
    let packages = [Package::Msi, Package::Setup];
    #[cfg(target_os = "macos")]
    let packages = [Package::App];
    #[cfg(target_os = "linux")]
    let packages = [Package::AppImage, Package::Deb, Package::Rpm];
    for package in packages {
      let key = format!("\"{}\"", package.key());
      assert!(script.contains(&key), "{key}");
    }
  }
}
