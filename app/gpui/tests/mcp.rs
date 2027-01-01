//! The app as an AI client starts it: a child process with pipes and `--mcp`.

use std::{
  io::{BufRead, BufReader, Write},
  process::{Command, Stdio},
};

use serde_json::{Value, json};

#[test]
fn it_serves_the_tools_without_a_window_or_files_and_ends_with_its_input() {
  let home = tempfile::tempdir().unwrap();
  let mut command = Command::new(env!("CARGO_BIN_EXE_hardviz-gpui"));
  for variable in ["HOME", "APPDATA", "LOCALAPPDATA"] {
    command.env(variable, home.path());
  }
  for variable in [
    "XDG_CONFIG_HOME",
    "XDG_DATA_HOME",
    "DISPLAY",
    "WAYLAND_DISPLAY",
  ] {
    command.env_remove(variable);
  }
  let mut child = command
    .arg("--mcp")
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .spawn()
    .unwrap();
  let mut stdin = child.stdin.take().unwrap();
  let mut stdout = BufReader::new(child.stdout.take().unwrap());

  let request = json!({
    "jsonrpc": "2.0",
    "id": 1,
    "method": "tools/list",
    "params": {
      "_meta": {
        "io.modelcontextprotocol/protocolVersion": "2026-07-28",
        "io.modelcontextprotocol/clientInfo": { "name": "test", "version": "1" },
        "io.modelcontextprotocol/clientCapabilities": {},
      },
    },
  });
  writeln!(stdin, "{request}").unwrap();
  let mut line = String::new();
  stdout.read_line(&mut line).unwrap();
  let answer: Value = serde_json::from_str(&line).unwrap();
  let tools = answer["result"]["tools"].as_array().unwrap();
  assert!(
    tools
      .iter()
      .any(|tool| tool["name"] == "get_current_metrics"),
    "{answer}"
  );

  drop(stdin);
  assert!(child.wait().unwrap().success());
  let left = std::fs::read_dir(home.path()).unwrap().count();
  assert_eq!(left, 0, "it wrote to the folders of the user");
}
