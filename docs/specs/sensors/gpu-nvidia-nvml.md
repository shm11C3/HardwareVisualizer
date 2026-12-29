# Spec: NVIDIA GPU power on Windows and Linux and fan speed on Linux through NVML

| Field | Value |
| --- | --- |
| Revision | 2 |
| Status | Implementation-ready (rev 2) |
| Scope | Experimental, read-only GPU power on Windows and Linux and per-fan speed in percent on Linux, through the NVIDIA Management Library (NVML) installed with the driver. NVML fan speed on Windows (the existing NVAPI reading stays the only source there), fan RPM, power limits, fan control, every NVML set call, and hotspot or memory-junction temperature are out of scope. |
| Issue phase | [#2978](https://github.com/shm11C3/HardwareVisualizer/issues/2978) (power), [#2979](https://github.com/shm11C3/HardwareVisualizer/issues/2979) (fan), [#2983](https://github.com/shm11C3/HardwareVisualizer/issues/2983) (voltage disposition only) |

## Sources

| ID | Source | Notes |
| --- | --- | --- |
| S1 | NVIDIA, `nvml.h` (NVML API version 13) as published in [go-nvml](https://github.com/NVIDIA/go-nvml/blob/d8926450596cd05419bc23354cccea439d663680/gen/nvml/nvml.h), commit `d8926450596cd05419bc23354cccea439d663680`: `nvmlDeviceGetPowerUsage`, `nvmlDeviceGetNumFans`, `nvmlDeviceGetFanSpeed`, `nvmlDeviceGetFanSpeed_v2`, `nvmlDeviceGetFanSpeedRPM`, result codes | Primary vendor header |
| S2 | NVIDIA, [`nvapi.h`](https://github.com/NVIDIA/nvapi/blob/51e5aae4bc40c3ccd3fb7d4dfd94256e7bfc496e/nvapi.h), commit `51e5aae4bc40c3ccd3fb7d4dfd94256e7bfc496e`: performance state structures | Primary vendor header, used only for the voltage disposition |

## Detection

| Condition | Gate kind | Source |
| --- | --- | --- |
| The driver-installed NVML library loads through the application's existing restricted path (`nvml.dll` from the Windows system directory; the Linux provider's existing library) and initializes | mechanism: the driver provides this interface | Existing application policy |
| The device handle is resolved from the PCI address of the GPU the application already lists | mechanism: attributes each reading to the right GPU | Existing application policy |
| Linux: the GPU passes the provider's existing runtime-power check, unchanged. A GPU listed through DRM is skipped while `power/runtime_status` is `suspended` or `suspending`; a GPU found only on the PCI bus must report `active` | safety: a query must not wake a sleeping GPU | Existing application policy |
| The needed function is exported by the library | mechanism, per channel: older drivers lack newer functions | S1 (result code 13) |
| The call returns success (0) | mechanism, per channel | S1 |

| Scope | Status | Default enablement |
| --- | --- | --- |
| Power, Windows and Linux | S1 covers the unit, meaning and averaging. No observation on hardware through this application. | Experimental |
| Fan percent per fan, Linux | S1 covers the unit and meaning. No observation on hardware through this application. | Experimental |
| Fan percent, Windows | S1 covers it, but the application already publishes an NVAPI fan percent there. One GPU must not have two sources. | Unsupported in this revision |
| Fan RPM | S1: Maxwell or newer, through a versioned structure whose layout is not recorded here. | Unsupported in this revision |
| GPU core voltage | S1 has no GPU voltage reading. S2 gives the voltages set for each performance state, which is a table and not a measurement. | Unsupported |
| Hotspot and memory-junction temperature | S1 documents no such reading for consumer GPUs. | Unsupported |

## Register map (facts)

| Function | Meaning | Units / encoding | Source |
| --- | --- | --- | --- |
| `nvmlDeviceGetPowerUsage` | Power of the GPU and its associated circuitry, for example memory | mW, unsigned 32-bit | S1 |
| `nvmlDeviceGetNumFans` | Number of fans on the device | count, unsigned 32-bit | S1 |
| `nvmlDeviceGetFanSpeed_v2` | Intended speed of one fan, selected by a zero-based index | percent of the product's maximum noise-tolerance speed; can exceed 100; unsigned 32-bit | S1 |
| `nvmlDeviceGetFanSpeed` | Intended speed of the device's fan, without an index | as above | S1 |

| Result code | Meaning | Source |
| --- | --- | --- |
| 0 | Success | S1 |
| 3 | Not supported on this device | S1 |
| 13 | Function not found in the library | S1 |
| 15 | GPU is lost (off the bus or inaccessible) | S1 |
| 999 | Unknown error | S1 |

## Read procedure and decode

1. Run the calls on the existing bounded NVML worker, inside its existing
   wait limit. A late result is discarded, not published in a later cycle.
2. Power: watts are the returned value divided by 1000. Admit 0 to
   2000 W; outside that range power is Unavailable. The bound is an
   application plausibility limit, not a vendor limit.
3. Fan, Linux only (make no NVML fan call on Windows): read the fan
   count, then each index from 0 to count − 1 with the
   indexed call. Admit 0 to 200 percent and do not clamp values above 100.
4. If the indexed call or the fan count is missing or not supported, read
   the unindexed call once and publish one fan. If a card has several
   fans, publish each one; a single display value uses the highest.
5. Result 3 or 13 makes that channel Unsupported for the GPU. Any other
   failure makes it Unavailable for the cycle. Neither becomes 0.
6. A successful 0 percent is a stopped fan, which is a valid reading.

## Quirks

- On Ampere GPUs other than GA100, and on newer GPUs, power is a
  one-second average. On GA100 and older it is instantaneous (S1).
- On Fermi and Kepler, power is accurate to ±5 % (S1).
- Fan percent is the speed the driver intends. A blocked fan still shows
  its intended speed, so the reading must not be used as proof that a fan
  turns (S1).
- Power requires power-management support on the device, so some models
  return result 3 (S1).
- NVML percent and NVAPI cooler level are different interfaces. On
  Windows, NVAPI stays the only fan source, so that a GPU's history does
  not mix them.

## Safety notes

- All listed calls are queries. Never call an NVML set function.
- Load the library only from the path the application already admits.
- Native NVML calls can stall. Keep the bounded wait and the per-device
  claim described in
  [Bound NVML Waits in the Collector](../../agents/lessons/bound-nvml-waits-in-the-collector.md).

## Open questions

1. Non-blocking for #2979: step 4 falls back to the unindexed call.
   The header lists "newer than Maxwell" among the reasons for result 3
   on the indexed fan call, which reads like a wording error because the
   call is described for all discrete products with fans.
2. Non-blocking for #2979: this revision leaves the Windows fan reading unchanged.
   On Windows the application shows the first NVAPI cooler. A later
   revision could move to NVML, which adds the other fans but could change
   the displayed percent. That is a maintainer decision.
3. Non-blocking for #2978: a missing library already leaves NVML channels unavailable.
   The header describes `nvml.dll` under the NVIDIA program folder, while
   the application loads it only from the system directory. The oldest
   driver that installs it in the system directory is not documented here.

## Revision history

| Revision | Date | Change |
| --- | --- | --- |
| 1 | 2026-12-28 | Initial version, implementation-ready for the Experimental scopes above |
| 2 | 2026-12-29 | Record why GPU core voltage (#2983) is Unsupported. No reading changes. |
