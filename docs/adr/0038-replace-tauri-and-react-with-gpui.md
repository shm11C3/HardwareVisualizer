# Replace the Tauri and React Interface with GPUI in v2.0.0

Status: accepted

The maintainer chose the direction and the target of February to March 2027 on
2026-12-29. Nothing here ships yet. The proof of concept is
[#3301](https://github.com/shm11C3/HardwareVisualizer/pull/3301).

Tracking issue: [#3303](https://github.com/shm11C3/HardwareVisualizer/issues/3303).
It holds the feature list, the open product decisions and the order of work.

## Context

The interface runs in the operating system's WebView. It is written in
TypeScript, and it reaches Core through Tauri commands, events and generated
bindings ([ADR 0009](0009-generated-app-hardware-dtos.md)). A new reading
crosses four layers in two languages before it is drawn. The WebView is also a
separate group of processes that the App has to suspend and recover
([ADR 0017](0017-suspend-hidden-windows-webviews.md)).

[GPUI](https://github.com/zed-industries/gpui) is the Rust interface framework
behind the Zed editor. The proof of concept draws Performance, System
Specifications, Insights and Settings with it, in one process, and needed no
change to Core ([ADR 0002](0002-core-app-split.md)).

It covers part of the product. Of the 249 shipped features in the tracking
issue, 17 are complete, 66 are partial or work differently, and 166 are missing.
It ran on Windows, and on virtual machines with macOS and Ubuntu. On a clean
Windows machine its trial installers replaced v1.14.0 and kept its history.

On one Windows PC it was compared with v1.14.0 in 30-second runs. With charts
that move smoothly, the visible window used 6 to 9% of one core against 11 to
13%, and 67 MB of private working set against about 270 MB. Its interface was
drawn 0.95 seconds after the start against 1.45 seconds. A hidden window used
about as much memory as v1.14.0 in the tray (65 to 70 MB against 63 MB). The two
apps do not show the same content yet. The numbers and their limits are in the
tracking issue.

## Decision

1. **v2.0.0 replaces the Tauri, WebView and React interface with one GPUI
   application.** The change of interface leaves Core's sensor code and the
   Windows sensor service as they are, and takes from Core's persistence only
   what ADR 0025 removes. The interface calls Core's Rust API directly and never
   calls OS or vendor APIs for readings.

   Replacing the interface is not the whole release: v2.0.0 also adds value for
   users. A new feature is tracked in its own issue and may extend Core, the
   sensor service and the native schema under its own ADR. Performance Analysis
   ([#3214](https://github.com/shm11C3/HardwareVisualizer/issues/3214)) is
   required: v2.0.0 does not ship before it is complete (decided by the maintainer
   on 2026-12-30). The local MCP server
   ([#3246](https://github.com/shm11C3/HardwareVisualizer/issues/3246)) is included
   as far as it is ready ([ADR 0039](0039-hardviz-api-and-local-mcp-server.md)).
2. **What a shipped feature is for is kept; its shipped form is not.** Some early
   features were kept simple on purpose to save effort. Where users would be
   better served, v2.0.0 rebuilds the feature instead of copying it. The
   maintainer discusses each case and records it in the tracking issue. Merging,
   delaying or dropping a feature is such a decision too, not a side effect of a
   pull request. No shipped feature waits for a later 2.x release, because the
   updater offers v2.0.0 from its release and a missing feature would disappear for
   the people who use it (decided by the maintainer on 2026-12-29).
3. **An update keeps the user's installation and data.** v2.0.0 keeps the
   application identifier, executable name, MSI upgrade code, update signing key
   and data folders. It reads the existing settings and native history, and
   preserves settings it does not know.
4. **1.x keeps the Tauri interface.** The bridge release of
   [ADR 0025](0025-retire-sqlite-conversion-path-in-v2.md) is a Tauri release.
   v2.0.0 is the first GPUI release, and it contains no SQLite conversion.
5. **v2.0.0 is planned for February to March 2027, earlier if it is ready, and
   SQLite ends when the data allows it.** ADR 0025's six-month wait no longer
   applies. Since v1.14.0, product analytics reports how many installations are
   still on SQLite
   ([ADR 0028](0028-opt-in-product-analytics.md)). The maintainer decides from
   that share when conversion becomes required, when the bridge release ships and
   when v2.0.0 ships. The updater offers v2.0.0 from its release. This is a
   target: the date may move for the share, a missing feature or a platform.

   The share does not replace the safeguards. The updater offers 2.x only from
   the bridge release, and only when nothing is left to convert. A v2.0.0
   installed by hand or by a package manager over unconverted history stops and
   changes nothing. All preconditions in ADR 0025 still have to be met first.
6. **Windows, macOS on Apple Silicon and Linux switch together**, when all three
   pass the release gates in the tracking issue. Intel Macs are no longer
   supported. They and systems below the new minimum stay on the bridge release.
   A serious fix before v2.0.0 ships as a later 1.x release, which then becomes
   the bridge release.
7. **GPUI and its component library are pinned to exact versions** and upgraded
   as planned work. GPUI is pre-1.0 and allows breaking changes in any release.

## What has to be replaced

Tauri supplies more than the window. These parts need an owner before v2.0.0:

- **Installers.** `tauri-bundler` can be used without a Tauri app and keeps the
  current MSI upgrade code. `cargo-packager` would derive a different code and
  install a second copy beside the old one. Building and installing a test MSI
  settles the choice.
- **Updater.** The new one reads the same manifest format, checks the same
  signatures, and closes the database before the installer starts.
- **Tray, single instance, autostart and window state.** GPUI 0.3.0 has none of
  them. The running-instance lock keeps the current name, so that an old and a
  new version never open the database together.
- **Installer entry points.** The MSI runs the application's own executable to
  set up PawnIO ([ADR 0024](0024-external-component-setup.md)). That mode must
  work without a window or a GPU.
- **Interface tests.** Playwright and Vitest cannot drive a GPUI window. Their
  specs become the list of behavior to cover before React is removed.

## Alternatives

| Alternative                                            | Why not selected                                                                                                                         |
| ------------------------------------------------------ | ---------------------------------------------------------------------------------------------------------------------------------------- |
| Keep Tauri and React                                   | It keeps the two languages, the generated bindings and the WebView handling. It remains the fallback if the release gates cannot be met. |
| Ship the GPUI interface in a 1.x release               | The SQLite conversion screens would have to be written again in GPUI, only to be removed in v2.0.0.                                      |
| Ship both interfaces and let the user choose           | Every feature would be written and tested twice, and both would have to share one database owner.                                        |
| Replace the screens one at a time inside the Tauri app | The GPUI screens would need a window of their own beside the WebView, so users would meet two interfaces during the change.              |

## Consequences

- The interface, Core and persistence are built and tested in one language, and
  the command, event and binding layers disappear.
- Some behavior the WebView gave for free becomes our work: screen reader roles
  for every element, and text selection. GPUI also has no high contrast support;
  how well the shipped app follows Windows contrast themes has not been checked.
- GPUI has no blur of adjustable strength, neither behind the window nor behind a
  panel, so the Backdrop blur slider cannot be kept as it is. The maintainer decided
  on 2026-12-30: on or off on Windows and Linux, and the four levels of 1.x on macOS,
  with our own code.
- GPUI raises the minimum systems to about Windows 10 1903 (Zed's stated minimum)
  and macOS 12 (the version its shaders are built for). Neither has been tested.
- With GPUI 0.3.0 the window stays black on Linux with X11, no GPU driver and a
  Mesa older than 24.0.2, such as Ubuntu 22.04 on WSL. GPUI has merged our fix but
  not released it. The maintainer decided on 2026-12-30 that v2.0.0 ships with this
  as a known limitation instead of using a fork, because few systems are affected.
  The next GPUI release that the app takes up ends it.
- GPUI 0.3.0 wakes on every screen refresh on Windows, even with the window
  hidden. The unreleased fixes made no measurable difference on the test PC, so
  v2.0.0 does not wait for them. The release gate still measures this.
- Until v2.0.0 ships, a feature added to the 1.x interface has to be written
  twice.
- When v2.0.0 ships, this record replaces ADR 0009, ADR 0017 and
  [ADR 0027](0027-frontend-layer-boundaries-and-state-ownership.md). It also
  replaces the Tauri and frontend parts of ADR 0002,
  [ADR 0013](0013-centralized-live-process-polling.md),
  [ADR 0028](0028-opt-in-product-analytics.md) and
  [ADR 0032](0032-group-shipped-components-under-one-source-root.md). They stay
  in force for 1.x.
- [ADR 0037](0037-group-app-code-by-feature.md) is proposed and reorganizes the
  App crate that v2.0.0 replaces. Whether it is still worth doing is open.
