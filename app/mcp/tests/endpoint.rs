//! The client and the endpoint over the real pipe or socket.

#[path = "support/sample.rs"]
mod sample;

use std::future::pending;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use hardviz_mcp::query::{
  Capabilities, CoolingInsight, Current, CurrentQuery, History, HistoryQuery, Inventory,
  Metric, Name, ProcessUsage, ProcessUsageQuery, QueryError, QueryService,
  WorkloadPeriods, WorkloadPeriodsQuery,
};
use hardviz_mcp::{Address, Client, Endpoint};
use sample::Sample;
use tokio::task::JoinSet;

/// An application identifier per test, because the endpoint belongs to the
/// whole user. Declare it first, so it is dropped after the endpoint.
struct Identifier(String);

impl Identifier {
  fn new(test: &str) -> Self {
    Self(format!("HardvizTest{}{test}", std::process::id()))
  }

  fn address(&self) -> Address {
    Address::new(&self.0).unwrap()
  }
}

/// Removes what the endpoint leaves: the directory of the application, and
/// everything after a process that was killed.
impl Drop for Identifier {
  fn drop(&mut self) {
    let mut parents = Vec::new();
    if let Some(home) = std::env::home_dir() {
      parents.push(home.join(".config"));
      parents.push(home.join("Library/Application Support"));
    }
    #[cfg(target_os = "linux")]
    if let Ok(process) = std::fs::metadata("/proc/self") {
      let user = std::os::unix::fs::MetadataExt::uid(&process);
      parents.push(format!("/run/user/{user}").into());
    }
    for parent in parents {
      let _ = std::fs::remove_dir_all(parent.join(&self.0));
    }
  }
}

async fn serve(address: &Address, service: impl QueryService) -> JoinSet<()> {
  let endpoint = Endpoint::open(address).await.unwrap();
  let mut task = JoinSet::new();
  task.spawn(async move { panic!("{}", endpoint.serve(Arc::new(service)).await) });
  task
}

#[tokio::test]
async fn the_client_gets_what_the_application_answers() {
  let identifier = Identifier::new("Same");
  let address = identifier.address();
  let _application = serve(&address, Sample).await;
  let client = Client::new(address);

  assert_eq!(
    client.capabilities().await.unwrap(),
    Sample.capabilities().await.unwrap()
  );
  assert_eq!(
    client.inventory().await.unwrap(),
    Sample.inventory().await.unwrap()
  );
  let query = CurrentQuery {
    metrics: Some(vec![Metric::GpuTemperature, Metric::GpuClockLimits]),
  };
  assert_eq!(
    client.current(query.clone()).await.unwrap(),
    Sample.current(query).await.unwrap()
  );
  let query = HistoryQuery {
    metrics: vec![Metric::CpuUsage, Metric::MotherboardFan],
    start: "2027-01-01T07:30:00+09:00".parse().unwrap(),
    end: "2026-12-31T23:30:00Z".parse().unwrap(),
    points: None,
    device: None,
  };
  assert_eq!(
    client.metric_history(query.clone()).await.unwrap(),
    Sample.metric_history(query).await.unwrap()
  );
  let query = ProcessUsageQuery::default();
  assert_eq!(
    client.process_usage(query.clone()).await.unwrap(),
    Sample.process_usage(query).await.unwrap()
  );
  let query = WorkloadPeriodsQuery {
    start: "2027-01-01T07:30:00+09:00".parse().unwrap(),
    end: "2026-12-31T23:30:00Z".parse().unwrap(),
    name: None,
    limit: None,
  };
  assert_eq!(
    client.workload_periods(query.clone()).await.unwrap(),
    Sample.workload_periods(query).await.unwrap()
  );
  assert_eq!(
    client.cooling_insight().await.unwrap(),
    Sample.cooling_insight().await.unwrap()
  );
}

#[tokio::test]
async fn the_application_may_start_and_stop_between_queries() {
  let identifier = Identifier::new("Restart");
  let address = identifier.address();
  let client = Client::new(address.clone());
  for _ in 0..2 {
    assert_eq!(client.inventory().await, Err(QueryError::AppUnavailable));
    let mut application = serve(&address, Sample).await;
    assert!(client.inventory().await.is_ok());
    application.shutdown().await;
  }
}

/// Only keeps who asked.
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
async fn the_application_learns_who_asks() {
  let identifier = Identifier::new("Name");
  let address = identifier.address();
  let service = Askers::default();
  let askers = Arc::clone(&service.0);
  let _application = serve(&address, service).await;
  let client = Client::new(address);

  client.inventory().await.unwrap();
  let name = Some(Name::new("Some client"));
  client.asked_by(name.as_ref());
  client.inventory().await.unwrap();
  assert_eq!(*askers.lock().unwrap(), [None, name]);
}

/// `capabilities` never finishes and `current` panics.
#[derive(Default)]
struct Broken {
  unfinished: Arc<AtomicUsize>,
}

impl QueryService for Broken {
  async fn capabilities(&self) -> Result<Capabilities, QueryError> {
    self.unfinished.fetch_add(1, Ordering::Relaxed);
    pending().await
  }

  async fn inventory(&self) -> Result<Inventory, QueryError> {
    Ok(Inventory::default())
  }

  async fn current(&self, _: CurrentQuery) -> Result<Current, QueryError> {
    panic!("a broken query")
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
async fn a_query_that_panics_ends_only_its_own_connection() {
  let identifier = Identifier::new("Panic");
  let address = identifier.address();
  let _application = serve(&address, Broken::default()).await;
  let client = Client::new(address);
  assert!(client.current(CurrentQuery::default()).await.is_err());
  assert!(client.inventory().await.is_ok());
}

#[tokio::test]
async fn too_many_queries_are_busy_until_others_end() {
  let identifier = Identifier::new("Busy");
  let address = identifier.address();
  let service = Broken::default();
  let unfinished = Arc::clone(&service.unfinished);
  let _application = serve(&address, service).await;
  let client = Arc::new(Client::new(address));

  let mut queries = JoinSet::new();
  for _ in 0..8 {
    let client = Arc::clone(&client);
    queries.spawn(async move { client.capabilities().await });
  }
  eventually(async || unfinished.load(Ordering::Relaxed) == 8).await;
  assert_eq!(client.inventory().await, Err(QueryError::Busy));

  queries.shutdown().await;
  eventually(async || client.inventory().await.is_ok()).await;
}

async fn eventually(condition: impl AsyncFn() -> bool) {
  let started = Instant::now();
  while !condition().await {
    assert!(
      started.elapsed() < Duration::from_secs(10),
      "it never happens"
    );
    tokio::time::sleep(Duration::from_millis(20)).await;
  }
}

struct Process(Child);

impl Drop for Process {
  fn drop(&mut self) {
    let _ = self.0.kill();
    let _ = self.0.wait();
  }
}

/// AI clients pass only a few variables to the servers they start. The
/// application has them all, and both must still meet at the same place.
#[tokio::test]
async fn both_ends_meet_with_the_environment_ai_clients_pass() {
  let identifier = Identifier::new("Environment");
  let mut command = Command::new(env!("CARGO_BIN_EXE_hardviz-mcp-trial"));
  command
    .args(["serve", &identifier.0])
    .env_clear()
    .stdin(Stdio::null());
  for name in [
    "HOME",
    "LOGNAME",
    "PATH",
    "SHELL",
    "TERM",
    "USER",
    "SystemRoot",
  ] {
    if let Some(value) = std::env::var_os(name) {
      command.env(name, value);
    }
  }
  let _application = Process(command.spawn().unwrap());

  let client = Client::new(identifier.address());
  eventually(async || client.inventory().await.is_ok()).await;
}
