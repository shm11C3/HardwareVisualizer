# Spec: Dell and Alienware PC temperatures and fan RPM through firmware WMI methods on Windows

| Field | Value |
| --- | --- |
| Revision | 1 |
| Status | Implementation-ready (rev 1) |
| Scope | Experimental, read-only temperatures and fan RPM on Windows through two Dell firmware WMI classes in `root\WMI`: `AWCCWmiMethodFunction` (Alienware and Dell G-Series, route A) and `DDVWmiMethodFunction` (many Dell notebooks made after about 2020, route B). Only the read operations listed here are called. Thermal profiles, fan boost, Game Shift, GPIO, overclocking, battery data, Dell Command software, SMM port access and Linux are out of scope. |
| Issue phase | [#2510](https://github.com/shm11C3/HardwareVisualizer/issues/2510) (no child issue yet) |

Dell publishes no documentation of either interface. Every interface fact
below is lead-only under
[ADR 0023](../../adr/0023-copyleft-derived-facts-for-experimental-scopes.md),
so both routes are Experimental.

## Sources

| ID | Source | Notes |
| --- | --- | --- |
| S1 | Linux kernel documentation [`Documentation/wmi/devices/alienware-wmi.rst` at v7.3](https://github.com/torvalds/linux/blob/v7.3/Documentation/wmi/devices/alienware-wmi.rst), SHA-256 `d923d6aeb32bc2ecba5b00f8c05e966151d214e17a3a677de49a501b9c9a24a7` | **lead-only (copyleft)**: the class definition decoded from firmware, the argument layout, the operations of `Thermal_Information`, and which operations of the class change state |
| S2 | Linux [`drivers/platform/x86/dell/alienware-wmi-wmax.c` at v7.3](https://github.com/torvalds/linux/blob/v7.3/drivers/platform/x86/dell/alienware-wmi-wmax.c), SHA-256 `6c16d3633800a06ad694b3148dec9cc3685f8978a1fddae95fd30dd10fcd56ca` | **lead-only (copyleft)**: failure codes, resource ID mask, limit of 16 resources per kind, fan and temperature sensor names, the models it enables |
| S3 | [tcc-g15](https://github.com/AlexIII/tcc-g15), commit `ec63fa3343c04396f2045809f6834afbbeaf26f4`: `WMI-AWCC-doc.md` (SHA-256 `80e327f7aa7de772f0b9d9b8c703a252a12607da3a91ad6c6e6ab8f992f1d51e`), `README.md`, `src/Backend/AWCCThermal.py` | **lead-only (copyleft)**: a Windows program reads these values through this class in `root\WMI`; administrator rights are needed; list of tested G15 and Alienware models; a rare wrong GPU temperature |
| S4 | [alienfx-tools](https://github.com/T-Troll/alienfx-tools), commit `972ae7ffb9307673b97a6a19d07111ed8827fa19`, `alienfan-SDK.cpp` | **lead-only (copyleft)**: second Windows program using the class and its `argr` result; older desktops offer the class without the `Thermal_Information` method |
| S5 | Linux kernel documentation [`Documentation/wmi/devices/dell-wmi-ddv.rst` at v7.3](https://github.com/torvalds/linux/blob/v7.3/Documentation/wmi/devices/dell-wmi-ddv.rst), SHA-256 `b2a5487cafe7d29f90e429ffb5a10a68c15a17ff39cfa729d92205c02adfaadf` | **lead-only (copyleft)**: the class definition decoded from firmware, interface versions 2 and 3, the layout of the fan and thermal buffers, malformed data possible on errors |
| S6 | Linux [`drivers/platform/x86/dell/dell-wmi-ddv.c` at v7.3](https://github.com/torvalds/linux/blob/v7.3/drivers/platform/x86/dell/dell-wmi-ddv.c), SHA-256 `27ed9c401b91e7a78beb44aa0f1c758c69fbaad6d2361d75dbf19408be1f6261` | **lead-only (copyleft)**: buffer checks, fan and thermal type names, one-second cache |
| S7 | Microsoft, [*Windows Instrumentation: WMI and ACPI*](https://learn.microsoft.com/en-us/previous-versions/windows/hardware/design/dn614028(v=vs.85)) | Primary: Windows maps such classes to ACPI control methods through `Wmiacpi.sys`, and `Acpi.sys` executes them |
| S8 | [ADR 0029](../../adr/0029-windows-sensor-service.md) and the [IPMI specification](bmc-ipmi-system-interface.md) revision 1, section Windows transport | Repository policy: a privileged read runs in the LocalSystem sensor service; bounded waits and one outstanding call |

## Detection

| Condition | Gate kind | Source |
| --- | --- | --- |
| Route A: class `AWCCWmiMethodFunction` in `root\WMI` has an instance with `Active` = TRUE and defines the method `Thermal_Information` | mechanism: the thermal interface exists; older systems lack the method | S1, S4 |
| Route A: operation `0x02` succeeds, and its fan count and temperature count are each at most 16 and not both 0 | mechanism: the firmware's own resource list | S1, S2 |
| Route B: class `DDVWmiMethodFunction` in `root\WMI` has an instance with `Active` = TRUE, and `ReturnVersion` returns 2 or 3 | mechanism: the interface version whose buffers are known | S5, S6 |
| Route B: a buffer passes every check of the Route B decode | mechanism: the buffer layout | S5, S6 |
| Route B: route A has not qualified, or none of its resource IDs could be read | mechanism: the two routes can describe the same fans, so only one is read | Product policy |
| Each value is in its admitted range | mechanism (plausibility), per channel | [ADR 0011](../../adr/0011-experimental-sensor-enablement.md) |

The product name, BIOS version and manufacturer string never gate.

| Scope | Status | Default enablement |
| --- | --- | --- |
| Route A | Lead-only S1–S4: class, arguments, operations, failure codes, sensor names. Models that S2 enables: Alienware Area-51m, 16 and 18 Area-51, 16 and 16X Aurora, m15 to m18, x15 to x17, and Dell G3, G5, G15 and G16. S3 lists G15 models and three Alienware models tested on Windows. No observation through this application. | Experimental |
| Route B | Lead-only S5, S6: class, version, buffer layout, type names. No Windows observation found. | Experimental |
| Older Alienware class variants without `Thermal_Information` | Other method names (S4). | Unsupported |
| Dell machines with neither class | Need SMM or Dell software. | Unsupported |
| Every state-changing operation of both classes | See Safety notes. | Never called |

## Route A: `AWCCWmiMethodFunction` (facts)

`Thermal_Information` takes one uint32 `arg2` and returns one uint32
`argr` (S1). Byte 0 (lowest) of `arg2` is the operation and byte 1 its
argument. The other bytes are 0.

| Operation | Argument | Result | Source |
| --- | --- | --- | --- |
| `0x02` | 0 | Byte 0: number of fans. Byte 1: number of temperature sensors. The other bytes are not used here | S1 |
| `0x03` | Index | The resource ID in byte 0. Indexes list all fan IDs first, then all temperature sensor IDs | S1, S2 |
| `0x04` | Temperature sensor ID | Temperature in °C | S1–S3 |
| `0x05` | Fan ID | Fan RPM | S1–S3 |

Results `0xFFFFFFFF` and `0xFFFFFFFE` mean failure (S2, S3).

| ID | Label | Source |
| --- | --- | --- |
| Temperature `0x01`, `0x03`, `0x06` | CPU, Front, GPU | S2 |
| Fan `0x32`, `0x3B` | CPU fan | S2 |
| Fan `0x33`, `0x3C` | GPU fan | S2 |
| Fan `0x34`; `0x35`; `0x37` | PCI fan; Mid fan; Side fan | S2 |
| Fan `0x36`, `0x3D`, `0x3E` | Top fan | S2 |
| Fan `0x38`, `0x39` | U.2 fan | S2 |
| Fan `0x3A`, `0x3F` | Front fan | S2 |
| Fan `0x40`, `0x41` | Bottom fan | S2 |
| Any other ID | "Temperature" or "Fan" with the ID in hexadecimal | Product policy |

## Route B: `DDVWmiMethodFunction` (facts)

Every method takes one uint32 `arg2`; this route always passes 0 (S6).

| Method | Result | Source |
| --- | --- | --- |
| `ReturnVersion` | uint32 `argr`: interface version | S5 |
| `FanSensorInformation` | uint32 `RawSize` and byte array `RawData` with fan entries | S5 |
| `ThermalSensorInformation` | uint32 `RawSize` and byte array `RawData` with thermal entries | S5 |

| Buffer | Entry layout | Source |
| --- | --- | --- |
| Fan, 3 bytes per entry | Byte 0: type. Bytes 1–2: RPM, unsigned 16-bit little-endian | S5 |
| Thermal, 5 bytes per entry | Byte 0: type. Byte 1: temperature in °C, signed 8-bit. Bytes 2–3: minimum and maximum, signed 8-bit. Byte 4: unknown | S5 |

One byte `0xFF` follows the last entry (S5).

| Type | Label | Source |
| --- | --- | --- |
| Fan `0x00` to `0x07` | CPU, Chassis or motherboard, Video, Power supply, Chipset, Memory, PCI, HDD fan | S6 |
| Fan `0x11` to `0x14` | Docking chassis or motherboard, Docking video, Docking power supply, Docking chipset fan | S6 |
| Thermal `0x00`, `0x11`, `0x22`, `0x33`, `0x44` | CPU, Video, Memory, Other, Ambient | S6 |
| Thermal `0x52`, `0x55`, `0x62`, `0x73`, `0x83`, `0xBB` | SODIMM, HDD, SODIMM 2, NB, Charger, Memory 3 | S6 |
| Any other type | "Temperature" or "Fan" with the type in hexadecimal | Product policy |

## Read procedure and decode

1. Run every call in the LocalSystem sensor service, on a worker that is
   not an event loop. When the service is absent the channels are
   Unavailable. The app never elevates for this read (S3, S8).
2. Keep one outstanding call for the whole machine across both routes. If
   a call takes longer than 5 s, the sample has failed. Start no new call
   until it has returned.
3. Discovery, once: qualify route A and read its IDs with operation
   `0x03` for index 0 to fans + temperatures − 1. An ID that
   repeats within its kind is skipped. An index whose read fails is read
   again after 10 min, at most three times, while route A is in use. If route A does not qualify, or no
   ID remains, qualify route B. If neither qualifies, try again no
   sooner than 10 min later.
4. Sample at most every 2 s and only while readings are requested. If the
   calls of one sample together took longer than 500 ms, wait at least
   10 s before the next sample.
5. Route A sample: one operation `0x05` per fan ID and one `0x04` per
   temperature ID. A failure result makes only that channel Unavailable.
6. Route B sample: one `FanSensorInformation` and one
   `ThermalSensorInformation` call. Each buffer is judged alone. Accept
   it only when `RawSize` is at least 1, at most 256 and not larger than
   the array, `RawSize` − 1 is a multiple of the entry size, and the byte
   at `RawSize` − 1 is `0xFF`. Otherwise every channel of that buffer is
   Unavailable. `RawSize` 1 means no entries.
7. Temperature: admit 1 to 125 °C. Route B values are signed. 0 and values
   outside the range are Unavailable.
8. Fan: admit 0 to 20 000 RPM. 0 is an Inactive Fan Reading. A larger
   value is omitted.
9. The channel identity is route, kind and ID in route A, and route, kind,
   type and position among entries of the same type in route B. When a
   label repeats, add a number in that order.
10. When three samples in a row fail completely, discard the discovery
    result and start again at step 3 after 10 min.

The cadence, bounds, size limit and value ranges are product policy.

## Quirks

- Rarely, the firmware reports a wrong GPU temperature (S3,
  **lead-only (copyleft)**). It is shown under the firmware label only.
- Route B buffers can be malformed when a method fails (S5,
  **lead-only (copyleft)**). Step 6 rejects them as a whole.

## Presentation constraints

Show the label with the source "Dell firmware". Never use a value as a
replacement for the CPU package or GPU temperature of another provider.

## Safety notes

- `Thermal_Information` is called only with operations `0x02` to `0x05`.
  `DDVWmiMethodFunction` is called only through the three methods above.
  An implementation keeps this list as a closed set.
- Never call `Thermal_Control`, `GameShiftStatus`, any GPIO method,
  `MemoryOCControl`, `Set_OCUIBIOSControl`, `Clear_OCFailSafeFlag`, or
  any other method. Some look like reads but are not: a known firmware
  bug flips a pin when `ReadGPIOpPinStatus` reads it (S1).
- Never call the battery methods. `BatteryeRawAnalyticsStart` starts an
  analysis (S5).
- Each call runs firmware code (S7). Steps 2 and 4 bound the load.

## Synthetic fixture acceptance

All fixtures are synthetic.

| Case | Expected result |
| --- | --- |
| Route A, `0x02` returns `0x05000202`; IDs `0x32`, `0x33`, `0x01`, `0x06` | Two fans and two temperatures. Calls use `arg2` `0x0003`, `0x0103`, `0x0203`, `0x0303`. |
| `arg2` `0x3205` returns 2400; `0x0104` returns 51 | CPU fan 2400 RPM, CPU 51 °C. |
| `0x3305` returns 0 | GPU fan Inactive. |
| `0x0604` returns `0xFFFFFFFF` or `0xFFFFFFFE` | GPU temperature Unavailable; others published. |
| `0x0604` returns 0 or 200 | GPU temperature Unavailable. |
| `0x02` returns `0x00001102` (17 temperatures) or `0xFFFFFFFF` | Route A does not qualify; route B is tried. |
| Route A qualifies, every `0x03` call fails, route B class present | Route B is qualified and read. |
| `0x03` for index 1 fails once, the others succeed | The other channels are read; index 1 is read again after 10 min and its channel then appears. |
| Class present without `Thermal_Information` | Route A does not qualify; no method is called. |
| Resource ID result `0x00000132` | ID `0x32`. |
| Route A and route B classes both present, A qualifies | Only route A is read. |
| Route B, version 1 or 4 | Not qualified; no buffer method is called. |
| Fan buffer `00 60 09 02 00 00 FF`, `RawSize` 7 | CPU fan 2400 RPM, Video fan Inactive. |
| Thermal buffer `00 33 00 64 00 11 F6 00 64 00 FF`, `RawSize` 11 | CPU 51 °C; Video −10 °C is Unavailable. |
| Last byte not `0xFF`, `RawSize` 8 for fans, or `RawSize` larger than the array | That buffer's channels Unavailable; the other buffer is unaffected. |
| Fan buffer `FF`, `RawSize` 1 | No fan channels, no error. |
| Two fan entries of type `0x00` | "CPU fan 1" and "CPU fan 2". |
| Call pending for 6 s | Sample failed; no other call while it is pending. |
| Calls of a sample took 700 ms | Next sample no sooner than 10 s later. |

## Open questions

1. Non-blocking for #2510: every call is a listed read operation, and calls of this application never overlap.
   Whether the firmware methods are safe when Alienware Command Center or
   Dell software calls the same class at the same moment is not recorded.
   S3 and S4 run on the same class without a documented conflict.
2. Non-blocking for #2510: route B is Experimental, needs a known interface version, and shows values under the firmware label only.
   No Windows program using route B was found. The buffer checks cover
   length and terminator, not the meaning of the fields, so a different
   layout of the same size could pass and give wrong values. A capture of
   the three methods on a Dell notebook would confirm the layout.
3. Non-blocking for #2510: slow firmware is throttled by step 4.
   The duration of these calls is not recorded.
4. Non-blocking for #2510: an unlisted model with the same interface is read through the same self-description.
   S2 enables route A only for listed models. Whether another model
   implements operation `0x02` differently is unknown.
5. Non-blocking for #2510: the implementation design decides placement.
   Whether these readings join the motherboard lists or get their own
   source group is not a hardware fact.

## Revision history

| Revision | Date | Change |
| --- | --- | --- |
| 1 | 2026-12-29 | Initial version, implementation-ready for the two Experimental routes. |
