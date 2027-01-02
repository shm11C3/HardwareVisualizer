//! What an AI client sees, over the MCP protocol itself.

#[path = "support/sample.rs"]
mod sample;

use std::path::Path;
use std::sync::{Arc, Mutex};

use hardviz_mcp::McpServer;
use hardviz_mcp::query::{
  Capabilities, CoolingInsight, Current, CurrentQuery, History, HistoryQuery, Inventory,
  Name, ProcessUsage, ProcessUsageQuery, QueryError, QueryService, WorkloadPeriods,
  WorkloadPeriodsQuery,
};
use sample::Sample;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

/// A client that sends one line and reads one line, in either MCP generation.
struct Client {
  lines: tokio::io::Lines<BufReader<tokio::io::ReadHalf<tokio::io::DuplexStream>>>,
  writer: tokio::io::WriteHalf<tokio::io::DuplexStream>,
  meta: Option<Value>,
}

impl Client {
  fn connect(service: impl QueryService) -> Self {
    let (near, far) = tokio::io::duplex(1 << 20);
    tokio::spawn(McpServer::new(service, "0.0.0").serve_on(tokio::io::split(far)));
    let (reader, writer) = tokio::io::split(near);
    Self {
      lines: BufReader::new(reader).lines(),
      writer,
      meta: None,
    }
  }

  /// Clients before 2026-07-28 open with a handshake.
  async fn with_handshake(service: impl QueryService) -> Self {
    let mut client = Self::connect(service);
    let answer = client
      .request(
        "initialize",
        json!({
          "protocolVersion": "2025-06-18",
          "capabilities": {},
          "clientInfo": { "name": "test", "version": "1" },
        }),
      )
      .await;
    assert_eq!(answer["result"]["protocolVersion"], "2025-06-18");
    client
      .send(json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }))
      .await;
    client
  }

  /// Clients from 2026-07-28 send the version with every request.
  fn without_handshake(service: impl QueryService) -> Self {
    let mut client = Self::connect(service);
    client.meta = Some(json!({
      "io.modelcontextprotocol/protocolVersion": "2026-07-28",
      "io.modelcontextprotocol/clientInfo": { "name": "test", "version": "1" },
      "io.modelcontextprotocol/clientCapabilities": {},
    }));
    client
  }

  async fn send(&mut self, message: Value) {
    self
      .writer
      .write_all(format!("{message}\n").as_bytes())
      .await
      .unwrap();
  }

  async fn request(&mut self, method: &str, mut params: Value) -> Value {
    if let Some(meta) = &self.meta {
      params["_meta"] = meta.clone();
    }
    self
      .send(json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params }))
      .await;
    let line = self.lines.next_line().await.unwrap().unwrap();
    serde_json::from_str(&line).unwrap()
  }

  async fn call(&mut self, tool: &str, arguments: Value) -> Value {
    self
      .request(
        "tools/call",
        json!({ "name": tool, "arguments": arguments }),
      )
      .await
  }
}

/// Compares with `tests/golden/<name>.json`. `UPDATE_GOLDEN=1` writes it.
fn assert_golden(name: &str, actual: &Value) {
  let path = Path::new(env!("CARGO_MANIFEST_DIR"))
    .join("tests/golden")
    .join(format!("{name}.json"));
  if std::env::var_os("UPDATE_GOLDEN").is_some() {
    let text = serde_json::to_string_pretty(actual).unwrap() + "\n";
    std::fs::write(&path, text).unwrap();
  }
  let expected: Value =
    serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
  assert_eq!(
    &expected, actual,
    "{name} changed. Clients see this change. Run the tests with UPDATE_GOLDEN=1 if it is intended."
  );
}

fn error_of(answer: &Value) -> Value {
  assert_eq!(answer["result"]["isError"], true, "{answer}");
  serde_json::from_str(answer["result"]["content"][0]["text"].as_str().unwrap()).unwrap()
}

#[tokio::test]
async fn the_tool_list_is_as_recorded() {
  let mut client = Client::with_handshake(Sample).await;
  let answer = client.request("tools/list", json!({})).await;
  let tools = answer["result"]["tools"].as_array().unwrap();
  assert_eq!(tools.len(), 7);
  for tool in tools {
    assert_eq!(tool["annotations"]["readOnlyHint"], true);
    assert_golden(&format!("{}.schema", tool["name"].as_str().unwrap()), tool);
  }
}

#[tokio::test]
async fn the_results_are_as_recorded() {
  let mut client = Client::with_handshake(Sample).await;
  for (tool, arguments) in [
    ("get_capabilities", json!({})),
    ("get_hardware_info", json!({})),
    ("get_current_metrics", json!({})),
    (
      "get_metric_history",
      json!({
        "metrics": ["cpu.usage", "cpu.temperature", "gpu.usage", "motherboard.fan"],
        "start": "2027-01-01T07:30:00+09:00",
        "end": "2026-12-31T23:30:00Z",
      }),
    ),
    (
      "get_process_usage",
      json!({ "start": "2027-01-01T07:30:00+09:00", "end": "2026-12-31T23:30:00Z" }),
    ),
    (
      "get_workload_periods",
      json!({ "start": "2027-01-01T07:30:00+09:00", "end": "2026-12-31T23:30:00Z" }),
    ),
    ("get_cooling_insight", json!({})),
  ] {
    let answer = client.call(tool, arguments).await;
    let result = &answer["result"];
    assert_golden(&format!("{tool}.result"), &result["structuredContent"]);
    // Older clients read only the text.
    let text: Value =
      serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(text, result["structuredContent"]);
  }
}

#[tokio::test]
async fn both_mcp_generations_get_the_same_tools_and_results() {
  let mut old = Client::with_handshake(Sample).await;
  let mut new = Client::without_handshake(Sample);

  let discovered = new.request("server/discover", json!({})).await;
  assert!(
    discovered["result"]["instructions"].is_string(),
    "{discovered}"
  );

  let old_tools = old.request("tools/list", json!({})).await;
  let new_tools = new.request("tools/list", json!({})).await;
  assert_eq!(old_tools["result"]["tools"], new_tools["result"]["tools"]);

  let old_result = old.call("get_current_metrics", json!({})).await;
  let new_result = new.call("get_current_metrics", json!({})).await;
  assert_eq!(
    old_result["result"]["structuredContent"],
    new_result["result"]["structuredContent"]
  );
}

#[tokio::test]
async fn a_new_client_may_call_a_tool_first() {
  let mut client = Client::without_handshake(Sample);
  let answer = client.call("get_hardware_info", json!({})).await;
  assert!(
    answer["result"]["structuredContent"]["cpu"].is_object(),
    "{answer}"
  );
}

#[tokio::test]
async fn only_the_requested_metrics_are_returned() {
  let mut client = Client::with_handshake(Sample).await;
  let answer = client
    .call("get_current_metrics", json!({ "metrics": ["gpu.usage"] }))
    .await;
  let readings = answer["result"]["structuredContent"]["readings"].clone();
  assert_eq!(
    readings,
    json!([{
      "metric": "gpu.usage",
      "unit": "percent",
      "subject": { "kind": "gpu", "id": "gpu-1", "name": "Sample Graphics 9000" },
      "reading": { "state": "available", "value": 0.0 },
    }])
  );
}

#[tokio::test]
async fn wrong_arguments_are_a_tool_error_the_model_can_read() {
  let mut client = Client::with_handshake(Sample).await;
  for (tool, arguments, named) in [
    (
      "get_current_metrics",
      json!({ "metrics": ["cpu.speed"] }),
      "cpu.speed",
    ),
    ("get_current_metrics", json!({ "metrics": [] }), "metrics"),
    (
      "get_current_metrics",
      json!({ "metric": "cpu.usage" }),
      "metric",
    ),
    ("get_hardware_info", json!({ "gpu": 1 }), "gpu"),
    ("get_cooling_insight", json!({ "days": 90 }), "days"),
    (
      "get_metric_history",
      json!({
        "metrics": ["gpu.fan.level"],
        "start": "2027-01-01T00:00:00Z",
        "end": "2027-01-02T00:00:00Z",
      }),
      "gpu.fan.level",
    ),
    (
      "get_metric_history",
      json!({ "metrics": ["cpu.usage"] }),
      "start",
    ),
    (
      "get_process_usage",
      json!({ "start": "2027-01-01T00:00:00Z" }),
      "end",
    ),
    (
      "get_workload_periods",
      json!({ "start": "2027-01-01T00:00:00Z", "end": "2027-03-01T00:00:00Z" }),
      "31 days",
    ),
  ] {
    let error = error_of(&client.call(tool, arguments).await);
    assert_eq!(error["code"], "invalid_query");
    assert!(
      error["message"].as_str().unwrap().contains(named),
      "{error}"
    );
  }
}

#[tokio::test]
async fn an_unknown_tool_is_a_protocol_error() {
  let mut client = Client::with_handshake(Sample).await;
  let answer = client.call("delete_everything", json!({})).await;
  assert_eq!(answer["error"]["code"], -32602, "{answer}");
}

struct Closed;

impl QueryService for Closed {
  async fn capabilities(&self) -> Result<Capabilities, QueryError> {
    Err(QueryError::AppUnavailable)
  }

  async fn inventory(&self) -> Result<Inventory, QueryError> {
    Err(QueryError::NotReady)
  }

  async fn current(&self, _: CurrentQuery) -> Result<Current, QueryError> {
    Err(QueryError::Internal)
  }

  async fn metric_history(&self, _: HistoryQuery) -> Result<History, QueryError> {
    Err(QueryError::HistoryUnavailable)
  }

  async fn process_usage(
    &self,
    _: ProcessUsageQuery,
  ) -> Result<ProcessUsage, QueryError> {
    Err(QueryError::HistoryUnavailable)
  }

  async fn workload_periods(
    &self,
    _: WorkloadPeriodsQuery,
  ) -> Result<WorkloadPeriods, QueryError> {
    Err(QueryError::HistoryUnavailable)
  }

  async fn cooling_insight(&self) -> Result<CoolingInsight, QueryError> {
    Err(QueryError::HistoryUnavailable)
  }
}

#[tokio::test]
async fn the_tools_are_listed_and_explain_themselves_while_the_app_is_closed() {
  let mut client = Client::with_handshake(Closed).await;
  let list = client.request("tools/list", json!({})).await;
  assert_eq!(list["result"]["tools"].as_array().unwrap().len(), 7);

  let closed = error_of(&client.call("get_capabilities", json!({})).await);
  assert_eq!(closed["code"], "app_unavailable");
  assert!(closed["message"].as_str().unwrap().contains("turn on MCP"));

  let starting = error_of(&client.call("get_hardware_info", json!({})).await);
  assert_eq!(starting["code"], "not_ready");
  let failed = error_of(&client.call("get_current_metrics", json!({})).await);
  assert_eq!(failed["code"], "internal");
  let range = json!({
    "metrics": ["cpu.usage"],
    "start": "2027-01-01T00:00:00Z",
    "end": "2027-01-02T00:00:00Z",
  });
  let unreadable = error_of(&client.call("get_metric_history", range).await);
  assert_eq!(unreadable["code"], "history_unavailable");
}

#[derive(Default)]
struct Askers(Arc<Mutex<Vec<Option<Name>>>>);

impl QueryService for Askers {
  fn asked_by(&self, client: Option<&Name>) {
    self.0.lock().unwrap().push(client.cloned());
  }

  async fn capabilities(&self) -> Result<Capabilities, QueryError> {
    Err(QueryError::NotReady)
  }

  async fn inventory(&self) -> Result<Inventory, QueryError> {
    Ok(Inventory::default())
  }

  async fn current(&self, _: CurrentQuery) -> Result<Current, QueryError> {
    Err(QueryError::NotReady)
  }

  async fn metric_history(&self, _: HistoryQuery) -> Result<History, QueryError> {
    Err(QueryError::HistoryUnavailable)
  }

  async fn process_usage(
    &self,
    _: ProcessUsageQuery,
  ) -> Result<ProcessUsage, QueryError> {
    Err(QueryError::HistoryUnavailable)
  }

  async fn workload_periods(
    &self,
    _: WorkloadPeriodsQuery,
  ) -> Result<WorkloadPeriods, QueryError> {
    Err(QueryError::HistoryUnavailable)
  }

  async fn cooling_insight(&self) -> Result<CoolingInsight, QueryError> {
    Err(QueryError::HistoryUnavailable)
  }
}

#[tokio::test]
async fn the_service_learns_which_client_asks_in_both_generations() {
  for handshake in [true, false] {
    let service = Askers::default();
    let askers = Arc::clone(&service.0);
    let mut client = if handshake {
      Client::with_handshake(service).await
    } else {
      Client::without_handshake(service)
    };
    client.call("get_hardware_info", json!({})).await;
    assert_eq!(*askers.lock().unwrap(), [Some(Name::new("test"))]);
  }
}
