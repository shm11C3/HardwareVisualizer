//! Downloads the file of an update. Only what was signed with the key of the releases
//! and for this version gets out of here.

use base64::{Engine, engine::general_purpose::STANDARD};
use minisign_verify::{PublicKey, Signature};
use reqwest::Client;
use semver::Version;
use serde::Deserialize;
use tokio::sync::mpsc::UnboundedSender;

use super::release::described;

/// The one of `packager/src/updates.rs`.
const PUBLIC_KEY: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IEQ0OTdGNThBQTc0MTNFQ0UKUldUT1BrR25pdldYMU9tK2NCakpSRjdJaFhibDhDVzNnSW9RMmNoZzZpVGducGs5Y2xJbDdGMWEK";
/// Several times the largest package.
const MAX_FILE: u64 = 512 * 1024 * 1024;

/// An entry of `latest-v2.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct File {
  url: String,
  signature: String,
}

impl File {
  pub async fn download(
    &self,
    client: &Client,
    version: &Version,
    progress: UnboundedSender<u8>,
  ) -> Result<Vec<u8>, String> {
    let content = self.fetch(client, progress).await?;
    verify(PUBLIC_KEY, &self.signature, &content, version)?;
    Ok(content)
  }

  /// Sends each new percentage, or nothing when the server does not tell the size.
  async fn fetch(
    &self,
    client: &Client,
    progress: UnboundedSender<u8>,
  ) -> Result<Vec<u8>, String> {
    let answer = client.get(&self.url).send().await;
    let answer = answer.and_then(|answer| answer.error_for_status());
    let mut answer = answer.map_err(described)?;
    let size = answer.content_length().filter(|size| *size > 0);
    let mut content = Vec::new();
    let mut told = 0;
    while let Some(part) = answer.chunk().await.map_err(described)? {
      content.extend_from_slice(&part);
      let length = content.len() as u64;
      if length > MAX_FILE {
        return Err(format!("{} is too long", self.url));
      }
      let percent = size.map_or(0, |size| (length * 100 / size).min(100) as u8);
      if percent > told {
        told = percent;
        let _ = progress.send(percent);
      }
    }
    Ok(content)
  }
}

fn verify(
  public_key: &str,
  signature: &str,
  content: &[u8],
  version: &Version,
) -> Result<(), String> {
  let wrong = |error: &dyn std::fmt::Display| format!("the signature is wrong: {error}");
  let key = PublicKey::decode(&decode(public_key)?).map_err(|e| wrong(&e))?;
  let signature = Signature::decode(&decode(signature)?).map_err(|e| wrong(&e))?;
  let check = key.verify(content, &signature, false);
  check.map_err(|e| wrong(&e))?;
  // Signed as well. Otherwise an old file with a known weakness could be handed out as
  // the new version.
  let signed = signature.trusted_comment().split('\t');
  let signed = signed.filter_map(|field| field.strip_prefix("version:"));
  if signed.eq([version.to_string()]) {
    Ok(())
  } else {
    Err(wrong(&"it belongs to another version"))
  }
}

fn decode(text: &str) -> Result<String, String> {
  let text = STANDARD
    .decode(text.trim())
    .map_err(|error| error.to_string())?;
  String::from_utf8(text).map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
  use tokio::sync::mpsc::unbounded_channel;

  use super::*;
  use crate::update::release::{client, tests::serve};

  /// Made once by `packager/src/updates.rs` for a key that signs nothing else, with
  /// "an installer" as the content and 2.1.0 as the version.
  const KEY: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IDRCQzVGRDkxRjNGN0Y2RkIKUldUNzl2ZnprZjNGU3h6aTZpZ2NuS3NpbHVzTjU0bFFLb2VGbnBqZU1DTVBSejNtSDY3SUh4ZmgK";
  const SIGNATURE: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IHNpZ25hdHVyZSBmcm9tIHRhdXJpIHNlY3JldCBrZXkKUlVUNzl2ZnprZjNGUzU1MWRabG95aUpHMGFkTVIwYmF0eERCc1JkQVQ1ZTBDRzdaanN4aGlrRlE2YjBxRmNFRjMraG41UW5PQkgzL2dIWjdGbzJBVVlsRnNUV0NrbDcvSkFJPQp0cnVzdGVkIGNvbW1lbnQ6IHRpbWVzdGFtcDoxNzk4Njk2MTU1CWZpbGU6cGFja2FnZXItOTg4NS11cGRhdGUuZGViCXZlcnNpb246Mi4xLjAKL0x6RVBScmNwNGd3RTliY1FDR2pza1Rpa2hVYzJKNDBjSHAyWDBqb2RaRjRIMWRwM1cvZFpGUGV5d3RGNnVnOVhIKzRBdHduN0FtZjRBWkJBOWRVQVE9PQo=";

  #[test]
  fn only_the_signed_content_of_this_version_is_accepted() {
    let check = |key, content: &[u8], version| {
      verify(key, SIGNATURE, content, &Version::parse(version).unwrap())
    };
    assert_eq!(check(KEY, b"an installer", "2.1.0"), Ok(()));
    let refused = [
      check(KEY, b"another installer", "2.1.0"),
      check(PUBLIC_KEY, b"an installer", "2.1.0"),
      check(KEY, b"an installer", "2.1.1"),
      check(KEY, b"an installer", "2.1.0-30001"),
      verify(KEY, "", b"an installer", &Version::new(2, 1, 0)),
    ];
    for (number, end) in refused.into_iter().enumerate() {
      assert!(end.is_err(), "{number}");
    }
  }

  #[test]
  fn the_key_is_the_one_that_the_releases_are_signed_with() {
    let script = include_str!("../../../../packager/src/updates.rs");
    assert!(script.contains(&format!("\"{PUBLIC_KEY}\"")));
  }

  #[tokio::test]
  async fn a_download_tells_how_far_it_is_and_needs_the_signature() {
    let content = "x".repeat(3_000_000);
    let file = |status| File {
      url: serve(status, content.clone()),
      signature: SIGNATURE.to_owned(),
    };
    let client = client(false).unwrap();
    let (sender, mut progress) = unbounded_channel();
    let fetched = file("200 OK").fetch(&client, sender).await.unwrap();
    assert_eq!(fetched, content.as_bytes());
    let mut last = 0;
    while let Some(percent) = progress.recv().await {
      assert!(percent > last);
      last = percent;
    }
    assert_eq!(last, 100);

    let version = Version::new(2, 1, 0);
    for (status, reason) in [("200 OK", "signature"), ("404 Not Found", "404")] {
      let (sender, _) = unbounded_channel();
      let end = file(status).download(&client, &version, sender).await;
      let error = end.unwrap_err();
      assert!(error.contains(reason), "{error}");
    }
  }
}
