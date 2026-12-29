//! Serves the tools from generated data, to try real AI clients without the
//! application. It is not part of any package.
//!
//! On Windows it is a GUI executable like HardwareVisualizer itself, because
//! ADR 0039 decision 3 depends on such an executable working as a stdio server.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[path = "../../tests/support/sample.rs"]
mod sample;

fn main() -> std::io::Result<()> {
    hardviz_mcp::McpServer::new(sample::Sample, env!("CARGO_PKG_VERSION")).run_stdio()
}
