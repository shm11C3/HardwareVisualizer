# Linux Hardware Captures

Most Linux provider bugs came from real hardware output that the code did not
expect: dmidecode sizes in GiB, a new lspci line format, the `sdaa` disk name,
PCI domains, unusual network interfaces. A Linux hardware capture saves what
the providers read on one real machine, masked for publication, so that a test
can replay it as a fixture.

[`scripts/diagnostics/capture-linux-dump.sh`](../../scripts/diagnostics/capture-linux-dump.sh)
makes the capture. It is the Linux counterpart of
[`capture-superio-hm-dump.ps1`](../../scripts/diagnostics/capture-superio-hm-dump.ps1).
The script header is the full reference; this page is the short version.

## Run it

From the repository root, on the Linux machine to capture:

```sh
sudo sh scripts/diagnostics/capture-linux-dump.sh
```

Without `sudo` the script still captures sysfs, procfs, `lspci` and `ip`, and
records dmidecode and smartctl as skipped. It never calls `sudo` or `pkexec`
itself. `--with-root` runs the root-only commands as the current user, for an
account that has been given access to them. `--output DIR` changes the
default output, `tmp/linux-dump-<UTC time>/`, and the script refuses a
directory that already exists. Under `sudo`, the output is handed back to the
invoking user.

## What it writes

| Path                              | Content                                                                                                                                                                                                                    |
| --------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `sys/`                            | `/sys/class/{hwmon,drm,net,dmi}`, the devices and drivers of `/sys/bus/{pci,platform,hid,wmi,i2c}`, and the devices, drivers and modules they link to. Symlinks keep their relative targets.                               |
| `proc/meminfo`                    | `/proc/meminfo`                                                                                                                                                                                                            |
| `dev-names.txt`                   | The names in `/dev`, which `smart.rs` filters for disks                                                                                                                                                                    |
| `commands/<id>.stdout`, `.stderr` | `lspci -vmm -D`, `ip addr`, `ip route`, `ip -6 route`, and as root `dmidecode --type memory --type 127`, `smartctl --scan-open -j` and `smartctl -a -j [-d TYPE] DEVICE` for each scanned device and each `/dev` candidate |
| `manifest.json`                   | Versions, commands, unreadable attributes and masking rules                                                                                                                                                                |

Each sysfs attribute is read at most once, with a 2-second timeout and at most
64 KiB; one that times out or fails is not read again.
PCI `power/runtime_status` is read before anything else, because reading
another attribute can resume a suspended device. Binary attributes (`config`,
`rom`, `vpd`, `eeprom`, `edid`, ...) are kept as empty files, and write-only
attributes (`bind`, `unbind`, `remove`, ...) are not read.

`manifest.json` keys that a replay test reads:

- `schema` (`hardwarevisualizer.linux-dump.v1`) and `script_version`.
- `system.os_release`, `system.kernel` and `tools`: the distribution, kernel
  and tool versions.
- `commands[]`: `id`, `argv`, `status` (`ran`, `skipped` or `missing`), and
  for a run command `exit_code`, `timed_out`, `stdout` and `stderr`, relative
  to the capture directory.
- `sysfs.unreadable`, `sysfs.timed_out` and `sysfs.binary_kept_empty`: the
  attributes that are absent or empty in `sys/` and why.
- `masking.rules` and `masking.distinct_values_masked`.

## Before committing a capture

The script masks, consistently within one capture, MAC and other hardware
addresses, interface names built from a MAC, IP addresses in `ip` output
(keeping family, link-local versus global and prefix length), serial numbers,
UUIDs and asset tags in sysfs, uevent, dmidecode and smartctl output, and the
hostname. `manifest.json` lists the exact rules. Read the capture before
adding it to the repository: anything outside those rules is published as
captured.

The capture does not include NVML readings, `intel_gpu_top` samples or the
app's own cache files, which are not plain system inputs.

## Turn a capture into a fixture

A capture cannot be committed as it is. Its sysfs paths contain colons and
symlinks, which a Windows checkout cannot hold, and most of it is never read.
Archive it on the Linux machine, then convert the archive on any platform:

```sh
tar czf linux-dump.tar.gz -C tmp linux-dump-<UTC time>
node scripts/diagnostics/linux-capture-to-fixture.mjs linux-dump.tar.gz \
  hardviz/core/src/infrastructure/providers/linux/testdata/captures/<machine>
```

[`linux-capture-to-fixture.mjs`](../../scripts/diagnostics/linux-capture-to-fixture.mjs)
reads the archive without extracting it and writes:

| Path                              | Content                                                                                                                                                                                                                                                                   |
| --------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `capture.json`                    | `/sys/class/{drm,hwmon,net,dmi}` and the devices they link to, the identity files of every PCI function, and `/proc/meminfo`, as text keyed by path; the symlinks among them with their relative targets; the `/dev` names; and each command's argv, status and exit code |
| `commands/<id>.stdout`, `.stderr` | The command outputs; an empty stream is left out                                                                                                                                                                                                                          |

A binary attribute the capture did not keep empty is left out and listed in
`binary_left_out`. The script selects and masks nothing more, so read the
result before committing it, as for the capture itself.

Tests load a fixture with
`crate::infrastructure::providers::linux::captured::Capture::load`, which
rebuilds `sys/`, `proc/` and `dev/` in a temporary directory, and pass its
paths and recorded command outputs to a provider's real entry.
