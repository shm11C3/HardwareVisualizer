//! Keeps what every thread did in the last seconds, and explains an interval of
//! one thread from it.
//!
//! The rules follow `docs/design/performance-analysis.md`. They state what was
//! seen. What it means for the user is decided by the application.

use std::collections::{HashMap, HashSet, VecDeque};
use std::time::Duration;

use super::protocol::{
  ActiveThread, Actor, MAX_ACTIVE_THREADS, MAX_NAMED_PROGRAMS, MAX_THREAD_PARTS,
  ProcessorUse, ThreadExplanation, ThreadPart, ThreadWork,
};

const HISTORY: Duration = Duration::from_secs(10);
/// Bounds memory. Older history is given up first when a PC is very busy. The
/// last span of every thread is kept beyond this, a few thousand on a usual PC.
const MAX_SPANS: usize = 3_000_000;
/// Spans that a thread can keep room for after it became quiet.
const MIN_CAPACITY: usize = 4;
/// A read explains a wait only when it ended this long before the wait did...
const READ_BEFORE: Duration = Duration::from_micros(50);
/// ...or this long after it, because Windows can record the end of a read late.
const READ_AFTER: Duration = Duration::from_micros(10);
/// How many threads that ended a wait are followed.
const MAX_DEPTH: u32 = 4;

// Thread states and wait reasons as Windows numbers them in a context switch.
const STATE_TERMINATED: u8 = 4;
const STATE_WAITING: u8 = 5;
const REASON_DELAY_EXECUTION: u8 = 4;
const REASON_USER_REQUEST: u8 = 13;

#[derive(Debug, Clone, Copy)]
pub(super) struct Event {
  pub(super) time: i64,
  pub(super) kind: EventKind,
}

#[derive(Debug, Clone, Copy)]
pub(super) enum EventKind {
  Switch {
    cpu: u16,
    old: u32,
    new: u32,
    old_state: u8,
    wait_reason: u8,
  },
  Ready {
    cpu: u16,
    thread: u32,
    by_interrupt: bool,
  },
  Owner {
    thread: u32,
    process: u32,
  },
  Read {
    thread: u32,
    kind: ReadKind,
  },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ReadKind {
  Storage,
  Page,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
  Running,
  Ready,
  Waiting { reason: u8, read: Option<ReadKind> },
  Ended,
}

/// Lasts until the next span of the same thread starts.
#[derive(Debug, Clone, Copy)]
struct Span {
  start: i64,
  /// Windows reuses thread IDs, so the owner belongs to the span.
  process: u32,
  /// The thread that ended this wait. Zero when none is known.
  waker: u32,
  life: u16,
  waker_life: u16,
  state: State,
}

#[derive(Default)]
struct Thread {
  process: u32,
  /// Tells the threads apart that had this ID one after the other.
  life: u16,
  /// Has belonged to the target. Its ID can belong to another program now.
  is_target: bool,
  spans: VecDeque<Span>,
  /// When the last read of each kind ended.
  last_page_read: Option<i64>,
  last_storage_read: Option<i64>,
}

#[derive(Default)]
struct Processor {
  /// The thread on it. Zero when idle or unknown.
  thread: u32,
  runs: VecDeque<Run>,
}

/// Lasts until the next run on the same processor starts.
struct Run {
  start: i64,
  user: User,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum User {
  Idle,
  Process(u32),
  /// A thread whose process is not known yet.
  Thread(u32),
}

pub(super) struct ThreadHistory {
  history: i64,
  read_before: i64,
  read_after: i64,
  max_spans: usize,
  threads: HashMap<u32, Thread>,
  /// By the number of the logical processor.
  processors: Vec<Processor>,
  targets: HashSet<u32>,
  /// Other processes that an answer may identify.
  named: HashSet<u32>,
  spans: usize,
  covered: Option<(i64, i64)>,
  next_prune: i64,
  second: i64,
}

impl ThreadHistory {
  pub(super) fn new(qpc_frequency: i64) -> Self {
    let ticks =
      |time: Duration| (time.as_secs_f64() * qpc_frequency as f64).round() as i64;
    Self {
      history: ticks(HISTORY),
      read_before: ticks(READ_BEFORE),
      read_after: ticks(READ_AFTER),
      max_spans: MAX_SPANS,
      threads: HashMap::new(),
      processors: Vec::new(),
      targets: HashSet::new(),
      named: HashSet::new(),
      spans: 0,
      covered: None,
      next_prune: 0,
      second: qpc_frequency,
    }
  }

  /// The time that can be asked about.
  pub(super) fn covered(&self) -> Option<(i64, i64)> {
    self.covered
  }

  /// Only threads of these processes can be explained. Comes before the owner
  /// events of the process.
  pub(super) fn add_target(&mut self, process: u32) {
    self.targets.insert(process);
  }

  /// Answers may contain the ID of this process, although it is not a target.
  pub(super) fn add_named(&mut self, process: u32) {
    self.named.insert(process);
  }

  pub(super) fn add(&mut self, event: Event) {
    let time = event.time;
    let (_, latest) = self.covered.get_or_insert((time, time));
    *latest = time.max(*latest);

    match event.kind {
      EventKind::Switch {
        cpu,
        old,
        new,
        old_state,
        wait_reason,
      } => {
        let cpu = usize::from(cpu);
        let state = match old_state {
          STATE_WAITING => State::Waiting {
            reason: wait_reason,
            read: None,
          },
          STATE_TERMINATED => State::Ended,
          _ => State::Ready,
        };
        self.begin(old, time, state);
        self.begin(new, time, State::Running);
        self.occupy(cpu, time, new);
      }
      EventKind::Ready {
        cpu,
        thread,
        by_interrupt,
      } => {
        let waker = match self.processors.get(usize::from(cpu)) {
          Some(processor) if !by_interrupt => processor.thread,
          _ => 0,
        };
        let waker_life = self.threads.get(&waker).map_or(0, |thread| thread.life);
        let last = self
          .threads
          .get_mut(&thread)
          .and_then(|thread| thread.spans.back_mut());
        match last {
          Some(span) if matches!(span.state, State::Running | State::Ready) => {}
          last => {
            if let Some(wait) = last {
              (wait.waker, wait.waker_life) = (waker, waker_life);
            }
            self.begin(thread, time, State::Ready);
          }
        }
      }
      // Windows also reports the idle thread of every processor, which is no thread
      // that could use one.
      EventKind::Owner { thread: 0, .. } => {}
      EventKind::Owner {
        thread: id,
        process,
      } => {
        let thread = self.threads.entry(id).or_default();
        if thread.has_ended() {
          thread.life = thread.life.wrapping_add(1);
        } else if thread.process == 0 && !thread.spans.is_empty() {
          for span in &mut thread.spans {
            span.process = process;
          }
          for run in self.processors.iter_mut().flat_map(|p| &mut p.runs) {
            if run.user == User::Thread(id) {
              run.user = User::Process(process);
            }
          }
        }
        thread.process = process;
        thread.is_target |= self.targets.contains(&process);
      }
      EventKind::Read { thread, kind } => self.read(thread, time, kind),
    }

    if time >= self.next_prune || self.spans > self.max_spans {
      self.next_prune = time + self.second;
      self.prune();
    }
  }

  fn begin(&mut self, id: u32, time: i64, state: State) {
    // The idle thread of every processor.
    if id == 0 {
      return;
    }
    let (before, after) = (self.read_before, self.read_after);
    let thread = self.threads.entry(id).or_default();
    if let Some(Span {
      start,
      state: State::Waiting { read, .. },
      ..
    }) = thread.spans.back_mut()
    {
      let ended_with = |read: Option<i64>| {
        read.is_some_and(|ended| ended >= *start && explains(ended, time, before, after))
      };
      if ended_with(thread.last_page_read) {
        *read = Some(ReadKind::Page);
      } else if ended_with(thread.last_storage_read) {
        *read = Some(ReadKind::Storage);
      }
    }
    thread.spans.push_back(Span {
      start: time,
      process: thread.process,
      waker: 0,
      life: thread.life,
      waker_life: 0,
      state,
    });
    self.spans += 1;
  }

  fn occupy(&mut self, cpu: usize, time: i64, thread: u32) {
    if self.processors.len() <= cpu {
      self.processors.resize_with(cpu + 1, Processor::default);
    }
    let user = match self.threads.get(&thread) {
      None => User::Idle,
      Some(Thread { process: 0, .. }) => User::Thread(thread),
      Some(Thread { process, .. }) => User::Process(*process),
    };
    let processor = &mut self.processors[cpu];
    processor.thread = thread;
    if processor.runs.back().is_none_or(|run| run.user != user) {
      processor.runs.push_back(Run { start: time, user });
    }
  }

  fn read(&mut self, id: u32, ended: i64, kind: ReadKind) {
    let (before, after) = (self.read_before, self.read_after);
    let Some(thread) = self.threads.get_mut(&id) else {
      return;
    };
    match kind {
      ReadKind::Page => thread.last_page_read = Some(ended),
      ReadKind::Storage => thread.last_storage_read = Some(ended),
    }
    // The wait may have ended already.
    for i in (1..thread.spans.len()).rev() {
      let wait_ended = thread.spans[i].start;
      if wait_ended < ended - after {
        break;
      }
      let wait = &mut thread.spans[i - 1];
      if let State::Waiting { read, .. } = &mut wait.state
        && ended >= wait.start
        && explains(ended, wait_ended, before, after)
        && *read != Some(ReadKind::Page)
      {
        *read = Some(kind);
      }
    }
  }

  fn prune(&mut self) {
    let Some((from, latest)) = &mut self.covered else {
      return;
    };
    *from = (*from).max(*latest - self.history);
    let (threads, processors) = (&mut self.threads, &mut self.processors);
    let is_full = self.spans > self.max_spans;
    self.spans = drop_before(threads, processors, *from);
    // Makes room for a while, because each pass visits every thread.
    while is_full && self.spans > self.max_spans / 4 * 3 && *from < *latest {
      *from += (*latest - *from + 3) / 4;
      self.spans = drop_before(threads, processors, *from);
    }
  }

  /// What a thread of the target did, and what it waited for.
  pub(super) fn explain(&self, thread: u32, from: i64, to: i64) -> ThreadExplanation {
    let mut found = Found {
      root: thread,
      ticks: HashMap::new(),
      sleeps: 0,
      ready: Vec::new(),
    };
    self.follow(thread, None, from, to, 0, &mut found);

    let while_ready = self.used_while(&found.ready);
    let mut parts = found
      .ticks
      .into_iter()
      .map(|((work, actor), ticks)| ThreadPart { work, actor, ticks })
      .collect::<Vec<_>>();
    parts.sort_unstable_by_key(|part| std::cmp::Reverse(part.ticks));
    let kept = parts.len().min(MAX_THREAD_PARTS);
    ThreadExplanation {
      omitted_ticks: parts.drain(kept..).map(|part| part.ticks).sum(),
      parts,
      sleeps: found.sleeps,
      while_ready,
    }
  }

  /// Without a `life`, all threads that had the ID in the interval count.
  fn follow(
    &self,
    id: u32,
    life: Option<u16>,
    from: i64,
    to: i64,
    depth: u32,
    found: &mut Found,
  ) {
    let mut explained = 0;
    for (span, start, end) in self.spans(id, from, to) {
      if life.is_some_and(|life| life != span.life) {
        continue;
      }
      let ticks = end - start;
      let actor = if !self.targets.contains(&span.process) {
        if depth == 0 {
          continue;
        }
        Actor::OtherProgram(self.named.get(&span.process).copied())
      } else if id == found.root {
        Actor::Itself
      } else {
        Actor::Application(id)
      };
      explained += ticks;

      let work = match span.state {
        State::Running => ThreadWork::Running,
        State::Ready => {
          found.ready.push((start, end));
          ThreadWork::Ready
        }
        State::Ended => ThreadWork::NotRecorded,
        State::Waiting {
          read: Some(ReadKind::Page),
          ..
        } => ThreadWork::PageRead,
        State::Waiting {
          read: Some(ReadKind::Storage),
          ..
        } => ThreadWork::StorageRead,
        State::Waiting {
          reason: REASON_DELAY_EXECUTION,
          ..
        } => {
          found.sleeps += 1;
          ThreadWork::Sleeping
        }
        State::Waiting {
          reason: REASON_USER_REQUEST,
          ..
        } if actor == Actor::Itself => ThreadWork::WaitingForMessages,
        State::Waiting { .. }
          if span.waker != 0 && span.waker != id && depth < MAX_DEPTH =>
        {
          let life = Some(span.waker_life);
          self.follow(span.waker, life, start, end, depth + 1, found);
          continue;
        }
        State::Waiting { .. } => ThreadWork::WaitingUnknown,
      };
      found.add(work, actor, ticks);
    }
    if to - from > explained {
      found.add(
        ThreadWork::NotRecorded,
        Actor::Itself,
        to - from - explained,
      );
    }
  }

  /// Who used the processors in the given parts of an interval. The parts follow
  /// each other in time.
  fn used_while(&self, parts: &[(i64, i64)]) -> ProcessorUse {
    let mut used = ProcessorUse::default();
    let mut programs = HashMap::<u32, i64>::new();
    let latest = self.covered.unwrap_or_default().1;
    let begin = parts.first().map_or(0, |part| part.0);
    for Processor { runs, .. } in &self.processors {
      let mut first = runs
        .partition_point(|run| run.start <= begin)
        .saturating_sub(1);
      for &(from, to) in parts {
        while runs.get(first + 1).is_some_and(|next| next.start <= from) {
          first += 1;
        }
        for i in first..runs.len() {
          let run = &runs[i];
          if run.start >= to {
            break;
          }
          let end = runs.get(i + 1).map_or(latest, |next| next.start);
          let ticks = end.min(to) - run.start.max(from);
          match run.user {
            User::Idle => {}
            User::Process(id) if self.targets.contains(&id) => used.application += ticks,
            User::Process(id) if self.named.contains(&id) => {
              *programs.entry(id).or_default() += ticks;
            }
            User::Process(_) | User::Thread(_) => used.others += ticks,
          }
        }
      }
    }

    used.programs = programs.into_iter().collect();
    used
      .programs
      .sort_unstable_by_key(|&(process, ticks)| (std::cmp::Reverse(ticks), process));
    let kept = used.programs.len().min(MAX_NAMED_PROGRAMS);
    used.others += used
      .programs
      .drain(kept..)
      .map(|(_, ticks)| ticks)
      .sum::<i64>();
    used
  }

  /// The threads of the target that were active in the interval, without what
  /// they waited for.
  pub(super) fn active(&self, from: i64, to: i64) -> Vec<ActiveThread> {
    let mut active = Vec::new();
    for (&id, _) in self.threads.iter().filter(|(_, thread)| thread.is_target) {
      let mut thread = ActiveThread {
        thread_id: id,
        running_ticks: 0,
        ready_ticks: 0,
        read_ticks: 0,
      };
      for (span, start, end) in self.spans(id, from, to) {
        let total = match span.state {
          _ if !self.targets.contains(&span.process) => continue,
          State::Running => &mut thread.running_ticks,
          State::Ready => &mut thread.ready_ticks,
          State::Waiting { read: Some(_), .. } => &mut thread.read_ticks,
          State::Waiting { .. } | State::Ended => continue,
        };
        *total += end - start;
      }
      if thread.ticks() > 0 {
        active.push(thread);
      }
    }
    active.sort_unstable_by_key(|thread| std::cmp::Reverse(thread.ticks()));
    active.truncate(MAX_ACTIVE_THREADS);
    active
  }

  /// The spans of a thread, cut to the part of the interval that is covered.
  fn spans(
    &self,
    id: u32,
    from: i64,
    to: i64,
  ) -> impl Iterator<Item = (Span, i64, i64)> + '_ {
    let (first, latest) = self.covered.unwrap_or_default();
    let (from, to) = (from.max(first), to.min(latest));
    let spans = self.threads.get(&id).map(|thread| &thread.spans);
    let begin = spans.map_or(0, |spans| {
      spans
        .partition_point(|span| span.start <= from)
        .saturating_sub(1)
    });

    spans
      .into_iter()
      .flat_map(move |spans| {
        (begin..spans.len()).map(move |i| {
          let end = spans.get(i + 1).map_or(latest, |next| next.start);
          (spans[i], spans[i].start.max(from), end.min(to))
        })
      })
      .take_while(move |(span, ..)| span.start < to)
      .filter(|(_, start, end)| end > start)
  }
}

impl Thread {
  /// Whether no other thread has received the ID since.
  fn has_ended(&self) -> bool {
    let last = self.spans.back();
    last.is_some_and(|span| span.state == State::Ended && span.life == self.life)
  }
}

impl ActiveThread {
  fn ticks(&self) -> i64 {
    self.running_ticks + self.ready_ticks + self.read_ticks
  }
}

struct Found {
  root: u32,
  ticks: HashMap<(ThreadWork, Actor), i64>,
  sleeps: u32,
  /// When the explained thread, or one it waited for, was ready.
  ready: Vec<(i64, i64)>,
}

impl Found {
  fn add(&mut self, work: ThreadWork, actor: Actor, ticks: i64) {
    *self.ticks.entry((work, actor)).or_default() += ticks;
  }
}

fn explains(read_ended: i64, wait_ended: i64, before: i64, after: i64) -> bool {
  read_ended >= wait_ended - before && read_ended <= wait_ended + after
}

/// Drops what ended before `time`, and returns how many spans are left. There are
/// never more runs than spans, because every switch adds a span.
fn drop_before(
  threads: &mut HashMap<u32, Thread>,
  processors: &mut [Processor],
  time: i64,
) -> usize {
  for Processor { runs, .. } in processors {
    while runs.get(1).is_some_and(|next| next.start <= time) {
      runs.pop_front();
    }
    release(runs);
  }
  let mut left = 0;
  threads.retain(|_, thread| {
    while thread.spans.get(1).is_some_and(|next| next.start <= time) {
      thread.spans.pop_front();
    }
    release(&mut thread.spans);
    let is_gone = thread.has_ended() && thread.spans[0].start <= time;
    if !is_gone {
      left += thread.spans.len();
    }
    !is_gone
  });
  left
}

/// Gives back memory that is no longer needed.
fn release<T>(items: &mut VecDeque<T>) {
  if items.capacity() > 4 * items.len().max(MIN_CAPACITY) {
    items.shrink_to(2 * items.len());
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  const OWN: u32 = 100;
  const OTHER: u32 = 200;
  const UI: u32 = 1;
  const HELPER: u32 = 2;
  const FOREIGN: u32 = 3;
  const FRIEND: u32 = 4;
  const SAME_USER: u32 = 300;

  /// Two processors at one tick per microsecond. `UI` and `HELPER` belong to
  /// the target, and the answers may identify the process of `FRIEND`.
  fn history() -> ThreadHistory {
    let mut history = ThreadHistory::new(1_000_000);
    history.add_target(OWN);
    history.add_named(SAME_USER);
    for (thread, process) in [
      (UI, OWN),
      (HELPER, OWN),
      (FOREIGN, OTHER),
      (FRIEND, SAME_USER),
    ] {
      add(&mut history, 0, EventKind::Owner { thread, process });
    }
    history
  }

  fn add(history: &mut ThreadHistory, time: i64, kind: EventKind) {
    history.add(Event { time, kind });
  }

  fn switch(history: &mut ThreadHistory, time: i64, cpu: u16, old: u32, new: u32) {
    leave(history, time, cpu, old, new, STATE_WAITING, 0);
  }

  fn leave(
    history: &mut ThreadHistory,
    time: i64,
    cpu: u16,
    old: u32,
    new: u32,
    old_state: u8,
    wait_reason: u8,
  ) {
    let kind = EventKind::Switch {
      cpu,
      old,
      new,
      old_state,
      wait_reason,
    };
    add(history, time, kind);
  }

  fn ready(history: &mut ThreadHistory, time: i64, cpu: u16, thread: u32, dpc: bool) {
    let kind = EventKind::Ready {
      cpu,
      thread,
      by_interrupt: dpc,
    };
    add(history, time, kind);
  }

  fn read(history: &mut ThreadHistory, time: i64, thread: u32, kind: ReadKind) {
    add(history, time, EventKind::Read { thread, kind });
  }

  fn parts(history: &ThreadHistory, from: i64, to: i64) -> Vec<(ThreadWork, Actor, i64)> {
    let explanation = history.explain(UI, from, to);
    assert_eq!(explanation.omitted_ticks, 0);
    let parts = explanation.parts.iter();
    let parts = parts
      .map(|p| (p.work, p.actor, p.ticks))
      .collect::<Vec<_>>();
    let total = parts.iter().map(|p| p.2).sum::<i64>();
    assert_eq!(total, to - from, "every tick has one reason");
    parts
  }

  #[test]
  fn running_ready_and_waiting_are_told_apart() {
    let mut h = history();
    switch(&mut h, 0, 0, 0, UI);
    switch(&mut h, 500, 0, UI, 0);
    ready(&mut h, 800, 1, UI, true);
    switch(&mut h, 1_000, 0, 0, UI);
    switch(&mut h, 1_050, 0, UI, 0);

    assert_eq!(
      parts(&h, 0, 1_050),
      [
        (ThreadWork::Running, Actor::Itself, 550),
        (ThreadWork::WaitingUnknown, Actor::Itself, 300),
        (ThreadWork::Ready, Actor::Itself, 200),
      ]
    );
    assert_eq!(
      parts(&h, 400, 650),
      [
        (ThreadWork::WaitingUnknown, Actor::Itself, 150),
        (ThreadWork::Running, Actor::Itself, 100),
      ]
    );
  }

  #[test]
  fn a_wait_is_explained_by_the_thread_that_ended_it() {
    for (thread, actor) in [
      (HELPER, Actor::Application(HELPER)),
      (FOREIGN, Actor::OtherProgram(None)),
      (FRIEND, Actor::OtherProgram(Some(SAME_USER))),
    ] {
      let mut h = history();
      switch(&mut h, 0, 0, 0, UI);
      switch(&mut h, 0, 1, 0, thread);
      switch(&mut h, 100, 0, UI, 0);
      ready(&mut h, 900, 1, UI, false);
      switch(&mut h, 900, 0, 0, UI);
      switch(&mut h, 1_000, 0, UI, 0);

      assert_eq!(
        parts(&h, 0, 1_000),
        [
          (ThreadWork::Running, actor, 800),
          (ThreadWork::Running, Actor::Itself, 200),
        ]
      );
    }
  }

  #[test]
  fn a_wait_ends_with_a_read_only_when_both_end_together() {
    for (read_end, work) in [
      (1_000, ThreadWork::StorageRead),
      (950, ThreadWork::StorageRead),
      (1_010, ThreadWork::StorageRead),
      (949, ThreadWork::WaitingUnknown),
      (1_011, ThreadWork::WaitingUnknown),
    ] {
      let mut h = history();
      switch(&mut h, 0, 0, UI, 0);
      let mut events = [(read_end, true), (1_000, false)];
      events.sort_unstable();
      for (time, is_read) in events {
        if is_read {
          read(&mut h, time, UI, ReadKind::Storage);
        } else {
          ready(&mut h, time, 0, UI, true);
        }
      }
      assert_eq!(
        parts(&h, 0, 1_000),
        [(work, Actor::Itself, 1_000)],
        "{read_end}"
      );
    }
  }

  #[test]
  fn a_read_that_ended_before_the_wait_began_does_not_explain_it() {
    let mut h = history();
    switch(&mut h, 0, 0, 0, UI);
    read(&mut h, 99, UI, ReadKind::Storage);
    switch(&mut h, 100, 0, UI, 0);
    ready(&mut h, 120, 0, UI, true);
    let wait = h.explain(UI, 100, 120);
    assert_eq!(wait.parts[0].work, ThreadWork::WaitingUnknown);
  }

  #[test]
  fn a_page_read_is_kept_when_its_storage_read_is_seen_too() {
    for order in [
      [ReadKind::Page, ReadKind::Storage],
      [ReadKind::Storage, ReadKind::Page],
    ] {
      for reads_before_the_end in 0..=2 {
        let mut h = history();
        switch(&mut h, 0, 0, UI, 0);
        let (before, after) = order.split_at(reads_before_the_end);
        for &kind in before {
          read(&mut h, 1_000, UI, kind);
        }
        ready(&mut h, 1_000, 0, UI, true);
        for &kind in after {
          read(&mut h, 1_000, UI, kind);
        }
        let wait = h.explain(UI, 0, 1_000);
        assert_eq!(
          wait.parts[0].work,
          ThreadWork::PageRead,
          "{before:?} {after:?}"
        );
      }
    }
  }

  #[test]
  fn sleeps_are_counted_and_waiting_for_messages_is_named() {
    let mut h = history();
    switch(&mut h, 0, 0, 0, UI);
    for i in 0..3 {
      let at = i * 100;
      leave(
        &mut h,
        at + 10,
        0,
        UI,
        0,
        STATE_WAITING,
        REASON_DELAY_EXECUTION,
      );
      ready(&mut h, at + 100, 0, UI, true);
      switch(&mut h, at + 100, 0, 0, UI);
    }
    leave(&mut h, 300, 0, UI, 0, STATE_WAITING, REASON_USER_REQUEST);
    ready(&mut h, 400, 0, UI, true);

    assert_eq!(h.explain(UI, 0, 400).sleeps, 3);
    assert_eq!(
      parts(&h, 0, 400),
      [
        (ThreadWork::Sleeping, Actor::Itself, 270),
        (ThreadWork::WaitingForMessages, Actor::Itself, 100),
        (ThreadWork::Running, Actor::Itself, 30),
      ]
    );
  }

  #[test]
  fn threads_that_wait_for_each_other_end_the_search() {
    let mut h = history();
    switch(&mut h, 0, 0, UI, 0);
    switch(&mut h, 0, 0, HELPER, UI);
    switch(&mut h, 0, 0, UI, HELPER);
    ready(&mut h, 1_000, 0, UI, false);
    switch(&mut h, 1_000, 0, HELPER, UI);
    ready(&mut h, 1_000, 0, HELPER, false);
    parts(&h, 0, 1_000);
  }

  #[test]
  fn threads_of_other_programs_are_never_explained_or_listed() {
    let mut h = history();
    switch(&mut h, 0, 0, 0, FOREIGN);
    switch(&mut h, 0, 1, 0, HELPER);
    switch(&mut h, 1_000, 0, FOREIGN, 0);

    let foreign = h.explain(FOREIGN, 0, 1_000);
    assert_eq!(foreign.parts.len(), 1);
    assert_eq!(foreign.parts[0].work, ThreadWork::NotRecorded);
    let active = h.active(0, 1_000);
    assert_eq!(
      active
        .iter()
        .map(|t| (t.thread_id, t.running_ticks))
        .collect::<Vec<_>>(),
      [(HELPER, 1_000)]
    );
  }

  #[test]
  fn a_reused_thread_id_keeps_its_earlier_owner() {
    let mut h = history();
    switch(&mut h, 0, 0, 0, UI);
    leave(&mut h, 400, 0, UI, 0, STATE_TERMINATED, 0);
    let kind = EventKind::Owner {
      thread: UI,
      process: OTHER,
    };
    add(&mut h, 500, kind);
    switch(&mut h, 600, 0, 0, UI);
    switch(&mut h, 1_000, 0, UI, 0);

    assert_eq!(
      parts(&h, 0, 1_000),
      [
        (ThreadWork::NotRecorded, Actor::Itself, 600),
        (ThreadWork::Running, Actor::Itself, 400),
      ]
    );
  }

  fn owner(history: &mut ThreadHistory, time: i64, thread: u32, process: u32) {
    add(history, time, EventKind::Owner { thread, process });
  }

  #[test]
  fn a_thread_that_is_ready_before_anything_else_is_recorded() {
    let mut h = history();
    ready(&mut h, 100, 0, UI, true);
    ready(&mut h, 200, 0, UI, true);
    switch(&mut h, 1_000, 0, 0, UI);
    switch(&mut h, 1_050, 0, UI, 0);
    assert_eq!(
      parts(&h, 0, 1_050),
      [
        (ThreadWork::Ready, Actor::Itself, 900),
        (ThreadWork::NotRecorded, Actor::Itself, 100),
        (ThreadWork::Running, Actor::Itself, 50),
      ]
    );
  }

  #[test]
  fn an_earlier_thread_with_the_id_of_the_waker_explains_nothing() {
    // The explained interval ends with the wait, or before the ID was reused.
    for to in [900, 400] {
      let mut h = history();
      switch(&mut h, 0, 0, UI, 0);
      switch(&mut h, 100, 1, 0, HELPER);
      leave(&mut h, 300, 1, HELPER, 0, STATE_TERMINATED, 0);
      owner(&mut h, 500, HELPER, OTHER);
      switch(&mut h, 600, 1, 0, HELPER);
      ready(&mut h, 900, 1, UI, false);

      let found = parts(&h, 0, to);
      let not_recorded = (ThreadWork::NotRecorded, Actor::Itself, to.min(600));
      assert!(found.contains(&not_recorded), "{found:?}");
      let helper = Actor::Application(HELPER);
      assert!(found.iter().all(|part| part.1 != helper), "{found:?}");
    }
  }

  #[test]
  fn a_thread_with_a_reused_id_outlives_the_history_of_the_earlier_one() {
    // The new thread runs before the earlier one is dropped, or only after it.
    for runs_at in [12_000_000, 25_000_000] {
      let mut h = history();
      switch(&mut h, 0, 0, 0, FOREIGN);
      leave(&mut h, 1_000, 0, FOREIGN, 0, STATE_TERMINATED, 0);
      owner(&mut h, 11_999_999, FOREIGN, OWN);
      let mut is_running = false;
      for second in 12..=30 {
        let time = second * 1_000_000;
        switch(&mut h, time, 1, 0, 0);
        if time >= runs_at && !is_running {
          switch(&mut h, time, 0, 0, FOREIGN);
          is_running = true;
        }
      }
      let (_, to) = h.covered().unwrap();
      let work = h.explain(FOREIGN, to - 1_000, to).parts[0].work;
      assert_eq!(work, ThreadWork::Running, "{runs_at}");
    }
  }

  #[test]
  fn ended_threads_do_not_count_as_kept_history() {
    let mut h = history();
    for thread in 10..50 {
      switch(&mut h, 0, 0, 0, thread);
      leave(&mut h, 1, 0, thread, 0, STATE_TERMINATED, 0);
    }
    switch(&mut h, 20_000_000, 0, 0, UI);
    let kept = h.threads.values().map(|thread| thread.spans.len());
    assert_eq!(h.spans, kept.sum::<usize>());
  }

  #[test]
  fn an_owner_reported_late_applies_to_the_processors_too() {
    let mut h = history();
    leave(&mut h, 0, 0, UI, 10, 0, 0);
    switch(&mut h, 300, 0, 10, 11);
    owner(&mut h, 500, 10, SAME_USER);
    owner(&mut h, 500, 11, OTHER);
    switch(&mut h, 1_000, 0, 11, UI);
    assert_eq!(
      h.explain(UI, 0, 1_000).while_ready,
      ProcessorUse {
        application: 0,
        programs: vec![(SAME_USER, 300)],
        others: 700,
      }
    );
  }

  #[test]
  fn an_owner_reported_late_applies_to_what_was_already_seen() {
    let mut h = ThreadHistory::new(1_000_000);
    h.add_target(OWN);
    switch(&mut h, 0, 0, 0, UI);
    let kind = EventKind::Owner {
      thread: UI,
      process: OWN,
    };
    add(&mut h, 500, kind);
    switch(&mut h, 1_000, 0, UI, 0);
    assert_eq!(
      parts(&h, 0, 1_000),
      [(ThreadWork::Running, Actor::Itself, 1_000)]
    );
  }

  #[test]
  fn time_outside_the_history_is_reported_as_not_recorded() {
    let mut h = history();
    switch(&mut h, 0, 0, 0, UI);
    let end = 30_000_000;
    switch(&mut h, end, 1, 0, HELPER);

    let (from, to) = h.covered().unwrap();
    assert_eq!((from, to), (20_000_000, end));
    assert_eq!(
      parts(&h, from - 50, from + 100),
      [
        (ThreadWork::Running, Actor::Itself, 100),
        (ThreadWork::NotRecorded, Actor::Itself, 50),
      ]
    );
    assert_eq!(
      parts(&h, to, to + 10),
      [(ThreadWork::NotRecorded, Actor::Itself, 10)]
    );
  }

  fn capacity(history: &ThreadHistory) -> usize {
    let spans = history.threads.values().map(|t| t.spans.capacity());
    let runs = history.processors.iter().map(|p| p.runs.capacity());
    spans.chain(runs).sum()
  }

  #[test]
  fn a_very_busy_pc_shortens_the_history_instead_of_using_more_memory() {
    let mut h = history();
    h.max_spans = 1_000;
    // Far more than the limit within one second of events.
    for i in 0..20_000 {
      switch(&mut h, i * 10, 0, UI, FOREIGN);
      switch(&mut h, i * 10 + 5, 0, FOREIGN, UI);
      assert!(h.spans <= h.max_spans, "{}", h.spans);
      assert!(capacity(&h) <= 4 * h.max_spans, "{}", capacity(&h));
    }
    let (from, to) = h.covered().unwrap();
    assert!(from > 0 && to - from >= 2_000, "{}", to - from);
    let parts = h.explain(UI, from, to).parts;
    assert!(parts.iter().all(|p| p.work != ThreadWork::NotRecorded));
  }

  #[test]
  fn threads_that_become_quiet_give_their_memory_back() {
    let mut h = history();
    h.max_spans = 1_000;
    for burst in 0..50 {
      let (one, two) = (10 + burst * 2, 11 + burst * 2);
      for i in 0..1_000 {
        let time = i64::from(burst) * 10_000 + i * 10;
        switch(&mut h, time, 0, one, two);
        switch(&mut h, time + 5, 0, two, one);
      }
    }
    assert!(capacity(&h) <= 4 * h.max_spans, "{}", capacity(&h));
  }

  #[test]
  fn ready_time_names_the_programs_that_used_the_processors() {
    let mut h = history();
    // Before the thread is ready, and after it got a processor.
    switch(&mut h, 0, 0, 0, FRIEND);
    switch(&mut h, 0, 1, 0, UI);
    leave(&mut h, 100, 1, UI, HELPER, 0, 0);
    switch(&mut h, 200, 0, FRIEND, FOREIGN);
    switch(&mut h, 350, 1, HELPER, 0);
    switch(&mut h, 400, 0, FOREIGN, UI);
    switch(&mut h, 450, 1, 0, FRIEND);
    switch(&mut h, 500, 1, FRIEND, 0);

    let explanation = h.explain(UI, 0, 500);
    assert_eq!(
      explanation.while_ready,
      ProcessorUse {
        application: 250,
        programs: vec![(SAME_USER, 100)],
        others: 200,
      }
    );
    let part = h.explain(UI, 150, 250).while_ready;
    assert_eq!(
      (part.application, part.programs, part.others),
      (100, vec![(SAME_USER, 50)], 50)
    );
    let busy = h.explain(UI, 0, 100).while_ready;
    assert_eq!(busy, ProcessorUse::default(), "it ran the whole time");
  }

  #[test]
  fn an_idle_processor_is_not_used_by_another_program() {
    let mut h = history();
    // Windows reports these when a recording starts, once per processor.
    owner(&mut h, 0, 0, 0);
    leave(&mut h, 0, 0, UI, FOREIGN, 0, 0);
    switch(&mut h, 0, 1, 0, FRIEND);
    switch(&mut h, 200, 1, FRIEND, 0);
    switch(&mut h, 500, 0, FOREIGN, UI);

    assert_eq!(
      h.explain(UI, 0, 500).while_ready,
      ProcessorUse {
        application: 0,
        programs: vec![(SAME_USER, 200)],
        others: 500,
      }
    );
  }

  #[test]
  fn ready_time_of_a_thread_that_was_waited_for_counts_too() {
    let mut h = history();
    switch(&mut h, 0, 1, 0, FRIEND);
    switch(&mut h, 0, 0, UI, HELPER);
    leave(&mut h, 100, 0, HELPER, FOREIGN, 0, 0);
    switch(&mut h, 300, 0, FOREIGN, HELPER);
    ready(&mut h, 400, 0, UI, false);

    let explanation = h.explain(UI, 0, 400);
    let ready = (ThreadWork::Ready, Actor::Application(HELPER), 200);
    assert!(explanation.parts.contains(&ready.into()), "{explanation:?}");
    let expected = ProcessorUse {
      application: 0,
      programs: vec![(SAME_USER, 200)],
      others: 200,
    };
    assert_eq!(explanation.while_ready, expected);
  }

  #[test]
  fn only_the_largest_programs_are_named() {
    let mut h = history();
    leave(&mut h, 0, 0, UI, 0, 0, 0);
    let count = MAX_NAMED_PROGRAMS as u32 + 2;
    for i in 1..=count {
      let (thread, process) = (10 + i, 1_000 + i);
      h.add_named(process);
      add(&mut h, 0, EventKind::Owner { thread, process });
      switch(&mut h, 0, i as u16, 0, thread);
      switch(&mut h, i64::from(i) * 100, i as u16, thread, 0);
    }
    add(
      &mut h,
      1_000,
      EventKind::Owner {
        thread: 99,
        process: OTHER,
      },
    );

    let used = h.explain(UI, 0, 1_000).while_ready;
    let largest = (3..=count).rev();
    let largest = largest.map(|i| (1_000 + i, i64::from(i) * 100));
    assert_eq!(used.programs, largest.collect::<Vec<_>>());
    assert_eq!(used.others, 100 + 200);
  }
}
