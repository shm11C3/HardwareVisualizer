use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::OsString;
use std::io::Read;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use sysinfo::{Pid, Process, ProcessesToUpdate, System};

use crate::config::{STABILITY_WINDOW_SAMPLES, Timing};
use crate::main_window;

const BYTES_PER_MIB: f64 = 1024.0 * 1024.0;
const GROWTH_WINDOW_SAMPLES: usize = 5;
const STABILITY_MAX_MEDIAN_SHIFT_MB: f64 = 5.0;
const STDERR_BUFFER_LIMIT_BYTES: usize = 64 * 1024;
const STDERR_READ_CHUNK_BYTES: usize = 8 * 1024;
#[cfg(target_os = "windows")]
const BACKGROUND_TRANSITION_TIMEOUT_SECONDS: u64 = 15;
const WEBVIEW_PROCESS_MARKERS: &[&str] = &[
  "msedgewebview2",
  "webkitwebprocess",
  "webkitwebproces",
  "webkitnetworkprocess",
  "webkitnetwork",
  "webkitnetworkp",
  "webkitgpu",
  "com.apple.webkit.webcontent",
  "com.apple.webkit.networking",
  "com.apple.webkit.gpu",
];

/// What the app is doing while a phase is measured.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
  /// The main window is open, as right after a desktop launch.
  Desktop,
  /// The main window was closed to the tray and the app keeps monitoring.
  Background,
}

impl std::fmt::Display for Phase {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.write_str(match self {
      Phase::Desktop => "desktop",
      Phase::Background => "background",
    })
  }
}

/// Both phases of one launch, measured in sequence on the same process.
#[derive(Debug)]
pub struct MonitorRun {
  pub desktop: MonitorResult,
  /// `None` where the monitor cannot close the main window (non-Windows).
  pub background: Option<MonitorResult>,
}

#[derive(Debug)]
pub struct ProcessMetrics {
  pub cpu_usage: f32,
  pub memory_rss_mb: f64,
  pub parent_memory_rss_mb: f64,
  pub webview_memory_rss_mb: f64,
  pub other_process_memory_rss_mb: f64,
  pub process_count: usize,
  pub webview_process_count: usize,
}

#[derive(Debug)]
pub struct MemoryStats {
  pub avg_mb: f64,
  pub max_mb: f64,
  pub p95_mb: f64,
  pub growth_mb: f64,
}

#[derive(Debug)]
pub struct MonitorResult {
  pub samples: Vec<ProcessMetrics>,
  pub avg_cpu: f32,
  pub max_cpu: f32,
  pub p95_cpu: f32,
  pub avg_memory_mb: f64,
  pub max_memory_mb: f64,
  pub p95_memory_mb: f64,
  pub memory_growth_mb: f64,
  pub parent_memory: MemoryStats,
  pub webview_memory: MemoryStats,
  pub other_process_memory: MemoryStats,
  pub max_process_count: usize,
  pub max_webview_process_count: usize,
  pub duration_seconds: u64,
  pub warmup_seconds: u64,
}

#[derive(Debug)]
struct ProcessTracker {
  root_pid: Pid,
  #[cfg(any(target_os = "windows", target_os = "macos"))]
  preexisting_webview_pids: HashSet<Pid>,
  #[cfg(any(target_os = "windows", target_os = "macos"))]
  app_identity: AppIdentity,
}

#[cfg(any(test, target_os = "windows", target_os = "macos"))]
#[derive(Debug)]
struct AppIdentity {
  tokens: Vec<String>,
}

#[derive(Debug, Clone)]
struct ProcessSnapshot {
  parent: Option<Pid>,
  /// Seconds since the Unix epoch. Windows reuses PIDs, so a parent PID alone
  /// can point at an unrelated process that took over a dead parent's PID.
  start_time: u64,
  name: String,
  memory_bytes: u64,
  cpu_usage: f32,
  search_text: String,
}

#[derive(Debug, Default, PartialEq)]
struct ProcessMemoryBreakdown {
  parent_memory_bytes: u64,
  webview_memory_bytes: u64,
  other_process_memory_bytes: u64,
  process_count: usize,
  webview_process_count: usize,
}

#[derive(Debug)]
struct StabilitySample {
  process_ids: HashSet<Pid>,
  parent_memory_rss_mb: f64,
  webview_memory_rss_mb: f64,
  other_process_memory_rss_mb: f64,
}

/// RAII guard that ensures the child process is terminated on drop.
struct ProcessGuard {
  child: Child,
  stderr_buffer: StderrBuffer,
  stderr_reader: Option<JoinHandle<()>>,
}

#[derive(Clone, Debug)]
struct StderrBuffer {
  inner: Arc<Mutex<Vec<u8>>>,
  limit_bytes: usize,
}

impl StderrBuffer {
  fn new(limit_bytes: usize) -> Self {
    Self {
      inner: Arc::new(Mutex::new(Vec::new())),
      limit_bytes,
    }
  }

  fn append(&self, bytes: &[u8]) {
    if bytes.is_empty() || self.limit_bytes == 0 {
      return;
    }

    let mut buffer = self
      .inner
      .lock()
      .unwrap_or_else(|poisoned| poisoned.into_inner());

    if bytes.len() >= self.limit_bytes {
      buffer.clear();
      buffer.extend_from_slice(&bytes[bytes.len() - self.limit_bytes..]);
      return;
    }

    let overflow = buffer
      .len()
      .saturating_add(bytes.len())
      .saturating_sub(self.limit_bytes);
    if overflow > 0 {
      buffer.drain(..overflow);
    }
    buffer.extend_from_slice(bytes);
  }

  fn to_string_lossy(&self) -> Option<String> {
    let buffer = self
      .inner
      .lock()
      .unwrap_or_else(|poisoned| poisoned.into_inner());

    if buffer.is_empty() {
      None
    } else {
      Some(String::from_utf8_lossy(&buffer).into_owned())
    }
  }
}

impl ProcessGuard {
  fn new(mut child: Child) -> Self {
    let stderr_buffer = StderrBuffer::new(STDERR_BUFFER_LIMIT_BYTES);
    let stderr_reader = child
      .stderr
      .take()
      .map(|stderr| spawn_stderr_reader(stderr, stderr_buffer.clone()));

    Self {
      child,
      stderr_buffer,
      stderr_reader,
    }
  }
}

impl Drop for ProcessGuard {
  fn drop(&mut self) {
    eprintln!("Terminating process...");
    let _ = self.child.kill();
    let _ = self.child.wait();

    if let Some(reader) = self.stderr_reader.take() {
      let _ = reader.join();
    }
  }
}

pub fn run_monitor(
  binary_path: &Path,
  arguments: &[OsString],
  timing: &Timing,
) -> Result<MonitorRun, Box<dyn std::error::Error>> {
  let preexisting_webview_pids = collect_preexisting_webview_pids()?;

  let guard = launch_process(binary_path, arguments)?;
  let pid = Pid::from_u32(guard.child.id());
  let mut session = Session {
    guard,
    tracker: ProcessTracker::new(pid, binary_path, preexisting_webview_pids),
    system: System::new()?,
    num_cpus: thread::available_parallelism()
      .map(|n| n.get() as f32)
      .unwrap_or(1.0),
    binary_path,
  };

  // Initial refresh to establish CPU baselines and discover helper processes.
  session.refresh();

  let desktop = measure_desktop(&mut session, timing)?;
  let background = measure_background(&mut session, timing)?;

  // ProcessGuard::drop will terminate the process
  drop(session);

  Ok(MonitorRun {
    desktop,
    background,
  })
}

fn measure_desktop(
  session: &mut Session<'_>,
  timing: &Timing,
) -> Result<MonitorResult, Box<dyn std::error::Error>> {
  let phase = Phase::Desktop;
  eprintln!(
    "[{phase}] Warming up for at least {} seconds...",
    timing.warmup_seconds
  );

  // Keep the configured warmup as a minimum. Startup work can take longer on
  // shared runners, so measurement starts only after both the tracked helper
  // set and component RSS have remained stable for a rolling window.
  session.wait_minimum(phase, timing.warmup_seconds)?;

  let stabilization_seconds = session.stabilize(phase, timing)?;
  let samples = session.measure(phase, timing)?;

  Ok(compute_result(
    samples,
    timing.measurement_seconds,
    timing.warmup_seconds + stabilization_seconds,
  ))
}

#[cfg(target_os = "windows")]
fn measure_background(
  session: &mut Session<'_>,
  timing: &Timing,
) -> Result<Option<MonitorResult>, Box<dyn std::error::Error>> {
  let phase = Phase::Background;
  let pid = session.guard.child.id();
  eprintln!("[{phase}] Closing the main window to move the app to the background...");
  main_window::request_close(pid)?;

  let mut hidden = false;
  for _ in 0..BACKGROUND_TRANSITION_TIMEOUT_SECONDS {
    thread::sleep(Duration::from_secs(1));
    session.ensure_running(phase, "the close-to-background transition")?;
    if !main_window::has_visible_app_window(pid)? {
      hidden = true;
      break;
    }
  }
  if !hidden {
    return Err(format!(
      "The main window was still visible {BACKGROUND_TRANSITION_TIMEOUT_SECONDS} seconds after the close request"
    )
    .into());
  }

  // Hiding the window starts WebView suspension, and WebView2 releases its
  // memory only some time later. The stability window alone can pass before
  // that drop, so wait a minimum first, as the desktop phase does at launch.
  eprintln!(
    "[{phase}] Waiting at least {} seconds after the window hid...",
    timing.background_warmup_seconds
  );
  session.wait_minimum(phase, timing.background_warmup_seconds)?;
  let stabilization_seconds = session.stabilize(phase, timing)?;
  let samples = session.measure(phase, timing)?;

  Ok(Some(compute_result(
    samples,
    timing.measurement_seconds,
    timing.background_warmup_seconds + stabilization_seconds,
  )))
}

#[cfg(not(target_os = "windows"))]
fn measure_background(
  _session: &mut Session<'_>,
  _timing: &Timing,
) -> Result<Option<MonitorResult>, Box<dyn std::error::Error>> {
  eprintln!(
    "[{}] Skipped: closing the main window is implemented on Windows only.",
    Phase::Background
  );
  Ok(None)
}

/// The launched app and the sampling state shared by every phase.
struct Session<'a> {
  guard: ProcessGuard,
  tracker: ProcessTracker,
  system: System,
  num_cpus: f32,
  binary_path: &'a Path,
}

impl Session<'_> {
  fn refresh(&mut self) {
    self.system.refresh_processes(ProcessesToUpdate::All, true);
  }

  fn wait_minimum(
    &mut self,
    phase: Phase,
    seconds: u64,
  ) -> Result<(), Box<dyn std::error::Error>> {
    for _ in 0..seconds {
      thread::sleep(Duration::from_secs(1));
      self.ensure_running(phase, "warmup")?;
      self.refresh();
    }
    Ok(())
  }

  fn ensure_running(
    &mut self,
    phase: Phase,
    step: &str,
  ) -> Result<(), Box<dyn std::error::Error>> {
    if self.guard.child.try_wait()?.is_some() {
      return Err(format_exit_error(
        &mut self.guard,
        &format!("{phase} {step}"),
        self.binary_path,
      ));
    }
    Ok(())
  }

  /// Samples once per second until the helper set and component RSS stay
  /// stable for a full window. Returns the seconds it took.
  fn stabilize(
    &mut self,
    phase: Phase,
    timing: &Timing,
  ) -> Result<u64, Box<dyn std::error::Error>> {
    eprintln!(
      "[{phase}] Waiting up to {} seconds for process memory and helpers to stabilize...",
      timing.stabilization_timeout_seconds
    );

    let mut stability_samples = VecDeque::with_capacity(STABILITY_WINDOW_SAMPLES);

    for elapsed in 1..=timing.stabilization_timeout_seconds {
      thread::sleep(Duration::from_secs(1));
      self.ensure_running(phase, "stabilization")?;
      self.refresh();

      let Some((metrics, process_ids)) = self
        .tracker
        .sample_with_process_ids(&self.system, self.num_cpus)
      else {
        self.ensure_running(phase, "stabilization")?;
        return Err(format!("Process disappeared during {phase} stabilization").into());
      };

      if stability_samples.len() == STABILITY_WINDOW_SAMPLES {
        stability_samples.pop_front();
      }
      stability_samples.push_back(StabilitySample::new(metrics, process_ids));

      if process_tree_is_stable(&stability_samples) {
        eprintln!(
          "[{phase}] Process tree stabilized after {elapsed} seconds ({STABILITY_WINDOW_SAMPLES} consecutive samples)."
        );
        for line in self.tracker.describe_other_processes(&self.system) {
          eprintln!("[{phase}] Other tracked process: {line}");
        }
        return Ok(elapsed);
      }
    }

    Err(
      format!(
        "Process tree did not stabilize within {} seconds in the {phase} phase",
        timing.stabilization_timeout_seconds
      )
      .into(),
    )
  }

  fn measure(
    &mut self,
    phase: Phase,
    timing: &Timing,
  ) -> Result<Vec<ProcessMetrics>, Box<dyn std::error::Error>> {
    eprintln!(
      "[{phase}] Measuring for {} seconds (interval: {}ms)...",
      timing.measurement_seconds, timing.sample_interval_ms
    );

    let interval = Duration::from_millis(timing.sample_interval_ms);
    let total_samples = (timing.measurement_seconds * 1000) / timing.sample_interval_ms;
    let mut samples = Vec::with_capacity(total_samples as usize);

    for _ in 0..total_samples {
      thread::sleep(interval);
      self.ensure_running(phase, "measurement")?;
      self.refresh();

      let Some(sample) = self.tracker.sample(&self.system, self.num_cpus) else {
        self.ensure_running(phase, "measurement")?;
        return Err(format!("Process disappeared during {phase} measurement").into());
      };
      samples.push(sample);
    }

    if samples.is_empty() {
      return Err(format!("No samples collected in the {phase} phase").into());
    }

    Ok(samples)
  }
}

impl StabilitySample {
  fn new(metrics: ProcessMetrics, process_ids: HashSet<Pid>) -> Self {
    Self {
      process_ids,
      parent_memory_rss_mb: metrics.parent_memory_rss_mb,
      webview_memory_rss_mb: metrics.webview_memory_rss_mb,
      other_process_memory_rss_mb: metrics.other_process_memory_rss_mb,
    }
  }
}

fn process_tree_is_stable(samples: &VecDeque<StabilitySample>) -> bool {
  if samples.len() < STABILITY_WINDOW_SAMPLES {
    return false;
  }

  let Some(first) = samples.front() else {
    return false;
  };

  if samples
    .iter()
    .any(|sample| sample.process_ids != first.process_ids)
  {
    return false;
  }

  memory_component_is_stable(samples.iter().map(|sample| sample.parent_memory_rss_mb))
    && memory_component_is_stable(
      samples.iter().map(|sample| sample.webview_memory_rss_mb),
    )
    && memory_component_is_stable(
      samples
        .iter()
        .map(|sample| sample.other_process_memory_rss_mb),
    )
}

fn memory_component_is_stable(values: impl Iterator<Item = f64>) -> bool {
  let values = values.collect::<Vec<_>>();
  let midpoint = values.len() / 2;
  if midpoint == 0 {
    return false;
  }

  let first_median = percentile_f64(&values[..midpoint], 50.0);
  let last_median = percentile_f64(&values[midpoint..], 50.0);

  (last_median - first_median).abs() <= STABILITY_MAX_MEDIAN_SHIFT_MB
}

impl ProcessTracker {
  fn new(
    root_pid: Pid,
    binary_path: &Path,
    preexisting_webview_pids: HashSet<Pid>,
  ) -> Self {
    #[cfg(target_os = "macos")]
    {
      Self {
        root_pid,
        preexisting_webview_pids,
        app_identity: AppIdentity::from_binary_path(binary_path),
      }
    }

    #[cfg(target_os = "windows")]
    {
      Self {
        root_pid,
        preexisting_webview_pids,
        app_identity: AppIdentity::from_binary_path(binary_path),
      }
    }

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
      let _ = binary_path;
      let _ = preexisting_webview_pids;
      Self { root_pid }
    }
  }

  fn sample(&self, system: &System, num_cpus: f32) -> Option<ProcessMetrics> {
    self
      .sample_with_process_ids(system, num_cpus)
      .map(|(metrics, _)| metrics)
  }

  fn sample_with_process_ids(
    &self,
    system: &System,
    num_cpus: f32,
  ) -> Option<(ProcessMetrics, HashSet<Pid>)> {
    let processes = snapshot_processes(system);
    self.sample_with_process_ids_from_snapshots(&processes, num_cpus)
  }

  /// One line per tracked process that is neither the app nor a WebView, so
  /// a log shows what the `other` memory bucket holds.
  fn describe_other_processes(&self, system: &System) -> Vec<String> {
    self.describe_other_processes_from_snapshots(&snapshot_processes(system))
  }

  fn describe_other_processes_from_snapshots(
    &self,
    processes: &HashMap<Pid, ProcessSnapshot>,
  ) -> Vec<String> {
    let mut others: Vec<(Pid, &ProcessSnapshot)> = self
      .tracked_pids_from_snapshots(processes)
      .into_iter()
      .filter(|pid| *pid != self.root_pid)
      .filter_map(|pid| processes.get(&pid).map(|process| (pid, process)))
      .filter(|(_, process)| !is_webview_process_text(&process.search_text))
      .collect();
    others.sort_by_key(|(pid, _)| *pid);

    others
      .into_iter()
      .map(|(pid, process)| {
        let parent = process
          .parent
          .map_or_else(|| "none".to_string(), |parent| parent.to_string());
        format!(
          "{} (pid {pid}, parent {parent}, {:.1} MB)",
          process.name,
          bytes_to_mib(process.memory_bytes)
        )
      })
      .collect()
  }

  #[cfg(test)]
  fn sample_from_snapshots(
    &self,
    processes: &HashMap<Pid, ProcessSnapshot>,
    num_cpus: f32,
  ) -> Option<ProcessMetrics> {
    self
      .sample_with_process_ids_from_snapshots(processes, num_cpus)
      .map(|(metrics, _)| metrics)
  }

  fn sample_with_process_ids_from_snapshots(
    &self,
    processes: &HashMap<Pid, ProcessSnapshot>,
    num_cpus: f32,
  ) -> Option<(ProcessMetrics, HashSet<Pid>)> {
    let root_process = processes.get(&self.root_pid)?;
    let tracked_pids = self.tracked_pids_from_snapshots(processes);
    let breakdown = process_memory_breakdown(&tracked_pids, self.root_pid, processes);
    let total_memory_bytes = breakdown.parent_memory_bytes
      + breakdown.webview_memory_bytes
      + breakdown.other_process_memory_bytes;

    let metrics = ProcessMetrics {
      // Keep CPU semantics scoped to the launched process; issue #1579 changes
      // the RSS accounting that feeds memory thresholds.
      cpu_usage: root_process.cpu_usage / num_cpus,
      memory_rss_mb: bytes_to_mib(total_memory_bytes),
      parent_memory_rss_mb: bytes_to_mib(breakdown.parent_memory_bytes),
      webview_memory_rss_mb: bytes_to_mib(breakdown.webview_memory_bytes),
      other_process_memory_rss_mb: bytes_to_mib(breakdown.other_process_memory_bytes),
      process_count: breakdown.process_count,
      webview_process_count: breakdown.webview_process_count,
    };

    Some((metrics, tracked_pids))
  }

  fn tracked_pids_from_snapshots(
    &self,
    processes: &HashMap<Pid, ProcessSnapshot>,
  ) -> HashSet<Pid> {
    let mut pids = HashSet::from([self.root_pid]);

    for pid in processes.keys().copied() {
      if pid != self.root_pid && is_descendant_snapshot(processes, pid, self.root_pid) {
        pids.insert(pid);
      }
    }

    #[cfg(target_os = "macos")]
    for (pid, process) in processes {
      if !pids.contains(pid) && self.is_associated_macos_webview(*pid, process) {
        pids.insert(*pid);
      }
    }

    #[cfg(target_os = "windows")]
    for (pid, process) in processes {
      if !pids.contains(pid) && self.is_associated_windows_webview(*pid, process) {
        pids.insert(*pid);
      }
    }

    pids
  }

  #[cfg(target_os = "macos")]
  fn is_associated_macos_webview(&self, pid: Pid, process: &ProcessSnapshot) -> bool {
    is_associated_macos_webview_snapshot(
      &self.preexisting_webview_pids,
      Some(&self.app_identity),
      pid,
      process,
    )
  }

  #[cfg(target_os = "windows")]
  fn is_associated_windows_webview(&self, pid: Pid, process: &ProcessSnapshot) -> bool {
    is_associated_webview_snapshot(
      &self.preexisting_webview_pids,
      Some(&self.app_identity),
      pid,
      process,
    )
  }
}

#[cfg(any(test, target_os = "windows", target_os = "macos"))]
impl AppIdentity {
  fn from_binary_path(binary_path: &Path) -> Self {
    let mut tokens = Vec::new();

    if let Some(stem) = binary_path.file_stem().and_then(|s| s.to_str()) {
      push_identity_token(&mut tokens, stem);
    }

    for component in binary_path.components() {
      let Some(component) = component.as_os_str().to_str() else {
        continue;
      };

      if let Some(bundle_name) = component.strip_suffix(".app") {
        push_identity_token(&mut tokens, bundle_name);
      }
    }

    Self { tokens }
  }

  fn matches_text(&self, text: &str) -> bool {
    let compact_text = compact_token(text);

    self
      .tokens
      .iter()
      .any(|token| text.contains(token) || compact_text.contains(token))
  }
}

#[cfg(any(test, target_os = "windows", target_os = "macos"))]
fn push_identity_token(tokens: &mut Vec<String>, token: &str) {
  let normalized = token.to_ascii_lowercase();
  if !normalized.is_empty() && !tokens.contains(&normalized) {
    tokens.push(normalized);
  }

  let compact = compact_token(token);
  if !compact.is_empty() && !tokens.contains(&compact) {
    tokens.push(compact);
  }
}

#[cfg(any(test, target_os = "windows", target_os = "macos"))]
fn compact_token(token: &str) -> String {
  token
    .chars()
    .filter(|c| c.is_ascii_alphanumeric())
    .flat_map(char::to_lowercase)
    .collect()
}

fn launch_process(
  binary_path: &Path,
  arguments: &[OsString],
) -> Result<ProcessGuard, Box<dyn std::error::Error>> {
  let child = Command::new(binary_path)
    .args(arguments)
    .env(main_window::CLOSE_TO_BACKGROUND_ENV, "1")
    .stderr(Stdio::piped())
    .spawn()?;
  eprintln!("Launched process with PID: {}", child.id());
  Ok(ProcessGuard::new(child))
}

fn spawn_stderr_reader<R>(mut stderr: R, buffer: StderrBuffer) -> JoinHandle<()>
where
  R: Read + Send + 'static,
{
  thread::spawn(move || {
    let mut chunk = [0; STDERR_READ_CHUNK_BYTES];
    loop {
      match stderr.read(&mut chunk) {
        Ok(0) => break,
        Ok(bytes_read) => buffer.append(&chunk[..bytes_read]),
        Err(_) => break,
      }
    }
  })
}

fn format_exit_error(
  guard: &mut ProcessGuard,
  phase: &str,
  binary_path: &Path,
) -> Box<dyn std::error::Error> {
  let status = guard.child.try_wait().ok().flatten();
  let stderr = guard.stderr_buffer.to_string_lossy();

  format_exit_message(
    phase,
    status.as_ref().map(ToString::to_string).as_deref(),
    status.as_ref().is_some_and(|st| st.success()),
    stderr.as_deref(),
    binary_path,
  )
  .into()
}

fn format_exit_message(
  phase: &str,
  status: Option<&str>,
  exited_successfully: bool,
  stderr: Option<&str>,
  binary_path: &Path,
) -> String {
  let mut msg = format!("Process exited during {phase}");
  if let Some(st) = status {
    msg.push_str(&format!(" (exit status: {st})"));
  }
  if exited_successfully {
    msg.push_str(
      "\n\nHint: the target exited successfully before monitoring completed. \
       If HardwareVisualizer is already running, Tauri's single-instance \
       plugin can hand this launch off to the existing instance and exit the \
       measured process. Close existing `hardware-visualizer` processes and \
       rerun the perf test.",
    );
    msg.push_str(&format!("\nTarget: {}", binary_path.display()));
  }
  if let Some(err) = stderr {
    msg.push_str(&format!("\n--- process stderr ---\n{err}"));
  }
  msg
}

fn collect_preexisting_webview_pids() -> Result<HashSet<Pid>, sysinfo::Error> {
  #[cfg(any(target_os = "windows", target_os = "macos"))]
  {
    let mut system = System::new()?;
    system.refresh_processes(ProcessesToUpdate::All, true);
    Ok(collect_webview_pids(&system))
  }

  #[cfg(not(any(target_os = "windows", target_os = "macos")))]
  {
    Ok(HashSet::new())
  }
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
fn collect_webview_pids(system: &System) -> HashSet<Pid> {
  system
    .processes()
    .iter()
    .filter_map(|(pid, process)| {
      is_webview_process_text(&process_search_text(process)).then_some(*pid)
    })
    .collect()
}

fn snapshot_processes(system: &System) -> HashMap<Pid, ProcessSnapshot> {
  system
    .processes()
    .iter()
    .map(|(pid, process)| {
      (
        *pid,
        ProcessSnapshot {
          parent: process.parent(),
          start_time: process.start_time(),
          name: process.name().to_string_lossy().into_owned(),
          memory_bytes: process.memory(),
          cpu_usage: process.cpu_usage(),
          search_text: process_search_text(process),
        },
      )
    })
    .collect()
}

fn is_descendant_snapshot(
  processes: &HashMap<Pid, ProcessSnapshot>,
  pid: Pid,
  root_pid: Pid,
) -> bool {
  let mut current_pid = pid;
  let mut visited = HashSet::new();

  while let Some(process) = processes.get(&current_pid) {
    let Some(parent_pid) = process.parent else {
      return false;
    };

    // A child cannot start before its parent. When it did, the recorded
    // parent PID belonged to an earlier process that exited and Windows gave
    // the PID to this one, so the link is stale. sysinfo reports 0 when it
    // cannot open a process handle, so only compare known start times.
    if let Some(parent) = processes.get(&parent_pid)
      && process.start_time != 0
      && parent.start_time != 0
      && parent.start_time > process.start_time
    {
      return false;
    }

    if parent_pid == root_pid {
      return true;
    }

    if !visited.insert(parent_pid) {
      return false;
    }

    current_pid = parent_pid;
  }

  false
}

fn process_memory_breakdown(
  pids: &HashSet<Pid>,
  root_pid: Pid,
  processes: &HashMap<Pid, ProcessSnapshot>,
) -> ProcessMemoryBreakdown {
  let mut breakdown = ProcessMemoryBreakdown::default();

  for pid in pids {
    let Some(process) = processes.get(pid) else {
      continue;
    };

    breakdown.process_count += 1;

    if *pid == root_pid {
      breakdown.parent_memory_bytes += process.memory_bytes;
    } else if is_webview_process_text(&process.search_text) {
      breakdown.webview_memory_bytes += process.memory_bytes;
      breakdown.webview_process_count += 1;
    } else {
      breakdown.other_process_memory_bytes += process.memory_bytes;
    }
  }

  breakdown
}

fn is_webview_process_text(text: &str) -> bool {
  let text = text.to_ascii_lowercase();
  WEBVIEW_PROCESS_MARKERS
    .iter()
    .any(|marker| text.contains(marker))
}

#[cfg(any(test, target_os = "macos"))]
fn is_associated_macos_webview_snapshot(
  preexisting_webview_pids: &HashSet<Pid>,
  app_identity: Option<&AppIdentity>,
  pid: Pid,
  process: &ProcessSnapshot,
) -> bool {
  is_associated_webview_snapshot(preexisting_webview_pids, app_identity, pid, process)
}

#[cfg(any(test, target_os = "windows", target_os = "macos"))]
fn is_associated_webview_snapshot(
  preexisting_webview_pids: &HashSet<Pid>,
  app_identity: Option<&AppIdentity>,
  pid: Pid,
  process: &ProcessSnapshot,
) -> bool {
  if preexisting_webview_pids.contains(&pid)
    || !is_webview_process_text(&process.search_text)
  {
    return false;
  }

  app_identity.is_some_and(|identity| identity.matches_text(&process.search_text))
}

fn process_search_text(process: &Process) -> String {
  let mut parts = Vec::new();

  parts.push(process.name().to_string_lossy().into_owned());

  if let Some(exe) = process.exe() {
    parts.push(exe.to_string_lossy().into_owned());
  }

  parts.extend(
    process
      .cmd()
      .iter()
      .map(|arg| arg.to_string_lossy().into_owned()),
  );

  parts.join(" ").to_ascii_lowercase()
}

fn bytes_to_mib(bytes: u64) -> f64 {
  bytes as f64 / BYTES_PER_MIB
}

fn compute_result(
  samples: Vec<ProcessMetrics>,
  duration_seconds: u64,
  warmup_seconds: u64,
) -> MonitorResult {
  let n = samples.len() as f32;

  let avg_cpu = samples.iter().map(|s| s.cpu_usage).sum::<f32>() / n;
  let max_cpu = samples
    .iter()
    .map(|s| s.cpu_usage)
    .fold(f32::NEG_INFINITY, f32::max);
  let p95_cpu = percentile_f32(
    &samples.iter().map(|s| s.cpu_usage).collect::<Vec<_>>(),
    95.0,
  );

  let total_memory = memory_stats(&samples, |s| s.memory_rss_mb);
  let parent_memory = memory_stats(&samples, |s| s.parent_memory_rss_mb);
  let webview_memory = memory_stats(&samples, |s| s.webview_memory_rss_mb);
  let other_process_memory = memory_stats(&samples, |s| s.other_process_memory_rss_mb);
  let max_process_count = samples.iter().map(|s| s.process_count).max().unwrap_or(0);
  let max_webview_process_count = samples
    .iter()
    .map(|s| s.webview_process_count)
    .max()
    .unwrap_or(0);

  MonitorResult {
    samples,
    avg_cpu,
    max_cpu,
    p95_cpu,
    avg_memory_mb: total_memory.avg_mb,
    max_memory_mb: total_memory.max_mb,
    p95_memory_mb: total_memory.p95_mb,
    memory_growth_mb: total_memory.growth_mb,
    parent_memory,
    webview_memory,
    other_process_memory,
    max_process_count,
    max_webview_process_count,
    duration_seconds,
    warmup_seconds,
  }
}

fn memory_stats<F>(samples: &[ProcessMetrics], value: F) -> MemoryStats
where
  F: Fn(&ProcessMetrics) -> f64,
{
  if samples.is_empty() {
    return MemoryStats {
      avg_mb: 0.0,
      max_mb: 0.0,
      p95_mb: 0.0,
      growth_mb: 0.0,
    };
  }

  let values = samples.iter().map(value).collect::<Vec<_>>();
  let avg_mb = values.iter().sum::<f64>() / values.len() as f64;
  let max_mb = values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
  let p95_mb = percentile_f64(&values, 95.0);
  // Endpoint medians preserve the start-to-end growth signal without letting
  // one allocation or reclamation sample decide the gate.
  let growth_window_samples = GROWTH_WINDOW_SAMPLES.min(values.len() / 2).max(1);
  let first_mb = percentile_f64(&values[..growth_window_samples], 50.0);
  let last_mb = percentile_f64(&values[values.len() - growth_window_samples..], 50.0);

  MemoryStats {
    avg_mb,
    max_mb,
    p95_mb,
    growth_mb: last_mb - first_mb,
  }
}

fn percentile_f32(values: &[f32], pct: f32) -> f32 {
  if values.is_empty() {
    return 0.0;
  }
  let mut sorted: Vec<f32> = values.to_vec();
  sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
  let idx = ((pct / 100.0) * (sorted.len() - 1) as f32).round() as usize;
  sorted[idx.min(sorted.len() - 1)]
}

fn percentile_f64(values: &[f64], pct: f64) -> f64 {
  if values.is_empty() {
    return 0.0;
  }
  let mut sorted: Vec<f64> = values.to_vec();
  sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
  let idx = ((pct / 100.0) * (sorted.len() - 1) as f64).round() as usize;
  sorted[idx.min(sorted.len() - 1)]
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::collections::VecDeque;

  #[test]
  fn percentile_f32_empty_returns_zero() {
    assert_eq!(percentile_f32(&[], 95.0), 0.0);
  }

  #[test]
  fn percentile_f64_empty_returns_zero() {
    assert_eq!(percentile_f64(&[], 95.0), 0.0);
  }

  #[test]
  fn percentile_f32_single_value() {
    assert_eq!(percentile_f32(&[42.0], 95.0), 42.0);
  }

  #[test]
  fn percentile_f32_known_values_odd_count() {
    // Sorted: [1, 2, 3, 4, 5]
    // P95 index: 0.95 * 4 = 3.8 → round to 4 → value = 5
    let values = vec![3.0, 1.0, 5.0, 2.0, 4.0];
    assert_eq!(percentile_f32(&values, 95.0), 5.0);
  }

  #[test]
  fn percentile_f32_known_values_even_count() {
    // Sorted: [10, 20, 30, 40]
    // P95 index: 0.95 * 3 = 2.85 → round to 3 → value = 40
    let values = vec![30.0, 10.0, 40.0, 20.0];
    assert_eq!(percentile_f32(&values, 95.0), 40.0);
  }

  #[test]
  fn percentile_f32_p50_median() {
    // Sorted: [1, 2, 3, 4, 5]
    // P50 index: 0.50 * 4 = 2.0 → value = 3
    let values = vec![5.0, 3.0, 1.0, 4.0, 2.0];
    assert_eq!(percentile_f32(&values, 50.0), 3.0);
  }

  #[test]
  fn percentile_f64_matches_f32_logic() {
    let values = vec![3.0, 1.0, 5.0, 2.0, 4.0];
    assert_eq!(percentile_f64(&values, 95.0), 5.0);
  }

  #[test]
  fn compute_result_basic_statistics() {
    let samples = vec![
      sample(10.0, 100.0, 80.0, 15.0, 5.0),
      sample(20.0, 200.0, 90.0, 100.0, 10.0),
      sample(30.0, 150.0, 85.0, 60.0, 5.0),
    ];

    let result = compute_result(samples, 3, 5);

    assert_eq!(result.duration_seconds, 3);
    assert_eq!(result.warmup_seconds, 5);

    // avg = (10 + 20 + 30) / 3 = 20
    assert!((result.avg_cpu - 20.0).abs() < 0.01);
    // max = 30
    assert!((result.max_cpu - 30.0).abs() < 0.01);
    // avg memory = (100 + 200 + 150) / 3 = 150
    assert!((result.avg_memory_mb - 150.0).abs() < 0.01);
    // growth = last - first = 150 - 100 = 50
    assert!((result.memory_growth_mb - 50.0).abs() < 0.01);
  }

  #[test]
  fn compute_result_tracks_memory_breakdown() {
    let samples = vec![
      sample(10.0, 100.0, 80.0, 15.0, 5.0),
      sample(20.0, 200.0, 90.0, 100.0, 10.0),
      sample(30.0, 150.0, 85.0, 60.0, 5.0),
    ];

    let result = compute_result(samples, 3, 5);

    assert!((result.parent_memory.avg_mb - 85.0).abs() < 0.01);
    assert!((result.webview_memory.avg_mb - 58.33).abs() < 0.01);
    assert!((result.other_process_memory.max_mb - 10.0).abs() < 0.01);
    assert!((result.webview_memory.growth_mb - 45.0).abs() < 0.01);
    assert_eq!(result.max_process_count, 3);
    assert_eq!(result.max_webview_process_count, 1);
  }

  #[test]
  fn memory_growth_uses_endpoint_window_medians() {
    let values = [
      900.0, 100.0, 102.0, 98.0, 101.0, 150.0, 148.0, 151.0, 149.0, 1000.0,
    ];
    let samples = values
      .into_iter()
      .map(|memory| sample(0.0, memory, memory, 0.0, 0.0))
      .collect::<Vec<_>>();

    let stats = memory_stats(&samples, |sample| sample.memory_rss_mb);

    // First-window median = 101 MB, last-window median = 150 MB. The
    // individual 900/1000 MB endpoints must not determine growth.
    assert!((stats.growth_mb - 49.0).abs() < 0.01);
  }

  #[test]
  fn process_tree_stability_requires_a_full_window_with_the_same_helpers() {
    let mut samples = VecDeque::from(
      (0..STABILITY_WINDOW_SAMPLES)
        .map(|_| stability_sample(&[10, 11], 70.0, 400.0, 0.0))
        .collect::<Vec<_>>(),
    );
    samples[STABILITY_WINDOW_SAMPLES / 2] =
      stability_sample(&[10, 11, 12], 70.0, 400.0, 0.0);

    assert!(!process_tree_is_stable(&samples));

    samples.pop_front();
    samples.push_back(stability_sample(&[10, 11], 70.0, 400.0, 0.0));
    assert!(!process_tree_is_stable(&samples));

    while samples
      .iter()
      .any(|sample| sample.process_ids.contains(&pid(12)))
    {
      samples.pop_front();
      samples.push_back(stability_sample(&[10, 11], 70.0, 400.0, 0.0));
    }

    assert!(process_tree_is_stable(&samples));
  }

  #[test]
  fn process_tree_stability_waits_for_rss_growth_to_settle() {
    let mut samples = VecDeque::from(
      (0..STABILITY_WINDOW_SAMPLES)
        .map(|index| {
          let webview_memory = if index < STABILITY_WINDOW_SAMPLES / 2 {
            100.0
          } else {
            130.0
          };
          stability_sample(&[10, 11], 70.0, webview_memory, 0.0)
        })
        .collect::<Vec<_>>(),
    );

    assert!(!process_tree_is_stable(&samples));

    for _ in 0..STABILITY_WINDOW_SAMPLES {
      samples.pop_front();
      samples.push_back(stability_sample(&[10, 11], 70.0, 130.0, 0.0));
    }

    assert!(process_tree_is_stable(&samples));
  }

  #[test]
  fn tracked_pids_include_root_children_and_grandchildren_only() {
    let processes = HashMap::from([
      (pid(10), snapshot(None, 50, 20.0, "hardware-visualizer.exe")),
      (pid(11), snapshot(Some(pid(10)), 10, 0.0, "child.exe")),
      (pid(12), snapshot(Some(pid(11)), 10, 0.0, "grandchild.exe")),
      (pid(20), snapshot(None, 10, 0.0, "unrelated.exe")),
      (
        pid(21),
        snapshot(Some(pid(20)), 10, 0.0, "unrelated-child.exe"),
      ),
    ]);

    let tracked = tracker().tracked_pids_from_snapshots(&processes);

    assert_eq!(tracked, HashSet::from([pid(10), pid(11), pid(12)]));
  }

  #[test]
  fn descendant_detection_ignores_processes_older_than_their_recorded_parent() {
    let started_at = |mut process: ProcessSnapshot, start_time: u64| {
      process.start_time = start_time;
      process
    };
    // pid 11 is a real child. pid 12 recorded pid 10 as its parent, but it
    // started before the app did: its own parent exited and Windows handed
    // the PID to the app. pid 13 descends from that stale link.
    let processes = HashMap::from([
      (
        pid(10),
        started_at(snapshot(None, 50, 20.0, "hardware-visualizer.exe"), 100),
      ),
      (
        pid(11),
        started_at(snapshot(Some(pid(10)), 10, 0.0, "child.exe"), 105),
      ),
      (
        pid(12),
        started_at(snapshot(Some(pid(10)), 30, 0.0, "leftover.exe"), 40),
      ),
      (
        pid(13),
        started_at(snapshot(Some(pid(12)), 30, 0.0, "leftover-child.exe"), 41),
      ),
    ]);

    let tracked = tracker().tracked_pids_from_snapshots(&processes);

    assert_eq!(tracked, HashSet::from([pid(10), pid(11)]));
  }

  #[test]
  fn descendant_detection_keeps_children_with_an_unknown_start_time() {
    let started_at = |mut process: ProcessSnapshot, start_time: u64| {
      process.start_time = start_time;
      process
    };
    // sysinfo reports a start time of 0 when it cannot open the process.
    let processes = HashMap::from([
      (
        pid(10),
        started_at(snapshot(None, 50, 20.0, "hardware-visualizer.exe"), 100),
      ),
      (
        pid(11),
        started_at(snapshot(Some(pid(10)), 10, 0.0, "protected-child.exe"), 0),
      ),
    ]);

    let tracked = tracker().tracked_pids_from_snapshots(&processes);

    assert_eq!(tracked, HashSet::from([pid(10), pid(11)]));
  }

  #[test]
  fn other_process_description_lists_only_non_webview_children() {
    let processes = HashMap::from([
      (pid(10), snapshot(None, 50, 20.0, "hardware-visualizer.exe")),
      (
        pid(11),
        snapshot(Some(pid(10)), 200, 0.0, "msedgewebview2.exe"),
      ),
      (pid(12), snapshot(Some(pid(10)), 25, 0.0, "helper.exe")),
    ]);

    assert_eq!(
      tracker().describe_other_processes_from_snapshots(&processes),
      vec!["helper.exe (pid 12, parent 10, 25.0 MB)".to_string()]
    );
  }

  #[test]
  fn descendant_detection_stops_on_missing_parent_and_cycles() {
    let processes = HashMap::from([
      (pid(10), snapshot(None, 50, 20.0, "hardware-visualizer.exe")),
      (
        pid(30),
        snapshot(Some(pid(99)), 10, 0.0, "missing-parent.exe"),
      ),
      (pid(40), snapshot(Some(pid(41)), 10, 0.0, "cycle-a.exe")),
      (pid(41), snapshot(Some(pid(40)), 10, 0.0, "cycle-b.exe")),
    ]);

    assert!(!is_descendant_snapshot(&processes, pid(30), pid(10)));
    assert!(!is_descendant_snapshot(&processes, pid(40), pid(10)));
  }

  #[test]
  fn sample_from_snapshots_sums_parent_webview_and_other_processes() {
    let processes = HashMap::from([
      (pid(10), snapshot(None, 50, 20.0, "hardware-visualizer.exe")),
      (
        pid(11),
        snapshot(Some(pid(10)), 200, 0.0, "msedgewebview2.exe"),
      ),
      (
        pid(12),
        snapshot(Some(pid(10)), 25, 0.0, "hardware-helper.exe"),
      ),
      (
        pid(20),
        snapshot(None, 100, 0.0, "unrelated-msedgewebview2.exe"),
      ),
    ]);

    let sample = tracker_with_preexisting_webviews(HashSet::from([pid(20)]))
      .sample_from_snapshots(&processes, 2.0)
      .expect("root process should be present");

    assert!((sample.cpu_usage - 10.0).abs() < 0.01);
    assert!((sample.memory_rss_mb - 275.0).abs() < 0.01);
    assert!((sample.parent_memory_rss_mb - 50.0).abs() < 0.01);
    assert!((sample.webview_memory_rss_mb - 200.0).abs() < 0.01);
    assert!((sample.other_process_memory_rss_mb - 25.0).abs() < 0.01);
    assert_eq!(sample.process_count, 3);
    assert_eq!(sample.webview_process_count, 1);
  }

  #[test]
  fn webview_process_text_matches_known_helper_names() {
    assert!(is_webview_process_text(
      r"C:\Program Files\WebView2\msedgewebview2.exe"
    ));
    assert!(is_webview_process_text("WebKitWebProcess"));
    assert!(is_webview_process_text("WebKitNetworkProcess"));
    assert!(is_webview_process_text("com.apple.WebKit.WebContent"));
    assert!(is_webview_process_text("com.apple.WebKit.Networking"));
    assert!(!is_webview_process_text("hardware-visualizer.exe"));
  }

  #[test]
  fn webview_association_excludes_preexisting_helpers() {
    let identity = AppIdentity::from_binary_path(Path::new("hardware-visualizer.exe"));
    let preexisting = HashSet::from([pid(42)]);
    let existing_webview = snapshot(None, 100, 0.0, "msedgewebview2.exe");
    let new_webview_without_identity = snapshot(None, 100, 0.0, "msedgewebview2.exe");
    let new_webview_with_identity = snapshot(
      None,
      100,
      0.0,
      r"msedgewebview2.exe --user-data-dir=C:\Users\ci\AppData\Local\HardwareVisualizer",
    );
    let non_webview = snapshot(None, 100, 0.0, "hardware-visualizer.exe");

    assert!(!is_associated_webview_snapshot(
      &preexisting,
      Some(&identity),
      pid(42),
      &existing_webview,
    ));
    assert!(!is_associated_webview_snapshot(
      &preexisting,
      Some(&identity),
      pid(43),
      &non_webview,
    ));
    assert!(!is_associated_webview_snapshot(
      &preexisting,
      Some(&identity),
      pid(44),
      &new_webview_without_identity,
    ));
    assert!(is_associated_webview_snapshot(
      &preexisting,
      Some(&identity),
      pid(45),
      &new_webview_with_identity,
    ));
  }

  #[cfg(target_os = "windows")]
  #[test]
  fn tracked_pids_include_new_windows_webview_helpers_without_parent_link() {
    let processes = HashMap::from([
      (pid(10), snapshot(None, 50, 20.0, "hardware-visualizer.exe")),
      (
        pid(11),
        snapshot(
          None,
          200,
          0.0,
          r"msedgewebview2.exe --user-data-dir=C:\Users\ci\AppData\Local\HardwareVisualizer",
        ),
      ),
      (pid(12), snapshot(None, 100, 0.0, "msedgewebview2.exe")),
    ]);
    let tracker = ProcessTracker::new(
      pid(10),
      Path::new("hardware-visualizer.exe"),
      HashSet::from([pid(12)]),
    );

    let tracked = tracker.tracked_pids_from_snapshots(&processes);

    assert_eq!(tracked, HashSet::from([pid(10), pid(11)]));
  }

  #[test]
  fn macos_webview_association_excludes_preexisting_helpers() {
    let identity = AppIdentity::from_binary_path(Path::new(
      "/Applications/HardwareVisualizer.app/Contents/MacOS/hardware-visualizer",
    ));
    let preexisting = HashSet::from([pid(42)]);
    let existing_webkit = snapshot(None, 100, 0.0, "com.apple.WebKit.WebContent");
    let new_webkit_without_identity =
      snapshot(None, 100, 0.0, "com.apple.WebKit.WebContent");
    let new_webkit_with_identity = snapshot(
      None,
      100,
      0.0,
      "com.apple.WebKit.WebContent /Users/ci/Library/Application Support/HardwareVisualizer",
    );
    let non_webkit = snapshot(None, 100, 0.0, "hardware-visualizer.exe");

    assert!(!is_associated_macos_webview_snapshot(
      &preexisting,
      Some(&identity),
      pid(42),
      &existing_webkit,
    ));
    assert!(!is_associated_macos_webview_snapshot(
      &preexisting,
      Some(&identity),
      pid(43),
      &non_webkit,
    ));
    assert!(!is_associated_macos_webview_snapshot(
      &preexisting,
      Some(&identity),
      pid(44),
      &new_webkit_without_identity,
    ));
    assert!(is_associated_macos_webview_snapshot(
      &preexisting,
      Some(&identity),
      pid(45),
      &new_webkit_with_identity,
    ));
  }

  #[test]
  fn stderr_buffer_keeps_latest_bounded_output() {
    let buffer = StderrBuffer::new(8);

    buffer.append(b"abcdefghij");
    assert_eq!(buffer.to_string_lossy().as_deref(), Some("cdefghij"));

    buffer.append(b"kl");
    assert_eq!(buffer.to_string_lossy().as_deref(), Some("efghijkl"));
  }

  #[test]
  fn successful_early_exit_message_mentions_single_instance_hint() {
    let message = format_exit_message(
      "warmup",
      Some("exit code: 0"),
      true,
      None,
      Path::new("target/release/hardware-visualizer.exe"),
    );

    assert!(message.contains("Process exited during warmup"));
    assert!(message.contains("exit code: 0"));
    assert!(message.contains("HardwareVisualizer is already running"));
    assert!(message.contains("single-instance"));
    assert!(message.contains("target/release/hardware-visualizer.exe"));
  }

  #[test]
  fn failing_early_exit_message_keeps_stderr_without_single_instance_hint() {
    let message = format_exit_message(
      "measurement",
      Some("exit code: 1"),
      false,
      Some("startup failed"),
      Path::new("target/release/hardware-visualizer.exe"),
    );

    assert!(message.contains("Process exited during measurement"));
    assert!(message.contains("exit code: 1"));
    assert!(message.contains("--- process stderr ---"));
    assert!(message.contains("startup failed"));
    assert!(!message.contains("HardwareVisualizer is already running"));
  }

  #[test]
  fn compact_token_removes_separators() {
    assert_eq!(
      compact_token("Hardware-Visualizer.app"),
      "hardwarevisualizerapp"
    );
  }

  #[test]
  fn identity_tokens_include_binary_and_bundle_variants() {
    let identity = AppIdentity::from_binary_path(Path::new(
      "/Applications/HardwareVisualizer.app/Contents/MacOS/hardware-visualizer",
    ));

    assert!(identity.tokens.contains(&"hardware-visualizer".to_string()));
    assert!(identity.tokens.contains(&"hardwarevisualizer".to_string()));
  }

  fn pid(value: u32) -> Pid {
    Pid::from_u32(value)
  }

  fn tracker() -> ProcessTracker {
    tracker_with_preexisting_webviews(HashSet::new())
  }

  fn tracker_with_preexisting_webviews(
    preexisting_webview_pids: HashSet<Pid>,
  ) -> ProcessTracker {
    ProcessTracker::new(
      pid(10),
      Path::new("hardware-visualizer.exe"),
      preexisting_webview_pids,
    )
  }

  fn snapshot(
    parent: Option<Pid>,
    memory_mb: u64,
    cpu_usage: f32,
    search_text: &str,
  ) -> ProcessSnapshot {
    ProcessSnapshot {
      parent,
      start_time: 0,
      name: search_text.to_string(),
      memory_bytes: memory_mb * 1024 * 1024,
      cpu_usage,
      search_text: search_text.to_ascii_lowercase(),
    }
  }

  fn sample(
    cpu_usage: f32,
    memory_rss_mb: f64,
    parent_memory_rss_mb: f64,
    webview_memory_rss_mb: f64,
    other_process_memory_rss_mb: f64,
  ) -> ProcessMetrics {
    ProcessMetrics {
      cpu_usage,
      memory_rss_mb,
      parent_memory_rss_mb,
      webview_memory_rss_mb,
      other_process_memory_rss_mb,
      process_count: 3,
      webview_process_count: 1,
    }
  }

  fn stability_sample(
    process_ids: &[u32],
    parent_memory_rss_mb: f64,
    webview_memory_rss_mb: f64,
    other_process_memory_rss_mb: f64,
  ) -> StabilitySample {
    StabilitySample {
      process_ids: process_ids.iter().copied().map(pid).collect(),
      parent_memory_rss_mb,
      webview_memory_rss_mb,
      other_process_memory_rss_mb,
    }
  }
}
