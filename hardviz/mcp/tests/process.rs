//! The trial executable as an AI client starts it: a child process with pipes.
//! On Windows this shows that a GUI executable can use the pipes of its parent.

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, Command, Stdio};

use serde_json::{Value, json};

fn start() -> Child {
    Command::new(env!("CARGO_BIN_EXE_hardviz-mcp-trial"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .unwrap()
}

#[test]
fn it_answers_over_pipes_and_exits_when_its_input_closes() {
    let mut child = start();
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());

    let request = json!({
      "jsonrpc": "2.0",
      "id": 1,
      "method": "tools/call",
      "params": {
        "name": "get_hardware_info",
        "arguments": {},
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
    assert_eq!(
        answer["result"]["structuredContent"]["cpu"]["name"], "Sample Processor 5",
        "{answer}"
    );

    drop(stdin);
    assert!(child.wait().unwrap().success());
}

#[test]
fn it_exits_when_its_input_closes_before_any_message() {
    let mut child = start();
    drop(child.stdin.take());
    assert!(child.wait().unwrap().success());
}
