//! The app as the MCP server of an AI client (ADR 0039). The client starts it and
//! talks to it over standard input and output, beside the app that has the window.

use std::io;

use hardviz_mcp::{Address, Client, McpServer};

use crate::saved::folders::IDENTIFIER;

pub const FLAG: &str = "--mcp";

/// Only as the first argument, where the setup text for AI clients puts it.
pub fn is_wanted(arguments: &[String]) -> bool {
  arguments.first().is_some_and(|argument| argument == FLAG)
}

/// Returns when the client closes the input. Reads no file and holds no data:
/// every answer comes from the running app, which also decides whether to give it.
pub fn run() -> io::Result<()> {
  let client = Client::new(Address::new(IDENTIFIER)?);
  McpServer::new(client, env!("CARGO_PKG_VERSION")).run_stdio()
}
