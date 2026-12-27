# Spec: Thermal Grizzly WireView Pro II external power monitor

| Field | Value |
| --- | --- |
| Revision | 1 |
| Status | Draft — not implementation-ready |
| Scope | Read-only measurements of the Thermal Grizzly WireView Pro II, an inline 12V-2x6 adapter that measures the current and voltage on each of the six +12 V pins, total current and power, and four temperatures. Records the device's USB identity and transport (a USB CDC ACM virtual serial port), its query-and-reply protocol and frame, exclusive access on Windows and Linux, and three candidate read paths: Windows direct serial, Linux direct serial, and a Linux out-of-tree hwmon endpoint fed by a third-party daemon. Every path is Unsupported in this revision. Blockers B1 to B4 say what each needs. No configuration, display, fault-clear, calibration, flash, reset, bootloader or firmware command is in scope on any path. Every #2533 target gets a disposition in the Model inventory. |
| Issue phase | [#2533](https://github.com/shm11C3/HardwareVisualizer/issues/2533) (parent [#2510](https://github.com/shm11C3/HardwareVisualizer/issues/2510)) |

Thermal Grizzly publishes no description of the device's USB protocol.
Its datasheets and on-device guide give the measured quantities, the
connectors and the firmware-update role of the USB-C port. The protocol
facts below come from implementations and are tagged as leads. The
copyleft ones are `lead-only (copyleft)` under
[ADR 0023](../../adr/0023-copyleft-derived-facts-for-experimental-scopes.md).
The non-copyleft ones are `lead (non-copyleft implementation)`, and
Open question 1 asks how much weight they may carry. Unlike the
[NZXT Kraken](cooler-nzxt-kraken-x42-x72.md) and
[Corsair PSU](psu-corsair-hxi-rmi-linux-hwmon.md) specifications, no
in-tree kernel driver exists for this device. Every direct read path
therefore has the application itself write query bytes to the device.

## Sources

| ID | Source | Notes |
| --- | --- | --- |
| P1 | Thermal Grizzly, [*WireView Pro II* technical data sheet](https://www.thermal-grizzly.com/media/3a/19/12/1767867542/TG_Datasheet_WV-P-2_EN_TGU20260106.pdf), revision code TGU20260106, 2 pages, file SHA-256 `784f9fd88165a6d3c797f80acccb85c2171e3fcd31b10eface2ee73288d9b196` | Primary. p. 1: current measured per pin and wire of the 12V-2x6 connector as well as in total; currents (A), voltages (V), temperatures (°C) and power (W) measured continuously; display warning and audible alarm when a threshold is exceeded; optional system shutdown through the splitter cable; connectors USB-C, 2 × 2-pin 10k NTC temperature sensor, 2-pin motherboard power button; measurement tolerance ±4 %; "USB-C for user-performed firmware updates"; USB-C to USB 2.0 adapter cable for internal PC integration; temperature monitoring at the connector input and output; two external 10k NTC sensors; automatic data logging; item numbers TG-WV-P2-H19N and TG-WV-P2-H19R. p. 2: standalone use and configuration without a software connection. |
| P2 | Thermal Grizzly, [*WireView Pro II* technical data sheet](https://www.thermal-grizzly.com/media/58/b6/71/1783417645/TG_Datasheet_WV-P2_EN_TGU20260706.pdf), file name revision code TGU20260706, file SHA-256 `1f67540e3d9c145093619f729d413a08463bddec918ce27ea8c5a07ff5dbadc2` | Primary. Same feature list as P1. Adds item numbers TG-WV-P2-H19R-W, TG-WV-P2-H19N-W (white) and TG-WV-P2-H19W (Wired, with a permanently attached 40 cm 12V-2x6 cable) and a 60 cm USB-C to USB 2.0 internal cable. |
| P3 | Thermal Grizzly, [*WireView Pro II Wired* technical data sheet](https://www.thermal-grizzly.com/media/87/a7/c2/1783063400/TG_Datasheet_WV-P2-W_EN_TGU20260511.pdf), file name revision code TGU20260511, file SHA-256 `949dced139bf2f02d627d0a7bdda0a798a5f16de0c637edb32e8ac37f87032dd` | Primary. The Wired variant has the same USB-C connector, sensor connectors and ±4 % tolerance as P1. |
| P4 | Thermal Grizzly, [*WireView Pro II Overview – Firmware v01*](https://www.thermal-grizzly.com/media/8d/f8/3f/1767378377/WireViewProII_Guide_EN_v01.pdf) (title `WireViewProII_Guide_EN_v01`), 6 pages, file SHA-256 `b29a5760040ce9e2ed60d6dae28c479289be3f77fff810983c151fcadd82e90b` | Primary. p. 2: the device detects the 12V-2x6 cable kind (150 W, 300 W or 600 W) and shows power draw over the 12V-2x6 connector and per-pin current. p. 3: the average voltage of the 12V-2x6 cable. p. 4: total current is the combined current of the six 12 V pins. p. 5: IN and OUT are PCB sensors at the input and output connector; TS1 and TS2 need external sensors plugged into the device. p. 6: the status page shows whether a USB connection was detected; limits trigger the alarm after 10 s; the log interval stores values in built-in memory. |
| P5 | Thermal Grizzly, [*New: Software and First Firmware Update for WireView Pro II*](https://www.thermal-grizzly.com/en/blog/new-software-and-first-firmware-update-for-wireview-pro-ii), blog post dated 12 February 2026 | Primary. Software 1.0.5 is the first public software suite, Windows only and portable, and its use is optional. Linux integration is under development. Firmware v03, bundled with the software, enables full software control, which the preinstalled firmware did not allow. Flashing resets all settings. |
| P6 | Thermal Grizzly, *WireView Pro II Software Beta 1.0* instructions, 1 page, retrieved from a [ComputerBase forum attachment](https://www.computerbase.de/forum/attachments/wireviewpro-ii_softwarebeta_en_v01-pdf.1693390/), file SHA-256 `ca677dff8e6bb4f797afa5aa1d0d94afd9d7b351f7aea1f5239d98fa31cf9eda` | Vendor-authored, mirrored by a third party. The firmware update needs a DFU driver for a device that appears as "DFU in FS Mode". The software can export sensor values to HWiNFO. |
| P7 | Thermal Grizzly, [*WireView GPU* data sheet](https://www.thermal-grizzly.com/media/75/91/9c/1708697851/TG_Datasheet_WV_EN_TGU20240223.pdf) (SHA-256 `c872af939ab4bb4530d95749cf973aef52591cd0a40a3f04bbce05f5b7f1a6bc`) and [*WireView Pro GPU* data sheet](https://thermal-grizzly.com/media/6b/8d/d9/1727442249/TG_Datasheet_WVPro_EN_TGU20240927.pdf) (TGU20240927, SHA-256 `2aeb87d9f7b7d1321b131bae907676049495ab16c6459645ae86bf42feaf4fe9`), technical data tables | Primary. Both earlier generations list an OLED display and a "Data connector: 4-pin header", and no USB connector. Item numbers TG-WV-P18N/R, P28N/R, P38N/R, H1N/R, P38H1N/R (WireView GPU) and TG-WV-P-H1N/R (WireView Pro GPU). |
| M1 | Microsoft, [CreateFileW function](https://learn.microsoft.com/en-us/windows/win32/api/fileapi/nf-fileapi-createfilew), section "Communications Resources" (page dated 2022-08-16) | Primary. A communications resource such as a COM port must be opened with share mode zero (exclusive access). |
| M2 | Microsoft, [USB Serial Driver (Usbser.sys)](https://learn.microsoft.com/en-us/windows-hardware/drivers/usbcon/usb-driver-installation-based-on-compatible-ids) (page dated 2025-06-11) | Primary. Windows loads the in-box `Usbser.sys` for devices with compatible ID `USB\Class_02&SubClass_02`. |
| M3 | Linux man-pages 6.19, [`TIOCEXCL(2const)`](https://man7.org/linux/man-pages/man2/TIOCEXCL.2const.html), 2026-02-08 | Primary. In exclusive mode further opens of a terminal fail with `EBUSY`, except for a process with `CAP_SYS_ADMIN`. The page states no effect on descriptors that are already open. |
| M4 | ModemManager, [*Port and device detection*](https://modemmanager.org/docs/modemmanager/port-and-device-detection/) | Primary for ModemManager. It probes candidate TTY control ports with AT commands (and other protocols). From 1.14.0 the default strict filter limits probing to ports it considers likely modems, including checks on `cdc-acm` interfaces. Devices and ports can be excluded with udev tags. |
| M5 | USB Implementers Forum, *Universal Serial Bus Communications Class Subclass Specification for PSTN Devices*, revision 1.2, §6.3.10 SetLineCoding and §6.3.12 SetControlLineState | Primary. Opening and configuring a CDC ACM port sends class requests. SetControlLineState carries DTR (bit D0) and carrier control (bit D1, corresponding to RS-232 RTS). |
| U1 | Linux Hardware Database, [USB `0483:5740`](https://linux-hardware.org/?id=usb:0483-5740), retrieved 2026-11-29 | Independent observation. The ID is listed as STMicroelectronics "STM32 Virtual ComPort", class `02-02-01`. The listed name is "Betaflight - AXISFLYINGF745AIO", a flight controller, not a WireView. |
| L1 | LibreHardwareMonitor at commit [`2808d80564b6`](https://github.com/LibreHardwareMonitor/LibreHardwareMonitor/tree/2808d80564b6761e1b01f42fabfd966ed695fcbc/LibreHardwareMonitorLib/Hardware/PowerMonitor), MPL-2.0: `Hardware/PowerMonitor` (`WireViewPro2.cs` blob `1728a3af604b4077602a7cd81c0f55d241c6caa8`, `SharedSerialPort.cs` blob `9a257abd252ee624f667a50d8ec06b181299ae7b`, `PowerMonitorGroup.cs` blob `9fc2fa27fb39360e5d740b15aadcb1ec0079c961`), `Interop/PowerMonitor` (`WireViewPro2Enums.cs` blob `416104433bfdda60f991fb12ad888a42a9d710e6`, `WireViewPro2Structures.cs` blob `5118eb70bed9ecedda2c48ef4a1ce0094f927264`, `DeviceData.cs` blob `b0921d4df33f0aa9c7fc0fb5b4710b8f2d01ee54`, `Stm32PortFinder.cs` blob `eefef6511f31aa0d50ee2cbdd3327426a3749899`) and `Hardware/Mutexes.cs` blob `3fdd5b8c1d15749c54f7c00c51128cbe7f17e165`. Pull request [#2261](https://github.com/LibreHardwareMonitor/LibreHardwareMonitor/pull/2261) points at V1 as the reference for newer firmware. | **lead-only (copyleft)**: Windows only. It enumerates Ports-class devices whose hardware ID contains `VID_0483` and `PID_5740`, then for each port: the greeting, the identity reply `EF 05`, the command byte values, the sensor frame layout and scaling, the 115200 8N1 line settings, a 1000 ms reply timeout, one port open and close per command, and the named mutex `Global\Access_USB_Sensors` taken for each open with a 500 ms wait. Fan RPM is estimated from the configured fan curve, not measured. Total current and total power are computed from the pin values instead of the frame's total fields. |
| L2 | `emaspa/wireview-hwmon` at commit [`6fb3a8f7b846`](https://github.com/emaspa/wireview-hwmon/tree/6fb3a8f7b8463cf4c3f989dd86f0925da83b81d7), version 1.9.0, GPL-3.0 repository; kernel module SPDX GPL-2.0: `README.md` blob `bf432625abc5272784caf3f1b2a5d38bf091667d`, `99-wireview-hwmon.rules` blob `78eef98ce05e5bc5cfe0d0150055d4a6e424892b`, `wireviewd.c` blob `137703b8c40c0bc6091ccea31a8c2b7783755f32`, `wireview_hwmon.c` blob `f98e7a16b1636224300353854a9d0c609dceef06` | **lead-only (copyleft)**: Linux. Product IDs `0x05` (WireView Pro II) and `0x06` (Noctua Edition, same protocol, frame and configuration); `0x07` and `0x08` are WireView II devices with a 104-byte frame that it does not drive. The daemon never uses the greeting. At connect it reads the identity, unique ID, build and configuration-version replies, then polls the sensor query. The device sends its greeting when the port is opened. The daemon puts the tty into exclusive mode. The protocol has no framing or checksum, and the daemon rejects frames by a sanity check. Absent external probes report values outside −40.0 to 200.0 °C. The fault log latches until a separate clear command. The out-of-tree hwmon module ABI is in Linux out-of-tree hwmon endpoint (facts). The udev rule excludes the device from ModemManager and leaves the tty in the distribution's serial group. |
| V1 | `ElmorLabs-ThermalGrizzly/WireViewDeviceLib` at commit [`8032ae32ad78`](https://github.com/ElmorLabs-ThermalGrizzly/WireViewDeviceLib/tree/8032ae32ad78260e9260f79b592b9d0ac3c18e2f) (2026-09-29), no license file: `Device/SharedSerialPort.cs` blob `e86321d999a73b03ae1b6aa02b4358d77a6d6c60`, `Device/WireViewBasicDevice.cs` blob `bf37fa53e06b84d90f6ac9598bc043bce133daf5`, `Device/DeviceAutoConnector.cs` blob `bf6d90dd1d38123091cada6d957c60d02d7759fd`, `Device/WireViewPro2Device.cs` blob `3517e82a5d5044efb05536cc147a0fbe332895aa`, `Device/WireViewPro2Device.Protocol.cs` blob `b143098de2a64542322f03587f478df29be0f1ca`, `Device/WireViewPro2Device.SpiFlashAssets.cs` blob `0d33fe4ff300ba33eee8c85d88a5842a5bffbb5a`, `Device/WireViewPro2NoctuaDevice.cs` blob `6fb4d26833f58f1a24e357d133e5ca61c99f2e74` | **lead (non-copyleft implementation)**. The GitHub organization name suggests a vendor-side author. Thermal Grizzly does not link it and the organization is unverified (Open question 1). Identity is checked with no data byte: assert RTS, read up to 64 bytes within 100 ms, require the prefix `Thermal Grizzly WireView`, and only then send the identity query. Product `0x05` WireView Pro II, `0x06` Noctua Edition (same greeting), `0x07` WireView II, `0x08` WireView II Phanteks Edition. One port open and close per transaction under `Global\Access_USB_Sensors` (2000 ms wait). Display updates are paused only around large flash transfers, and a resume is sent at connect. The poll interval is clamped to 100–5000 ms, default 1000 ms. The averaging window defaults to 1417 ms, with longer options from firmware v05. |
| V2 | `ElmorLabs-ThermalGrizzly/WireViewPro2-Python` at commit [`b66824844ad9`](https://github.com/ElmorLabs-ThermalGrizzly/WireViewPro2-Python/tree/b66824844ad91c8290d052c93e222aeaabfabfbb), MIT, `wireview-pro-2.py` blob `e345b57460c5285cf905690e6b9bdbaa1bf370f8` | **lead (non-copyleft implementation)**, same organization as V1. A sample that reads the device through `0483:5740` at 115200 baud, with the same frame layout and units as L1. It toggles DTR, not RTS, for the greeting, and sends the display resume command after connecting. |
| N1 | `Gustav0ar/wireview-pro-ii` [`docs/protocol.md`](https://github.com/Gustav0ar/wireview-pro-ii/blob/3a37e5cec2a26645d4ad4ee202d4b225128b2a39/docs/protocol.md) at commit `3a37e5cec2a2`, MIT, file SHA-256 `42b310c745ae93e0ffc2a7204fbcacafc05cce1d6fbf9c84ca2cd933447a764a` | Consulted, **not relied on**. It calls itself a "recovered" protocol from a driver and does not say how it was recovered. No fact in this document rests on it. |
| N2 | [`twolven/wireview-monitor`](https://github.com/twolven/wireview-monitor/tree/21662d7663643353e53df625ab85138139e2015c) README at commit `21662d766364` (MIT) and [`VolterMort/WireViewPro2_MSIAB`](https://github.com/VolterMort/WireViewPro2_MSIAB) README (MIT) | Third-party statements, non-normative. Only one program can own the serial port, users must close the official application first, and port sharing with it is not implemented. |

## Model inventory

Each row is keyed by what the device reports about itself over USB.
Product names and item numbers are evidence. They never select a path.

| Target | Identity | Host interface | Disposition in this revision |
| --- | --- | --- | --- |
| WireView Pro II Normal and Reverse (TG-WV-P2-H19N, -H19R) | USB `0483:5740` CDC ACM. Identity reply bytes 0–1 `EF 05` (L1, L2, V1, V2). | USB-C (P1, P2) | Candidate scopes W1 and L3. Unsupported until B1 and B2 are resolved. |
| WireView Pro II white (TG-WV-P2-H19N-W, -H19R-W) | USB-C present (P2). Identity reply not observed. | USB-C | Covered by the W1 and L3 rows if it answers `EF 05`; the name is evidence only. Not observed (Open question 7). |
| WireView Pro II Wired (TG-WV-P2-H19W) | USB-C present (P2, P3). Identity reply not observed. | USB-C | Covered by the W1 and L3 rows if it answers `EF 05`; the name is evidence only. Not observed (Open question 7). |
| WireView Pro II Noctua Edition | Identity reply `EF 06`. Same greeting, frame and configuration as `EF 05` (L2, V1). | USB-C | Covered by the W1 and L3 rows. Evidence for the shared frame is lead-only (L2) and non-copyleft (V1). |
| WireView II and WireView II Phanteks Edition | Identity reply `EF 07` and `EF 08` (L2, V1). Their sensor frame differs (104 bytes, L2) and is not stated here. | USB (L2, V1) | Unsupported. Follow-up: state the frame layout in a later revision. The identity reply is read, but no sensor query is sent to these devices. |
| WireView GPU (first generation, 8-pin PCIe and 12VHPWR variants) | No USB interface (P7). | 4-pin data header with no published host protocol (P7) | Unsupported. Nothing to read from the host. |
| WireView Pro GPU (TG-WV-P-H1N, -H1R) | No USB interface (P7). | 4-pin data header with no published host protocol (P7) | Unsupported. Nothing to read from the host. |
| Linux out-of-tree `wireview_hwmon` endpoint fed by `wireviewd` (L2) | hwmon name `wireview` or `wireview<N>` | sysfs | Candidate scope L1. Unsupported until B3 is decided by the maintainer. |
| Thermal Grizzly software's export to HWiNFO (P6), HWiNFO, HWMonitor and LibreHardwareMonitor | Not a device identity | Another monitor's output | Rejected. Reading another monitor's output at runtime was rejected by the maintainer ([ADR 0023](../../adr/0023-copyleft-derived-facts-for-experimental-scopes.md), Alternatives). |
| macOS | — | — | Unsupported. Not researched in this revision. |

## Detection

No runtime condition is authorized by this revision. The table lists
the gates each candidate would need, so that the blockers below are
precise.

| Condition | Gate kind | Candidate | Source |
| --- | --- | --- | --- |
| A present Ports-class device (Windows) or `ttyACM` device (Linux) whose USB vendor and product are `0483` and `5740` | mechanism, necessary but not sufficient: the ID is STMicroelectronics' generic virtual COM port and is shared with unrelated devices | W1, L3 | L1, L2, V1, U1 |
| The device answers a greeting that starts with ASCII `Thermal Grizzly WireView` after RTS is asserted, with no data byte written | mechanism: proves the Thermal Grizzly protocol before any data byte is sent. Needs B1 decided. | W1, L3 | V1; L1, L2 corroborate the greeting |
| The identity query `0x01` returns exactly 3 bytes, byte 0 = `0xEF` and byte 1 = `0x05` or `0x06` | mechanism: selects the 100-byte sensor frame | W1, L3 | L1, L2, V1, V2 |
| The sensor query `0x04` returns exactly 100 bytes that pass the frame checks in Read procedure | mechanism (frame validity) | W1, L3 | L1, L2, V1, V2 |
| Per channel, the value is inside its admitted range | mechanism (plausibility) | W1, L3, L1 | P1, P4, [ADR 0011](../../adr/0011-experimental-sensor-enablement.md) |
| An hwmon device whose `name` is `wireview` or `wireview<N>`, whose `device` link resolves to platform device `wireview_hwmon` or `wireview_hwmon.<N>` bound to driver `wireview_hwmon`, with the labels in Linux out-of-tree hwmon endpoint | mechanism: the out-of-tree module's ABI | L1 | L2 |

The product name, item number, firmware version byte, build string,
UID, USB serial number, COM port number, `ttyACM` number and `hwmonN`
number are evidence identities or session enumeration details. None of
them gates a read ([ADR 0031](../../adr/0031-runtime-sensor-gates-follow-hardware-mechanism.md)).

| Scope | Status | Default enablement |
| --- | --- | --- |
| W1: Windows direct serial on a COM port proven to be a WireView Pro II or Noctua Edition: pin voltages and currents, total current, average voltage, device-reported total power, IN and OUT connector temperatures, TS1 and TS2 | Lead-only L1: port enumeration, identity reply, command bytes, frame layout and scaling, line settings, timeout, mutex name. Lead-only L2: frame layout, Noctua product ID, absent-probe range, no framing or checksum. Non-copyleft V1: RTS-only greeting check, mutex use by the vendor-side library, one open per transaction. Primary P1, P4: what is measured and where. No device capture and no hardware observation exist. | Unsupported. Blocked by B1 and B2. |
| L3: Linux direct serial through `cdc_acm` on the same proven device | Everything in W1, plus B4. | Unsupported. Blocked by B1, B2 and B4. |
| L1: Linux out-of-tree `wireview_hwmon` endpoint | Lead-only L2 for the whole ABI. The application would read sysfs only and cause no device traffic. The values come from a third-party root daemon. | Unsupported. Blocked by B3. |
| Fan duty, device supply voltage, cable capability, fault status and fault log | Present in the frame (L1, L2, V1). Fan duty is a commanded output, not a measured speed. RPM is not reported, and L1 estimates it from the fan curve. | Not read in any candidate. |
| Per-pin power field | Present in the frame (L1, L2, V1). L1 and L2 ignore it and compute voltage × current instead. Its semantics are not stated (Open question 3). | Not read in any candidate. |
| WireView II, WireView II Phanteks Edition | See Model inventory. | Unsupported. |

## Transport (facts)

| Item | Fact | Source |
| --- | --- | --- |
| USB identity | `0483:5740`, STMicroelectronics "STM32 Virtual ComPort", CDC ACM class `02-02-01`. The same ID is used by unrelated STM32 products, for example a Betaflight flight controller. | L1, L2, V1, V2, U1 |
| Windows driver | In-box `Usbser.sys`, loaded by compatible ID `USB\Class_02&SubClass_02`. The device appears as a COM port. | M2; L1, V1 (COM port) |
| Linux driver | `cdc_acm`; the device appears as `/dev/ttyACM<n>`. The distribution's serial group owns the node by default (for example `dialout` or `uucp`). | L2 |
| Firmware update mode | The device re-enumerates as an STM32 DFU device ("DFU in FS Mode", `0483:DF11`). | P6; L2 (product ID) |
| Line settings | 115200 baud, 8 data bits, no parity, 1 stop bit, no flow control | L1, L2, V1, V2 |
| Framing | None. A request is one command byte, optionally followed by parameter bytes. The reply is a fixed number of raw bytes with no header, length or checksum. A host that reads too few or too many bytes desynchronizes the stream until the next input purge. | L1, L2, V1 |
| Reply timeout | Every implementation waits up to 1000 ms for a reply. | L1, L2, V1, V2 |
| Greeting | When RTS is asserted, the device sends the ASCII greeting `Thermal Grizzly WireView Pro II` followed by NUL (32 bytes) for the Pro II and the Noctua Edition. V1 checks only the prefix `Thermal Grizzly WireView` and recognizes all four products through it before it reads the identity reply. On Linux, opening the port makes the device send it. | L1, L2, V1 |
| Windows sharing | A COM port is opened with share mode zero (exclusive access). While one process holds it, other opens fail. | M1 |
| Linux sharing | A tty can be opened by several processes unless exclusive mode is set; then other opens fail with `EBUSY` except with `CAP_SYS_ADMIN`. The L2 daemon sets exclusive mode on every poll. | M3, L2 |
| Cross-process convention (Windows) | The vendor-side library (V1) and LibreHardwareMonitor (L1) open the port only for one transaction and hold the named mutex `Global\Access_USB_Sensors` while it is open. V1 waits up to 2000 ms for it and L1 up to 500 ms. | L1, V1 |
| ModemManager (Linux) | ModemManager can probe CDC ACM ports with AT commands. L2 says it probes this device for about 30 seconds, holds the port and sends bytes the device does not expect, and excludes it with udev tags. | M4, L2 |

## Command byte values (facts)

The device interprets every received byte as a command or as a
parameter of the preceding command. Only the two queries marked
"candidate" are needed by any read path in this document.

| Byte | Meaning | Reply | Changes device state | Source |
| --- | --- | --- | --- | --- |
| `0x00` | Greeting request | 32 bytes | No | L1, V2 |
| `0x01` | Identity query (candidate) | 3 bytes: vendor `0xEF`, product, firmware version | No | L1, L2, V1, V2 |
| `0x02` | Unique ID query | 12 bytes | No | L1, L2, V1, V2 |
| `0x03` | Device data query | Not stated | Not stated | L1, V2 |
| `0x04` | Sensor query (candidate) | 100 bytes, layout below | No: the fault log is cleared only by `0x0E` | L1, L2, V1, V2 |
| `0x05` | Configuration query | 72, 74 or 96 bytes by configuration version | No | L1 |
| `0x06` | Configuration write | None | Yes | L1, V1 |
| `0x07` / `0x08` | Calibration read / write | Not stated | `0x08`: yes | L1, V2 |
| `0x09` / `0x0A` / `0x0B` | Flash page write / page read / sector erase | Not stated | `0x09`, `0x0B`: yes | L1, V1 |
| `0x0C` | Display command with one parameter byte (screen select, pause or resume updates) | None | Yes (display) | L1, V1, V2 |
| `0x0D` | Build information query | 68 bytes | No | L2, V2 |
| `0x0E` | Fault clear with four parameter bytes | None | Yes | L1, L2, V2 |
| `0xF0` | Reset | — | Yes | L1, V2 |
| `0xF1` | Enter bootloader | — | Yes | L1, L2, V2 |
| `0xF2` | Non-volatile memory command: four fixed guard bytes, then an operation byte | — | Yes | L1, L2 |
| `0xFF` | No operation | — | No | L1, V2 |

## Sensor frame (facts)

Reply to `0x04`: 100 bytes, little-endian, natural alignment with
4-byte packing, padding bytes zero. Source for every row: L1, L2, V1,
V2. Meanings in the last column also rest on P1 and P4 where cited.

| Offset | Size | Type | Content | Units / encoding |
| --- | --- | --- | --- | --- |
| 0 | 2 | signed 16 | IN temperature: PCB sensor at the input 12V-2x6 connector (P4 p. 5) | 0.1 °C |
| 2 | 2 | signed 16 | OUT temperature: PCB sensor at the output 12V-2x6 connector (P4 p. 5) | 0.1 °C |
| 4 | 2 | signed 16 | TS1: first external 10k NTC probe (P1 p. 1, P4 p. 5) | 0.1 °C; an absent probe reads outside −40.0 to 200.0 °C (L2) |
| 6 | 2 | signed 16 | TS2: second external probe | as TS1 |
| 8 | 2 | unsigned 16 | Device supply voltage | mV |
| 10 | 1 | unsigned 8 | Fan duty | percent, 0–100 |
| 11 | 1 | — | Padding | 0 |
| 12 + 12 × k (k = 0…5) | 2 | signed 16 | Pin k + 1 voltage | mV |
| 14 + 12 × k | 2 | — | Padding | 0 |
| 16 + 12 × k | 4 | unsigned 32 | Pin k + 1 current | mA |
| 20 + 12 × k | 4 | unsigned 32 | Pin k + 1 power field (not read; Open question 3) | mW |
| 84 | 4 | unsigned 32 | Total power | mW |
| 88 | 4 | unsigned 32 | Total current: combined current of the six 12 V pins (P4 p. 4) | mA |
| 92 | 2 | unsigned 16 | Average voltage of the 12V-2x6 cable (P4 p. 3) | mV |
| 94 | 1 | unsigned 8 | Detected cable capability (P4 p. 2) | 0 = 600 W, 1 = 450 W, 2 = 300 W, 3 = 150 W |
| 95 | 1 | — | Padding | 0 |
| 96 | 2 | unsigned 16 | Active fault bits | bit 0 chip over-temperature, 1 probe over-temperature, 2 total over-current, 3 per-wire over-current, 4 over-power, 5 current imbalance |
| 98 | 2 | unsigned 16 | Latched fault log | same bits, latched until `0x0E` |

What the device measures, from the primary sources:

- Only the current through its own 12V-2x6 connector, per pin and in
  total, and the voltage on that connector (P1 p. 1, P4 pp. 2–4).
  Power the graphics card draws through any other path, such as the
  PCIe slot, is not measured.
- Measurement tolerance ±4 % (P1 p. 1, P3).
- IN and OUT are on the device's PCB at its two connectors; TS1 and TS2
  are wherever the user placed the external probes (P1 p. 1, P4 p. 5).

## Candidate read procedure (W1, Windows)

This procedure is the target of blockers B1 and B2. It is not
authorized for implementation in this revision.

1. Enumerate present Ports-class devices whose hardware IDs contain
   `VID_0483` and `PID_5740`, and take each one's COM port name.
   (L1, V1)
2. For each port not yet proven in this session, and not already
   rejected since its device arrived:
   1. Open or create `Global\Access_USB_Sensors` and wait at most
      500 ms for it. If it is not acquired, skip this port for this
      sample.
   2. Open the port exclusively. If the open fails because another
      process holds it, release the mutex and report Unavailable for
      this sample. Never retry in a loop.
   3. Set 115200 8N1, DTR and RTS deasserted, and purge input.
   4. Assert RTS, collect at most 64 bytes until 100 ms pass without a
      byte, then deassert RTS. (V1)
   5. If the bytes do not start with `Thermal Grizzly WireView`, close
      the port, release the mutex and mark the port rejected until its
      device is removed and arrives again. Write no data byte to it.
   6. Purge input, write `0x01`, read exactly 3 bytes within 1000 ms.
      Byte 0 `0xEF` with byte 1 `0x05` or `0x06` proves the port. Any
      other reply rejects it as in step 5.
   7. Close the port and release the mutex.
3. Per sample and per proven port: take the mutex as in step 2.1, open
   the port as in step 2.2, purge input, write `0x04`, read exactly
   100 bytes within 1000 ms, close the port and release the mutex. The
   port is held for one transaction only.
4. A timeout, short reply or failed frame check makes every channel of
   that device Unavailable for the sample. After two consecutive
   failures, forget the proof and repeat step 2 at the next sample.
5. Frame checks (product policy; the protocol has no checksum, L2):
   all padding bytes are zero, fan duty ≤ 100, supply voltage ≤ 6.0 V,
   each pin voltage between −1.0 V and 20.0 V, and each pin current
   ≤ 60 A. A frame that fails any check is discarded whole.
6. Decode and admit each channel (product policy under ADR 0011):

   | Channel | Decode | Admitted range (inclusive) | Basis |
   | --- | --- | --- | --- |
   | Pin 1–6 voltage | mV ÷ 1000 → V | 0 to 15.0 V | Nominal +12 V connector (P1); 0 V while the PSU rail is off is a real reading |
   | Pin 1–6 current | mA ÷ 1000 → A | 0 to 60 A | Frame check bound |
   | Total current | mA ÷ 1000 → A | 0 to 360 A | Six pins at the frame check bound |
   | Average voltage | mV ÷ 1000 → V | 0 to 15.0 V | As pin voltage |
   | Total power | mW ÷ 1000 → W | 0 to 2500 W, and within 10 % or 5 W (whichever is larger) of Σ pin voltage × pin current of the same frame | Open question 2. The comparison only validates the field; the sum is never published. |
   | IN, OUT, TS1, TS2 | 0.1 °C × value → °C | −40.0 to 125.0 °C | Below −40.0 °C is an absent probe (L2); the upper bound follows the existing motherboard temperature policy |

   A value outside its range is omitted for that sample. An absent
   external probe is Unavailable, not an error.
7. Cadence: sample at most once per second per device, and only while
   the readings are requested (visible, or an explicit background
   consumer). V1 polls once per second by default, and the default
   averaging window is 1417 ms (V1). Faster sampling adds port
   contention without new information.

## Candidate read procedure (L3, Linux direct serial)

Same as W1, with these differences. A `ttyACM` device is selected
when its USB parent reports `idVendor` `0483` and `idProduct` `5740`.
Opening the tty makes the device send its
greeting (L2), so RTS is not toggled. On every open, including the
per-sample open of step 3, first collect at most 64 bytes until 100 ms
pass without a byte, and only then purge input. In step 2 these bytes
are the greeting checked in step 2.5, and step 2.3 does not purge before
they are collected. In step 3 they are discarded before `0x04` is
written. No named mutex exists. Set exclusive mode
only for the duration of one transaction and clear it before closing.
Exclusive mode refuses only later opens (M3). It does not show that no
other process already has the tty open (B4).
An open that fails with `EBUSY` or `EACCES` is Unavailable.

## Linux out-of-tree hwmon endpoint (facts, scope L1)

All facts in this section are **lead-only (copyleft)** L2, version
1.9.0. The module is not in the Linux kernel. It is installed through
DKMS packages (Ubuntu PPA, Fedora COPR, AUR, NixOS flake) together with
the root daemon `wireviewd`, which reads the device over the serial port
and writes each frame to the module through `/dev/wireview-hwmon`.

| Attribute | Label | Content | Units |
| --- | --- | --- | --- |
| `in0_input`–`in5_input` | `Pin 1`–`Pin 6` | Pin voltage from the frame | mV |
| `in6_input` | `Average` | Average voltage from the frame | mV |
| `in7_input` | `Vdd` | Device supply voltage | mV |
| `curr1_input`–`curr6_input` | `Pin 1`–`Pin 6` | Pin current from the frame | mA |
| `curr7_input` | `Total` | Total current from the frame | mA |
| `power1_input` | `Total` | Σ pin mV × pin mA, computed by the daemon, not the frame's total power | µW |
| `power2_input`–`power7_input` | `Pin 1`–`Pin 6` | Pin mV × pin mA, computed by the daemon | µW |
| `temp1_input`–`temp4_input` | `Onboard In`, `Onboard Out`, `External 1`, `External 2` | Frame temperature × 100; `ENODATA` when the raw value is outside −40.0 to 200.0 °C | m°C |
| `energy1_input` | `Total` | Daemon-integrated energy since the daemon started | µJ |
| `serial`, `uid`, `label` | — | Identity set by the daemon; `ENODATA` until set | text |

- The `power` and `energy` attributes are computed by the daemon, not
  taken from the frame. Under Attribution and presentation L1 does not
  read them.
- Every attribute is mode `0444`. Reading causes no device traffic; the
  module serves the last frame the daemon wrote.
- Every input read returns `ENODATA` before the first frame and when the
  last frame is more than 5000 ms old.
- Instance 0 (`wireview`, platform device `wireview_hwmon`) exists from
  module load, with or without a device. Instances `wireview<N>` exist
  while the daemon has a device bound to index N.
- The daemon polls once per second by default, holds the tty in
  exclusive mode, discards frames that fail its sanity check, and
  publishes a fault bit only when two consecutive frames carry it.

## Blockers

- **B1. Identity on a shared generic USB ID (W1, L3).** `0483:5740` does
  not identify a WireView (U1). Proving the device costs a
  host-to-device request on every matching port. The RTS greeting check
  (V1) sends no data byte, but it still opens the port, sets the line
  coding and changes the control-line state (M5) of every STM32 virtual
  COM port present, including unrelated devices such as flight
  controllers. Two ways to resolve it:
  1. A descriptor capture from a real WireView Pro II (`lsusb -v`, or
     the Windows "Bus reported device description" and manufacturer
     properties) shows a distinctive product or manufacturer string.
     That string would be a safety gate under ADR 0031, not a mechanism
     gate: it avoids the hazard above, changing the line state of
     unrelated STM32 virtual COM ports, by being checked before any port
     is opened. The greeting and identity checks still prove the
     protocol. Requested through the compatibility report (#2500).
  2. The maintainer accepts the RTS greeting probe, limited to once per
     device arrival, as the identity gate.
- **B2. Lead weight of the direct protocol (W1, L3).** Every direct read
  writes the query bytes `0x01` and `0x04`. Those bytes and the frame
  rest on L1 and L2 (lead-only) and on V1 and V2 (non-copyleft
  implementations). The RTS-only greeting check rests on V1 alone. The
  maintainer has to decide whether V1 may back an Experimental gate
  (Open question 1). Until then, the identity check would have to write
  `0x00` or `0x01` to unproven ports, which B1 does not allow.
- **B3. Third-party monitor dependency (L1).** The L1 values are produced
  by a third-party root daemon and published by an out-of-tree module.
  Reading them is close to the alternative that ADR 0023 records as
  rejected by the maintainer: reading sensor values from a third-party
  monitor at runtime. The path is otherwise the safest one, with no
  device traffic. It needs an explicit maintainer decision.
- **B4. Linux direct serial ownership (L3).** When the L2 daemon is
  installed it owns the tty in exclusive mode, so L3 can only report
  Unavailable. Without it, a desktop user usually lacks access to the
  tty node (distribution serial group), and ModemManager may probe the
  port. Setting exclusive mode refuses only later opens (M3), so it does
  not establish that L3 is the tty's sole user; no source in this
  document gives a way to establish that. L3 adds nothing on systems
  that already have L1. Deferred behind W1 and B3.

## Coexistence

- Windows. The vendor-side library (V1) and LibreHardwareMonitor (L1)
  open the port per transaction under `Global\Access_USB_Sensors`.
  Because a COM port open is exclusive (M1), two programs can never
  interleave bytes inside one open session. A configuration write
  through V1 happens inside one open session and cannot be split by
  another program. A program that keeps the port open makes every other
  program see the port as busy (N2). W1 then reports Unavailable and
  does not retry within the sample.
- HWiNFO, HWMonitor and AIDA64: see Open question 5.
- Linux. See B4.

## Safety notes

- No candidate path may send any byte other than `0x01` and `0x04`, or
  any parameter byte. In particular it never sends the greeting request
  `0x00`, configuration, calibration, flash, display, fault-clear, reset,
  bootloader or non-volatile memory commands, and never resets fault
  bits.
- No data byte is written to a port before the greeting check proves a
  Thermal Grizzly device (B1, B2).
- A port is held for one transaction only and never across samples, so
  the Thermal Grizzly software, including its firmware update, can
  always get the port between samples.
- Windows and Linux direct paths need no elevation, driver install,
  udev rule change or ModemManager change by the application. The
  application never loads, binds or unbinds a driver.
- L1 reads sysfs only and writes nothing, including
  `/dev/wireview-hwmon`.

## Attribution and presentation

- A proven port, or an L1 hwmon instance, is one external power monitor.
  Two WireViews are two devices and are never merged.
- The WireView reading is the power through one 12V-2x6 connector. It is
  not GPU board power, GPU package power or PSU output power. It is
  never added to, subtracted from or substituted for GPU-reported power,
  CPU or platform power, or PSU readings. The open [external sensor device
  design](https://github.com/shm11C3/HardwareVisualizer/pull/2827)
  plans a separate power-monitor kind for it and keeps it out of
  `PowerDraw`.
- No value is derived for publication: no per-pin power, no rail sum, no
  energy, no estimated fan speed. This includes values derived by the L2
  daemon: L1 does not read `power1_input`–`power7_input` or
  `energy1_input`, so L1 publishes no power reading.

## Synthetic fixture acceptance

All fixtures are synthetic. They are written for W1 and apply to L3
after transport. No real device capture exists.

| Case | Expected result |
| --- | --- |
| Port with greeting `Thermal Grizzly WireView Pro II` + NUL, identity `EF 05 03`, frame: IN 455 (45.5 °C), OUT 421, TS1 387, TS2 −1000 (absent), supply 3300 mV, fan 40, pins 12120 mV / 5230 mA each, total power 380 000 mW, total current 31 380 mA, average 12 120 mV, capability 0, faults 0 / 0 | Six pins 12.12 V / 5.23 A, total current 31.38 A, average 12.12 V, total power 380.0 W (Σ V × I = 380.3 W, within 10 %), IN 45.5 °C, OUT 42.1 °C, TS1 38.7 °C, TS2 Unavailable. Only `0x01` and `0x04` were written. |
| Identity `EF 06 05` with the same frame | Same readings (Noctua Edition). |
| Identity `EF 07 05` | Rejected; no `0x04` written. |
| Greeting bytes `$M>` or no bytes within 100 ms | Port rejected until re-arrival; no data byte written. |
| Open fails because another process holds the port | Unavailable for this sample; no retry loop. |
| Mutex not acquired within 500 ms | Port skipped for this sample. |
| Reply of 99 bytes, or none within 1000 ms | All channels Unavailable for this sample. |
| Padding byte 11 = `0x7A`, or fan duty 105 | Frame discarded; all channels Unavailable. |
| Pin 3 current 70 000 mA | Frame discarded. |
| Total power 900 000 mW with Σ V × I = 380 W | Total power omitted; other channels published. |
| TS1 raw −450 | TS1 Unavailable. |
| Two failed samples in a row, then the port vanishes and returns | Proof forgotten; greeting check repeated after re-arrival. |
| Two proven ports | Two independent devices. |
| L1: hwmon `wireview` present, every input `ENODATA` | Unavailable; no error. |
| L1: hwmon `wireview1` with `power1_label` `Total` and `power1_input` `389360000` | `power1_input` not read; no power reading published (Attribution and presentation). |

## Open questions

1. Whether `ElmorLabs-ThermalGrizzly` (V1, V2) is a Thermal Grizzly or
   ElmorLabs publication. Thermal Grizzly does not link the
   organization, which is unverified, and V1 has no license. If the
   maintainer accepts it as vendor-published, its facts could support
   Verified scopes. Otherwise the document needs a rule on whether a
   non-copyleft implementation may back an Experimental gate as a
   copyleft lead can under ADR 0023.
2. What the frame's total power field holds. L1 and L2 both ignore it
   and compute Σ voltage × current. Whether it is the device's own sum,
   an averaged value, or populated on all firmware versions is unknown.
   The consistency bound in W1 step 6 is product policy, not a device
   fact.
3. What the per-pin power field holds, for the same reason.
4. Whether firmware v01 and v02 answer `0x04` with the same frame. P5
   says full software control needs v03. Firmware version is never a
   gate (ADR 0031); a wrong frame fails the frame checks.
5. How HWiNFO, HWMonitor and AIDA64 open the port (per transaction or
   held), and whether they use `Global\Access_USB_Sensors`.
6. Which control line triggers the greeting. L1 and V1 assert RTS; V2
   asserts DTR; L2 relies on the lines raised at open. On Linux, how
   long after open the greeting starts is not stated by any source; the
   100 ms quiet window in L3 is taken from V1's RTS check.
7. The identity reply of the Wired and white variants.
8. Whether the device reports a USB serial number and distinctive USB
   product and manufacturer strings (B1, option 1). L2 shows a USB
   serial number exists, but not its format.
9. Whether the device keeps its averaging, display and alarm behavior
   unchanged while a host polls at 1 Hz. No source reports an effect.
10. Presentation: the reading needs an external power-monitor device
    with six pin channels (voltage and current), total current, average
    voltage, total power and four temperatures. Session-local identity
    suffices for live-only display. The 12-byte UID (`0x02`) would give
    a stable identity but is not read by any candidate. This is decided
    in the implementation design review.

## Revision history

| Revision | Date | Change |
| --- | --- | --- |
| 1 | 2026-11-29 | Initial Draft. Records the WireView Pro II USB identity, CDC ACM transport, exclusive access on Windows and Linux, command byte values, the 100-byte sensor frame and what is measured. Defines candidate scopes W1 (Windows direct serial), L3 (Linux direct serial) and L1 (Linux out-of-tree hwmon), each Unsupported behind blockers B1–B4, and gives every #2533 target a disposition. Review amendments before merge (#2855): list the white variants separately with their identity reply not observed; in L3, collect the greeting on every open before purging input, and state that exclusive mode refuses only later opens (B4); tag the B1 descriptor string as a safety gate, not a mechanism gate; exclude the L2 daemon's computed power and energy attributes from L1. |
