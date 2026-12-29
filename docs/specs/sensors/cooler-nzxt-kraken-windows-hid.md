# Spec: NZXT Kraken X42–X73, Z53–Z73, 2023 and 2024 through a passive Windows HID read

| Field | Value |
| --- | --- |
| Revision | 1 |
| Status | Draft — not implementation-ready |
| Scope | Disabled candidates for Experimental, read-only coolant temperature, pump RPM and, where the cooler reports it, fan RPM on Windows for the NZXT Kraken X42, X52, X62, X72 (`1E71:170E`), X53, X63, X73 (`1E71:2007`, `1E71:2014`), Z53, Z63, Z73 (`1E71:3008`), 2023 (`1E71:300E`), 2024 Elite RGB (`1E71:3012`) and 2024 Plus (`1E71:3014`). The application opens the HID collection with a shared read-only handle and sends nothing. Duty, firmware version, lighting, LCD, every output or feature report, the Kraken 2023 Elite (`1E71:300C`, own document) and Linux are out of scope. This document authorizes no Windows read: Open question 1 blocks every identity, and Open question 2 also blocks X42 to X72. |
| Issue phase | [#2527](https://github.com/shm11C3/HardwareVisualizer/issues/2527) (parent [#2510](https://github.com/shm11C3/HardwareVisualizer/issues/2510)) |

This document extends the passive read of the
[Kraken 2023 Elite](cooler-nzxt-kraken-2023-elite-windows-hid.md) to the
other generations. When readings exist depends on the generation:

- X42–X72 send their report on their own, so readings need no other
  program.
- X53–X73 send it on their own after a host has initialized them, which
  NZXT CAM or another control tool does.
- The other coolers send it only when a host asks, so readings exist only
  while CAM or another tool polls the cooler.

NZXT publishes no protocol documentation. The report layouts are lead-only
under [ADR 0023](../../adr/0023-copyleft-derived-facts-for-experimental-scopes.md).

## Sources

| ID | Source | Notes |
| --- | --- | --- |
| S1 | [Kraken X42–X72 specification](https://github.com/shm11C3/HardwareVisualizer/blob/11c128d34bbf0ff5e1a593de2f2cdfe70194813c/docs/specs/sensors/cooler-nzxt-kraken-x42-x72.md) revision 3: Sources S3, S5, S6 and S10 to S12 there, sections Device status report and Windows HID transport | The report of `1E71:170E` and its cadence are **lead-only (copyleft)** there. S10 there is NZXT's statement that CAM needs exclusive access and loses its connection when another program grabs the device. The Microsoft documentation there is primary for HID enumeration, reading and sharing |
| S2 | [Kraken X53–Z53 Linux hwmon specification](https://github.com/shm11C3/HardwareVisualizer/blob/11c128d34bbf0ff5e1a593de2f2cdfe70194813c/docs/specs/sensors/cooler-nzxt-kraken-x53-z53-linux-hwmon.md) revision 2: Sources S2 and S5 there, sections Generation inventory and Status report | **lead-only (copyleft)**: which identities stream and which answer requests, the report layout, the minimum length of 20 bytes and the fault encoding |
| S3 | liquidctl, commit `292dc561361cfbc0cdee155c26662131fe160989`: [`kraken3.py`](https://github.com/liquidctl/liquidctl/blob/292dc561361cfbc0cdee155c26662131fe160989/liquidctl/driver/kraken3.py) SHA-256 `90042ec0e97f36367e0b8faa3e734908b996a7c489a20052bda28461866d1a22`, [`test_kraken3.py`](https://github.com/liquidctl/liquidctl/blob/292dc561361cfbc0cdee155c26662131fe160989/tests/test_kraken3.py) `146477162c3b96d0c41011095513624d1109374c94a25666e0b7c6c0a0fd81d7`, [`kraken-x3-z3-guide.md`](https://github.com/liquidctl/liquidctl/blob/292dc561361cfbc0cdee155c26662131fe160989/docs/kraken-x3-z3-guide.md) `733f72d217fc79698f391ef4d10d7d66480f6b7ad721f37830be0c039cb7d6de` | **lead-only (copyleft)**: user-captured status reports of an X53-generation cooler (byte 1 `0x02`) and a Z53-generation cooler (byte 1 `0x01`), a captured fault report, 64-byte reads, the identity `1E71:3014` with the 2023 layout and the same status request as the Z53 generation, initialization needed after power-on |
| S4 | [Kraken 2023 Elite Windows HID specification](https://github.com/shm11C3/HardwareVisualizer/blob/11c128d34bbf0ff5e1a593de2f2cdfe70194813c/docs/specs/sensors/cooler-nzxt-kraken-2023-elite-windows-hid.md) revision 1, with its local evidence E1 | Hardware observation on `1E71:300C` with CAM 4.76.9: CAM shares reading, a second reader receives the reports, CAM keeps working, byte 1 is `0x02`. Its one collection declares the input report ID `0x75` in its capability arrays. Not evidence for another identity |
| S5 | [Passive Windows HID specification for Aqua Computer and ARCTIC](https://github.com/shm11C3/HardwareVisualizer/blob/11c128d34bbf0ff5e1a593de2f2cdfe70194813c/docs/specs/sensors/cooling-devices-passive-windows-hid.md) revision 1, section Read procedure, and Source S9 there | Repository procedure reused here, with the clock that counts sleep (`GetTickCount64`, primary there) |
| S6 | Microsoft Learn, [`HidP_GetValueCaps`](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/hidpi/nf-hidpi-hidp_getvaluecaps), [`HidP_GetButtonCaps`](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/hidpi/nf-hidpi-hidp_getbuttoncaps), [`HIDP_VALUE_CAPS`](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/hidpi/ns-hidpi-_hidp_value_caps) and [`HIDP_BUTTON_CAPS`](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/hidpi/ns-hidpi-_hidp_button_caps), read from the MicrosoftDocs source on 2026-12-29 | Primary: the capability arrays of a collection, taken from its preparsed data, name the report ID of the HID report that contains each usage |
| S7 | Microsoft Learn, [Standard USB identifiers](https://learn.microsoft.com/en-us/windows-hardware/drivers/install/standard-usb-identifiers), sections Single-interface and Multiple-interface USB devices, page dated 2024-11-05, read from the MicrosoftDocs source on 2026-12-29 | Primary: each interface of a composite device has its own device ID with `&MI_z(2)`; the device itself has none |

## Detection

| Condition | Gate kind | Source |
| --- | --- | --- |
| A present HID device interface whose `HidD_GetAttributes`, on a zero-access handle, reports an identity of the next table | mechanism: selects the report layout | S1, S2, S3 |
| On that handle, `HidP_GetValueCaps` or `HidP_GetButtonCaps` for `HidP_Input` lists the `ReportID` of the layout: `0x04` for A, `0x75` for B | mechanism: the collection declares the report ID of the status report. This does not prove that it carries that report (Open question 1) | S6; report IDs S1, S2, S3; observed on `1E71:300C` (S4) |
| Exactly one collection of that device passes the row above, whatever its report length. Collections belong to one device when `CM_Get_Parent` leads from them to the same USB device instance: follow parents from the collection, and past every instance ID that contains `&MI_`, to the first `USB\VID_…&PID_…` instance without `&MI_` | mechanism: the status collection is not ambiguous, also on a composite device with several HID interfaces | S5 (procedure), S7 |
| For that collection, `HidP_GetCaps` reports an `InputReportByteLength` of at least the minimum of that identity | mechanism: the collection can carry the status report | S1, S2 |
| `CreateFile` with the access and sharing of Read procedure step 2 succeeds | mechanism: other programs share reading | S1, S4 |
| A completed read returns `InputReportByteLength` bytes and starts with the status prefix of the layout | mechanism: the status report; every other report is ignored | S1, S2, S3, S4 |
| Layout B: bytes 15 and 16 are not both `0xFF` | mechanism: excludes the fault report | S2, S3 |
| Each decoded value is in the range of the Read procedure | mechanism (plausibility), per channel | [ADR 0011](../../adr/0011-experimental-sensor-enablement.md) |

Usage page and usage are not gates, because no source records them for
these coolers (Open question 1). Model, firmware, serial number and CAM
version never gate.

| Scope | Layout, minimum length | Reports arrive | Status | Default enablement |
| --- | --- | --- | --- | --- |
| X42, X52, X62, X72 `1E71:170E` | A, 7 | On their own, twice a second | Lead-only S1: prefix, offsets, cadence. No Windows observation. | Disabled candidate |
| X53, X63, X73 `1E71:2007`, `1E71:2014` | B, 20 | On their own after host initialization | Lead-only S2, S3: prefix, offsets, fault encoding, need for initialization. No Windows observation through this application. | Disabled candidate |
| Z53, Z63, Z73 `1E71:3008`; 2023 `1E71:300E`; 2024 Elite RGB `1E71:3012` | B with fan, 25 | Only as answers to a host request | Lead-only S2, S3: prefix, offsets, fault encoding, need for a request. S4 observed the same behavior on `1E71:300C` only. | Disabled candidate |
| 2024 Plus `1E71:3014` | B with fan, 25 | Only as answers to a host request | Lead-only S3 alone: offsets, fault encoding and need for a request. The prefix is assumed from the other layout B coolers. No captured report (Open question 5). The Linux driver does not list this identity. | Disabled candidate |
| 2023 Elite `1E71:300C` | — | — | Owned by S4. Not changed here. | Not this document |
| Kraken M22, GRID+ V3, Smart Device, RGB controllers, other `1E71` identities | — | — | No cooling status report, or reports that need state-changing requests (S1). | Unsupported |
| Any output or feature report, `HidD_GetInputReport`, `HidD_FlushQueue`, a handle with write access, or a non-HID interface | — | — | Not needed for the readings. | Unsupported |

## Status report (facts)

Offsets are decimal and count from the report ID at byte 0.

| Layout | Field | Byte offset and encoding | Source |
| --- | --- | --- | --- |
| A | Prefix | Byte 0 `0x04` | S1 |
| A | Coolant temperature | Byte 1 whole °C, byte 2 tenths; tenths of 1 to 9 observed | S1 |
| A | Fan RPM; pump RPM | 3–4; 5–6, unsigned 16-bit big-endian | S1 |
| B | Prefix | Byte 0 `0x75`, byte 1 `0x01` or `0x02` | S2, S3, S4 |
| B | Coolant temperature | Byte 15 whole °C, byte 16 tenths | S2, S3 |
| B | Pump RPM | 17–18, unsigned 16-bit little-endian | S2, S3 |
| B with fan | Fan RPM | 23–24, unsigned 16-bit little-endian | S2, S3 |

- The report ID identifies the status report in the known drivers. The Linux
  drivers bind by USB identity to every HID interface of it, whatever its
  usage, and decode every report with this ID and the minimum length as
  the status report (S1, S2; lead-only). This supports the report ID
  gate, but does not prove that no other collection uses the same ID
  (Open question 1).
- For `1E71:3014`, which the Linux driver does not list, liquidctl
  requests the status like the 2023 and reads it at the same offsets, but
  checks no prefix (S3). The prefix is taken from the other coolers of
  layout B. If it differs, no report is accepted.
- The meaning of byte 1 of layout B is not established. Both values occur
  with the same offsets: `0x02` on an X53-generation cooler (S3) and on
  the 2023 Elite answering CAM (S4), `0x01` on a Z53-generation cooler
  answering liquidctl (S3).
- `0xFF` in both bytes 15 and 16 is a fault report. The other bytes of
  the captured fault report still carry a pump speed (S3). The whole
  report is ignored.
- Bytes 2 to 13 of layout B can carry the serial number (S4). They are
  not read, logged or stored.
- X53-generation coolers report no fan speed. Bytes 23–24 are not read
  for them.

## Read procedure and decode

1. Enumerate present HID interfaces and apply the identity, report
   ID, uniqueness and length gates, in this order, on zero-access handles
   only. Group collections by USB device instance, as in Detection. Readings of two
   coolers are never merged.
2. Open the collection with `GENERIC_READ` only, share mode
   `FILE_SHARE_READ | FILE_SHARE_WRITE`, `OPEN_EXISTING` and
   `FILE_FLAG_OVERLAPPED`. Never try another access or share mode.
3. If the open fails, the channels are Unavailable. Try again no sooner
   than 30 s later.
4. Keep exactly one overlapped `ReadFile` pending, with a buffer of
   `InputReportByteLength` bytes. Issue the next one when it completes.
   Make no other call that reaches the device or its report queue.
5. Take `GetTickCount64` just before issuing the read (I) and just after
   its completion (P). Accept a report that passes the gates only when
   P − I is at least 50 ms and at most 3 s. Its receive time is I. Ignore
   any other report. When a read completes with P − I in that range but
   without the status prefix, keep its I for the next read. In all other
   cases the next read takes a new I.
6. Decode the accepted report into one set that replaces the previous
   set:
   - Coolant: whole + tenths / 10. Tenths above 9 make only the coolant
     channel Unavailable. Omit values above 125 °C. A value of 60 °C or
     more is real and is never filtered.
   - Pump and fan: RPM from 0 to 65535. 0 is an Inactive Fan Reading.
7. Publish the current set only while its receive time is less than 3 s
   old by the same clock, which counts sleep. Otherwise every channel is
   Unavailable. Sampling causes no I/O.
8. Cancel the pending read and close the handle when 3 s have passed
   since the receive time of the last accepted report, or since the open
   when there is none, when a read fails, or when the readings are no
   longer requested. In the first two cases wait 30 s before the next
   open.

The time bounds, retry delay and value ranges are product policy. They
equal those of S4, whose section Read procedure and decode explains the
time bounds. The clock and the kept issue time are those of S5.

## Coexistence

- NZXT states that CAM needs exclusive access and loses its connection
  when another program grabs the device (S1). On the 2023 Elite, CAM
  4.76.9 opened the collection with sharing, and a held read-only handle
  did not disturb it (S4). CAM is one program for all these coolers, so
  the same behavior is expected, but it was not observed on them (Open
  question 2).
- The application shares read and write, so it blocks only a program that
  asks for exclusive access. If CAM holds the cooler exclusively, step 3
  applies.
- How long the handle stays open differs. Coolers that answer requests
  are held while another program polls plus 3 s, or for a 3 s probe about
  every 30 s. X42–X72, and X53–X73 once initialized, stream on their own,
  so their handle stays open for as long as readings are requested.
- If CAM asked for exclusive access to a streaming cooler while the
  application holds it, CAM would fail to connect until the readings are
  no longer requested. What pump and fan duty the cooler then keeps is
  not known (Open question 2).
- Reports requested by other tools, such as liquidctl, are used like
  CAM's.

## Safety notes

- The application never holds write access and sends no output report,
  feature report or Get_Report request. It cannot change pump, fan,
  lighting or LCD state.
- It never initializes a cooler and never requests a status report. When
  no other program does, the channels stay Unavailable.
- It never starts, stops or signals CAM.
- Run the reader outside the sampling path, so a stalled device does not
  delay other readings.

## Synthetic fixture acceptance

All fixtures are synthetic. Unless stated, reports are 64 bytes long,
unlisted bytes are 0, and reports arrive 0.5 s after the read was issued.

| Case | Expected result |
| --- | --- |
| `170E`, bytes 0–6 `04 20 03 05 C1 08 94` | Coolant 32.3 °C, fan 1473 RPM, pump 2196 RPM. |
| `170E`, byte 0 `0x75` | Ignored. |
| `2014`, bytes 0–1 `75 02`, 15–18 `21 01 A8 06`, 23–24 `10 00` | Coolant 33.1 °C, pump 1704 RPM, no fan channel. |
| `2014`, bytes 0–1 `75 02`, 15–18 `FF FF CC 0A` | Ignored; the previous set ages out after 3 s. |
| `3008`, bytes 0–1 `75 01`, 15–18 `18 03 69 03`, 23–24 `00 00` | Coolant 24.3 °C, pump 873 RPM, fan Inactive. |
| `300E`, `3012` and `3014`, bytes 0–1 `75 02`, 15–18 `20 01 29 0B`, 23–24 `79 04` | Coolant 32.1 °C, pump 2857 RPM, fan 1145 RPM. |
| Layout B, byte 1 `0x03`, or byte 0 `0x11` | Ignored. |
| Tenths byte `0x0A` | Coolant Unavailable; pump and fan published. |
| Coolant bytes `7D 00`, then `7D 01` | 125.0 °C, then omitted. |
| Coolant bytes `3D 00` | 61.0 °C. |
| `3008` with no polling program | Unavailable; handle closed 3 s after the open; next open no sooner than 30 s later. |
| `2007` read issued at 1.0 s; report `0x11` at 1.4 s; status report at 1.5 s | The status report is accepted with receive time 1.0 s. |
| Read completes 10 ms or 3.4 s after it was issued | Report ignored. |
| Accepted report with I = 10.0 s and no later one; samples at 12.9 s and 13.0 s | Published, then Unavailable; the handle closes at 13.0 s. |
| Report accepted, then the PC sleeps for one hour and resumes | The set is not published after resume. |
| `170E` collection with input report length 6; `2014` with 19; `3008` with 24 | Not opened. |
| `170E` collection whose input capabilities list only report ID `0x75`; `2014` or `3008` that lists only `0x11` | Not opened. |
| Two collections of one USB device instance, only one declares the status report ID | That one is opened if it passes the length gate. |
| Two collections of one USB device instance declare the status report ID, one of them too short | Neither is opened; the cooler is Unavailable. |
| Composite cooler: interfaces `MI_00` and `MI_01` each have a collection that declares the status report ID | Same USB device instance, so neither is opened; the cooler is Unavailable. |
| Two coolers of one identity, each with one collection that declares the status report ID | Different USB device instances; both are opened and stay separate. |
| `CreateFile` fails with a sharing violation | Unavailable; no other access mode; no retry before 30 s. |
| Readings stop being requested | Read cancelled and handle closed. |
| `1E71:300C`, `1E71:1715`, `1E71:2012` | Not opened by this scope. |

## Open questions

1. Blocking for every identity of this document.
   No evidence shows that the selected collection is the one that carries
   the status report. Interface layout, collection count, usage page,
   usage and report lengths on Windows are not recorded for these
   identities. The gates reject two collections of one cooler that
   declare the status report ID. If the status collection is not
   enumerated and another collection declares the same ID, that one is
   selected, and its reports would be published when they also have the
   status prefix and plausible values. No source reports such a
   collection, and none excludes it.
   To resolve: for one cooler of a generation, list every HID collection
   with its device instance path, usage page, usage, report lengths and
   declared input report IDs, and capture status reports from the
   collection that declares the ID. That settles the generation and adds
   a usage gate. No device write is needed.
2. Blocking for `1E71:170E`: S1 requires evidence of CAM's behavior and a maintainer decision before Windows opens that cooler.
   Non-blocking for the other identities: the scope would be Experimental, shares read and write, never sends anything, and CAM shared the one cooler that was observed (S4).
   Whether CAM shares these coolers too was not observed. The exposure is
   a CAM that asks for exclusive access and starts after the application.
   On X42–X72 and initialized X53–X73 it lasts as long as readings are
   requested; on the others it lasts as described under Coexistence. The
   duty a cooler keeps after CAM loses its connection is unknown.
   Configuration persists while the cooler has power (S1, S2), which
   suggests that the last configuration stays, but this is not proven, and
   after a cold power-on CAM may not have applied one yet. A handle
   listing and a start of CAM after the application would settle it per
   generation.
3. Non-blocking for #2527: both observed values of byte 1 are accepted and every other value is ignored.
   What byte 1 means, and which value each generation sends to CAM, is not
   recorded.
4. Non-blocking for #2527: a report that comes too seldom leaves the channels Unavailable.
   The interval that CAM sets on the X53 generation, and CAM's request
   rate on the other coolers, are not recorded. CAM asks the 2023 Elite
   once a second (S4).
5. Non-blocking for #2527: the 2024 Plus is read with the layout that liquidctl assigns to it.
   No captured report of `1E71:3014` was found.

## Revision history

| Revision | Date | Change |
| --- | --- | --- |
| 1 | 2026-12-29 | Initial version, Draft. Records Disabled candidates for the identities above, blocked by Open question 1, and for X42 to X72 also by Open question 2. |
