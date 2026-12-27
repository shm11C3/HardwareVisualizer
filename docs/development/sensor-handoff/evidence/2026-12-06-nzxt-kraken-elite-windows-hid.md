# NZXT Kraken Elite HID access on Windows while CAM runs - 2026-12-06

Local hardware evidence for the Windows Open questions 1–3 of
[`cooler-nzxt-kraken-x42-x72.md`](../../../specs/sensors/cooler-nzxt-kraken-x42-x72.md)
and for its Kraken 2023 Elite row. The spec asks those questions for
`1E71:170E`; this record observes them on a Kraken Elite (`1E71:300C`) only.
No output or feature report was sent to any device. Report payloads are
recorded raw and not decoded here. It is not a decoding source for any
sensor specification.

## Method

1. PnP properties (`Get-PnpDeviceProperty`) for every present device whose
   instance ID contains `VID_1E71`. No handle is opened.
2. For each HID device interface of `VID_1E71`, `CreateFile` with desired
   access `0` and share `FILE_SHARE_READ | FILE_SHARE_WRITE`, then
   `HidD_GetAttributes`, `HidD_GetNumInputBuffers`, `HidD_GetPreparsedData`,
   `HidP_GetCaps` and `HidP_GetValueCaps`. A zero-access open bypasses the
   I/O manager share-access check, so its success says nothing about the
   share mode another process used.
3. Process and service listing for NZXT CAM.
4. Elevated Sysinternals Handle v5.0 listing of the NZXT device objects.
5. One shared `GENERIC_READ` open of the Kraken Elite collection, closed at
   once.
6. Two runs of a shared `GENERIC_READ` handle held for 30 s with continuous
   reads, while the maintainer watched the CAM Cooling page in the second.

Steps 1–3, 5 and 6 ran as a standard user, step 4 elevated.

## Environment

| Field       | Value                                                                                                                        |
| ----------- | ---------------------------------------------------------------------------------------------------------------------------- |
| Captured at | 2026-12-06, 23:11–23:31 +09:00                                                                                               |
| OS          | Windows 11 Pro 10.0.26300                                                                                                    |
| Baseboard   | NZXT N7 B650E                                                                                                                |
| NZXT CAM    | 4.76.9.72 (Electron 32.1.0), started with `--startup`; two elevated `cam_helper.exe` processes; service `CAMService` running |

## Devices

| USB identity           | Bus-reported description | USB interfaces / driver                                                                                                           | HID top-level collection                                |
| ---------------------- | ------------------------ | --------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------- |
| `1E71:300C` rev `0201` | NZXT Kraken Elite        | Composite (`usbccgp`). `MI_00`: vendor class `FF`, `WINUSB` (MS OS compat ID `MS_COMP_WINUSB`). `MI_01`: HID class `03`, `HidUsb` | One TLC on `MI_01`: usage page `0xFF00`, usage `0x0001` |
| `1E71:2012` rev `0105` | NZXT RGB Controller      | HID class `03`, `HidUsb`, behind a Genesys `05E3:0610` hub                                                                        | One TLC: usage page `0xFF00`, usage `0x0001`            |
| `1E71:201B` rev `0101` | NZXT Motherboard         | HID class `03`, `HidUsb`, on a root hub port                                                                                      | One TLC: usage page `0xFF00`, usage `0x0001`            |

`1E71:2012` and `1E71:201B` appear in no generation inventory of the NZXT
specifications. Their bus-reported descriptions identify them as an RGB
controller and the baseboard's own NZXT device.

## HID capabilities

All three collections opened with zero access while CAM was running.
`HidD_GetNumInputBuffers` returned 32 for each.

| Identity          | Input / Output / Feature report length | Input report IDs                                         | Output (and Feature) report IDs                               |
| ----------------- | -------------------------------------- | -------------------------------------------------------- | ------------------------------------------------------------- |
| `1E71:300C` MI_01 | 64 / 64 / 64                           | `0x11 0x13 0xFF 0x71 0x75 0x31 0x33 0x37 0x39 0xE3`      | `0x10 0x12 0xF2 0xFE 0x70 0x72 0x74 0xE2 0x30 0x32 0x36 0x38` |
| `1E71:2012`       | 64 / 64 / 64                           | `0x11 0x13 0xFF 0x21 0x23 0x25 0x27 0x29 0x2B 0xE3 0xF5` | `0x10 0x12 0x20 0x22 0x24 0x26 0x2A 0xF2 0xFE 0xE2 0xF4`      |
| `1E71:201B`       | 64 / 64 / 64                           | same as `1E71:2012`                                      | same as `1E71:2012`                                           |

Every value cap is 8 bits × 63 on usage page `0xFF00`, so each report is a
report ID byte plus 63 opaque bytes. The descriptor names no fields. Feature
caps repeat the Output report IDs.

## Handles held by CAM

Sysinternals Handle v5.0 (`handle64.exe` from
`https://download.sysinternals.com/files/Handle.zip`, Authenticode signature
valid, Microsoft Corporation), run elevated with `-a -g <device object>`.
Only the Electron renderer process `NZXT CAM.exe` (`--type=renderer`) holds
handles to the NZXT device objects. Neither `cam_helper.exe` nor
`CAMService` holds one.

| Device                   | Handles held by CAM (granted access)                                 |
| ------------------------ | -------------------------------------------------------------------- |
| `1E71:300C` MI_01 HID    | one `FILE_GENERIC_READ`; one `FILE_GENERIC_WRITE \| READ_ATTRIBUTES` |
| `1E71:300C` MI_00 WinUSB | one `FILE_GENERIC_READ \| FILE_GENERIC_WRITE`                        |
| `1E71:2012` HID          | one `FILE_GENERIC_READ`; one `FILE_GENERIC_WRITE \| READ_ATTRIBUTES` |
| `1E71:201B` HID          | one `FILE_GENERIC_READ`; one `FILE_GENERIC_WRITE \| READ_ATTRIBUTES` |

CAM opens each HID collection twice, one handle for reading and one for
writing. Because both handles coexist, the I/O manager share-access rule
implies, in either open order, that the write handle shares read access and
the read handle shares write access. It does not imply whether the read
handle shares read access, which decides whether another reader can open
the collection.

Handle does not report share flags for these handles. The name search mode
prints none, and the per-process file listing (`-p <pid>`), which prints
share flags such as `(RW-)` for disk files, omits the device-object handles
altogether. A handle listing therefore cannot settle the share mode; steps 5
and 6 test it directly.

## Momentary shared read open

At 23:25:32 one `CreateFile` on the `1E71:300C` MI_01 collection with
`GENERIC_READ`, `FILE_SHARE_READ | FILE_SHARE_WRITE`, `OPEN_EXISTING`
succeeded as a standard user. The handle was closed about 0.1 ms later
without `ReadFile` or any write. CAM's read handle therefore admits another
reader.

A screenshot of the CAM Cooling page taken by the maintainer afterwards
still listed the Kraken Elite with Pump 2857 RPM, Fan 1190 RPM and Liquid
Temperature 32°, with no disconnection shown.

## Held shared read handle

A standard user held one `GENERIC_READ`, `FILE_SHARE_READ |
FILE_SHARE_WRITE`, overlapped handle on the `1E71:300C` MI_01 collection
for 30 s and issued back-to-back 65-byte reads. No output or feature report
was sent. Raw reports of both runs are in
[`2026-12-06-nzxt-kraken-elite-windows-hid-reports.txt`](2026-12-06-nzxt-kraken-elite-windows-hid-reports.txt).

| First two bytes | Run 1 (23:28:02–23:28:32), count / interval | Run 2 (23:30:23–23:30:53), count / interval | Distinct payloads, run 1 |
| --------------- | ------------------------------------------- | ------------------------------------------- | ------------------------ |
| `75 02`         | 30 / 1.000 s avg, range 0.972–1.027 s       | 30 / 1.000 s avg, largest gap 1.101 s       | 25                       |
| `FF 01`         | 60 / two per second                         | 58 / largest gap 1.339 s                    | 2                        |
| `37 01`         | 30 / 1.006 s avg                            | 30 / 1.013 s avg                            | 1                        |
| `37 02`         | 30 / 1.007 s avg                            | 30 / 1.016 s avg                            | 1                        |
| `11 02`         | 1                                           | 1                                           | 1                        |

- Bytes 2–9 of every report equal the USB serial number shown in the
  device instance ID (`USB\VID_1E71&PID_300C\<serial>`). The serial is
  redacted in the raw file.
- In the `FF 01` reports, byte 14 is `72` and byte 15 alternates between
  `01` and `02`.
- Only the `75` reports changed content over time. Report ID `0x75` is the
  input partner of output report ID `0x74`, which this reader never sent,
  so these are responses to requests that CAM sends about once a second.
- During run 2 the maintainer watched the CAM Cooling page and reports that
  Pump, Fan and Liquid Temperature kept updating for the whole 30 s. CAM's
  renderer process was responding after both runs.

## What this answers

For `1E71:300C` on this machine:

- Open question 2 (collection layout): one vendor-defined TLC with 64-byte
  reports and the report IDs above. A standard user can open it for reading
  while CAM holds it.
- Open question 1, share mode: CAM's read handle admits another reader.
  Neither a momentary open nor a read handle held for 30 s with continuous
  reads disturbed CAM's device traffic or its display.
- Open question 3: a second reader receives the input reports, including
  the status responses to CAM's requests, without sending anything.

## What this does not answer

- Whether the device sends any input report while CAM is not running.
- The layout of the `0x75` payload. Decoding belongs to the spec-author
  role.
- The pump and fan duty the cooler keeps after CAM loses its connection.
- Whether a status request sent by another program changes pump, fan,
  lighting or LCD state.
- The role of the WinUSB interface `MI_00`.
- Other CAM versions, other NZXT generations, and handles held longer
  than 30 s.
