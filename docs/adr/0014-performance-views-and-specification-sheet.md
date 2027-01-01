# Performance Views and the Specification Sheet

Status: accepted

Refines: [ADR 0010](0010-grouped-navigation-with-classic-fallback.md)

This decision was made while both surfaces were tabs inside one Grouped
Dashboard destination. [ADR 0015](0015-performance-and-system-specifications-destinations.md)
promoted them to peer sidebar destinations. Every presentation decision below
still applies; read "Performance Tab" and "System Specifications tab" as the
Performance Screen and the System Specifications Screen.
[ADR 0016](0016-gpu-attribution-on-the-performance-screen.md) adds adapter
identity and selection to this decision's GPU instrument.

The first implementation shipped four Performance Layout Presets (Compact,
Monitor, Detailed, Custom) and reused the Hardware Dashboard card grid for the
specifications surface. Maintainer review of the rendered
result identified concrete problems: every panel explained itself with heading
plus description prose, the "Last 60 seconds" caption repeated once per metric
card, two stacked pill rows (navigation tabs plus preset tabs) read as redundant
chrome, Compact carried too little information to justify a preset, Detailed
and Custom differed only in whether an always-visible editor panel occupied the
top of the screen, and the specifications card grid produced large blank areas
because card heights did not match while static facts stayed mixed with live
readings.

This decision keeps the navigation hierarchy it inherited and replaces the
presentation inside both surfaces.

## Performance Views

The Performance Screen exposes three Performance Views: Panels (default),
Compact, and Monitor. The retired Detailed and Custom presets both normalize onto
Panels; Compact and Monitor stored values remain valid. The UI-local store keys
(`performanceLayoutPreset`, `performanceCustomLayout`) are reused with
normalization instead of migrated.

Panels combines a fixed Instrument Strip with one reorderable panel stack:

- The Instrument Strip is the always-mounted live header: one card per
  top-level metric (CPU, RAM, GPU), each keeping the classic Hardware Dashboard
  identity — the same `DoughnutChart` gauges (usage plus a temperature gauge
  where the platform reports one, staggered diagonally when the card is too
  narrow for two side by side), the hue-coded card icon, and no card border —
  extended with a short-window sparkline. Secondary readings (clock,
  core/thread count, used/total memory, VRAM, fan) render inside the card and
  only when the platform reports them.
- The panel stack is ordered with dnd-kit. A fresh layout shows all five panels
  (see "Revision: all panels visible by default (#2293)"). Newly introduced
  panels join a stored layout hidden. An empty visible set is valid because the
  Instrument Strip stays mounted.
- Arrangement controls (drag handles, hide buttons, the hidden-panel strip)
  exist only inside an explicit edit mode entered from a toolbar button. There
  is no permanently mounted layout editor.
- The stack renders in one or two columns, chosen by the user and stored as
  UI-local state. Two columns are an upper bound rather than a guarantee: below
  the wide breakpoint the grid collapses to one column so panels stay readable,
  while the stored choice survives for when the window is wide again.
- Only visible panels mount and subscribe to live updates, preserving the
  ADR 0010 rendering-cost rule.

Compact is a dense one-row-per-metric strip (label, level bar, percent,
secondary reading, sparkline) intended for a small window kept in a screen
corner. Rows and footer entries are declarative: metrics the backend does not
collect yet (disk activity, network throughput, process count) become new row
builders without layout work, and rows without data are omitted rather than
rendered empty. Compact deliberately overlaps the Tray Widget; the strip is
the in-window variant and the Tray Widget remains the out-of-window variant.

Compact also has an expanded mini-monitor mode, its primary use: an expand
control replaces the whole screen with the strip alone — no navigation, tabs,
title, or view switcher — with rows sharing the full height. The layer renders
in a portal and marks the app root inert, so the hidden UI is neither
focusable nor exposed to assistive technology rather than merely painted over.
It carries one labelled exit control and also exits on Escape, and the choice
is stored as UI-local state so a dedicated screen stays configured across
restarts.

Monitor remains the full-height combined Usage Graph, now without a
surrounding card frame so the graph sits directly on the window background.

Panel headers use a single small eyebrow label. Explanatory sentences under
panel titles, per-card time captions, and the page description are removed;
the time axis is stated once by the graph.

## System Specifications sheet

The System Specifications Screen renders a flat single-column sheet of sections
(CPU, GPU, Memory, Storage, Motherboard, Platform, Network) with hairline
key-value rows. Section height follows content, so the card-grid blank areas
disappear. The sheet has no drag-and-drop arrangement and no visibility
selector; the former `systemSpecifications*` store keys are orphaned rather
than migrated.

Static facts and live readings are separated: live motherboard temperatures
and fan speeds move to the Performance Motherboard Sensors panel, and the
sheet keeps facts plus the existing storage block, which continues to include
the daily-record Storage Health summary and capacity chart. A Platform section
(operating system, version, architecture) is added from the OS plugin. The
Hardware Report copy action stays on the sheet.

Storage capacity stays a specification fact rather than a Performance
reading. Free and used space come from the one-shot `getHardwareInfo` fetch,
not the 1 Hz update stream, so presenting them next to live metrics would
claim a liveness the data does not have. They also belong with the daily
Storage Health record and the drive facts they describe. What belongs on the
Performance side is disk _activity_ (throughput, busy time), which the backend
does not collect yet; when it does, it joins the Compact rows and the panel
stack as a live metric. A capacity reading may only appear on a Performance
surface if it is labelled as a snapshot with its own timestamp instead of
being mixed into the short window.

## Revision: all panels visible by default (#2293)

Reason: during v1.11.0 hands-on verification, the Per-core Usage and
Motherboard Sensors panels, hidden by default, went unnoticed because Edit
panels gave no hint that anything was hidden.

Decision:

- A fresh layout shows all five panels. A saved layout is unchanged: its
  visibility and order are preserved exactly, and a panel missing from a stored
  order is appended hidden, which is how a newly introduced panel arrives.
- Edit panels shows a small numeric badge, with an accessible name that
  explains the count, while the panels the editor can show are hidden and not
  yet discovered. A hidden panel is discovered when the hidden-panel strip is
  shown in edit mode, which also covers explicitly hiding it. Discovery is
  stored as UI-local state (`performanceDiscoveredPanels`) and never changes
  visibility.
- Older saved layouts cannot distinguish an intentional hide from an untouched
  old default, so an upgrade shows the badge once for them.
- Power is excluded from the count while it is unavailable, because the editor
  cannot show it.

Consequences:

- Rendering cost measured by `renderFanout.test.tsx` for the default layout
  rose from 19 to 21 components per steady 1 Hz update, with chart leaves
  (11 to 11) and commits (1 to 1) unchanged. Direct live-atom subscriptions
  rose from 12 to 15 (adds `processorsUsageHistory`, `motherboardTemps`, and
  `motherboardFanSpeeds`). Hidden panels still unmount.
- At a 1280 px desktop width the two added panels are short rows below the
  Live Process Table, so the first screen is unchanged and the page only grows
  downward. At a 520 px compact width the badge stays on one line with the
  Edit panels label; the toolbar now wraps, so the view switcher moves to a
  second row instead of being clipped.

## Revision: GPU clocks state when they are unsupported (#2980)

Reason: clocks are read only through some vendor paths, so on a mixed-vendor
machine a missing clock could mean either an unsupported GPU or a failed read.

Decision: the GPU instrument shows the selected adapter's core and memory
clocks, and says that clocks are not supported when the sampling path cannot
read them. This is the one exception to rendering a secondary reading only when
the platform reports it. While support is unknown, it shows nothing.

## Revision: the GPU instrument names what limits the clocks (#2982)

Reason: a lower clock or temperature does not say whether a power, temperature
or voltage limit caused it.

Decision: next to the clocks, the GPU instrument lists the active limit reasons
in user terms, or says that nothing limits the clocks. Like the clocks, it says
when the reasons are not supported and shows nothing while support is unknown.
The reasons are live only. A per-minute share of time limited is not archived,
because one sample a second misses limits that come and go within it; a history
would need the driver's own time counters.

## Revision: the GPU instrument shows only clock limits worth attention

Reason: the driver reports limits during normal operation too. A GeForce RTX
5080 at 0 to 2% usage and 322 to 660 MHz, far below its power limit and at
33 °C, reported a reliability limit in all of 15 samples taken a second apart.
Shown as a clock limit, that reads as a fault and explains nothing.

Decision: this replaces what #2982 decided to show. The GPU instrument names
only the power limit, the temperature limit and a hardware slowdown. It shows no
line for any other reason, when no reason is active, or when the GPU's reasons
cannot be read. It does not say "no limit" in those cases, because the driver
may be reporting one. Core still collects every reason, and the reasons stay
live only. The clocks keep saying when they are unsupported.

## Revision: live graphs move at a constant speed in v2.0.0

Reason: in 1.x a graph jumps once a second, and the Soft line style draws a peak of one
second at 100% as about 67%.

The maintainer decided on 2026-12-29
([#3303](https://github.com/shm11C3/HardwareVisualizer/issues/3303)):

- The graphs move at a constant speed. Their right edge is two seconds behind the
  numbers, because the curve into a reading depends on the reading after it.
- Every line passes through the real readings. There is no Soft style.
- When animations are turned off in the system, the graphs step once a second.

## Revision: the CPU card shows the live clock of the fastest core in v2.0.0

Reason: the clock in 1.x is read once and is the nominal clock on many PCs, although it
stands beside live readings.

The maintainer decided on 2026-12-29 that the clock is live, and on 2026-12-30 that it is
the one of the fastest core and not an average
([#3313](https://github.com/shm11C3/HardwareVisualizer/issues/3313)):

- The label says that it is the fastest core. An average can be a clock that no core
  has, on a CPU with different kinds of cores.
- Without a trustworthy source there is no live clock, and the static value never
  passes for one.
- Windows reports a base clock, so the card shows it there under that name while there
  is no live clock. The maintainer decided this on 2026-12-30, after #3454 was built
  this way. 1.x always shows this number, and leaving it out would take it away from
  users of Windows 10, which probably has no source for the live clock yet.

A choice of the implementation (#3454): on Linux and macOS the static value is the speed
of one core at the start. The card and the System Specifications sheet leave it out there.

## Revision: the sheet shows every drive at once in v2.0.0

Reason: 1.x shows the health of one drive at a time, so a drive in a worse state can be
hidden behind the selected one
([ADR 0008](0008-selected-storage-device-overrides-focus.md)).

The maintainer decided on 2026-12-29
([#3303](https://github.com/shm11C3/HardwareVisualizer/issues/3303)) that System
Specifications shows every drive at once, each with its own status. No drive is
selected there.

## Revision: a Panels menu replaces the edit mode in v2.0.0

Reason: v2.0.0 rebuilds this screen with GPUI
([ADR 0038](0038-replace-tauri-and-react-with-gpui.md)). In 1.x, showing or
moving a panel takes entering a mode, and the number on its button does not say
what is new. This revision applies to v2.0.0 only; 1.x keeps the decisions above.

Decision:

- _Superseded by the next revision:_ a Panels menu lists every panel with a checkbox, and with buttons that move it up
  or down. It also restores the default layout. There is no edit mode and no strip
  of hidden panels.
- _Superseded by the next revision:_ a panel is moved at any time by dragging its heading onto another panel, whose
  place it takes. The buttons in the menu do the same with the keyboard.
- The width of the window decides between one and two columns. The stored column
  count is not used, and a single column in a wide window goes away.
- One Sensors panel replaces Motherboard Sensors, Cooling and Power Devices and the
  core temperatures below Per-core Usage. Its groups are folded one by one, and a
  folded group is not read. One Power panel shows the current watts and the graph
  together.
- A new installation shows every panel. A panel that an update adds arrives hidden
  and is new until the user has seen it among the hidden panels.
- The order and the hidden panels of 1.x carry over. The Sensors panel takes the
  place of the first of its three sources that was on screen, and the groups of the
  others start folded, so that nothing is read that the user had hidden. v2.0.0
  saves its own layout beside the one of 1.x and never changes that one.

A hidden panel still costs nothing: it is not drawn, and what only it shows is not
read. The exception is the amount of memory in use, which the RAM card shows. It is
read without the process list while the Live Process Table is hidden.

## Revision: v2.0.0 keeps the edit mode of 1.x

Reason: after v2.0.0-alpha.1 the maintainer decided on 2027-01-01 that showing, hiding
and ordering the panels works as in 1.x. This replaces the Panels menu and the dragging
of headings from the revision above. The rest of it stays.

Decision:

- "Edit panels" turns the edit mode on and "Done" turns it off. Only then does each
  panel have a button that hides it and a grip, and only then is there a strip with the
  hidden panels above the others. Another screen turns it off as well.
- The button counts the panels that an update added and that the user has not seen in
  the strip.
- A panel is dragged by its grip. It follows the pointer and the others make room before
  it is released. Space on the grip picks it up for the arrow keys, Space puts it down
  and Escape cancels.
- A panel that is moved up or down in two columns moves only the panels of its own
  column, and one that is moved to the other column changes places with the panel there.
  1.x moved everything between the two places one further, so that the others crossed
  from column to column.
- The controls of the edit mode are in the heading of every panel at the same height. 1.x
  put them above the list of processes, which then began lower than the panel beside it.
  They take the place of the search, the grouping and the button that enlarges the list,
  which come back with "Done".
- The menu could restore the default layout. 1.x has no such control, so it goes away.

## Revision: Monitor shows the values and holds its options in v2.0.0

Reason: Monitor is read from a distance, but in 1.x it showed the numbers only in a
tooltip, and its options were spread over the graph settings, where some worked only
together with others.

Decision:

- The current usage of CPU, RAM and GPU is always above the graph in large type, with
  the temperature, the watts and the memory in use beside it. The axes are always
  drawn. There is no Monitor without numbers.
- The large numbers are the legend: a click on one hides or shows its line. While the
  pointer is on the graph, they stay at the current values, and the values of that
  second are below the graph.
- One graph or one for each line, the power graph and the margin are changed in
  Monitor. The margin no longer depends on the setting that fits graphs to the window,
  because they always fit.
- A window that is too small for the cards shows the readings only in Panels. Monitor
  keeps its numbers and its graph there, and leaves out its options.
- The keys of 1.x are kept: `performanceLayoutPreset`, `performanceMonitorPowerMode`
  and `graphMarginPx`.

## Revision: a mini monitor replaces Compact in v2.0.0

Reason: Compact was useful only in a small window, so the user had to choose the view,
expand it and make the window smaller, and undo all of it afterwards.

Decision:

- A button on Performance opens the mini monitor: a window with only the readings of
  CPU, RAM and GPU, which remembers its own size and place. The usual window closes
  meanwhile and returns where it was, with the arrow at the upper left of the mini
  monitor, Escape or the shortcut of any screen. At first it was an icon for
  enlarging at the lower right, which did not look like a way back.
- It is open again after a restart, as the expanded Compact of 1.x was, under the same
  key `performanceCompactExpanded`. A stored Compact view that was not expanded opens
  Panels.
- The usual window still shows the same readings when it is made too small for the
  cards. It has no button there, because making it larger is enough.

## Consequences

### Positive

- One customizable monitoring layout replaces two near-identical presets and a
  permanently mounted editor.
- Wide windows can show two panel columns without the layout breaking on
  narrow ones, because the column count degrades instead of scrolling
  sideways.
- A hidden panel is unmounted and stops subscribing to live updates, so a user
  who hides a panel removes its cost entirely. (The default screen carries all
  five panels since #2293; see the revision below.)
- Compact has a defined job (small-window monitoring) and a defined growth
  path for not-yet-collected metrics.
- The specifications sheet reads as one reference document and no longer
  mixes static facts with live readings, and storage keeps its facts, capacity,
  and health record together in one place.
- The classic doughnut identity is preserved by reusing the existing
  `DoughnutChart`, so the gauge keeps the tween length that ADR-adjacent
  performance work tuned to settle inside the 1 Hz update interval.
- The Live Process Table keeps its own card and gains no second frame, because
  panels that already render as a card get no outer panel chrome.

### Negative

- Stored Detailed/Custom selections silently become Panels; a user who relied
  on switching between two arrangements loses that distinction.
- Compact duplicates part of the Tray Widget's job inside the window.
- The Storage and Network sections reuse legacy block components inside the
  sheet, so their internal layout does not yet match the key-value rows.

### Non-goals

- Changing the ADR 0010 navigation hierarchy, Classic Navigation, or the
  Insights Screen.
- Collecting new metrics (disk activity, network throughput) for Compact.
- Restyling the reused Storage and Network blocks into key-value rows.
