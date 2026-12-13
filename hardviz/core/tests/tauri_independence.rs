//! The Core crates stay Tauri-independent (ADR 0033): no crate under
//! `hardviz/core/` declares a `tauri*` or `specta*` dependency. Cargo accepts
//! such a dependency without complaint, so this test is what rejects it.
//!
//! It reads the direct dependencies each Core manifest declares, where adding
//! `tauri`, a `tauri-plugin-*` crate, or `specta` would show up. It does not
//! walk the resolved graph for a third-party crate that pulls one in.

use std::path::{Path, PathBuf};
use std::process::Command;

fn is_tauri_dependency(name: &str) -> bool {
  name == "tauri"
    || name.starts_with("tauri-")
    || name == "specta"
    || name.starts_with("specta-")
}

fn core_dir() -> PathBuf {
  Path::new(env!("CARGO_MANIFEST_DIR"))
    .canonicalize()
    .expect("hardviz/core exists")
}

#[test]
fn core_crates_declare_no_tauri_dependency() {
  let core_dir = core_dir();
  let output = Command::new(env!("CARGO"))
    .args([
      "metadata",
      "--format-version",
      "1",
      "--no-deps",
      "--offline",
    ])
    .current_dir(&core_dir)
    .output()
    .expect("cargo metadata runs");
  assert!(
    output.status.success(),
    "cargo metadata failed: {}",
    String::from_utf8_lossy(&output.stderr)
  );
  let metadata: serde_json::Value =
    serde_json::from_slice(&output.stdout).expect("cargo metadata prints JSON");

  let mut core_packages = Vec::new();
  let mut violations = Vec::new();
  for package in metadata["packages"].as_array().expect("packages array") {
    let manifest = Path::new(package["manifest_path"].as_str().expect("manifest path"))
      .canonicalize()
      .expect("manifest exists");
    if !manifest.starts_with(&core_dir) {
      continue;
    }
    let package_name = package["name"].as_str().expect("package name");
    core_packages.push(package_name.to_owned());
    for dependency in package["dependencies"]
      .as_array()
      .expect("dependencies array")
    {
      let name = dependency["name"].as_str().expect("dependency name");
      if is_tauri_dependency(name) {
        violations.push(format!("{package_name} -> {name}"));
      }
    }
  }

  assert!(
    core_packages.iter().any(|name| name == "hardviz-core"),
    "cargo metadata did not list hardviz-core under {}: {core_packages:?}",
    core_dir.display()
  );
  assert!(
    violations.is_empty(),
    "Core crates must stay Tauri-independent (ADR 0033); move these to hardviz/app: {violations:?}"
  );
}

#[test]
fn tauri_dependency_names_are_recognized() {
  for name in [
    "tauri",
    "tauri-specta",
    "tauri-plugin-store",
    "specta",
    "specta-typescript",
  ] {
    assert!(is_tauri_dependency(name), "{name}");
  }
  for name in ["tracing", "serde", "tauri_like", "spectacle"] {
    assert!(!is_tauri_dependency(name), "{name}");
  }
}
