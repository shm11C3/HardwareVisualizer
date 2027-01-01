//! Pure decisions of a setup run: artifact verification, installer exit
//! codes and archive entry selection. Only the Windows setup calls them, but
//! they are platform-independent, so their tests run on every platform.

use hardviz_core::external_component_setup::{InstallerStep, PinnedArtifact, sha256_hex};

/// Check a downloaded artifact against its pinned size and digest.
pub(crate) fn verify_artifact(
  bytes: &[u8],
  artifact: &PinnedArtifact,
) -> Result<(), String> {
  if bytes.len() as u64 != artifact.size {
    return Err(format!(
      "{} size mismatch: expected {} bytes, downloaded {} bytes",
      artifact.file_name,
      artifact.size,
      bytes.len()
    ));
  }

  let digest_hex = sha256_hex(bytes);
  if !digest_hex.eq_ignore_ascii_case(artifact.sha256_hex) {
    return Err(format!(
      "{} SHA-256 mismatch: expected {}, downloaded {}",
      artifact.file_name, artifact.sha256_hex, digest_hex
    ));
  }

  Ok(())
}

/// What an installer exit status means for the plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum InstallerExitOutcome {
  Installed,
  RebootRequired,
  Failed(Option<i32>),
}

pub(crate) fn interpret_installer_exit_code(
  step: &InstallerStep,
  exit_code: Option<i32>,
) -> InstallerExitOutcome {
  match exit_code {
    Some(0) => InstallerExitOutcome::Installed,
    Some(code) if step.reboot_required_exit_codes.contains(&code) => {
      InstallerExitOutcome::RebootRequired
    }
    other => InstallerExitOutcome::Failed(other),
  }
}

/// Map archive entry names to the missing module files they satisfy.
///
/// Matching uses the entry's base name, case-insensitively, so an archive
/// that nests files in a directory still resolves. Returns
/// `(entry_name, file_name)` pairs in the order of `missing`.
pub(crate) fn select_bundle_entries<'a>(
  entry_names: &'a [String],
  missing: &[&'a str],
) -> Vec<(&'a str, &'a str)> {
  missing
    .iter()
    .filter_map(|file_name| {
      entry_names
        .iter()
        .find(|entry| {
          entry
            .rsplit(['/', '\\'])
            .next()
            .is_some_and(|base| base.eq_ignore_ascii_case(file_name))
        })
        .map(|entry| (entry.as_str(), *file_name))
    })
    .collect()
}

#[cfg(test)]
mod tests {
  use super::*;
  use hardviz_core::external_component_setup::setup_plan;
  use hardviz_core::models::ExternalComponent;

  #[test]
  fn verify_artifact_accepts_matching_size_and_digest() {
    let bytes = b"hello world";
    let artifact = PinnedArtifact {
      version: "1",
      file_name: "hello.txt",
      url: "https://example.invalid/hello.txt",
      size: 11,
      sha256_hex: "B94D27B9934D3E08A52E52D7DA7DABFAC484EFE37A5380EE9088F7ACE2EFCDE9",
    };

    assert_eq!(verify_artifact(bytes, &artifact), Ok(()));
  }

  #[test]
  fn verify_artifact_rejects_size_and_digest_mismatches() {
    let artifact = PinnedArtifact {
      version: "1",
      file_name: "hello.txt",
      url: "https://example.invalid/hello.txt",
      size: 11,
      sha256_hex: "b94d27b9934d3e08a52e52d7da7dabfac484efe37a5380ee9088f7ace2efcde9",
    };

    let size_error = verify_artifact(b"hello", &artifact).unwrap_err();
    assert!(size_error.contains("size mismatch"), "{size_error}");

    let digest_error = verify_artifact(b"hello worle", &artifact).unwrap_err();
    assert!(digest_error.contains("SHA-256 mismatch"), "{digest_error}");
  }

  #[test]
  fn installer_exit_codes_map_to_plan_outcomes() {
    let step = setup_plan(ExternalComponent::Pawnio).unwrap().installer;

    assert_eq!(
      interpret_installer_exit_code(&step, Some(0)),
      InstallerExitOutcome::Installed
    );
    assert_eq!(
      interpret_installer_exit_code(&step, Some(3010)),
      InstallerExitOutcome::RebootRequired
    );
    assert_eq!(
      interpret_installer_exit_code(&step, Some(5)),
      InstallerExitOutcome::Failed(Some(5))
    );
    assert_eq!(
      interpret_installer_exit_code(&step, None),
      InstallerExitOutcome::Failed(None)
    );
  }

  #[test]
  fn select_bundle_entries_matches_base_names_case_insensitively() {
    let entries = vec![
      "COPYING".to_string(),
      "nested/intelmsr.bin".to_string(),
      "LpcIO.bin".to_string(),
    ];

    let selected =
      select_bundle_entries(&entries, &["IntelMSR.bin", "RyzenSMU.bin", "LpcIO.bin"]);

    assert_eq!(
      selected,
      vec![
        ("nested/intelmsr.bin", "IntelMSR.bin"),
        ("LpcIO.bin", "LpcIO.bin")
      ]
    );
  }
}
