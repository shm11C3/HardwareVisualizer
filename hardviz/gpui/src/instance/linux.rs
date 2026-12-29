//! A name on the session bus, as `tauri-plugin-single-instance` uses it in 1.x.

use zbus::{Connection, Error, connection::Builder, interface};

struct Running<F>(F);

#[interface(name = "org.SingleInstance.DBus")]
impl<F: Fn() + Send + Sync + 'static> Running<F> {
  /// 1.x sends its arguments and folder. Neither has a meaning here.
  fn execute_callback(&self, _arguments: Vec<String>, _folder: String) {
    (self.0)();
  }
}

pub fn claim(
  identifier: &str,
  open: impl Fn() + Send + Sync + 'static,
) -> Result<bool, String> {
  let name = format!("{identifier}.SingleInstance");
  let path = format!("/{}", name.replace('.', "/").replace('-', "_"));
  zbus::block_on(async {
    let running = Builder::session()
      .name(name.as_str())
      .replace_existing_names(false)
      .allow_name_replacements(false)
      .serve_at(path.as_str(), Running(open))
      .build()
      .await;
    match running {
      Ok(connection) => {
        // Dropping it would give the name back.
        std::mem::forget(connection);
        Ok(true)
      }
      Err(Error::NameTaken) => Connection::session()
        .await?
        .call_method(
          Some(name.as_str()),
          path.as_str(),
          Some("org.SingleInstance.DBus"),
          "ExecuteCallback",
          &(Vec::<String>::new(), String::new()),
        )
        .await
        .map(|_| false),
      // Without a session bus no other instance can be found. The lock in the
      // data folder still keeps a second one out.
      Err(error) => {
        tracing::warn!(%error, "cannot look for a running instance");
        Ok(true)
      }
    }
  })
  .map_err(|error: Error| error.to_string())
}
