# HardwareVisualizer on GPUI

The HardwareVisualizer interface rebuilt with [GPUI](https://www.gpui.rs/), running
`hardviz-core` in the same process. It replaces the Tauri and React interface of 1.x in v2.0.0
([ADR 0038](../../docs/adr/0038-replace-tauri-and-react-with-gpui.md)), and
[#3303](https://github.com/shm11C3/HardwareVisualizer/issues/3303) lists what is missing before that.

## Run

```sh
cargo run -p hardviz-gpui                        # this machine, development data
cargo run -p hardviz-gpui --release -- --demo    # generated data, nothing is read or saved
```

The first build takes several minutes, mostly DuckDB. [CONTRIBUTING](../../CONTRIBUTING.md#setup)
lists the libraries it needs on Ubuntu.

It was developed on Windows. On virtual machines it also ran on macOS 26 (Apple Silicon), Ubuntu
22.04 and Ubuntu 24.04. On Ubuntu 22.04 with X11 and no GPU driver the window stays black; start it
with `VK_DRIVER_FILES=/nonexistent` there to draw with OpenGL.

## Test

```sh
cargo nextest run -p hardviz-gpui # on Linux after `dbus-run-session --`, for a test of the tray
cargo nextest run -p hardviz-gpui --test start --run-ignored only
```

The second command opens the app with an empty data folder and takes a picture of the whole screen to
check that something is drawn. It lets the app record for a few seconds, ends it, starts it again, and
then reads what the first run recorded. CI runs both on Windows, macOS and Ubuntu.

The tests in `src/views/tests/` open the main window on generated data, without a display. They find
a control by its role and name in the accessibility tree and use it with the keyboard, so they also
fail when a screen reader or the keyboard can no longer reach it. A test cannot see colors or
positions. When a control cannot be found, the test lists what there is.

Neither a test nor a screen reader can see a plain string. Text that stands on its own is a `label` or
`heading_label` (`src/ui/label.rs`), as `note`, `numeric` and `pill` already are. When the name of a
row or a control repeats the text inside it, wrap that in `named`, or it is read twice.

Text that appears while the user is elsewhere is not read out either, whatever its role. Use
`announced_note` for the outcome of an action and `failure_note` for a failure (`src/ui/parts.rs`).

Windows and macOS offer assistive technology a press or a choice only for some combinations of role,
state and handler. `assistive.rs` checks this for the controls of every screen, so add new menus and
forms to it. It also compares the texts that the app draws with those in the accessibility tree, and
fails when one is missing. It finds only what a test opens, so add new dialogs and pages too.

In a test it is always noon of the same day, because the generated data depends on the time. Code asks
`clock::now` or `clock::local_now` (`src/clock.rs`) and never chrono itself. To look for a test that
fails at another time, set `HARDVIZ_TEST_TIME=2026-01-01T00:00:00`, and `TZ` for another time zone.

A test must not press the switches that change the system, such as "Start when you sign in": generated
data keeps them harmless, but [mutation testing](../../docs/development/mutation-testing.md) can turn
that protection off.

## Data

A release build uses the settings and the history of the installed HardwareVisualizer. When that app
is running, starting this one only brings its window forward. A debug build uses the
`HardwareVisualizerDev` folder, as a development build of 1.x does.

When the history format of `main` is newer than that of the installed app, a release build upgrades the
history, and the installed app can no longer open it. The history from before stays beside it as
`hv-database-before-upgrade-<time>.duckdb`, a backup that a restore can read. Only the newest one is kept.
Without enough free space the history is upgraded without that backup, so copy it yourself first.

Settings > History makes a backup and restores one. A restore replaces the history and most of the
settings, starts the app again, and keeps the history from before as
`hv-database-before-restore-<time>.duckdb`. These files, and the folders of histories that could not be
opened (`hv-database-unopened-<time>`), are listed there and can be deleted. With `--demo` nothing is written or read, but the app does
start again.

`--data-dir <path>` uses another folder and starts beside the installed app. To try a build on a copy
of real history, close the installed app and copy `hv-database.duckdb`, `hv-database.duckdb.wal` if
there is one, `hv-database.authority.json` and `settings.json` into a new folder. Without
`settings.json`, history older than a year is deleted at startup, and Storage Health lists each drive
twice.

Each start writes a log file, in the folder 1.x uses. Files older than 90 days are deleted.

| System            | Folder                                                                |
| ----------------- | --------------------------------------------------------------------- |
| Windows           | `%LOCALAPPDATA%\HardwareVisualizer\logs`                              |
| macOS             | `~/Library/Logs/HardwareVisualizer`                                   |
| Linux             | `$XDG_DATA_HOME/HardwareVisualizer/logs`, usually in `~/.local/share` |
| With `--data-dir` | `logs` in that folder                                                 |

When the app crashes, the reason is in the log file, and a second process shows it in a window with a
way to start again. The app starts that process with `--crashed <reason>`.

`RUST_LOG` changes what is logged. `--demo` logs to the terminal only.

`settings.json` and `store.json` (the open screen, the Insights tab, the side menu, the chosen GPU) have
the format of 1.x. The app reads the values it has a use for, and writes only the ones that change. The
first window opens where 1.x left its own, which is in `.window-state.json`. After that the app keeps
the place in `store.json`. On Linux the size of 1.x is wrong when the desktop is scaled.

## Usage statistics

Off until the user agrees ([ADR 0028](../../docs/adr/0028-opt-in-product-analytics.md)). The first start asks once, after the window has
opened, and "Product analytics" in Settings changes the answer later. Escape and quitting count as a no.
The answer is under `productAnalytics` in `settings.json`, where 1.x keeps it too, so nobody who has
answered in 1.x is asked again about the same contract.

Versions before 2.0.0 save the answer and send nothing. They share the settings of 1.x, which would
otherwise skip the days they had reported. `--demo` does not ask, and forgets the answer.

## External Access

Settings calls it MCP. Lets AI clients read what the app knows through [`hardviz-mcp`](../mcp/README.md)
([ADR 0039](../../docs/adr/0039-hardviz-api-and-local-mcp-server.md)). Off until the user has read what
it allows and agreed. Only a development build offers it, until an update ends the MCP servers that
keep the executable in use and Settings explains how to set up an AI client (`IS_AVAILABLE` in
`src/backend/external_access.rs`).

- `--mcp` as the first argument makes the app the MCP server of an AI client instead of opening a
  window (`src/startup/mcp.rs`). It runs before everything else in `main`, reads no file and writes
  nothing but MCP to standard output. It asks the running app for each answer.
- While it is off there is no endpoint, no subscription to the snapshots and no stored one.
- `answers.rs` and `archive.rs` in `src/backend/external_access/` name every field that leaves the app. Before you add one, read
  "What is never returned" in the [design](../../docs/design/hardviz-api.md).
- When the text the user agrees to names something new, raise `CURRENT_VERSION` in
  `ExternalAccessSettings`, so that they are asked again.
- `externalAccess` in `settings.json` has the choice. A restore keeps the one of this PC.

## Notices at the start

After the window has opened the app shows at most one of them at a time, before the question about usage
statistics:

- When the history could not be opened, nothing is recorded, and the app says so (`src/notices/history_problem.rs`).
  Try again restarts the app. Starting with an empty history asks once more and moves the old files to
  `hv-database-unopened-<time>` in the data folder. Restoring a backup leads to Settings > History, where
  the backups that the app made itself are listed too; the restore then moves the old files the same way.
  For a history of a newer version it leads to the download page instead of trying again. A start at
  sign-in opens the window for this instead of staying in the tray. Insights leads back to it.
- Performance says which readings need the sensor service or PawnIO. It can be hidden until the next
  start or for good.

What the user hid for good in 1.x stays hidden. Drives that need smartctl say so on System
Specifications, in place of the dialog of 1.x.

## Updates

The packages look for a newer version at the start and every six hours (`src/update/mod.rs`). They read
`latest-v2.json` of the newest stable release on GitHub, which lists the file for each kind of package. An
installed prerelease looks at all releases, so it also learns of the next prerelease.

A new version is announced once in a dialog, after every other notice. A later check does not interrupt: the
dialog waits for the next window. After that the side menu and the menu of the tray icon lead to it. An
installation by pacman is not told, because its package comes from elsewhere, and neither is an app that was
only unpacked. A build without a package, `--demo` and `--data-dir` do not look at all.

The app installs the update when the user says so, and starts again. It accepts only a file that was signed with
the key of the releases, for the version that was offered (`src/update/download.rs`). What follows depends on the
package (`src/update/install/`):

- **Windows**: the app quits first, because the files of a running app cannot be replaced, and then starts the
  installer, which starts the new version. If the installer fails, or the user refuses it the rights, the app
  starts again as it was.
- **deb and rpm**: `apt-get`, `dnf` or `zypper` installs the package through `pkexec`, so that new dependencies are
  installed too.
- **AppImage and macOS**: the file or the bundle is replaced. macOS asks for a password when the user may not
  change the folder.

Another program of the same user must not exchange the file while the system asks for administrator rights. On
Linux and macOS the commands that run as root install a copy of their own, which they compare with the digest of
the checked file first. On Windows the file stays open, and nobody can write or delete it, until the installer has
ended.

## Closing and the tray

The first close asks whether to keep running in the background. After that, "Close to tray instead of
quitting" in Settings decides. In the background only the window is gone: recording goes on, and the
icon in the tray or the menu bar opens the window again. Starting the app again does so too, and so
does the Dock icon on macOS.

"Start when you sign in" in Settings registers the app under the entry that 1.x uses, with
`--autostart`. The app then starts in the tray, whatever "Close to tray" says, and opens its window only
when the desktop shows no tray icons. An entry from 1.x gets the argument at the next start.

"Run as administrator on startup" (Windows) is offered only while it is on from 1.x. The app then starts
itself again as administrator and passes `--wait-for-parent <process id>:<creation time>`, so that the
new process waits until the old one has ended.

On Linux the desktop has to show tray icons, for which GNOME needs an extension. Without one, closing
the window quits the app.

"Tray widget" in Settings puts live readings at the icon: in its tooltip, beside it in the macOS menu
bar, and at the top of its menu on Linux, where GNOME shows no tooltip. Of several GPUs it shows the
highest reading. On Windows a click on the icon then opens a small window with the readings instead of
the app.

`HARDVIZ_CLOSE_TO_BACKGROUND=1` closes to the background without asking, whatever is saved.

## Started by an installer

On Windows the MSI starts the app with these arguments. It then opens no window and ends
with an exit code.

| Arguments                               | What it does                                                                                                                                               |
| --------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `--external-component-setup pawnio`     | Installs PawnIO ([ADR 0024](../../docs/adr/0024-external-component-setup.md)). Needs administrator rights                                                  |
| `--external-component-refresh pawnio`   | Replaces outdated PawnIO files after an upgrade ([ADR 0026](../../docs/adr/0026-refresh-outdated-external-component-files.md)). Needs administrator rights |
| `--external-component-notice uninstall` | Says before an uninstall that PawnIO stays, if it is installed                                                                                             |
| `--replace-setup user`                  | Removes what `setup.exe` of 1.x has installed for this user, see `src/startup/former_setup.rs`                                                             |
| `--replace-setup machine`               | Changes the entry that starts 1.x with the system for every user. Needs administrator rights                                                               |

"Install PawnIO" in Settings starts the app as administrator with the first of them, and only when it is
installed under Program Files. Where the Sensors panel lacks readings because of the sensor service or
PawnIO, a button leads there.

## Screens

| Screen                | What it covers                                                                                                            |
| --------------------- | ------------------------------------------------------------------------------------------------------------------------- |
| Performance           | Live gauges, the last 60 seconds, processes, cores, power, motherboard sensors                                            |
| System Specifications | Hardware, volumes, Storage Health and network on one page, with a copy button                                             |
| Insights: History     | One period for every chart and the process list. Drag, the wheel, or two dates with times change it, and it can be undone |
| Insights: Cooling     | Whether the cooling got worse, each load against the baseline, what moved with it, and what a hardware change did         |
| Insights: Activity    | Which apps kept the CPU or GPU busy, by day on a timeline or compared app by app, with the peaks of the machine           |
| Insights: Storage     | The health, wear and writes of each drive, how full each volume was, and where the recent trend leads                     |
| Settings              | General, appearance, history, sensors, privacy and About on one page, with the licenses and the compatibility report      |

"Edit panels" on Performance hides, shows and orders what is below the cards, as in 1.x. While it is on, each
panel has a button to hide it and a grip to drag it by, and the hidden panels are in a strip above. With the
keyboard, Space on the grip picks a panel up, the arrow keys move it, Space puts it down and Escape cancels.
What a hidden panel shows is not read.

"Monitor" shows only the graph, with the current values in large type above it. A click on one hides its
line. One graph or one per line, the power graph and the margin are changed there as well.

The background picture can be a GIF. A GIF that moves is kept as it is beside the PNG files, its decoded
frames take at most 64 MiB, so a long or large one is shown at a lower resolution, and it plays only while
the window is visible. With animations turned off in the system it shows its first frame.

Another background picture fades in after the one before has faded out, half a second each as in 1.x. With
animations turned off in the system it changes at once. An added picture that is not a moving GIF is saved
with at most 3840 pixels on its longer side, because no more of it is ever shown.

The mini monitor replaces the compact view of 1.x: a window with only three rows of readings, which keeps its
own size and place and is open again after a restart. An arrow at its upper left, Escape and the shortcuts
of the screens bring the usual window back. Making the usual window small, or just low, shows the same rows. The
live charts move at a constant speed, two seconds behind the numbers. With
animations turned off in the system they step once per second instead. `Ctrl+1`, `Ctrl+2`, `Ctrl+3` and `Ctrl+,` switch screens, with `⌘` instead of `Ctrl` on macOS.

`F11` and a button in the side menu turn full screen on and off, on macOS also `⌃⌘F`. The app opens in full
screen again after a restart. A closed side menu is hidden there: a button to open it shows when the pointer is
at the left edge, and one to leave full screen at the top.

macOS shows a menu bar in the language of the app. `⌘Q` ends the app without asking, `⌘W` does the same as the
close button, and `⌘H`, `⌥⌘H` and `⌘M` hide and minimize as in other apps. Without a window it can still open a
screen or end the app.

## Layout

- `src/appearance/`: how the window looks: theme, transparency, pictures, burn-in protection, less motion.
- `src/backend/`: data sources. `machine.rs` runs Core's collector and archive, `demo.rs`
  generates a fictional machine, `database.rs` reads history.
- `src/clock.rs`: what time it is.
- `src/insights/`: recorded data and what it says.
- `src/monitoring/`: current readings (`live.rs`, shared by the screens), which panels Performance shows
  (`panels.rs`), and what is missing.
- `src/notices/`: what the app says or asks at the start.
- `src/saved/`: the settings, the view state and what else the app keeps, and where.
- `src/startup/`: how the process starts: with the system, as administrator, from an installer, or as the
  second one (`instance/`). Also the log file and the crash screen.
- `src/text/`: language and number formats. The texts are in `lang/`, one folder per language.
  `lang/README.md` says how to add one.
- `src/tray/`: the icon and its menu, the live readings at the icon (`widget.rs`), and the small window
  with the readings on Windows (`flyout.rs`).
- `src/ui/`: gauge, chart and other drawing parts.
- `src/update/`: looking for a newer version and installing it.
- `src/views/`: the screens.
- `src/window/`: the main window, where it opens, and the menu bar on macOS.

The icons in `assets/icons/` are from [Phosphor Icons](https://phosphoricons.com/) under the MIT
license in `assets/icons/LICENSE-phosphor`.
