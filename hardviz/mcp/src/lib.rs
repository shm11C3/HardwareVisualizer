//! The local MCP server and the HardvizAPI query types behind it.
//!
//! Decisions: `docs/adr/0039-hardviz-api-and-local-mcp-server.md`. Design:
//! `docs/design/hardviz-api.md`.
#![cfg_attr(not(test), deny(unused_crate_dependencies))]
#![cfg_attr(not(test), warn(clippy::disallowed_methods, clippy::string_slice))]

pub mod query;
mod server;

pub use server::McpServer;
