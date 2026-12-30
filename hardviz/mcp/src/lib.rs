//! The local MCP server and the HardvizAPI query types behind it.
//!
//! Decisions: `docs/adr/0039-hardviz-api-and-local-mcp-server.md`. Design:
//! `docs/design/hardviz-api.md`.
#![cfg_attr(not(test), deny(unused_crate_dependencies))]
#![cfg_attr(not(test), warn(clippy::disallowed_methods, clippy::string_slice))]

mod client;
mod endpoint;
#[cfg_attr(windows, path = "ipc/windows.rs")]
#[cfg_attr(unix, path = "ipc/unix.rs")]
mod ipc;
pub mod query;
mod server;
mod wire;

pub use client::Client;
pub use endpoint::Endpoint;
pub use ipc::Address;
pub use server::McpServer;
