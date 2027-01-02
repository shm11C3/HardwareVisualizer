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

| Capability                   | Question it answers                                         | Time and subject                               |
| ---------------------------- | ----------------------------------------------------------- | ---------------------------------------------- |
| Performance Screen           | What is the machine doing now?                              | Current readings and short-window Usage Graphs |
| System Specifications Screen | What hardware and configuration are available?              | Machine and device facts                       |
| Insights Screen              | What happened during this period?                           | Archived hardware and process observations     |
| Performance Analysis Screen  | What limits this workload's outcome, and did a change help? | A recorded Analysis Run and comparable runs    |

## Product claim

The same workflow must serve all three initial user goals:

| User question                                             | Outcome                                                                        | What the analysis needs to explain                                                                                                            |
| --------------------------------------------------------- | ------------------------------------------------------------------------------ | --------------------------------------------------------------------------------------------------------------------------------------------- |
| Why is an application slow even though the PC looks idle? | Observed operation or response latency                                         | Running, runnable and blocked intervals, resource waits and contention that are relevant to the symptom                                       |
| How can I improve my benchmark score?                     | Score, throughput or completion time                                           | Throughput limits, effective clocks, thermal/power constraints, competing work and test-condition differences when the evidence supports them |
| How can I increase FPS or reduce stutter?                 | Application and displayed FPS, frame-time distribution and frame-budget misses | Rendering and scheduling pressure, presentation constraints, capacity pressure and discrete frame-time spikes when the evidence supports them |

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

## Recording without starting it each time (proposed)

An answer that needs a recording on every occasion asks too much. Users forget to start it, and
after a change it is too late to record the time before. So there are three ways in, and each asks
for more than the one before:

| Way in                                              | What the user does             | What it gives                                                     |
| --------------------------------------------------- | ------------------------------ | ----------------------------------------------------------------- |
| Applications that recently used much of the CPU/GPU | Nothing                        | Candidates to analyze. Usage alone does not name a limit          |
| Automatic recording                                 | Allows it once per application | An answer after ordinary use, and runs from before a later change |
| [A planned series](#comparing-runs-proposed)        | Records each run as asked      | A confirmed difference                                            |

- **Nothing is recorded before the user allows it**, for one chosen application at a time. The
  permission can be taken back, and the screen lists every application that has one. Recording
  every application would include ones that the user never asked about.
- **Before the permission, the application says what it means:** what is recorded, and that a
  game with anti-cheat is untested unless it was tested.
- A run starts when the allowed application starts while HardwareVisualizer is running. It ends
  with the application or at the time limit of a capture. It is as visible as any other
  recording and can be stopped.
- **Automatic recording may not work for games with anti-cheat.** It starts after the game, and some
  anti-cheat software [denies a capture](../adr/0036-performance-capture-in-the-sensor-service.md)
  from then on. The application shows this beside the permission, with the advice to start a
  recording before the game. It does not keep a capture running just in case.
- Only one capture runs at a time, and one that the user starts goes first.
- **Automatic runs have a limited lifetime.** Runs that the user started are kept until the user
  deletes them.
- **They can be compared, never confirmed.** Nobody kept the conditions equal. An automatic run
  gets no place in a planned series.
- **The application notices changes of the PC itself**, such as a new graphics driver, because
  every run keeps its environment. It can then offer the runs from before and after. It cannot
  read the settings of a game or the scene that was played.

**Asking about the settings.** A question during or right after a game is a nuisance, and nobody
remembers whether a scene was the same two weeks ago. So the application asks as little as it can:

- **It asks only on the screen of the comparison**, when the user opens it. There is no
  notification.
- **It asks one question: did you change the graphics settings in between?** A change that one
  made is easier to remember than whether everything was the same. The answer is kept, so it is
  asked once.
- **It does not ask about the scene.** It states the workload of an automatic run as ordinary
  use, so such runs match each other and never a run of a named scene. Different scenes then
  show up as variation between the runs, and a large variation gives "undecided".
- **It does not ask about the version**, but reads it from the executable.

| Answer                  | What the user sees                                                            |
| ----------------------- | ----------------------------------------------------------------------------- |
| Not changed             | The difference with its interval, never as confirmed                          |
| Changed                 | The values only, and that the effects of the two changes cannot be told apart |
| Not known, or no answer | The values only                                                               |

A game that gets heavier as the user advances can look like the effect of a new driver. The
comparison says so beside every difference between automatic runs.

Open questions:

- How reliable the version of the executable is. A game can be updated without changing it
- The cost and the size of recordings up to the time limit. Only short ones were measured
- Which part of a longer use to record, and how long to keep automatic runs

## Evidence and uncertainty

Separate the meaning of a measurement from the strength of a diagnosis.

- **Observed:** a provider reported an event, duration, reading or outcome,
  with an identified workload/device, timebase, scope and coverage.

An answer about the cause has one of four certainty levels. The evidence decides
the level, not a score:

- **Confirmed:** equivalent repeated runs with one user-controlled change show a
  change in the outcome beyond observed run variability. This confirms the effect
  in that tested context rather than proving universal causality.
- **Likely:** the evidence supports a hypothesis and rules out the causes it is
  easily confused with.
- **Possible:** the evidence supports a hypothesis, but another cause remains that
  it cannot rule out. All of them are shown.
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
research target, not a support guarantee. ETW and PresentMon supply the thread,
I/O and frame evidence. They do not replace the existing collectors. The CPU/GPU
provider paths, memory-residency attribution, timing correctness, permissions,
packaging, licenses and anti-cheat compatibility still have to be qualified
before the release.
Linux and macOS monitoring are unaffected; analysis capability and parity
must follow verified evidence, not the presence of a UI.

[ADR 0036](../adr/0036-performance-capture-in-the-sensor-service.md) selects them,
with the Windows sensor service as the capture owner and PresentMon as its child
process for frame events. [Windows capture](#windows-capture-proposed) holds the
details.

Before choosing classifier thresholds or claiming an accuracy percentage,
validate measurement error, loss, workload attribution, per-class precision
and recall, the rate of indeterminate results, and collection overhead using
controlled workloads and relevant real machines. The monitor cannot distort
the result it asks users to improve. This document holds the rules that turn
evidence into an answer. Detailed test procedures, candidate thresholds and
measured results belong in #3215 and the eventual verification artifacts.

## Analysis logic for the frame rate goal (proposed)

This section covers one Analysis Goal: why an application misses its target
frame rate. Nothing here is implemented. The measurements behind it are in
[#3215](https://github.com/shm11C3/HardwareVisualizer/issues/3215#issuecomment-8113089684).

Correct frame times do not make a correct diagnosis. In controlled loads, CPU
work, waiting for another thread, and two kinds of frame cap gave the same frame
values. The rules below therefore say what each value proves, what it does not
prove, and when the answer is that the cause cannot be determined.

[Recordings of one real game](https://github.com/shm11C3/HardwareVisualizer/issues/3215#issuecomment-8249169865)
showed three traps that the rules must avoid:

- **An average hides a mix.** One run had a GPU share of 89%, but its slow
  frames were not slow because of more GPU work. Another run at 66% was held by a
  cap, and a third at 68% was not.
- **Threads look busy when the GPU is the limit.** They ran for 98% of the frame in
  the two runs that the GPU limited.
- **A setting is not evidence.** A cap of 30 fps in the game's own settings had no
  effect.

### From observation to answer

1. **Check that the run can answer the question.** If it cannot, stop here and
   say what is missing.
2. **Describe the outcome.** The target frame rate gives a budget for each
   frame. The run meets it, misses it in most frames, or misses it in some. If it
   meets the target, stop here: "target met" is the answer, and there is no limit
   to explain. It has no certainty level.
3. **State the facts** for the slow frames, and for the ordinary frames of the
   same run. Judge each frame first and then count. Never judge the average of the
   run.
4. **Judge each hypothesis.** Every one is judged, so more than one can be
   supported:
   - **Supported:** everything it needs was measured and is met.
   - **Contradicted:** something it needs was measured and is clearly not met.
   - **Undecided:** neither. Evidence is missing, or a value lies in between.
5. **Give the certainty level** that follows from these judgements.
6. **Suggest one change to try** that best separates the hypotheses that remain.
   This is optional. The answer is complete without it, and the application never
   changes a setting itself.
7. **Compare runs** if the user made the change. Only this step can show that a
   change helped, so only it can lead to "confirmed".

When only some frames miss the budget, a hypothesis needs a contrast: its facts
must be clearly more common in the slow frames than in the ordinary ones. A
condition that is present all the time does not explain an occasional spike.

Compare GPU busy time in milliseconds here, not only as a share. When it is equal in
the slow and the ordinary frames, more GPU work is not why the slow frames took
longer, and GPU work is contradicted as the cause of the difference. The GPU can
still limit the ordinary frames, so the answer names both.

### What each observation proves

| Observation                            | Proves                                                           | Does not prove                                                                                                                                                                                    |
| -------------------------------------- | ---------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| GPU busy for nearly the whole frame    | The GPU had no free time in that frame                           | That the work belonged to this application. In [the measurements](https://github.com/shm11C3/HardwareVisualizer/issues/3215#issuecomment-8113089684), another program's work raised the value too |
| GPU busy for a small part of the frame | The GPU spent little of that frame on this application's work    | That the GPU was free, or that the CPU was the limit                                                                                                                                              |
| Long time before `Present` (`CPUBusy`) | The application had not presented yet                            | Any CPU load. Sleeping, a frame cap and waiting for the GPU are included                                                                                                                          |
| Long time inside `Present` (`CPUWait`) | The application was held in `Present`                            | Whether the GPU queue, VSync or a cap held it                                                                                                                                                     |
| Short time inside `Present`            | The application was not held in `Present`                        | That it did not wait for the GPU. A game that the GPU limited spent only 0.1 ms there                                                                                                             |
| Zero for every GPU value               | Nothing. PresentMon writes zero when it saw no GPU work          | An idle GPU                                                                                                                                                                                       |
| Render thread running                  | The thread occupied a logical processor                          | Useful work. A cap or a driver can busy-wait                                                                                                                                                      |
| Render thread waiting                  | The thread could not continue                                    | The reason. The thread that woke it is a separate observation                                                                                                                                     |
| The threads that wake it are running   | Those threads occupied logical processors                        | A CPU limit. The same is seen when the GPU is the limit                                                                                                                                           |
| The thread that woke the render thread | Which thread to look at next, when it belongs to the application | The reason, when it belongs to another program. The desktop compositor woke the thread after GPU work and after VSync                                                                             |
| Render thread ready but not running    | It waited for a processor                                        | Which program should be closed                                                                                                                                                                    |
| A frame cap in the settings            | Nothing until the frame times show it                            | That the cap works                                                                                                                                                                                |
| Low total CPU usage                    | Nothing about this frame                                         | Spare capacity. One thread can be the limit                                                                                                                                                       |
| A thermal or power limit signal        | The device limited itself                                        | An effect on the frame rate                                                                                                                                                                       |

Never subtract GPU busy time from frame time and call the rest CPU time.

### Hypotheses

"Free GPU time" below needs two observations: the GPU was busy for a small part of
the frame, and other programs did little GPU work around it. Without the second
one, it is not established.

Each hypothesis needs all of its evidence in the slow frames. Evidence against
it is always shown, even when the hypothesis is supported.

The GPU work of other programs is the exception. It is known only for intervals of
about 100 ms, so it is judged for the intervals that contain the slow frames. When
another program did substantial GPU work in an interval that mixes slow and
ordinary frames, the evidence cannot say which of them it delayed. GPU work of this
application then stays undecided, so both GPU hypotheses are shown as possible.
When other programs did little GPU work in the interval, this problem does not
arise.

| Hypothesis                          | Needs                                                                                                                            | Evidence against it                                                                   | Easily confused with           | Experiment                                                                                                                                               |
| ----------------------------------- | -------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------- | ------------------------------ | -------------------------------------------------------------------------------------------------------------------------------------------------------- |
| **GPU work of this application**    | GPU busy for nearly the whole frame, and little GPU work from other programs                                                     | Substantial GPU work from another program                                             | Shared GPU                     | Lower the rendering resolution. Frame time should fall if the work depends on the resolution. If it does not fall, other GPU work can still be the limit |
| **GPU shared with another program** | GPU busy for nearly the whole frame, and substantial GPU work from another program in the same interval                          | The other program's work is absent from the intervals with slow frames                | GPU work of this application   | Close the other program                                                                                                                                  |
| **CPU work of one thread**          | Free GPU time, and one thread running for nearly the whole frame: the render thread, or the thread that wakes it                 | Frame times that cluster at a fixed interval                                          | A cap that busy-waits          | Turn off every frame cap. Frame time should not change. Then lower a setting that costs CPU time. It should fall                                         |
| **CPU work of several threads**     | Free GPU time, and the threads that wake the render thread running for nearly the whole frame in turn, though no single one does | Waits without a known reason in that chain                                            | Waiting for the GPU by polling | Lower a setting that costs CPU time, or pause the game's simulation. Frame time should fall                                                              |
| **Frame cap or VSync**              | Free GPU time, and frame times that cluster at a known cap or at a multiple of the display's refresh interval                    | Widely spread frame times                                                             | CPU work of constant length    | Turn off the cap or VSync. The frame rate should rise                                                                                                    |
| **Waiting for a processor**         | Free GPU time, and the render thread, or the thread that wakes it, is ready but not running for a large part of the frame        | When only some frames miss the budget: ready time equally long in the ordinary frames | CPU work of one thread         | Close the program that ran instead                                                                                                                       |
| **Waiting for storage or memory**   | Free GPU time, a waiting thread, and a storage request or page read that ends when the thread wakes                              | The request belongs to unrelated work                                                 | A wait without a known reason  | Depends on the request                                                                                                                                   |

- **Limit signals are not hypotheses.** A thermal or power limit is added to a
  supported GPU or CPU work hypothesis when it affects that device in the same
  interval. Alone, it is only an observation.
- **Without scheduler evidence**, the CPU work, processor and storage hypotheses
  cannot be supported. They are contradicted when the GPU was clearly not free, and
  undecided otherwise. The result still says how much of the frame passed before
  `Present` and how much inside it, as measured. Neither part is reported as a CPU
  limit.
- **A wait without a known reason** stays "waiting, reason unknown". It is not a
  hypothesis, but it can remain as a cause. When storage requests or page reads
  explain only part of the wait in the slow frames, that hypothesis is at most
  possible, and the unknown wait is named beside it. When they explain nearly all of
  it, the unknown wait is ruled out.

### From judgement to certainty

| Level             | When                                                                                                         |
| ----------------- | ------------------------------------------------------------------------------------------------------------ |
| **Confirmed**     | A planned series of runs shows that the change helped                                                        |
| **Likely**        | One hypothesis is supported, and those it is easily confused with are contradicted                           |
| **Possible**      | At least one hypothesis is supported, but another supported or undecided one could explain the same evidence |
| **Indeterminate** | No hypothesis is supported, or the run cannot be judged                                                      |

**"Likely" also needs a tested rule.** One recording is enough for it, but only for a
cause whose rules were checked with cases of a known cause, as described in
[Verifying the diagnosis](#verifying-the-diagnosis). Until then, that cause is at most
possible, and the answer says that the rule is not tested yet.

"Possible" names every cause that remains. Without scheduler evidence, for example,
frame times that cluster at a cap give "a frame cap or CPU work of constant length",
never the cap alone.

A run cannot be judged when:

- events were lost in the interval, the rows do not join up there, or the loss is
  unknown
- generated frames cannot be told apart, so the application's frame rate is
  unknown
- the application draws to several swap chains and the main one is unclear
- the run misses the target, but has too few slow frames to compare
- the scene changed during the run

A GPU busy time between "nearly the whole frame" and "a small part" is common in
games. It does not support or contradict GPU work, which stays undecided. The other
hypotheses are then judged without free GPU time:

- **Frame cap or VSync** can still be supported. Frame times that hardly vary around
  a known cap are strong evidence, whatever the GPU share is.
- **The CPU, processor and storage hypotheses** can be supported by their thread
  evidence, but are at most possible while GPU work is undecided. When GPU work is
  contradicted by an equal GPU busy time in slow and ordinary frames, "likely" is
  possible again.

An indeterminate result is a normal answer. It names the reason and what would
resolve it.

### Asking the user to try something

- **Ask before suggesting another run.** Whether a frame cap is on, for example, is
  a question that the user may be able to answer at once.
- **Name what the change can show.** Lowering the rendering resolution needs no
  scheduler evidence. A shorter frame time points to GPU work that depends on the
  resolution. An unchanged one does not rule out other GPU work, and it cannot tell
  CPU work from a cap.
- **Use plain words.** The screen says "try this", not "experiment".

### Naming the limiting part

The answer helps the user decide whether to change a setting or replace a part. It says
what limits the application and how certain that is. It does not advise buying or
replacing anything; the user draws that conclusion.

| Hypothesis                       | What the answer names    |
| -------------------------------- | ------------------------ |
| **GPU work of this application** | GPU performance          |
| **CPU work of one thread**       | CPU performance per core |
| **CPU work of several threads**  | CPU performance per core |

Both CPU hypotheses name the performance per core. In the second one, the threads run in
turn, so more cores would not shorten that chain. The answer says that several threads
share the work.

The other hypotheses name their own cause, such as a frame cap or another program, and
not the performance of a part.

A part can also be slowed by its own limits, so the answer shows their state beside it:

- **Thermal limit reported in the same interval:** the answer says so and suggests
  checking the cooling first.
- **Power limit reported:** the answer names it. This is not a fault, because a GPU often
  runs at its power limit in normal use.
- **Signal unavailable:** the answer says that it is not known whether a limit slowed the
  part. No signal never reads as "no limit".

These states do not change the certainty level. The answer names no product and predicts
no gain, because another part can become the next limit.

### What the user sees

The answer keeps the steps apart, so that the user can check it. Example values:

> **Target:** 60 fps. **Measured:** 45 fps. Most frames missed the budget.
>
> **Observed:** The GPU was busy for 30% of each slow frame, and other programs
> hardly used it. One thread of the game was running for 96% of the frame. Frame
> times stayed near 22 ms.
>
> **Possible causes:** CPU work of one thread, or a frame cap that busy-waits. These
> measurements cannot tell them apart.
>
> **You can try:** Turn off every frame cap, in the game and in the graphics driver,
> and compare several recordings with and without it. If the frame rate clearly rises,
> the cap was holding it back. If it stays the same, CPU work is the more likely limit.

When the evidence rules out the other causes and the rule is tested, the answer names
the part as likely:

> **Likely bottleneck:** GPU performance. The GPU was busy with this game for nearly the
> whole of each slow frame. It reported no thermal limit.
>
> **You can try:** Lower only the rendering resolution, and compare several recordings at
> both resolutions. If the frame rate clearly rises, a lower resolution helps in this
> scene, which supports this answer.

"Clearly" means by more than the runs differ from each other. One faster recording does
not show that a change helped; a Run Comparison decides it.

The answer shows the certainty level in words. It contains no confidence percentage,
no share of blame between devices, and no advice to buy hardware.

### Evidence that a run must keep

- The values of every frame, not only averages, with missing values kept apart
  from zero
- Running, ready and waiting intervals of the render thread and of the threads
  that wake it. In [controlled loads](https://github.com/shm11C3/HardwareVisualizer/issues/3215#issuecomment-8113475032),
  these separated every CPU-side cause except CPU work and a cap that busy-waits
- The render thread. For DXGI it is the thread that
  [called `Present`](#windows-capture-proposed). Otherwise it is unknown for now. A guess from
  the threads that run both at the start of each frame and at its `Present` call was right in
  those loads, but two threads matched every frame in one of five recordings of a real game.
  A guessed thread therefore supports no hypothesis
- GPU running time of each process, from the Windows `GPU Engine` counters. They
  [separate programs that share the GPU](https://github.com/shm11C3/HardwareVisualizer/issues/3215#issuecomment-8113256238),
  but only over about 100 ms. One slow frame cannot be matched to another
  program's work
- Thermal and power limit signals of the GPU and the CPU, with missing signals kept
  apart from "no limit"
- Frame cap, VSync, frame generation, rendering resolution and refresh rate. Most
  of these can only come from the user, and are marked as entered by the user
- The version of the rules, so that an old result is not read with new rules

### Verifying the diagnosis

Measurement accuracy and diagnostic accuracy are verified separately. The second
one needs cases whose cause is known without using these rules:

- **Artificial loads** that are built with one cause, such as the ones above
- **Real games with one imposed limit**, such as a cap, a much higher rendering
  resolution, or a second program that loads the GPU or the CPU
- **Cases without a limit**, where the target is met. "Target met" is the correct
  answer

An imposed limit counts as the known cause only when it is shown to control the
run. A cap, for example, counts only if the same scene runs faster than the cap
without it. Other runs are not used to measure the rates.

For each cause, report three rates together: correct, wrong and indeterminate. A
correct rate alone hides both guessing and refusing to answer. A wrong diagnosis
counts as worse than an indeterminate one, because the user acts on it.

Report the rates for each certainty level as well. "Likely" must be right more often
than "possible", or the levels mean nothing. A "possible" answer is correct when the
known cause is among those it names, so report how many it names too.

- Choose thresholds on one set of cases and report the rates on another, with
  different games and hardware. Freeze the rules in between.
- Count runs, not frames. Frames of one run resemble each other.
- Always include the pairs that are easily confused.

### What v2.0.0 needs

- **Frame rate:** the answer can reach "likely" for GPU work of this application, CPU
  work of one or several threads, and a frame cap or VSync.
- **Latency and benchmarks:** the answer names the possible causes and what to try next.
  "Likely" is not required.
- **Too little memory or video memory** has a hypothesis of its own, based on
  measurements.

### Open questions

- Which wrong rate is acceptable for release, for each cause and certainty level. It is
  decided from the measured rates
- How too little memory or video memory shows in a recording. Neither has been measured
- Whether the limit signals can be trusted. The reason that NVML reports for the GPU clock
  did not reveal [an imposed lower clock](https://github.com/shm11C3/HardwareVisualizer/issues/3215#issuecomment-8269163448),
  a thermal limit has not been tested, and it is not known which signal identifies a
  thermal or power limit of the CPU
- How to choose between two threads that both match every frame, and how far to
  follow the threads that wake the render thread
- What counts as "nearly the whole frame", "a small part" and "clearly more
  common". In the two runs that the GPU limited, half of the frames had a share
  above 94% and 97%, and nine in ten were above 90%. That is one game on one PC, so
  it is not a threshold yet
- How to recognize a thread that waits for the GPU by polling, so that it is not
  counted as CPU work
- Whether these rules hold on other GPUs and with Direct3D 12, Vulkan and OpenGL.
  PresentMon has less information about the last two

## Analysis logic for the latency goal (proposed)

This section covers the Analysis Goal for an application that is slow while the PC
looks idle. Nothing here is implemented. It uses the same judgements and certainty
levels as the frame rate goal. The differences are below.

The evidence so far comes from [a test program](https://github.com/shm11C3/HardwareVisualizer/issues/3215#issuecomment-8270890289) and
[two real applications](https://github.com/shm11C3/HardwareVisualizer/issues/3215#issuecomment-8271729577), DB Browser for SQLite and Microsoft Edge,
on one PC. Each was made slow for one known reason at a time.

### Finding the slow interval

- **A window that does not respond can be measured from outside.** The app sends the
  window an empty message every 10 ms and times the reply. In the test program, this
  found every operation that blocked the window, and its times were up to about 10 ms
  too short. It also found every stall of DB Browser. It needs no administrator rights.
- This is the response time of the window, not the duration of an operation. The
  result says so.
- **Slow work behind a responsive window cannot be found this way.** The user then
  marks the delay, and the result shows it as marked by the user, without a measured
  duration.
- **A responsive window does not show that the application responded.** In Edge, the
  window and the page belong to different processes. The window kept answering in every
  test in which the page was blocked.

### From the interval to the reasons

1. When the window did not respond, start with the thread that owns it. Split the
   interval into running, ready and waiting. When the user marked the delay, look at the
   threads of every process of the application instead, and show those that were active
   for a clear part of the interval. This found the page process of Edge.
2. When a storage request or a page read of that thread ended just before the wait did,
   name that request as a possible reason, next to "reason unknown". The timing does not
   prove a link. In the test program, a read in the background was counted as the reason for about a
   fifth of a wait on a timer, even when the two had to end within 0.05 ms.
3. When another thread ended the wait, continue with what that thread did during the
   wait. Repeat for the threads that it waited for. The test followed up to four threads.
4. When an interrupt ended the wait and no request explains it, the wait has no
   known reason. A timer and a delayed answer from another program looked the same.
5. Report every reason that covers a clear part of the interval, not only the largest.

| What the chain shows                             | What it means for the user                                                      | What it does not prove                                                    |
| ------------------------------------------------ | ------------------------------------------------------------------------------- | ------------------------------------------------------------------------- |
| The window's thread, or one it waits for, runs   | The application computes                                                        | Useful work. A thread that checks in a loop for a result also runs        |
| The window's thread, or one it waits for, sleeps | The application paused itself                                                   | That the pause is the cause. A loop can sleep while it waits for a result |
| The same thread sleeps many times                | The application may be checking again and again for something                   | What it waits for                                                         |
| A thread in the chain is ready but not running   | It waited for a processor                                                       | Which program should be closed                                            |
| A storage request or a page read                 | The application may have waited for data from a drive                           | That the wait was for this request, or that the drive is slow             |
| A thread of another program runs                 | The application waited for that program. A program of another user is not named | Why that program took so long                                             |
| A wait without a known reason                    | The application waited for something not recorded                               | That anything is wrong                                                    |
| The window's thread waits for messages           | The window was responsive                                                       | That nothing was slow. The work can be in another thread                  |

### Avoiding wrong answers

- **Other activity is not a cause by itself.** It belongs in the answer only when the
  chain leads to it, or when it occupied the processors during ready time. In the
  test, an unrelated busy program was never named.
- **A loop that checks for a result hides the real reason.** In the test, a window that
  waited this way for a read looked as if it computed or paused. Another thread of the same
  program was active the whole time. When that is the case, the answer names
  both, and neither is ruled out.
- **Many short pauses are not one intended pause.** DB Browser slept 25 to 28 times in
  two seconds while another program held a lock on its database. No other thread of it
  was active, so nothing in the record named the lock.
- **A thread is identified by its number and the time.** Windows reuses the numbers. In one
  recording of 73 seconds, 468 of about 7,900 belonged to more than one process.
- **For now, one recording gives at most "possible".** Only two real applications have
  been measured.
- **An intended wait is not a fault.** A pause is described as a pause, without
  advice to fix it.

### Evidence that a latency run must keep

- Each slow interval, and whether it was measured or marked by the user
- The parts of each interval with their reasons, and the chain of threads that led
  to them, including the part without a known reason
- Other threads of the application that were active during the interval
- For ready time, how much processor time other programs used in it. Programs of
  other users are an unnamed total

### Open questions for latency

- Whether the rules hold in other real applications, and in ones with several windows
- How to measure the response of an application whose window belongs to another process
- How waiting for a processor looks in a real application. Busy processors did not slow
  DB Browser while it was in front
- How many pauses in one interval count as repeated. The analysis used five
- Whether the window of an application that runs as administrator can be measured the
  same way, and what the empty messages cost the application
- How long a delay must be before it is shown
- How far back to look from the moment when the user marks a delay
- How to tell a timer from a delayed answer over the network
- What links a wait to a storage request. The kind that Windows records for each wait
  does not: it was the same for a timer and for a thread that waited for a read it had
  started in the background
- Waits for the GPU and low memory, which have not been measured
- How a delay is explained when the user marks it after the
  [thread history](#windows-capture-proposed) has moved on. The history covers about
  the last 10 seconds

## Analysis logic for the benchmark goal (proposed)

This section covers another Analysis Goal: why a benchmark score is lower than
that of a comparable run. Only the check whether runs can be compared is implemented, and
no screen uses it yet. The logic uses the same judgements and certainty levels as the
frame rate goal. The differences are below.

A frame rate has a target. A score has none, and a benchmark is built to keep its
device busy, so "the CPU was busy" explains nothing. One score alone therefore cannot
be called low. The question needs **a reference**: earlier runs of the same test on
the same PC. Without one, the result shows the score and the observations, and names
no cause.

The rules below need a score that is a rate, where higher is better. A completion time
is first turned into one by dividing 1 by it. A result of another kind, such as a
latency, is shown and compared, but not split.

### From score to answer

1. **Check that the runs can be compared.** The application, the benchmark, its version,
   the test, its settings, the selected device, the unit and whether higher is better must
   be the same, except for the one change that the user made. If another one differs or is
   unknown, say which, and do not compare the scores. A condition that does not apply to
   either run counts as the same. This check does not depend on the Analysis Goal.
2. **Check the difference against the run variability**, as described in
   [Comparing runs](#comparing-runs-proposed). Only a verdict of better or worse leaves a
   difference to explain.
3. **Split the difference** into the two values below.
4. **Judge each hypothesis** and give the certainty level, as for the frame rate goal.
   "Confirmed" still needs repeated runs with one change that the user made.

### Two values separate the causes of a lower CPU score

- **CPU time received:** how many logical processors the benchmark occupied on average.
- **Work per unit of CPU time:** the score divided by that number.

Measurements with a known cause showed the split with two benchmarks on one PC,
[7-Zip](https://github.com/shm11C3/HardwareVisualizer/issues/3215#issuecomment-8250019031) and
Cinebench ([lower clock](https://github.com/shm11C3/HardwareVisualizer/issues/3215#issuecomment-8267699048),
[competing program](https://github.com/shm11C3/HardwareVisualizer/issues/3215#issuecomment-8268504661)):

| Imposed cause         | Benchmark | Score | CPU time received | Work per unit of CPU time | CPU clock |
| --------------------- | --------- | ----- | ----------------- | ------------------------- | --------- |
| A competing program   | 7-Zip     | -59%  | -61%              | +7%                       | No change |
| A competing program   | Cinebench | -27%  | -28%              | +2%                       | No change |
| A lower maximum clock | 7-Zip     | -37%  | -5%               | -34%                      | -39%      |
| A lower maximum clock | Cinebench | -38%  | -5%               | -35%                      | -39%      |

The competing load was not the same for the two benchmarks, so their sizes are not
comparable. Total CPU usage was no help in any of these cases: it stayed close to that of a
normal run.

### The same two values for a GPU benchmark

- **GPU time received:** the time that the work of the benchmark ran on the GPU, as a
  share of the scored part.
- **Work per unit of GPU time:** the score divided by that share.

The Cinebench GPU test was measured with a
[competing program](https://github.com/shm11C3/HardwareVisualizer/issues/3215#issuecomment-8268962839) and with a
[lower clock](https://github.com/shm11C3/HardwareVisualizer/issues/3215#issuecomment-8269163448) on one GPU:

| Imposed cause       | Score | GPU time received | Work per unit of GPU time | GPU clock |
| ------------------- | ----- | ----------------- | ------------------------- | --------- |
| A competing program | -23%  | -15%              | -9%                       | No change |
| A lower clock       | -20%  | +2%               | -21%                      | -33%      |

- **Total GPU usage was no help here either.** It stayed close to that of a normal run.
- **The split is less clean than on the CPU.** The competing program lowered both values,
  and why is not known. Less work per unit of GPU time therefore does not point to
  the clock unless the clock itself is lower.
- **The size of a clock change is not the size of its effect.** The score fell less than
  the clock.
- **The reason that NVML reports for the clock did not reveal the limit.** It was almost
  always the same with and without the limit. So the clock itself is compared, and a
  reported reason is shown as an observation, not as the cause.

### Benchmark hypotheses

| Hypothesis                       | Needs                                                                                                                            | Evidence against it                                                                                             | Easily confused with                                                                   | Experiment                                |
| -------------------------------- | -------------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------- | ----------------------------------------- |
| **Other programs took CPU time** | Clearly less CPU time received, and on the processors that the benchmark could use, clearly more CPU time used by other programs | None yet. Free time during the run leaves this undecided, because competition can happen in only one part of it | A benchmark that ran less in parallel, with fewer or blocked threads                   | Close the program that used the CPU time  |
| **Lower CPU clock**              | Clearly less work per unit of CPU time, and a clearly lower clock while the test ran                                             | The same clock in both runs                                                                                     | Slower memory, other programs that use the memory, or threads that ran on slower cores | Depends on the reason for the lower clock |
| **Other programs took GPU time** | Clearly less GPU time received, and clearly more GPU time used by other programs                                                 | None yet                                                                                                        | A benchmark that waited for the CPU or for data                                        | Close the program that used the GPU time  |
| **Lower GPU clock**              | Clearly less work per unit of GPU time, and a clearly lower clock while the test ran                                             | The same clock in both runs                                                                                     | Another program on the GPU, or slower memory                                           | Depends on the reason for the lower clock |

- **For now, one comparison gives at most "possible".** The answer names the easily
  confused causes. "Likely" needs a way to rule them out, and none has been tested. The
  same number of threads does not show that none was blocked, and the same memory speed
  does not show that no other program used the memory.
- **Competition is judged on the processors that the benchmark could use.** Their busy
  time minus the CPU time of the benchmark is what the rest of the system used there.
  When it is not known, this hypothesis is undecided.
- **Other programs include system processes.** During one Cinebench run, a virus scan used
  half a processor on average. After another series, the Windows desktop compositor was
  using a whole one. Neither was planned. Time that no known process explains is shown
  as such.
- **Names come from the app, not from the service.** In these measurements, the Windows
  performance counters gave the name and CPU time of system processes to a program
  without administrator rights. The service still reports other users' processes only as
  an unnamed total ([ADR 0036](../adr/0036-performance-capture-in-the-sensor-service.md)).
- **Another program can be active in only one of the repeated runs.** The run during the
  virus scan scored 4% less than the other run of its side. Such a run is marked, and never
  dropped silently.
- **A lower clock is not yet a reason.** A power plan, a power limit and a temperature
  limit all lower it. The reason is named only when a signal identifies it.
  Otherwise the answer is "a lower clock, reason unknown".
- **Windows reports a performance limit flag for the CPU.** It was set in every run with a lower
  maximum in the power plan, and in no normal run. What it reports for a power or
  temperature limit is not known, so it does not name the reason.
- **When neither value explains the difference**, the answer is indeterminate.
- **Device-wide values describe the PC, not the benchmark.** The clock and the limit
  flag count only for the time when the test ran.

### What a benchmark run must keep

- The benchmark, its version, the test, its settings, the device, the score, its
  unit, whether higher or lower is better, and whether the score was read from the
  program or entered by the user
- The start and end of the scored part. When the program does not report them, the user
  marks them. They are never guessed from the load, because preparation also loads the
  CPU
- The priority of the benchmark process. Cinebench runs at below normal priority, so a
  competing program took whole processors from it instead of a share
- The number of threads, which processors the benchmark could use, and how much of
  its CPU time it spent on each kind of core
- The busy time of each processor over the scored part
- The memory speed
- The CPU time of the benchmark and of every other process, the CPU clock and the limit
  flag over that time
- For a GPU benchmark, the GPU time of the benchmark and of every other process, and the
  GPU clock over that time

### Open questions for benchmarks

- How to rule out the easily confused causes, so that an answer can be "likely". This
  needs measurements that tell a thread waiting for a processor from a blocked one, and
  slower memory from a lower clock
- Which signal identifies a power or temperature limit of the CPU
- Why a competing program also lowers work per unit of GPU time
- How a lower GPU power limit shows. It was not tested, because on average the benchmark drew
  less power than the lowest limit that the GPU accepts
- The hypotheses for storage benchmarks. They have not been measured
- Whether the split holds for other benchmarks, and on CPUs that mix fast and slow
  cores. Only 7-Zip and Cinebench on one CPU, and Cinebench on one GPU, have been measured
  with a known cause

## Comparing runs (proposed)

A Run Comparison answers one question: did the one thing that the user changed change the
result? It serves every Analysis Goal. It does not explain the difference, which is the task
of the analysis of each goal.

There are two ways to get one. Both use the same check of the conditions and the same verdict:

- **A planned series.** The user names the change, and the application says which side to
  record next. Only this can confirm a difference. It can be repeated.
- **Saved runs.** The user chooses runs that exist already. The difference and its interval are
  shown, but never as confirmed. From there, the user can plan a series for the same change.

### What has to match

| Part                                                  | When it differs between the runs                                                                                 |
| ----------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------- |
| Application, workload, unit, whether higher is better | The results are not compared. The answer names the part                                                          |
| The change that the user made                         | It has to differ between the sides, and has to be the same in all runs of one side                               |
| Version, settings, device                             | The results are not compared, unless this is the change                                                          |
| Hardware, graphics driver, Windows version            | The results are compared and the difference is shown, but the answer is not confirmed, unless this is the change |

- **An unknown value counts as a difference**, and the answer says that it is unknown.
- **One change only.** When two parts differ, nothing can tell which of them had the effect.
- **The change is named as a part and as text**, for example the settings and "rendering
  resolution from 4K to 1440p". The application can check the part. It cannot check
  whether the user also changed something else within the settings.
- The [check that exists](../../app/core/persistence/src/run_comparison.rs) has no named
  change yet. It takes the runs of both sides together, so a change of the settings itself
  makes them incomparable.

### One value for each run

- **Runs are counted, not frames.** Frames of one run resemble each other, so thousands of
  them are still one observation.
- **One result decides.** It is chosen before the comparison: the mean frame time, the score
  or the response time. A user who wants less stutter chooses the 99th percentile of the
  frame time instead. Other results are shown without a verdict, because among
  many results one differs by chance.
  A planned series fixes it before the first run.
- **Frame rates are compared as frame times**, and shown as both.
- **A run that ended early, lost events or has no such result is shown, but not counted.** It
  does not keep the other runs from being compared. In a planned series, the same side is
  recorded again.

### The verdict

The difference between the means of the two sides is shown with its 95% confidence interval. The
interval does not assume that both sides vary equally (Welch's method).

| Interval                          | Verdict                        |
| --------------------------------- | ------------------------------ |
| Does not contain zero             | Better or worse, with the size |
| Contains zero and lies within ±3% | No difference that matters     |
| Anything else                     | Undecided                      |

- The ±3% is provisional.
- **Each side needs at least four counted runs.** With fewer, the values are shown without a
  verdict.
- Percentages are left out when the mean of the first side is zero.
- Whether the target is reached is a separate statement. A change can help and still miss the
  target.

### When a difference is confirmed

"Confirmed" needs a planned series with a verdict of better or worse, and all of these:

- **The sides alternated.** In the order of recording, every two counted runs contain one of
  each side. A PC that warms up otherwise looks like an effect.
- **The number of runs was fixed before the first one.** Adding runs until there is a verdict
  finds more differences that do not exist.
- **A repetition counts the earlier rounds.** The user can record another round of the same
  series, for example after an undecided one. The verdict then uses the runs of all complete rounds
  and a 99% interval, whatever the earlier ones showed. Otherwise, repeating until there is a
  difference would find one.
- **There are at most three rounds.** The error rate below holds for up to three.
- **Hardware, driver and Windows version are known and the same**, unless one of them is the
  change.

Without them the difference is still shown, with the reason why it is not confirmed.

**Saved runs are never confirmed**, because the application cannot check how they came about.
The user may have seen the results before choosing the runs or the deciding result, or may have
recorded more runs until a difference appeared.

### How often the rules are wrong

[Calculated](https://github.com/shm11C3/HardwareVisualizer/issues/3221#issuecomment-8307090022), not measured. The simulated runs vary by 1% (standard deviation of a normal
distribution), or by 1% and 2% where there are two values. Each value is the share of 20,000
comparisons in which the rules found a difference, although there was none. The repeated
rounds were calculated with 2% and 4%.

| Case                                                                          | Found a difference |
| ----------------------------------------------------------------------------- | ------------------ |
| Four runs a side, alternating                                                 | 4%                 |
| The same while the PC becomes 3% slower during the series                     | 0.4%               |
| The same, but all runs of one side first                                      | 37%                |
| Runs added after four, six and eight until there is a verdict                 | 5% to 9%           |
| Up to three rounds of four runs a side, each judged alone                     | 11% to 12%         |
| Up to three rounds, judged as described above                                 | 5%                 |
| The four best of six runs chosen on one side, and the four worst on the other | 32%                |

How much the runs vary decides what four runs a side can show:

| Runs of one side vary by | True change of 3% is found | True change of 5% is found |
| ------------------------ | -------------------------- | -------------------------- |
| 1%                       | 91%                        | 100%                       |
| 2%                       | 38%                        | 79%                        |

With up to three rounds, a true change of 3% is found in 82% of the cases when the runs vary
by 2%.

So "undecided" is a common and correct answer for a workload that varies. The application
then says how much the runs varied, and that a steadier scene helps more than one more run.

### What is saved for this

**With every run**, whether it belongs to a series or not:

- **Its environment:** the CPU, the graphics cards, the memory, the motherboard, the graphics
  driver and the Windows version, as the application read them at the start. A part that
  could not be read is missing, and is never guessed. The memory includes its clock, and the
  motherboard the version of its firmware, because both can be changed without replacing a part.
  These are kept apart from the
  [conditions](#what-has-to-match), because a difference in them does not prevent the comparison.
- **How the recording ended, and the lost events.** An unknown loss stays unknown, and such a
  run does not count.

**With a planned series**, before its first run:

- The application, and the [conditions](#what-has-to-match) of both sides, such as the workload,
  the version and the settings. They differ only in the part that changes. When that part is not
  a condition, such as the graphics driver, its value on both sides is saved as well
- The result that decides
- The number of runs for each side in one round
- The version of the rules

None of this can be changed afterwards. Only the number of rounds grows. Each run of the series also
keeps its place, which decides its side.

Rules that follow from this:

- **The application gives the order**, such as A B B A. The user does not choose the side of
  the next run.
- **A repetition belongs to its series.** The user repeats a complete series instead of planning
  it again, so the change and the conditions are never entered twice. The application does not
  guess whether two series ask the same question. Such a guess would depend on wording, on the
  order of the sides and on what was deleted since.
- **A series that was stopped halfway is continued**, and only a complete one can be repeated.
  Until the first round is complete, the values are shown without a verdict, so that nobody
  stops at a convenient moment. An unfinished repetition does not change what the earlier rounds
  say.
- **A round needs runs that are recorded after it was planned.** A result that is already known must
  not decide which runs count.
- **A deleted run leaves its place empty.** The series then lacks a run that was planned, so it can
  no longer be confirmed, in any round.
- **Deleting a series keeps its runs** as ordinary saved runs.

**What this does not prevent:** a user who plans the same question as a new series gets a first
round, and three such series are wrong in 11% to 12% of the cases. So the application shows the
series that exist for the application before it plans another one. The same is true after
deleting a series, and the application says so before it deletes one. The results are the user's
own, so nobody else is misled.

**Replacing a part is usually compared, but not confirmed.** Nobody swaps a graphics card
back and forth eight times. The runs before and after it are saved runs: the answer
shows the difference and its interval, and says that something else may have changed in
between.

### Open questions for comparisons

- Whether ±3% is right for every goal. Response times may vary more than scores
- How much real workloads vary from run to run, which decides whether four runs a side are
  usually enough
- How to shorten a series for long benchmarks. Eight runs of a test of five minutes take 40
  minutes

## Windows capture (proposed)

These details implement
[ADR 0036](../adr/0036-performance-capture-in-the-sensor-service.md), which owns
the decisions. The measurements behind them are in
[#3215](https://github.com/shm11C3/HardwareVisualizer/issues/3215).

| Part                                    | State                                                                                                                                                                                                                                |
| --------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| Recording threads                       | Merged ([#3604](https://github.com/shm11C3/HardwareVisualizer/pull/3604), [#3610](https://github.com/shm11C3/HardwareVisualizer/pull/3610), [#3623](https://github.com/shm11C3/HardwareVisualizer/pull/3623)). No screen uses it yet |
| Recording frames, the presenting thread | Merged ([#3646](https://github.com/shm11C3/HardwareVisualizer/pull/3646), [#3647](https://github.com/shm11C3/HardwareVisualizer/pull/3647)). No screen uses it yet                                                                   |

**One capture for frames and threads**

- A request to start names the evidence to record: frames, threads or both. Explaining a
  delay needs no frames, so PresentMon does not run for it.
- Both kinds belong to one capture with one connection, one check of the target's
  processes and one end. Another capture is refused meanwhile, whatever it would record.
- A capture starts with all requested evidence or not at all. If one kind fails later, the
  whole capture ends as failed, so half of the evidence is never mistaken for all of it.
  What was recorded until then can still be read.

**Running PresentMon**

- PresentMon stays the source of frames. In
  [Cities: Skylines II](https://github.com/shm11C3/HardwareVisualizer/issues/3215#issuecomment-8276210935) it had no clear cost of its own, so
  replacing it would save nothing that we can measure.
- The MSI installs the console executable of one pinned version, now 2.6.1, next to the
  service, with its MIT license text. The build downloads it from PresentMon's release and
  stops when the hash differs. The service and the build read the expected hash from the same
  file. Intel has signed the executable, and we do not sign it again, because that would
  change the hash.
- The service checks the hash, and holds the file open until the process has started. It
  starts it from the protected application directory with a LocalService token from which
  every unneeded privilege is removed. Ordinary users cannot write to that directory,
  so they cannot swap the file between the check and the start.
- PresentMon is in a job object from the start, so it ends with the service. The job
  allows one process. It inherits only its output pipes.
- **Options are fixed in the service.** Input events are off, because no goal uses them.
  GPU and display events stay on: the rules need GPU busy time, and dropped frames are only
  visible with display events.
- A capture has started when PresentMon's trace session exists. If it does not within 5
  seconds, the request is refused, and the reason says whether Windows denied the session,
  the executable is missing or is not the pinned one, or the start failed.
- The service stops it by stopping its trace session by name. PresentMon then writes its
  last rows and exits. After 3 seconds, the service ends it. A trace session
  can outlive both processes, so on start the service removes one left under its
  own fixed name.

**Reading PresentMon's output**

- Every program that draws puts text into this output, because a row starts with the
  unquoted name of its executable. The name can contain commas, so columns are counted
  from the end of the row. A row has a maximum length.
- The header decides where the columns are. If a needed column is missing or appears
  twice, the capture ends as failed. A row that cannot be read is dropped and counted.
- PresentMon writes zero, not "NA", when it saw no GPU work. The service returns that as
  missing.
- PresentMon can print its loss in the middle of a row. The reader puts the row together
  again.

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

**Finding the presenting thread**

- The rules start at the thread that presents a frame, and PresentMon does not report it.
  Guessing it from which threads ran left
  [two candidates](https://github.com/shm11C3/HardwareVisualizer/issues/3215#issuecomment-8275524303) in a real game.
- The service therefore records the start and the end of each DXGI `Present` call. The
  event itself names the thread, the process and the swap chain. A test tool named the
  thread of [all 15,409 calls](https://github.com/shm11C3/HardwareVisualizer/issues/3215#issuecomment-8276210935) this way in that game.
- **These events go into the trace session of the threads**, not into a third one. One session
  has one order of events, one loss count and one end. They are about 400 per second,
  next to about 100,000 thread switches, and need no filter by process. A probe on one PC
  received both kinds in one session, in order and without loss.
- They are recorded only when a request asks for frames and threads. One without the other
  has no use for them.
- The service matches a row with the call that ended when the row ends, for the same process
  and swap chain, and returns the thread with the frame. A row is held back until the thread
  history has reached its end, because either of the two can arrive first. When the
  capture has ended, no more events follow, so the rows still held are returned. One without
  a match has an unknown thread.
- **The thread is known only when every matching call was made by it.** Without a match, or
  with calls of different threads, it is unknown. The service does not choose the nearest one.
- A call matches when it ended within 50 µs of the row. PresentMon takes its time in another
  trace session. In the probe, with two test windows and 1,154 rows, the two times differed by
  at most 5.2 µs, and the next call of the same swap chain was at least 244 µs away. This
  was enough for all 18,968 frames recorded in
  [one real game](https://github.com/shm11C3/HardwareVisualizer/issues/3215#issuecomment-8306855070).
- PresentMon can write a row for which the program made no `Present` call. In a test in the
  service, up to four such rows appeared per recording of a DXGI window. Their thread is
  unknown.
- These events exist only for programs that present through DXGI, such as Direct3D 11 and 12.
  For Direct3D 9, OpenGL and Vulkan, the thread stays unknown for now. Frame times and GPU
  work are still reported there. The CPU work, processor and storage hypotheses need this
  thread, so they cannot be supported. As [without scheduler evidence](#hypotheses), they are
  contradicted when the GPU was clearly not free, and undecided otherwise.
- With frame generation, the thread that presents may belong to the graphics driver and not
  be the one that the game waits in. This has not been tested, so the thread counts as unknown
  when generated frames cannot be told apart.

**Handing over frames**

- The application reads frames in replies of at most 250, which fits the size limit of the
  pipe. Each frame is returned once, in order. What was not read yet is kept for at most
  16,384 frames, and a frame that does not fit counts as loss.
- A reply also contains the state of the capture, the loss, the breaks between rows, and how
  many rows could not be read or assigned to a program.
- After the end of a capture, the remaining frames can still be read until the connection
  closes.
- **Not every frame can be explained.** A connection carries about four requests per second,
  and one request explains at most 50 intervals. Reading frames comes first, because unread
  ones are lost in the end. The application reads until no frame remains, and uses the
  other requests for questions. Up to 250 fps, one read per second is enough, and about 150
  frames per second can be explained. At 500 fps it is about 100, and near 1,000 fps none.
  A question cannot wait for long, because the history is gone after about 10 seconds.
- The application therefore asks about the slow frames and about as many ordinary ones, each
  spread evenly over time. When there are too many slow frames, it asks about an even
  selection of them too. It never selects by the result, and the answer says how many frames
  were explained.

**Recording threads**

A [prototype](https://github.com/shm11C3/HardwareVisualizer/issues/3215#issuecomment-8272518411) of this part ran in a temporary
service on one PC and explained 79 of 80 imposed delays as expected. The merged code
[passed a shorter test](https://github.com/shm11C3/HardwareVisualizer/pull/3623#issuecomment-8282021775) in a real service.

- The service reads the scheduler, drive read and page read events itself, in its own
  trace session. PresentMon is not involved.
- These events cover every program, more than 100,000 per second in ordinary use. The service
  keeps only what each thread did in about the last 10 seconds.
- The application asks questions instead of receiving events:
  - What one thread did in an interval. The answer splits the interval into parts such as
    running, ready and waiting, and names the thread behind each part. A wait that ended
    together with a read of the same thread is marked as such, which does not prove that
    the thread waited for the read. The answer
    also says how often those threads paused themselves and, for ready parts, how much
    processor time other programs used.
  - Which threads of the target were active in an interval.
- **The answer contains facts only.** Several possible reasons, the certainty level and
  the wording belong to the application.
- A question contains at most 50 intervals and, when it is about one thread, that thread.
  Nothing else can be asked for. Time that the history does not
  cover is answered as "not recorded", never as waiting.
- Only threads of the target are explained. Another program appears in an answer only when
  the target waited for it, or when it used the processors while the target was ready.
- Another program is identified if it has the same user and Windows session as the caller. All
  others are one total. The service returns the process ID, and the application finds the name.
- **When the service cannot keep up with the events, the recording ends.** A lost event may have
  given a thread ID to another program, so nothing after it would be reliable. The answers
  up to then stay valid.
- Events arrive up to about a second late. Questions therefore follow the frames or the
  delay by a second or two, while the recording runs. The application keeps the
  answers, because the service cannot give them again later.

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
- PresentMon reports its own loss only through `--track_etw_status`, which its help does
  not list. If an update removes it, loss is unknown, not zero.
- The service sets PresentMon's buffer larger than the default. Every program
  that draws shares it, so a very fast one can cause loss for the target.
- For thread events, the service also counts those that it could not process in time.
  With any loss, a wait can get the wrong reason.
- These counts can all be zero while rows are wrong.
  [In tests](https://github.com/shm11C3/HardwareVisualizer/issues/3215#issuecomment-8249722599), two
  frames were missing just after a recording started under full CPU load, and rows
  arrived at almost twice the real rate for about 2.5 seconds after the PC resumed.
- The service therefore also checks that each row starts where the previous row of
  the same swap chain ended. A break means that frames are missing or repeated there,
  and is reported with its position. Whether the repeated rows shared one swap chain
  is not known. If they did not, the rule for several swap chains applies instead.
- The analysis leaves out the first second of a recording. Under full CPU load, rows
  were wrong there in two test recordings, within about 0.1 seconds of the start.
  In [one of them](https://github.com/shm11C3/HardwareVisualizer/issues/3215#issuecomment-8270610822), the first rows
  had no swap chain address and one frame between them and the normal rows was
  missing. The check above compares rows of one swap chain only, so it did not see
  this.
- Rows without a swap chain address are not dropped in general. A program that uses
  neither DXGI nor D3D9 may have no others.

**Processing and transport**

- The thread that receives events only copies them out. Reduction to intervals
  such as running, ready and waiting happens on another thread, so that slow
  analysis is less likely to cause loss.
- **The thread history has a size limit that holds at any event rate.** It is checked
  with the events, not at intervals. A prototype that checked once per second grew to
  [1.2 GB](https://github.com/shm11C3/HardwareVisualizer/issues/3215#issuecomment-8272960114) under an extreme load. When the limit is
  reached, the history gets shorter.
- Capture never holds the sensor provider gate.
- Event payloads are untrusted input. SCM restarts the service only after its
  first two failures, so repeated crashes would also stop sensor readings.
- A frame of the service's pipe protocol is at most 64 KiB, and the server waits
  250 ms after each reply. It cannot carry an event stream, which is why
  reduction happens in the service. One question covers many intervals for the same
  reason. Asking about each delay separately fell behind the history in a test.
- A capture uses its own connection. A missed read deadline ends it.

**Cost of recording**

The values in this table are from the prototype on one PC with 16 logical processors
([service](https://github.com/shm11C3/HardwareVisualizer/issues/3215#issuecomment-8272518411),
[application](https://github.com/shm11C3/HardwareVisualizer/issues/3215#issuecomment-8272960114),
[memory](https://github.com/shm11C3/HardwareVisualizer/issues/3215#issuecomment-8273136069),
[real game](https://github.com/shm11C3/HardwareVisualizer/issues/3215#issuecomment-8275524303)).
They are not limits that the product promises.

| What was measured                                                                                      | Result                                                                                                       |
| ------------------------------------------------------------------------------------------------------ | ------------------------------------------------------------------------------------------------------------ |
| Frame time of a game-like load at about 155 fps, threads and frames recorded                           | 0.8% longer on average, 1.4% longer at the 99th percentile                                                   |
| Frame time of Cities: Skylines II, paused, at about 54 fps, threads and frames recorded                | 4.9% longer at the median. With threads only, 1.9%                                                           |
| Processor time of the service while it recorded threads                                                | 1.2 to 1.9% of one processor with a small test program. About 8% at about 340,000 thread switches per second |
| Memory of the service with frames and threads of the game-like load recorded                           | 106 MB after 8 seconds                                                                                       |
| Memory of the service under an extreme load, about 90 times the thread switches of Cities: Skylines II | 494 MB at most in 6 seconds                                                                                  |
| Memory of Windows for the trace buffers of the thread session                                          | Configured for 32 MB, up to 128 MB                                                                           |
| Lost thread events                                                                                     | None up to about 1.2 million thread switches per second. Cities: Skylines II causes about 0.1 million        |

**Cost of the product code**

The [measurement with the product code](https://github.com/shm11C3/HardwareVisualizer/issues/3215#issuecomment-8306855070) used the service on the same PC. The proposed limit is 2%
of the frame time. The values are the change of the mean frame time while threads and frames
were recorded, with the 95% interval.

| Scene                                   | Frame rate | Limited by | Change                |
| --------------------------------------- | ---------- | ---------- | --------------------- |
| Cities: Skylines II, paused, 1280 x 720 | 54 fps     | CPU        | 0.33% (0.02 to 0.64)  |
| Cities: Skylines II, paused, 4K         | 44 fps     | GPU        | 0.12% (0.08 to 0.17)  |
| Test window with a game-like load       | 158 fps    | CPU        | 0.18% (-0.15 to 0.51) |

- The cost is clearly below the limit in these scenes. Why the prototype cost 4.9% in the
  first one was not examined.
- Under full load, 30 of 30 recordings started, the slowest in 3.8 seconds.
- **To repeat it:** compare nothing, nothing again, threads, frames, and both in a balanced
  order. Take the frame times from a small recorder of `Present` calls that runs all the time.
  Check that the GPU is not the limit, because a GPU limit hides work on the CPU. The
  game has to stay in front at the same resolution.

**Order of work**

1. Read PresentMon's output. No process is started yet.
2. Run PresentMon, and install it with the MSI.
3. Frames in a capture: the request, the replies and the client.
4. The presenting thread.
5. Test in a real service, then measure the cost.

**Open questions for capture**

- What recording costs on a processor with fewer cores, and in a real game with a much higher
  frame rate
- What recording costs while a game's simulation runs. Its frame times varied too much to
  measure it
- How to find the thread to start from in games that use Direct3D 9, OpenGL or Vulkan, and how
  many of the supported games need it
- Whether rows of a DXGI program without a `Present` call should be left out of the frame times
- How much memory PresentMon needs, and which limit its job object should set
- What else uses memory in the service under an extreme load. The history alone explains
  only a part of the 494 MB in the table
- Whether smaller trace buffers are enough
- How long the history must be for the latency goal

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
