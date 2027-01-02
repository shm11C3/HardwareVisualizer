//! The `Present` calls of the target, to find the thread that presented a frame.
//!
//! PresentMon does not report that thread. Its rows end when the call does, so a
//! row and a call are matched by time.

use std::collections::{HashMap, VecDeque};
use std::time::Duration;

/// Ten seconds at 6,500 calls per second.
const MAX_CALLS: usize = 65_536;
/// A call can start inside another one of the same thread, but not this often.
const MAX_NESTED: usize = 8;
/// PresentMon takes its time in another trace session. In a test with 1,154 rows,
/// the two differed by at most 5.2 µs, and the next call of the same swap chain was
/// at least 244 µs away.
const TOLERANCE: Duration = Duration::from_micros(50);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct PresentEvent {
  pub(super) time: i64,
  pub(super) process: u32,
  pub(super) thread: u32,
  pub(super) kind: PresentEventKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PresentEventKind {
  Start { swap_chain: u64 },
  End,
}

struct Call {
  ended_at: i64,
  process: u32,
  swap_chain: u64,
  thread: u32,
}

pub(super) struct PresentCalls {
  tolerance: i64,
  /// The process and swap chain of the calls that each thread has not ended.
  open: HashMap<u32, Vec<(u32, u64)>>,
  /// In the order in which they ended.
  ended: VecDeque<Call>,
  /// Every event up to this time was added.
  reached: i64,
}

impl PresentCalls {
  pub(super) fn new(qpc_frequency: i64) -> Self {
    Self {
      tolerance: (TOLERANCE.as_secs_f64() * qpc_frequency as f64) as i64,
      open: HashMap::new(),
      ended: VecDeque::new(),
      reached: i64::MIN,
    }
  }

  pub(super) fn add(&mut self, event: PresentEvent) {
    let open = self.open.entry(event.thread).or_default();
    match event.kind {
      PresentEventKind::Start { swap_chain } => {
        if open.len() >= MAX_NESTED {
          open.clear();
        }
        open.push((event.process, swap_chain));
      }
      PresentEventKind::End => {
        let call = open.pop().filter(|(process, _)| *process == event.process);
        if let Some((process, swap_chain)) = call {
          if self.ended.len() >= MAX_CALLS {
            self.ended.pop_front();
          }
          self.ended.push_back(Call {
            ended_at: event.time,
            process,
            swap_chain,
            thread: event.thread,
          });
        }
      }
    }
  }

  pub(super) fn reach(&mut self, time: i64) {
    self.reached = self.reached.max(time);
  }

  /// Whether every call that can belong to a row with this end is known.
  pub(super) fn has_reached(&self, row_end: i64) -> bool {
    self.reached > row_end.saturating_add(self.tolerance)
  }

  /// `None` without a matching call, or when different threads made them.
  pub(super) fn thread(
    &self,
    process: u32,
    swap_chain: u64,
    row_end: i64,
  ) -> Option<u32> {
    let first = row_end.saturating_sub(self.tolerance);
    let last = row_end.saturating_add(self.tolerance);
    let start = self.ended.partition_point(|call| call.ended_at < first);
    let mut threads = self
      .ended
      .range(start..)
      .take_while(|call| call.ended_at <= last)
      .filter(|call| (call.process, call.swap_chain) == (process, swap_chain))
      .map(|call| call.thread);
    let thread = threads.next()?;
    threads.all(|other| other == thread).then_some(thread)
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  const GAME: u32 = 100;
  const CHAIN: u64 = 0xA0;

  /// One tick is a microsecond.
  fn calls() -> PresentCalls {
    PresentCalls::new(1_000_000)
  }

  fn start(calls: &mut PresentCalls, time: i64, thread: u32, swap_chain: u64) {
    calls.add(PresentEvent {
      time,
      process: GAME,
      thread,
      kind: PresentEventKind::Start { swap_chain },
    });
  }

  fn end(calls: &mut PresentCalls, time: i64, thread: u32) {
    calls.add(PresentEvent {
      time,
      process: GAME,
      thread,
      kind: PresentEventKind::End,
    });
  }

  fn call(calls: &mut PresentCalls, time: i64, thread: u32, swap_chain: u64) {
    start(calls, time - 10, thread, swap_chain);
    end(calls, time, thread);
  }

  #[test]
  fn a_row_belongs_to_the_call_that_ended_with_it() {
    let mut calls = calls();
    call(&mut calls, 1_000, 1, CHAIN);
    call(&mut calls, 2_000, 2, CHAIN);
    assert_eq!(calls.thread(GAME, CHAIN, 1_005), Some(1));
    assert_eq!(calls.thread(GAME, CHAIN, 1_995), Some(2));
    assert_eq!(
      calls.thread(GAME, CHAIN, 1_500),
      None,
      "not the nearest one"
    );
  }

  #[test]
  fn another_swap_chain_or_process_does_not_match() {
    let mut calls = calls();
    call(&mut calls, 1_000, 1, CHAIN);
    call(&mut calls, 1_001, 2, CHAIN + 1);
    assert_eq!(calls.thread(GAME, CHAIN, 1_000), Some(1));
    assert_eq!(calls.thread(GAME, CHAIN + 1, 1_000), Some(2));
    assert_eq!(calls.thread(GAME + 1, CHAIN, 1_000), None);
  }

  #[test]
  fn several_matching_calls_name_a_thread_only_if_they_share_it() {
    let mut calls = calls();
    call(&mut calls, 1_000, 1, CHAIN);
    call(&mut calls, 1_020, 1, CHAIN);
    assert_eq!(calls.thread(GAME, CHAIN, 1_010), Some(1));
    call(&mut calls, 1_030, 2, CHAIN);
    assert_eq!(calls.thread(GAME, CHAIN, 1_010), None);
  }

  #[test]
  fn a_call_inside_another_one_ends_first() {
    let mut calls = calls();
    start(&mut calls, 0, 1, CHAIN);
    start(&mut calls, 10, 1, CHAIN + 1);
    end(&mut calls, 1_000, 1);
    end(&mut calls, 2_000, 1);
    assert_eq!(calls.thread(GAME, CHAIN + 1, 1_000), Some(1));
    assert_eq!(calls.thread(GAME, CHAIN, 2_000), Some(1));
    assert_eq!(calls.thread(GAME, CHAIN, 1_000), None);
  }

  #[test]
  fn an_end_without_its_start_is_not_a_call() {
    let mut calls = calls();
    end(&mut calls, 1_000, 1);
    assert_eq!(calls.thread(GAME, 0, 1_000), None);

    // The ID of a thread that ended in a call now belongs to another process.
    start(&mut calls, 2_000, 1, CHAIN);
    calls.add(PresentEvent {
      time: 3_000,
      process: GAME + 1,
      thread: 1,
      kind: PresentEventKind::End,
    });
    assert_eq!(calls.thread(GAME, CHAIN, 3_000), None);
    assert_eq!(calls.thread(GAME + 1, CHAIN, 3_000), None);
  }

  #[test]
  fn a_row_waits_for_every_call_that_can_match_it() {
    let mut calls = calls();
    assert!(!calls.has_reached(0));
    calls.reach(1_050);
    assert!(!calls.has_reached(1_000));
    calls.reach(1_051);
    assert!(calls.has_reached(1_000));
    calls.reach(900);
    assert!(calls.has_reached(1_000));
  }

  #[test]
  fn the_number_of_calls_is_limited_at_any_rate() {
    let mut calls = calls();
    for i in 0..MAX_CALLS as i64 + 10 {
      call(&mut calls, i * 1_000, 1, CHAIN);
      start(&mut calls, i, 2, CHAIN);
    }
    assert_eq!(calls.ended.len(), MAX_CALLS);
    assert!(calls.open[&2].len() <= MAX_NESTED);
    assert_eq!(calls.thread(GAME, CHAIN, 9_000), None);
    assert_eq!(calls.thread(GAME, CHAIN, 10_000), Some(1));
  }
}
