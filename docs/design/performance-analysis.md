# Performance Analysis Design

Status: agreed product direction; implementation and measurement qualification
pending. The previous working name in [#3214](https://github.com/shm11C3/HardwareVisualizer/issues/3214)
and its related issues was Performance Insight. The product name is
**Performance Analysis** (Japanese: パフォーマンス分析). The terms are defined
in [CONTEXT.md](../../CONTEXT.md#performance-analysis); the destination decision
is [ADR 0035](../adr/0035-performance-analysis-destination.md).

## Why

HardwareVisualizer can already tell users what is happening now and how
hardware and process readings changed over time. Those observations do not
necessarily tell them why a workload is slow or what change would improve it.
For example, a PC can appear underutilized while its critical thread is
blocked, a CPU benchmark can have high usage while clocks are limited, and a
game can miss its frame budget despite apparent CPU or GPU headroom.

Performance Analysis is the third performance-oriented core capability, beside
live monitoring and historical analysis. It turns a user's performance
question into a measurable improvement exercise, rather than another
utilization chart or a generic list of upgrade recommendations.

| Capability | Question it answers | Time and subject |
| --- | --- | --- |
| Performance Screen | What is the machine doing now? | Current readings and short-window Usage Graphs |
| System Specifications Screen | What hardware and configuration are available? | Machine and device facts |
| Insights Screen | What happened during this period? | Archived hardware and process observations |
| Performance Analysis Screen | What limits this workload's outcome, and did a change help? | An explicitly recorded Analysis Run and comparable runs |

## Product claim

The same workflow must serve all three initial user goals:

| User question | Outcome | What the analysis needs to explain |
| --- | --- | --- |
| Why is an application slow even though the PC looks idle? | Observed operation or response latency | Running, runnable and blocked intervals, resource waits and contention that are relevant to the symptom |
| How can I improve my benchmark score? | Score, throughput or completion time | Throughput limits, effective clocks, thermal/power constraints, competing work and test-condition differences when the evidence supports them |
| How can I increase FPS or reduce stutter? | Application and displayed FPS, frame-time distribution and frame-budget misses | Rendering and scheduling pressure, presentation constraints, capacity pressure and discrete frame-time spikes when the evidence supports them |

The product does not promise to discover an arbitrary application's internal
critical path or every possible bottleneck. When the operation's boundary or
outcome cannot be observed, a user-marked symptom interval can anchor an
investigation, but the app must not invent a response-time measurement.

## One workflow, not three tools

```mermaid
flowchart LR
  A["Select application and goal"] --> B["Record an Analysis Run"]
  B --> C["Inspect outcome and evidence"]
  C --> D["Consider bottleneck hypotheses"]
  D --> E["Test one user-controlled change"]
  E --> F["Compare equivalent runs"]
  F -->|Revisit goal if needed| C
```

Users can enter the workspace without prior history, start and stop a
recording explicitly, inspect saved Analysis Runs, and revisit comparisons.
The recording lifecycle is independent of navigation: leaving the screen
does not silently end a recording, and opening the screen does not start one.
The active recording remains identifiable and controllable when the user
visits another destination.

The workspace owns the goal, recording, outcome, evidence, suggested next
experiment and comparison. These are parts of one experience, not separate
sidebar destinations. Performance Screen, Live Process Table, Process
Insight, Workload Periods and Insight Snapshot may offer contextual navigation
to this same workspace; they do not each implement another analysis engine.
If a Workload Period supplies a starting context, its minute-level,
threshold-derived interval remains distinct from the Analysis Run's recorded
interval. Cooling Insight and Hardware Change retain their existing historical
thermal semantics. The walkthroughs attached to issue #3214 show illustrative
outcomes, not final UI or measured performance.

## Evidence and uncertainty

Separate the meaning of a measurement from the strength of a diagnosis.

- **Observed:** a provider reported an event, duration, reading or outcome,
  with an identified workload/device, timebase, scope and coverage.
- **Supported hypothesis:** the relevant observation is attributable to the
  workload and relates to a measured symptom or goal; competing explanations
  and missing evidence are visible.
- **Experimentally supported:** equivalent repeated runs with one
  user-controlled change show a change in the outcome beyond observed run
  variability. This supports the intervention in that tested context rather
  than proving universal causality.
- **Indeterminate:** the evidence is unavailable, incomplete, ambiguous or
  cannot be associated with the outcome. Preserve any trustworthy
  observations without manufacturing an explanation.

These are distinctions in product language, not a universal provider-status
model or uncalibrated confidence percentage. A detected thermal or power
limit may be normal; a busy worker may not be on the critical path; low total
CPU usage is not proof of spare capacity. Recommendations are hypotheses to
test, not prescriptions to replace hardware. Show the outcome and remaining
goal gap, not an invented percentage of bottleneck responsibility.

## Data and responsibility boundaries

The Hardware Archive and existing hardware providers supply context. Minute
averages cannot establish sub-second stalls or individual frame times.
Analysis Runs need appropriately resolved, synchronized measurements and
identity over the interval. Candidate evidence families include scheduler and
I/O events, application/frame outcome events, device limit signals, memory
pressure and qualified counters. A timestamp, source, subject and loss or
availability indication matter as much as the value.

- Core owns Tauri-independent collection, platform/provider access, facts,
  evidence processing and persistence. Reuse existing collectors rather than
  creating redundant readers for their facts.
- The App owns explicit recording lifecycle coordination with Core, IPC and
  presentation conversion; the frontend owns the interaction and view state.
  Navigation and rendering demand are separate from active recording demand.
  Follow [Backend Architecture](../architecture/backend.md) and frontend
  boundaries; no new crate or IPC contract is committed here.
- Analysis data stays local (DP-01). Collect only data necessary for the
  chosen run, minimize retained identifiers, and bound recording/retention
  cost. No raw request payloads, application content, or outbound diagnostic
  event stream are part of the product claim.
- New persisted families are native-only under
  [ADR 0030](../adr/0030-native-only-persistence-for-new-families.md). Analysis
  Run history needs its own persistence contract and deletion/retention policy.
  Run history is integral to the complete workflow; if the authoritative
  database cannot support the new family, the workspace remains reachable but
  reports its native-database requirement before capture, distinctly from a
  read failure or empty history. Do not start conversion automatically.
  Contextual entry points report the same requirement; existing monitoring
  and history keep their current behavior.
- Hardware capability and authorization differ by platform, device and driver.
  Explicit user consent is required for capture, optional components or
  elevation as applicable; do not start privileged work on navigation. Where
  signals are missing, keep useful partial evidence and make the limitation
  visible (DP-02/03/04/05/06/11).

## Decisions that depend on measurement

The initial Windows x64 qualification scope proposed in
[#3215](https://github.com/shm11C3/HardwareVisualizer/issues/3215) is a
research target, not a support guarantee. ETW and PresentMon are candidates for
the needed thread, I/O and frame evidence. Neither is a selected implementation
or a substitute for the existing collectors. The CPU/GPU provider paths,
memory-residency attribution, timing correctness, permission and packaging
choices, licenses and anti-cheat compatibility remain to be qualified.
Linux and macOS monitoring are unaffected; analysis capability and parity
must follow verified evidence, not the presence of a UI.

[ADR 0036](../adr/0036-performance-capture-in-the-sensor-service.md) proposes the
Windows sensor service as the capture owner, with PresentMon as its child
process for frame events. [Windows capture](#windows-capture-proposed) holds the
details.

Before choosing classifier thresholds or claiming an accuracy percentage,
validate measurement error, loss, workload attribution, per-class precision
and recall, the rate of indeterminate results, and collection overhead using
controlled workloads and relevant real machines. The monitor cannot distort
the result it asks users to improve. Detailed test procedures, candidate
thresholds and evidence matrices belong in #3215 and the eventual verification
artifacts, rather than in this concept document.

## Windows capture (proposed)

These details implement
[ADR 0036](../adr/0036-performance-capture-in-the-sensor-service.md), which owns
the decisions. Nothing here is implemented. The measurements behind them are in
[#3215](https://github.com/shm11C3/HardwareVisualizer/issues/3215).

**Running PresentMon**

- The service checks the pinned executable's hash, then starts it from the
  protected application directory with a LocalService token from which every
  unneeded privilege is removed. Ordinary users cannot write to that directory,
  so they cannot swap the file between the check and the start.
- PresentMon is in a job object from the start, so it ends with the service. It
  inherits only its output pipes.
- The service stops it by stopping its trace session by name. A trace session
  can outlive both processes, so on start the service removes one left under its
  own fixed name.

**Selecting the target**

- PresentMon runs without a process filter. Under LocalService its name filter
  misses processes that started before its session, and its PID filter accepts
  only one process.
- The service identifies the caller from its pipe token. For each new PID in the
  output it checks the executable name, user and Windows session, and discards
  rows of every other process at once.
- The service keeps a handle to each checked process open while recording, so
  Windows cannot reuse its PID. It also discards rows that start before the
  process was created, which belong to an earlier process with the same PID.
- Rows arrive about a second after the frame, so live values lag by that much. A
  process that exits before its first row arrives may be impossible to check.
  Its rows are discarded and counted, never attributed by name.
- An executable name in a request must be a plain file name.

**Reporting frame rates**

- In the one game tested with DLSS frame generation at 2x, PresentMon wrote two
  rows per application frame and labelled both as application frames, even with
  `--track_frame_type`. Counting rows would double the application's frame rate,
  and percentiles over all rows would describe neither rate.
- Application and displayed frame rates are therefore separate results. When
  generated frames cannot be told apart, the application's rate is reported as
  unknown, not as the row count.
- How to tell them apart is open. Short and long rows alternated in that game,
  which is not enough for a general rule.

**Detecting loss**

- ETW's lost events and buffers, and frames that overflowed PresentMon's own
  buffer, are separate counts. All of them count as loss.
- PresentMon reports them only through `--track_etw_status`, which its help does
  not list. If an update removes it, loss is unknown, not zero.
- The service sets PresentMon's buffer larger than the default. Every program
  that draws shares it, so a very fast one can cause loss for the target.

**Processing and transport**

- The thread that receives events only copies them out. Reduction to intervals
  such as running, ready and waiting happens on another thread, so that slow
  analysis is less likely to cause loss.
- Capture never holds the sensor provider gate.
- Event payloads are untrusted input. SCM restarts the service only after its
  first two failures, so repeated crashes would also stop sensor readings.
- A frame of the service's pipe protocol is at most 64 KiB, and the server waits
  250 ms after each reply. It cannot carry an event stream, which is why
  reduction happens in the service.
- A capture uses its own connection. A missed read deadline ends it.

## Release and non-goals

The three goals, evidence-backed recommendations, equivalent-run comparison,
integrated workspace and real-hardware release qualification are one
release-blocking feature set. Incremental PRs are expected; a public
advice-only or visualization-only MVP is not the target.

The release may be called complete only when the advertised support scope
and three end-to-end workflows are qualified, missing evidence and errors are
handled honestly, privacy and collection overhead are verified, and the
localized workflow is usable. See
[#3223](https://github.com/shm11C3/HardwareVisualizer/issues/3223).
The scope does not include automatic tuning, voltage or clock modification,
process termination, or a duplicate real-time dashboard. More benchmarking
adapters and hardware coverage can be evaluated by the same product claim
once the verified initial feature is complete.
