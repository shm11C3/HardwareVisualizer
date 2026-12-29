# HardwareVisualizer on GPUI

The HardwareVisualizer interface rebuilt with [GPUI](https://www.gpui.rs/), running
`hardviz-core` in the same process instead of behind Tauri and a WebView. It is not shipped yet.
[#3303](https://github.com/shm11C3/HardwareVisualizer/issues/3303) lists what is missing before it
replaces the Tauri interface in v2.0.0.

## Run

```sh
cargo run -p hardviz-gpui --release              # this machine
cargo run -p hardviz-gpui --release -- --demo    # generated data, nothing is read or saved
```

The first build takes several minutes, mostly DuckDB. On Ubuntu it needs `libx11-xcb-dev` and
`libxkbcommon-x11-dev` besides the packages Tauri needs.

## Test

```sh
cargo nextest run -p hardviz-gpui
cargo nextest run -p hardviz-gpui --test start --run-ignored only
```

The second command opens the app and takes a picture of the whole screen to check that something is
drawn. CI runs both on Windows, macOS and Ubuntu.

Settings and history are kept in a folder of their own: `HardwareVisualizerGpuiPoc` under
`%APPDATA%` on Windows, `~/Library/Application Support` on macOS and `~/.config` on Linux.
`--data-dir <path>` uses another folder. Never point it at the folder of an installed
HardwareVisualizer: a native history database has a single owner.

To look at real history, close the installed app and copy `hv-database.duckdb`,
`hv-database.duckdb.wal` if there is one, and `hv-database.authority.json` into a new folder, then
pass that folder. Leave the app's `settings.json` behind: this app does not know every
value the app writes. Without it drives get a new identity, so Storage Health lists each of them
twice.

At startup it deletes history older than a year unless told otherwise. If the copy goes further
back, put a `settings.json` with `{ "retentionDays": 36500 }` in the folder before the first start.

It was developed on Windows. On virtual machines it also ran on macOS 26 (Apple Silicon), Ubuntu
22.04 and Ubuntu 24.04. On Ubuntu 22.04 with X11 and no GPU driver the window stays black; start it
with `VK_DRIVER_FILES=/nonexistent` there to draw with OpenGL.

## Screens

| Screen                | What it covers                                                                                       |
| --------------------- | ---------------------------------------------------------------------------------------------------- |
| Performance           | Live gauges, the last 60 seconds, processes, cores, power, motherboard sensors                       |
| System Specifications | Hardware, volumes, Storage Health and network on one page, with a copy button                        |
| Insights: History     | One period for every chart and the process list. Drag across a chart to narrow the period            |
| Insights: Cooling     | The observation sentence and the daily CPU temperature                                               |
| Settings              | Language (English, Japanese, Russian), color mode, temperature unit, history recording and retention |

Making the window small, or just low, turns Performance into three rows of readings, in place of a separate
compact view. The live charts move at a constant speed, two seconds behind the numbers. With
animations turned off in Windows they step once per second instead. `Ctrl+1`, `Ctrl+2`, `Ctrl+3` and `Ctrl+,` switch screens, with `⌘` instead of `Ctrl` on macOS.

## Layout

- `src/backend/`: data sources. `machine.rs` runs Core's collector and archive, `demo.rs`
  generates a fictional machine, `database.rs` reads history.
- `lang/`: the texts, one folder per language. `lang/README.md` says how to add one.
- `src/instance/`: one running app per user, found the same way as by 1.x.
- `src/live.rs`: live state shared by the screens.
- `src/ui/`: gauge, chart and other drawing parts.
- `src/views/`: the screens.

The icons in `assets/icons/` are from [Phosphor Icons](https://phosphoricons.com/) under the MIT
license in `assets/icons/LICENSE-phosphor`.
