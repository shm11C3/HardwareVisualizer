# Spec: AMD GPU power, fan and secondary temperatures through ADL PMLog on Windows

| Field | Value |
| --- | --- |
| Revision | 2 |
| Status | Implementation-ready (rev 2) |
| Scope | Experimental, read-only GPU power, fan speed (RPM and percent), hotspot temperature, memory temperature and core voltage of discrete AMD GPUs on Windows, from the PMLog snapshot of the driver-installed AMD Display Library (ADL), with the Overdrive 5 activity query as the voltage source of older GPUs. Integrated GPUs, limits, fan control, every ADL set call and the ADL shared-memory log session are out of scope. |
| Issue phase | [#2978](https://github.com/shm11C3/HardwareVisualizer/issues/2978) (power), [#2979](https://github.com/shm11C3/HardwareVisualizer/issues/2979) (fan), [#2981](https://github.com/shm11C3/HardwareVisualizer/issues/2981) (hotspot and memory), [#2983](https://github.com/shm11C3/HardwareVisualizer/issues/2983) (core voltage) |

The application already uses this call for clocks, usage and temperatures,
but only for some adapters: at Overdrive level 8 or above, or when an
older ADL query gave no answer. This document adds the meaning of further
entries. It also requires the snapshot for every admitted adapter, because
an adapter below level 8 would otherwise never have one.

## Sources

| ID | Source | Notes |
| --- | --- | --- |
| S1 | AMD, [Display Library SDK](https://github.com/GPUOpen-LibrariesAndSDKs/display-library/tree/84c881cb2136f04287eb3af12de00a9e2867aa9e) (ADL 18.1), commit `84c881cb2136f04287eb3af12de00a9e2867aa9e`: `include/adl_defines.h` (PMLog sensor identifiers, result codes), `include/adl_structures.h` (PMLog output structure, Overdrive 5 activity structure) | Primary vendor headers |
| S2 | Same commit: `Sample/PMLog/PMLog.cpp` (display names of the sensor identifiers) | Primary vendor sample, public interface facts only |
| S3 | Same commit: ADL 18.1 and ADL 15 release notes and API documentation | Primary: deprecation of the snapshot call, its replacement, and the fixed defects listed under Quirks |
| S4 | AMD, [ADLX SDK](https://github.com/GPUOpen-LibrariesAndSDKs/ADLX/tree/58f816d5e2d362cdd8ab6962bda0d16d0705d79f), commit `58f816d5e2d362cdd8ab6962bda0d16d0705d79f`: `SDK/Include/IPerformanceMonitoring.h`, GPU power and total board power descriptions | Primary for a different AMD interface. Corroborates that AMD reports board power in watts; it does not define the ADL entry |
| S5 | LibreHardwareMonitor, commit `c511dc8cae1714c4f81bfb87f2997e5fd47acf51`, AMD GPU sensor support | **lead-only (copyleft)**: the unit of the ADL board-power and memory-temperature entries, that the board-power entry carries a usable value on Navi 3x and newer, and the unit of the Overdrive 5 core voltage |

## Detection

| Condition | Gate kind | Source |
| --- | --- | --- |
| `atiadlxx.dll` loads from the Windows system directory and exports the snapshot call `ADL2_New_QueryPMLogData_Get` | mechanism: the driver provides this interface | S1 |
| The adapter is a discrete AMD GPU that the application already admits for its ADL readings, including the existing exclusion that lets a hybrid laptop GPU power down | safety: a query must not keep a sleeping GPU awake | Existing application policy |
| The snapshot call returns `ADL_OK` (0) | mechanism: the snapshot is complete | S1 |
| Only for the older core-voltage source: `ADL2_Overdrive5_CurrentActivity_Get` is exported and returns `ADL_OK`. It does not need the snapshot rows | mechanism: older GPUs have no snapshot entry | S1 |
| The entry's supported field is non-zero | mechanism, per channel: the driver provides this sensor on this GPU | S1 |
| The value passes Read procedure step 4 | mechanism (plausibility), per channel | [ADR 0011](../../adr/0011-experimental-sensor-enablement.md) |

| Scope | Status | Default enablement |
| --- | --- | --- |
| Board power, entry 73 | S1 and S2: identifier and name. The watt unit is lead-only (S5), corroborated by S4. No observation on hardware. | Experimental |
| ASIC power, entry 23, only when entry 73 is not supported | S1: identifier and watt unit. No observation on hardware. | Experimental |
| Fan RPM, entry 14, and fan percent, entry 15 | S1: identifiers and units. No observation on hardware. | Experimental |
| Hotspot, entry 27, and memory temperature, entry 9 | S1: identifiers. The hotspot unit is documented in S1; the °C unit of the memory entry is lead-only (S5). No observation on hardware. | Experimental |
| Core voltage, entry 21 | S1: identifier, meaning and millivolt unit. No observation on hardware. | Experimental |
| Core voltage from `ADL2_Overdrive5_CurrentActivity_Get`, only where entry 21 is not available (Read procedure step 8) | S1: meaning. The millivolt unit is lead-only (S5). No observation on hardware. | Experimental |
| SoC voltage (entry 16) and memory voltage (entry 22) | S1 names them, but #2983 asks for the core voltage only. | Not published in this revision |
| Integrated GPUs | An APU power entry (46) exists in S1, but its relation to the CPU package is not documented. | Unsupported |
| Shared-memory PMLog session | S3: needs start and stop calls that hold driver-side state. | Unsupported in this revision |

## Register map (facts)

The snapshot is a 32-bit size field followed by 256 entries. Each entry
is a pair of 32-bit signed integers: supported, then value. An entry is
selected by its sensor identifier as a zero-based index (S1).

| Entry | Meaning | Units / encoding | Source |
| --- | --- | --- | --- |
| 9 | Memory temperature | °C, integer | S1 for the identifier; S5 (lead-only) for the unit |
| 14 | Current fan speed | RPM, integer | S1 |
| 15 | Ratio of the current fan RPM to the maximum RPM | percent, integer | S1 |
| 21 | Current graphics (core) voltage | mV, integer | S1 |
| 23 | Current ASIC power draw | W, integer | S1 |
| 27 | Hotspot: current temperature at the center of the die | °C, integer | S1 |
| 73 | Total board power | W, integer | S1, S2 for the name; S5 (lead-only) for the unit |

The Overdrive 5 activity structure has a core voltage field, which S1
describes as the current core voltage without a unit. S5 (lead-only) reads
it as millivolts and uses it only when it is above 0.

| Result code | Meaning | Source |
| --- | --- | --- |
| 0 | Success | S1 |
| −1 | Generic error | S1 |
| −8 | Not supported by the driver | S1 |

## Read procedure and decode

1. Take one snapshot per admitted adapter and sampling cycle, whatever its
   Overdrive level, and decode every channel of this document from it,
   except the older core-voltage source of step 8. Where the clock, usage
   or temperature path needs a snapshot in the same cycle, share this one. The Overdrive level never gates these channels:
   the supported field of each entry does. How the existing paths choose
   between PMLog and the older queries does not change.
2. If the call fails, every snapshot channel of that adapter is
   Unavailable for the cycle. Do not reuse an earlier value. Core voltage
   follows step 8 when that step selects the older source.
3. An entry whose supported field is 0 is Unsupported on that GPU. Its
   value field is never published, even when it is 0. For entry 21, core
   voltage then follows step 8.
4. Admit a value only when it is not 65535 and lies in the range: power
   0 to 2000 W, fan 0 to 20000 RPM, fan 0 to 100 percent, temperature
   above 0 and up to 150 °C, voltage above 0 and up to 2000 mV. Outside the range only that channel is
   Unavailable. These bounds are application plausibility limits, not
   vendor limits.
5. Power: publish entry 73 as board power. Only when entry 73 is not
   supported, publish entry 23 and label it ASIC (GPU chip) power. An
   ASIC value is never presented as board power, because it excludes
   other parts of the card. A supported entry 73 with a rejected value
   makes power Unavailable; it does not switch to entry 23. This keeps
   one GPU's history on one quantity.
6. Fan: publish RPM and percent as separate quantities with their own
   units. Neither is converted into the other. A supported entry with
   the value 0 is a stopped fan, which is a valid reading.
7. Hotspot and memory temperatures are secondary readings. They never
   replace the headline (edge) temperature.
8. Core voltage: volts are the entry 21 value divided by 1000. Use the
   Overdrive 5 field, with the same unit and range, only when entry 21 is
   marked not supported in a successful snapshot, or when the snapshot
   call is not exported or returns −8. Choose the source once per adapter
   and keep it. Any other snapshot failure does not select the older
   source: the voltage is then Unavailable for the cycle. A value of 0 is
   Unavailable, never 0 V.

## Quirks

- AMD lists a wrong fan percentage on Navi 10 as a fixed defect
  (SWDEV-202786), so an old driver can report a wrong percent there (S3).
- AMD lists GPU activity stuck at 65535 on the RX 5500 as a fixed defect
  (SWDEV-217167). 65535 is therefore rejected on every channel (S3).
- ADL exposes one fan entry pair per GPU. Cards with several fans do not
  report each fan separately through this snapshot (S1).

## Safety notes

- The snapshot call is a query. Never call an ADL set function, and never
  start a PMLog logging session under this revision.
- Load the library only from the Windows system directory.
- Keep the existing exclusion of discrete adapters without a mapped
  desktop, so sampling does not keep a hybrid laptop GPU powered.

## Open questions

1. Non-blocking for #2978, #2979 and #2981: the current call still works and is already in use.
   ADL 18.1 deprecates the snapshot call as inefficient in favour of a
   shared-memory log (S3). That path needs a device handle, a start call
   with a sample rate and a stop call, and its documentation requires
   Adrenalin 25.3.1 or later. A later revision should specify it,
   including cleanup after a crash.
2. Non-blocking for #2978: the scope stays Experimental and the value is range-checked.
   The ADL header does not state the unit of entry 73. A capture that
   compares entry 73 with AMD Software on one card would settle it.
3. Non-blocking for #2981: the scope stays Experimental and the value is range-checked.
   The ADL header does not state the unit of entry 9 either.
4. Non-blocking for #2983: the field is range-checked and used only without entry 21.
   The ADL header does not state the unit of the Overdrive 5 voltage.
5. Non-blocking for #2978: the two quantities are labelled separately.
   Which GPU generations support entry 73, entry 23 or both is not
   documented.

## Revision history

| Revision | Date | Change |
| --- | --- | --- |
| 1 | 2026-12-28 | Initial version, implementation-ready for the Experimental scopes above |
| 2 | 2026-12-29 | Add core voltage (#2983) from entry 21, with the Overdrive 5 activity field for adapters without that entry. |
