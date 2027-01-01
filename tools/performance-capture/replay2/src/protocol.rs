use serde::{Deserialize, Serialize};
/// What a thread did in a part of an interval.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ThreadWork {
  Running,
  /// It could run, but no processor was given to it.
  Ready,
  /// A read from a drive ended when the wait did. That does not prove a link.
  StorageRead,
  /// The same for a read of memory that was not loaded.
  PageRead,
  Sleeping,
  /// Only for the explained thread, which then had nothing to do.
  WaitingForMessages,
  WaitingUnknown,
  /// Outside the history, or not a thread of the target at that time.
  NotRecorded,
}

/// The thread that did the work of a part.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Actor {
  Itself,
  /// Another thread of the target, by its ID.
  Application(u32),
  /// A thread of a program that is not the target, by the ID of its process.
  /// Without one for programs that the caller may not identify.
  OtherProgram(Option<u32>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "(ThreadWork, Actor, i64)", into = "(ThreadWork, Actor, i64)")]
pub struct ThreadPart {
  pub work: ThreadWork,
  pub actor: Actor,
  pub ticks: i64,
}

impl From<ThreadPart> for (ThreadWork, Actor, i64) {
  fn from(part: ThreadPart) -> Self {
    (part.work, part.actor, part.ticks)
  }
}

impl From<(ThreadWork, Actor, i64)> for ThreadPart {
  fn from((work, actor, ticks): (ThreadWork, Actor, i64)) -> Self {
    Self { work, actor, ticks }
  }
}

/// Who used the processors while a thread was ready. The ticks of all logical
/// processors are added up.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProcessorUse {
  /// Other threads of the target.
  pub application: i64,
  /// Programs by the ID of their process, largest first.
  pub programs: Vec<(u32, i64)>,
  /// Every other program together.
  pub others: i64,
}

/// Where the time of one interval went. Waits for another thread are replaced by
/// what that thread did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ThreadExplanation {
  /// Largest first.
  pub parts: Vec<ThreadPart>,
  /// Ticks of the parts that did not fit.
  pub omitted_ticks: i64,
  /// How many sleeps the parts contain. Many short ones can be a check for
  /// something that is not ready yet.
  pub sleeps: u32,
  pub while_ready: ProcessorUse,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActiveThread {
  pub thread_id: u32,
  pub running_ticks: i64,
  pub ready_ticks: i64,
  pub read_ticks: i64,
}

// The most one answer carries.
pub const MAX_THREAD_PARTS: usize = 1000;
pub const MAX_NAMED_PROGRAMS: usize = 4;
pub const MAX_ACTIVE_THREADS: usize = 64;
