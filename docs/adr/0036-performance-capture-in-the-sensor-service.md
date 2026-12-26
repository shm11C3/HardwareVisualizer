# Performance Capture in the Windows Sensor Service

Status: proposed

Nothing described here is implemented. The maintainer chose the existing
sensor service as the host; the boundary rules below are proposed for review.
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

## Decision

1. **The existing service owns every capture session.** Scheduler, disk and
   frame events share one owner and one clock (QPC). The application never
   starts a session itself and never elevates to do so.
2. **A caller can capture only its own processes.** The pipe admits every
   interactive user, which is enough for machine-level sensor facts but not for
   process activity. Before a capture, the service identifies the caller's
   token and requires the target process to have the same user and Windows
   session. An application that user started elevated still qualifies. A target
   is a PID plus its creation time, so a reused PID is rejected. Activity
   of other users' processes is reported only as an unnamed total.
3. **The interface stays typed.** Requests can start, read and stop a capture
   and choose from a fixed set of evidence families. They cannot carry provider
   GUIDs, trace flags, file paths or session names.
4. **Raw events do not leave the service.** It reduces them to bounded evidence
   for the target, such as running, ready and waiting intervals, and returns
   that with its coverage and event-loss counts. It writes no trace file. The
   application owns Analysis Run history.
5. **A capture ends with its owner.** One capture runs at a time on the machine,
   on its own connection. Disconnect, a missed read deadline, suspend, service
   stop or the maximum duration ends it. On start, the service also stops a
   session of its own fixed name left by a crash. It never stops another
   program's session.
6. **Capture must not weaken sensor monitoring.** It has its own thread and
   memory limit and never holds the sensor provider gate. With no capture
   running, the service has no trace session.

Without a compatible service, as in a portable installation, Performance
Analysis reports that capture is unavailable and other monitoring continues.

## Alternatives Considered

- **A separate capture service or worker.** It would isolate a capture crash
  from sensor readings, but adds a second privileged executable with its own
  installation, authentication, update and signing work. Reconsider it if
  capture cannot meet decision 6.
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
- Capture runs inside the process that serves sensor readings. SCM restarts the
  service only after its first two failures, so repeated capture crashes would
  also stop CPU and motherboard readings. Event parsing must treat payloads as
  untrusted input.
- A frame is at most 64 KiB, and the server waits 250 ms after each reply, so
  the current transport cannot carry an event stream. This is why reduction
  happens in the service.
- Applications that run as another user, including those started with different
  administrator credentials, cannot be analyzed.

## Required Before Acceptance

- Scheduler timing accuracy, event loss and collection overhead, measured with
  an elevated run. The probe above measured access only.
- Frame capture compared with a reference tool, and the anti-cheat
  compatibility check in #3215.
- Access results from an account outside Performance Log Users.
