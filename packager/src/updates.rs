//! Signs the files that an installed version downloads as an update, in the format
//! of the Tauri CLI: a minisign signature in Base64 beside the file, with the
//! version in the part that is signed too.

use std::{
  fs::File,
  io::Cursor,
  path::{Path, PathBuf},
  time::{SystemTime, UNIX_EPOCH},
};

use base64::{Engine, engine::general_purpose::STANDARD};
use minisign::{PublicKeyBox, SecretKey, SecretKeyBox, SignatureBox};

use crate::Result;

/// Every installed version since 1.x accepts only updates signed with its key.
const PUBLIC_KEY: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IEQ0OTdGNThBQTc0MTNFQ0UKUldUT1BrR25pdldYMU9tK2NCakpSRjdJaFhibDhDVzNnSW9RMmNoZzZpVGducGs5Y2xJbDdGMWEK";

pub fn sign(version: &str, files: &[PathBuf]) -> Result<()> {
  let key = std::env::var("TAURI_SIGNING_PRIVATE_KEY")?;
  let password = std::env::var("TAURI_SIGNING_PRIVATE_KEY_PASSWORD")?;
  let key = private_key(&key, password)?;
  for file in files {
    let signature = sign_file(&key, version, file)?;
    // Another key would make an update that nobody can install.
    verify(PUBLIC_KEY, &signature, file)
      .map_err(|e| format!("{}: {e}", file.display()))?;
    let mut path = file.clone().into_os_string();
    path.push(".sig");
    std::fs::write(&path, signature)?;
    println!("{}", Path::new(&path).display());
  }
  Ok(())
}

fn private_key(key: &str, password: String) -> Result<SecretKey> {
  Ok(SecretKeyBox::from_string(&decode(key)?)?.into_secret_key(Some(password))?)
}

fn sign_file(key: &SecretKey, version: &str, file: &Path) -> Result<String> {
  let time = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
  let name = file.file_name().and_then(|name| name.to_str());
  let name = name.ok_or("a file without a name in Unicode")?;
  let signature = minisign::sign(
    None,
    key,
    File::open(file)?,
    Some(&format!("timestamp:{time}\tfile:{name}\tversion:{version}")),
    Some("signature from tauri secret key"),
  )?;
  Ok(STANDARD.encode(signature.to_string()))
}

fn verify(public_key: &str, signature: &str, file: &Path) -> Result<()> {
  let key = PublicKeyBox::from_string(&decode(public_key)?)?.into_public_key()?;
  let signature = SignatureBox::from_string(&decode(signature)?)?;
  let content = Cursor::new(std::fs::read(file)?);
  Ok(minisign::verify(
    &key, &signature, content, true, false, false,
  )?)
}

fn decode(text: &str) -> Result<String> {
  Ok(String::from_utf8(STANDARD.decode(text.trim())?)?)
}

#[cfg(test)]
mod tests {
  use minisign::{KeyAlgorithm, KeyPair};

  use super::*;

  /// The signature of the `.msi` in `latest.json` of v1.14.0.
  const RELEASED: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IHNpZ25hdHVyZSBmcm9tIHRhdXJpIHNlY3JldCBrZXkKUlVUT1BrR25pdldYMU9ybFpraytrVzNnUVYvYVgxZi9pVUxuM2Q1VUdLTE5mM2dCT1I0Rm5rYTQzbGJKOW13aWVONk50RXc3RVdyTzlybkM5a1p5bGtUT3pYeDVmVEFrbXdRPQp0cnVzdGVkIGNvbW1lbnQ6IHRpbWVzdGFtcDoxNzk4NDg5NTcxCWZpbGU6SGFyZHdhcmVWaXN1YWxpemVyXzEuMTQuMF94NjRfZW4tVVMubXNpCXZlcnNpb246MS4xNC4wCkYwSGNQY00rZGFiR2w5ODhJSjVZMlB2K1BCV2kvRjQrc3EybTF5bGQ1dEM5N0svNTE5U291a0NkNkRyUnlmek5tVU5JVkk1OGdxNWhPSFpXVUJ3ZEF3PT0K";

  fn file(name: &str) -> PathBuf {
    let path =
      std::env::temp_dir().join(format!("packager-{}-{name}", std::process::id()));
    std::fs::write(&path, "an installer").unwrap();
    path
  }

  #[test]
  fn a_signature_belongs_to_its_key_and_its_file() {
    let pair = KeyPair::generate_unencrypted_keypair(KeyAlgorithm::Ed25519).unwrap();
    let public_key = STANDARD.encode(pair.pk.to_box().unwrap().to_string());
    let path = file("signed.msi");
    let signature = sign_file(&pair.sk, "2.0.0", &path).unwrap();

    verify(&public_key, &signature, &path).unwrap();
    verify(PUBLIC_KEY, &signature, &path).unwrap_err();
    std::fs::write(&path, "another installer").unwrap();
    verify(&public_key, &signature, &path).unwrap_err();
    std::fs::remove_file(path).unwrap();
  }

  #[test]
  fn the_private_key_has_a_password() {
    let [password, another] = [(); 2].map(|()| {
      let pair = KeyPair::generate_unencrypted_keypair(KeyAlgorithm::Ed25519).unwrap();
      pair.pk.to_base64()
    });
    let pair =
      KeyPair::generate_encrypted_keypair(KeyAlgorithm::Ed25519, Some(password.clone()));
    let key = STANDARD.encode(pair.unwrap().sk.to_box(None).unwrap().to_string());
    private_key(&key, another).unwrap_err();
    private_key(&key, password).unwrap();
  }

  #[test]
  fn the_format_is_that_of_1x() {
    /// Everything but the keys, the signatures and the time.
    fn shape(signature: &str) -> Vec<String> {
      let text = decode(signature).unwrap();
      let lines = text.lines().enumerate().map(|(number, line)| match number {
        1 | 3 => line.len().to_string(),
        _ => line.replace(|c: char| c.is_ascii_digit(), "0"),
      });
      lines.collect()
    }
    let pair = KeyPair::generate_unencrypted_keypair(KeyAlgorithm::Ed25519).unwrap();
    let folder = std::env::temp_dir().join(format!("packager-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join("HardwareVisualizer_1.14.0_x64_en-US.msi");
    std::fs::write(&path, "an installer").unwrap();
    let signature = sign_file(&pair.sk, "1.14.0", &path).unwrap();

    assert_eq!(shape(&signature), shape(RELEASED));
    std::fs::remove_dir_all(folder).unwrap();
  }
}
