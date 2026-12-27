# Spec: Corsair Commander PRO probe temperatures, fan RPM and SATA voltages through Linux hwmon

| Field | Value |
| --- | --- |
| Revision | 1 |
| Status | Implementation-ready (rev 1) |
| Scope | Experimental, read-only temperatures of the four external thermistor probes, RPM of the six fan headers and the voltages of the 12 V, 5 V and 3.3 V lines at the SATA power input of the Corsair Commander PRO and the Commander PRO built into the Obsidian 1000D (USB `1B1C:0C10` and `1B1C:1D00`) through an already bound Linux `corsair-cpro` hwmon endpoint. Records the device requests that the kernel driver issues for each read, the concurrency hazards from other `hidraw` users and the kernel releases in which the driver no longer corrupts its own requests. `pwmN`, `fanN_target`, debugfs, Linux `hidraw` access, Windows direct HID access and the Lighting Node devices that share the protocol are out of scope or Unsupported. No fan-duty, fan-target, fan-curve, fan-mode or lighting command is in scope. |
| Issue phase | [#2530](https://github.com/shm11C3/HardwareVisualizer/issues/2530) (parent [#2510](https://github.com/shm11C3/HardwareVisualizer/issues/2510)) |

Corsair publishes no documentation of the controller's USB protocol.
Every protocol, driver-behavior and channel-assignment fact below rests
on copyleft leads and is tagged lead-only under
[ADR 0023](../../adr/0023-copyleft-derived-facts-for-experimental-scopes.md).
The only enabled scopes are Experimental. The Corsair installation guide,
the Corsair press release, the Linux hwmon ABI documentation and the
`corsair-cpro` driver documentation are the primary sources.

This document follows the live-query pattern of the
[Corsair HXi/RMi PSU specification](psu-corsair-hxi-rmi-linux-hwmon.md):
the controller sends nothing on its own, and every input read is one
request and one reply that the kernel driver exchanges with the device.
Unlike that PSU, a reply carries no echo of the request it answers, so
neither the driver nor the application can tell its own reply from
another host's. This document covers only the Commander PRO target of
#2530; the ranking and dispositions of the other #2530 targets are
recorded with the ARCTIC Fan Controller specification (PR #2844).

## Sources

| ID | Source | Notes |
| --- | --- | --- |
| S1 | Corsair, [*Commander PRO* installation guide](https://assets.corsair.com/image/upload/corsairmedia/sys_master/productcontent/WW_CommanderPRO_QSG_Web_AE.pdf), document 49-001531 AF, English sections: PDF p. 2 (introduction), p. 5 (Specifications), p. 9 (step 3), p. 10 (step 4 and tip), p. 12 (step 7), p. 13 (step 8). File SHA-256 `7192d046b51b935095c87e3e0db9f05ef2f84a412d4b3bf26112f8ec5fa59c76`. Linked from the Corsair CL-9011110-WW product page. | Primary for the hardware: control of up to six DC or PWM fans with a Zero-RPM mode, four repositionable thermistors, iCUE control; power input ranges logic 2.97–3.63 V, fan 4.5–5.5 V and 11.4–12.6 V, RGB LED 4.5–5.5 V; 1 A per fan header, 4.5 A combined; two RGB LED channels; fans on the 4-pin headers labelled "Fans 1-6"; thermal sensors on the 2-pin headers labelled "Temp 1-4", designed to measure ambient temperatures and not to touch components; the USB cable to an internal USB 2.0 header; the SATA power connector to the PSU. |
| S2 | Corsair, [*CORSAIR Launches Obsidian 1000D Super-Tower PC Case*](https://www.corsair.com/newsroom/press-release/corsair-launches-obsidian-1000d-super-tower-pc-case), press release, May 10, 2018 | Primary: the 1000D includes a Commander PRO lighting and fan speed controller for up to six PWM fans. |
| S3 | Linux kernel documentation [`Documentation/ABI/testing/sysfs-class-hwmon` at v7.3](https://github.com/torvalds/linux/blob/v7.3/Documentation/ABI/testing/sysfs-class-hwmon), file SHA-256 `687fdee89a5370852322f35b543f2aab4b753a4505c2970254db5eaf3330579c`: `name`, `inY_input`, `fanY_input`, `fanY_label`, `fanY_target`, `tempY_input`, `pwmY` | Primary for the generic ABI: units millivolt, RPM and millidegree Celsius; `fanY_target` and `pwmY` are writable control attributes. |
| S4 | Linux kernel documentation [`Documentation/hwmon/corsair-cpro.rst` at v7.3](https://github.com/torvalds/linux/blob/v7.3/Documentation/hwmon/corsair-cpro.rst), Git blob `15077203a2f81d1c5313f0a653fcae59da7c684c` (file SHA-256 `ddd0b6306475a1fe2ce7c9b28610828c2d5eae6358040d56e900b1efd08a0a87`, identical on `master` as of 2026-11-29): Supported devices, Description, Usage Notes, Sysfs entries, Debugfs entries | Primary for the public driver ABI: the two supported devices (Commander Pro and Commander Pro (1000D)); six fan connectors, four temperature sensor connectors and two LED connectors; `in0_input`, `in1_input`, `in2_input` are the voltages on SATA 12 V, 5 V and 3.3 V; `temp[1-4]_input` are the connected sensors; `fan[1-6]_input` the connected fans' RPM; `fan[1-6]_label` the fan type as detected by the device; `fan[1-6]_target` and `pwm[1-6]` set the fan speed and are readable only after being set; hot swap and automatic detection; debugfs firmware and bootloader versions. |
| S5 | Linux [`drivers/hwmon/corsair-cpro.c` at v7.3](https://github.com/torvalds/linux/blob/v7.3/drivers/hwmon/corsair-cpro.c), Git blob `c09645152613298e62b6eacf3e07967dd0273009` (file SHA-256 `d2e0762a1e77c50d780e3b0cd4e3768676931169fe6b4bc6e58b7f8a8d9b282a`), GPL-2.0-or-later; compared with v5.9 (SHA-256 `51d557075c0bac43a00bdeb00e7f045b1ffbc19be6a542b36340f8d127a59ad0`), v6.8 (`02a0f48f315e1de54f28f043b037c517a384dfe52c0e76f12e6bf99355ff637a`), v6.9 and v6.10 (`8fd1ebe967a45815c9137399c7d635f0245a0072ca0f5359da3c35777998c2cc`), v6.11 and v6.15 (`df3ef1f44496a2d33f93239f62511285697bfd054dc8d055ea06bb6d8656c5ac`), v6.16 and v6.18 (`2b48c7448852381eac5879524bbb4d77bc1e2d6518d84635453f1d077a1e7cca`), v6.19 (`7e2e124e0a6bc62f5c455e3adcbebbe8ebf034a3438c26c7692ceb97ec3d3a08`), v7.2 (`354f2558c09cbc97da79f1d16f63c6e05fc43d58314b3ae6101faeb63af14e34`) and `master` as of 2026-11-29 (`e080ff643799d5a4b3275c59a60178ef63cf683b4b6de33b182d70d6069f2326`) | **lead-only (copyleft)** for the USB match table, HID driver name, hwmon name, label text, the request and reply layout, the command code behind each attribute, the status codes and their errors, the 300 ms timeout, the reply-size check, the absence of caching, attribute visibility from the bind-time connection queries, the absence of resume handling, the `hidraw` node, the statement that replies can be switched while a `hidraw` user is active, the decode, and the version differences listed under Quirks. |
| S6 | Linux commits, commit messages: [`40c3a4454225`](https://github.com/torvalds/linux/commit/40c3a445422579db8ad96c234dbe6c0ab3f6b936) (driver added, 2020, first in v5.9); [`e0cd85dc666c`](https://github.com/torvalds/linux/commit/e0cd85dc666cb08e1bd313d560cb4eff4d04219e), [`3a034a7b0715`](https://github.com/torvalds/linux/commit/3a034a7b0715eb51124a5263890b1ed39978ed3a) and [`d02abd57e794`](https://github.com/torvalds/linux/commit/d02abd57e79469a026213f7f5827a98d909f236a) (separate request buffer and reply-wait fixes, May 2024, first in v6.9); [`5997eb60f896`](https://github.com/torvalds/linux/commit/5997eb60f896830126bc1783465b678b110e2fdd) (firmware and bootloader queries at bind, first in v6.11); [`495a4f0dce9c`](https://github.com/torvalds/linux/commit/495a4f0dce9c8c4478c242209748f1ee9e4d5820) (reply-size check, 2025, first in v6.16); [`6ae5101d6f3a`](https://github.com/torvalds/linux/commit/6ae5101d6f3a8fbecfc7a50af076e1ce890fd62c) (signed temperature, 2025, first in v6.19); [`508baf1713f3`](https://github.com/torvalds/linux/commit/508baf1713f32f287bfb4f85d759403ec8ba35a3) (debugfs ordering, 2026, first in v7.3) | **lead-only (copyleft)**: the two product IDs are two versions of one device that seem to differ only in presets; reading the fan target from the device is not possible; through `hidraw`, user space can cause the device to send a report while the driver is building or waiting for its own request; before the May 2024 fixes such a report could overwrite the request being sent, so that the device received unintended bytes; negative temperatures were decoded as unsigned before v6.19. The first-release attributions come from comparing the S5 files. |
| S7 | Linux stable releases, `drivers/hwmon/corsair-cpro.c` at tags of [gregkh/linux](https://github.com/gregkh/linux): v5.10.217, v5.15.158, v5.15.159, v6.1.90, v6.1.91, v6.6.30, v6.6.31, v6.8.10, retrieved 2026-11-29 | **lead-only (copyleft)**: the May 2024 request-buffer fixes are present in 5.10.217, 5.15.159, 6.1.91, 6.6.31 and 6.8.10, and absent from 5.15.158, 6.1.90 and 6.6.30. Earlier 5.10 and 6.8 point releases were not checked. |
| S8 | Linux [`drivers/hwmon/hwmon.c` at v7.3](https://github.com/torvalds/linux/blob/v7.3/drivers/hwmon/hwmon.c), file SHA-256 `c42d168282e8dbbacb52e3b78fd1fa6f7a43a35a4600b2f619f88a4dcfb31e49`, attribute access and device registration | **lead-only (copyleft)**: the hwmon core holds a per-device lock across each attribute read and write; a thermal zone is registered for a temperature input only when a device-tree node exists for the device or an ancestor and a device-tree thermal zone references it. |
| S9 | liquidctl at commit [`292dc561361cfbc0cdee155c26662131fe160989`](https://github.com/liquidctl/liquidctl/tree/292dc561361cfbc0cdee155c26662131fe160989): [`liquidctl/driver/commander_pro.py`](https://github.com/liquidctl/liquidctl/blob/292dc561361cfbc0cdee155c26662131fe160989/liquidctl/driver/commander_pro.py) (SHA-256 `e31ce6fb00a42f4ccbb10c6e155739a89263be1f3ed4f190e60fe595c2d9107e`) and [`docs/corsair-commander-guide.md`](https://github.com/liquidctl/liquidctl/blob/292dc561361cfbc0cdee155c26662131fe160989/docs/corsair-commander-guide.md) (SHA-256 `c2ed97c0fe8d8bc2cf263b0c196a993a11eccf8244c54a7f9fb8bf8473669830`), GPL-3.0-or-later | **lead-only (copyleft)**: the same request set serves the Commander PRO, the Obsidian 1000D and the Lighting Node Pro (`1B1C:0C0B`) and Core (`1B1C:0C1A`), which report no status; replies are 16 bytes and values are big-endian 16-bit from byte 1; temperatures in hundredths of a degree, voltages in millivolts; the device should be initialized after every power-on, including resume from suspend to memory, to detect connected probes and fans; fan profiles run on the device; LED settings persist across power-off; since 1.9.0 liquidctl reads status through the bound hwmon driver unless direct access is forced, while its fan and lighting commands always go directly to the device; its direct initialization can write fan modes (command `0x28`). |
| S10 | OpenRGB at commit [`9c8911c6888a12213901983aace9c96fd0ffc2dc`](https://gitlab.com/CalcProgrammer1/OpenRGB/-/tree/9c8911c6888a12213901983aace9c96fd0ffc2dc): `Controllers/CorsairLightingNodeController/CorsairLightingNodeController.cpp` (SHA-256 `5e7089294ae9508dc7759c23e59d28d009a5891c4cc5e059de682f4780a0eedb`) and `CorsairLightingNodeControllerDetect.cpp` (SHA-256 `13fc1d8230f2a3203c7fb3fb708048c7afb0fb7c430af8b40edbbe161f8ba533`), GPL-2.0-or-later | **lead-only (copyleft)**: OpenRGB opens `1B1C:0C10` and `1B1C:1D00` as HID devices, sends each lighting request followed by a bounded wait for a reply, and while it runs sends a lighting commit whenever more than five seconds have passed since the last one, because the device otherwise reverts to its default lighting. Its own lock is a user-space mutex that the kernel driver does not take. |
| S11 | linux-hardware.org [device `usb:1b1c-0c10`](https://linux-hardware.org/?id=usb:1b1c-0c10) (name Corsair Commander PRO, class `03-00-00`, 256 computers) with the user comments on computers `0f25a49c9c5c` (MSI MAG B550 TOMAHAWK, Arch, status works) and `6cff732fead1` (Gigabyte X570 AORUS MASTER, Fedora 34, "Linux 5.10+"); [device `usb:1b1c-1d00`](https://linux-hardware.org/?id=usb:1b1c-1d00) (name Corsair 1000D, class `03-00-00`, 20 computers, no sensors output), retrieved 2026-11-29 | Independent observations, not maintainer-accepted. `6cff732fead1`: chip `corsaircpro-hid-3-3f` on a HID adapter with unlabelled `in0` 11.88 V, `in1` 5.04 V, `in2` 3.41 V, `fan1 4pin` 657, `fan2 4pin` 655, `fan3 4pin` 1025, `fan4 4pin` 280, `fan5 3pin` 768 and `fan6 4pin` 1264 RPM, and unlabelled `temp1`–`temp4` 33.9, 30.0, 31.1 and 31.8 °C. `0f25a49c9c5c`: chip `corsaircpro-hid-3-6` with user-configured `sensors` labels, three voltages (12.03, 5.02, 3.34 V), three fans (3468, 1461 and 0 RPM) and four temperatures (36.5–41.8 °C); the user reports that reading sensors and setting speeds works. Kernel releases are not recorded. |
| S12 | FanControl.CorsairLink [README at commit `4bf8cbb5bed2a354fd53ddebc2c86058c1d1c2b6`](https://github.com/EvanMulawski/FanControl.CorsairLink/blob/4bf8cbb5bed2a354fd53ddebc2c86058c1d1c2b6/README.md) (SHA-256 `fe5bf18027b540c324f1ec484553f7989e5e3638abcf431480c1347246ed9a7c`), Device Support, Interoperability and Compatibility sections | Third-party statement; the repository declares no license. Non-normative: used only for the Windows notes. It lists Commander PRO `0c10` and Commander PRO (Obsidian 1000D) `1d00`, synchronizes its own device access with the named mutex `Global\CorsairLinkReadWriteGuardMutex`, and marks Corsair iCUE as not compatible. |
| S13 | [`usb.ids`](http://www.linux-usb.org/usb.ids) version 2026.11.25, vendor `1b1c` | Public identifier database. It lists `0c0b` Lighting Node Pro and lists neither `0c10` nor `1d00`, so the identity rests on S4, S5, S9, S10 and S11. |
| S14 | [NZXT Kraken X42–X72 specification](cooler-nzxt-kraken-x42-x72.md) revision 2, Sources S4, S11, S12 and S14, section Windows HID transport | Repository specification. Reused for the Linux HID device name and `HID_ID` uevent formats and the HID driver `new_id` attribute (lead-only there), the Microsoft Windows HID and `CreateFileW` sharing facts (primary there), and jiffies not advancing during suspend (lead-only there). |
| S15 | [Corsair HXi/RMi PSU specification](psu-corsair-hxi-rmi-linux-hwmon.md) revision 1, Open questions 1–3 | Repository specification. Reused for the unresolved iCUE arbitration on Windows. |

## Model inventory

Each row is keyed by the USB identity that selects a request set and a
driver binding. Product names are evidence; they never select a path.

| Models | USB identity (vendor:product) | Linux `corsair-cpro` binding | Disposition in this revision |
| --- | --- | --- | --- |
| Commander PRO (CL-9011110-WW) | `1B1C:0C10` | Bound since v5.9 (S4, S5, S6). Observed (S11). | This specification, Experimental. |
| Commander PRO built into the Obsidian 1000D | `1B1C:1D00` | Bound since v5.9 (S4, S5, S6). Device listed, no sensors output (S11). | This specification, Experimental. S6 states that the two identities seem to differ only in presets. |
| Lighting Node Pro, Lighting Node Core | `1B1C:0C0B`, `1B1C:0C1A` (S9, S13) | Not bound (S5) | Nothing to read: no fans or probes, no status (S9). Unsupported. |
| Commander CORE, Commander CORE XT, iCUE LINK Hub | `1B1C:0C1C`, `1B1C:0C2A`, `1B1C:0C3F` (S12) | No in-tree hwmon driver | Unsupported. Outside this specification; dispositioned with the other #2530 targets. |

## Detection

| Condition | Gate kind | Source |
| --- | --- | --- |
| A HID device on the Linux HID bus whose sysfs name is `0003:1B1C:<PID>.<seq>` and whose `uevent` `HID_ID` is `0003:00001B1C:0000<PID>`, with `<PID>` `0C10` or `1D00` (four uppercase hex digits in the name, eight in `HID_ID`) | mechanism: selects the Commander PRO request set that the bound driver's match table defines; excludes a device added to the driver through its `new_id` attribute | S4, S5, S14 (lead-only name and uevent formats), S11 |
| That HID device's `subsystem` link resolves to `/sys/bus/hid` and its `driver` link resolves to `/sys/bus/hid/drivers/corsair-cpro` | mechanism: the bound driver defines the ABI and the device requests behind each read | S4, S5 |
| Exactly one hwmon child `<hid device>/hwmon/hwmonN` exists, its `name` is `corsaircpro`, its `device` link resolves to the same HID device, and `/sys/class/hwmon/hwmonN` resolves to that child | mechanism: hwmon chip kind and ownership | S3, S5, S11 |
| The child's attribute set matches Published attributes: `in0_input`, `in1_input` and `in2_input` exist; no `tempN_input` with N above 4, `fanN_input` with N above 6 or `inN_input` with N above 2 exists; no `tempN_label` and no `inN_label` exists | mechanism: the channel set detects a changed ABI | S4, S5, S11 |
| Per fan channel, `fanN_label` exists and is exactly `fanN 3pin`, `fanN 4pin` or `fanN other` with the same N | mechanism: the label confirms that the device reported a fan on this header at bind and that index N is the header | S4, S5, S11 |
| The running kernel's release, read from `/proc/sys/kernel/osrelease` or the `uname(2)` release field, begins with a major and minor version of 6.9 or later | safety: before the May 2024 fixes, a reply caused by another `hidraw` user could overwrite the request the driver was sending, so that an application read could make the device receive unintended bytes (S6). Mainline v6.9 and every later release carry the fix. The gate is conservative: stable kernels that received the fix (S7) are excluded too | S5, S6, S7 |
| Per value, the value is within the admitted range in Read procedure | mechanism (plausibility) | S1, S3, [ADR 0011](../../adr/0011-experimental-sensor-enablement.md) |

The product name, whether the controller is a stand-alone unit or
built into a 1000D, the firmware and bootloader versions, the
distribution, the kernel version beyond the safety gate, the `hwmonN`
number and the HID sequence suffix are evidence identities or session
enumeration details. They never gate a read. The firmware and
bootloader versions exist only in debugfs and are not read.

A kernel release string that does not begin with two decimal numbers
separated by a dot fails the safety gate.

| Scope | Status | Default enablement |
| --- | --- | --- |
| Linux, already bound `corsair-cpro` endpoint on `1B1C:0C10` or `1B1C:1D00`, kernel 6.9 or later: probe temperatures `temp1`–`temp4` and fan RPM `fan1`–`fan6`, for the channels the endpoint offers | Primary: S1 (six fan headers, four thermistors, Zero-RPM mode, ambient placement), S2 (1000D contains a Commander PRO), S3 (units), S4 (ABI, channel meaning, the fan label as the device-detected fan type). Lead-only S5: USB match, driver and hwmon names, label text, one device exchange per input read with the command codes in Per-read transactions, no caching, 300 ms timeout, status-to-error mapping, reply-size check from v6.16, channel visibility fixed at bind, no resume handling, reply switching with `hidraw` users. Lead-only S6: the two identities differ only in presets; the request-overwrite hazard and its fix in v6.9; signed temperature from v6.19. Lead-only S7: stable backports (evidence only). Lead-only S8: per-device read lock, no thermal polling without a device-tree zone. Lead-only S9: request set, byte order and units; connection detection at power-on. Lead-only S10: OpenRGB's steady request stream. Independent observation S11 (`6cff732fead1`, `0f25a49c9c5c`) corroborates the identity, chip name, HID adapter, fan label forms, unlabelled temperatures and plausible values; it is not maintainer-accepted. No maintainer-accepted hardware dump exists. No observation exists for `1B1C:1D00`. | Experimental |
| Linux, same endpoint and gates: SATA input voltages `in0`–`in2` | Everything in the row above. Primary S4: the three files are the voltages on SATA 12 V, 5 V and 3.3 V. Primary S1: the controller's power input ranges. Lead-only S5, S9: command `0x12` with rail parameter 0, 1, 2, millivolts. S11 corroborates values on both observed units. | Experimental |
| Same endpoint on a kernel release below 6.9 | The request-overwrite hazard cannot be excluded (S6); stable kernels that carry the fix (S7) are not distinguished by any sysfs attribute. See Open question 1. | Unsupported by this revision. Not read. |
| `fanN_target`, `pwmN`, debugfs entries | Control attributes (S3, S4). Reading `fanN_target` returns only a value the driver itself set; reading `pwmN` sends a query that fails unless a fixed duty was set through the driver (S5). Debugfs needs root. | Not read. Never written. |
| Linux `hidraw` access | The bound driver owns the request/reply exchange; a second host switches replies with it (S5, S6). | Unsupported |
| Windows direct HID access | See Windows notes and Open question 9. | Unsupported |
| Lighting Node Pro and Core, Commander CORE family | See Model inventory. | Unsupported |

## Published attributes

| Attribute | Label (exact) | Meaning | Units | Source |
| --- | --- | --- | --- | --- |
| `temp1_input`–`temp4_input` | none | Temperature of the thermistor probe on header Temp 1–4 | millidegree Celsius | S1 p. 10, S3, S4; S5, S9 index-to-header mapping |
| `fan1_input`–`fan6_input` | `fanN 3pin`, `fanN 4pin` or `fanN other` | Speed of the fan on header Fan 1–6 | RPM | S1 p. 9, S3, S4; S5 label text; S5, S9 index-to-header mapping |
| `in0_input` | none | Voltage on the 12 V line of the controller's SATA power input | millivolt | S3, S4; S1 p. 13 |
| `in1_input` | none | Voltage on the 5 V line of the SATA power input | millivolt | S3, S4; S1 p. 13 |
| `in2_input` | none | Voltage on the 3.3 V line of the SATA power input | millivolt | S3, S4; S1 p. 13 |

- Channel indices count from 1 and match the header numbers: device
  channel 0 is `temp1` and `fan1`. **lead-only (copyleft)** S5, S9.
- At bind the driver asks the device which probe headers and fan
  headers are connected. A probe header the device reports as not
  connected has no `tempN_input`. A fan header the device reports as
  not connected has no `fanN_input`, `fanN_label`, `fanN_target` or
  `pwmN`. `in0_input`–`in2_input` always exist. The set does not
  change until the driver binds again. (S5)
- The device's own connection report reflects what it detected when it
  was powered on (S5, S9). A probe or fan connected while the device is
  powered appears only after the device is powered on again and the
  driver binds again.
- The fan label names the fan type the device detected: `3pin` for a
  3-pin DC fan, `4pin` for a 4-pin PWM fan, `other` for any other type
  code. The label text is fixed at bind. (S4, S5)
- The temperature and voltage channels have no label files. (S5, S11)
- The input files have mode `0444`. `fanN_target` and `pwmN` have mode
  `0644`. (S5)
- Reading a label or `name` causes no device traffic. (S5)

## Protocol facts (lead-only, for the safety review)

The application sends none of these requests. They are the requests
the bound kernel driver sends on the application's behalf, recorded so
that the read path can be audited.

| Item | Fact | Source |
| --- | --- | --- |
| Transport | USB HID without report IDs. Each request is one 63-byte output report. The driver accepts as the reply the next input report that arrives while it waits, and from v6.16 requires that report to be exactly 16 bytes. | S5, S6, S9 |
| Request layout | Byte 0 is the command code, byte 1 the channel or rail number, bytes 2 and 3 further parameters (zero for every query below), the remaining bytes zero. | S5, S9 |
| Reply layout | Byte 0 is a status code; data starts at byte 1. The reply does not repeat the command code or the channel. | S5, S9 |
| Status codes | `0x00` success; `0x01` unknown command (error `EOPNOTSUPP`); `0x10` invalid argument to a voltage or temperature query (`EINVAL`); `0x11` temperature of a probe that is not connected (`ENODATA`); `0x12` duty readback of a fan that is not under fixed-duty control (`ENODATA`); any other value `EIO`. | S5 |
| Temperature query `0x11` | Parameter: probe channel 0–3. Data bytes 1–2: big-endian signed 16-bit value in hundredths of a degree Celsius. | S5, S9 |
| Fan speed query `0x21` | Parameter: fan channel 0–5. Data bytes 1–2: big-endian unsigned 16-bit RPM. | S5, S9 |
| Voltage query `0x12` | Parameter: 0 for 12 V, 1 for 5 V, 2 for 3.3 V. Data bytes 1–2: big-endian unsigned 16-bit millivolts. | S5, S9 |
| Connection queries | `0x10`: bytes 1–4, one per probe, 0 not connected, 1 connected. `0x20`: bytes 1–6, one per fan, 0 not connected, 1 3-pin, 2 4-pin, other values another type. | S5, S9 |
| Version queries | `0x02` firmware version in bytes 1–3; `0x06` bootloader version in bytes 1–2. | S5, S9 |
| Control commands (never sent by the application) | `0x22` duty readback; `0x23` fixed duty in percent and `0x24` target RPM (the driver sends these only when `pwmN` or `fanN_target` is written); `0x25` fan profile and `0x28` fan mode (liquidctl only); lighting commands (liquidctl, OpenRGB). | S5, S9, S10 |

## Per-read transactions

| Attribute read | Device requests the driver sends | Source |
| --- | --- | --- |
| `tempN_input` | One query, `0x11` with channel N − 1 | S5 |
| `fanN_input` | One query, `0x21` with channel N − 1 | S5 |
| `inN_input` | One query, `0x12` with rail N | S5 |
| Any label, `name` | None | S5 |
| `fanN_target` (not read) | None; returns the last value the driver set, or `ENODATA` | S5 |
| `pwmN` (not read) | One query, `0x22` | S5 |

- The driver caches no input. Every input read is a live exchange. The
  driver waits up to 300 ms for a reply; no reply fails the read with
  `ETIMEDOUT`. From v6.16 a reply of the wrong size fails it with
  `EPROTO`. A non-zero status fails it with the error in Protocol
  facts. The 300 ms wait has been the same since v5.9. (S5, S6)
- The driver's own lock serializes its exchanges, so two sysfs readers
  or a reader and a sysfs writer never interleave their exchanges. The
  hwmon core also holds a per-device lock across each attribute read
  and write at v7.3. (S5, S8)
- Nothing ties a reply to the request: the driver takes whatever input
  report arrives first while it waits. A reply that arrives after its
  request timed out can therefore be taken as the reply to the next
  request. (S5)
- At bind the driver sends `0x10` and `0x20`, and from v6.11 also
  `0x02` and `0x06`, before it registers the hwmon device. It sends no
  request at unbind, suspend or resume, and it defines no resume
  handling. (S5, S6)
- The kernel registers no thermal zone for these temperatures unless a
  device-tree thermal zone references the device, so on an ACPI system
  the kernel itself does not poll it. (S8)

Why the read path is read-only on an admitted kernel:

1. Every request an application read causes is a query: `0x11`, `0x21`
   or `0x12`. The driver sends a control command only when `pwmN` or
   `fanN_target` is written, which the application never does. (S5)
2. From v6.9 the driver builds each request in a buffer that no reply
   can overwrite, and resets its reply wait under a lock, so a report
   caused by another `hidraw` user can no longer change the request
   being sent (S6). The safety gate in Detection admits only kernels
   that carry this fix.
3. The requests are the same ones `sensors` or liquidctl in its
   default hwmon mode cause through the same driver (S9). The
   application adds no new kind of request.
4. The application writes no sysfs attribute, opens no `hidraw` node,
   issues no HID ioctl, reads no debugfs, and loads, binds or unbinds
   no driver.

## Read procedure and decode

1. Find HID devices under `/sys/bus/hid/devices` whose name and
   `HID_ID` match the identity gate. If none exists, the scope is
   Unsupported on this machine and nothing else is read.
2. Apply the kernel-release safety gate once per process. If it fails,
   every matching device is Unsupported and nothing else is read.
3. For each matching HID device, apply the driver, hwmon ownership and
   attribute-set gates. A matching HID device without a qualified
   endpoint is Unavailable for this sample. Do not fall back to
   `hidraw`, do not bind, unbind or load a driver, and do not write
   `new_id`.
4. Per qualification, list the channels the endpoint offers: each
   existing `tempN_input` (N 1–4), each existing `fanN_input` (N 1–6)
   and `in0`–`in2`. Read each `fanN_label` once and apply the label
   gate. A fan whose label is missing or differs is Unavailable and its
   input is not read. A probe or fan header without input files is not
   offered: omit it without error.
5. Read the inputs of the offered channels one at a time, in this
   order: `temp1`–`temp4`, `fan1`–`fan6`, `in0`, `in1`, `in2`, skipping
   channels that are not offered. A failed read makes only that channel
   Unavailable for the sample, except as stated in steps 6 and 7. Never
   substitute zero.
6. Timeout limit (product policy). When a read fails with
   `ETIMEDOUT`, mark every remaining channel of that device Unavailable
   for this sample and read nothing more from it until the next sample.
   This bounds the blocking a non-responding device causes to about one
   300 ms timeout per sample. The next request of this application
   starts at least one sampling interval later, but nothing bounds how
   late a reply can arrive: a reply to the request that timed out can
   still be taken as the reply to a later request (Per-read
   transactions). That is the misattribution residual accepted under
   Coexistence (Open question 2).
7. Time limit (product policy). Before each input read, if more than
   1.5 s of `CLOCK_MONOTONIC` time has passed since the sample started,
   mark that channel and every later channel Unavailable for this
   sample. A read can wait behind another process's exchanges on the
   same device, each up to 300 ms (S5, S8). Run the reads on a worker
   that does not block other sensor sources; while a read of a device
   is still outstanding, do not start that device's next sample.
8. Parse each input as a decimal integer. Malformed text is Invalid for
   a fan and Unavailable for any other channel. Convert and admit
   (product policy under ADR 0011; the bounds reject gross decode
   errors and some misattributed replies, not real operating points):

   | Channel | Conversion | Admitted range (inclusive) | Basis |
   | --- | --- | --- | --- |
   | `temp1`–`temp4` | ÷ 1000 → °C | −55 to 125 °C | Existing motherboard temperature policy; the probes measure ambient air inside the case (S1 p. 10) |
   | `fan1`–`fan6` | RPM | 0 to 65535 | 0 is an Inactive Fan Reading, a positive value an Active Fan Reading, anything else an Invalid Fan Reading |
   | `in0` / `in1` / `in2` | ÷ 1000 → V | above 0 to 18 V / above 0 to 7.5 V / above 0 to 4.95 V | 1.5 × nominal, as in the Corsair PSU specification; the controller's listed input ranges 11.4–12.6 V, 4.5–5.5 V and 2.97–3.63 V lie inside (S1 p. 5) |

   Omit a value outside its range for that sample.
9. A fan reading of 0 RPM is normal: the controller supports a
   Zero-RPM fan mode (S1 p. 2), and S11 shows a connected fan at 0 RPM.
   Present it as Inactive, never as a failure. A read failure is
   Unavailable, never 0.
10. A temperature read that fails with `ENODATA` means the device
    reports that probe as not connected. Present it as Unavailable for
    that sample and keep reading it in later samples.

Cadence and cost. A full sample is at most 13 exchanges: four
temperatures, six fans and three voltages (S5). Sample at most once
per second per device, and only while these readings are requested
(visible, or an explicit background consumer). Reading faster adds
device traffic and raises the chance of switched replies (Coexistence)
without new information.

No resume hold. Unlike the NZXT Kraken X42–X72 endpoint, which serves
a cached report (S14), this driver caches no input (S5): every value
published after a resume comes from a reply the device sent after the
request. The Kraken resume and first-observation rule is therefore not
applied. A request sent just before a suspend whose reply is lost fails
with `ETIMEDOUT` after up to 300 ms of non-suspended time, because the
wait is measured in jiffies (S5, S14); step 6 bounds it. A controller
that loses power during suspend and is re-enumerated by the USB core
appears as a new HID device and is qualified again. Readings right
after the device powers on are recorded in Open question 6.

Attribution and presentation.

- Each qualified HID device is one controller. Readings from different
  controllers are never merged. The `hwmonN` number and the HID
  sequence suffix change across reboots and re-plugs and identify a
  controller only within a session. When an endpoint disappears
  (unplug, unbind), its channels are Unavailable until a qualified
  endpoint is found again.
- Probe temperatures are ambient temperatures at wherever the user
  placed each probe (S1 p. 10). They are not CPU, GPU, coolant or
  motherboard temperatures and never feed those readings.
- A fan channel reports whatever is wired to that header, which can be
  a pump (S11 shows a header labelled by its user as a D5 pump). The
  device does not report what the fan cools. The `3pin`, `4pin` or
  `other` part of the label may be shown as the header's connection
  type.
- `in0`–`in2` are the voltages at the controller's SATA power input,
  not PSU output telemetry. Never merge them with PSU rail readings.
- The channels of one sample are read at different instants. No value
  is derived from another.

## Quirks

- Before v6.19 the driver decodes the temperature as unsigned. A true
  temperature from −0.01 °C down to −327.68 °C is reported as 655.35 °C
  down to 327.68 °C, which step 8 omits. From v6.19 it is decoded as
  signed. **lead-only (copyleft)** S5, S6.
- The temperature value is in hundredths of a degree; the driver
  multiplies it by 10, so `tempN_input` is always a multiple of 10.
  **lead-only (copyleft)** S5.
- Before v6.16 the driver does not check the reply size. The check was
  added after a fuzzing report (S6); liquidctl reads 16-byte replies
  from this device (S9). A shorter report would leave bytes of an
  earlier reply in place. **lead-only (copyleft)** S5, S6, S9.
- On kernels without the May 2024 fixes (mainline v5.9–v6.8, and stable
  releases before the backports in S7), the request buffer and the
  reply buffer are the same, and an input report that arrives while a
  request is built or sent overwrites the request. The device then
  receives the first 16 bytes of that report, beginning with its status
  byte, as the request. Such a report exists only when another host
  sends requests to the device. The safety gate excludes these kernels
  by release number. **lead-only (copyleft)** S5, S6, S7.

## Coexistence

- Linux, `hidraw` users (OpenRGB, liquidctl `set` commands and
  `--direct-access`): the driver keeps the `hidraw` node available for
  user-space tools, and its source states that replies can be switched
  when a `hidraw` user and the driver exchange requests at the same
  time (S5). While another host's request is outstanding, the driver
  can take that host's reply as the reply to the application's read,
  and that host can take the reply meant for the driver.
  OpenRGB, while running, sends a lighting commit at
  least every five seconds and other lighting requests on each change
  (S10). liquidctl since 1.9.0 reads status through the hwmon endpoint,
  but its fan and lighting commands go directly to the device (S9).
  Consequences on an admitted kernel:
  - The application can publish a misattributed value. Some of them
    pass the admitted ranges: a 12 V reply read as a temperature gives
    120.3 °C for 12.03 V, a fan reply of 657 RPM read as a temperature
    gives 6.57 °C, and a 33.9 °C temperature reply read as a fan gives
    3390 RPM. The content of replies to lighting requests is not
    recorded (Open question 3).
  - The other tool can receive a reply meant for the driver. That is
    the same exposure every hwmon reader of this endpoint (`sensors`,
    liquidctl status, desktop monitors) already creates.
  - No device state changes: on an admitted kernel the driver's own
    requests stay queries (Why the read path is read-only).
- Linux, other hwmon consumers (CoolerControl, `sensors`, liquidctl
  status): sysfs readers and writers share the driver lock (S5, S8) and
  do not switch replies with each other. A `pwmN` or `fanN_target`
  write by another process delays the application's read by one
  exchange.
- Corsair iCUE does not run on Linux. A Windows guest with the
  controller passed through owns the USB device; the host then has no
  bound endpoint, which this scope reports as Unavailable.

## Windows notes (scope Unsupported)

No Windows implementation is admitted by this revision. Recorded for
the follow-up:

- The controller is a HID device with a vendor request/reply protocol
  without report IDs (S5, S9). Windows HID enumeration, identity
  queries, shared opening and `ERROR_SHARING_VIOLATION` behave as
  recorded in S14.
- With no kernel driver in between, the application itself would send
  each query. A reply carries no echo of its request (S5), so a reply
  switched with another program cannot be detected.
- Corsair iCUE controls the fans and lighting and monitors the probes
  through this controller (S1 p. 2). FanControl.CorsairLink marks iCUE
  as not compatible and synchronizes only with programs that take
  `Global\CorsairLinkReadWriteGuardMutex` (S12). OpenRGB on Windows
  opens the same identities (S10). iCUE's open mode and arbitration are
  unknown (S15, Open question 1 there).

## Safety notes

- The Linux path reads sysfs attributes only. It writes no sysfs
  attribute, opens no `hidraw` node, issues no HID ioctl, reads no
  debugfs, loads, binds or unbinds no driver and needs no elevation.
- Never write `pwmN` or `fanN_target`. Never read `pwmN` or
  `fanN_target`; they are outside the scoped readings.
- Do not read anything from an endpoint on a kernel release below 6.9.
- Nothing on any platform may send a request to this device directly.
- Windows: do not open the device.

## Synthetic fixture acceptance

All fixtures are synthetic. Values of the first case are taken from
the S11 observation on computer `6cff732fead1`.

| Case | Expected result |
| --- | --- |
| Kernel `6.12.9-arch1-1`; qualified endpoint on `0003:1B1C:0C10.003F`; `temp1_input`–`temp4_input`, `fan1_input`–`fan6_input`, `in0_input`–`in2_input` present; labels `fan1 4pin`, `fan2 4pin`, `fan3 4pin`, `fan4 4pin`, `fan5 3pin`, `fan6 4pin`; inputs `33900`, `30000`, `31100`, `31800`, `657`, `655`, `1025`, `280`, `768`, `1264`, `11880`, `5040`, `3410` | Probes 33.9, 30.0, 31.1, 31.8 °C; fans 657, 655, 1025, 280, 768 (3-pin), 1264 RPM Active; SATA 12 V 11.88 V, 5 V 5.04 V, 3.3 V 3.41 V; one controller. Only labels and these inputs are read; nothing is written. |
| Same endpoint, only `temp1_input`, `temp2_input` and `fan1_input`–`fan3_input` present | Two probes and three fans offered; the other headers omitted without error; voltages read. |
| Same endpoint, `fan3_input` `0` | Fan 3 Inactive; others unchanged. |
| Kernel `6.8.0-49-generic` with a qualified-looking endpoint | Unsupported; no input reads. |
| Kernel `5.15.0-125-generic` | Unsupported; no input reads. |
| Kernel release `custom` | Safety gate fails; no input reads. |
| Kernel `6.9.0`, endpoint on `0003:1B1C:1D00.0004` with the full attribute set | Same handling as `0C10`. |
| `temp2_input` fails with `ENODATA` | Probe 2 Unavailable for this sample and read again next sample; others preserved. |
| `fan4_input` fails with `ETIMEDOUT` | Fans 4–6 and all voltages Unavailable for this sample; no further reads of that device until the next sample; earlier channels preserved. |
| `in1_input` fails with `EPROTO` or `EIO` | `in1` Unavailable; siblings preserved. |
| The read of `fan2_input` starts 1.6 s after the sample start | Fans 2–6 and all voltages Unavailable for this sample. |
| Previous sample's read still outstanding when the next sample is due | No new sample for that device. |
| `temp1_input` `654360` (pre-v6.19 decode of −1.00 °C) | `temp1` omitted. |
| `temp1_input` `-1000` (v6.19 or later) | Published as −1.0 °C. |
| `temp3_input` `125010` | `temp3` omitted. |
| `in0_input` `0` or `18001` | `in0` omitted. |
| `in2_input` `3300` | Published as 3.30 V. |
| `fan5_input` `65536`, negative or malformed | Fan 5 Invalid Fan Reading. |
| `fan2_label` `fan3 4pin`, or `fan2_label` missing with `fan2_input` present | Fan 2 Unavailable; `fan2_input` not read. |
| `fan1_label` `fan1 other` | Fan 1 read normally. |
| `temp1_label` or `in0_label` exists, or `temp5_input`, `fan7_input` or `in3_input` exists, or `in2_input` is missing | Endpoint Unavailable; no input reads. |
| hwmon `corsaircpro` whose HID parent is `0003:1B1C:0C0B.0002` | Not this scope; no input reads. |
| HID device `0003:1B1C:0C10.0006` bound to `hid-generic`, unbound, or without a hwmon child | Unavailable; no `hidraw` access and no driver action. |
| hwmon `device` link not resolving to the matching HID device, class link not resolving to the child, or two hwmon children | Unavailable; no input reads. |
| Two qualified HID devices | Two independent controllers; never merged. |
| Endpoint removed, then present again with a new `hwmonN` and HID sequence | Unavailable while absent; readings resume after re-qualification, with no hold. |
| First sample after a resume, all reads succeed | Published; no resume hold. |
| `pwm1` and `fan1_target` present | Neither read nor written. |
| No `1B1C:0C10` or `1B1C:1D00` HID device | Unsupported; no hwmon reads for this scope. |

## Open questions

1. Non-blocking for #2530 Linux hwmon scope: the safety gate admits
   only mainline releases that carry the fix, and excluded kernels are
   Unsupported rather than read.
   The gate excludes stable kernels that received the fix: 5.10.217,
   5.15.159, 6.1.91, 6.6.31 and 6.8.10 carry it (S7), and so may
   distribution kernels such as Ubuntu 22.04, Ubuntu 24.04 GA and Debian
   12, whose release strings do not show the upstream point release. No
   sysfs attribute distinguishes a fixed driver from an unfixed one.
   Widening needs a sourced way to identify a fixed kernel, for example
   distribution changelog evidence per kernel package, and a
   maintainer decision.
2. Non-blocking for #2530 Linux hwmon scope: the residual is stated
   under Coexistence and accepted for the Experimental scopes, as the
   Corsair PSU specification accepts it for direct-access tools; the
   application changes no device state on an admitted kernel.
   No sourced method detects whether another process is exchanging
   requests with the controller through `hidraw`. Process file
   descriptor scans are incomplete without privileges. While OpenRGB or
   a liquidctl command runs, a published value can come from another
   host's reply. After a read times out, a published value can also
   come from the late reply to that read (Read procedure and decode,
   step 6).
3. Non-blocking for #2530 Linux hwmon scope: a lighting reply read as a
   temperature, fan or voltage is either omitted by the ranges or
   published as a misattributed value under question 2.
   The status and data bytes of the device's replies to lighting
   requests are not recorded. If they carry status `0x00` and zero
   data, a switched lighting reply reads as 0.00 °C, 0 RPM (Inactive)
   or 0 V (omitted).
4. Non-blocking for #2530 Linux hwmon scope: a probe that the driver
   offers but the device no longer reads either fails with `ENODATA`
   (Unavailable) or yields a value that passes or fails the ranges; no
   value is invented.
   What the device reports for a probe unplugged after power-on is not
   recorded: the not-connected status `0x11` (S5), or a reading from
   the open input. Which temperature an open or shorted thermistor
   produces is not recorded either.
5. Non-blocking for #2530 Linux hwmon scope: a removed fan reads as
   Inactive or Unavailable, never as a fault on another channel.
   What the device reports for a fan unplugged after power-on is not
   recorded; S9 says only that liquidctl shows 0 for a fan or probe
   that is not connected. A removed fan may therefore show as Inactive
   until the device is powered on again and the driver rebinds.
6. Non-blocking for #2530 Linux hwmon scope: every value is a live
   reply, and readings after a device restart are real readings of the
   restarted device.
   Whether the controller loses power during suspend (it connects to
   both a SATA power connector and an internal USB header, S1 p. 12–13) and whether the USB
   core then re-enumerates it is not recorded. If it restarts
   without re-enumeration, the driver keeps the connection set from its
   original bind while the device detects connections again; fans can
   briefly read 0 RPM while spinning up, and the first requests can
   time out. S9 recommends initializing the device after resume; the
   kernel driver sends no request at resume (S5), and S11 shows working
   readings without such a step.
7. Non-blocking for #2530 Linux hwmon scope: a 0 V or absent 3.3 V
   reading is omitted by the range and never shown as 0 V.
   Whether `in2` reads 0 when the SATA cable has no 3.3 V conductor,
   and whether the controller's logic then runs from another supply,
   is not recorded. S1 lists a 2.97–3.63 V logic input range.
8. Non-blocking for #2530 Linux hwmon scope: both identities share one
   driver path, and the 1000D row stays Experimental.
   No sensors output exists for `1B1C:1D00` (S11). S6 states the two
   identities seem to differ only in presets.
9. Non-blocking for #2530 Linux hwmon scope: Windows only, and that
   scope stays Unsupported.
   Enabling Windows needs iCUE's open mode and arbitration (S15), a
   report descriptor or `HidP_GetCaps` capture of this controller, and
   a way to tell the application's replies from those of iCUE, OpenRGB
   or FanControl.CorsairLink, none of which this protocol provides.
10. Non-blocking for #2530 Linux hwmon scope: presentation is an App
    and frontend modelling decision, not a hardware fact; channel roles,
    units and attribution above are complete.
    The proposed external sensor device model (PR #2827) has no fan
    controller kind, no channel index for several probes or fans of one
    device and no role for a controller's SATA input voltage. It names
    `FanController` and a channel index as later additions for #2530.
    They are decided in the implementation design review.
11. Non-blocking for #2530 Linux hwmon scope: the scope is live-only
    and stores no history, so session-local identity suffices.
    No stable per-controller identity across reboots is established.
    S9 states that the device has no serial number.

## Revision history

| Revision | Date | Change |
| --- | --- | --- |
| 1 | 2026-11-29 | Initial version. Propose Implementation-ready for two Experimental Linux `corsair-cpro` hwmon scopes on USB `1B1C:0C10` and `1B1C:1D00`: probe temperatures and fan RPM, and SATA input voltages. Record the per-read device queries, the 300 ms timeout and the timeout and time limits, the absence of caching and of a resume hold, reply switching with `hidraw` users and its residual, the request-overwrite hazard of kernels before v6.9 with a conservative kernel-release safety gate, admitted ranges, the Windows blockers, and a disposition for the Lighting Node and Commander CORE identities. |
