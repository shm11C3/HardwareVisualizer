//! Makes the packages of the GPUI app from an executable that is already built.
//! See `README.md`.

mod updates;

use std::{
  error::Error,
  path::{Path, PathBuf},
};

use tauri_bundler::{
  AppCategory, BundleBinary, BundleSettings, CustomSignCommandSettings, DebianSettings,
  MacOsSettings, NsisSettings, PackageSettings, PackageType, PlistKind, RpmSettings,
  SettingsBuilder, UpdaterSettings, WindowsSettings, WixSettings, bundle_project,
};
use tauri_utils::config::WebviewInstallMode;

/// Windows derives the upgrade code of the MSI, its registry keys and the folder
/// from the name, and the publisher from the identifier. Another value would
/// install a second copy beside 1.x.
const NAME: &str = "HardwareVisualizer";
const IDENTIFIER: &str = "HardwareVisualizer";
/// The name of the executable in 1.x. Shortcuts and the entry that starts the app
/// with the system point to it.
const EXECUTABLE: &str = "hardware-visualizer";
const CRATE: &str = "hardviz-gpui";

const DESCRIPTION: &str = "Hardware monitor with local history";
const HOMEPAGE: &str = "https://hardviz.com/";
const LICENSE: &str = "GPL-3.0-or-later";

/// Files beside the app, from the root of the repository.
const RESOURCES: [(&str, &str); 4] = [
  ("LICENSE", "LICENSE"),
  (
    "docs/licenses/LICENSE_INFORMATION.md",
    "LICENSE_INFORMATION.md",
  ),
  (
    "docs/licenses/MIT-pre-relicense.txt",
    "MIT-pre-relicense.txt",
  ),
  // Written by `npm run gen:licenses:tmp`. A package without it must not exist.
  ("tmp/THIRD_PARTY_NOTICES.md", "THIRD_PARTY_NOTICES.md"),
];
const ICONS: [&str; 5] = [
  "32x32.png",
  "128x128.png",
  "128x128@2x.png",
  "icon.icns",
  "icon.ico",
];
const POLKIT_POLICY: &str = "com.HardwareVisualizer.app.policy";

/// The libraries the app is linked to, those GPUI opens while it runs (EGL, Vulkan
/// and Wayland) and the tools for the memory details. `linux/PKGBUILD.in` has the
/// same ones. The version of glibc is that of the system `package.yml` builds on.
const DEB_DEPENDS: [&str; 12] = [
  "dmidecode",
  "libc6 (>= 2.35)",
  "libegl1",
  "libgcc-s1",
  "libstdc++6",
  "libvulkan1",
  "libwayland-client0",
  "libwayland-egl1",
  "libxcb1",
  "libxkbcommon-x11-0",
  "libxkbcommon0",
  "pkexec",
];
/// By library, because the names of the packages differ between distributions.
const RPM_DEPENDS: [&str; 12] = [
  "dmidecode",
  "libEGL.so.1()(64bit)",
  "libc.so.6(GLIBC_2.35)(64bit)",
  "libgcc_s.so.1()(64bit)",
  "libstdc++.so.6()(64bit)",
  "libvulkan.so.1()(64bit)",
  "libwayland-client.so.0()(64bit)",
  "libwayland-egl.so.1()(64bit)",
  "libxcb.so.1()(64bit)",
  "libxkbcommon-x11.so.0()(64bit)",
  "libxkbcommon.so.0()(64bit)",
  "polkit",
];
const RECOMMENDS: [&str; 4] = [
  "smartmontools",
  "pciutils",
  "intel-gpu-tools",
  "mesa-vulkan-drivers",
];

type Result<T> = std::result::Result<T, Box<dyn Error>>;

fn main() -> Result<()> {
  env_logger::Builder::new()
    .filter_level(log::LevelFilter::Info)
    .init();
  let repository = std::path::absolute(concat!(env!("CARGO_MANIFEST_DIR"), "/.."))?;
  let arguments: Vec<_> = std::env::args_os().skip(1).map(PathBuf::from).collect();
  match arguments.as_slice() {
    [command, files @ ..] if command == Path::new("sign") && !files.is_empty() => {
      updates::sign(&version(&repository)?, files)
    }
    [folder] => package(&repository, folder, version(&repository)?),
    [folder, version] => package(&repository, folder, text(version)),
    _ => Err(
      "usage: packager <folder with the built executable> [<version>]\n       packager sign <file>..."
        .into(),
    ),
  }
}

/// `version` is another one than that of the executable only to check an upgrade.
fn package(repository: &Path, folder: &Path, version: String) -> Result<()> {
  let folder = &std::path::absolute(folder)?;
  let suffix = std::env::consts::EXE_SUFFIX;
  let built = folder.join(format!("{CRATE}{suffix}"));
  std::fs::copy(&built, folder.join(format!("{EXECUTABLE}{suffix}")))
    .map_err(|e| format!("{}: {e}", built.display()))?;

  let settings = SettingsBuilder::new()
    .project_out_directory(folder)
    .package_types(package_types())
    .package_settings(PackageSettings {
      product_name: NAME.into(),
      version: if cfg!(target_os = "linux") {
        linux_version(&version)
      } else {
        version
      },
      description: DESCRIPTION.into(),
      homepage: Some(HOMEPAGE.into()),
      authors: Some(vec!["shm11C3".into()]),
      default_run: None,
    })
    .binaries(vec![BundleBinary::new(EXECUTABLE.into(), true)])
    .bundle_settings(bundle_settings(repository)?)
    // It writes the package type into a marker of Tauri's updater.
    .binary_patching(false)
    .log_level(log::Level::Info)
    .build()?;
  for bundle in bundle_project(&settings)? {
    for path in bundle.bundle_paths {
      println!("{}", path.display());
    }
  }
  Ok(())
}

/// The AppImage and the package for pacman are made from the deb, see `linux/`.
fn package_types() -> Vec<PackageType> {
  if cfg!(windows) {
    vec![PackageType::WindowsMsi, PackageType::Nsis]
  } else if cfg!(target_os = "macos") {
    vec![PackageType::MacOsBundle, PackageType::Dmg]
  } else {
    vec![PackageType::Deb, PackageType::Rpm]
  }
}

/// To `dpkg` and `rpm` a hyphen begins the number of the package, which makes
/// 2.0.0-10001 newer than 2.0.0, and an RPM cannot have one at all. A tilde sorts
/// before the end of the version.
fn linux_version(version: &str) -> String {
  version.replace('-', "~")
}

/// The version the executable was built with.
fn version(repository: &Path) -> Result<String> {
  let manifest = std::fs::read_to_string(repository.join("hardviz/gpui/Cargo.toml"))?;
  let manifest: toml::Table = manifest.parse()?;
  let version = manifest["package"]["version"].as_str();
  Ok(version.ok_or("hardviz-gpui has no version")?.to_owned())
}

fn bundle_settings(repository: &Path) -> Result<BundleSettings> {
  let app = repository.join("hardviz/app");
  let icons = ICONS.map(|icon| text(&app.join("icons").join(icon)));
  let resources =
    RESOURCES.map(|(from, to)| (text(&repository.join(from)), to.to_owned()));
  Ok(BundleSettings {
    identifier: Some(IDENTIFIER.into()),
    icon: Some(icons.into()),
    resources_map: Some(resources.into()),
    license: Some(LICENSE.into()),
    category: Some(AppCategory::Utility),
    deb: deb(repository, &app),
    rpm: rpm(repository, &app),
    macos: macos(repository)?,
    windows: windows(repository, &app),
    // It makes the archive that an update on macOS downloads. The other packages
    // are downloaded as they are.
    updater: Some(UpdaterSettings::default()),
    ..BundleSettings::default()
  })
}

/// GitHub passes a secret that does not exist as empty text.
fn set(variable: &str) -> Option<String> {
  std::env::var(variable)
    .ok()
    .filter(|value| !value.is_empty())
}

fn text(path: &Path) -> String {
  path.to_str().expect("a path in Unicode").to_owned()
}

fn list(items: &[&str]) -> Option<Vec<String>> {
  Some(items.iter().map(|item| (*item).to_owned()).collect())
}

fn polkit_policy(app: &Path) -> (PathBuf, PathBuf) {
  (
    Path::new("/usr/share/polkit-1/actions").join(POLKIT_POLICY),
    app.join("assets/linux").join(POLKIT_POLICY),
  )
}

fn desktop_file(repository: &Path) -> Option<PathBuf> {
  Some(repository.join("packager/linux/HardwareVisualizer.desktop"))
}

fn deb(repository: &Path, app: &Path) -> DebianSettings {
  DebianSettings {
    depends: list(&DEB_DEPENDS),
    recommends: list(&RECOMMENDS),
    files: [polkit_policy(app)].into(),
    desktop_template: desktop_file(repository),
    ..DebianSettings::default()
  }
}

fn rpm(repository: &Path, app: &Path) -> RpmSettings {
  RpmSettings {
    depends: list(&RPM_DEPENDS),
    recommends: list(&RECOMMENDS),
    release: "1".into(),
    files: [polkit_policy(app)].into(),
    desktop_template: desktop_file(repository),
    ..RpmSettings::default()
  }
}

fn macos(repository: &Path) -> Result<MacOsSettings> {
  // One folder per language. Without this list macOS shows the menu items that it
  // adds itself in English.
  let mut languages = Vec::new();
  for entry in std::fs::read_dir(repository.join("hardviz/gpui/lang"))? {
    let entry = entry?;
    if entry.file_type()?.is_dir() {
      languages.push(text(Path::new(&entry.file_name())));
    }
  }
  languages.sort();
  let languages = languages.into_iter().map(plist::Value::from).collect();
  let info: plist::Dictionary = [
    ("CFBundleDevelopmentRegion".to_owned(), "en".into()),
    (
      "CFBundleLocalizations".to_owned(),
      plist::Value::Array(languages),
    ),
  ]
  .into_iter()
  .collect();
  Ok(MacOsSettings {
    // What GPUI builds its shaders for (ADR 0038).
    minimum_system_version: Some("12.0".into()),
    hardened_runtime: true,
    // The bundler takes the certificate and the key for Apple's check from
    // `APPLE_*` by itself.
    signing_identity: set("APPLE_SIGNING_IDENTITY"),
    // Apple's check can take hours, and macOS asks Apple when the result is not in
    // the app.
    skip_stapling: true,
    info_plist: Some(PlistKind::Plist(info.into())),
    ..MacOsSettings::default()
  })
}

// Without `icon_path` the bundler looks in the current folder instead of `ICONS`.
#[allow(deprecated)]
fn windows(repository: &Path, app: &Path) -> WindowsSettings {
  let wix = app.join("windows/wix");
  WindowsSettings {
    icon_path: PathBuf::new(),
    // The app has no WebView.
    webview_install_mode: WebviewInstallMode::Skip,
    sign_command: (set("ENABLE_WINDOWS_SIGNING").as_deref() == Some("true"))
      .then(|| sign_command(repository)),
    wix: Some(WixSettings {
      template: Some(wix.join("main.wxs")),
      fragment_paths: vec![
        wix.join("external-component-setup.wxs"),
        wix.join("replace-setup.wxs"),
        wix.join("sensor-service.wxs"),
      ],
      component_group_refs: vec!["ExternalComponentSetup".into(), "ReplaceSetup".into()],
      feature_refs: vec!["WindowsSensorService".into()],
      ..WixSettings::default()
    }),
    nsis: Some(NsisSettings {
      installer_hooks: Some(app.join("windows/nsis/hooks.nsh")),
      ..NsisSettings::default()
    }),
    ..WindowsSettings::default()
  }
}

fn sign_command(repository: &Path) -> CustomSignCommandSettings {
  let script = text(&repository.join(".github/scripts/release/sign-codesigntool.ps1"));
  CustomSignCommandSettings {
    cmd: "pwsh".into(),
    args: ["-NoProfile", "-File", &script, "%1"]
      .map(str::to_owned)
      .into(),
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn linux_takes_a_prerelease_for_older() {
    assert_eq!(linux_version("2.0.0"), "2.0.0");
    assert_eq!(linux_version("2.0.0-10001"), "2.0.0~10001");
  }
}
