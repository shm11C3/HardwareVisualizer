# perf-monitor

A standalone CLI tool that launches the HardwareVisualizer binary, measures CPU and memory usage via [sysinfo](https://crates.io/crates/sysinfo), and asserts that the values stay within configurable thresholds. One run measures two phases of the same process: the **desktop** phase with the main window open after launch, then the **background** phase after the main window is closed to the tray.

## Quick Start

```bash
# Build (from repository root)
cargo build --release --manifest-path perf-monitor/Cargo.toml

# Run against a built binary
cargo perf-test -- --binary hardviz/app/target/release/hardware-visualizer.exe
```

The GPUI app has limits of its own. Always give it a data folder, or it opens the
history and the settings of the installed app:

```bash
cargo build -p hardviz-gpui --profile ci
cargo perf-test -- --binary target/ci/hardviz-gpui.exe \
  --config perf-monitor/perf-thresholds-gpui.toml -- --data-dir path/to/empty-folder
```

## CLI Options

| Option                 | Default                             | Description                         |
| ---------------------- | ----------------------------------- | ----------------------------------- |
| `--binary <PATH>`      | _(required)_                        | Path to the target binary           |
| `--config <PATH>`      | `perf-monitor/perf-thresholds.toml` | Path to the threshold config file   |
| `--warmup <SECONDS>`   | From config (15)                    | Minimum warmup before stabilization |
| `--duration <SECONDS>` | From config (60)                    | Measurement duration                |
| `--output <FORMAT>`    | `text`                              | Output format: `text` or `json`     |
| `-- <ARGUMENTS>`       | _(none)_                            | Arguments for the target binary     |

### Examples

```bash
# Short local test with text output
cargo perf-test -- --binary path/to/hardware-visualizer --warmup 5 --duration 10

# JSON output for CI
cargo perf-test -- --binary path/to/hardware-visualizer --output json > results.json
```

When `--output json` is used, machine-readable JSON is written to stdout and the normal text report is written to stderr. This keeps redirected JSON artifacts valid while still showing the full performance result in CI logs. The JSON report holds one object per phase under `desktop` and `background` (`null` when the background phase is not measured) and an overall `passed`.

## Configuration

Thresholds are defined in `perf-monitor/perf-thresholds.toml` for the Tauri app and
in `perf-monitor/perf-thresholds-gpui.toml` for the GPUI app.

```toml
[thresholds]
max_avg_cpu_percent = 5.0      # Average CPU (normalized 0-100%)
max_p95_cpu_percent = 10.0     # 95th percentile CPU
max_avg_app_memory_mb = 100.0  # Average launched app process RSS in MB
max_p95_app_memory_mb = 100.0  # 95th percentile launched app process RSS in MB
max_app_memory_growth_mb = 50.0 # App process memory growth over measurement
max_avg_memory_mb = 450.0      # Average process-tree RSS in MB, including WebView
max_p95_memory_mb = 500.0      # 95th percentile process-tree RSS in MB, including WebView
max_memory_growth_mb = 50.0    # Process-tree memory growth over measurement

[timing]
warmup_seconds = 15            # Minimum delay before stabilization checks
background_warmup_seconds = 30 # Minimum delay after the window hides, background phase
stabilization_timeout_seconds = 45 # Maximum additional stabilization wait
measurement_seconds = 60       # Measurement window
sample_interval_ms = 1000      # Sampling frequency
```

### Platform Overrides

Per-platform threshold overrides can be specified under `[platforms.<os>]`:

```toml
[platforms.windows]
max_avg_app_memory_mb = 80.0
max_p95_app_memory_mb = 100.0
max_avg_memory_mb = 600.0
max_p95_memory_mb = 600.0

[platforms.linux]
max_avg_app_memory_mb = 150.0
max_p95_app_memory_mb = 150.0
max_avg_memory_mb = 550.0
max_p95_memory_mb = 550.0

[platforms.macos]
max_avg_app_memory_mb = 150.0
max_p95_app_memory_mb = 150.0
max_avg_memory_mb = 600.0
max_p95_memory_mb = 650.0
```

Only the fields you specify are overridden; others inherit from `[thresholds]`.

### Background Overrides

The background phase uses the desktop thresholds for the current platform, then
applies the fields set under `[background]`:

```toml
[background]
max_avg_memory_mb = 400.0
```

## How It Works

1. **Launch** - Spawns the target binary as a subprocess with `HARDVIZ_CLOSE_TO_BACKGROUND=1`, so closing its window keeps it running regardless of the saved close-to-tray preference
2. **Minimum warmup** - Waits for the configured startup delay
3. **Stabilize** - Samples once per second until the same helper PID set and stable component RSS are observed for 10 consecutive samples, or fails after `stabilization_timeout_seconds`
4. **Measure desktop** - Samples CPU and process-tree RSS at `sample_interval_ms` intervals using `sysinfo`
5. **Close to background** - Posts `WM_CLOSE` to the visible windows of the app (class `Tauri Window`, or `Zed::Window` for GPUI) and waits up to 15 seconds for them to hide. Other top-level windows the app owns, such as the single-instance and event-target windows, report themselves visible and are left alone. This is the same close path a user takes, including the WebView2 suspension of the Tauri app
6. **Stabilize and measure background** - Waits at least `background_warmup_seconds`, then repeats steps 3 and 4. The minimum is needed because WebView2 releases its memory some time after suspension, after RSS has already looked flat for a full stability window
7. **Terminate** - Kills the process (RAII guard ensures cleanup on errors)
8. **Report** - Computes statistics (avg, max, P95, memory growth) per phase and checks each against its thresholds

Steps 5 and 6 run on Windows only, the platform the performance workflow runs on and the only one where the app suspends hidden WebViews. Other platforms report the background phase as not measured, and the result is decided by the desktop phase.

RSS is considered stable when the median shift between the first and second
halves of the 10-sample window is at most 5 MiB for the app, WebView, and other
helper components. A fixed delay alone is insufficient because shared runners
can finish WebView startup at different times.

Memory samples track both the launched app process RSS and the total process-tree RSS that includes associated helper processes. Helpers are discovered by walking the `parent()` chain from the launched PID. Windows and macOS also include WebView helper processes that were created after launch and expose the target app identity in process metadata, because WebView helpers are not always reliably parented under the app PID.

### Metrics

| Metric                 | Description                                                                                           |
| ---------------------- | ----------------------------------------------------------------------------------------------------- |
| CPU Avg / P95          | Launched process CPU usage normalized by logical CPU count (0-100%)                                   |
| App Memory Avg / P95   | Launched app process Resident Set Size (RSS) in MB                                                    |
| Total Memory Avg / P95 | Total process-tree RSS in MB, including WebView                                                       |
| Memory Growth          | Median of the last five RSS samples minus the median of the first five samples for each memory budget |
| Memory Breakdown       | Parent, WebView, and other helper RSS breakdown in text and JSON reports                              |

### Exit Code

- `0` - All thresholds passed in every measured phase
- `1` - One or more thresholds exceeded in any phase, or an error occurred

### Troubleshooting

If the monitor fails with `Process exited during desktop warmup (exit status: exit code: 0)`, check for an already-running HardwareVisualizer instance. The app uses Tauri's single-instance plugin, so a second launch can hand off to the existing instance and exit before sampling begins. The GPUI app does the same, but not with `--data-dir`.

```powershell
Get-Process hardware-visualizer -ErrorAction SilentlyContinue
Stop-Process -Name hardware-visualizer
```

## CI Integration

The GitHub Actions workflow (`.github/workflows/perf-test.yml`) runs daily at 03:00 JST:

- Builds the Tauri app and perf-monitor on the active performance matrix, and the GPUI app in a job of its own
- Currently runs the performance gate on Windows only
- Uploads JSON results as artifacts
- Creates or updates a GitHub Issue when any threshold is exceeded
- Labels performance test issues with `type:performance`, `status:regression`,
  and `source:performance-test`

## Project Structure

```
perf-monitor/
  Cargo.toml          # Crate manifest
  src/
    main.rs            # CLI entry point (clap)
    config.rs          # TOML config loader with platform and background overrides and validation
    main_window.rs     # Closes the app window to move it to the background (Windows)
    monitor.rs         # Process launch, sysinfo sampling, statistics
    report.rs          # Text and JSON report formatting
```
