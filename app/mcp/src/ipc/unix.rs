//! A socket in a directory only its owner can enter. The path comes from the
//! user id and the home directory, because AI clients start the MCP server
//! without `XDG_RUNTIME_DIR` and `XDG_CONFIG_HOME`.

use std::io;
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

use rustix::process::geteuid;
use tokio::net::{UnixListener, UnixStream};

const SOCKET: &str = "api.sock";

/// Where the application of one user listens.
#[derive(Debug, Clone)]
pub struct Address {
  directory: PathBuf,
}

impl Address {
  /// `identifier` is the application identifier, which differs between release
  /// and development builds.
  pub fn new(identifier: &str) -> io::Result<Self> {
    let home = std::env::home_dir()
      .filter(|home| home.is_absolute())
      .ok_or_else(|| io::Error::other("the home directory is unknown"))?;

    #[cfg(target_os = "macos")]
    let directory = home
      .join("Library/Application Support")
      .join(identifier)
      .join("run");

    #[cfg(not(target_os = "macos"))]
    let directory = {
      let runtime = PathBuf::from(format!("/run/user/{}", geteuid().as_raw()));
      if owned_directory(&runtime) {
        runtime.join(identifier)
      } else {
        home.join(".config").join(identifier).join("run")
      }
    };

    Ok(Self { directory })
  }

  fn socket(&self) -> PathBuf {
    self.directory.join(SOCKET)
  }
}

#[cfg(not(target_os = "macos"))]
fn owned_directory(path: &Path) -> bool {
  std::fs::symlink_metadata(path)
    .is_ok_and(|found| found.is_dir() && is_own_user(found.uid()))
}

fn is_own_user(uid: u32) -> bool {
  uid == geteuid().as_raw()
}

pub struct Listener {
  socket: UnixListener,
  address: Address,
}

impl Listener {
  pub async fn open(address: &Address) -> io::Result<Self> {
    private_directory(&address.directory)?;
    let path = address.socket();
    remove_leftover(&path).await?;
    Ok(Self {
      socket: UnixListener::bind(&path)?,
      address: address.clone(),
    })
  }

  pub async fn accept(&mut self) -> io::Result<UnixStream> {
    loop {
      match self.socket.accept().await {
        Ok((stream, _)) if is_same_user(&stream) => return Ok(stream),
        // The directory already keeps other users out.
        Ok(_) => {}
        // A client that left early, or no free file descriptor. Both pass.
        Err(_) => tokio::time::sleep(Duration::from_millis(100)).await,
      }
    }
  }
}

impl Drop for Listener {
  fn drop(&mut self) {
    let _ = std::fs::remove_file(self.address.socket());
    // Fails when something else is in it, which is then not ours to remove.
    let _ = std::fs::remove_dir(&self.address.directory);
  }
}

fn private_directory(path: &Path) -> io::Result<()> {
  if let Some(parent) = path.parent() {
    std::fs::create_dir_all(parent)?;
  }
  match std::fs::DirBuilder::new().mode(0o700).create(path) {
    Err(error) if error.kind() != io::ErrorKind::AlreadyExists => return Err(error),
    _ => {}
  }
  let found = std::fs::symlink_metadata(path)?;
  if !found.is_dir() || !is_own_user(found.uid()) {
    return Err(io::Error::other(format!(
      "{} is not a directory of this user",
      path.display()
    )));
  }
  if found.mode() & 0o077 != 0 {
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))?;
  }
  Ok(())
}

/// Removes the socket of a process that crashed. A socket that still accepts
/// connections stays.
async fn remove_leftover(path: &Path) -> io::Result<()> {
  match std::fs::symlink_metadata(path) {
    Ok(found) if found.file_type().is_socket() => {}
    Ok(_) => return Err(io::ErrorKind::AlreadyExists.into()),
    Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
    Err(error) => return Err(error),
  }
  match UnixStream::connect(path).await {
    Err(error) if error.kind() == io::ErrorKind::ConnectionRefused => {
      std::fs::remove_file(path)
    }
    _ => Err(io::ErrorKind::AddrInUse.into()),
  }
}

pub enum ConnectError {
  Busy,
  /// Nothing listens, or what listens belongs to another user.
  Unavailable,
}

pub async fn connect(address: &Address) -> Result<UnixStream, ConnectError> {
  let stream =
    UnixStream::connect(address.socket())
      .await
      .map_err(|error| match error.kind() {
        io::ErrorKind::WouldBlock => ConnectError::Busy,
        _ => ConnectError::Unavailable,
      })?;
  if is_same_user(&stream) {
    Ok(stream)
  } else {
    Err(ConnectError::Unavailable)
  }
}

fn is_same_user(stream: &UnixStream) -> bool {
  stream.peer_cred().is_ok_and(|peer| is_own_user(peer.uid()))
}

#[cfg(test)]
mod tests {
  use super::*;

  fn address(directory: &Path) -> Address {
    Address {
      directory: directory.join("run"),
    }
  }

  #[tokio::test]
  async fn only_the_user_can_enter_the_directory() {
    let temp = tempfile::tempdir().unwrap();
    let address = address(temp.path());
    // As if something had created it with ordinary permissions.
    std::fs::create_dir(&address.directory).unwrap();
    std::fs::set_permissions(&address.directory, std::fs::Permissions::from_mode(0o755))
      .unwrap();

    let listener = Listener::open(&address).await.unwrap();
    let mode = std::fs::metadata(&address.directory).unwrap().mode();
    assert_eq!(mode & 0o777, 0o700);

    drop(listener);
    assert!(!address.directory.exists());
  }

  #[tokio::test]
  async fn a_link_in_place_of_the_directory_is_refused() {
    let temp = tempfile::tempdir().unwrap();
    let address = address(temp.path());
    std::os::unix::fs::symlink(temp.path(), &address.directory).unwrap();
    assert!(Listener::open(&address).await.is_err());
  }

  #[tokio::test]
  async fn a_leftover_socket_is_replaced_and_a_live_one_is_not() {
    let temp = tempfile::tempdir().unwrap();
    let address = address(temp.path());
    std::fs::create_dir(&address.directory).unwrap();
    // The standard library leaves the file behind, as a crash does.
    drop(std::os::unix::net::UnixListener::bind(address.socket()).unwrap());

    let listener = Listener::open(&address).await.unwrap();
    assert!(connect(&address).await.is_ok());
    assert!(Listener::open(&address).await.is_err());
    drop(listener);
  }

  #[tokio::test]
  async fn a_path_that_is_too_long_is_an_error() {
    let temp = tempfile::tempdir().unwrap();
    let long = temp.path().join("x".repeat(120));
    assert!(Listener::open(&address(&long)).await.is_err());
    assert!(connect(&address(&long)).await.is_err());
  }

  #[test]
  fn another_user_id_is_not_accepted() {
    assert!(is_own_user(geteuid().as_raw()));
    assert!(!is_own_user(geteuid().as_raw().wrapping_add(1)));
  }
}
