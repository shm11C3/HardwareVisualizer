//! What other programs of this user can read, while External Access is on (ADR 0039).
//! Off means no endpoint, no subscription and no stored snapshot.

mod answers;
mod archive;

use std::{
  io,
  sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
  },
};

use chrono::{DateTime, Utc};
use hardviz_core::{
  collector::HistoryStore, event_bus::EventBus, utils::sync::lock_unpoisoned,
};
use hardviz_mcp::{
  Address, Endpoint,
  query::{
    Capabilities, CoolingInsight, Current, CurrentQuery, History, HistoryQuery,
    Inventory, Name, ProcessUsage, ProcessUsageQuery, QueryError, QueryService,
    WorkloadPeriods, WorkloadPeriodsQuery,
  },
};
use tokio::{
  runtime::Handle,
  sync::{broadcast::error::RecvError, watch},
  task::JoinHandle,
};

use self::archive::Archive;
use super::machine;
use crate::saved::{folders::IDENTIFIER, settings::Values};

/// The app is its own MCP server with `--mcp`, but an update cannot end those
/// processes yet and Settings does not say how to set up an AI client. Until then
/// only a build for development offers the switch and honours it.
const IS_AVAILABLE: bool = cfg!(any(test, debug_assertions));

/// Only in memory.
#[derive(Debug, Clone, PartialEq)]
pub struct LastQuery {
  pub at: DateTime<Utc>,
  /// The name the program gave itself.
  pub client: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Status {
  pub has_failed: bool,
  pub last_query: Option<LastQuery>,
}

pub struct ExternalAccess {
  is_offered: bool,
  /// What the settings said last.
  wanted: AtomicBool,
  is_on: watch::Sender<bool>,
  status: watch::Sender<Status>,
  archive: Arc<Archive>,
  task: Mutex<Option<JoinHandle<()>>>,
}

impl ExternalAccess {
  /// Opens nothing.
  pub fn demo() -> Self {
    Self {
      is_offered: IS_AVAILABLE,
      wanted: AtomicBool::default(),
      is_on: watch::Sender::default(),
      status: watch::Sender::default(),
      archive: Arc::default(),
      task: Mutex::default(),
    }
  }

  /// `owns_identifier` is `false` for an app on somebody's copy of the data. Programs
  /// that ask reach the usual one. `has_archive` is `false` when the history could
  /// not be opened.
  pub fn start(
    owns_identifier: bool,
    has_archive: bool,
    values: &Values,
    history: Arc<HistoryStore>,
    bus: EventBus,
    runtime: &Handle,
  ) -> Self {
    let access = Self {
      is_offered: IS_AVAILABLE && owns_identifier,
      archive: Arc::new(Archive::new(has_archive)),
      ..Self::demo()
    };
    if access.is_offered {
      access.run(IDENTIFIER, history, bus, runtime);
      access.follow(values);
    }
    access
  }

  fn run(
    &self,
    identifier: &'static str,
    history: Arc<HistoryStore>,
    bus: EventBus,
    runtime: &Handle,
  ) {
    let task = runtime.spawn(run(
      identifier,
      self.is_on.subscribe(),
      self.status.clone(),
      Arc::clone(&self.archive),
      history,
      bus,
    ));
    *lock_unpoisoned(&self.task) = Some(task);
  }

  pub fn is_offered(&self) -> bool {
    self.is_offered
  }

  pub fn is_on(&self) -> bool {
    *self.is_on.borrow()
  }

  /// Does nothing when the settings say the same as before, so that they cannot
  /// undo what [`Self::set`] did while they could not be saved.
  pub fn follow(&self, values: &Values) {
    self.archive.follow(values.core.hardware_archive.enabled);
    let wanted = values.external_access.is_on();
    if self.wanted.swap(wanted, Ordering::Relaxed) != wanted {
      self.set(wanted);
    }
  }

  pub fn set(&self, is_on: bool) {
    let is_on = is_on && self.is_offered;
    self
      .is_on
      .send_if_modified(|current| std::mem::replace(current, is_on) != is_on);
  }

  pub fn status(&self) -> watch::Receiver<Status> {
    self.status.subscribe()
  }

  #[cfg(test)]
  pub fn stage(&self, status: Status) {
    self.status.send_replace(status);
  }

  /// Ends the queries under way as well.
  pub async fn stop(&self) {
    let task = lock_unpoisoned(&self.task).take();
    if let Some(task) = task {
      task.abort();
      let _ = task.await;
    }
  }
}

async fn run(
  identifier: &'static str,
  mut is_on: watch::Receiver<bool>,
  status: watch::Sender<Status>,
  archive: Arc<Archive>,
  history: Arc<HistoryStore>,
  bus: EventBus,
) {
  // The short ids of the GPUs stay the same until the app restarts.
  let gpu_ids = Arc::default();
  while is_on.wait_for(|is_on| *is_on).await.is_ok() {
    status.send_modify(|status| status.has_failed = false);
    let service = Service {
      history: Arc::clone(&history),
      latest: Mutex::default(),
      latest_process_gpu: Mutex::default(),
      gpu_ids: Arc::clone(&gpu_ids),
      parts: tokio::sync::Mutex::default(),
      archive: Arc::clone(&archive),
      status: status.clone(),
    };
    let failure = tokio::select! {
      biased;
      () = turned_off(&mut is_on) => None,
      error = serve(identifier, service, &bus) => Some(error),
    };
    if let Some(error) = failure {
      tracing::error!(%error, "External Access ended");
      status.send_modify(|status| status.has_failed = true);
      turned_off(&mut is_on).await;
    }
    if is_on.has_changed().is_err() {
      return;
    }
  }
}

async fn turned_off(is_on: &mut watch::Receiver<bool>) {
  let _ = is_on.wait_for(|is_on| !*is_on).await;
}

/// Returns only when it fails.
async fn serve(identifier: &str, service: Service, bus: &EventBus) -> io::Error {
  let mut snapshots = bus.subscribe();
  let service = Arc::new(service);
  let keep_latest = async {
    loop {
      match snapshots.recv().await {
        Ok(snapshot) => service.keep(answers::Latest::new(snapshot)),
        Err(RecvError::Lagged(_)) => {}
        // The collector has stopped, and the last snapshot only gets older.
        Err(RecvError::Closed) => std::future::pending().await,
      }
    }
  };
  let answer = async {
    let endpoint = Endpoint::open(&Address::new(identifier)?).await?;
    io::Result::Ok(endpoint.serve(Arc::clone(&service)).await)
  };
  tokio::select! {
    () = keep_latest => unreachable!("it has no end"),
    end = answer => end.unwrap_or_else(|error| error),
  }
}

/// Reads what the app already has. A query starts no collector, and nothing here
/// asks for administrator rights.
struct Service {
  history: Arc<HistoryStore>,
  latest: Mutex<Option<answers::Latest>>,
  /// The last one that has the GPU use of programs. Most have not.
  latest_process_gpu: Mutex<Option<answers::Latest>>,
  gpu_ids: Arc<Mutex<Vec<String>>>,
  /// Held while they are read, so that a second query waits for the first.
  parts: tokio::sync::Mutex<answers::Parts>,
  archive: Arc<Archive>,
  status: watch::Sender<Status>,
}

impl Service {
  fn keep(&self, latest: answers::Latest) {
    if latest.snapshot.process_gpu_collected_seconds > 0. {
      *lock_unpoisoned(&self.latest_process_gpu) = Some(latest.clone());
    }
    *lock_unpoisoned(&self.latest) = Some(latest);
  }

  /// The collector may hold its lock for seconds under load.
  async fn ask_collector<T: Send + 'static>(
    &self,
    ask: impl FnOnce(&HistoryStore) -> T + Send + 'static,
  ) -> Result<T, QueryError> {
    let history = Arc::clone(&self.history);
    let answer = machine::blocking(move || Ok(ask(&history))).await;
    answer.map_err(|error| {
      tracing::error!(%error, "the collector could not be asked");
      QueryError::Internal
    })
  }

  fn latest(&self) -> Result<answers::Latest, QueryError> {
    lock_unpoisoned(&self.latest)
      .clone()
      .ok_or(QueryError::NotReady)
  }
}

impl QueryService for Service {
  fn asked_by(&self, client: Option<&Name>) {
    let query = LastQuery {
      at: crate::clock::now(),
      client: client.map(|name| name.as_str().trim().to_owned()),
    };
    self.status.send_modify(|status| {
      status.last_query = Some(LastQuery {
        client: query.client.filter(|name| !name.is_empty()),
        ..query
      });
    });
  }

  async fn capabilities(&self) -> Result<Capabilities, QueryError> {
    let latest = self.latest()?;
    let history = self.archive.capability().await;
    Ok(answers::capabilities(&latest.snapshot, history))
  }

  async fn inventory(&self) -> Result<Inventory, QueryError> {
    let mut parts = self.parts.lock().await;
    let parts = &mut *parts;
    // Only what has not answered yet is read again.
    let (cpu, memory, gpus, board) = tokio::join!(
      read_once(&mut parts.cpu, machine::cpu(Arc::clone(&self.history))),
      read_once(&mut parts.memory, machine::memory()),
      read_once(&mut parts.gpus, machine::gpus()),
      read_once(&mut parts.motherboard, machine::motherboard()),
    );
    for error in [cpu, memory, gpus, board].into_iter().flatten() {
      tracing::warn!(%error, "a part of this PC is missing in an answer");
    }
    // The free space changes.
    let volumes = machine::storage()
      .await
      .inspect_err(|error| tracing::warn!(%error, "the drives are missing in an answer"));
    Ok(answers::inventory(parts, volumes.ok().as_deref()))
  }

  async fn current(&self, query: CurrentQuery) -> Result<Current, QueryError> {
    let latest = self.latest()?;
    let gpu_ids = &mut lock_unpoisoned(&self.gpu_ids);
    Ok(answers::current(&latest, &query, gpu_ids))
  }

  async fn metric_history(&self, query: HistoryQuery) -> Result<History, QueryError> {
    self.archive.history(&query, crate::clock::now()).await
  }

  async fn process_usage(
    &self,
    query: ProcessUsageQuery,
  ) -> Result<ProcessUsage, QueryError> {
    if let Some(range) = query.range() {
      let now = crate::clock::now();
      return self.archive.process_usage(&query, range, now).await;
    }
    let processes = self.ask_collector(|history| history.process_list()).await?;
    let latest = self.latest()?;
    let gpu = lock_unpoisoned(&self.latest_process_gpu).clone();
    let gpu = gpu.filter(|_| self.archive.is_recording());
    let answer = answers::process_usage(&latest, gpu.as_ref(), processes, &query);
    Ok(answer)
  }

  async fn workload_periods(
    &self,
    query: WorkloadPeriodsQuery,
  ) -> Result<WorkloadPeriods, QueryError> {
    let processors = self
      .ask_collector(|history| history.logical_processor_count())
      .await?;
    let now = crate::clock::now();
    self.archive.workload_periods(&query, processors, now).await
  }

  async fn cooling_insight(&self) -> Result<CoolingInsight, QueryError> {
    self.archive.cooling_insight().await
  }
}

async fn read_once<T>(
  part: &mut Option<T>,
  read: impl Future<Output = Result<T, String>>,
) -> Option<String> {
  if part.is_some() {
    return None;
  }
  match read.await {
    Ok(read) => {
      *part = Some(read);
      None
    }
    Err(error) => Some(error),
  }
}

#[cfg(test)]
mod tests {
  use std::time::Duration;

  use hardviz_core::models::MetricsSnapshot;
  use hardviz_mcp::{Client, query::Metric};
  use tokio::time::{sleep, timeout};

  use super::{answers::tests::snapshot, *};
  use crate::saved::settings::ExternalAccessSettings;

  /// The endpoint belongs to the whole user, so each test has its own. Dropped last,
  /// it removes the folder that the endpoint leaves.
  struct Identifier(&'static str);

  impl Identifier {
    fn new(test: &str) -> Self {
      let name = format!("HardvizTest{}{test}", std::process::id());
      Self(Box::leak(name.into_boxed_str()))
    }

    fn client(&self) -> Client {
      Client::new(Address::new(self.0).unwrap())
    }
  }

  impl Drop for Identifier {
    fn drop(&mut self) {
      let remove = |parent: std::path::PathBuf| {
        let _ = std::fs::remove_dir_all(parent.join(self.0));
      };
      let home = std::env::home_dir().unwrap();
      remove(home.join(".config"));
      remove(home.join("Library/Application Support"));
      #[cfg(target_os = "linux")]
      if let Ok(process) = std::fs::metadata("/proc/self") {
        let user = std::os::unix::fs::MetadataExt::uid(&process);
        remove(format!("/run/user/{user}").into());
      }
    }
  }

  fn started(identifier: &Identifier, bus: &EventBus) -> ExternalAccess {
    let access = ExternalAccess::demo();
    let history = Arc::new(HistoryStore::new());
    access.run(identifier.0, history, bus.clone(), &Handle::current());
    access
  }

  /// Asks until the answer is the expected one.
  async fn until(
    client: &Client,
    expected: impl Fn(&Result<Current, QueryError>) -> bool,
  ) {
    let asking = async {
      while !expected(&client.current(CurrentQuery::default()).await) {
        sleep(Duration::from_millis(10)).await;
      }
    };
    timeout(Duration::from_secs(10), asking).await.unwrap();
  }

  async fn until_listening(client: &Client) {
    until(client, |answer| *answer == Err(QueryError::NotReady)).await;
  }

  fn publish(bus: &EventBus, cpu_usage: f32) {
    bus.publish(MetricsSnapshot {
      cpu_usage,
      ..snapshot()
    });
  }

  #[tokio::test]
  async fn only_while_it_is_on_there_is_an_endpoint_and_a_snapshot() {
    let identifier = Identifier::new("Switch");
    let bus = EventBus::new();
    let access = started(&identifier, &bus);
    let client = identifier.client();
    for _ in 0..2 {
      until(&client, |answer| *answer == Err(QueryError::AppUnavailable)).await;
      assert_eq!(bus.subscriber_count(), 0);
      publish(&bus, 1.);

      access.set(true);
      // Nothing is left from before.
      until_listening(&client).await;
      assert_eq!(bus.subscriber_count(), 1);
      publish(&bus, 12.5);
      until(&client, Result::is_ok).await;
      access.set(false);
    }
    until(&client, |answer| *answer == Err(QueryError::AppUnavailable)).await;
    access.set(true);
    until_listening(&client).await;
    access.stop().await;
    let after = client.current(CurrentQuery::default()).await;
    assert_eq!(after, Err(QueryError::AppUnavailable));
  }

  #[tokio::test]
  async fn the_last_query_is_known_with_the_name_of_who_asked() {
    let identifier = Identifier::new("Asked");
    let bus = EventBus::new();
    let access = started(&identifier, &bus);
    let client = identifier.client();
    access.set(true);
    until_listening(&client).await;
    let status = access.status();
    let asked_by = || status.borrow().last_query.clone().unwrap().client;
    assert_eq!(asked_by(), None);

    client.asked_by(Some(&Name::new("Some client")));
    let query = CurrentQuery {
      metrics: Some(vec![Metric::CpuUsage]),
    };
    let _ = client.current(query).await;
    assert_eq!(asked_by().as_deref(), Some("Some client"));
  }

  #[tokio::test]
  async fn a_second_app_fails_until_it_is_switched_on_again() {
    let identifier = Identifier::new("Twice");
    let bus = EventBus::new();
    let first = started(&identifier, &bus);
    first.set(true);
    until_listening(&identifier.client()).await;

    let second = started(&identifier, &bus);
    second.set(true);
    let mut status = second.status();
    let failed = status.wait_for(|status| status.has_failed);
    timeout(Duration::from_secs(10), failed)
      .await
      .unwrap()
      .unwrap();

    first.stop().await;
    second.set(false);
    sleep(Duration::from_millis(50)).await;
    second.set(true);
    until_listening(&identifier.client()).await;
    assert!(!second.status().borrow().has_failed);
  }

  fn saved(is_on: bool) -> Values {
    let mut values = Values::default();
    if is_on {
      values.external_access = ExternalAccessSettings::confirmed();
    }
    values
  }

  /// A file that cannot be written still says that it is on.
  #[test]
  fn what_the_user_turned_off_stays_off_when_that_cannot_be_saved() {
    let access = ExternalAccess::demo();
    access.follow(&saved(true));
    assert!(access.is_on());
    access.set(false);
    access.follow(&saved(true));
    assert!(!access.is_on());
  }

  #[test]
  fn an_app_on_a_copy_of_the_data_offers_nothing() {
    let access = ExternalAccess {
      is_offered: false,
      ..ExternalAccess::demo()
    };
    access.follow(&saved(true));
    assert!(!access.is_on());
  }
}
