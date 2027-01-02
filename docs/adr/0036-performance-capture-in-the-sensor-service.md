# Performance Capture in the Windows Sensor Service

Status: accepted

Implementation status: no release can capture yet. Acceptance settles the
direction. It does not say that capture is ready for users: the open checks in
the checklist linked below are conditions for the release. If one of them fails,
the affected part is not released or this decision is revised.

This amends the scope of [ADR 0029](0029-windows-sensor-service.md), which
limits the service to PawnIO-backed readings and keeps process data out of its
interface.

- Measurements: [#3215](https://github.com/shm11C3/HardwareVisualizer/issues/3215)
- Required before release: [checklist](https://github.com/shm11C3/HardwareVisualizer/issues/3215#issuecomment-8099480033)
- Implementation: [#3216](https://github.com/shm11C3/HardwareVisualizer/issues/3216)
  and the [design doc](../design/performance-analysis.md#windows-capture-proposed)

## Context

[Performance Analysis](0035-performance-analysis-destination.md) needs thread
scheduling, disk I/O and frame events. On Windows these come from Event Tracing
for Windows (ETW), and Microsoft
[limits session control](https://learn.microsoft.com/en-us/windows/win32/etw/controlling-event-tracing-sessions)
to administrators, Performance Log Users and services running as LocalSystem,
LocalService or NetworkService. The resident application runs as an ordinary
user, so it cannot capture these events for everyone. In our probe, even an
account in Performance Log Users was denied scheduler and disk events.

Tests on one machine support the direction, but do not qualify it:

- An elevated process can capture scheduler events accurately enough to explain
  sub-second waits. The cost and the risk of losing events are not negligible.
- PresentMon, Intel's open-source frame capture tool, measured frame times
  accurately when a service started it as LocalService. This included a window
  running as administrator.
- PresentMon's own process filters miss targets when it runs under another
  account.

Some anti-cheat software limits when a session can start. PresentMon's
developers [report](https://github.com/GameTechDev/PresentMon/issues/573) that
once EA AntiCheat is running, creating a session is denied, while a session
that already exists can still be used. We have not tested this.

## Decision

1. **The existing service owns every capture session.** Scheduler, disk and
   frame events share one owner and one clock. The application never starts a
   session itself and never elevates to do so.
2. **PresentMon captures frames, as a child process of the service.** The MSI
   installs one pinned PresentMon executable in the protected application
   directory. It runs only during a recording, as LocalService with minimal
   privileges, and cannot outlive the service. Its output format stays inside
   the service. PresentMon does not report which thread presents a frame, so the
   service records the Present calls of the target itself for that purpose only.
3. **A caller can capture only its own processes.** The target must have the
   same user and Windows session as the caller. An application that user started
   elevated still qualifies. Activity of other users' processes is reported only
   as an unnamed total.
4. **Recording can start before the application does.** The target is then an
   executable name. The service, not PresentMon, selects matching processes,
   applies the ownership check to each and discards the rest. If Windows refuses
   a session, the capture is reported as refused, with advice to start recording
   before launching the application.
5. **Anti-cheat support is claimed per tested game.** Other games with
   anti-cheat are shown as untested. The product does not hide its capture from
   anti-cheat software or try to bypass it.
6. **The interface stays typed.** Requests can start, read and stop a capture
   and choose from a fixed set of evidence families. They cannot carry tracing
   configuration, file paths or PresentMon arguments.
7. **Raw events do not leave the service.** It returns bounded evidence for the
   target with its coverage and loss, and writes no trace file. A recording with
   any reported loss, or whose loss is unknown, is never shown as complete. The
   application owns Analysis Run history.
8. **A capture ends with its owner.** One capture runs at a time on the machine.
   It ends when the client disconnects, the system suspends, the service stops
   or the maximum duration passes. The service removes its own session after a
   crash and never stops another program's session.
9. **Capture must not weaken sensor monitoring.** It has its own threads and
   memory limit and never blocks sensor readings. With no capture running, the
   service has no trace session.

Without a compatible service, as in a portable installation, Performance
Analysis reports that capture is unavailable and other monitoring continues.

PresentMon is bundled rather than offered through
[External Component Setup](0024-external-component-setup.md). Unlike PawnIO, it
installs no driver, is not shared with other applications and is removed with
this one.

Nothing is recorded without an explicit user action: the user starts a recording,
or allows automatic recording for one chosen application (amended 2027-01-03).
Having to start each one was too much to ask, and a run from before a change
cannot be made up for later. The
[design](../design/performance-analysis.md#recording-without-starting-it-each-time-proposed)
holds the details.

## Alternatives Considered

- **A separate capture service.** It would isolate a capture crash from sensor
  readings, but needs its own installation, authentication, update and signing
  work. It would need the same check of the caller. Reconsider it if scheduler
  capture cannot meet decision 9, or if it turns out to work without the rights
  of LocalSystem, so that the split would also reduce privileges.
- **Link PresentMon's C++ library into the service.** It gives full control of
  the session, but puts a large C++ event parser inside the LocalSystem process.
  Reconsider it if recording before launch does not work in practice.
- **Use Intel's PresentMon Service.** It adds a second privileged service whose
  shared memory is readable by every authenticated user, which conflicts with
  decision 3.
- **Parse frame events ourselves.** Displayed frames, OpenGL and Vulkan need
  logic that PresentMon already maintains. A
  [comparison](https://github.com/shm11C3/HardwareVisualizer/issues/3215#issuecomment-8276210935)
  in one game found no clear cost of PresentMon that this would save.
- **Keep an idle session from service start.** Recording could then start after
  an anti-cheat game, but every installation would pay for its kernel memory,
  including those that never record.
- **An elevated helper for each run.** It needs a UAC prompt per recording and
  the same authentication work.
- **Add users to Performance Log Users.** This changes a machine security group
  and still did not give access to scheduler or disk events.
- **Capture frames in the application and the rest in the service.** It has two
  session owners, and frames would fail for ordinary accounts.

## Consequences

- The service handles process-level data for the first time, including rows of
  other programs that it must discard. The checks of the caller and of process
  ownership need a careful code review.
- Recording can slow the application that it measures. In
  [one game at a low resolution](https://github.com/shm11C3/HardwareVisualizer/issues/3215#issuecomment-8275524303),
  frames and threads together cost more than the proposed budget of 2%.
- A PresentMon crash ends the frame capture but not sensor readings. Scheduler
  and disk capture runs inside the service, so repeated crashes there would also
  stop CPU and motherboard readings.
- The product ships a third-party executable that a LocalSystem service starts.
  Each update needs a new pinned hash, a check of its output and loss reporting,
  and its license and third-party notices.
- With anti-cheat that refuses new sessions, a user who forgets to record first
  must restart the game. Recordings started before launch include startup and
  loading, which analysis must be able to exclude.
- Applications that run as another user, including those started with different
  administrator credentials, cannot be analyzed.
