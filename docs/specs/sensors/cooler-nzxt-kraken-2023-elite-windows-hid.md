# Spec: NZXT Kraken 2023 Elite coolant temperature, pump and fan RPM through a passive Windows HID read

| Field       | Value                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                    |
| ----------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| Revision    | 1                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                        |
| Status      | Implementation-ready (rev 1)                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                             |
| Scope       | Experimental, read-only coolant temperature, pump RPM and fan RPM for the NZXT Kraken 2023 Elite (USB `1E71:300C`) on Windows. The application opens the cooler's vendor-defined HID collection with a shared read-only handle. It sends nothing to the device and decodes the `0x75` status responses that another program's requests produce, in practice NZXT CAM. Readings exist only while such a program polls the cooler; otherwise the channels are Unavailable. Pump and fan duty are recorded but not published. Sending any output or feature report, `HidD_GetInputReport`, the WinUSB interface `MI_00`, every other NZXT identity on Windows, and the Linux paths (owned by the Kraken X53–Z53 Linux hwmon specification) are out of scope or Unsupported. |
| Issue phase | [#2527](https://github.com/shm11C3/HardwareVisualizer/issues/2527) (parent [#2510](https://github.com/shm11C3/HardwareVisualizer/issues/2510))                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                           |

NZXT publishes no protocol documentation for this cooler. The meaning
of the status-report bytes comes from copyleft leads and is tagged
lead-only under
[ADR 0023](../../adr/0023-copyleft-derived-facts-for-experimental-scopes.md).
Local hardware evidence collected by the maintainer (E1) supplies the
Windows collection layout, the report variant, the coexistence
observations and a cross-check of the decoded values against the values
CAM displayed. The only enabled scope is Experimental.

This document does not change the
[NZXT Kraken X42–X72 specification](cooler-nzxt-kraken-x42-x72.md)
or the
[NZXT Kraken X53–Z53 Linux hwmon specification](cooler-nzxt-kraken-x53-z53-linux-hwmon.md)
scopes. Both still keep Windows direct HID access Unsupported for every
identity other than the one scoped here.

## Sources

| ID  | Source                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                      | Notes                                                                                                                                                                                                                                                                                                                                                                                                                                                                              |
| --- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| E1  | Maintainer-collected local hardware evidence, 2026-12-06: [`2026-12-06-nzxt-kraken-elite-windows-hid.md`](../../development/sensor-handoff/evidence/2026-12-06-nzxt-kraken-elite-windows-hid.md) and its raw companion [`2026-12-06-nzxt-kraken-elite-windows-hid-reports.txt`](../../development/sensor-handoff/evidence/2026-12-06-nzxt-kraken-elite-windows-hid-reports.txt) (PR [#2994](https://github.com/shm11C3/HardwareVisualizer/pull/2994), commit `e4a05e6e9f9e69941c826c620b8b1ea451f06ab3`). Windows 11 Pro 10.0.26300, NZXT N7 B650E, NZXT CAM 4.76.9.72, Kraken Elite `1E71:300C` rev `0201` | Primary hardware observation for this identity: USB interfaces and drivers, the HID top-level collection and report IDs, the handles CAM holds, a standard-user shared read open while CAM runs, 60 raw `0x75` reports from two 30 s runs, and the values CAM displayed. Sections cited: Devices, HID capabilities, Handles held by CAM, Momentary shared read open, Held shared read handle, What this does not answer.                                                           |
| S1  | [NZXT Kraken X53–Z53 Linux hwmon specification](cooler-nzxt-kraken-x53-z53-linux-hwmon.md) revision 1 (commit `3445c89b`): section Status report (facts), section Commands the kernel driver sends, and its Sources S2 (Linux `drivers/hwmon/nzxt-kraken3.c` at v7.3) and S5 (liquidctl at commit `292dc561`, `kraken3.py` and `nzxt_x3-z3-2023.md`)                                                                                                                                                                                                                                                        | **lead-only (copyleft)** through S2 and S5 there: the meaning and encoding of status-report bytes 15–19 and 23–25, the fault encoding, the status request `0x74`, that the query group (including `1E71:300C`) sends a status report only when asked, that the cooler forces the pump to 100 % at 60 °C coolant and above, and that liquidctl's monitoring fails while CAM runs. Restated here in this document's own words and tables.                                            |
| S2  | [NZXT Kraken X42–X72 specification](cooler-nzxt-kraken-x42-x72.md) revision 2 (commit `6cbd2952`): Sources S10, S11 and S12 there, section Windows HID transport                                                                                                                                                                                                                                                                                                                                                                                                                                            | S10 there is NZXT's own statement that CAM needs exclusive access and loses its connection when another program grabs the device (primary vendor statement). S11 and S12 there are Microsoft Learn pages, primary for Windows HID enumeration, `HidD_GetAttributes`, `HidP_GetCaps`, the class driver's input ring buffer (32 reports by default; reports are lost when it overflows; input queues support more than one open file) and the `CreateFile` access and sharing rules. |
| S3  | Microsoft Learn, [Obtaining HID Reports](https://learn.microsoft.com/en-us/windows-hardware/drivers/hid/obtaining-hid-reports), sections Using ReadFile and Using HidD_GetXxx Routines                                                                                                                                                                                                                                                                                                                                                                                                                      | Primary: a user-mode application reads input reports with `ReadFile` on the collection handle; the HID client drivers buffer reports in a ring buffer; overlapped I/O allows more than one outstanding read; the `HidD_GetXxx` routines are meant only for the current device state and repeated polling with them can lose reports.                                                                                                                                               |
| S4  | Microsoft Learn, [`HidD_FlushQueue`](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/hidsdi/nf-hidsdi-hidd_flushqueue), Description and Parameters                                                                                                                                                                                                                                                                                                                                                                                                                                           | Primary: the routine deletes all pending input reports in a top-level collection's input queue. The page does not say that the queue is per handle, so this specification never calls it.                                                                                                                                                                                                                                                                                          |
| S5  | Microsoft Learn, [`QueryUnbiasedInterruptTime`](https://learn.microsoft.com/en-us/windows/win32/api/realtimeapiset/nf-realtimeapiset-queryunbiasedinterrupttime), Description and Remarks                                                                                                                                                                                                                                                                                                                                                                                                                   | Primary: the count is in 100 ns units, does not include time the system spends in sleep or hibernation, and is not adjusted by the user or the time service. Minimum client Windows 7.                                                                                                                                                                                                                                                                                             |

E1 is collected on the maintainer's own machine. It is the only source
for the Windows facts below and for the observed report variant.

## Device inventory on Windows (facts, E1)

| USB identity                                                                                                | USB interfaces and drivers                                                                    | HID top-level collection                                                                                                                                                                                                                                                                                                                              | Disposition                                                                     |
| ----------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------- |
| `1E71:300C` (Kraken Elite, bus-reported description; firmware revision `0201`)                              | Composite device. `MI_00`: vendor class `FF` on `WINUSB`. `MI_01`: HID class `03` on `HidUsb` | One collection on `MI_01`: usage page `0xFF00`, usage `0x0001`; input, output and feature report length 64 bytes; input report IDs `0x11 0x13 0xFF 0x71 0x75 0x31 0x33 0x37 0x39 0xE3`; output and feature report IDs `0x10 0x12 0xF2 0xFE 0x70 0x72 0x74 0xE2 0x30 0x32 0x36 0x38`; every value cap is 63 opaque 8-bit fields on usage page `0xFF00` | This specification, `MI_01` only. Experimental. `MI_00` is never opened.        |
| `1E71:2012` (NZXT RGB Controller)                                                                           | HID class `03` on `HidUsb`                                                                    | Same usage page, usage and report lengths as above; other report IDs                                                                                                                                                                                                                                                                                  | Unsupported: no status-report evidence. Nothing is opened.                      |
| `1E71:201B` (NZXT Motherboard, the baseboard's own NZXT device)                                             | HID class `03` on `HidUsb`                                                                    | Same as `1E71:2012`                                                                                                                                                                                                                                                                                                                                   | Unsupported: no status-report evidence. Nothing is opened.                      |
| Every other NZXT identity on Windows, including `1E71:170E`, `2007`, `2014`, `3008`, `300E`, `3012`, `3014` | Not captured                                                                                  | Not captured                                                                                                                                                                                                                                                                                                                                          | Unsupported. Follow-up per identity: needs its own Windows capture equal to E1. |

The bus-reported description, the firmware revision `0201`, the board
and the CAM version are evidence identities. They never gate a read.

## Detection

| Condition                                                                                                                                                                                            | Gate kind                                                                                                                                                                     | Source                                                       |
| ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------ |
| A present HID device interface, enumerated with `HidD_GetHidGuid` and the SetupDi functions, whose `HidD_GetAttributes` on a zero-access handle reports `VendorID` `0x1E71` and `ProductID` `0x300C` | mechanism: selects the report variant and decode recorded for this identity                                                                                                   | S2 (S11, S12 there), E1                                      |
| On that zero-access handle, `HidD_GetPreparsedData` and `HidP_GetCaps` report `UsagePage` `0xFF00`, `Usage` `0x0001` and `InputReportByteLength` 64                                                  | mechanism: the collection that carries the status reports and its report length                                                                                               | S2 (S11 there), E1                                           |
| A `CreateFile` of that interface with the access and sharing in Read procedure step 2 succeeds                                                                                                       | mechanism: the passive read path is open; a sharing violation or denied access means another program does not share reading                                                   | S2 (S12 there), E1                                           |
| A received input report is exactly 64 bytes, byte 0 is `0x75` and byte 1 is `0x02`                                                                                                                   | mechanism: the status-report variant whose offsets E1 checked; every other report ID and every other byte-1 value is ignored                                                  | E1, S1                                                       |
| Bytes 15 and 16 of that report are not both `0xFF`                                                                                                                                                   | mechanism: excludes the fault report                                                                                                                                          | S1 (lead-only)                                               |
| Each decoded value is within the admitted range in Read procedure step 6                                                                                                                             | mechanism (plausibility), per channel: a value outside makes only that channel Unavailable for that report; the report is still accepted and its other channels are published | [ADR 0011](../../adr/0011-experimental-sensor-enablement.md) |

The USB serial number in report bytes 2–9 (E1), the collection's device
path, the cooler's firmware revision and the CAM version never gate a
read.

| Scope                                                                                                                           | Status                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                            | Default enablement     |
| ------------------------------------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------- |
| Windows, passive shared read of the `1E71:300C` HID collection: coolant temperature, pump RPM, fan RPM                          | E1: collection layout, report variant `0x75 0x02`, standard-user shared read open while CAM 4.76.9 holds the collection, delivery of CAM-requested status reports to a second reader that sends nothing, no disturbance of CAM during a momentary open and two 30 s held reads, decoded values equal to values CAM displayed. Lead-only S1: the meaning and encoding of bytes 15–18 and 23–24, the fault encoding, and that this identity sends status only when asked. E1 corroborates the byte meanings for coolant, pump and fan by value; it does not cover duty, the fault report, other CAM versions, handles held longer than 30 s, or the cooler without CAM. No observation of another `1E71:300C` unit. | Experimental           |
| Pump and fan duty (bytes 19 and 25)                                                                                             | Lead-only S1; E1 values are consistent (pump 100, fan 55–63 rising with coolant) but CAM's displayed duty was not recorded. No consumer exists in this revision.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                  | Decoded, not published |
| Sending any output or feature report, `HidD_GetInputReport`, `HidD_GetFeature`, `HidD_FlushQueue`, or opening with write access | A host status request has unproven side effects (S1, Open question 1 there); S4 does not limit a flush to the caller's handle.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                    | Unsupported            |
| WinUSB interface `MI_00`                                                                                                        | Role unknown; CAM holds it with read and write access (E1).                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                       | Unsupported            |
| Linux (bound `nzxt-kraken3` endpoint)                                                                                           | Owned by the X53–Z53 Linux hwmon specification.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                   | Not this document      |

## Status report (facts)

Offsets count from the report ID at byte 0, where E1 shows it in the
`ReadFile` buffer.

| Byte offset | Meaning                                    | Encoding                                             | Source             |
| ----------- | ------------------------------------------ | ---------------------------------------------------- | ------------------ |
| 0           | Report ID                                  | `0x75`, the input partner of output report ID `0x74` | E1, S1             |
| 1           | Variant                                    | `0x02` in all 60 reports of E1                       | E1                 |
| 2–9         | USB serial number                          | bytes equal to the serial in the device instance ID  | E1                 |
| 15          | Coolant temperature, whole degrees Celsius | unsigned 8-bit                                       | S1 (lead-only), E1 |
| 16          | Coolant temperature, tenths of a degree    | unsigned 8-bit; observed 1–7                         | S1 (lead-only), E1 |
| 17–18       | Pump speed                                 | unsigned 16-bit, little-endian, RPM                  | S1 (lead-only), E1 |
| 19          | Pump duty                                  | percent                                              | S1 (lead-only)     |
| 23–24       | Fan speed                                  | unsigned 16-bit, little-endian, RPM                  | S1 (lead-only), E1 |
| 25          | Fan duty                                   | percent                                              | S1 (lead-only)     |

- A report with `0xFF` in both bytes 15 and 16 is a fault report that
  names possibly damaged firmware or missing SATA power. (S1)
- The cooler sends a `0x75` report only in answer to a status request
  (`0x74`) from the host. (S1) In E1 the `0x75` reports arrived once a
  second, average interval 1.000 s, largest gap 1.101 s, while the
  reader sent nothing; they are responses to requests CAM sends.
- The cooler forces the pump to 100 % at 60 °C coolant and above. (S1)
- Other observed bytes, not used and not gated (E1, all 60 reports):
  bytes 10–13 are `0x00`, byte 14 is `0x01`, bytes 21–22 are
  `0x01 0x02`, byte 20 equals byte 19, byte 26 equals byte 25, and
  bytes 27–63 are `0x00`. See Open question 6.

### Cross-check against CAM (E1)

| Field   | Raw bytes in E1                                                  | Decoded      | CAM display (E1, after 23:25:32) |
| ------- | ---------------------------------------------------------------- | ------------ | -------------------------------- |
| Coolant | byte 15 `0x20`, byte 16 `0x01`–`0x07` (run 1)                    | 32.1–32.7 °C | Liquid Temperature 32°           |
| Pump    | bytes 17–18 `0x29 0x0B` (one of three recurring values)          | 2857 RPM     | Pump 2857 RPM                    |
| Fan     | bytes 23–24 `0xA6 0x04` (one of three recurring values in run 1) | 1190 RPM     | Fan 1190 RPM                     |

The screenshot predates run 1 (23:28:02) by about two and a half
minutes, so the match is by recurring value, not by the same report.
In both runs the pump reported only 2857, 3157 and 3191 RPM, and the
fan only three values per run (1140, 1145, 1190; then 1239, 1244,
1298). CAM displays the raw value. Run 2 (coolant 34.5–34.7 °C) had no
CAM screenshot.

## Read procedure and decode

1. Enumerate present HID interfaces and apply the identity and
   collection gates on zero-access handles only. Call no other `HidD_`
   routine on them, and free the preparsed data. A matching collection
   is one cooler. No other NZXT collection is opened.
2. Open the qualifying interface with `CreateFile`: desired access
   `GENERIC_READ` only, share mode `FILE_SHARE_READ |
   FILE_SHARE_WRITE`, `OPEN_EXISTING`, `FILE_FLAG_OVERLAPPED`. Never
   request write access and never use a narrower share mode.
3. If the open fails (sharing violation, access denied, device gone),
   the cooler's channels are Unavailable. Try again no sooner than 30 s
   later.
4. While the handle is open, keep exactly one overlapped `ReadFile`
   pending with a buffer of `InputReportByteLength` bytes, and issue the
   next one as soon as a read completes. Never call `WriteFile`,
   `HidD_SetOutputReport`, `HidD_SetFeature`, `HidD_GetFeature`,
   `HidD_GetInputReport`, `HidD_FlushQueue` or `HidD_SetNumInputBuffers`
   on it.
5. Read `QueryUnbiasedInterruptTime` (S5) immediately before issuing
   each read (I) and immediately after its completion is observed (P).
   Apply the report gates; a report that fails them is ignored and
   changes nothing. A report that passes them is accepted only if
   P − I is at least 50 ms and at most 3 s. Its receive time is I, the
   earliest moment it can have arrived on a handle whose queue was
   empty when the read was issued. A shorter wait means the report may
   already have been waiting in the handle's queue, so its age is
   unknown; a longer one means its age can exceed 3 s. Either report is
   ignored and changes nothing. The window does not exclude every
   queued report; Open question 13 records the remaining case.
6. Decode an accepted report into one set of values that replaces the
   previous set:
   - Coolant: byte 15 + byte 16 / 10 °C. If byte 16 is above 9, the
     coolant channel is Unavailable for this report. Admit −55 through
     125 °C inclusive (product policy under ADR 0011); a value outside
     is omitted. A coolant reading at or above 60 °C is a real value and
     is never filtered (S1).
   - Pump and fan: the little-endian 16-bit value in RPM, 0 through
     65535. 0 is an Inactive Fan Reading, a positive value an Active
     Fan Reading.
   - Duty bytes are not published.
7. A sample publishes the current set only if the receive time (I) of
   its accepted report is less than 3 s of `QueryUnbiasedInterruptTime`
   time before the sample. Otherwise every channel of the cooler is Unavailable.
   Sampling reads the in-memory set and causes no I/O.
8. Release rule (product policy). Cancel the pending read and close the
   handle when no report has been accepted for 3 s, counted from the
   open or from the receive time (I) of the last accepted report, so
   the handle closes when that report stops being publishable (step 7). Channels are then Unavailable,
   and step 3's 30 s retry delay applies. Close the handle also when
   the readings are no longer requested (not visible and no background
   consumer), and when a read fails; a failed read makes the channels
   Unavailable and starts the retry delay.
9. Keep channel roles fixed per cooler: coolant, pump, fan. Never merge
   readings of two coolers. The device path identifies a cooler only
   within a session.

Why these bounds:

- 3 s is about three times CAM's observed 1 s request interval and
  allows two lost responses (E1).
- The release rule keeps the handle open only while some program is
  already polling the cooler, plus at most 3 s. When nothing polls, the
  application holds a handle for at most 3 s in every 30 s. This limits
  how often the application holds the collection when another program
  starts and opens it (Open question 2).
- The HID class driver buffers reports for a reader that has no read
  pending and drops them when its buffer overflows (S2, S3). Keeping a
  read pending and closing the handle when readings are not requested
  limits how long older reports can wait in the handle's queue. The 50 ms
  floor in step 5 discards a report that completes at once, which is
  what a report already queued for the handle does, and the 3 s ceiling
  discards a report whose completion was observed too late to bound its
  age. A discarded `0x75` report counts as a lost response. A queued
  older report can still be accepted when the reader observes its
  completion 50 ms or more after issuing the read (Open question 13).

Cadence and cost: the application causes no device traffic. The values
change as often as the polling program asks, once a second with CAM
4.76.9 (E1). Sampling faster returns repeated values.

## Coexistence

- NZXT CAM 4.76.9 (E1): only the CAM renderer process holds handles to
  the cooler: one `FILE_GENERIC_READ` and one `FILE_GENERIC_WRITE |
  READ_ATTRIBUTES` handle on the HID collection, and one read and write
  handle on `MI_00`. A shared `GENERIC_READ` open by a standard user
  succeeded while both HID handles were open. With that open held for
  30 s and continuous reads, CAM's Pump, Fan and Liquid Temperature
  readings kept updating and CAM stayed responsive.
- Open order (derived from S2, S12 there, and E1). Windows checks a new
  open against every existing handle both ways: the new access must be
  allowed by each existing handle's share mode, and the new share mode
  must allow each existing handle's access. The application's open
  succeeded against both CAM handles, so both CAM share modes include
  read sharing. The application shares read and write. A CAM open made
  after the application's, with the same access and share modes as
  E1's, therefore passes the check. This order was not observed (Open
  question 2).
- NZXT states that CAM needs exclusive access and loses its connection
  when another program grabs the device (S2, S10 there). E1 shows that
  a shared read-only handle did not cause that on CAM 4.76.9
  (Open question 3).
- Other programs that send status requests themselves (liquidctl in
  direct mode, other control tools) also produce `0x75` reports. The
  application accepts only byte 1 `0x02` (Open question 4).

## Safety notes

- No host-to-device transaction occurs on this path. The application
  opens the HID collection for reading only and sends no output report,
  feature report, Get_Report or flush.
- The application never holds write access, never requests an
  exclusive share mode, and never opens `MI_00`, `1E71:2012` or
  `1E71:201B`.
- The application never starts, stops or signals CAM.
- Report bytes 2–9 are the USB serial number. They are not logged,
  stored or published.
- No elevation is needed (E1, standard user).

## Synthetic fixture acceptance

All fixtures are synthetic. Report bytes not listed are as in E1 run 1
at 2.342 s: `75 02`, serial, `00 00 00 00 01`, then bytes 15–26
`20 01 29 0B 64 64 01 02 79 04 37 37`, then zeros.

| Case                                                                                                 | Expected result                                                                                                               |
| ---------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------- |
| Accepted report as above, received 0.4 s before the sample                                           | Coolant 32.1 °C, pump 2857 RPM Active, fan 1145 RPM Active, one cooler. Duty not published. Nothing is written to the device. |
| Same report received 3.2 s before the sample, no later report                                        | Every channel Unavailable; the handle is closed; no open before 30 s have passed.                                             |
| Byte 15 `0x22`, byte 16 `0x05`, bytes 23–24 `0xA6 0x04`                                              | Coolant 34.5 °C, fan 1190 RPM.                                                                                                |
| Bytes 23–24 `0x00 0x00`                                                                              | Fan Inactive; coolant and pump unchanged.                                                                                     |
| Byte 16 `0x0A`                                                                                       | Coolant Unavailable for this report; pump and fan published.                                                                  |
| Byte 15 `0x7E` (126 °C)                                                                              | Coolant omitted; pump and fan published.                                                                                      |
| Byte 15 `0x3D` (61.0 °C with byte 16 `0x00`)                                                         | Published as 61.0 °C.                                                                                                         |
| Bytes 15 and 16 both `0xFF`                                                                          | Report ignored; previous set ages out after 3 s.                                                                              |
| Byte 0 `0x75`, byte 1 `0x01`                                                                         | Report ignored.                                                                                                               |
| Byte 0 `0xFF`, `0x37` or `0x11`                                                                      | Report ignored.                                                                                                               |
| Report of 63 bytes or of 65 bytes                                                                    | Report ignored.                                                                                                               |
| Open succeeds; no report in the first 3 s                                                            | Channels Unavailable; read cancelled, handle closed; next open no sooner than 30 s later.                                     |
| `CreateFile` fails with `ERROR_SHARING_VIOLATION`                                                    | Channels Unavailable; no retry before 30 s; no other access mode tried.                                                       |
| A pending read fails because the device was removed                                                  | Channels Unavailable; handle closed; re-enumeration on the next retry.                                                        |
| Readings stop being requested                                                                        | Read cancelled and handle closed.                                                                                             |
| Collection `1E71:300C` with usage page `0xFF00` and usage `0x0002`, or input report length 65        | Not opened; Unavailable.                                                                                                      |
| HID collection `1E71:2012`, `1E71:201B` or `1E71:300E`                                               | Not opened by this scope.                                                                                                     |
| `0x75` report whose read completed 10 ms after it was issued                                         | Report ignored; the previous set is kept and ages from its own receive time.                                                  |
| `0x75` report whose completion is observed 3.4 s after its read was issued                           | Report ignored.                                                                                                               |
| Accepted report whose read was issued at I = 10.0 s; samples at 12.9 s and 13.0 s                    | Published at 12.9 s; Unavailable at 13.0 s unless a later report was accepted.                                                |
| Accepted report whose read was issued at I = 10.0 s and accepted at 11.9 s; no later report accepted | Handle closed at 13.0 s, not at 14.9 s; channels Unavailable from 13.0 s; next open no sooner than 43.0 s.                    |
| Two qualifying collections                                                                           | Two independent coolers; never merged.                                                                                        |

## Open questions

1. Non-blocking for #2527 Windows passive scope: when nothing polls the
   cooler, no `0x75` report arrives and the channels are Unavailable,
   which is the specified state.
   Whether `1E71:300C` sends any input report without CAM or another
   requester is not observed. S1 says it sends status only when asked.
   CAM's polling while its window is closed to the tray is not recorded
   separately; run 1 and run 2 of E1 both received reports once a
   second.
2. Non-blocking for #2527 Windows passive scope: the open-order argument
   under Coexistence shows that a CAM open with E1's modes succeeds
   after the application's, and the release rule holds the handle only
   while something polls plus 3 s, or at most 3 s in every 30 s.
   The order "application first, CAM second" was not observed. A CAM
   version that opened the collection without read sharing would fail
   while the application holds its handle, and CAM's retry behavior
   after a failed open is unknown. The windows that remain are a CAM
   start during a 3 s probe and a CAM restart within 3 s of the
   previous instance's last request (for example during a CAM update).
   Evidence that would settle it: start CAM while a shared read handle
   is held, and repeat after a CAM update.
3. Non-blocking for #2527 Windows passive scope: E1 shows no
   disturbance on CAM 4.76.9 with a momentary open and two 30 s held
   reads, and the application never requests exclusive access or sends
   anything.
   NZXT's statement (S2, S10 there) does not define "grab". Not
   observed: CAM versions other than 4.76.9, handles held longer than
   30 s (the application can hold one for hours), and other NZXT
   devices. What duty the cooler keeps after CAM loses its connection
   is unknown; S1 says the pump goes to 100 % at 60 °C coolant.
4. Non-blocking for #2527 Windows passive scope: the gate accepts only
   the variant E1 checked against CAM, so a report of another variant
   is ignored, not misread.
   S1 gives byte 1 of the status report as `0x01`, answering the
   request liquidctl and the Linux driver send. E1 shows `0x02` in
   every `0x75` report answering CAM. Whether byte 1 echoes a byte of
   CAM's request, and whether the `0x01` variant has the same layout,
   is unknown, because the request bytes CAM sends were not captured.
5. Non-blocking for #2527 Windows passive scope: duty is decoded but not
   published.
   The duty meaning of bytes 19 and 25 rests on S1 only; E1 did not
   record CAM's displayed duty.
6. Non-blocking for #2527 Windows passive scope: the decode reads only
   bytes 15–18 and 23–24 and gates only bytes 0 and 1.
   Bytes 20 and 26 equal bytes 19 and 25 in every E1 report. Bytes 14
   and 21–22 are constant. Their meanings are unknown.
7. Non-blocking for #2527 Windows passive scope: a tenths byte above 9
   makes the coolant channel Unavailable for that report.
   E1 shows tenths 1–7 only. The range of byte 16 is not documented.
8. Non-blocking for #2527 Windows passive scope: the fault encoding is
   lead-only, and a fault report is ignored so the values age out.
   No fault report was observed.
9. Non-blocking for #2527 Windows passive scope: the scope never opens
   `MI_00`.
   The role of the WinUSB interface `MI_00` is unknown. CAM holds it
   with read and write access (E1). No source examined here describes
   it.
10. Non-blocking for #2527 Windows passive scope: the pump and fan
    readings are published as reported; the fixed set of values shows
    coarse measurement, not a decode error, and CAM shows the same
    values.
    E1 shows only three distinct pump values and three fan values per
    run, about 5 % to 10 % apart. The cooler's RPM resolution is not
    documented.
11. Non-blocking for #2527 Windows passive scope: a set accepted just
    before sleep can be published for at most 3 s of working time after
    resume, and if CAM resumes polling at its observed rate it is
    replaced within about 1 s; if nothing polls, it ages out within
    those 3 s.
    `QueryUnbiasedInterruptTime` excludes sleep (S5), so a set accepted
    just before sleep stays publishable for up to 3 s of working time
    after resume if the handle survives. Whether the HID handle survives
    sleep, or the cooler is re-enumerated, is not recorded.
12. Non-blocking for #2527 Windows passive scope: the readings belong to
    a USB cooling device and their presentation is decided in the
    implementation design review, as for the Linux Kraken scopes.
    Also: the same pump can appear once here and once as a motherboard
    fan through the sense pin (S1).
13. Non-blocking for #2527 Windows passive scope: the exposure needs the
    reader thread to stall for 50 ms or more between issuing a read and
    observing its completion while an older report waits in the queue,
    and the report is still published for less than 3 s after the read
    was issued.
    The HID class driver gives no arrival time for a report (S3), so
    step 5 bounds the age from the read's own wait. A report that was
    queued for the handle before the read was issued, and whose
    completion the reader observes 50 ms or more after issuing the read,
    is accepted with a receive time later than its real arrival. The
    queue fills only while no read is pending, which step 4 keeps to the
    time between a completion and the next issue.

## Revision history

| Revision | Date       | Change                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                |
| -------- | ---------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 1        | 2026-12-06 | Initial version. Propose Implementation-ready for one Experimental Windows scope: a passive, shared read-only open of the `1E71:300C` vendor-defined HID collection that decodes the `0x75` variant `0x02` status responses produced by another program's requests, in practice NZXT CAM, and sends nothing. Record the Windows device inventory, the observed report variant, the decode with a value cross-check against CAM (E1), the 3 s freshness and release bounds measured from the time each read was issued, the 50 ms to 3 s read-wait window that rejects reports completing at once or observed late (a queued report observed 50 ms or later can still pass, Open question 13), per-channel plausibility, the 30 s retry delay, the open-order argument and every remaining unknown as a non-blocking Open question. Duty is decoded but not published. |
