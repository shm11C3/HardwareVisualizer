//! A socket in `/tmp`, as `tauri-plugin-single-instance` uses it in 1.x.

use std::{
  io::{self, ErrorKind, Read, Write},
  os::unix::net::{UnixListener, UnixStream},
};

/// An empty folder and no arguments, separated the way 1.x reads them.
const OPEN: &[u8] = b"\0\0";

pub fn claim(identifier: &str, open: impl Fn() + Send + 'static) -> Result<bool, String> {
  let socket = format!("/tmp/{}_si.sock", identifier.replace(['.', '-'], "_"));
  match UnixStream::connect(&socket) {
    Ok(mut running) => {
      return match running.write_all(OPEN) {
        Ok(()) => Ok(false),
        Err(error) => Err(error.to_string()),
      };
    }
    // The file stays behind when its owner ends.
    Err(error) if error.kind() == ErrorKind::ConnectionRefused => {
      let _ = std::fs::remove_file(&socket);
    }
    Err(error) if error.kind() == ErrorKind::NotFound => {}
    Err(error) => return Ok(alone(&error)),
  }
  let listener = match UnixListener::bind(&socket) {
    Ok(listener) => listener,
    Err(error) => return Ok(alone(&error)),
  };
  std::thread::Builder::new()
    .name("instance".into())
    .spawn(move || {
      for mut starting in listener.incoming().flatten() {
        // The sender may end only after everything was read.
        let _ = starting.read_to_end(&mut Vec::new());
        open();
      }
    })
    .map_err(|error| error.to_string())?;
  Ok(true)
}

/// The socket belongs to another user, or cannot be used at all. The lock in the
/// data folder still keeps a second instance of this user out.
fn alone(error: &io::Error) -> bool {
  tracing::warn!(%error, "cannot look for a running instance");
  true
}
