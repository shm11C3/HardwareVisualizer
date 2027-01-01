mod config;
mod main_window;
mod monitor;
mod report;

use std::ffi::OsString;
use std::path::PathBuf;
use std::process::ExitCode;

use clap::Parser;

use config::Config;
use monitor::{Phase, run_monitor};
use report::{OutputFormat, format_report};

#[derive(Parser)]
#[command(name = "perf-monitor")]
#[command(about = "Performance monitor for HardwareVisualizer")]
struct Cli {
  /// Path to the target binary
  #[arg(long)]
  binary: PathBuf,

  /// Path to the threshold config file
  #[arg(long, default_value = "perf-monitor/perf-thresholds-gpui.toml")]
  config: PathBuf,

  /// Minimum warmup duration before process-tree stabilization
  #[arg(long)]
  warmup: Option<u64>,

  /// Measurement duration in seconds
  #[arg(long)]
  duration: Option<u64>,

  /// Output format
  #[arg(long, default_value = "text")]
  output: OutputFormat,

  /// Arguments for the target binary, after `--`
  #[arg(last = true)]
  arguments: Vec<OsString>,
}

fn main() -> ExitCode {
  let cli = Cli::parse();

  if !cli.binary.exists() {
    eprintln!("Error: binary not found: {}", cli.binary.display());
    return ExitCode::FAILURE;
  }

  let config = match Config::load(&cli.config) {
    Ok(mut c) => {
      if let Some(w) = cli.warmup {
        c.timing.warmup_seconds = w;
      }
      if let Some(d) = cli.duration {
        c.timing.measurement_seconds = d;
      }
      c
    }
    Err(e) => {
      eprintln!("Error: failed to load config: {e}");
      return ExitCode::FAILURE;
    }
  };

  let desktop_thresholds = config.effective_thresholds(Phase::Desktop);
  let background_thresholds = config.effective_thresholds(Phase::Background);

  match run_monitor(&cli.binary, &cli.arguments, &config.timing) {
    Ok(run) => {
      let passed = format_report(
        &run,
        &desktop_thresholds,
        &background_thresholds,
        cli.output,
      );
      if passed {
        ExitCode::SUCCESS
      } else {
        ExitCode::FAILURE
      }
    }
    Err(e) => {
      eprintln!("Error: monitoring failed: {e}");
      ExitCode::FAILURE
    }
  }
}
