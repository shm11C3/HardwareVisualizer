# perf-monitor

A standalone CLI tool that launches the HardwareVisualizer binary, measures CPU and memory usage via [sysinfo](https://crates.io/crates/sysinfo), and asserts that the values stay within configurable thresholds. One run measures two phases of the same process: the **desktop** phase with the main window open after launch, then the **background** phase after the main window is closed to the tray.

## Quick Start

```bash
# Build (from repository root)
cargo build --release --manifest-path perf-monitor/Cargo.toml

# Build the app and measure it
cargo build -p hardviz-gpui --profile ci
cargo perf-test -- --binary target/ci/hardviz-gpui.exe -- --data-dir path/to/empty-folder
```

Always give the app a data folder, or it opens the history and the settings of the
installed app.

## CLI Options

| Option                 | Default                                  | Description                         |
| ---------------------- | ---------------------------------------- | ----------------------------------- |
| `--binary <PATH>`      | _(required)_                             | Path to the target binary           |
| `--config <PATH>`      | `perf-monitor/perf-thresholds-gpui.toml` | Path to the threshold config file   |
| `--warmup <SECONDS>`   | From config (15)                         | Minimum warmup before stabilization |
| `--duration <SECONDS>` | From config (60)                         | Measurement duration                |
| `--output <FORMAT>`    | `text`                                   | Output format: `text` or `json`     |
| `-- <ARGUMENTS>`       | _(none)_                                 | Arguments for the target binary     |

### Examples

```bash
# Short local test with text output
cargo perf-test -- --binary path/to/hardviz-gpui --warmup 5 --duration 10 \
  -- --data-dir path/to/empty-folder

# JSON output for CI
cargo perf-test -- --binary path/to/hardviz-gpui --output json \
  -- --data-dir path/to/empty-folder > results.json
```

When `--output json` is used, machine-readable JSON is written to stdout and the normal text report is written to stderr. This keeps redirected JSON artifacts valid while still showing the full performance result in CI logs. The JSON report holds one object per phase under `desktop` and `background` (`null` when the background phase is not measured) and an overall `passed`.

## Configuration

Thresholds are defined in `perf-monitor/perf-thresholds-gpui.toml`. For example:

```toml
[thresholds]
max_avg_cpu_percent = 5.0      # Average CPU (normalized 0-100%)
max_p95_cpu_percent = 10.0     # 95th percentile CPU
max_avg_app_memory_mb = 140.0  # Average launched app process RSS in MB
max_p95_app_memory_mb = 145.0  # 95th percentile launched app process RSS in MB
max_app_memory_growth_mb = 20.0 # App process memory growth over measurement
max_avg_memory_mb = 140.0      # Average process-tree RSS in MB
max_p95_memory_mb = 145.0      # 95th percentile process-tree RSS in MB
max_memory_growth_mb = 20.0    # Process-tree memory growth over measurement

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
[platforms.linux]
max_avg_app_memory_mb = 150.0
max_avg_memory_mb = 150.0
```

Only the fields you specify are overridden; others inherit from `[thresholds]`.

### Background Overrides

The background phase uses the desktop thresholds for the current platform, then
applies the fields set under `[background]`:

```toml
[background]
max_avg_memory_mb = 115.0
```

## How It Works

1. **Launch** - Spawns the target binary as a subprocess with `HARDVIZ_CLOSE_TO_BACKGROUND=1`, so closing its window keeps it running regardless of the saved close-to-tray preference
2. **Minimum warmup** - Waits for the configured startup delay
3. **Stabilize** - Samples once per second until the same helper PID set and stable component RSS are observed for 10 consecutive samples, or fails after `stabilization_timeout_seconds`
4. **Measure desktop** - Samples CPU and process-tree RSS at `sample_interval_ms` intervals using `sysinfo`
5. **Close to background** - Posts `WM_CLOSE` to the visible windows of the app (class `Zed::Window`) and waits up to 15 seconds for them to hide. Other top-level windows of the process are left alone. This is the same close path a user takes
6. **Stabilize and measure background** - Waits at least `background_warmup_seconds`, then repeats steps 3 and 4. The minimum is needed because memory can be released some time after the window hid, when RSS has already looked flat for a full stability window
7. **Terminate** - Kills the process (RAII guard ensures cleanup on errors)
8. **Report** - Computes statistics (avg, max, P95, memory growth) per phase and checks each against its thresholds

Steps 5 and 6 run on Windows only, the platform the performance workflow runs on. Other platforms report the background phase as not measured, and the result is decided by the desktop phase.

RSS is considered stable when the median shift between the first and second
halves of the 10-sample window is at most 5 MiB for the app and for its helper
processes. A fixed delay alone is insufficient because shared runners can
finish the startup at different times.

Memory samples track both the RSS of the launched process and the total RSS of its process tree. Helper processes are found by walking the `parent()` chain from the launched PID.

### Metrics

| Metric                 | Description                                                                                           |
| ---------------------- | ----------------------------------------------------------------------------------------------------- |
| CPU Avg / P95          | Launched process CPU usage normalized by logical CPU count (0-100%)                                   |
| App Memory Avg / P95   | Launched app process Resident Set Size (RSS) in MB                                                    |
| Total Memory Avg / P95 | Total process-tree RSS in MB                                                                          |
| Memory Growth          | Median of the last five RSS samples minus the median of the first five samples for each memory budget |
| Memory Breakdown       | RSS of the app and of its helper processes, in text and JSON reports                                  |

### Exit Code

- `0` - All thresholds passed in every measured phase
- `1` - One or more thresholds exceeded in any phase, or an error occurred

### Troubleshooting

If the monitor fails with `Process exited during desktop warmup (exit status: exit code: 0)`, check for an already-running HardwareVisualizer instance. A second launch hands off to the existing instance and exits before sampling begins. This does not happen with `--data-dir`.

## CI Integration

The GitHub Actions workflow (`.github/workflows/perf-test.yml`) runs daily at 03:00 JST:

- Builds the app and perf-monitor, and measures the app with an empty data folder
- Runs on Windows only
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
