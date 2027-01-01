//! Serves the tools from generated data, to try real AI clients and the
//! connection to the application without the application. It is not part of any
//! package.
//!
//! - without arguments: the MCP server with its own data
//! - `serve`: the application's side, until it is ended
//! - `connect`: the MCP server asking `serve`
//!
//! On Windows it is a GUI executable like HardwareVisualizer itself, because
//! ADR 0039 decision 3 depends on such an executable working as a stdio server.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[path = "../../tests/support/sample.rs"]
mod sample;

use std::sync::Arc;

use hardviz_mcp::{Address, Client, Endpoint, McpServer};

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn main() -> std::io::Result<()> {
  let mode = std::env::args().nth(1);
  // Its own name, so it never meets an installed application.
  let identifier = std::env::args()
    .nth(2)
    .unwrap_or("HardwareVisualizerTrial".into());
  match mode.as_deref() {
    None => McpServer::new(sample::Sample, VERSION).run_stdio(),
    Some("connect") => {
      McpServer::new(Client::new(Address::new(&identifier)?), VERSION).run_stdio()
    }
    Some("serve") => tokio::runtime::Builder::new_current_thread()
      .enable_all()
      .build()?
      .block_on(async {
        let endpoint = Endpoint::open(&Address::new(&identifier)?).await?;
        Err(endpoint.serve(Arc::new(sample::Sample)).await)
      }),
    Some(other) => Err(std::io::Error::other(format!("unknown mode {other}"))),
  }
}
