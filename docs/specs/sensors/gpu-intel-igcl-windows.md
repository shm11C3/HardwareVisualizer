# Spec: Intel Arc temperature, power and fan RPM through IGCL on Windows

| Field | Value |
| --- | --- |
| Revision | 2 |
| Status | Implementation-ready (rev 2) |
| Scope | Experimental, read-only GPU temperature, memory temperature, card power, GPU chip power, fan RPM and GPU voltage of discrete Intel GPUs on 64-bit Windows, from the telemetry call of the driver-installed Intel Graphics Control Library (IGCL). Integrated GPUs, overclocking, fan control, every IGCL set call and the version 2 telemetry call are out of scope. |
| Issue phase | [#2984](https://github.com/shm11C3/HardwareVisualizer/issues/2984) (temperature), with the Intel follow-up of [#2978](https://github.com/shm11C3/HardwareVisualizer/issues/2978) (power) and [#2979](https://github.com/shm11C3/HardwareVisualizer/issues/2979) (fan) and [#2983](https://github.com/shm11C3/HardwareVisualizer/issues/2983) (voltage) |

## Sources

| ID | Source | Notes |
| --- | --- | --- |
| S1 | Intel, [`include/igcl_api.h`](https://github.com/intel/drivers.gpu.control-library/blob/1db55c364b15649427a71a05d950ab9c1eaf9a07/include/igcl_api.h), API version 1.1, commit `1db55c364b15649427a71a05d950ab9c1eaf9a07` | Primary vendor header |
| S2 | Same commit: `README.md`, `Source/cApiWrapper.cpp` (library name and load location) and `Samples/Telemetry_Samples` | Primary vendor documentation and samples, public interface facts only |
| S3 | Same repository, header history: `f217ec3` (2024-03-13), `9f7e0cc` (2025-02-28), `73cb818` (2026-05-16), `2b1d48f` (2026-08-17) | Primary: when structure members, results and calls were added |
| S4 | Structure sizes and offsets computed from the S1 and `f217ec3` headers with GCC for x86-64, 2026-12-28 | Derived from S1 and S3 by natural alignment. Not measured with a Windows compiler |

## Detection

| Condition | Gate kind | Source |
| --- | --- | --- |
| The process is 64-bit and `ControlLib.dll` loads from the Windows system directory | mechanism: telemetry exists only in the 64-bit library that the graphics driver installs | S2 |
| `ctlInit` succeeds with the Level Zero flag | mechanism: the driver offers the interface that telemetry usually needs | S1 |
| Device type is 1 (graphics) and PCI vendor is `0x8086` | mechanism: selects Intel graphics adapters | S1 |
| Bit 0 (integrated) of the graphics adapter properties is clear | mechanism: an integrated GPU has no separate card sensor | S1 |
| The adapter LUID equals the LUID of a GPU the application already lists | mechanism: attributes the reading to the right GPU | S1, S2 |
| The telemetry call succeeds, and the item is flagged supported with the unit and data type listed below | mechanism, per channel | S1 |

| Scope | Status | Default enablement |
| --- | --- | --- |
| Discrete GPU: GPU and memory temperature, card and GPU chip power, fan RPM, GPU voltage | S1 covers meaning, units and support flags; S4 derives the layout. No observation on hardware. | Experimental |
| Integrated GPU | S1 identifies it, but no source separates its reading from the CPU package. | Unsupported; the temperature stays empty |
| 32-bit process, or a driver without `ControlLib.dll` | S2 | Unsupported |

## Register map (facts)

Structures use natural x86-64 alignment and the calls use the C calling
convention. Offsets are in bytes (S1, S4).

| Structure | Size | Members used |
| --- | --- | --- |
| Init arguments (`ctl_init_args_t`) | 36 | size 0, structure version 4 (one byte), application version 8, flags 12, supported version 16, application UID 20 |
| Adapter properties (`ctl_device_adapter_properties_t`) | 320 | size 0, structure version 4, device-ID buffer pointer 8, device-ID buffer size 16, device type 20, PCI vendor 64, graphics adapter properties 188, PCI address 200 |
| Telemetry (`ctl_power_telemetry_t`) version 0 | 808 | listed in the next table |
| Telemetry version 1 | 1024 | the same first 808 bytes, then further items |
| Telemetry item (`ctl_oc_telemetry_item_t`) | 24 | supported 0 (one byte), units 4, data type 8, value 16 (8-byte union) |

| Telemetry item | Offset | Meaning | Required unit | Source |
| --- | --- | --- | --- | --- |
| `timeStamp` | 8 | Time since 1970-01-01 UTC, at least 1 ms accuracy | 7, seconds | S1, S4 |
| `gpuEnergyCounter` | 32 | Monotonic energy used by the GPU chip | 6, joules | S1, S4 |
| `gpuVoltage` | 56 | Momentary voltage that feeds the GPU chip, measured at the power supply output; the chip input is lower | 3, volts, or 13, millivolts | S1, S4 |
| `gpuCurrentTemperature` | 104 | GPU chip temperature from the sensor with the highest value | 5, °C | S1, S4 |
| `vramCurrentTemperature` | 352 | Memory temperature from the sensor with the highest value | 5, °C | S1, S4 |
| `totalCardEnergyCounter` | 384 | Energy used by the whole card | 6, joules | S1, S4 |
| `fanSpeed` | 688 | Five consecutive items, one per fan | 9, RPM (11 is percent) | S1, S4 |

Data type 8 is a 32-bit float and 9 is a 64-bit float; 0 to 7 are the
integer types (S1).

| Result | Meaning | Source |
| --- | --- | --- |
| `0x00000000` | Success | S1 |
| `0x40000001`, `0x40000008` | Not initialized; library not initialized | S1 |
| `0x40000003` | Device lost | S1 |
| `0x40000006` | Insufficient permissions | S1 |
| `0x40000009` | Unsupported version | S1 |
| `0x4000000A` | Unsupported feature | S1 |
| `0x4000000F` | Invalid size | S1 |
| `0x40000019` | Level Zero loader missing | S1 |
| `0x40000026` | Library load failure | S1 |
| `0x40000027` | Device unavailable: loading, unloading, low power (D3) or recovery | S1; added 2026-05-16 (S3) |

## Read procedure and decode

1. Load the library once and call `ctlInit` once with application version
   1.1 (`0x00010001`), structure version 0, flag bit 0 set (use Level
   Zero) and a zero UID. Keep the handle until shutdown or until step 10
   discards it.
2. Call `ctlEnumerateDevices` with a zero count to get the count, then
   again to fill the handles.
3. For each handle, zero the adapter-properties structure, set its size
   and structure version 2 (as the vendor sample does), point the device-ID buffer at 8 bytes for the LUID, and call
   `ctlGetDeviceProperties`. Apply the Detection gates.
4. Each cycle, zero an 808-byte telemetry structure, set its size to 808
   and its version to 0, and call `ctlPowerTelemetryGet` once per
   adapter. Calls less than 50 ms apart return the same data (S1).
5. For each item require the supported flag, the exact unit above and
   data type 8 or 9, and a finite value. Otherwise that channel is
   Unavailable. An item that is not flagged supported is Unsupported and
   never becomes 0.
6. Temperature: publish °C above 0 and up to 150. The GPU item is the
   headline temperature; the memory item is a secondary reading.
7. Power: watts are the energy difference divided by the `timeStamp`
   difference of two successive samples of the same adapter. The first
   sample gives no value. Drop the pair and start again when the time
   difference is not positive or exceeds 10 s, when energy decreased, or
   when the adapter was unavailable in between. Admit 0 to 2000 W.
   Publish the card counter as board power. Only when it is not
   supported, publish the GPU chip counter, labelled GPU chip power.
8. Fan: publish each supported item with the RPM unit, admitting 0 to
   20000 RPM. 0 is a stopped fan. Do not convert percent to RPM.
9. Voltage: volts are the value as reported for unit 3, or divided by
   1000 for unit 13. Admit above 0 and up to 2 V. Label it GPU voltage.
10. On device lost, not initialized or device unavailable, drop the energy
   baseline and leave all channels Unavailable for the cycle.
   - After device lost, repeat steps 2 and 3 in a later cycle.
   - After either not-initialized result, discard every adapter handle,
     call `ctlClose` once on the old API handle and ignore its result, then
     repeat steps 1 to 3. Wait at least 30 s between such attempts.
   - After device unavailable, keep the handles and try again in the next
     cycle.
11. On shutdown call `ctlClose` once.

The limits in steps 6 to 9 and the wait in step 10 are application policy,
not vendor limits.

## Quirks

- The telemetry structure grew from 808 to 1024 bytes on 2025-02-28. The
  added items are documented as available only for a structure version
  above 0, and every item used here lies in the older part (S1, S3, S4).
- The version 2 telemetry call exists only in headers from 2026-08-17, so
  older drivers cannot provide it (S3).
- A driver from before 2026-05-16 cannot be expected to return the device
  unavailable result; it can report another failure instead (S3).

## Safety notes

- The calls above are queries. Never call an IGCL set function, and never
  call the overclock waiver, which accepts a reduced hardware lifetime.
- Load the library only from the Windows system directory.
- Run every call on a worker with a bounded wait, so a stalled driver
  does not delay readings of other hardware.

## Open questions

1. Non-blocking for #2984: a rejected call only leaves the Arc channels unavailable.
   No source states that every driver accepts the 808-byte version 0
   structure. The vendor's 2024 sample passed exactly that size and version; the current
   sample uses the version 2 call. A capture on one Arc card would settle
   it.
2. Non-blocking for #2984: the scope is Experimental and limited to a low sampling rate.
   The header does not say whether polling keeps an idle card out of D3.
   Compare idle card power with and without the application.
3. Non-blocking for #2984: an unmatched adapter is not published.
   The device-ID buffer holding a LUID follows the vendor samples; the
   header describes only an operating-system specific identifier.
4. Non-blocking for #2984: the layout uses only natural alignment.
   S4 was computed with GCC, not a Windows compiler. The implementation
   should assert the sizes above at compile time.

## Revision history

| Revision | Date | Change |
| --- | --- | --- |
| 1 | 2026-12-28 | Initial version, implementation-ready for the Experimental scopes above |
| 2 | 2026-12-29 | Add the GPU voltage item (#2983). Renumber the last two read steps. |
