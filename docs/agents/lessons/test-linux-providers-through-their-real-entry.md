---
id: LRN-20261211-test-linux-providers-through-their-real-entry
status: promoted
cause_status: confirmed
scope: hardviz/core/src/infrastructure/providers/linux/**, hardviz/core/src/platform/linux/**
trigger: adding or changing a Linux provider that reads /sys, /proc or /dev, or runs a command such as ip, lspci, dmidecode or intel_gpu_top
failure_signature: "an audit of the Linux-only code on 2026-12-11 found bugs that the Ubuntu CI suite passed: ip addr stacked links (eth0.100@eth0) dropped every address, every default gateway was copied to every interface, a missing ip command emptied the network panel, the AMD SCLK regex never matched the kernel's '800 MHz (SCLK)' line, GPUs were named with the whole lspci line, and SMART skipped sdaa and mmcblk10"
root_cause: the older Linux providers hard-code their /sys, /proc and command sources, so their real entry points cannot run in a test; kernel.rs and procfs.rs test a copy of the parser written inside the test module, and the copy and its fixtures followed the author's assumption of the output format instead of a captured one
guardrail: the Linux provider bullets in .agents/rules/rust.md Testing
canonical_refs: .agents/rules/rust.md
verification: "a Linux provider's production function takes its root path or a command runner and is called by its tests; no test module redefines a parser the module itself uses; every fixture that stands for kernel or tool output names the machine, kernel or tool version it was captured from"
evidence: "PRs #3014 (net_sys stacked links), #3015 (per-interface gateways), #3016 (ip missing), #3019 (SMART names), #3021 (lspci names); hardviz/core/src/infrastructure/providers/linux/kernel.rs and procfs.rs test modules; nct6687_hwmon.rs sample_at as the testable pattern"
revalidate_when: the Linux providers are rewritten onto a shared sysfs root abstraction, or kernel.rs and procfs.rs no longer exist
---

# Test Linux providers through their real entry, with captured output

## Observation

The Ubuntu CI job runs every `hardviz-core` test, yet one audit of the Linux
providers found six user-visible bugs in code with tests beside it. Each sat
in a step the tests never ran: the `ip addr` interface regex, the gateway
attribution, the error path when `ip` is missing, the debugfs SCLK parse, the
lspci name and the `/dev` disk filter.

## Confirmed cause

- The older providers (`drm_sys`, `hwmon`, `kernel`, `procfs`, `net_sys`,
  `smart`, `platform/linux/gpu`) open fixed `/sys`, `/proc` and `/dev` paths
  or spawn a fixed command, so a test can reach only the pure helpers beside
  them.
- `kernel.rs` and `procfs.rs` test a parser redefined inside the test
  module. The production function is never called, and the SCLK fixture uses
  a `SCLK 1050 MHz` layout the kernel does not print.
- The newer hwmon providers (`nct6687_hwmon`, `asus_ec_hwmon`,
  `gigabyte_wmi_hwmon`, `nzxt_kraken2_hwmon`) take the sysfs root as an
  argument (`sample_at(sysfs: &Path)`) and run against fixture directories.
  They had no bug of this kind.

## Promotion

`.agents/rules/rust.md` Testing now requires a Linux provider to take its
root or command runner as an argument, forbids re-implementing the parser
under test, and asks fixtures that stand for kernel or tool output to name
their source.
