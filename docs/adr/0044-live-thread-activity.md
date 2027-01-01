# Live Thread Activity

Status: proposed

Nothing described here is implemented. It depends on
[ADR 0036](0036-performance-capture-in-the-sensor-service.md), which is also
proposed, and must not be accepted before it.

## Context

The Live Process Table shows how much CPU a process uses, but not how that use
is spread. A process at 6% on a PC with 16 logical processors can be one thread
that fills a processor, or many threads that are nearly idle. Users want to open
a process and see which of its threads run on which processors now.

Windows records where a thread really ran only as context switch events, which
need the rights described in ADR 0036. An ordinary application can read which
processors a thread **may** use, but that does not tell where it ran.

[Performance Analysis](0035-performance-analysis-destination.md) needs the same
events for another question. It explains a recorded run against a goal. This view
only shows what happens now.

## Decision

1. **Live Thread Activity opens from a process in the Live Process Table.** It is
   a detail view of that process, not a sidebar destination. It shows
   observations and names no bottleneck.
2. **The sensor service records, with the recorder of ADR 0036.** There is one
   implementation of thread recording. This view adds one question to it: for how
   long each thread of the target ran on each logical processor in an interval.
3. **The user starts it, and it lives as long as the view is visible.** Opening
   the view starts the recording, and the view shows that it is recording. Closing
   it, leaving it or hiding the window stops the recording.
4. **The target is one process instance**, identified by its PID and creation
   time. Child processes are not included. The ownership check of ADR 0036 applies
   unchanged, so processes of other users are refused.
5. **Where a thread ran and where it may run are never mixed.** Permitted
   processors are shown as a separate property. When Windows does not disclose
   them, they are unavailable, not "all".
6. **Every value covers a stated interval.** A thread can switch processors
   thousands of times per second, so the view shows shares of an interval and not
   a single current processor. Events arrive up to about a second late, and the
   view says how old its data is. Time with lost events is marked as incomplete.
7. **Processors are grouped only by what Windows reports:** physical core,
   efficiency class and shared L3 cache. The view does not call a cache group a
   CCD, because a CCD can hold more than one.
8. **Other programs stay unnamed.** A processor shows the time used by the target
   and the time used by everything else.
9. **An Analysis Run has priority.** One recording runs at a time on the machine.
   Starting an Analysis Run in the application ends its live view. The view cannot
   start during a run, and says why.
10. **Nothing is saved.** The application keeps about the last minute in memory
    and drops it with the view.

The first version supports Windows with the sensor service. Without a compatible
service, the view says that thread recording is unavailable and how to get it.
On Linux and macOS the entry is not shown.

## Alternatives Considered

- **Show only what an ordinary application can read**, such as the CPU use, state
  and permitted processors of each thread. It needs no service, but does not
  answer where a thread ran. The maintainer chose to deliver both together.
- **Sample the current processor of each thread.** We found no documented Windows
  function that reports it for a thread of another process.
- **Make it a part of Performance Analysis.** That workflow starts from a goal and
  a recorded run, which is too much for a quick look at a process.
- **Send the events to the application.** ADR 0036 keeps raw events in the
  service, and its pipe cannot carry them.

## Consequences

- The recorder must keep the processor of each running interval. The measured
  cost of the prototype may not include this and has to be measured again.
- ADR 0036 selects a target by executable name. The service also has to accept a
  process instance.
- The service waits 250 ms after each reply and a reply holds at most 64 KiB. The
  application therefore asks about once per second, only for new time, and the
  service merges short intervals before it answers.
- Watching a process has a cost for that process. The prototype measured about 1%
  for a game-like load.
- Anti-cheat software can refuse the recording of a running game. Unlike an
  Analysis Run, a live view cannot be started before the process.

## Before acceptance

- ADR 0036 is accepted.
- On Windows, the time per processor agrees with a test program that fixes its
  threads to known processors, and with one whose threads move.
- The cost in the service and for the target is measured with the processor kept.
- A PC with more than 64 logical processors, or a replay of one, stays within the
  reply size.
