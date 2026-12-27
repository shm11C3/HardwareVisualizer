# Spec: MSI MEG Ai digital PSU telemetry over USB HID

| Field       | Value                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                         |
| ----------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Revision    | 1                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                             |
| Status      | Draft — not implementation-ready                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                              |
| Scope       | Read-only PSU temperature, fan RPM, AC input voltage, total DC output power, and +12 V (combined), +5 V and +3.3 V voltage and current for MSI MEG Ai1300P PCIE5 and MEG Ai1000P PCIE5 (USB `0x0DB0:0x56D4`, `0x0DB0:0xE749`). There are two candidates, both Disabled. Candidate L reads an already bound out-of-tree Linux `msi-psu` hwmon endpoint and is blocked by L1 and L2. Candidate W is a Windows HID exchange that the application would originate, and is blocked by W1–W6; it defers AC input voltage. No in-tree Linux driver exists for any MSI PSU. Per-rail 12V1–12V5 values, PSU-reported efficiency, uptime counters and the serial number are Deferred. The MEG Ai1600T, the MPG Ai TS series and MSI PSUs without a USB data interface have their own dispositions in the Target inventory. Fan-mode, fan-duty, multi-rail, settings-save and all other write commands are out of scope. |
| Issue phase | [#2532](https://github.com/shm11C3/HardwareVisualizer/issues/2532) (parent [#2510](https://github.com/shm11C3/HardwareVisualizer/issues/2510))                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                |

MSI publishes no protocol documentation for these PSUs. Every
device-protocol and driver-behavior fact below rests on copyleft leads
and is tagged lead-only under
[ADR 0023](../../adr/0023-copyleft-derived-facts-for-experimental-scopes.md).
The primary sources are MSI's product datasheets and the MSI Center
user guide. They state which models have a USB connection and what
MSI's software does over it. Independent linux-hardware.org probes
supply the USB descriptors. Unlike the
[Corsair HXi/RMi](psu-corsair-hxi-rmi-linux-hwmon.md) specification,
no in-tree kernel driver exists. The only kernel driver is an
out-of-tree module that upstream review did not accept. Without that
module, the application would have to send every request itself.

## Sources

| ID  | Source                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                     | Notes                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                    |
| --- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| S1  | MSI product datasheets, `https://storage-asset.msi.com/datasheet/power-supply/<region>/<model>.pdf`, retrieved 2026-11-29. Files (region, generation date printed on the sheet, SHA-256): `MEG-Ai1300P-PCIE5` (`au`, 2025-04-17, `08438d2afe241e559aada35eb85011773b5eb2c8e1d6d8fbc725a85dc568beea`); `MEG-Ai1000P-PCIE5` (`global`, 2025-12-08, `9907447e877e48ce3cb924a101f9685c1dd50228488d390fa713ece4324737cb`); `MEG-Ai1600T-PCIE5` (`global`, 2026-01-06, `0d81ade6f26d548e2863cad48a99da2481e511d4ebe6a732bb7c0971acfffbc3`); `MPG-Ai1600TS-PCIE5` (`global`, 2026-11-28, `53aade2b3cd765bdbb1688b80139c985f717315315dd9208bdbac02754ab71d9`); `MPG-Ai1300TS-PCIE5` (`kr`, 2026-10-29, `8a00da2699deb6ed2f1c0740209a99787920722333ebb006c6fd31d5a00da2fe`); `MPG-A850GF` (`global`, 2024-05-07, `eb160eb12b986e4f351d45ec1eb32f24a652001131282f6d74682d39509a2389`); `MPG-A1000G-PCIE5` (`global`, 2025-12-08, `68af39a8e26c7f934a301f0d08f9cbc9225f4b5d438f37976f1dc45bcf56844a`) | Primary vendor statements. Ai1300P and Ai1000P list "Software sync with MSI Center". The Ai1600TS cable list includes "1 x USB-C to USB 2.0 (software connect)". Ai1600TS and Ai1300TS state that MSI Center warns about the 12V-2x6 connection. The Ai1600T, A850GF and A1000G PCIE5 sheets name neither a USB connection nor MSI Center. Ratings: AC input 100–240 V for all models; Ai1300P +12 V 108.33 A, +5 V and +3.3 V 25 A each, 1300 W, power excursion 2600 W; Ai1000P +12 V 83.33 A, +5 V and +3.3 V 22 A each, 1000 W, power excursion 2000 W; protections OVP, OCP, OPP, OTP, SCP, UVP.    |
| S2  | MSI, _MSI Center User Guide_, `https://download-2.msi.com/archive/mnu_exe/mb/MSICENTER.pdf`, revision history through Version 1.7 (2024/04), retrieved 2026-11-29, SHA-256 `a5d337bf67ac65ced611364488d550ce5716e1351505a35bec4aecc0d7978df2`: Cooling Wizard, "Setting fan speed for Power Supply Unit", p. 42; "Power Supply Unit (optional)", pp. 101–104; Revision History (Version 1.4, 2022/09, "Add Case & PSU")                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                    | Primary vendor statement. Once connected to the "G.I. Port", MSI Center monitors the PSU's status in real time. It controls the DC output (single-rail or multi-rail) and the fan speed (Auto or Customized), and shows DC output status for each channel. It keeps a total and weekly energy consumption record "to stay on track, please keep MSI Center on", and can record PSU data to CSV for up to 23 h 59 min. These features support only MSI PSUs with a G.I. Port. The final fan speed is subject to the PSU's protection mechanism.                                                           |
| S3  | linux-hardware.org, retrieved 2026-11-29: device pages [`usb:0db0-56d4`](https://linux-hardware.org/?id=usb:0db0-56d4), [`usb:0db0-e749`](https://linux-hardware.org/?id=usb:0db0-e749), [`usb:0db0-c9eb`](https://linux-hardware.org/?id=usb:0db0-c9eb) (no page exists for `0db0-808c` or `0db0-aa6f`); probe [`f744e3d46f`](https://linux-hardware.org/?probe=f744e3d46f) (Ubuntu 24.10, kernel `6.11.0-12-generic`, MSI MPG X870E CARBON WIFI MS-7E49) and probe [`b1647b5579`](https://linux-hardware.org/?probe=b1647b5579) (Bazzite 41, kernel `6.13.7-108.bazzite.fc41.x86_64`, MSI MPG X670E CARBON WIFI), `lsusb` and `usb-devices` logs                                                                                                                                                                                                                                                                                                                                         | Independent observation, not maintainer-accepted. Computer counts, device names, USB descriptors and the bound USB driver. The site states that LKDDb lists no driver for `0db0:56d4` in any kernel up to 7.1. Details under USB identity and descriptors.                                                                                                                                                                                                                                                                                                                                               |
| S4  | Linux kernel `master` as of 2026-11-29: `Documentation/hwmon/index.rst` (lists `corsair-psu`, no MSI PSU entry; `Documentation/hwmon/msi-psu.rst` and `drivers/hwmon/msi-psu.c` do not exist) and `drivers/hid/hid-ids.h` (vendor `0x0db0` entries name only non-PSU devices); [`usb.ids`](http://www.linux-usb.org/usb.ids) version 2026.11.25 (no `0db0` PSU product entry)                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                              | Primary for the absence of an in-tree driver and of a public identifier name. File lists and identifier tables only; no driver code was read for this fact.                                                                                                                                                                                                                                                                                                                                                                                                                                              |
| S5  | Jack Doan, [`msi-psu`](https://github.com/JackDoan/msi-psu) out-of-tree kernel module, `main` at commit [`758a953a16eff7f5fd83b3abbb18c88dce103021`](https://github.com/JackDoan/msi-psu/tree/758a953a16eff7f5fd83b3abbb18c88dce103021) (2024-02-12, the latest commit as of 2026-11-29): `msi-psu.c` (SHA-256 `fa0fd45a9c1ce3f09bfdac378929afd6a069eb57ff5448f451e1135dfabd36b4`, SPDX GPL-2.0-or-later) and `README.rst`. The repository has no license file.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                            | **lead-only (copyleft)** for the HID match table, driver name, hwmon name, attributes, labels and modes; the request and reply framing, read and write command bytes, NAK byte and reply-length rules; the handshake at bind and resume; the 40-byte bulk layout and its decode; the AC input query; the 50 ms reuse window; the 250 ms timeout; reply checks; the input-report handling; and the fan, multi-rail and settings-save writes behind writable attributes.                                                                                                                                   |
| S6  | Linux kernel mailing list: "[PATCH] hwmon: Add MSI PSU HID monitoring driver" (2024-01-08, status Changes Requested); ["[PATCH v2] hwmon: Add MSI PSU HID monitoring driver"](https://patchew.org/linux/20240212174859.3321000-1-me@jackdoan.com/) (2024-02-12), including its `Documentation/hwmon/msi-psu.rst`; Guenter Roeck, ["Re: [PATCH v2] …"](https://lkml.iu.edu/hypermail/linux/kernel/2403.0/08044.html), 2024-03-07                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                            | **lead-only (copyleft)** for the proposed driver documentation: the supported models and identities, the sysfs entries, the writable `pwm1` and `pwm1_enable`, hot swap and several devices at once. Public review statement: the 50 ms reuse window updates its timestamp before the read completes and outside the lock, so a concurrent reader can get stale or in-progress values; writing `pwm1` silently switches the fan to manual mode; undefined fan-mode and multi-rail values are reported as `0xff`. No later revision was found.                                                            |
| S7  | `msi-psu` [pull request #3](https://github.com/JackDoan/msi-psu/pull/3), "msi-psu: add support for the MEG Ai1600(T)", open, opened 2026-04-28, description text                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                           | **lead-only (copyleft)**: the Ai1600 and Ai1600T present `0DB0:C9EB` and use the same command framing. Their bulk reply is 20 bytes with one combined 12 V pair. The per-rail and multi-rail registers are refused. With only the identity added to the `main` driver, every bulk-derived input reads 0 while `in0_input` stays correct. Serial reads return printable ASCII on that firmware and zeros on the older firmware.                                                                                                                                                                           |
| S8  | Arch User Repository package [`msi-psu-dkms`](https://aur.archlinux.org/packages/msi-psu-dkms) version `1-2`, `PKGBUILD` retrieved 2026-11-29; first submitted 2025-08-29; 2 votes, popularity 0.00022                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                     | Packaging fact. It builds `msi-psu.c` from the `main` branch and pins it by SHA-256 `fa0fd45a…36b4`, the same file as S5. It is the only distribution package found; only the AUR was searched.                                                                                                                                                                                                                                                                                                                                                                                                          |
| S9  | LibreHardwareMonitor at commit [`2808d80564b6`](https://github.com/LibreHardwareMonitor/LibreHardwareMonitor/tree/2808d80564b6761e1b01f42fabfd966ed695fcbc/LibreHardwareMonitorLib/Hardware/Psu/Msi), `Hardware/Psu/Msi` (`MsiPsu.cs` SHA-256 `334279406323ab67d69dc5b581affa71ba9072e4a1869aba3f40fd6db60460c7`, `MsiPsuGroup.cs` `3d841e8968bc3742e16388889fa5258c1a45390aaa355dab905389f7b97698ae`, `UsbApi.cs` `f69b218dc50b1231665d9f2679c4dde7b38d1bd5b778e760797fc56bb4b07fa5`); repository MPL-2.0 (one file header names GPL-2.0)                                                                                                                                                                                                                                                                                                                                                                                                                                                 | **lead-only (copyleft)**, used for the Windows notes and the Target inventory. On Windows it matches only `0DB0:56D4`. It sends the handshake once when the device is first opened, and the bulk query and a runtime query on every update. It opens the device for each update, with no cross-process lock. It writes a report-ID byte `0x00` followed by the two command bytes, reads one input report, and checks only the report-ID byte and the first echo byte. It decodes every field, including the fan, with a signed mantissa. It reads the same field offsets as S5.                          |
| S10 | T910317, [`msi-psu-reader`](https://github.com/T910317/msi-psu-reader) at commit [`7e37263caef5dcde7f85f2d0b2ed44e3e31d6c55`](https://github.com/T910317/msi-psu-reader/tree/7e37263caef5dcde7f85f2d0b2ed44e3e31d6c55), `README.md` (SHA-256 `d115b4a12c50d58890207fd49d66527b137edf53656f93d4bd95d558504b024e`), MIT                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                      | Third-party statement, non-normative corroboration only. Tested on Windows with a MEG Ai1300P on two machines; its Linux `hidraw` version is untested and needs root or a udev rule. It states that the bulk field offsets match S5, that the PSU reports output power and efficiency and does not measure input power, that the fan reads 0 in semi-passive mode, that MSI Center may run at the same time, and that replies meant for another program are discarded by echo. It writes 65 bytes (report ID `0x00` plus 64). Sample: output 122.0 W, efficiency 83.6 %, temperature 42.0 °C, fan 0 RPM. |
| S11 | [NZXT Kraken X42–X72 specification](cooler-nzxt-kraken-x42-x72.md) revision 2, Sources S4, S11 and S12, section Windows HID transport and Open questions 1–3                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                               | Repository specification. Reused for the Linux HID device name and `HID_ID` formats (lead-only there), the Microsoft Windows HID enumeration, identity, buffering and `CreateFileW` sharing facts (primary there), and the open question whether every open handle receives every input report.                                                                                                                                                                                                                                                                                                          |
| S12 | [Corsair HXi/RMi specification](psu-corsair-hxi-rmi-linux-hwmon.md) revision 1, Sources S2 and S6                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                          | Repository specification. Reused for the hwmon sysfs ABI units (primary there) and for the hwmon core facts (lead-only there): a per-device lock is held across each attribute read, and a thermal zone is registered only for a device with a device-tree node.                                                                                                                                                                                                                                                                                                                                         |
| S13 | Design pull request [#2827](https://github.com/shm11C3/HardwareVisualizer/pull/2827), `docs/design/external-sensor-devices.md` (open)                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                      | Repository design proposal: the External Sensor Device model with its `PowerSupply` kind, role-tagged channels, live-only on-demand sampling at most once per second, and Windows and macOS providers out of scope.                                                                                                                                                                                                                                                                                                                                                                                      |
| S14 | boboom66, `msi-psu-monitor` at commit `ec439fae6959c96183f5d8205d274d79a336229f`, `docs/protocol.md` (SHA-256 `0e94e0384912d9686f5b7892e047533010e739f125404f0dd8146556949b2b74`), MIT                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                     | **Excluded.** The document cites line numbers of decompiled MSI Center source and an unnamed vendor protocol revision. No fact in this document rests on it. It is listed so that reviewers know it was seen and rejected (Open question N5).                                                                                                                                                                                                                                                                                                                                                            |
| S15 | Linux kernel documentation [`Documentation/core-api/timekeeping.rst`](https://github.com/torvalds/linux/blob/master/Documentation/core-api/timekeeping.rst) at `master` as of 2026-11-29, file SHA-256 `bb29f74820c78aaef2e877f0d56e3224fe52612d0d3d1cbc8cf3851e3061aff9`, section on `ktime_get`                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                          | Primary: the kernel's `ktime_get` time base is `CLOCK_MONOTONIC`, which starts at boot and stops during suspend. S5 takes its reuse-window timestamps with that function, so the application's `CLOCK_MONOTONIC` readings and the driver's timestamps share one clock.                                                                                                                                                                                                                                                                                                                                   |

## Target inventory and disposition

Ranking. No public installed-base figure exists. The only
per-identity count found is the number of linux-hardware.org computers
that report each USB identity (S3): `0DB0:56D4` 14 computers,
`0DB0:E749` 2, `0DB0:C9EB` 2, and no entry for any other MSI PSU. This
is a sample of Linux users, not sales data. The order below follows
that count, then the evidence. Product names are evidence; they never
select a path.

| Rank | Target                                                                                          | USB identity (vendor:product)                                            | Evidence                                                                                                                                                                                            | Disposition in this revision                                                                                                                                                                                                                                            |
| ---- | ----------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------ | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 1    | MEG Ai1300P PCIE5                                                                               | `0DB0:56D4` (S3, S5, S6, S9, S10)                                        | "Software sync with MSI Center" (S1). Observed on 14 computers (S3).                                                                                                                                | Candidate L and Candidate W in Detection, both Disabled.                                                                                                                                                                                                                |
| 2    | MEG Ai1000P PCIE5                                                                               | `0DB0:E749` (S3, S5, S6)                                                 | "Software sync with MSI Center" (S1). Observed on 2 computers (S3). S9 does not match it.                                                                                                           | Candidate L and Candidate W, both Disabled.                                                                                                                                                                                                                             |
| 3    | MEG Ai1600T PCIE5 (and "Ai1600" in S7)                                                          | `0DB0:C9EB` (S3 observes the identity without a model name; S7 names it) | The datasheet names no USB connection or MSI Center (S1). S7 reports a 20-byte bulk reply without per-rail values, decoded only by an open, unmerged pull request.                                  | Deferred. The bulk layout differs, and no driver release decodes it. Follow-up: re-evaluate when a driver that decodes it is published, or with an independent reply capture. A device added to the `main` driver by identity reads 0 (S7); the Linux gate excludes it. |
| 4    | MPG Ai1600TS PCIE5, MPG Ai1300TS PCIE5                                                          | Not established                                                          | USB-C to USB 2.0 "software connect" cable (Ai1600TS) and an MSI Center 12V-2x6 warning (both) (S1). Not observed on linux-hardware.org (S3). The only identity and layout source is excluded (S14). | Unsupported. Follow-up: a user-submitted USB descriptor and reply dump (#2500).                                                                                                                                                                                         |
| 5    | MPG A850GF and the other MPG A-GF models                                                        | None known                                                               | The A850GF sheet names no USB connection or software (S1). The other A-GF sheets were not checked. No USB identity was observed (S3).                                                               | Nothing to read unless a USB identity is shown. A PSU without a USB data interface is Unavailable by design.                                                                                                                                                            |
| 6    | MPG A1000G PCIE5 and other MSI PSUs without "MSI Center" or a USB connection on the datasheet   | None known                                                               | The A1000G PCIE5 sheet names neither (S1).                                                                                                                                                          | Same as rank 5.                                                                                                                                                                                                                                                         |
| —    | 12 V per-rail channels 12V1–12V5 on ranks 1–2                                                   | —                                                                        | Present in the bulk reply (S5, S9, S10). MSI Center shows DC output status per channel and switches between single-rail and multi-rail (S2). No source maps a channel to a connector or OCP group.  | Deferred (Open question N1).                                                                                                                                                                                                                                            |
| —    | PSU-reported efficiency on ranks 1–2                                                            | —                                                                        | Present in the bulk reply (S5, S9, S10). How the PSU computes it is not documented.                                                                                                                 | Deferred (Open question N2). Never used to derive input power.                                                                                                                                                                                                          |
| —    | Input power, input current                                                                      | —                                                                        | Not reported. S10 shows only an estimate computed from output power and efficiency.                                                                                                                 | Unsupported. Never derived.                                                                                                                                                                                                                                             |
| —    | Uptime and total runtime counters, serial number, vendor and product strings, firmware revision | —                                                                        | Separate queries (S5, S7, S9).                                                                                                                                                                      | Out of scope. Not read.                                                                                                                                                                                                                                                 |
| —    | Fan mode, fan duty, multi-rail mode, settings save, any other write                             | —                                                                        | Writes, some saved to non-volatile settings (S5, S6).                                                                                                                                               | Out of scope. Never sent, and never caused through a writable attribute.                                                                                                                                                                                                |

## USB identity and descriptors (facts)

| Item                                  | Fact                                                                                                                                                                                                                                                                                                                | Source                  |
| ------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ----------------------- |
| `0DB0:56D4` strings                   | Manufacturer `MSI`, product `MSI-Power` followed by trailing spaces; no serial string (`iSerial` 0)                                                                                                                                                                                                                 | S3 (probe `f744e3d46f`) |
| `0DB0:56D4` configuration             | One interface: interface 0, class 3 (HID), subclass 0, protocol 0, bound to `usbhid`; HID 1.11; one report descriptor of 28 bytes (contents not captured); interrupt IN `0x81` and interrupt OUT `0x01`, 64-byte packets, interval 1; `bcdUSB` 2.00, `bcdDevice` 0.02, full speed (12 Mbit/s), self-powered, 100 mA | S3                      |
| `0DB0:E749` strings and configuration | Manufacturer `MSI`, product `MSI-Power` followed by trailing spaces, no serial string; one HID interface bound to `usbhid`; HID 1.11; report descriptor 28 bytes; interrupt IN `0x81`; `bcdDevice` 0.02                                                                                                             | S3 (probe `b1647b5579`) |
| `0DB0:C9EB`                           | Device page name "Micro Star International Device"; descriptors not retrievable                                                                                                                                                                                                                                     | S3                      |
| Product string                        | The USB product string is `MSI-Power` on both identities, so it cannot tell the models apart. The model name ("MEG Ai1300P" and similar) is returned only by the handshake request.                                                                                                                                 | S3, S5, S9              |
| Linux binding                         | No in-tree kernel driver matches these identities. On the observed systems the HID interface is bound only by the generic HID stack.                                                                                                                                                                                | S3, S4                  |

## Detection

### Candidate runtime gates

Candidate L (Linux, out-of-tree `msi-psu` endpoint):

| Condition                                                                                                                                                                                                                                                                                                                                           | Gate kind                                                                                                                                                                                             | Source                                                                |
| --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------- |
| A HID device on the Linux HID bus whose sysfs name is `0003:0DB0:<PID>.<seq>` and whose `uevent` `HID_ID` is `0003:00000DB0:0000<PID>`, with `<PID>` `56D4` or `E749`                                                                                                                                                                               | mechanism: selects the 40-byte bulk layout that the pinned driver decodes. It excludes `C9EB`, whose 20-byte layout the pinned driver decodes as zeros (S7), and any identity added through `new_id`. | S5, S6, S7, S11 (lead-only formats)                                   |
| That HID device's `subsystem` link resolves to `/sys/bus/hid` and its `driver` link resolves to `/sys/bus/hid/drivers/msi-psu`                                                                                                                                                                                                                      | mechanism: the bound driver defines the ABI and the PSU requests behind each read. Which code that name stands for is Open question L1.                                                               | S5                                                                    |
| Exactly one hwmon child `<hid device>/hwmon/hwmonN` exists, its `name` is `msipsu`, its `device` link resolves to the same HID device, and `/sys/class/hwmon/hwmonN` resolves to that child                                                                                                                                                         | mechanism: hwmon chip kind and ownership                                                                                                                                                              | S5, S12                                                               |
| Per channel, the label file exists and equals the label in Published attributes                                                                                                                                                                                                                                                                     | mechanism: the channel metadata detects a changed assignment                                                                                                                                          | S5                                                                    |
| A bulk-derived value is published only from a read group whose opening `in1_input` read starts at least 50 ms after the previous bulk-derived read completed, whose reads all complete within 45 ms of the opening read's start, and whose opening and closing `in1_input` reads both pass the +12 V range and are equal (Read procedure steps 4–6) | safety: every reply a published value can come from has passed the +12 V check; excludes the zero-initialized, failed-read and wrong-layout data described in Quirks                                  | S5, S6, S7                                                            |
| Per value, the value is within its admitted range in Read procedure                                                                                                                                                                                                                                                                                 | mechanism (plausibility)                                                                                                                                                                              | S1, S12, [ADR 0011](../../adr/0011-experimental-sensor-enablement.md) |

Candidate W (Windows, application-originated HID exchange):

| Condition                                                                                 | Gate kind                                                                      | Source      |
| ----------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------ | ----------- |
| A HID collection whose USB vendor and product are `0x0DB0:0x56D4` or `0x0DB0:0xE749`      | mechanism: selects the 40-byte bulk layout                                     | S3, S5, S9  |
| A reply is attributed to the bulk request only when its two echo bytes are `0x51`, `0xE0` | mechanism: reply attribution                                                   | S5, S10     |
| A fan word is decoded only when mantissa bit 10 is clear                                  | mechanism: the leads disagree on the decode only when that bit is set (Quirks) | S5, S9, S10 |

The model name from the handshake, the USB product string, the
firmware revision, the kernel version, the module build, the `hwmonN`
number and the HID sequence suffix are evidence identities or session
details. They never gate a read. No safety gate exists that excludes a
competing requester on Windows (Open question W1).

### Scoped enablement

| Scope                                                                                                                                                           | Status                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                 | Default enablement                         |
| --------------------------------------------------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------ |
| Candidate L: Linux, already bound out-of-tree `msi-psu` endpoint on `0DB0:56D4` or `0DB0:E749`: `temp1`, `fan1`, `power1`, `in0`–`in3`, `curr1`–`curr3`         | **Candidate Experimental.** Lead-only S5: match table, driver name, hwmon name `msipsu`, labels, attribute modes, one bulk query per 50 ms window, the separate AC input query, the 250 ms timeout, reply checks, the bind and resume handshake, no caching of the AC input. Lead-only S6: proposed driver documentation and the review findings. Lead-only S7: the `C9EB` layout difference. Primary S1: ratings. S8: the only package pins the same file. Independent S3: identities, descriptors and computer counts. No observed hwmon output, no maintainer-accepted dump. Best-evidenced member: `0DB0:56D4` (14 computers, S3). | Disabled pending Open questions L1 and L2. |
| Candidate W: Windows HID bulk exchange on `0DB0:56D4` or `0DB0:E749`: temperature, fan, total output power, +12 V combined, +5 V and +3.3 V voltage and current | **Candidate Experimental.** Lead-only S5: framing, command bytes, echo rule, NAK byte, the handshake before other commands, the bulk layout and decode. Lead-only S9: the same offsets and a Windows report-ID prefix. S10 (third-party, MIT) corroborates offsets, output-power semantics and a Windows reading on `56D4`. Primary S2: MSI Center reads and writes the PSU over the same connection. No maintainer-accepted dump or captured reply.                                                                                                                                                                                   | Disabled pending Open questions W1–W6.     |
| AC input voltage on Windows                                                                                                                                     | A second query (`0x51 0x20`) known only from S5.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                       | Deferred. Not part of Candidate W.         |
| `pwm1`, `pwm1_enable`, debugfs entries                                                                                                                          | `pwm1` and `pwm1_enable` have mode `0644`; writing them changes fan mode and saves the settings (S5, S6). Reading them sends extra queries.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                            | Never read, never written.                 |
| Per-rail 12V1–12V5, efficiency, uptime                                                                                                                          | See Target inventory.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                  | Deferred or out of scope.                  |
| Linux `hidraw` access                                                                                                                                           | Needs root or a udev rule (S10). With Candidate L bound, a second requester shares the exchange (Quirks). Without it, the application would originate every request, as on Windows.                                                                                                                                                                                                                                                                                                                                                                                                                                                    | Unsupported                                |
| Other identities                                                                                                                                                | See Target inventory.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                  | Deferred or Unsupported                    |

## Protocol facts (lead-only, for the safety review)

Candidate L: the kernel driver sends these requests on the
application's behalf. Candidate W: the application would send them
itself. Nothing here is enabled.

| Item                       | Fact                                                                                                                                                                                                                           | Source      |
| -------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ | ----------- |
| Transport                  | USB HID 64-byte output and input reports; each request is answered by an input report. Whether reports are numbered is Open question W5.                                                                                       | S5, S9, S10 |
| Request                    | Byte 0 is the command: `0x51` read, `0x50` write, `0xFA` handshake. Byte 1 is the register. Further bytes are parameters for writes; the rest is zero. On Windows a report-ID byte `0x00` precedes byte 0 in the write buffer. | S5, S9, S10 |
| Reply                      | The first two bytes echo the request; data starts at the third byte. A read of an unsupported register is answered with the second byte `0xFE` (NAK). On Windows the read buffer starts with the report-ID byte.               | S5, S9, S10 |
| Handshake                  | Request `0xFA 0x51`. The reply carries the model name as an ASCII string. S5 states that the PSU needs it before other commands work and that MSI's software always sends it first; S9 and S10 send it once before reading.    | S5, S9, S10 |
| Bulk query                 | Request `0x51 0xE0`; 40 data bytes on `56D4` and `E749` (layout below)                                                                                                                                                         | S5, S9, S10 |
| AC input query             | Request `0x51 0x20`; one LINEAR11 word, volts                                                                                                                                                                                  | S5          |
| Numeric encoding           | 16-bit little-endian word; bits 15–11 a signed 5-bit exponent, bits 10–0 an 11-bit mantissa; value = mantissa × 2^exponent in V, A, W, %, °C or RPM. Signedness of the mantissa: see Quirks.                                   | S5, S9, S10 |
| Writes (never sent)        | `0x50 0x41` fan mode and duty, `0x50 0xC0` multi-rail mode, `0x50 0xF1` save settings (sent after the fan and multi-rail writes so that they persist)                                                                          | S5, S6      |
| Other queries (never sent) | Vendor and product strings, revision, serial, fan mode (`0x41`), fan duty (`0x42`), multi-rail state (`0xC0`), uptime (`0xD0`), total uptime (`0xD1`)                                                                          | S5, S9      |

### Bulk reply layout (`56D4`, `E749`)

Offsets count from the first data byte after the two echo bytes. Each
field is one 16-bit little-endian LINEAR11 word.

| Data offset | Meaning                                                    | Unit | Source                                 |
| ----------- | ---------------------------------------------------------- | ---- | -------------------------------------- |
| 0–19        | 12 V channels 1–5, each a voltage word then a current word | V, A | S5, S9, S10                            |
| 20          | +12 V combined voltage                                     | V    | S5, S9, S10                            |
| 22          | +12 V combined current                                     | A    | S5, S9, S10                            |
| 24          | +5 V voltage                                               | V    | S5, S9, S10                            |
| 26          | +5 V current                                               | A    | S5, S9, S10                            |
| 28          | +3.3 V voltage                                             | V    | S5, S9, S10                            |
| 30          | +3.3 V current                                             | A    | S5, S9, S10                            |
| 32          | Total DC output power                                      | W    | S5, S9, S10 (output semantics S9, S10) |
| 34          | Efficiency reported by the PSU                             | %    | S5, S9, S10                            |
| 36          | PSU temperature                                            | °C   | S5, S9, S10                            |
| 38          | PSU fan speed                                              | RPM  | S5, S9, S10                            |

## Published attributes (Candidate L)

| Attribute      | Label (exact) | Meaning                                                       | Units               | Source                           |
| -------------- | ------------- | ------------------------------------------------------------- | ------------------- | -------------------------------- |
| `temp1_input`  | `psu temp`    | PSU temperature, bulk offset 36; sensor location undocumented | millidegree Celsius | S5, S6; S12 units                |
| `fan1_input`   | `psu fan`     | PSU fan speed, bulk offset 38                                 | RPM                 | S5, S6                           |
| `power1_input` | `power total` | Total DC output power, bulk offset 32                         | microwatt           | S5, S6; S9, S10 output semantics |
| `in0_input`    | `v_in`        | AC input voltage, separate query `0x51 0x20`                  | millivolt           | S5, S6                           |
| `in1_input`    | `v_out +12v`  | +12 V combined voltage, offset 20                             | millivolt           | S5, S6                           |
| `in2_input`    | `v_out +5v`   | +5 V voltage, offset 24                                       | millivolt           | S5, S6                           |
| `in3_input`    | `v_out +3.3v` | +3.3 V voltage, offset 28                                     | millivolt           | S5, S6                           |
| `curr1_input`  | `curr +12v`   | +12 V combined current, offset 22                             | milliampere         | S5, S6                           |
| `curr2_input`  | `curr +5v`    | +5 V current, offset 26                                       | milliampere         | S5, S6                           |
| `curr3_input`  | `curr +3.3v`  | +3.3 V current, offset 30                                     | milliampere         | S5, S6                           |

- Input and label attributes have mode `0444`; `pwm1` and
  `pwm1_enable` have mode `0644`. Every listed attribute and label
  always exists. (S5)
- `curr1` is the +12 V current. Unlike the Corsair driver, this driver
  has no input-current channel. (S5)
- Labels are constants in the driver. Reading a label or `name`
  causes no PSU traffic. (S5)

## Per-read transactions (Candidate L)

| Attribute read                                          | PSU requests the driver sends                                                                                                             | Source |
| ------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------- | ------ |
| `temp1`, `fan1`, `power1`, `in1`–`in3`, `curr1`–`curr3` | One bulk query `0x51 0xE0`, unless a bulk query was started less than 50 ms earlier; then none, and the value comes from the stored reply | S5     |
| `in0_input`                                             | One query `0x51 0x20`, every read                                                                                                         | S5     |
| Any label, `name`                                       | None                                                                                                                                      | S5     |
| `pwm1_enable`, `pwm1` (never read)                      | One query `0x51 0x41` or `0x51 0x42`                                                                                                      | S5     |
| Writing `pwm1_enable` or `pwm1` (never done)            | A fan-mode write followed by a settings-save write                                                                                        | S5, S6 |

- Each request waits up to 250 ms for the next input report. No reply
  fails the read with `ETIMEDOUT`. A reply whose first two bytes do
  not echo the request fails it with `EOPNOTSUPP`. (S5)
- The driver hands the first input report that arrives while it waits
  to the waiting request, whoever caused it. (S5)
- Requests are serialized by a driver lock, and the hwmon core holds
  a per-device lock across each attribute read (S5, S12).
- At bind the driver sends the handshake and a vendor-string query; at
  resume it sends both again, because some PSUs power their
  microcontroller down in standby. (S5) The application never causes
  a bind, unbind or resume.
- The driver asks the hwmon core for a thermal zone. The core
  registers one only for a device with a device-tree node, so on an
  ACPI system the kernel does not poll the PSU. (S5, S12)

Why the Candidate L read path would be safe:

1. Every request an application read causes is a read command (byte 0
   `0x51`). The driver sends writes only when `pwm1` or `pwm1_enable`
   is written, and the application never writes them. (S5)
2. The application writes no sysfs attribute, reads no debugfs, opens
   no `hidraw` node, and loads, binds or unbinds no driver.
3. The requests are the same ones `sensors` causes through the same
   driver.

## Read procedure and decode (Candidate L, not enabled)

1. Find HID devices under `/sys/bus/hid/devices` that match the
   identity gate. If none exists, the scope is Unsupported on this
   machine and nothing else is read.
2. For each, apply the driver and hwmon ownership gates. A matching HID
   device without a qualified endpoint is Unavailable for this sample.
   Do not fall back to `hidraw`, do not load, bind or unbind a driver,
   and do not write `new_id`.
3. Read each channel's label once per qualification. A label that
   differs from Published attributes makes that channel Unavailable.
4. Read bulk-derived channels in read groups. Times below are taken
   from `CLOCK_MONOTONIC`, the clock the driver's timestamps use (S15).
   A read _starts_ just before the application issues it and
   _completes_ when it returns. A group starts with an opening read of
   `in1_input`. It starts at least 50 ms after the previous
   bulk-derived read of this PSU completed, whether that read succeeded
   or failed and whichever sample or group it belonged to. If `in1` is
   not qualified in step 3, the opening read fails, or its value is
   outside the +12 V range below, mark every unread bulk-derived
   channel Unavailable for this sample and go to step 7.
5. Then read the other unread bulk-derived inputs of the sample one at
   a time, in this order: `in2`, `in3`, `curr1`, `curr2`, `curr3`,
   `power1`, `temp1`, `fan1`. Start a channel read only while less than
   30 ms have passed since the opening read started. Stop the channel
   reads at the first failed read; mark that channel and every later
   bulk-derived channel Unavailable for this sample (Quirks: a later
   read inside the 50 ms window can return stored data as a success).
6. End the group with a closing read of `in1_input`. The group's
   deadline is 45 ms after the opening read started: every read of the
   group, including the closing read, must complete before it. As soon
   as any read of the group completes at or after the deadline, start
   no further read of the group, including the closing read. Publish
   the group's values (the opening `in1` value and the step 5 values)
   only if the deadline was met, the closing read succeeded, and its
   value passes the +12 V range and equals the opening value.
   Otherwise every value of the group is Unavailable for this sample,
   and so is every bulk-derived channel still unread. If the group
   passed but channels remain unread because of the 30 ms limit, run
   one more group (steps 4–6) for them. A sample has at most two
   groups; channels still unread after the second are Unavailable for
   this sample.

   Why this ties every value to the opening read's reply. Two driver
   facts are used. The driver takes its timestamp inside the read call,
   so the timestamp lies between that read's start and its completion.
   It starts a new bulk query for a read only when the time since the
   recorded timestamp is at least 50 ms; otherwise the read returns the
   stored reply (S5, Quirks). Take the application as the only reader.
   The recorded timestamp when the opening read arrives is no later
   than the completion of the previous bulk-derived read, so at least
   50 ms have passed and the opening read starts a new query. Its own
   timestamp is no earlier than its start, and the read returns only
   after that reply arrives. Every later read of the group completes,
   and so takes its timestamp, less than 45 ms after the opening read
   started. That is less than 50 ms after the opening query's
   timestamp, so it starts no query and returns that reply. Every
   published value therefore comes from the opening reply, and the
   opening read has checked that reply's +12 V value. No assumption is
   made about how long the kernel takes to handle a read: the rule
   uses only start and completion times. A read that completes after
   the deadline may have started a new query, and the group is then
   discarded. The closing read adds a check against other readers
   (Open question L2).
7. Read `in0_input`, unless a read of this sample has already failed
   with `ETIMEDOUT`. After an `ETIMEDOUT` in any step, mark every
   remaining channel of that PSU Unavailable and read nothing more from
   it until the next sample (product policy, as in the Corsair
   specification). An `ETIMEDOUT` on a step 5 read makes the values the
   group already read Unavailable too, because no closing read
   follows.
8. Parse each input as a decimal integer. Malformed text is Invalid for
   the fan and Unavailable for any other channel. Convert and admit
   (product policy under ADR 0011; the bounds reject gross decode
   errors and misattributed replies, not real operating points):

   | Channel                     | Conversion      | Admitted range (inclusive)                             | Basis                                                                                                      |
   | --------------------------- | --------------- | ------------------------------------------------------ | ---------------------------------------------------------------------------------------------------------- |
   | `temp1`                     | ÷ 1000 → °C     | −55 to 125 °C                                          | Existing motherboard temperature policy                                                                    |
   | `fan1`                      | RPM             | 0 to 65535                                             | 0 is an Inactive Fan Reading, a positive value an Active Fan Reading, anything else an Invalid Fan Reading |
   | `in0`                       | ÷ 1000 → V      | above 0 to 300 V                                       | AC input rating 100–240 V (S1)                                                                             |
   | `in1` / `in2` / `in3`       | ÷ 1000 → V      | above 0 to 18 V / above 0 to 7.5 V / above 0 to 4.95 V | 1.5 × nominal; OVP protection (S1)                                                                         |
   | `curr1` / `curr2` / `curr3` | ÷ 1000 → A      | 0 to 200 A / 0 to 50 A / 0 to 50 A                     | Largest listed ratings 108.33 A (+12 V) and 25 A (+5 V, +3.3 V) (S1)                                       |
   | `power1`                    | ÷ 1 000 000 → W | 0 to 3000 W                                            | Largest listed model 1300 W with a 2600 W power excursion rating; OPP protection (S1)                      |

   Omit a value outside its range for that sample. A malformed
   opening or closing `in1_input` counts as a failed read in steps 4
   and 6.
9. A fan reading of 0 RPM is normal: the fan stops in semi-passive
   operation (S10, sample at 122 W). Present it as Inactive, never as a
   failure. A read failure is Unavailable, never 0.

Cadence and cost. With the application as the only reader, a full
sample normally causes 2 exchanges: one bulk query from the opening
read and the AC input query. Reads that complete before the 45 ms deadline
start no query (step 6), and the first read that completes after it
ends the group, so a group causes at most two bulk queries: one from
its opening read and one from that late read. A sample therefore
causes at most 5 exchanges: two groups and one AC input query. Other
readers of the endpoint can raise the count, because the driver
reads and updates its timestamp outside its lock (S6, Open question
L2). Sample at
most once per second per PSU, and only while PSU readings are requested
(S13). Run the reads off any UI thread.

Attribution and presentation.

- Each qualified HID device is one PSU, never merged with another.
  The `hwmonN` number and the HID sequence suffix identify a PSU only
  within a session. The PSUs report no USB serial string (S3).
- Bulk-derived values read in one 50 ms window come from one reply.
  Values from different windows, and `in0`, are read at different
  instants. Never sum, subtract or divide channels (no derived input
  power, efficiency or rail total).
- `power1` is the PSU's total DC output power. It is not wall (input)
  power and not CPU, GPU or package power (S9, S10, S13).

## Read procedure and decode (Candidate W, not enabled)

Recorded so that a revision resolving W1–W6 can adopt it.

1. Enumerate HID collections. Keep those whose vendor and product match
   the identity gate. If none exists, the scope is Unsupported on this
   machine and nothing is opened.
2. Open the collection for reading and writing with full sharing. If
   the open fails (for example access denied or a sharing violation),
   the PSU is Unavailable for this sample. Never retry with other
   access and never change permissions.
3. Whether, and how often, the handshake `0xFA 0x51` must be sent is
   Open question W3. No other request is ever sent before the bulk
   query.
4. Write the bulk query `0x51 0xE0`. It is the only request of a
   sample.
5. Read input reports until one carries the echo `0x51`, `0xE0`, or
   the reply timeout expires. Discard every other report, including a
   reply carrying `0xFE` as its second byte. The timeout is product
   policy, fixed by the enabling revision.
6. On timeout or a read error, every channel of that PSU is
   Unavailable for the sample. Never substitute zero.
7. Decode the 40 data bytes. Use a signed exponent and a signed
   mantissa for every word except the fan. Decode the fan word only
   when mantissa bit 10 is clear; then both decodes agree. Otherwise
   the fan is Unavailable for the sample. Publish only the combined
   +12 V, +5 V and +3.3 V voltage and current, total output power,
   temperature and fan. Apply the admitted ranges of Candidate L to
   the decoded values. Never publish offsets 0–19 or 34.
8. If the +12 V combined voltage is outside its range, every channel
   of that reply is Unavailable (the reply is not trusted).

## Quirks

- 50 ms reuse window (Candidate L). The driver records the start time
  of a bulk query before sending it and outside its lock. Any
  bulk-derived read that starts less than 50 ms later returns the
  stored reply without a new query and without an error. The stored
  reply stays all zero until the first successful bulk query. A
  concurrent reader can therefore receive stale, partly updated or
  zero values as a success, and so can the next read after a fast
  failure (for example `EOPNOTSUPP`). The upstream review named the
  race (S6). Steps 4–6 of the Candidate L procedure tie every published
  value to the opening read's reply, whose +12 V value that read
  checked, stop reading after a failure, and reject all-zero data. With a
  concurrent reader, stale but non-zero values stay a residual (Open
  question L2). **lead-only (copyleft)** S5, S6.
- Wrong layout reads as zeros. With an identity whose bulk reply is
  shorter, for example `C9EB`, the `main` driver reports 0 for every
  bulk-derived input. The identity gate excludes it, and the +12 V
  gate rejects the result. **lead-only (copyleft)** S7.
- Fan mantissa signedness. The driver decodes the fan word with an
  unsigned mantissa and every other word with a signed one (S5). S9
  decodes every word, including the fan, as signed, and so does the
  format that S10 states. The decodes differ only when mantissa bit 10
  is set. Then the unsigned decode gives a large positive RPM, and the
  signed decode gives a negative one, which a fan cannot report.
  Candidate L sees only the driver's unsigned result. Candidate W
  withholds such a word. **lead-only (copyleft)** S5, S9.
- Interleaved requesters (Candidate L). The driver accepts the first
  input report that arrives while it waits. A `hidraw` program that
  sends its own requests (for example S10's Linux script) can make a
  driver read fail the echo check, or take the driver's reply. A
  foreign reply to the same bulk query passes the echo check and
  carries valid data from a slightly different instant.
  **lead-only (copyleft)** S5.

## Coexistence

- Windows, MSI Center: it monitors the PSU in real time, switches
  single-rail and multi-rail output, sets the fan speed, and keeps an
  energy record that asks the user to keep it running (S2). It uses the
  same connection. MSI publishes no arbitration rule. S9 opens the
  device without a lock. S10 states that MSI Center may keep running
  and discards replies meant for another program by echo. See Open
  question W1.
- Linux: MSI Center does not run on Linux. Other readers of the same
  hwmon endpoint (for example `sensors`) share the driver lock and the
  50 ms window (Quirks). `hidraw` programs interleave as described in
  Quirks.

## Safety notes

- Candidate L reads sysfs input and label attributes only. It never
  writes `pwm1` or `pwm1_enable`: writing them changes the PSU fan mode
  and saves the setting to the PSU (S5, S6). It never reads debugfs,
  whose `multi_rail_enabled` entry is writable and changes the PSU's
  OCP mode (S5, S6).
- Candidate W would send the bulk query and possibly the handshake.
  The read-only policy admits a write only where the read transaction
  requires it and the document marks it. Whether an
  application-originated query qualifies is Open question W4.
- Never send `0x50` (write) commands of any register, `0xF1`, or any
  command not listed in this document, on any platform.
- Never open `0DB0:C9EB` or an MPG Ai TS PSU in this revision.

## Synthetic fixture acceptance

All fixtures are synthetic. Candidate L values are invented within the
S1 ratings. The 122 W, 42 °C and 0 RPM values follow the S10 sample.

| Case                                                                                                                                                                                                                                                                                                                                                                                                            | Expected result                                                                                                                                                                                                                                                                                                                                                                |
| --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| L: qualified endpoint on `0003:0DB0:56D4.0004`, all labels, one group whose channel reads all start within 30 ms and whose reads all complete within 45 ms of the opening read's start, opening and closing `in1` `12080`, inputs `in2` `5030`, `in3` `3310`, `curr1` `9250`, `curr2` `2125`, `curr3` `1500`, `power1` `122000000`, `temp1` `42000`, `fan1` `0`, `in0` `230500`                                 | +12 V 12.08 V / 9.25 A, +5 V 5.03 V / 2.125 A, +3.3 V 3.31 V / 1.5 A, total output 122.0 W, temperature 42.0 °C, fan 0 RPM Inactive, AC input 230.5 V, one PSU. Only labels and these inputs are read (`in1` twice); nothing is written.                                                                                                                                       |
| L: `fan1_input` `1450`                                                                                                                                                                                                                                                                                                                                                                                          | Fan 1450 RPM Active.                                                                                                                                                                                                                                                                                                                                                           |
| L: `in1_input` `0`, other inputs `0`                                                                                                                                                                                                                                                                                                                                                                            | Every bulk-derived channel Unavailable; `in0` still read.                                                                                                                                                                                                                                                                                                                      |
| L: `in1_input` fails with `EOPNOTSUPP`                                                                                                                                                                                                                                                                                                                                                                          | Every bulk-derived channel Unavailable; no other bulk-derived input read; `in0` read.                                                                                                                                                                                                                                                                                          |
| L: `curr2_input` fails with `EIO`; closing `in1` equals the opening value                                                                                                                                                                                                                                                                                                                                       | `curr2` and every later bulk-derived channel (`curr3`, `power1`, `temp1`, `fan1`) Unavailable; `in1`, `in2`, `in3`, `curr1` and `in0` published.                                                                                                                                                                                                                               |
| L: `curr2_input` fails with `EIO`; closing `in1` fails                                                                                                                                                                                                                                                                                                                                                          | Every bulk-derived channel Unavailable; `in0` read.                                                                                                                                                                                                                                                                                                                            |
| L: `in2_input` fails with `ETIMEDOUT`                                                                                                                                                                                                                                                                                                                                                                           | Every channel of that PSU Unavailable, including the opening `in1` and `in0`; no closing read and no further reads of that PSU until the next sample.                                                                                                                                                                                                                          |
| L: opening `in1` `12080`, closing `in1` `12010`                                                                                                                                                                                                                                                                                                                                                                 | Every value of the group Unavailable (the closing read saw a different reply); no second group; `in0` read.                                                                                                                                                                                                                                                                    |
| L: opening `in1` `12080`, closing `in1` `0` (a later reply with zero data)                                                                                                                                                                                                                                                                                                                                      | Every value of the group Unavailable; `in0` read.                                                                                                                                                                                                                                                                                                                              |
| L: opening `in1` `12080`; a step 5 read completes 46 ms after the opening read started                                                                                                                                                                                                                                                                                                                          | Every value of the group Unavailable; no closing read and no further read of the group; no second group; `in0` read.                                                                                                                                                                                                                                                           |
| L: the closing read starts 40 ms after the opening read started and completes at 47 ms with `12080`                                                                                                                                                                                                                                                                                                             | Every value of the group Unavailable (deadline missed), even though both `in1` values pass.                                                                                                                                                                                                                                                                                    |
| L (review counterexample, adjusted): the previous bulk-derived read starts at 0 ms, takes its driver timestamp at 65 ms and completes at 66 ms. In the original sequence the opening read starts at 110 ms and reuses that reply, a channel read at 116 ms starts a new reply with an invalid +12 V value, and the closing read starts at 120 ms but completes at 170 ms with a value matching the opening one. | The opening read may not start before 116 ms (50 ms after the previous read completed), so it starts its own query and cannot reuse the 65 ms reply. If it starts at 110 ms anyway (a rule violation), the group deadline is 155 ms and the closing read completes at 170 ms, so every value of the group is Unavailable. No channel value is published from the 116 ms reply. |
| L: opening read starts at 116 ms and starts a query; channel reads complete by 125 ms; the closing read starts at 126 ms and completes at 176 ms                                                                                                                                                                                                                                                                | Group deadline 161 ms missed: every value of the group Unavailable.                                                                                                                                                                                                                                                                                                            |
| L: the 30 ms limit is reached after `curr1`; closing `in1` equals the opening value                                                                                                                                                                                                                                                                                                                             | `in1`–`in3` and `curr1` published. A second group starts at least 50 ms after the closing read completed, with its own opening and closing `in1`, and reads `curr2`, `curr3`, `power1`, `temp1`, `fan1`; they are published only if that group passes.                                                                                                                         |
| L: second group also reaches the 30 ms limit before `fan1`                                                                                                                                                                                                                                                                                                                                                      | Channels the second group did not read Unavailable for this sample; no third group.                                                                                                                                                                                                                                                                                            |
| L: an opening read is due 20 ms after the previous bulk-derived read of this PSU completed                                                                                                                                                                                                                                                                                                                      | Not allowed: the opening read waits until 50 ms have passed since that completion.                                                                                                                                                                                                                                                                                             |
| L: `in0_input` `0`                                                                                                                                                                                                                                                                                                                                                                                              | `in0` omitted; siblings preserved.                                                                                                                                                                                                                                                                                                                                             |
| L: `power1_input` `3200000000`                                                                                                                                                                                                                                                                                                                                                                                  | `power1` omitted.                                                                                                                                                                                                                                                                                                                                                              |
| L: `fan1_input` `65536` or malformed                                                                                                                                                                                                                                                                                                                                                                            | Invalid Fan Reading.                                                                                                                                                                                                                                                                                                                                                           |
| L: `in1_label` `v_out +5v`                                                                                                                                                                                                                                                                                                                                                                                      | `in1` Unavailable, so every bulk-derived channel Unavailable.                                                                                                                                                                                                                                                                                                                  |
| L: hwmon `msipsu` whose HID parent is `0003:0DB0:C9EB.0002`                                                                                                                                                                                                                                                                                                                                                     | Not this scope; no input read.                                                                                                                                                                                                                                                                                                                                                 |
| L: HID device `0003:0DB0:E749.0003` bound to `hid-generic`, unbound, or without a hwmon child                                                                                                                                                                                                                                                                                                                   | Unavailable; no `hidraw` access and no driver action.                                                                                                                                                                                                                                                                                                                          |
| L: two hwmon children, or a `device` link not resolving to the HID device                                                                                                                                                                                                                                                                                                                                       | Unavailable; no input read.                                                                                                                                                                                                                                                                                                                                                    |
| L: two qualified HID devices                                                                                                                                                                                                                                                                                                                                                                                    | Two independent PSUs; never merged.                                                                                                                                                                                                                                                                                                                                            |
| L: `pwm1` and `pwm1_enable` present with mode `0644`                                                                                                                                                                                                                                                                                                                                                            | Neither read nor written.                                                                                                                                                                                                                                                                                                                                                      |
| W: reply echo `51 E0`, data words at offsets 20, 22, 24, 26, 28, 30, 32, 36, 38 = `0xE0C1`, `0xD251`, `0xCA85`, `0xD088`, `0xC9A8`, `0xD830`, `0x007A`, `0xF855`, `0x0000` (each stored little-endian)                                                                                                                                                                                                          | +12 V 12.0625 V / 9.265625 A, +5 V 5.0390625 V / 2.125 A, +3.3 V 3.3125 V / 1.5 A, output 122 W, temperature 42.5 °C, fan 0 RPM Inactive. Offsets 0–19 and 34 not published.                                                                                                                                                                                                   |
| W: fan word `0x0410`                                                                                                                                                                                                                                                                                                                                                                                            | Fan Unavailable (mantissa bit 10 set); siblings decoded.                                                                                                                                                                                                                                                                                                                       |
| W: fan word `0x05DC`                                                                                                                                                                                                                                                                                                                                                                                            | Fan Unavailable (mantissa bit 10 set: 1500 unsigned, −548 signed).                                                                                                                                                                                                                                                                                                             |
| W: fan word `0x7BFF`                                                                                                                                                                                                                                                                                                                                                                                            | Fan 1023 × 2^15 RPM, outside 0 to 65535: Invalid Fan Reading.                                                                                                                                                                                                                                                                                                                  |
| W: first input report echo `51 FE`, second `51 E0`                                                                                                                                                                                                                                                                                                                                                              | First discarded; second decoded.                                                                                                                                                                                                                                                                                                                                               |
| W: first input report echo `50 41`, second `51 E0`                                                                                                                                                                                                                                                                                                                                                              | First discarded; second decoded.                                                                                                                                                                                                                                                                                                                                               |
| W: no report with echo `51 E0` before the timeout                                                                                                                                                                                                                                                                                                                                                               | All channels of that PSU Unavailable; no zero published.                                                                                                                                                                                                                                                                                                                       |
| W: +12 V word `0x0000`                                                                                                                                                                                                                                                                                                                                                                                          | Every channel of that reply Unavailable.                                                                                                                                                                                                                                                                                                                                       |
| W: open fails with access denied or a sharing violation                                                                                                                                                                                                                                                                                                                                                         | Unavailable; no other access mode tried; nothing written.                                                                                                                                                                                                                                                                                                                      |
| W or L: `0DB0:C9EB` present                                                                                                                                                                                                                                                                                                                                                                                     | Not opened; no request sent; no hwmon input read.                                                                                                                                                                                                                                                                                                                              |

Encodings used above (exponent, mantissa): `0xE0C1` (−4, 193);
`0xD251` (−6, 593); `0xCA85` (−7, 645); `0xD088` (−6, 136); `0xC9A8`
(−7, 424); `0xD830` (−5, 48); `0x007A` (0, 122); `0xF855` (−1, 85);
`0x0410` (0, mantissa field 1040); `0x05DC` (0, mantissa field 1500);
`0x7BFF` (15, 1023).

## Open questions

L1. Blocking for Candidate L: maintainer decision.
The only Linux driver is out of tree. The upstream v2 submission
received change requests in March 2024 and no later revision was
posted (S6). Its repository has had no commit since 2024-02-12 and
has an open pull request that changes the bulk parsing (S5, S7).
The driver name `msi-psu` and hwmon name `msipsu` do not pin the
code: any fork can bind under the same names, and the module
reports no version. The only package found pins the same `main`
file (S8), with 2 votes. The Corsair precedent pinned an in-tree
release with public kernel documentation. The maintainer decides
whether an out-of-tree driver may be the ABI owner of an
Experimental scope. If so, the next revision pins S5's file hash as
the audited behavior and records that other builds are assumed to
behave alike. The expected installed base is small: the Linux sample
shows 16 computers with a matching PSU (S3), and no source shows how
many of them load the module.

L2. Blocking for Candidate L: maintainer acceptance of a residual.
Steps 4–6 bind every value to the opening reply whenever the
application is the only reader, with no assumption about read
latency (step 6). They do not when another process reads the same
endpoint. Another reader of the same endpoint
(for example `sensors`) starts its own bulk queries. Its query can
begin before an opening read and complete during the group, and a
second query can follow within the group. A step 5 value can then
come from a reply that neither `in1` read saw. Another reader can
also make the application read a stale reply, or partly updated
values, as a success (Quirks, S6). The equality check of step 6
discards most such groups, and the +12 V range catches all-zero
data, but neither catches every stale non-zero reply. A late read can also only
discard a group, never publish an unchecked value. The maintainer
decides whether this residual is acceptable for an Experimental
scope.

W1. Blocking for Candidate W.
MSI Center coexistence. MSI Center reads the PSU continuously,
writes fan and rail settings over the same connection, and keeps an
energy record (S2). MSI publishes no arbitration rule. Unknown:
whether MSI Center takes any named lock; whether it checks the echo
of each reply; what it does with a reply to another program's
request, in particular when it expects the acknowledgment of a
write; and whether interleaved requests can corrupt its energy
record. S10 reports concurrent operation without describing MSI
Center's side. Enabling needs a handle and traffic capture of a
running MSI Center, a controlled concurrent test, and a maintainer
decision.

W2. Blocking for Candidate W.
Report delivery with several open handles. S11 records that the
Windows HID class driver supports several open files on one
collection, but does not state that each handle receives every
input report. If replies are shared out rather than copied, MSI
Center and the application can take each other's replies.

W3. Blocking for Candidate W.
The handshake. S5 states that the PSU needs `0xFA 0x51` before
other commands. S9 sends it once per process and S10 once per run.
Unknown: whether a PSU that MSI Center has already greeted answers
the bulk query without another handshake; whether the handshake
resets any PSU or MSI Center state; and whether it must be repeated
after resume, as the driver does on Linux (S5).

W4. Blocking for Candidate W: maintainer decision.
Every reading needs an application-originated output report. The
Corsair precedent accepted queries sent by a kernel driver. Only
lead-only sources (S5, S9) and a third-party tool (S10) state that
`0x51` requests change nothing on the PSU. The maintainer decides
whether such a query is admissible under the read-only policy for
an Experimental scope. The sibling draft
[#2843](https://github.com/shm11C3/HardwareVisualizer/pull/2843)
asks the same question for MSI CoreLiquid coolers.

W5. Blocking for Candidate W.
The 28-byte report descriptor was not captured (S3). Unknown: the
usage page and usage, whether reports are numbered, the input and
output report lengths from `HidP_GetCaps` (S9 writes 64 bytes
including the report-ID byte, S10 writes 65), and whether a
standard user can open the collection for writing. Needed: a
report descriptor dump or `HidP_GetCaps` capture, and one captured
bulk reply, from each identity.

W6. Blocking for Candidate W: product design.
The External Sensor Device model (S13) is Linux-only and keeps
Windows providers out of scope. A Windows provider needs a design
for HID transport, including which process opens the device (the
application or the Windows sensor service of
[ADR 0029](../../adr/0029-windows-sensor-service.md)).

N1. Non-blocking for Candidates L and W: the per-rail channels are not
published.
The meaning of 12 V channels 1–5 (bulk offsets 0–19). MSI Center
shows per-channel DC output status and per-channel upper limits
that vary by product (S2 p. 102). No source maps a channel to a
connector or an OCP group, or states whether a channel reads zero
in single-rail mode.

N2. Non-blocking for Candidates L and W: efficiency is not published.
How the PSU computes its efficiency value (offset 34) is not
documented. The PSU reports no input power (S10). Whether
efficiency is measured or comes from a stored curve is unknown.

N3. Non-blocking for Candidates L and W: the temperature is published
only as a PSU temperature.
Where the temperature sensor sits (primary heat sink, secondary,
ambient) is not documented. MSI's datasheets list no sensor (S1).

N4. Non-blocking for Candidates L and W: the scope is live-only and
stores no history.
No stable per-PSU identity across reboots exists. The USB serial
string is absent (S3); the serial register returns zeros on
`56D4`/`E749` firmware (S5, S7).

N5. Non-blocking for this revision: no fact rests on S14.
S14 cites decompiled MSI Center source and an unnamed vendor
protocol document. The clean-room rules prohibit the implementer
from using decompiled monitoring tools, and ADR 0023 does not
address leads derived from them. S5 states that its handshake
matches what MSI's software sends, which suggests observation of
USB traffic. S9 does not state the origin of its facts, and S10
states observation and public sources. The maintainer may want to
confirm that S5, S9 and S10 are acceptable leads.

N6. Non-blocking for Candidates L and W: the identity gate excludes
unproven identities.
Whether MSI ships `56D4` or `E749` units whose firmware returns a
different bulk layout is unknown. A changed layout would most
likely fail the +12 V gate or the ranges.

N7. Non-blocking for Candidate L: product policy.
Presentation follows the External Sensor Device model (S13) with
the `PowerSupply` kind. This PSU has one temperature role (PSU
temperature), unlike the two Corsair roles (VRM, case). The
identity contract is decided in the implementation design review.

## Revision history

| Revision | Date       | Change                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                  |
| -------- | ---------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 1        | 2026-11-29 | Initial Draft. Records that no in-tree Linux driver exists for any MSI PSU. Records the USB identities and descriptors, the lead-only request and reply framing, the 40-byte bulk layout of `0DB0:56D4` and `0DB0:E749`, the out-of-tree `msi-psu` hwmon ABI and per-read requests, and its 50 ms reuse window. Defines two Disabled candidates. Candidate L, through the bound out-of-tree endpoint, is blocked by L1 (admitting an out-of-tree driver) and L2 (stale-value residual). Candidate W, a Windows HID exchange, is blocked by W1–W6: MSI Center coexistence, handle report delivery, the handshake, the application-originated request, the uncaptured report descriptor, and the Windows provider design. Gives every #2532 target a ranked disposition. Excludes S14 as a source. Review corrections before merge: Candidate L reads bulk-derived channels in groups bracketed by an opening and a closing `in1_input` read, so every published value comes from a reply that passed the +12 V check, with at most two groups and five exchanges per sample. The opening read is spaced 50 ms from the previous bulk-derived read's completion, and every read of a group must complete within 45 ms of the opening read's start, measured on `CLOCK_MONOTONIC` (S15), so no assumption about read latency is needed; AC input voltage is listed under Candidate L only. |
