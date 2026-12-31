//! Asks GitHub for a newer version. Each release of 2.x lists its files in
//! `latest-v2.json`, which `packager/release/files.ts` writes.

use std::{collections::BTreeMap, time::Duration};

use reqwest::Client;
use semver::Version;
use serde::{Deserialize, de::DeserializeOwned};
use tokio::sync::mpsc::UnboundedSender;

use super::download::File;

const REPOSITORY: &str = "https://github.com/shm11C3/HardwareVisualizer";
const RELEASES: &str =
  "https://api.github.com/repos/shm11C3/HardwareVisualizer/releases?per_page=30";
const FILES: &str = "latest-v2.json";
const TIMEOUT: Duration = Duration::from_secs(30);
/// More than either answer has.
const MAX_ANSWER: usize = 4 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
  version: Version,
  file: File,
}

impl Release {
  #[cfg(test)]
  pub fn new(version: &str) -> Self {
    let version = Version::parse(version).unwrap();
    Self {
      version,
      file: File::default(),
    }
  }

  /// As the release on GitHub is called.
  pub fn tag(&self) -> String {
    tag(&self.version)
  }

  pub fn page(&self) -> String {
    format!("{REPOSITORY}/releases/tag/{}", self.tag())
  }

  /// The package, after its signature was checked.
  pub async fn download(self, progress: UnboundedSender<u8>) -> Result<Vec<u8>, String> {
    let client = client(false).map_err(described)?;
    self.file.download(&client, &self.version, progress).await
  }
}

/// The packages have a number in place of the kind of prerelease, see
/// `packager/release/version.ts`.
fn tag(version: &Version) -> String {
  let Version {
    major,
    minor,
    patch,
    pre,
    ..
  } = version;
  let kinds = [(30_000, "rc"), (20_000, "beta"), (10_000, "alpha")];
  let kind = pre.parse().ok().and_then(|number: u32| {
    let (first, kind) = kinds.into_iter().find(|(first, _)| number >= *first)?;
    Some(format!("{kind}.{}", number - first))
  });
  match kind {
    Some(kind) => format!("v{major}.{minor}.{patch}-{kind}"),
    None => format!("v{version}"),
  }
}

fn current() -> Version {
  Version::parse(env!("CARGO_PKG_VERSION")).expect("Cargo has checked it")
}

pub fn current_tag() -> String {
  tag(&current())
}

/// The packages have at least version 2. Only what a developer built has another one.
pub fn is_packaged() -> bool {
  current().major >= 2
}

/// `latest-v2.json`
#[derive(Deserialize)]
struct Files {
  version: Version,
  platforms: BTreeMap<String, File>,
}

#[derive(Deserialize)]
struct Published {
  tag_name: String,
  assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
  name: String,
  browser_download_url: String,
}

/// The newer release that has a file for `package`, which is a key of its
/// `platforms`.
pub async fn newer(package: &str) -> Result<Option<Release>, String> {
  let client = client(false).map_err(described)?;
  let current = current();
  let address = if let Ok(address) = std::env::var("HV_TRY") {
    Some(address)
  } else if current.pre.is_empty() {
    Some(format!("{REPOSITORY}/releases/latest/download/{FILES}"))
  } else {
    // GitHub never calls a prerelease the latest release.
    let releases = read::<Vec<Published>>(&client, RELEASES).await?;
    releases.and_then(newest)
  };
  match address {
    Some(address) => newer_in(&client, &address, &current, package).await,
    None => Ok(None),
  }
}

/// Where the newest release of all lists its files.
fn newest(releases: Vec<Published>) -> Option<String> {
  let files = releases.into_iter().filter_map(|release| {
    let version = release.tag_name.strip_prefix('v')?;
    let version = Version::parse(version).ok()?;
    let mut assets = release.assets.into_iter();
    let files = assets.find(|asset| asset.name == FILES)?;
    Some((version, files.browser_download_url))
  });
  let (_, address) = files.max_by(|(a, _), (b, _)| a.cmp(b))?;
  Some(address)
}

async fn newer_in(
  client: &Client,
  address: &str,
  current: &Version,
  package: &str,
) -> Result<Option<Release>, String> {
  let files = read::<Files>(client, address).await?;
  let files = files.filter(|files| files.version > *current);
  Ok(files.and_then(|mut files| {
    Some(Release {
      file: files.platforms.remove(package)?,
      version: files.version,
    })
  }))
}

pub(super) fn client(https_only: bool) -> reqwest::Result<Client> {
  // reqwest does not choose a provider itself, see `HttpTransport::build` in
  // `hardviz-product-analytics`. A second installation changes nothing.
  #[allow(deprecated)]
  let _ = rustls::crypto::ring::default_provider().install_default();
  Client::builder()
    .https_only(https_only)
    .connect_timeout(TIMEOUT)
    // For each part, because a package can take minutes.
    .read_timeout(TIMEOUT)
    .user_agent("HardwareVisualizer")
    .build()
}

/// `None` when there is no such file. The newest release has none as long as it is one
/// of 1.x.
async fn read<T: DeserializeOwned>(
  client: &Client,
  address: &str,
) -> Result<Option<T>, String> {
  let answer = client.get(address).send().await;
  let mut answer = answer.map_err(described)?;
  if answer.status() == reqwest::StatusCode::NOT_FOUND {
    return Ok(None);
  }
  answer = answer.error_for_status().map_err(described)?;
  let mut content = Vec::new();
  while let Some(part) = answer.chunk().await.map_err(described)? {
    content.extend_from_slice(&part);
    if content.len() > MAX_ANSWER {
      return Err(format!("{address} is too long"));
    }
  }
  serde_json::from_slice(&content)
    .map(Some)
    .map_err(|error| format!("{address}: {error}"))
}

/// reqwest names the cause only as the source of its error.
pub(super) fn described(error: reqwest::Error) -> String {
  let causes = std::iter::successors(std::error::Error::source(&error), |error| {
    std::error::Error::source(*error)
  });
  causes.fold(error.to_string(), |text, cause| format!("{text}: {cause}"))
}

#[cfg(test)]
pub(super) mod tests {
  use std::{
    io::{Read, Write},
    net::TcpListener,
    thread,
  };

  use super::*;

  /// Answers one request.
  pub fn serve(status: &'static str, content: String) -> String {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}/{FILES}", server.local_addr().unwrap());
    thread::spawn(move || {
      let (mut stream, _) = server.accept().unwrap();
      let _ = stream.read(&mut [0; 4096]).unwrap();
      let length = content.len();
      let head = format!(
        "HTTP/1.1 {status}\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n"
      );
      // The app may have seen enough before the end.
      let _ = stream.write_all((head + &content).as_bytes());
    });
    address
  }

  fn look(status: &'static str, content: &str) -> Result<Option<Release>, String> {
    let address = serve(status, content.to_owned());
    let runtime = tokio::runtime::Builder::new_current_thread()
      .enable_all()
      .build()
      .unwrap();
    let current = Version::parse("2.1.0").unwrap();
    runtime.block_on(async {
      let client = client(false).unwrap();
      newer_in(&client, &address, &current, "linux-x86_64-deb").await
    })
  }

  fn files(version: &str) -> String {
    format!(
      r#"{{ "version": "{version}", "notes": "", "platforms": {{
        "linux-x86_64-deb": {{ "signature": "", "url": "" }} }} }}"#
    )
  }

  #[test]
  fn only_a_newer_version_with_the_right_package_is_an_update() {
    let found = |content: &str| look("200 OK", content).unwrap();
    assert_eq!(found(&files("2.1.1")), Some(Release::new("2.1.1")));
    assert_eq!(found(&files("2.1.0")), None);
    assert_eq!(found(&files("2.1.0-30001")), None);
    assert_eq!(found(&files("1.15.0")), None);
    assert_eq!(found(&files("2.2.0").replace("-deb", "-rpm")), None);
  }

  #[test]
  fn a_release_without_the_list_has_no_update_and_a_broken_one_is_an_error() {
    assert_eq!(look("404 Not Found", ""), Ok(None));
    assert!(look("500 Oops", "").is_err());
    assert!(look("200 OK", "<html>").is_err());
    let long = files("2.1.1") + &" ".repeat(MAX_ANSWER);
    assert!(look("200 OK", &long).unwrap_err().contains("too long"));
  }

  #[test]
  fn only_https_is_asked() {
    let address = serve("200 OK", files("9.0.0"));
    let runtime = tokio::runtime::Builder::new_current_thread()
      .enable_all()
      .build()
      .unwrap();
    let client = client(false).unwrap();
    let answer = runtime.block_on(read::<Files>(&client, &address));
    assert!(answer.is_err());
  }

  #[test]
  fn a_prerelease_learns_of_the_newest_release_of_all() {
    let release = |tag: &str, file: &str| Published {
      tag_name: tag.to_owned(),
      assets: vec![Asset {
        name: file.to_owned(),
        browser_download_url: format!("{tag}/{file}"),
      }],
    };
    let mut releases = vec![
      release("v1.15.0", "latest.json"),
      release("v2.0.0-alpha.2", FILES),
      release("v2.0.0-beta.1", FILES),
      release("v2.0.0-alpha.10", FILES),
      release("v3.0.0", "without-the-list"),
      release("nightly", FILES),
    ];
    assert_eq!(newest(vec![]), None);
    releases.push(release("v2.0.0", FILES));
    assert_eq!(newest(releases).as_deref(), Some("v2.0.0/latest-v2.json"));
    let releases = vec![
      release("v2.0.0-alpha.2", FILES),
      release("v2.0.0-beta.1", FILES),
      release("v2.0.0-alpha.10", FILES),
    ];
    let address = newest(releases);
    assert_eq!(address.as_deref(), Some("v2.0.0-beta.1/latest-v2.json"));
  }

  #[test]
  fn a_release_has_the_name_of_its_tag() {
    for (version, tag) in [
      ("2.0.0", "v2.0.0"),
      ("2.0.0-10001", "v2.0.0-alpha.1"),
      ("2.1.3-20012", "v2.1.3-beta.12"),
      ("2.0.0-30000", "v2.0.0-rc.0"),
      ("2.0.0-7", "v2.0.0-7"),
    ] {
      assert_eq!(Release::new(version).tag(), tag);
    }
  }
}
