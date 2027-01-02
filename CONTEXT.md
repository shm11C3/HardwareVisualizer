# HardwareVisualizer

HardwareVisualizer monitors local hardware health and performance. This glossary keeps product terms consistent across dashboard, persistence, and platform-specific hardware access discussions.

## Language

### Monitoring Views

**Hardware Monitoring**:
The app's ongoing activity of collecting and presenting local hardware status and utilization.
_Avoid_: Monitoring, Storage Monitoring, telemetry

**Hardware Dashboard**:
The Classic Navigation view where users inspect live CPU, memory, GPU, storage, network, process, and motherboard information at a glance.
_Avoid_: Grouped Dashboard, Dashboard settings, insight page, system report

**Performance Screen**:
The grouped-navigation destination for inspecting current hardware state together with short-window Usage Graphs.
_Avoid_: Performance Tab, Grouped Dashboard, Insights Screen, Hardware Insight, hardware specifications

**Performance View**:
A UI-local Performance Screen mode: Panels (Instrument Strip plus reorderable panels), Compact (dense small-window strip), or Monitor (full-height graph).
_Avoid_: Performance Layout Preset, Detailed preset, Custom preset, Insights tab, saved report, navigation layout

**Instrument Strip**:
The always-mounted live header of the Panels view: one hue-coded CPU, RAM, and GPU instrument combining a doughnut gauge, a short-window sparkline, and platform-dependent secondary readings.
_Avoid_: Current Values panel, metric cards, gauge row

**Selected GPU**:
The adapter whose live readings the Performance Screen shows, chosen explicitly by the user and kept while that adapter is still detected, even when it reports nothing.
_Avoid_: active GPU, primary GPU, current graphics card, GPU tab

**System Specifications Screen**:
The grouped-navigation destination that presents available hardware configuration, platform facts, capability-dependent observations, and Hardware Report access as one surface.
_Avoid_: System Specifications Tab, Grouped Dashboard, Hardware Category Screen, standalone CPU screen, standalone GPU screen, System screen

**Dashboard Item**:
An information block on the Hardware Dashboard that can be shown, hidden, or reordered.
_Avoid_: Display Target, insight tab, graph target

**Live Process Table**:
The Hardware Dashboard table that shows currently observed processes and their current resource usage.
_Avoid_: Process Insight, process history, process table

**Live Thread Activity**:
The planned detail view of one process in the Live Process Table. It shows on
which logical processors the threads of that process ran in the last moments. See
[ADR 0044](docs/adr/0044-live-thread-activity.md).
_Avoid_: CPU Scheduling Analysis, Performance Analysis, thread allocation, affinity view

**Hardware Report**:
An export of the hardware configuration information currently available to the app.
_Avoid_: Hardware Dashboard, Hardware Archive, utilization report, debug log

**Usage Graph**:
A short-window live history chart of recent hardware utilization.
_Avoid_: History, insight chart, hardware archive, snapshot chart

**Power Draw**:
The live electrical power consumed by the CPU, GPU, Apple Neural Engine (ANE),
and their derived package total, expressed in watts when the platform reports
the required energy readings.
_Avoid_: Energy usage, battery usage, power history, estimated TDP

**Display Target**:
A hardware category selected for display in Usage Graphs.
_Avoid_: Dashboard item, visible item, insight tab

### Historical Views

**Hardware Insight**:
A historical view of archived hardware performance metrics grouped by CPU, memory, or GPU subject and shown over a user-selected period.
_Avoid_: History, live graph, dashboard graph

**Insights Screen**:
The app screen that groups historical views such as Hardware Insight, Cooling Insight, Storage Insight, Process Insight, Workload Periods, and Insight Snapshot.
_Avoid_: Hardware Insight, Storage Health Display, dashboard

**Cooling Insight**:
A historical view for archived cooling-related metrics. Its initial display is CPU temperature; later displays remain capability-dependent as supported temperature, power, or fan data becomes available.
_Avoid_: CPU/Memory Insight, live sensor panel, cooling dashboard

**Hardware Change**:
A user-entered record that parts of the PC changed on a local calendar date, such as the CPU cooler, thermal paste, or fans, with an optional time and note. Cooling Insight marks it on the timeline and compares each CPU-load band over the recorded days just before it with those just after it. The time divides the change day between the two; without it, that day is left out. One date holds at most one Hardware Change; parts recorded later for the same date are added to it.
_Avoid_: Maintenance log, configuration change, hardware event, upgrade

**Detected Change**:
A suggestion that a part of the PC was replaced, made when the CPU or the motherboard reports another name at the start of the application than at the start before. It waits until the user records it as a Hardware Change or dismisses it, and it changes nothing by itself.
_Avoid_: Automatic hardware change, hardware event

**Baseline Period**:
The stretch of days one configuration of the PC covers, from the start of history or from a Hardware Change up to the next one. A change day whose time is not recorded belongs to no period. The cooling baseline and the Thermal Delta Baseline each establish once per period from that period's own days, and Cooling Insight compares the present only with the current period's baselines.
_Avoid_: Baseline reset, re-baseline, calibration period, epoch

**Process Insight**:
A historical view of notable processes from the Hardware Archive.
_Avoid_: Live process table, task manager

**Workload Period**:
A stretch of archived minutes in which the processes of one name, summed, used about one CPU thread's worth of processing or a fixed share of the GPU, joined across short quiet gaps and process restarts. It lasts at least five such minutes, or one minute of heavy load. It is read from the Hardware Archive at minute resolution and is an observation, not a record of when a program ran; a generic runtime name such as `javaw.exe` can stand for several programs. The Insights Screen shows Workload Periods to users as "Activity history" on its Activity tab.
_Avoid_: Session, play time, run history, game log

**Archive Export**:
A CSV file with the minutes the Hardware Archive recorded in a chosen period, for a spreadsheet or another tool. One file holds one kind of record: the machine, its GPUs, its fans, the room temperature, or processes. It cannot be read back into the app.
_Avoid_: Hardware Report, backup, data export, dump

**Storage Insight**:
A historical view on the Insights Screen of Storage Health Records and volume capacity history.
_Avoid_: Storage Health Display, disk history

**Insight Snapshot**:
A filterable historical view that relates archived CPU or memory usage to process records for the same period.
_Avoid_: Snapshot, storage health snapshot, live metrics snapshot, screenshot

### Performance Analysis

**Performance Analysis**:
The goal-driven product capability that measures a selected application's
performance, identifies evidence-supported limits, suggests a user-controlled
change, and compares equivalent runs to check its effect. Planned as a core
capability, not a historical Insight or an automatic tuning tool.
_Avoid_: Performance Insight, Process Insight, Performance Optimizer, bottleneck calculator

**Performance Analysis Screen**:
The planned peer sidebar destination for Performance Analysis, distinct from
the live Performance Screen and the historical Insights Screen. See
[ADR 0035](docs/adr/0035-performance-analysis-destination.md).
_Avoid_: Performance Screen, Performance Analysis tab, Process Insight, benchmark screen

**Analysis Goal**:
The user-selected performance outcome to investigate or improve, such as
operation latency, a benchmark score or frame rate and frame pacing, with
its metric and target when known.
_Avoid_: Utilization threshold, hardware alert, tuning preset

**Analysis Run**:
A bounded recording of a selected application or workload, with its time interval
and available time-correlated evidence. The user starts it, or has allowed
automatic recording for that application. It includes the
performance outcome when observable; otherwise, a user-marked symptom interval
anchors the investigation without inventing a measurement. Its recorded interval
is not necessarily the application's entire lifetime.
_Avoid_: Workload Period, play time, Hardware Archive

**Performance Evidence**:
A measurement or recorded observation within an Analysis Run, with its
source, subject, temporal meaning and known coverage. An unavailable
observation is not a zero or evidence that a limitation is absent.
_Avoid_: Bottleneck score, proof of cause, raw utilization alone

**Bottleneck Hypothesis**:
An explanation of a possible performance limitation supported by Performance
Evidence and its relationship to the Analysis Goal. It states relevant
uncertainty and competing explanations; detecting a limit signal alone does
not establish the impact on the goal.
_Avoid_: Root cause, confirmed fault, upgrade recommendation

**Certainty Level**:
How far Performance Evidence supports the answer about a performance limitation:
confirmed, likely, possible or indeterminate. The kind of evidence decides it.
Only a Run Comparison can lead to confirmed.
_Avoid_: Confidence score, probability, accuracy percentage

**Run Comparison**:
An evaluation of equivalent Analysis Runs under a recorded baseline and one
user-controlled change, comparing the observed outcome and its variability
against the Analysis Goal.
_Avoid_: Hardware Change, Baseline Period, universal performance prediction

### Persistence And History

**Hardware Archive**:
Persisted CPU, memory, GPU, and process history, including available CPU and GPU temperature summaries, GPU clock summaries, and platform power-draw summaries, used to power Hardware Insights.
_Avoid_: Storage health history, live history, dashboard state, settings archive

**Retention Period**:
The length of time a persisted history is kept before old records are eligible for deletion.
_Avoid_: Retention, refresh interval, cleanup schedule

**Backup**:
One file with the whole persisted history and the settings of one PC at one moment, for moving to a new PC or going back after a problem. The user makes it, and the app makes one by itself only before an update changes the format of the history. Restoring it replaces the history, and the replaced history is kept as a Backup of its own. It contains process names and drive information.
_Avoid_: Archive Export, retired SQLite copy, sync, snapshot

### Preferences And App Behavior

**Application Preference**:
A user-facing choice that users reasonably expect to persist as part of the app configuration.
_Avoid_: UI cache, transient state, local selection

**Classic Navigation**:
The opt-out navigation layout that preserves the previous five flat entries and their user-visible behavior while grouped navigation is the default. It exists in 1.x only and is retired in v2.0.0.
_Avoid_: legacy screen, old dashboard, fallback mode

**UI-local State**:
Transient interface state that can be reset without losing an explicit user configuration.
_Avoid_: Application preference, persisted setting

**Tray Widget**:
A compact hardware-metrics display opened from or near the system tray.
_Avoid_: Close to Tray, tray setting, tray

**Close to Tray**:
The window-close behavior where the app stays running in the system tray instead of exiting.
_Avoid_: Tray Widget, tray setting, minimize to tray

**Elevated Startup Mode**:
A user preference for starting HardwareVisualizer with operating-system administrator privileges so privileged hardware access stays available across launches.
_Avoid_: Admin mode, privileged core mode, installer option

**Burn-in Shift**:
A display-protection feature that subtly moves long-lived UI content over time.
_Avoid_: Screen saver, layout animation, window positioning

### Storage Health

**Storage Monitoring**:
Presenting current storage device capacity, free space, storage type, and filesystem information.
_Avoid_: Storage health, SMART status, storage archive

**Storage Health Collection**:
Obtaining storage device health signals so the application can retain a health record for a device.
_Avoid_: SMART display, dashboard health row

**Storage Health Record**:
A daily record of storage device health signals for one storage device on one local date.
_Avoid_: Storage Health Snapshot, Hardware archive, raw SMART data, dashboard item

**Storage Wear**:
A storage health signal estimating how much of a storage device's expected lifetime has been consumed, distinct from capacity usage.
_Avoid_: Used, disk usage, capacity used, storage utilization

**Host Writes**:
The cumulative amount of data the host has written to a storage device, as the device reports it; the rise from one Storage Health Record to the next day's is that day's writes.
_Avoid_: TBW (a drive's endurance rating), disk I/O, write throughput

**Storage Health Display**:
Presenting already available Storage Health Records in the user interface, including dashboard summaries and historical views.
_Avoid_: SMART collection, storage health acquisition

**Focus Storage Device**:
The storage device surfaced first in a Storage Health Display because its health state most needs the user's attention.
_Avoid_: Representative drive, selected disk, SMART target

**Selected Storage Device**:
The storage device the user explicitly chooses as the primary subject of a Storage Health Display, distinct from the automatically chosen Focus Storage Device.
_Avoid_: Display Target, selected disk, SMART target

**Live Storage Health**:
Current storage device health signals collected for immediate display and not retained as history, distinct from the daily Storage Health Record.
_Avoid_: Storage Health Record, storage health snapshot, realtime SMART

**Storage Device Refresh**:
The user-initiated action that re-detects connected storage devices, collects current health signals, updates today's Storage Health Record, and reflects added or removed devices in displays.
_Avoid_: Rescan, reload, auto-detection, live polling

### Motherboard Sensors

**Motherboard Sensor Display**:
Presenting all available live motherboard temperature and fan-speed readings on the Performance Screen's Motherboard Sensors panel and on the Hardware Dashboard.
_Avoid_: CPU thermal zones, GPU sensors, Storage Health Display

**Sensor Source Label**:
A compact label that identifies where a live sensor reading came from, such as a provider, chip, or platform source.
_Avoid_: Debug output, hardware report, install guidance

**Fan Speed Reading**:
A live fan-speed value reported for a hardware fan source, typically shown as RPM.
_Avoid_: Fan health, fan control, PWM setting

**Inactive Fan Reading**:
A fan-speed reading of 0 RPM, meaning the fan is not currently spinning or not reporting rotation; it does not by itself prove disconnection or fault.
_Avoid_: Disconnected fan, failed fan, missing fan

**Active Fan Reading**:
A fan-speed reading above 0 RPM, meaning the fan is currently reporting rotation.
_Avoid_: Healthy fan, connected fan

**Invalid Fan Reading**:
A fan-speed reading that cannot be trusted for display because the reported value is outside the accepted reading shape.
_Avoid_: Failed fan, broken fan

### External Sensor Devices

**External Sensor Device**:
A USB-attached cooling or power device, such as an all-in-one cooler, a PSU, a fan controller or a power monitor, whose live readings belong to that device and not to the motherboard.
_Avoid_: motherboard sensor, peripheral, accessory, cooling dashboard

### Environmental Sensors

**Ambient Temperature Reading**:
A room-temperature observation, optionally carrying relative humidity, taken by an environmental sensor outside the machine and used to explain machine temperatures.
_Avoid_: CPU temperature, motherboard temperature, thermal zone, weather data

**Ambient Sensor Availability**:
Whether an environmental sensor's readings are currently arriving, reported as available, stale, or never received, together with when it last succeeded.
_Avoid_: Connection state, pairing status, link status, device health

**Ambient Reading Freshness Window**:
How recently an Ambient Temperature Reading must have been observed to stand for the archive minute being written; an older reading leaves that minute without ambient data instead of repeating a past value.
_Avoid_: Polling interval, sample rate, Retention Period

**Thermal Delta**:
How far a machine's CPU package temperature sits above the Ambient Temperature Reading of the same archived minute, computed only for minutes carrying both readings so a warmer room can be told apart from worse cooling.
_Avoid_: Temperature difference, delta T, temperature offset, cooling score

**Ambient Coverage**:
How many of a day's archived minutes carried an Ambient Temperature Reading at all, whether or not the machine's own temperature could be read that minute.
_Avoid_: Sample minutes, uptime, sensor availability

**Thermal Delta Baseline**:
The Thermal Delta a machine settles at when idle, fixed from the first qualifying days of its Baseline Period once enough of them carry paired readings; established over its own collection period rather than the cooling baseline's, because a machine's ambient sensor is often added long after it started running.
_Avoid_: Cooling baseline, reference temperature, calibration

### Sensor Availability

**External Component Guidance**:
A user-facing notice shown after hardware collection tries and cannot use an optional external runtime component, and fallback collection still leaves user-visible hardware data unavailable.
_Avoid_: Startup dependency check, install prompt, dependency error, missing component alert

**External Component Setup**:
The explicit, user-initiated action in which HardwareVisualizer downloads a pinned upstream release of an optional external component, verifies it, and installs it with the user's elevation consent, from the installer or from Settings. When started from Settings, it also performs an External Component Refresh.
_Avoid_: Auto-install, bundled driver, dependency bootstrap, silent install, first-run setup

**External Component Refresh**:
The maintenance step that replaces files of an already installed external component that match an older upstream release with the pinned release, and changes nothing else. See ADR 0026 for when it runs.
_Avoid_: Auto-update, driver update, silent setup, module sync

### External Access

**External Access**:
The Application Preference that lets AI clients of the same operating-system user read HardwareVisualizer's data through the MCP Server. It is off by default and planned. See ADR 0039.
_Avoid_: remote access, sharing, sync, cloud connection

**HardvizAPI**:
The planned read-only query boundary of the running application. In v2.0.0 it is internal and serves only the MCP Server; opening it to other programs is later work.
_Avoid_: REST API, MCP server, web API, SDK

**MCP Server**:
The planned process that an AI client starts to reach HardvizAPI over the Model Context Protocol. It holds no data.
_Avoid_: HardvizAPI, AI assistant, agent, plugin

### Product Analytics

**Product Analytics**:
Aggregated counts of which screens and capabilities an installation used, which features it has switched on, and which hardware vendor classes and sensor providers it runs with, sent only after Analytics Consent to a public service owned by the project. See ADR 0028.
_Avoid_: telemetry, tracking, usage statistics, crash reporting, diagnostics

**Analytics Consent**:
The explicit, versioned Application Preference that enables Product Analytics for one installation. It is granted or declined with equal weight and is never implied by another acknowledgement.
_Avoid_: announcement acknowledgement, terms acceptance, privacy setting

**Data Category**:
One kind of Product Analytics data the public contract lists, such as screen and capability use or sensor provider outcome. From consent version 2, Analytics Consent covers Data Categories: a new value inside one is announced in the contract changelog, while a new or finer category asks granted installations again. See ADR 0028.
_Avoid_: data type, field, scope, permission

**Active Installation**:
One opted-in installation of HardwareVisualizer whose Product Analytics batch for a UTC day or month was accepted by the service. It means the app ran with Analytics Consent long enough to upload, not that a person used it, and it counts only installations that opted in. One person on two machines is two installations; a reset, reinstall, or re-grant after a decline may become a new one.
_Avoid_: active user, user count, DAU, MAU, device, account, install base

**Installation Token**:
A rotating per-UTC-day or per-UTC-month value derived locally from a random seed, used only to count an installation once per period.
_Avoid_: installation ID, device ID, user ID, fingerprint, seed

**Product Event**:
One enumerated screen view or capability use that increments a local counter. It carries no payload beyond its name.
_Avoid_: log, event log, metric, telemetry event

**State Flag**:
An enumerated true-or-false fact about an installation on one UTC day, such as a feature being switched on, a navigation layout being in use, a CPU vendor class, a sensor provider being available, or the reason class of a sensor provider that did not answer. It is reported once per day as a count of one and is never stored together with other flags.
_Avoid_: setting value, property, dimension, fingerprint, hardware profile

**Consent Cohort**:
The UTC month in which an installation granted Analytics Consent. It lets the service count how many of that month's installations are still active in a later month without linking any installation across months.
_Avoid_: install date, sign-up date, user cohort, retention ID, installation age

**Consent Cohort Retention**:
For a Consent Cohort and a later month, the month's Active Installations that carry that cohort divided by the cohort's Active Installations in its own month. It starts at consent, not at installation, and it ends at anything that stops an upload, including opt-out, so it is neither user retention nor installation retention.
_Avoid_: retention rate, user retention, install retention, churn rate, continuation rate

**Flag Census**:
The number of accepted batches that carried a State Flag set for a UTC day and OS family, stored per schema version; the day's census is the sum over schema versions. The client sends at most one such batch per installation per day, but the service counts batches and cannot verify that. It is the only denominator for State Flag rates.
_Avoid_: active installations (as a flag denominator), flag total, sample size

**Hardware Compatibility Report**:
A user-initiated export of hardware identification and sensor-provider availability that the user reads in full and posts publicly themselves. It reuses inventory and readings already acquired through the Hardware Report and normal monitoring. HardwareVisualizer never uploads it. See #2500.
_Avoid_: Hardware Report, telemetry, crash report, hardware dump, diagnostics upload
