# Spec: Aqua Computer and ARCTIC cooling devices through a passive Windows HID read

| Field | Value |
| --- | --- |
| Revision | 1 |
| Status | Implementation-ready (rev 1) |
| Scope | Experimental, read-only temperatures, pump and fan RPM and coolant flow on Windows for USB devices that send their status report on their own about once a second: Aqua Computer D5 NEXT, QUADRO, OCTO, high flow NEXT and farbwerk 360 (vendor `0x0C70`), and fan RPM for the ARCTIC Fan Controller (`3904:F001`). The application opens the HID collection with a shared read-only handle and sends nothing. Software sensors, duty, power, voltage, current, water quality, every output or feature report, every other identity, and Linux are out of scope. |
| Issue phase | [#2528](https://github.com/shm11C3/HardwareVisualizer/issues/2528), [#2530](https://github.com/shm11C3/HardwareVisualizer/issues/2530) (parent [#2510](https://github.com/shm11C3/HardwareVisualizer/issues/2510)) |

The devices push their readings without being asked, so a second reader
adds no USB traffic. The access pattern is the one already specified for
the [NZXT Kraken 2023 Elite](cooler-nzxt-kraken-2023-elite-windows-hid.md),
which needs another program to poll the cooler. These devices do not.

Aqua Computer publishes no protocol documentation, so its report layout
is lead-only under
[ADR 0023](../../adr/0023-copyleft-derived-facts-for-experimental-scopes.md).
For ARCTIC the vendor documents the RPM encoding itself, but the status
report ID and length are lead-only.

## Sources

| ID | Source | Notes |
| --- | --- | --- |
| S1 | [Aqua Computer Linux hwmon specification](https://github.com/shm11C3/HardwareVisualizer/blob/0bfcc3ad4f6b9b98646a0dd95766f6169b13775a/docs/specs/sensors/cooler-aquacomputer-linux-hwmon.md) revision 1: Sources S3, S5 to S10 and S13 there, sections Device status report, Channel map, Read procedure and Observations | Manuals are primary there for what each input measures. The report ID, cadence, encoding and not-available value are **lead-only (copyleft)** there. One HID interface per device is an independent observation there |
| S2 | Linux [`drivers/hwmon/aquacomputer_d5next.c` at v7.3](https://git.kernel.org/pub/scm/linux/kernel/git/torvalds/linux.git/tree/drivers/hwmon/aquacomputer_d5next.c?h=v7.3), SHA-256 `faf226042e8d46d6e85b045882d85cac26dbfe538378045cd769f62f332ab50c` | **lead-only (copyleft)**: byte offsets of the fields |
| S3 | liquidctl, commit `292dc561361cfbc0cdee155c26662131fe160989`, [`aquacomputer.py`](https://github.com/liquidctl/liquidctl/blob/292dc561361cfbc0cdee155c26662131fe160989/liquidctl/driver/aquacomputer.py), SHA-256 `22b75d123c772dbdb20cf3c80ec6f7c76f20bc0aac98ce038e47e7fde199aec3` | **lead-only (copyleft)**: byte offsets, status report lengths, no initialization needed |
| S4 | LibreHardwareMonitor, commit `2808d80564b6761e1b01f42fabfd966ed695fcbc`, [`AquaComputer`](https://github.com/LibreHardwareMonitor/LibreHardwareMonitor/tree/2808d80564b6761e1b01f42fabfd966ed695fcbc/LibreHardwareMonitorLib/Hardware/Controller/AquaComputer): `D5Next.cs` SHA-256 `c558e58adb0939a56bed702da9221b5a9ef0febc31fe7b7aeebdcaa64880cdcb`, `Quadro.cs` `d73bd7be99392f10dd1aa8e7a209813eeb7484c0953ab9d001a2f003d5a27a3a`, `Octo.cs` `b1813e904a00bb58bdd4ef26f926d8bcbb0f8c914c7ff3db63d00550831b555c`, `HighFlowNext.cs` `015bdfad39b2c59d75584752404128274d5cf356ec7f8fc288b950da89e370be`, `Farbwerk360.cs` `9dc97dc929d5ba7ef9405b47fdc6ceeeb39cb7e78cdf7e10c090b2cb4061668e` | **lead-only (copyleft)**: byte offsets, and that a Windows program gets these readings by only reading input reports. Records the D5 NEXT report set: one input report, ID 1, 158 bytes |
| S5 | [ARCTIC Fan Controller Linux hwmon specification](https://github.com/shm11C3/HardwareVisualizer/blob/0bfcc3ad4f6b9b98646a0dd95766f6169b13775a/docs/specs/sensors/fan-controller-arctic-linux-hwmon.md) revision 1: Sources S1, S2, S8 and S10 there, section on the status report | S1 there is kernel documentation written by ARCTIC: identity, cadence, ten RPM fields in bytes 11 to 30, 2-byte acknowledgement report, no Get_Report support. S2 there is the vendor manual. What this document takes from S10 there is **lead-only (copyleft)** |
| S6 | [NZXT Kraken 2023 Elite Windows HID specification](https://github.com/shm11C3/HardwareVisualizer/blob/0bfcc3ad4f6b9b98646a0dd95766f6169b13775a/docs/specs/sensors/cooler-nzxt-kraken-2023-elite-windows-hid.md) revision 1: Sources S2 to S5 and E1 there, sections Detection, Read procedure and Coexistence | Microsoft documentation for HID enumeration, `ReadFile`, buffering, sharing and the clock is primary there. Its passive read procedure and time bounds are reused |
| S7 | HWiNFO forum, [HWiNFO64 Pro with aquasuite X.67](https://www.hwinfo.com/forum/threads/hwinfo64-pro-v-742-5030-with-aquacomputer-aquasuite-x-67-freezes-after-some-time.8795/), April 8, 2023, and Aqua Computer forum, [High flow NEXT and HWiNFO support](https://forum.aquacomputer.de/weitere-foren/english-forum/110949-high-flow-next-and-hwinfo-support/), January 26, 2021 | Independent user reports. HWiNFO and aquasuite read the same devices on one PC. In the first report HWiNFO froze after some time while aquasuite kept working |
| S8 | Linux `drivers/hwmon/arctic_fan_controller.c` at v7.3, as recorded in Source S4 of the ARCTIC specification of S5 | **lead-only (copyleft)**: the ARCTIC status report has ID `0x01` and is exactly 32 bytes long |
| S9 | Microsoft Learn, [Interrupt Time](https://learn.microsoft.com/en-us/windows/win32/sysinfo/interrupt-time) | Primary: `GetTickCount64` gives elapsed time that accounts for sleep and hibernation. Unbiased interrupt time does not count them |

## Detection

| Condition | Gate kind | Source |
| --- | --- | --- |
| A present HID device interface whose `HidD_GetAttributes`, on a zero-access handle, reports an identity of the next table | mechanism: selects the report layout | S1, S5, S6 |
| On that handle, `HidP_GetCaps` reports an `InputReportByteLength` of at least the minimum in the next table; for ARCTIC exactly 32 | mechanism: the collection can carry the status report | S2–S4; S8 (lead-only) for ARCTIC |
| Exactly one collection of that device passes the row above. Collections belong to one device when `CM_Get_Parent` gives them the same parent device instance | mechanism: the status collection is not ambiguous | S1 (one HID interface) |
| `CreateFile` with the access and sharing of Read procedure step 2 succeeds | mechanism: other programs share reading | S6 |
| A completed read returns `InputReportByteLength` bytes and byte 0 is `0x01` | mechanism: the status report; every other report ID is ignored | S1 (lead-only); S8 (lead-only) for ARCTIC |
| Each decoded value is in the range of the Read procedure | mechanism (plausibility), per channel | [ADR 0011](../../adr/0011-experimental-sensor-enablement.md) |

Usage page and usage are not gates, because no source records them (Open
question 2). Product strings, firmware and serial number never gate.

| Scope | Minimum input report length | Status | Default enablement |
| --- | --- | --- | --- |
| D5 NEXT `0C70:F00E` | 118 | Lead-only S1–S4, which agree on every offset. Known length 158 (S3, S4). No observation through this application. | Experimental |
| QUADRO `0C70:F00D` | 161 | As above. Known length 220 (S3). | Experimental |
| OCTO `0C70:F011` | 226 | As above. Known length 327 (S3). | Experimental |
| high flow NEXT `0C70:F012` | 89 | Lead-only S1, S2 and S4, which agree. Report length not recorded. | Experimental |
| farbwerk 360 `0C70:F010` | 58 | Lead-only S1–S4, which agree. Known length 182 (S3). | Experimental |
| ARCTIC Fan Controller `3904:F001` | 32, exact | S5, primary for identity, cadence and encoding. The report ID `0x01` and the exact length 32 are lead-only (S8). No observation through this application. | Experimental |
| Other `0C70` identities, including aquaero, LEAKSHIELD, aquastream, mps and farbwerk | — | Several HID interfaces, host-provided values, device queries or configurable inputs (S1). | Unsupported |
| AeroCool P7-H1 hub | — | Pushes RPM reports, but its cadence is not recorded. | Unsupported |
| Any output or feature report, `HidD_GetInputReport`, `HidD_FlushQueue`, or a handle with write access | — | Not needed for the readings. | Unsupported |

## Status report (facts)

Offsets are decimal and count from the report ID at byte 0. Aqua Computer
fields are unsigned 16-bit big-endian (S1); ARCTIC fields are unsigned
16-bit little-endian (S5).

| Device | Field | Byte offset | Source |
| --- | --- | --- | --- |
| D5 NEXT | Coolant temperature | 87 | S2–S4 |
| D5 NEXT | Pump RPM; fan RPM | 116; 103 | S2–S4 |
| QUADRO | Temperature inputs 1 to 4 | 52, 54, 56, 58 | S2–S4 |
| QUADRO | Fan RPM 1 to 4 | 120, 133, 146, 159 | S2–S4 |
| QUADRO | Flow | 110 | S2–S4 |
| OCTO | Temperature inputs 1 to 4 | 61, 63, 65, 67 | S2–S4 |
| OCTO | Fan RPM 1 to 8 | 133, 146, 159, 172, 185, 198, 211, 224 | S2–S4 |
| OCTO | Flow | 123 | S2–S4 |
| high flow NEXT | Flow | 81 | S2, S4 |
| high flow NEXT | Coolant temperature; external temperature | 85; 87 | S2, S4 |
| farbwerk 360 | Temperature inputs 1 to 4 | 50, 52, 54, 56 | S2–S4 |
| ARCTIC | Fan RPM, channel n of 1 to 10 | 9 + 2n | S5 |

| Quantity | Encoding | Source |
| --- | --- | --- |
| Aqua Computer temperature | hundredths of a degree Celsius; `0x7FFF` means not available | S1 |
| Aqua Computer flow | deciliters per hour | S1 |
| Pump and fan speed | RPM | S1, S5 |

## Read procedure and decode

1. Enumerate present HID interfaces and apply the identity and length
   gates on zero-access handles only. Group the collections by parent
   device instance, never by vendor and product ID: two D5 NEXT pumps in
   one PC are two devices (S1). Readings of two devices are never merged.
2. Open the collection with `GENERIC_READ` only, share mode
   `FILE_SHARE_READ | FILE_SHARE_WRITE`, `OPEN_EXISTING` and
   `FILE_FLAG_OVERLAPPED`. Never try another access or share mode.
3. If the open fails, the channels are Unavailable. Try again no sooner
   than 30 s later.
4. Keep exactly one overlapped `ReadFile` pending, with a buffer of
   `InputReportByteLength` bytes. Issue the next one when it completes.
   Make no other call that reaches the device or its report queue.
5. Take `GetTickCount64` just before issuing the read (I) and just after
   its completion (P). It also counts sleep (S9). Accept a report that
   passes the gates only when P − I is at least 50 ms and at most 3 s.
   Its receive time is I. Ignore any other report. A report that
   completes at once may have waited in the queue (S6).
   When a read completes with P − I in that range but its report ID is
   not `0x01`, keep its I for the next read instead of taking a new one.
   The queue was empty after that I, so every later report is newer. In
   all other cases the next read takes a new I.
6. Decode the accepted report into one set that replaces the previous
   set:
   - Temperature: `0x7FFF` is Unavailable. Otherwise divide by 100.
     Values above 125 °C are omitted.
   - Pump and fan: RPM from 0 to 65535. 0 is an Inactive Fan Reading.
   - Flow: divide by 10 for liters per hour. It is never shown as RPM. 0
     is a reading of no detected flow and raises no alarm.
7. Publish the current set only while its receive time is less than 3 s
   old by the same clock. Otherwise every channel is Unavailable. Time
   asleep counts, so a set from before a longer sleep is not published
   after resume. Sampling causes no I/O.
8. Cancel the pending read and close the handle when 3 s have passed
   since the receive time I of the last accepted report, or since the
   open when there is none, when a read fails, or when the readings are no
   longer requested. In the first two cases wait 30 s before the next
   open.

The time bounds, retry delay and value ranges are product policy. They
equal those of S6, whose reports also arrive once a second. The clock
and the kept issue time differ from S6.

## Coexistence

- Windows compares each new open with every existing handle (S6). The
  application shares read and write, so it blocks only a program that
  asks for exclusive access.
- aquasuite's own access mode is not documented. S7 shows HWiNFO reading
  the same devices while aquasuite runs, and LibreHardwareMonitor reads
  them with a shared handle (S4). If aquasuite needs exclusive access,
  step 3 applies when it runs first; if the application runs first,
  aquasuite could lose the device (Open question 1).
- LibreHardwareMonitor, FanControl and SignalRGB can write ARCTIC duty
  values (S5). The acknowledgement report that follows has another report
  ID and is ignored. It does not make the next status report look queued
  (step 5).
- The freeze in S7 is why every read is overlapped and cancellable.

## Safety notes

- The application never holds write access and sends no output report,
  feature report or Get_Report request. It cannot change a pump or fan.
- It never starts, stops or signals aquasuite or another program.
- Run the reader outside the sampling path, so a stalled device does not
  delay other readings.

## Synthetic fixture acceptance

All fixtures are synthetic. Unless stated, byte 0 is `0x01`, the length
is the known or minimum length of the device, unlisted bytes are 0, and
reports arrive 1 s after the read was issued.

| Case | Expected result |
| --- | --- |
| D5 NEXT, 158 bytes, byte 0 `0x01`, bytes 87–88 `0B 2C`, 116–117 `12 C6`, 103–104 `02 BD` | Coolant 28.6 °C, pump 4806 RPM, fan 701 RPM. |
| QUADRO, 220 bytes, 52–53 `0B 36`, 54–55 `7F FF`, 120–121 `03 0F`, 110–111 `06 15` | Input 1 28.7 °C, input 2 Unavailable, fan 1 783 RPM, flow 155.7 L/h. |
| OCTO, 327 bytes, 224–225 `04 A6`, 123–124 `00 00` | Fan 8 1190 RPM, flow 0 L/h without an alarm. |
| high flow NEXT, 81–82 `04 FF`, 85–86 `0D 7A`, 87–88 `7F FF` | Flow 127.9 L/h, coolant 34.5 °C, external temperature Unavailable. |
| farbwerk 360, all four inputs `7F FF` | Four temperatures Unavailable, not 0. |
| ARCTIC, 32 bytes, 11–12 `37 03`, 29–30 `00 00` | Fan 1 823 RPM Active, fan 10 Inactive. |
| ARCTIC report with byte 0 `0x02` | Ignored; the previous set ages from its own receive time. |
| ARCTIC read issued at 1.0 s; report `0x02` at 1.97 s; status report at 2.0 s | The status report is accepted with receive time 1.0 s. |
| Report `0x02` completes 5 ms after its read was issued; status report 10 ms later | Both ignored; the second read had its own issue time. |
| Temperature field `30 D4`, then `30 D5` | 125.0 °C, then omitted. |
| D5 NEXT collection with input report length 117, or ARCTIC with 33 | Not opened. |
| Two collections with the same parent device instance pass the length gate | Neither is opened; the device is Unavailable. |
| Two D5 NEXT collections with different parent device instances | Two independent devices; both are read. |
| Read completes 10 ms or 3.4 s after it was issued | Report ignored. |
| Accepted report with I = 10.0 s and no later one; samples at 12.9 s and 13.0 s | Published, then Unavailable; the handle closes at 13.0 s and the next open is no sooner than 43.0 s. |
| Read issued at 10.0 s and accepted at 11.0 s, no later report | The handle closes at 13.0 s, 3 s after the issue time, not at 14.0 s. |
| Report accepted, then the PC sleeps for one hour and resumes | The set is not published after resume; the handle closes; channels stay Unavailable until a new report is accepted. |
| `CreateFile` fails with a sharing violation | Unavailable; no other access mode; no retry before 30 s. |
| Readings stop being requested | Read cancelled and handle closed. |
| `0C70:F001` or `0C70:F0B6` | Not opened. |

## Open questions

1. Non-blocking for #2528: the scope is Experimental, shares read and write, and holds a handle only while readings are requested.
   aquasuite's access mode, and whether it starts normally while a shared
   read handle is open, are not documented. A handle listing and a start
   of aquasuite after the application would settle it.
2. Non-blocking for #2528 and #2530: a wrong collection yields no accepted report, so nothing is published.
   Usage page and usage of the collections are not recorded. One
   `HidP_GetCaps` capture per device would add the gate. Whether a
   standard user can open them is also not recorded; a refusal leaves the
   channels Unavailable.
3. Non-blocking for #2528: the minimum length covers every field that is read.
   The report length of the high flow NEXT is not recorded.
4. Non-blocking for #2528: a flow of 0 is shown as the device's reading.
   QUADRO and OCTO do not show whether a flow sensor is connected (S1).
5. Non-blocking for #2528: the value is the device's own fan speed field and is range-checked only.
   The D5 NEXT fan connector can be set up as a flow sensor input (S1,
   manual S8 there). What the fan speed field carries in that mode is not
   recorded, so the fan RPM of such a pump may not be a fan speed.
6. Non-blocking for #2528 and #2530: no value is attributed to a wrong device.
   The device model has no fan-controller kind or flow quantity yet. The
   implementation design decides both.

## Revision history

| Revision | Date | Change |
| --- | --- | --- |
| 1 | 2026-12-29 | Initial version, implementation-ready for the six Experimental identities above. |
