# Spec: CPU temperature on Linux through the bound coretemp and k10temp drivers

| Field | Value |
| --- | --- |
| Revision | 1 |
| Status | Implementation-ready (rev 1) |
| Scope | Experimental, read-only CPU package temperature on x86-64 Linux, plus Intel per-core temperatures, from an already bound kernel `coretemp` (Intel) or `k10temp` (AMD) hwmon endpoint. AMD CCD temperatures, Arm hosts, thermal zones, direct MSR, SMN or PCI access, loading kernel modules and every write are out of scope. |
| Issue phase | Linux CPU temperature (no dedicated issue yet; parent [#2510](https://github.com/shm11C3/HardwareVisualizer/issues/2510)) |

The Windows CPU documents do not apply here. On Linux the kernel owns the
register access, and the application only reads world-readable sysfs text
files. CCD channels stay with the
[Vermeer k10temp draft](cpu-amd-vermeer-linux-k10temp.md).

## Sources

| ID | Source | Notes |
| --- | --- | --- |
| S1 | Linux v7.4-rc2 [hwmon sysfs interface](https://github.com/torvalds/linux/blob/v7.4-rc2/Documentation/hwmon/sysfs-interface.rst) and [`sysfs-class-hwmon` ABI](https://github.com/torvalds/linux/blob/v7.4-rc2/Documentation/ABI/testing/sysfs-class-hwmon) | Primary: published kernel interface |
| S2 | Linux v7.4-rc2 [`coretemp` driver documentation](https://github.com/torvalds/linux/blob/v7.4-rc2/Documentation/hwmon/coretemp.rst) | Primary: published driver interface |
| S3 | Linux v7.4-rc2 [`k10temp` driver documentation](https://github.com/torvalds/linux/blob/v7.4-rc2/Documentation/hwmon/k10temp.rst) | Primary: published driver interface |
| S4 | Linux `drivers/hwmon/coretemp.c` at v5.4, v5.15, v6.1, v6.8, v6.12, v6.18, v7.1, v7.2, v7.3, v7.4-rc2 and v7.4-rc7 | **lead-only (copyleft)**: hwmon name, behavior on an invalid reading per version, refresh interval |
| S5 | Linux `drivers/hwmon/k10temp.c` at v5.4, v5.15, v6.1, v6.8, v6.12, v6.18, v7.4-rc2 and v7.4-rc7 | **lead-only (copyleft)**: hwmon name, label presence and order per version, offsets, failure and clamping behavior |

## Detection

| Condition | Gate kind | Source |
| --- | --- | --- |
| A `/sys/class/hwmon/hwmon*` entry has the `name` value `coretemp` or `k10temp` | mechanism: selects the driver interface and its decode | S1; names S4, S5 (lead-only) |
| `coretemp`: a channel's label is `Package id N`, or `Core N` | mechanism: separates the package channel from core channels | S2 |
| `k10temp`: a channel's label is exactly `Tdie`, otherwise exactly `Tctl` | mechanism: selects the die temperature where it differs from the control value | S3; label presence S5 (lead-only) |
| `k10temp` with no label file on any temperature channel, and `temp1_input` present | mechanism: the layout with one unlabelled value, used by families 10h–16h and, on v5.4, by Zen models without an offset | S3; S5 (lead-only) |
| The value passes Read procedure step 5 | mechanism (plausibility), per channel | [ADR 0011](../../adr/0011-experimental-sensor-enablement.md) |

The `hwmonN` number is assigned at boot and is never an identity. CPU
model names never gate a read.

| Scope | Status | Default enablement |
| --- | --- | --- |
| `coretemp` with a package channel (Sandy Bridge and newer) | S2 covers labels, units and package meaning. The name and the behavior on an invalid reading are lead-only (S4). No observation on hardware. | Experimental |
| `coretemp` without a package channel | S2: core channels only. The highest core is a derived value. The name and the behavior on an invalid reading are lead-only (S4). No observation on hardware. | Experimental, labelled as the highest core |
| `k10temp` with `Tdie` or `Tctl` labels (Zen) | S3 covers the meaning. Name, labels and clamping are lead-only (S5). No observation on hardware. | Experimental |
| `k10temp` without labels | S3: on families 10h–16h the value is a control temperature on an arbitrary scale, not a die temperature. The name, the absence of labels and the clamping are lead-only (S5). No observation on hardware. | Experimental, labelled `Tctl` |
| `Tccd` channels | Owned by the Vermeer draft, blocked on per-read validity. | Not this document |

## Register map (facts)

All files are read-only text in the hwmon device directory.

| Attribute | Meaning | Units / encoding | Source |
| --- | --- | --- | --- |
| `name` | Driver kind: `coretemp` or `k10temp` | text | S1; S4, S5 (lead-only) |
| `tempX_input` | Temperature of channel X | m°C, signed decimal integer | S1 |
| `tempX_label` | Channel label | text | S1 |
| `coretemp` `temp1_*` | Package channel when the CPU has one, label `Package id N` | as above | S2 |
| `coretemp` `tempX_*`, X above 1 | Core channel, label `Core N`; N is the kernel core ID, which can be sparse | as above | S2 |
| `coretemp` `tempX_crit` | Maximum junction temperature (TjMax) | m°C | S2 |
| `k10temp` `Tctl` | Control temperature used for cooling | m°C | S3 |
| `k10temp` `Tdie` | Measured die temperature, only on CPUs where it differs from `Tctl` | m°C | S3 |

## Read procedure and decode

1. Enumerate `/sys/class/hwmon/hwmon*` and keep each entry whose trimmed
   `name` matches exactly. Do not cache the `hwmonN` number across a
   failed read; enumerate again.
2. For `coretemp`, read the labels and classify each channel by label, not
   by index. There is one device per CPU package (S2).
3. For `k10temp`, select the channel labelled `Tdie`, otherwise `Tctl`,
   otherwise the unlabelled `temp1_input`. The selected value is that
   device's CPU temperature and takes part in the headline.
4. Read `tempX_input`, parse a signed decimal integer and divide by 1000
   to get °C.
5. Admit −40 to 120 °C, the limits the application already uses for CPU
   temperature on Windows. For `k10temp` also reject exactly 0. Outside
   these limits only that channel is Unavailable for the cycle.
6. A read error, including `ENODATA`, makes the channel Unavailable. It
   never becomes 0 and never repeats an earlier value.
7. Headline: first take one value per hwmon device, then use the highest
   of them. For `coretemp` that value is the package channel, or without
   one the highest admitted core. For `k10temp` it is the channel selected
   in step 3. Keep each device as its own reading. Do not assume that two
   `k10temp` devices are two packages, because no source here maps them.
8. Read at the application's normal cycle, at most once per second. The
   driver itself refreshes `coretemp` at most once per second (S4,
   lead-only), so faster reads add nothing.

## Quirks

- **An invalid Intel reading can look hot on released kernels.** The
  processor can mark its reading invalid, for example when it is too cold
  to measure (S2). v7.4 release candidates answer such a read with
  `ENODATA` (S2). In every checked version from v5.4 to v7.3, the driver
  ignores the marker and can report a value close to TjMax (S4,
  lead-only). Hiding values close to TjMax would hide real overheating,
  so no filter is applied. See Open question 1.
- At v5.4 the `Tdie` and `Tctl` labels are on the opposite channels from
  the order in v5.15 and later, and they exist only on models with an
  offset (S5, lead-only). Step 3 therefore selects by label and accepts
  an unlabelled value.
- `Tctl` is higher than `Tdie` by a fixed offset on some first-generation
  Ryzen and Threadripper models (10, 20 or 27 °C). Those models have a
  `Tdie` channel (S5, lead-only).
- On Zen, a failed read and a negative temperature both appear as 0 (S5,
  lead-only), which is why step 5 rejects 0.
- On Socket F and AM2+ processors with erratum 319 the driver does not
  load unless the user forces it (S3). The application then shows no
  value.
- In a virtual machine or container these drivers are often absent. That
  is Unsupported, not an error.

## Safety notes

- Reading is unprivileged. Do not ask for root, install a udev rule, load
  a module or set a module parameter.
- Never write any hwmon attribute.
- Do not fall back to `/sys/class/thermal`: a zone's relation to the CPU
  depends on firmware.

## Open questions

1. Non-blocking for Linux CPU temperature: the scope is Experimental, and v7.4 fixes the cause in the kernel.
   On kernels before v7.4 the application cannot detect an invalid Intel
   reading. Merging this document accepts that such a machine may briefly
   show a value near TjMax, instead of leaving Intel CPUs on current
   distributions without a temperature.
2. Non-blocking for Linux CPU temperature: the value is labelled `Tctl`.
   On families 10h–16h the value can be far below the real temperature.
   The maintainer may prefer to hide it from the headline.
3. Non-blocking for Linux CPU temperature: names and labels are checked exactly, so a mismatch shows no value.
   One capture each from an Intel and an AMD machine (names, labels and
   inputs) would supply the first hardware evidence.

## Revision history

| Revision | Date | Change |
| --- | --- | --- |
| 1 | 2026-12-28 | Initial version, implementation-ready for the Experimental scopes above |
