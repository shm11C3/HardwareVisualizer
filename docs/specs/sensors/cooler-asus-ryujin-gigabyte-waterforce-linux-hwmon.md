# Spec: ASUS ROG Ryujin and Gigabyte AORUS Waterforce X coolant temperature, pump and fan RPM through Linux hwmon

| Field       | Value                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                            |
| ----------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Revision    | 1                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                |
| Status      | Implementation-ready (rev 1)                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                     |
| Scope       | Experimental, read-only coolant temperature, pump RPM and fan RPM for ASUS ROG Ryujin coolers (USB vendor `0x0B05`, products `0x1988`, `0x1BCB`, `0x1ADE`, `0x1ADA`, `0x1AA2`) through an already bound Linux `rog_ryujin` hwmon endpoint, and for Gigabyte AORUS Waterforce X240, X280 and X360 coolers (USB `1044:7A4D`) through an already bound Linux `waterforce` hwmon endpoint. Records the device queries that each kernel driver sends on the application's behalf. Duty (`pwmN`), LCD, lighting, debugfs, Linux `hidraw` access, Windows direct HID access and every other Ryujin or Waterforce identity are out of scope or Unsupported; the Identity inventory gives each one a disposition. No duty, pump-source, lighting, screen or firmware command is in scope. |
| Issue phase | Untracked device group under [#2510](https://github.com/shm11C3/HardwareVisualizer/issues/2510), adjacent to [#2530](https://github.com/shm11C3/HardwareVisualizer/issues/2530)                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                  |

ASUS and Gigabyte publish no documentation of these coolers' USB
protocols. Every protocol and driver-behavior fact below rests on
copyleft leads and is tagged lead-only under
[ADR 0023](../../adr/0023-copyleft-derived-facts-for-experimental-scopes.md).
The only enabled scopes are Experimental. The Linux driver
documentation and the generic hwmon ABI documentation are the primary
sources.

Both drivers follow one mechanism, so one document covers them. Neither
cooler is evidenced to send status on its own. Each driver sends a
query to the device when a sysfs input is read and the driver's cached
values are older than a short window, then serves the reply's values
from a cache until the window expires. This differs from the
[NZXT Kraken X42–X72 specification](cooler-nzxt-kraken-x42-x72.md),
where the device pushes reports and no read causes traffic, and from
the [Corsair HXi/RMi specification](psu-corsair-hxi-rmi-linux-hwmon.md),
where every read is a live query without a cache. The two drivers
differ in report layout, channel numbering, cache window, number of
queries per refresh and bind-time traffic; those differences are kept
per driver below.

## Sources

| ID  | Source                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                               | Notes                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                    |
| --- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| S1  | Linux kernel documentation [`Documentation/hwmon/asus_rog_ryujin.rst` at v7.4-rc4](https://github.com/torvalds/linux/blob/v7.4-rc4/Documentation/hwmon/asus_rog_ryujin.rst), Git blob `fe072e94d87b129de109f29667680d8c981a1bef` (file SHA-256 `5959c036de56ee281ae80799e14d0289a74ce2061462504473fa9d4a3925091e`), sections Supported devices, Description, Usage notes and Sysfs entries; compared with [the v7.3 file](https://github.com/torvalds/linux/blob/v7.3/Documentation/hwmon/asus_rog_ryujin.rst)                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                       | Primary for the public driver ABI: supported models (RYUJIN II 360; RYUJIN III 360, EXTREME, EVA EDITION and WHITE EDITION), the meaning and unit of `fan1_input`–`fan6_input` and `temp1_input`, the external controller channels reporting zeroes when no fan is attached, the RYUJIN III not exposing those channels, the unsupported LCD, automatic loading and hot swap, and the RYUJIN III pump's 4-pin motherboard-header cable. v7.3 lists the same models without the RYUJIN III 360 and without the pump-cable note.                                                                                                                                           |
| S2  | Linux kernel documentation [`Documentation/hwmon/gigabyte_waterforce.rst` at v7.4-rc4](https://github.com/torvalds/linux/blob/v7.4-rc4/Documentation/hwmon/gigabyte_waterforce.rst), Git blob `d47f3e8516ee74ce39f25719da69d66feb58dcf0` (file SHA-256 `6fee25028a6d0a3609424cd12dcf9ea2c53a5ffbdf32fc16bd522400be874015`), sections Supported devices, Description, Usage notes, Sysfs entries and Debugfs entries                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                  | Primary for the public driver ABI: supported models (AORUS WATERFORCE X240, X280, X360), the meaning and unit of `fan1_input` (fan), `fan2_input` (pump) and `temp1_input`, fan sensors reporting zeroes when no fan is attached, the debugfs firmware version, unsupported RGB and LCD, automatic loading and hot swap.                                                                                                                                                                                                                                                                                                                                                 |
| S3  | Linux [`drivers/hwmon/asus_rog_ryujin.c` at v7.4-rc4](https://github.com/torvalds/linux/blob/v7.4-rc4/drivers/hwmon/asus_rog_ryujin.c), Git blob `eaefd0cf8270cf6fbf6ceb548d020ab3dba76f36` (file SHA-256 `5fb1fb8b131a116dc10776c98d139f95edf9f0d4e1536146f367e944cb3c2121`); compared with [v7.3](https://github.com/torvalds/linux/blob/v7.3/drivers/hwmon/asus_rog_ryujin.c) (SHA-256 `295d844ea32e23019a7ffee808c164b007e9cc0a3c42ba61991cce13c0469172`) and [v6.9](https://github.com/torvalds/linux/blob/v6.9/drivers/hwmon/asus_rog_ryujin.c) (SHA-256 `fb1df368f912ed90c9a39a4d38d2088e0956d3feb340f653f22d465d29b66a12`)                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                   | **lead-only (copyleft)** for the USB match table, the per-identity report layout, the HID driver name and hwmon name `rog_ryujin`, the channel labels and visibility, the query bytes, the refresh sequence, the 1.5 s cache window and reply timeout, the absence of any bind-time output report, the parsing of replies caused by other hosts, `hidraw` retention, the hwmon parent and the absence of resume handling.                                                                                                                                                                                                                                                |
| S4  | Linux commits, commit messages: [`ed3e03790c5c`](https://github.com/torvalds/linux/commit/ed3e03790c5c9f29f032dde9bb784e198984a759) (driver added, first in v6.9), [`b4306c0c8e24`](https://github.com/torvalds/linux/commit/b4306c0c8e24f9e031185fb87de45391bc8c7fe9) (locking moved to the hwmon core, v6.19), [`cd258aca0dc4`](https://github.com/torvalds/linux/commit/cd258aca0dc489cfa9206f0a4dfa1715ac54e0aa) and [`21b21a8c202a`](https://github.com/torvalds/linux/commit/21b21a8c202ad1a0a1abb4e29ea45535da834b33) (RYUJIN III EXTREME, EVA and WHITE identities, v7.3), [`8042312e73c5`](https://github.com/torvalds/linux/commit/8042312e73c50de82634ce63eae7cf219464b481) and [`06d48355bf41`](https://github.com/torvalds/linux/commit/06d48355bf41028c1321acda6a4391cd70098be8) (report length checks and reply synchronization, v7.3), [`a719a0a00e8d`](https://github.com/torvalds/linux/commit/a719a0a00e8d3a7b0a383e3d7ee5c336169d4a98) (RYUJIN III 360 identity, v7.4-rc1), [`743b4481b611`](https://github.com/torvalds/linux/commit/743b4481b6112d8ac11c165628daa8e0f0ecf78c) (pump control source, v7.4-rc2) and [`e395bbf3ddf1`](https://github.com/torvalds/linux/commit/e395bbf3ddf1b3175fd3bddaead63a2909b33694) (zero-duty reply handling, v7.4-rc2); the automated review of the [v2 RYUJIN III series](https://ratatoskr.run/linux-hwmon/2026/08/17399220/t), August 2026; and the [RYUJIN III 360 patch thread](https://ratatoskr.run/linux-hwmon/2026/09/17501448/t), September 2026 | **lead-only (copyleft)**: first release of each identity; the protocol is a proprietary USB HID protocol; the external controller is a separate unit bundled with the RYUJIN II 360; before v7.3 a short reply could expose uninitialized bytes as sensor values and a reply could be lost so that a read timed out; before v7.4-rc2 a zero-duty reply could be taken for a write acknowledgement so that a read timed out; reads between hwmon registration and the end of bind time out; with the driver loaded and no duty write, a RYUJIN III 360 kept its pump on the motherboard-header control source; liquidctl behaves the same with the hwmon driver unloaded. |
| S5  | Linux [`drivers/hwmon/gigabyte_waterforce.c` at v7.4-rc4](https://github.com/torvalds/linux/blob/v7.4-rc4/drivers/hwmon/gigabyte_waterforce.c), Git blob `9e96fb9e290e63124175845f0bf814a49c305ce0` (file SHA-256 `04ae8a34370dab172c932cab0e089e3b6bedee728f37e4ec45dc236c8b713818`); compared with [v6.8](https://github.com/torvalds/linux/blob/v6.8/drivers/hwmon/gigabyte_waterforce.c) (SHA-256 `41da1ad010615768c2f45210c27e886961168374cb97a149d052b09dd97c7664`)                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                            | **lead-only (copyleft)** for the USB match, the HID driver name and hwmon name `waterforce`, the channel labels and attribute modes, the query bytes and output report length, the report layout, the 2 s cache window and reply timeout, the bind-time firmware query, the parsing of replies caused by other hosts, `hidraw` retention, the hwmon parent and the absence of resume handling. The v6.8 and v7.4-rc4 read paths differ only in two report length checks and one error path.                                                                                                                                                                              |
| S6  | Linux commits, commit messages: [`42ac68e3d4ba`](https://github.com/torvalds/linux/commit/42ac68e3d4ba06ad17bc56b790dbccc37e76e0ba) (driver added, first in v6.8), [`41c71105a845`](https://github.com/torvalds/linux/commit/41c71105a845ec1458680f01644d032a5fbbe0d9) and [`97aab852c4b9`](https://github.com/torvalds/linux/commit/97aab852c4b9e1b378de48a55f8c9b8d76c36ccc) (locking fixes, v6.8), [`ff0c5c53d082`](https://github.com/torvalds/linux/commit/ff0c5c53d08274e200b48a4d53aa078265e873cb) (bind failure path, v7.2), [`400be69515c3`](https://github.com/torvalds/linux/commit/400be69515c327ced60082b27ede902a8d93cbdb) (short reports rejected, v7.4-rc1)                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                          | **lead-only (copyleft)**: the protocol is a proprietary USB HID protocol whose offsets the author confirmed on an X240 by observing the official software; user space can cause a status report through `hidraw`; before v7.4-rc1 a truncated report could update the readings with unrelated data.                                                                                                                                                                                                                                                                                                                                                                      |
| S7  | Linux [`drivers/hid/usbhid/hid-core.c` at v7.4-rc4](https://github.com/torvalds/linux/blob/v7.4-rc4/drivers/hid/usbhid/hid-core.c) (file SHA-256 `6a6bef9609f6f086ea530bea8f8d4de6260e624322208ec9d5751556d6ed9d5a`), output report path, and [`include/linux/usb.h` at v7.4-rc4](https://github.com/torvalds/linux/blob/v7.4-rc4/include/linux/usb.h), control timeouts                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                             | **lead-only (copyleft)**: an output report on a USB HID device is sent as an interrupt transfer that waits up to 5000 ms, and fails when the interface has no interrupt OUT endpoint.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                    |
| S8  | liquidctl at commit [`292dc561361cfbc0cdee155c26662131fe160989`](https://github.com/liquidctl/liquidctl/tree/292dc561361cfbc0cdee155c26662131fe160989): [`liquidctl/driver/asus_ryujin.py`](https://github.com/liquidctl/liquidctl/blob/292dc561361cfbc0cdee155c26662131fe160989/liquidctl/driver/asus_ryujin.py) (SHA-256 `2675e09228559a957c3f6806d4582643fbde3537924cb28131a19738da25e6b5`), [`docs/asus-ryujin-guide.md`](https://github.com/liquidctl/liquidctl/blob/292dc561361cfbc0cdee155c26662131fe160989/docs/asus-ryujin-guide.md) and [`docs/asus-ryujin3-guide.md`](https://github.com/liquidctl/liquidctl/blob/292dc561361cfbc0cdee155c26662131fe160989/docs/asus-ryujin3-guide.md), GPL-3.0-or-later; driver list of the same commit                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                  | **lead-only (copyleft)**: liquidctl supports the five Ryujin identities since 1.14.0 (RYUJIN II) and 1.16.0 (RYUJIN III) over `hidraw` with the same four queries and a 65-byte report, does not defer to the bound hwmon driver for these coolers, discards queued reports before each query and rejects a reply with an unexpected header; it needs no initialization; it also sends a firmware query that the kernel driver never sends; example readings. liquidctl has no Waterforce driver.                                                                                                                                                                        |
| S9  | liquidctl [issue #677](https://github.com/liquidctl/liquidctl/issues/677), "ASUS ROG RYUJIN III 360 ARGB", February 23–28, 2024                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                      | Independent observation, not maintainer-accepted. A cooler the reporter names ROG RYUJIN III 360 ARGB enumerates as `0b05:1988` with product string `ROG RYUJIN II`; interface 0 is vendor-specific without a driver and interface 1 is HID bound to `usbhid`. Through liquidctl `hidraw` access with the RYUJIN II layout: liquid 22.1 °C, pump 2700 rpm, pump fan 1890 rpm, external fan 1 1350 rpm, external fans 2–4 0 rpm. No hwmon endpoint is shown.                                                                                                                                                                                                              |
| S10 | linux-hardware.org device pages, retrieved 2026-11-29: [`usb:0b05-1988`](https://linux-hardware.org/?id=usb:0b05-1988), [`usb:0b05-1aa2`](https://linux-hardware.org/?id=usb:0b05-1aa2), [`usb:0b05-1ada`](https://linux-hardware.org/?id=usb:0b05-1ada), [`usb:0b05-1bcb`](https://linux-hardware.org/?id=usb:0b05-1bcb), [`usb:0b05-1ade`](https://linux-hardware.org/?id=usb:0b05-1ade), [`usb:1044-7a4d`](https://linux-hardware.org/?id=usb:1044-7a4d), [`usb:1044-7a51`](https://linux-hardware.org/?id=usb:1044-7a51), [`usb:0414-7a5e`](https://linux-hardware.org/?id=usb:0414-7a5e)                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                        | Independent observations, not maintainer-accepted, used only for the installed-base ranking: device names and the number of reporting computers in each Status section. The Ryujin pages list device class `ff-00-00` and no driver up to 7.1; the `1044:7a4d` page names the device `Castor3` with class `03-00-00`.                                                                                                                                                                                                                                                                                                                                                    |
| S11 | liquidctl [issue #167](https://github.com/liquidctl/liquidctl/issues/167), "Aorus Liquid Cooler support?", 2020–2022                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                 | Third-party observations, used only for the Identity inventory: `1044:7a46` (mass storage and HID interfaces) on an AORUS Liquid Cooler and `1044:7a51` (`GIGABYTE CPU Cooler`) on an AORUS Waterforce 240.                                                                                                                                                                                                                                                                                                                                                                                                                                                              |
| S12 | Khaldor48, [`aorus-waterforce-linux` README](https://github.com/Khaldor48/aorus-waterforce-linux) (MIT), retrieved 2026-11-29                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                        | Third-party statement, used only for the Identity inventory: on the non-X Waterforce `1044:7a51` the kernel does not bind the vendor HID interface, and the cooler runs its own curves from a CPU temperature that the host sends once per second.                                                                                                                                                                                                                                                                                                                                                                                                                       |
| S13 | Reusek, [`waterforce-driver` README](https://github.com/Reusek/waterforce-driver) (no license declared), retrieved 2026-11-29                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                        | Third-party statement, used only for a Detection gate and Open questions: an out-of-tree fork of the Waterforce driver keeps the module name and the hwmon name `waterforce`, makes `pwm1` and `pwm2` writable and adds `pwm1_enable`, `pwm2_enable`, `fan1_target`, `fan2_target`, `fan_profile` and `pump_profile`.                                                                                                                                                                                                                                                                                                                                                    |
| S14 | Lyude Paul, [*[PATCH v2] usb: core: Add quirk for Gigabyte Aorus Waterforce X II AIO coolers*](https://ratatoskr.run/linux-usb/2026/08/17455494), linux-usb, August 24, 2026; [`drivers/usb/core/quirks.c` on `master`](https://github.com/torvalds/linux/blob/master/drivers/usb/core/quirks.c) as of 2026-11-29                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                    | **lead-only (copyleft)**, used only for the Identity inventory: the Waterforce X II enumerates as `0414:7a5e` (ITE Castor3), fails to reset at resume and disconnects and re-enumerates about two seconds later. The proposed quirk is not in `master`.                                                                                                                                                                                                                                                                                                                                                                                                                  |
| S15 | [NZXT Kraken X42–X72 specification](cooler-nzxt-kraken-x42-x72.md) revision 2: Sources S4, S14 and S15, section Quirks (resume rule) and section Windows HID transport                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                               | Repository specification. Reused for the Linux HID device name and `HID_ID` formats and the HID driver `new_id` attribute (lead-only there), jiffies advancing from `CLOCK_MONOTONIC` (lead-only there), the `CLOCK_MONOTONIC` and `CLOCK_BOOTTIME` semantics (primary there), the resume and first-observation rule, and the Windows HID facts (primary there).                                                                                                                                                                                                                                                                                                         |
| S16 | [Corsair HXi/RMi specification](psu-corsair-hxi-rmi-linux-hwmon.md) revision 1, Sources S2 and S6                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                    | Repository specification. Reused for the generic hwmon ABI at v7.3 (`name` without dashes, RPM and millidegree units; primary there) and the hwmon core's per-device lock across each attribute read from v6.19 (lead-only there).                                                                                                                                                                                                                                                                                                                                                                                                                                       |

## Identity inventory and installed-base ranking

Each row is keyed by the USB identity that selects a driver binding
and a report layout. Product names are evidence; they never select a
path. The counts are linux-hardware.org computers that reported the
identity (S10). They indicate relative Linux presence, not market
share.

| Rank | Identity (vendor:product)                                                                                                                                     | Products (evidence)                                                    | Reporting computers (S10) | Linux binding                                             | Disposition in this revision                                                                                                                              |
| ---- | ------------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------- | ------------------------- | --------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 1    | `0B05:1988`                                                                                                                                                   | ROG RYUJIN II 360 (S1); also a unit named ROG RYUJIN III 360 ARGB (S9) | 24                        | `rog_ryujin` since v6.9, RYUJIN II report layout (S3, S4) | This specification: coolant, pump and internal fan Experimental; external controller fans 1–4 Experimental in their own row.                              |
| 2    | `1044:7A4D`                                                                                                                                                   | AORUS WATERFORCE X240, X280, X360 (S2)                                 | 24                        | `waterforce` since v6.8 (S5, S6)                          | This specification: coolant, fan and pump Experimental.                                                                                                   |
| 3    | `0B05:1AA2`                                                                                                                                                   | ROG RYUJIN III 360 (S1, S4)                                            | 21                        | `rog_ryujin` since v7.4-rc1, RYUJIN III layout (S3, S4)   | This specification: coolant, pump and internal fan Experimental.                                                                                          |
| 4    | `1044:7A51`                                                                                                                                                   | AORUS WATERFORCE 240/280/360, non-X (S11, S12)                         | 12 unique of 14 entries   | None; the vendor HID interface is not bound (S12)         | Unsupported. The cooler expects the host to send a CPU temperature (S12), and no driver exposes readings. Follow-up only with a read-only evidenced path. |
| 5    | `0B05:1ADA`                                                                                                                                                   | ROG RYUJIN III WHITE EDITION (S1)                                      | 7                         | `rog_ryujin` since v7.3, RYUJIN III layout (S3, S4)       | This specification, as rank 3.                                                                                                                            |
| 6    | `0B05:1BCB`                                                                                                                                                   | ROG RYUJIN III EXTREME (S1)                                            | 6                         | `rog_ryujin` since v7.3, RYUJIN III layout (S3, S4)       | This specification, as rank 3.                                                                                                                            |
| 7    | `0414:7A5E`                                                                                                                                                   | AORUS WATERFORCE X II (S14)                                            | 4                         | None (S14)                                                | Unsupported. No driver; resume re-enumerates the device (S14). Follow-up needs a driver or protocol evidence.                                             |
| 8    | `0B05:1ADE`                                                                                                                                                   | ROG RYUJIN III EVA EDITION (S1)                                        | 1                         | `rog_ryujin` since v7.3, RYUJIN III layout (S3, S4)       | This specification, as rank 3.                                                                                                                            |
| —    | `1044:7A46`                                                                                                                                                   | AORUS Liquid Cooler (S11)                                              | Not retrieved             | None                                                      | Unsupported. No driver or protocol evidence.                                                                                                              |
| —    | Other Ryujin, Ryujin III and Waterforce products with an identity not listed above (for example first-generation ROG RYUJIN, RYUJIN II 240, WATERFORCE EX II) | Unknown identities                                                     | —                         | Not bound by the in-tree drivers                          | Unsupported. A product that presents a listed identity and is bound is covered by that row; its name is evidence only.                                    |

Family totals of the bound identities: Ryujin 59 reporting computers,
Waterforce X 24 (S10). The Ryujin family is the larger Linux target.

## Detection

| Condition                                                                                                                                                                                                                                                                                                                                | Gate kind                                                                                                                                                                                                                                                                                                    | Source                                                            |
| ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ | ----------------------------------------------------------------- |
| A HID device on the Linux HID bus whose sysfs name is `0003:<VID>:<PID>.<seq>` and whose `uevent` `HID_ID` is `0003:0000<VID>:0000<PID>` (four uppercase hex digits each in the name, eight in `HID_ID`), with `<VID>:<PID>` one of `0B05:1988`, `0B05:1BCB`, `0B05:1ADE`, `0B05:1ADA`, `0B05:1AA2` (Ryujin) or `1044:7A4D` (Waterforce) | mechanism: selects the driver and, for Ryujin, the report layout and channel set that the driver's match table assigns to the identity (`1988`: RYUJIN II layout with controller; the other four: RYUJIN III layout without controller); excludes a device added through the HID driver's `new_id` attribute | S1, S2, S3, S5, S15 (lead-only name and `HID_ID` formats), S9     |
| That HID device's `subsystem` link resolves to `/sys/bus/hid` and its `driver` link resolves to `/sys/bus/hid/drivers/rog_ryujin` for a Ryujin identity or `/sys/bus/hid/drivers/waterforce` for `1044:7A4D`                                                                                                                             | mechanism: the bound driver defines the ABI and the device queries behind each read                                                                                                                                                                                                                          | S1, S2, S3, S5                                                    |
| Exactly one hwmon child `<hid device>/hwmon/hwmonN` exists, its `name` is `rog_ryujin` (Ryujin) or `waterforce` (Waterforce), its `device` link resolves to the same HID device, and `/sys/class/hwmon/hwmonN` resolves to that child                                                                                                    | mechanism: hwmon chip kind and ownership                                                                                                                                                                                                                                                                     | S3, S5, S16                                                       |
| The channel set and every label match the identity's row in Published attributes: for `0B05:1988` the `temp1` and `fan1`–`fan6` labels; for the four RYUJIN III identities the `temp1`, `fan1` and `fan2` labels and no `fan3_input` file; for `1044:7A4D` the `temp1`, `fan1` and `fan2` labels                                         | mechanism: detects a changed channel assignment or a driver build with another layout                                                                                                                                                                                                                        | S1, S2, S3, S5                                                    |
| For `1044:7A4D`, none of `pwm1_enable`, `pwm2_enable`, `fan1_target` and `fan2_target` exists on the hwmon child                                                                                                                                                                                                                         | mechanism: the in-tree driver defines none of them; a known out-of-tree build with the same names adds them together with a write path whose read behavior this document does not audit                                                                                                                      | S5, S13                                                           |
| Each input value is within the admitted range in Read procedure                                                                                                                                                                                                                                                                          | mechanism (plausibility)                                                                                                                                                                                                                                                                                     | S16, [ADR 0011](../../adr/0011-experimental-sensor-enablement.md) |

The product name, the USB product string, the firmware version, the
USB serial number, the kernel version, the `hwmonN` number and the
HID sequence suffix are evidence identities or session enumeration
details. They never gate a read, and none of them is read.

| Scope                                                                                                                                                       | Status                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                   | Default enablement      |
| ----------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ----------------------- |
| Linux, already bound `rog_ryujin` endpoint on `0B05:1988`: `temp1` (coolant), `fan1` (pump), `fan2` (internal fan)                                          | Public ABI: S1, S16. Lead-only S3: USB match and RYUJIN II layout, HID driver and hwmon name `rog_ryujin`, labels, the four-query refresh with a 1.5 s window and 1.5 s reply timeout, no bind-time traffic, parsing of replies caused by other hosts, `hidraw` retention. Lead-only S4: first release v6.9; pre-v7.3 and pre-v7.4-rc2 defects listed under Quirks. Lead-only S7: 5000 ms output-report timeout. Lead-only S15: HID name formats, jiffies tracking `CLOCK_MONOTONIC` (the resume rule depends on it). Lead-only S16: hwmon core lock from v6.19. Independent observation S9 (a unit named ROG RYUJIN III 360 ARGB) corroborates the identity, a HID interface on `usbhid` and plausible values through `hidraw`; it shows no hwmon endpoint and is not maintainer-accepted. No maintainer-accepted hardware dump exists. | Experimental            |
| Same endpoint: `fan3`–`fan6` (external controller fans 1–4)                                                                                                 | Everything in the row above. S1: these read 0 when no fan is attached to the controller. Lead-only S3: the controller-speed query and its offsets. S9 shows a non-zero external fan 1 on a unit that its reporter names a RYUJIN III 360 ARGB, whose controller hardware is not documented; see Open question 6.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                         | Experimental            |
| Linux, already bound `rog_ryujin` endpoint on `0B05:1BCB`, `0B05:1ADE`, `0B05:1ADA` or `0B05:1AA2`: `temp1` (coolant), `fan1` (pump), `fan2` (internal fan) | Public ABI: S1, S16. Lead-only S3: USB match and RYUJIN III layout, name, labels, hidden controller channels, the two-query refresh with a 1.5 s window and reply timeout, no bind-time traffic, reply parsing, `hidraw` retention. Lead-only S4: first release v7.3 (`1BCB`, `1ADE`, `1ADA`) and v7.4-rc1 (`1AA2`); the RYUJIN III 360 tested with plausible coolant, pump and fan values; pump control source unchanged by the driver's reads. Lead-only S7, S15, S16 as in the first row. Lead-only S8 corroborates the layout and plausible values on a RYUJIN III EXTREME through `hidraw`. No independent hwmon observation and no maintainer-accepted dump exists.                                                                                                                                                                | Experimental            |
| Linux, already bound `waterforce` endpoint on `1044:7A4D`: `temp1` (coolant), `fan1` (fan), `fan2` (pump)                                                   | Public ABI: S2, S16. Lead-only S5: USB match, HID driver and hwmon name `waterforce`, labels, attribute modes, the one-query refresh with a 2 s window and 2 s reply timeout, the bind-time firmware query, cache refresh from replies caused by other hosts, `hidraw` retention. Lead-only S6: first release v6.8; pre-v7.4-rc1 defect under Quirks. Lead-only S7, S15, S16 as in the first row. No independent observation of the hwmon endpoint and no maintainer-accepted dump exists.                                                                                                                                                                                                                                                                                                                                               | Experimental            |
| `pwm1`–`pwm3`, debugfs `firmware_version`                                                                                                                   | Duty is outside this group's scope. On Ryujin, `pwmN` is writable and a write changes cooler state (S1, S4). Debugfs needs root and duplicates nothing in scope.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                         | Not read, never written |
| Linux `hidraw` access to any identity                                                                                                                       | Not specified: the bound driver performs the query exchange, and a second host shares it (Coexistence).                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                  | Unsupported             |
| Windows direct HID access to any identity                                                                                                                   | See Windows notes and Open questions 1 and 2.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                            | Unsupported             |
| Identities not bound by these drivers                                                                                                                       | See Identity inventory.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                  | Unsupported             |

## Published attributes

| Identity         | Attribute     | Label (exact)            | Meaning                   | Units               | Source            |
| ---------------- | ------------- | ------------------------ | ------------------------- | ------------------- | ----------------- |
| Ryujin, all five | `temp1_input` | `Coolant temp`           | Coolant temperature       | millidegree Celsius | S1, S16; S3 label |
| Ryujin, all five | `fan1_input`  | `Pump speed`             | Pump speed                | RPM                 | S1, S16; S3 label |
| Ryujin, all five | `fan2_input`  | `Internal fan speed`     | Internal fan speed        | RPM                 | S1, S16; S3 label |
| `0B05:1988` only | `fan3_input`  | `Controller fan 1 speed` | External controller fan 1 | RPM                 | S1, S16; S3 label |
| `0B05:1988` only | `fan4_input`  | `Controller fan 2 speed` | External controller fan 2 | RPM                 | S1, S16; S3 label |
| `0B05:1988` only | `fan5_input`  | `Controller fan 3 speed` | External controller fan 3 | RPM                 | S1, S16; S3 label |
| `0B05:1988` only | `fan6_input`  | `Controller fan 4 speed` | External controller fan 4 | RPM                 | S1, S16; S3 label |
| `1044:7A4D`      | `temp1_input` | `Coolant temp`           | Coolant temperature       | millidegree Celsius | S2, S16; S5 label |
| `1044:7A4D`      | `fan1_input`  | `Fan speed`              | Fan speed                 | RPM                 | S2, S16; S5 label |
| `1044:7A4D`      | `fan2_input`  | `Pump speed`             | Pump speed                | RPM                 | S2, S16; S5 label |

- The two drivers number pump and fan in opposite order: on Ryujin
  `fan1` is the pump, on Waterforce `fan2` is the pump (S1, S2). The
  labels are the gate that keeps the roles right.
- On the four RYUJIN III identities the driver hides `fan3`–`fan6`
  and `pwm3`; their files do not exist (S1, S3).
- Ryujin input and label files have mode `0444`; `pwm1`–`pwm3` have
  mode `0644` and a write sends a duty or pump-source command to the
  cooler (S1, S3, S4). Waterforce input, label and `pwm1`/`pwm2` files
  have mode `0444`; `pwm1` and `pwm2` are not listed in S2 (S5).
- Labels are constants in each driver and unchanged since the first
  release (S3, S5). Reading a label or `name` causes no device traffic.
- Ryujin coolant values are whole degrees plus tenths, so
  `temp1_input` is a multiple of 100. Waterforce coolant values are
  whole degrees, so `temp1_input` is a multiple of 1000. Pump and fan
  values are unsigned 16-bit RPM. (S3, S5)

## Device queries the drivers send (lead-only, for the safety review)

The application sends none of these requests. They are the requests
the bound kernel driver sends on the application's behalf, recorded so
that the read path can be audited.

### Ryujin (`rog_ryujin`)

| Item                                                                                               | Fact                                                                                                                                                                                                                                                                                                                     | Source     |
| -------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ | ---------- |
| Transport                                                                                          | One 65-byte HID output report per query: byte 0 is `0xEC` (the report ID), byte 1 the query code, the rest zero. The reply is the next input report starting with `0xEC` and the reply header in byte 1.                                                                                                                 | S3, S8     |
| Cooler status query                                                                                | Code `0x99`, reply header `0x19`. RYUJIN II layout (`0B05:1988`): coolant whole degrees at byte 3, tenths at byte 4, pump RPM 16-bit little-endian at bytes 5–6, internal fan RPM at bytes 7–8. RYUJIN III layout (the other four identities): coolant at bytes 5 and 6, pump at bytes 7–8, internal fan at bytes 10–11. | S3, S4, S8 |
| Controller speed query (`0B05:1988` only)                                                          | Code `0xA0`, reply header `0x20`. Controller fans 1, 2, 3 and 4 at bytes 5–6, 7–8, 9–10 and 3–4, each 16-bit little-endian RPM.                                                                                                                                                                                          | S3, S8     |
| Cooler duty query                                                                                  | Code `0x9A`, reply header `0x1A`: pump control source, pump duty and internal fan duty. Not needed for the scoped readings, but part of every refresh.                                                                                                                                                                   | S3, S4, S8 |
| Controller duty query (`0B05:1988` only)                                                           | Code `0xA1`, reply header `0x21`. Same remark.                                                                                                                                                                                                                                                                           | S3, S8     |
| Configuration commands (never sent by the application; sent by the driver only for a `pwmN` write) | Code `0x1A` (cooler duties; on the RYUJIN III byte 2 also selects the pump control source) and `0x21` (controller duty). The cooler answers a duty command with a zero-duty reply.                                                                                                                                       | S3, S4, S8 |

### Waterforce (`waterforce`)

| Item                            | Fact                                                                                                                                                                                  | Source |
| ------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------ |
| Transport                       | One HID output report per query: bytes 0–1 are the query code, the rest zero, 6144 bytes in total. The reply is the next input report whose bytes 0–1 echo the query code.            | S5     |
| Status query                    | Code `0x99 0xDA`. Reply: fan RPM 16-bit little-endian at bytes 2–3, pump RPM at bytes 5–6, fan duty percent at byte 8, pump duty percent at byte 9, coolant whole degrees at byte 13. | S5, S6 |
| Firmware query (bind time only) | Code `0x99 0xD6`. Reply bytes 2 and 3 form the version shown in debugfs.                                                                                                              | S5     |
| Configuration commands          | None known to the driver; it sends no write.                                                                                                                                          | S5     |

### Driver behavior on a read

- Ryujin. An input read whose cached values are more than 1.5 s old
  (measured in jiffies from the end of the last complete refresh)
  starts a refresh: the cooler status query, then on `0B05:1988` the
  controller speed query, then the cooler duty query, then on
  `0B05:1988` the controller duty query. Each query waits up to
  1.5 s for its reply. The first failure ends the refresh, fails the
  read and leaves the cache timestamp unchanged, so the next input
  read starts a new refresh. A refresh is two queries on the
  RYUJIN III identities and four on `0B05:1988`. Reads within the
  window are served from the cache without traffic. (S3)
- Waterforce. An input read whose cached values are more than 2 s old
  (measured in jiffies from the arrival of the last status reply)
  sends the status query and waits up to 2 s for a reply. A missing
  reply fails the read with `ETIMEDOUT` and the cache stays stale.
  (S5)
- Sending each query is an interrupt transfer that can itself wait up
  to 5000 ms (S7). A send failure fails the read with that error.
- Both reply waits are interruptible: a signal can end a read early
  with an error. (S3, S5)
- Every input read of an endpoint fails the same way while the
  device does not answer, because every input is served from the same
  refresh. (S3, S5)
- Serialization: the Waterforce driver serializes refreshes with its
  own lock at every version. The Ryujin driver did so through v6.18;
  from v6.19 it relies on the hwmon core's per-device lock across each
  attribute read. (S3, S4, S5, S16) A read can therefore wait behind
  another process's read or `pwmN` write on the same endpoint.
- Both drivers parse every matching reply, including replies to
  requests that another host sends through `hidraw`. On Ryujin such a
  reply updates the cached values without moving the cache timestamp.
  On Waterforce a status reply also moves the timestamp. (S3, S5, S6)
- At bind the Ryujin driver sends nothing to the device; the
  Waterforce driver sends the firmware query and waits up to 2 s for
  it, and a failure only logs a warning. Neither sends anything at
  unbind. (S3, S5)
- Both drivers keep the HID device open and the `hidraw` node
  available, register the hwmon device with the HID device as parent,
  and define no suspend or resume handling. (S3, S5)

Why the read path is safe:

1. Every request an application read can cause is a status, speed or
   duty query. The drivers send a configuration command only for a
   `pwmN` write, which the application never performs. (S3, S5)
2. The queries are the ones that `sensors`, CoolerControl or any other
   hwmon reader causes through the same driver, and on Ryujin the same
   ones liquidctl sends (S8). The application adds no new kind of
   request.
3. On a RYUJIN III 360 the pump stayed on its motherboard-header
   control source with the driver loaded and no duty write, so the
   driver's reads did not change that state (S4).
4. The application writes no sysfs attribute, opens no `hidraw` node,
   issues no HID ioctl, reads no debugfs, and loads, binds or unbinds
   no driver.

## Read procedure and decode

1. Find HID devices under `/sys/bus/hid/devices` whose name and
   `HID_ID` match the identity gate. If none exists, the scope is
   Unsupported on this machine and nothing else is read.
2. For each matching HID device, apply the driver, hwmon ownership,
   channel-set, label and, for `1044:7A4D`, attribute-absence gates.
   Read the labels once per qualification. A matching HID device
   without a qualified endpoint is Unavailable for this sample. Do not
   fall back to `hidraw`, do not bind, unbind or load a driver, and do
   not write `new_id`.
3. Read the inputs one at a time between the clock reads of the resume
   rule (step 5): `temp1_input`, then the fan inputs in ascending
   order (`fan1`–`fan6` on `0B05:1988`, `fan1` and `fan2` otherwise).
   The first read normally performs the driver's refresh; the rest are
   served from its cache.
4. Failure limit (product policy). When an input read fails for any
   reason, mark that channel and every remaining channel of the
   endpoint Unavailable for this sample and read no further input of
   that endpoint until the next sample. Every input depends on the
   same refresh, so a further read would only repeat the wait. Never
   substitute zero for a failed read.
5. Apply the resume and first-observation rule of S15 (Kraken rev 2,
   Quirks, Resume rule, steps 1–7, unchanged, including the 3 s hold)
   to each endpoint before publishing any value of the sample. See
   Quirks for why the rule applies to these drivers.
6. Temperature: parse the text as a signed decimal integer and divide
   by 1000 for degrees Celsius. Admit −55 through 125 °C inclusive,
   the existing motherboard plausibility range (product policy under
   ADR 0011); omit values outside it and malformed text. Neither
   decode can produce a negative value (S3, S5); the lower bound keeps
   one policy across Linux temperature sources.
7. Pump and fans: parse the text as an unsigned decimal integer from 0
   through 65535. A value of 0 is an Inactive Fan Reading and a
   positive value an Active Fan Reading. Malformed text or a value
   outside that range is an Invalid Fan Reading. A fan or controller
   fan with nothing attached reads 0 (S1, S2) and is Inactive, not a
   failure.
8. Keep the channel roles per identity fixed as in Published
   attributes: coolant, pump, fan or internal fan, and on
   `0B05:1988` controller fans 1–4.

Cadence and cost (product policy unless sourced). Sample each cooler
at most once per second, and only while its readings are requested
(visible, or an explicit background consumer). Run the reads off any
UI thread, and do not start a sample of an endpoint while its previous
sample is still running. With the driver windows of 1.5 s and 2 s
(S3, S5), sampling once per second normally causes one refresh about
every two samples. This is not a limit: a sample that waits behind
another reader can find the window expired and refresh again, so
consecutive samples can both refresh. A refresh is two queries on a
RYUJIN III identity, four on `0B05:1988` and one on `1044:7A4D`. Reading faster returns repeated
values and adds no information. A sample normally completes in
milliseconds; while the device does not answer, step 4 bounds it to
one refresh attempt, which can take up to one 5000 ms send plus one
reply timeout per query (S3, S5, S7), plus any wait behind another
reader.

Attribution. Each qualifying HID device is one cooler. Readings from
different coolers are never merged. The `hwmonN` number and the HID
sequence suffix change across reboots and re-plugs and identify a
cooler only within a session. When an endpoint disappears (unplug,
unbind, re-enumeration after resume), its channels are Unavailable
until a qualified endpoint is found again, which starts a new
first-observation hold.

## Quirks

- Resume. Neither driver defines suspend or resume handling, and both
  measure their cache window in jiffies, which advance from
  `CLOCK_MONOTONIC` and therefore do not count suspended time (S3, S5,
  S15). After a resume, a read inside the remaining window returns the
  last values received before suspend without querying the device.
  The S15 rule withholds such values: the driver serves a cached value
  only within 1.5 s (Ryujin) or 2 s (Waterforce) of non-suspended time
  after its refresh, both shorter than the 3 s hold. A refresh that is
  still running when the sample that detects the suspend reads its
  inputs completes before those reads return, because reads are
  serialized with refreshes (S3, S5, S16). A value served after the
  hold therefore comes from a refresh that completed after the hold
  start. Open question 5 records the remaining exposure.
  **lead-only (copyleft)** S3, S5, S15, S16.
- Ryujin status age within a refresh. The cooler status query is the
  first query of a refresh, and the cache timestamp is taken after the
  last one (S3). The coolant, pump and fan values can therefore be
  older than the cache timestamp by the time the later queries took,
  normally milliseconds. **lead-only (copyleft)** S3.
- Ryujin before v7.3: a short reply could expose uninitialized bytes
  as coolant or speed values, and a reply racing with the start of a
  wait could be lost so that the read timed out after 1.5 s (S4,
  commits `8042312e73c5` and `06d48355bf41`, both marked for stable
  kernels). The first is a residual accepted for the Experimental
  scope: the plausibility ranges omit gross values but not every wrong
  one. The second yields a read failure, not a value.
  **lead-only (copyleft)** S4.
- Ryujin before v7.4-rc2: a duty reply in which both duties are zero
  could be taken for a write acknowledgement, so the refresh waited
  1.5 s and failed with `ETIMEDOUT` (S4, commit `e395bbf3ddf1`). It
  yields a read failure, not a value. **lead-only (copyleft)** S4.
- Ryujin at bind: the driver registers the hwmon device before input
  reports reach it, so a read in the short interval before bind
  completes times out (S4, automated review). The first-observation
  hold covers it. **lead-only (copyleft)** S4.
- Waterforce before v7.4-rc1: a truncated report could update the
  readings with unrelated data (S6, commit `400be69515c3`, marked for
  stable kernels). Residual accepted for the Experimental scope, as
  for Ryujin before v7.3. **lead-only (copyleft)** S6.
- Distribution kernels can backport the fixes above, so the kernel
  version does not identify which behavior applies. It is never a
  gate.

## Coexistence

- Linux, liquidctl (Ryujin only). liquidctl reaches the Ryujin
  identities through `hidraw` with the same queries and does not defer
  to the bound driver (S8). Both sides see every reply. The kernel
  driver takes liquidctl's replies as fresh values, which is harmless.
  liquidctl discards queued reports before each query and rejects a
  reply with an unexpected header, so a reply to the driver's query
  arriving first can make a liquidctl status command fail (S8). The
  application's samples can therefore cause occasional liquidctl
  errors; they cannot change cooler state. liquidctl's duty commands
  are that tool's writes.
- Linux, CoolerControl and other hwmon consumers: they share the
  driver's serialization (S3, S5, S16). A consumer that writes Ryujin
  `pwmN` makes the cooler change duty or pump source; the application
  only waits behind such a write.
- Linux, out-of-tree driver builds: a known Waterforce fork keeps the
  module and hwmon names and adds control attributes (S13). The
  attribute-absence gate excludes it. Open question 9 covers builds
  that the gates cannot distinguish.
- Armoury Crate and GIGABYTE Control Center do not run on Linux. A
  Windows guest with the cooler passed through owns the USB device,
  and the host then has no bound endpoint, which this scope reports as
  Unavailable.

## Windows notes (scope Unsupported)

No Windows implementation is admitted by this revision. Recorded for
a follow-up:

- Both coolers use a vendor protocol on a HID interface; the Ryujin
  also has a vendor-specific interface (S9). Windows HID enumeration,
  identity queries, shared opening and `ERROR_SHARING_VIOLATION` behave
  as recorded in S15.
- With no kernel driver in between, the application itself would send
  every query. The vendor software exchanges reports with the cooler
  over the same USB connection (Waterforce: S6; Ryujin: Armoury Crate
  named as first-party software for monitoring, duty and lighting in
  S9), and neither vendor documents arbitration with other programs.
  Two hosts exchanging queries with one cooler can take each other's
  replies (S8). See Open questions 1 and 2.

## Safety notes

- The Linux path reads sysfs attributes only. It writes no sysfs
  attribute, opens no `hidraw` node, issues no HID ioctl, reads no
  debugfs, loads, binds or unbinds no driver and needs no elevation.
- The only device traffic the application causes is the driver's
  queries listed above. Never write `pwmN` on any identity, on any
  platform. On Ryujin a `pwmN` write changes pump or fan duty and, on
  the RYUJIN III, can take the pump from its motherboard-header
  control (S1, S4).
- Never send any report to these devices directly, on any platform.
- Windows: do not open the devices.

## Synthetic fixture acceptance

All fixtures are synthetic. The values of the first case are taken
from the S9 observation, those of the RYUJIN III case from the S8
example.

| Case                                                                                                                                                                | Expected result                                                                                                                                                                                                           |
| ------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Qualified `rog_ryujin` endpoint on `0003:0B05:1988.0005` past its first-observation hold, all seven labels, inputs `22100`, `2700`, `1890`, `1350`, `0`, `0`, `0`   | Coolant 22.1 °C, pump 2700 RPM Active, internal fan 1890 RPM Active, controller fan 1 1350 RPM Active, controller fans 2–4 Inactive, attributed to one cooler. Only labels and these inputs are read; nothing is written. |
| Qualified `rog_ryujin` endpoint on `0003:0B05:1BCB.0003`, labels `Coolant temp`, `Pump speed`, `Internal fan speed`, no `fan3_input`, inputs `29900`, `1260`, `870` | Coolant 29.9 °C, pump 1260 RPM, internal fan 870 RPM; no controller channels.                                                                                                                                             |
| Same identity, or `1ADE`, `1ADA`, `1AA2`, with a `fan3_input` file                                                                                                  | Endpoint Unavailable; no input reads.                                                                                                                                                                                     |
| `0B05:1988` endpoint without `fan6_label`                                                                                                                           | Endpoint Unavailable; no input reads.                                                                                                                                                                                     |
| Qualified `waterforce` endpoint on `0003:1044:7A4D.0002`, labels `Coolant temp`, `Fan speed`, `Pump speed`, inputs `31000`, `0`, `2600`                             | Coolant 31.0 °C, fan 0 RPM Inactive, pump 2600 RPM Active.                                                                                                                                                                |
| `waterforce` endpoint with `fan1_label` `Pump speed` and `fan2_label` `Fan speed`                                                                                   | Endpoint Unavailable; no input reads.                                                                                                                                                                                     |
| `waterforce` endpoint with a `pwm1_enable` or `fan1_target` file                                                                                                    | Endpoint Unavailable; no input reads.                                                                                                                                                                                     |
| `temp1_input` fails with `ETIMEDOUT`                                                                                                                                | Every channel of that endpoint Unavailable for this sample; no other input of it is read; no zero is published; the device stays qualified.                                                                               |
| `temp1_input` succeeds and `fan2_input` fails with `EIO`                                                                                                            | Coolant and `fan1` preserved; `fan2` and every later channel Unavailable for this sample; no further input reads of that endpoint.                                                                                        |
| `temp1_input` `125000`, then `125100`                                                                                                                               | Admit 125.0 °C, then omit the coolant channel.                                                                                                                                                                            |
| `fan1_input` malformed, negative or `65536`                                                                                                                         | Invalid Fan Reading; siblings preserved.                                                                                                                                                                                  |
| hwmon `rog_ryujin` whose HID parent is `0003:0B05:1ABC.0004`                                                                                                        | Not this scope; no input reads.                                                                                                                                                                                           |
| HID device `0003:1044:7A4D.0001` bound to `hid-generic`, unbound, or without a hwmon child                                                                          | Unavailable; no `hidraw` access and no driver action.                                                                                                                                                                     |
| HID device `0003:1044:7A51.0006`                                                                                                                                    | Not this scope; no reads.                                                                                                                                                                                                 |
| hwmon `device` link not resolving to the matching HID device, class link not resolving to the child, or two hwmon children                                          | Unavailable; no input reads.                                                                                                                                                                                              |
| Two qualified coolers (one Ryujin, one Waterforce)                                                                                                                  | Two independent coolers; never merged; each keeps its own channel roles.                                                                                                                                                  |
| Endpoint observed for the first time (application start or hot plug) with all inputs returning values                                                               | Sample withheld; channels Unavailable until a sample starts 3 s of `CLOCK_MONOTONIC` time after the first observation, then published (S15 rule).                                                                         |
| A trusted clock pair whose difference grew by 600 s, inputs returning the pre-suspend values                                                                        | Sample withheld; channels Unavailable until a sample starts 3 s after detection (S15 rule).                                                                                                                               |
| Endpoint removed after resume and present again with a new `hwmonN` and HID sequence                                                                                | Unavailable while absent; readings resume after re-qualification and the first-observation hold.                                                                                                                          |
| `pwm1` present                                                                                                                                                      | Not read and never written.                                                                                                                                                                                               |
| No listed identity                                                                                                                                                  | Unsupported; no hwmon reads for this scope.                                                                                                                                                                               |

## Open questions

1. Non-blocking for the Ryujin and Waterforce Linux hwmon scope: only
   the Windows scope depends on it, and that scope stays Unsupported.
   How Armoury Crate and GIGABYTE Control Center open the devices and
   whether they tolerate a second host exchanging queries is unknown.
   Enabling Windows needs evidence of their open mode and arbitration,
   a controlled test of interleaved queries and a maintainer decision.
2. Non-blocking for the Ryujin and Waterforce Linux hwmon scope:
   Windows only.
   The Windows top-level collection layout (usage page, usage, report
   lengths) of each identity, and whether a standard user can open it,
   are unrecorded. A report descriptor dump or `HidP_GetCaps` capture
   is needed. The Waterforce's 6144-byte output report (S5) also needs
   explaining against the 64-byte interrupt endpoints seen on other
   Gigabyte coolers (S11).
3. Non-blocking for the Ryujin and Waterforce Linux hwmon scope: the
   application only causes the same queries as any hwmon reader, and
   a misattributed reply affects the other tool, not cooler state.
   Whether OpenRGB or another lighting tool talks to these identities
   on Linux, and how its traffic interleaves with the driver's
   queries, is not recorded.
4. Non-blocking for the Ryujin and Waterforce Linux hwmon scope: the
   resume rule withholds pre-suspend values, and a re-enumerated
   device is a new endpoint with its own hold.
   Whether these coolers keep power in suspend, and whether the USB
   core resumes, resets or re-enumerates them, is not recorded for any
   bound identity. The unbound Waterforce X II re-enumerates (S14).
5. Non-blocking for the Ryujin and Waterforce Linux hwmon scope: the
   exposure needs another process's refresh and a suspend inside the
   few milliseconds between a sample's last input read and its clock
   reads, and is bounded by one refresh.
   The S15 rule's open questions 10 and 11 apply unchanged. In
   addition, a refresh that another process starts after the
   application's last input read of a sample, whose first reply
   arrives before a suspend that happens before that sample's last
   clock read, can complete after the hold start; on Ryujin its
   cached status can then be served up to 1.5 s after the refresh
   ends, which can be later than 3 s after the hold start when the
   refresh's remaining queries were slow.
6. Non-blocking for the Ryujin and Waterforce Linux hwmon scope:
   controller fans are published under their exposed labels, and 0 RPM
   is Inactive.
   `0B05:1988` is shared by the RYUJIN II 360 and at least one unit
   named ROG RYUJIN III 360 ARGB, which reports a non-zero external
   fan 1 (S9). Whether that product has an external controller, or
   what those channels measure on it, is not documented.
7. Non-blocking for the Ryujin and Waterforce Linux hwmon scope: an
   identity not in the gate is Unsupported, so a missing identity
   loses coverage but never misreads.
   The USB identities of other Ryujin and Waterforce products
   (first-generation ROG RYUJIN, RYUJIN II 240, RYUJIN III 240 ARGB,
   WATERFORCE EX II) are not recorded, and whether the WATERFORCE EX II
   shares `0414:7A5E` with the X II is unknown.
8. Non-blocking for the Ryujin and Waterforce Linux hwmon scope: a
   device that does not answer the status query only yields read
   failures.
   `1044:7A4D` is named `Castor3` by linux-hardware.org (S10), the
   name of an LCD controller. Whether other Gigabyte products present
   this identity is unknown; the driver would bind them and send them
   its queries.
9. Non-blocking for the Ryujin and Waterforce Linux hwmon scope: the
   known Waterforce fork is excluded, and any build exposing the gated
   names, labels and channel set presents the same read ABI.
   Out-of-tree builds of either driver can use the same HID driver,
   hwmon and label names (S13). Their read paths are not audited.
10. Non-blocking for the Ryujin and Waterforce Linux hwmon scope:
    readings stay attributed to their source, so nothing is merged or
    double counted silently.
    The RYUJIN III pump has a 4-pin cable for a motherboard fan header
    (S1), and a RYUJIN II pump connects to such a header too (S9). The
    same pump can then appear here and as a motherboard fan.
11. Non-blocking for the Ryujin and Waterforce Linux hwmon scope: the
    driver presents the value in millidegrees and the application
    displays it as given.
    The Ryujin tenths byte and the Waterforce whole-degree resolution
    come from the drivers (S3, S5); the sensor's real resolution is
    unverified.
12. Non-blocking for the Ryujin and Waterforce Linux hwmon scope: no
    scoped value depends on it.
    Whether the Waterforce ever sends status reports without a query
    is not recorded. The driver accepts them if it does (S5).
13. Non-blocking for the Ryujin and Waterforce Linux hwmon scope: the
    queries are the driver's, sent for any hwmon reader, and the
    application never writes.
    Evidence that the queries leave cooler state unchanged exists only
    for the RYUJIN III 360 pump control source (S4). For the RYUJIN II
    and the Waterforce no comparable measurement is recorded.
14. Non-blocking for the Ryujin and Waterforce Linux hwmon scope: the
    scope is live-only and stores no history, so session-local
    identity suffices.
    No stable per-cooler identity across reboots is used. S9 shows a
    USB serial number on a `0B05:1988` unit; it is not read.
15. Non-blocking for the Ryujin and Waterforce Linux hwmon scope:
    presentation is an App and frontend modelling decision, not a
    hardware fact; the channel roles, units and attribution above are
    complete.
    The readings belong to a USB cooling device. They need the
    external sensor device model proposed in #2827 with a coolant
    temperature, a pump, a fan or internal fan, and on `0B05:1988` up
    to four controller fans per cooler.

## Revision history

| Revision | Date       | Change                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                               |
| -------- | ---------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| 1        | 2026-11-29 | Initial version. Propose Implementation-ready for Experimental Linux hwmon scopes on the bound `rog_ryujin` endpoint (`0B05:1988` with controller fans in a separate row; `0B05:1BCB`, `1ADE`, `1ADA`, `1AA2`) and the bound `waterforce` endpoint (`1044:7A4D`). Record the driver-issued queries, cache windows, timeouts, bind-time traffic and version-dependent defects, reuse the Kraken rev 2 resume and first-observation rule, keep `pwmN`, debugfs, `hidraw` and Windows out of scope or Unsupported, and rank and disposition every Ryujin and Waterforce identity found. |
