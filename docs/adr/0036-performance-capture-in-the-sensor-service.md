# Performance Capture in the Windows Sensor Service

Status: proposed

Nothing described here is implemented. The maintainer chose the existing
sensor service as the host, PresentMon as a child process for frame capture,
and recording before launch as the answer to anti-cheat limits. The remaining
rules are proposed for review.
Tracked by [#3215](https://github.com/shm11C3/HardwareVisualizer/issues/3215)
and [#3216](https://github.com/shm11C3/HardwareVisualizer/issues/3216).
When accepted, this amends the scope of
[ADR 0029](0029-windows-sensor-service.md), which limits the service to
PawnIO-backed readings and keeps process data out of its interface.

## Context

[Performance Analysis](0035-performance-analysis-destination.md) needs thread
scheduling, disk I/O and frame events. On Windows these come from Event Tracing
for Windows (ETW), and starting a trace session needs permission that the
resident application does not normally have.

A probe on 2026-12-26 ran on one Windows 11 machine (build 26300) from an
unelevated process, under an account that belongs to Performance Log Users:

| Request | Result |
| --- | --- |
| System logger: context switches, thread wake-ups, disk I/O, hard faults | Denied, error 5 |
| Microsoft-Windows-Kernel-Process, Microsoft-Windows-Kernel-Disk | Denied, error 5 |
| Microsoft-Windows-DxgKrnl, Microsoft-Windows-DXGI | Events received, none lost |

Frame events were available, but Microsoft
[limits session control](https://learn.microsoft.com/en-us/windows/win32/etw/controlling-event-tracing-sessions)
to administrators, Performance Log Users and services running as LocalSystem,
LocalService or NetworkService. An ordinary account is in none of these groups,
so frame capture in the application would work only for some users.

Elevated runs on the same machine (Ryzen 7 7800X3D, one day) show that the
system logger can supply this evidence:

- **Timing:** against timestamps the test threads recorded themselves, the 95th
  percentile error was 0.02 ms for 50 ms sleeps, 0.01 ms for 40 ms lock waits
  and 2.0 ms for two threads sharing one core over 200 ms intervals. No event
  was lost at about 240,000 events per second.
- **Cost:** with other work using about a quarter of the CPU, all-core compute
  lost a median of 2.0% (0.3% between two runs without capture). A thread pair
  that only wakes each other, close to a worst case, lost 9.2% (-0.3% without).
- **Loss:** one all-core run lost events, and the cause is unknown. The same
  configuration lost none in 14 repeats, with other programs using 29 to 56% of
  the CPU. In a synthetic stream of about 800,000 events per second, loss
  appeared when the consumer was held up for 1.5 s (1 of 10 recordings) and was
  severe at 3 s with a small buffer pool. Extra normal-priority CPU load alone
  caused none.

PresentMon 2.6.1, which reads the same frame events, ran unelevated against a
Direct3D 11 test window that logged its own present times (RTX 5080):

- **Timing:** at 59 to 112 frames per second, the 95th percentile frame-time
  error was at most 0.002 ms, and every deliberate 50 ms stall was found.
- **Loss:** at about 6,700 frames per second its default event buffer
  overflowed. About 30% of those frames were missing, and in one of two runs
  so were 116 earlier frames recorded at normal speed. In a later run at about
  3,500 frames per second, a buffer of 8,192 instead of 2,048 reduced the
  missing frames from 1,414 of 7,487 to 2 of 7,406. PresentMon counts this
  overflow separately from the events and buffers that ETW reports as lost.
- **Cleanup:** stopping PresentMon by force left its trace session running.
  Stopping it by session name ended both within 50 ms.
- **Recording before launch:** a recording started by executable name, before
  the test window existed, captured it with the same accuracy.
- **Privilege:** started from a scheduled task as LocalService, it captured the
  same 1,085 of 1,089 frames as it did as LocalSystem, from a window in the
  signed-in user's session. As NetworkService it wrote no output; the reason
  was not investigated.

A throwaway service then started PresentMon as LocalService on the same machine,
with one or two runs of each case:

- **Privilege:** it captured a normal window and one running as administrator,
  also after every privilege except `SeChangeNotifyPrivilege` was removed.
- **PresentMon's filters:** by executable name it captured nothing from
  processes that existed before its trace session, even by 10 ms, because it
  cannot open another account's process to read its name. It accepts one PID,
  and with a PID it ignores every other process, even when a name is also given.
- **Selection in the service:** without a filter, the service looked up each new
  PID itself and kept the rows of the matching executable. This captured windows
  that were already open, that opened later, and all 12 opened around the start
  in each of two recordings. By name PresentMon captured 7 and 6 of 12.
- **Endings:** the service removed the trace session after a normal stop and
  after PresentMon was killed. When the service was killed, PresentMon ended
  with it, but the trace session stayed until the next start removed it.

Some anti-cheat software limits when a session can start. PresentMon's
developers [report](https://github.com/GameTechDev/PresentMon/issues/573) that
once EA AntiCheat is running, creating a session is denied, while a session
that already exists can still be used. We have not tested this.

## Decision

1. **The existing service owns every capture session.** Scheduler, disk and
   frame events share one owner and one clock (QPC). The application never
   starts a session itself and never elevates to do so.
2. **PresentMon captures frames, as a child process of the service.** The MSI
   installs one pinned PresentMon console executable in the protected
   application directory. The service checks its hash, starts it only for a
   recording and reads its output. PresentMon runs as LocalService, not with
   the service's own LocalSystem token, and with every privilege removed that
   it does not need. The service stops PresentMon by session name, and a job
   object ensures that the child cannot outlive the service. PresentMon's
   output format stays inside the service, so replacing it does not change the
   application interface.
3. **A caller can capture only its own processes.** The pipe admits every
   interactive user, which is enough for machine-level sensor facts but not for
   process activity. Before a capture, the service identifies the caller's
   token and requires the target process to have the same user and Windows
   session. An application that user started elevated still qualifies. A target
   is a PID plus its creation time, so a reused PID is rejected. Activity
   of other users' processes is reported only as an unnamed total.
4. **Recording can start before the application does.** The target is then an
   executable name, and the service applies the ownership check to each
   matching process when it appears. PresentMon runs without a process filter.
   The service looks up each process in its output, keeps the rows of processes
   that pass the check and discards all others at once. If Windows refuses a
   session, the capture is reported as refused, with advice to start recording
   before launching the application. The service does not keep an idle session
   to avoid the refusal.
5. **Anti-cheat support is claimed per tested game.** Other games with
   anti-cheat are shown as untested. The product does not hide its capture from
   anti-cheat software or try to bypass it.
6. **The interface stays typed.** Requests can start, read and stop a capture
   and choose from a fixed set of evidence families. They cannot carry provider
   GUIDs, trace flags, file paths, session names or PresentMon arguments. An
   executable name must be a plain file name.
7. **Raw events do not leave the service.** It reduces them to bounded evidence
   for the target, such as running, ready and waiting intervals, and returns
   that with its coverage and event-loss counts. It writes no trace file. The
   application owns Analysis Run history. A recording with any reported loss, or
   whose loss is unknown, is marked incomplete and never shown as complete.
   Loss includes frames that overflowed PresentMon's own buffer, which the
   service sets larger than the default.
8. **A capture ends with its owner.** One capture runs at a time on the machine,
   on its own connection. Disconnect, a missed read deadline, suspend, service
   stop or the maximum duration ends it. On start, the service also stops a
   session of its own fixed name left by a crash. It never stops another
   program's session.
9. **Capture must not weaken sensor monitoring.** It has its own threads and
   memory limit and never holds the sensor provider gate. The thread that
   receives events only copies them out; reduction runs on another thread, so
   that slow analysis is less likely to cause loss. With no capture running,
   the service has no trace session.

Without a compatible service, as in a portable installation, Performance
Analysis reports that capture is unavailable and other monitoring continues.

PresentMon is bundled rather than offered through
[External Component Setup](0024-external-component-setup.md). Unlike PawnIO, it
installs no driver, is not shared with other applications and is removed with
this one, so it is treated as a bundled library. Starting a recording remains
an explicit user action.

## Alternatives Considered

- **A separate capture service or worker.** It would isolate a capture crash
  from sensor readings, but adds a second privileged executable with its own
  installation, authentication, update and signing work. The PresentMon child
  needs no service registration or client authentication, because only the
  service starts it and reads its output. Reconsider a separate service if
  scheduler capture cannot meet decision 9.
- **Link PresentMon's C++ library into the service.** It allows full control of
  the session, including an idle one. It also puts about 6,000 lines of C++
  event parsing inside the LocalSystem process. Reconsider it if recording
  before launch does not work in practice.
- **Use Intel's PresentMon Service.** It adds a second privileged service, and
  its shared memory is readable by every authenticated user, which conflicts
  with decision 3.
- **Parse frame events ourselves.** Displayed frames, OpenGL and Vulkan need
  logic that PresentMon already maintains.
- **Keep an idle session from service start.** Recording could then start after
  an anti-cheat game. It would use kernel memory on every installation,
  including those that never record. PresentMon's developers measured 16 MiB
  for their session.
- **An elevated helper for each run.** It needs a UAC prompt per recording and
  the same authentication work.
- **Add users to Performance Log Users.** This changes a machine security group
  and, in the probe, still did not give access to scheduler or disk events.
- **Capture frames in the application and the rest in the service.** It has two
  session owners, and frames would fail for ordinary accounts.

## Consequences

- The service gains process-level data for the first time. Caller
  identification and the ownership check need a security review and tests with
  two real accounts.
- A PresentMon crash ends the frame capture but not sensor readings. Scheduler
  and disk capture still runs inside the service. SCM restarts the service only
  after its first two failures, so repeated crashes there would also stop CPU
  and motherboard readings. Event parsing must treat payloads as untrusted
  input.
- The product ships a third-party executable that a LocalSystem service starts.
  Running it as LocalService limits what a flaw in it could reach. Each update
  needs a new pinned hash, a check of its output format, and its license and
  third-party notices.
- PresentMon reports lost events only through `--track_etw_status`, which its
  help does not list. An update can remove it, and loss must never be shown as
  zero when it is unknown.
- PresentMon's output covers every program that draws, so rows of other programs
  reach the service before it discards them. Those programs also share
  PresentMon's buffer, and a very fast one could cause loss during the target's
  recording.
- Rows arrive about a second after the frame. A process that exits before its
  first row arrives cannot be checked, so its rows are discarded.
- With anti-cheat that refuses new sessions, a user who forgets to record first
  must restart the game. Recordings started before launch include startup and
  loading, which analysis must be able to exclude.
- A frame is at most 64 KiB, and the server waits 250 ms after each reply, so
  the current transport cannot carry an event stream. This is why reduction
  happens in the service.
- Applications that run as another user, including those started with different
  administrator credentials, cannot be analyzed.

## Required Before Acceptance

- Loss and overhead results with real benchmarks and games, and overhead on an
  idle machine. The compute result is at the 2% budget proposed in #3215, not
  clearly within it. The cause of the one lossy run is not required, provided
  that loss is detected and reported.
- Timing, loss and overhead on more than one machine.
- Frame capture with other graphics APIs, GPUs, frame generation and real
  games, including PresentMon's effect on game performance.
- PresentMon started as LocalService by the installed service, with its output
  read through a pipe, including for an elevated target. The throwaway service
  does not meet this.
- The ownership check on selected processes, including a process that exits
  early and a reused PID. The throwaway service compared only the executable
  name.
- The cost of reading PresentMon's output for every program.
- The anti-cheat compatibility check in #3215, including whether scheduler
  sessions are refused too.
- Access results from an account outside Performance Log Users.
