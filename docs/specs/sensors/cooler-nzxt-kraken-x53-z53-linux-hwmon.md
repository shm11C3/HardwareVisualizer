# Spec: NZXT Kraken X53/X63/X73, Z53/Z63/Z73, 2023 and 2024 Elite coolant temperature, pump and fan RPM through Linux hwmon

| Field       | Value                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                        |
| ----------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Revision    | 2                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                            |
| Status      | Implementation-ready (rev 2)                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                 |
| Scope       | Experimental, read-only coolant temperature, pump RPM and, where the cooler has a fan header, fan RPM for the NZXT Kraken X53, X63, X73 (USB `1E71:2007`, `1E71:2014`), Z53, Z63, Z73 (`1E71:3008`), Kraken 2023 (`1E71:300E`), Kraken 2023 Elite (`1E71:300C`) and Kraken 2024 Elite (`1E71:3012`) through an already bound Linux `nzxt-kraken3` hwmon endpoint. Records, per identity, whether the driver serves values from reports the cooler sends on its own or asks the cooler for each refresh, the commands the driver sends at bind and reset-resume, coexistence and kernel availability. PWM, duty curves, lighting, LCD, firmware version, Linux `hidraw` access and Windows direct HID access are out of scope or Unsupported. The NZXT Smart Device V2 and RGB & Fan Controller (`nzxt-smart2`) are recorded with blockers and stay Unsupported. No pump, fan, lighting, LCD or firmware command is in scope. |
| Issue phase | [#2527](https://github.com/shm11C3/HardwareVisualizer/issues/2527) (parent [#2510](https://github.com/shm11C3/HardwareVisualizer/issues/2510))                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                               |

NZXT publishes no protocol documentation for these coolers. Every
device-protocol and driver-behavior fact below rests on copyleft leads
and is tagged lead-only under
[ADR 0023](../../adr/0023-copyleft-derived-facts-for-experimental-scopes.md).
The only enabled scopes are Experimental. The Linux driver documentation
is the primary source for the public ABI. This document follows the
bound-endpoint pattern of the
[NZXT Kraken X42–X72 specification](cooler-nzxt-kraken-x42-x72.md)
revision 2 and reuses its resume rule by reference. Unlike that cooler,
the identities of the query group below send their status only when
asked, so an application read can make the kernel driver send a status
request to the cooler.

## Sources

| ID  | Source                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                | Notes                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                       |
| --- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| S1  | Linux kernel documentation [`Documentation/hwmon/nzxt-kraken3.rst` at v7.3](https://github.com/torvalds/linux/blob/v7.3/Documentation/hwmon/nzxt-kraken3.rst), Git blob `ee2d5d535fe74957d9de12e1fb3f9606098cfda6` (file SHA-256 `db8a4e987e36517c6f36ed25bc74db4dc50d2c3386b2c6638f1e8d79191b4a1a`; the same blob on `master` as of 2026-11-29), sections Supported devices, Description, Usage Notes and Sysfs entries; compared with [v6.9](https://github.com/torvalds/linux/blob/v6.9/Documentation/hwmon/nzxt-kraken3.rst) (blob `90fd9dec15ff2255acd13855ff9f83e7c5e9f33c`)                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                    | Primary for the public driver ABI: supported models, `temp1_input` coolant temperature in millidegrees, `fan1_input` pump speed and `fan2_input` fan speed in RPM, the fan channel only on Z-series and 2023 models, writable `pwm1`, `pwm2`, `pwmN_enable` and curve attributes, automatic loading, hot swap, and the device fault report when SATA power is missing. v6.9 lists only the X and Z series.                                                                                                                                                                                                                                                                                                  |
| S2  | Linux [`drivers/hwmon/nzxt-kraken3.c` at v7.3](https://github.com/torvalds/linux/blob/v7.3/drivers/hwmon/nzxt-kraken3.c), Git blob `a185e8b2753217e342d2ac0bbd0e96750cc3c206` (file SHA-256 `e896e64fcc8e22d4880ed9530f73cd2863fefe45fd8aec54de63195e3b05e5da`); compared with [v6.9](https://github.com/torvalds/linux/blob/v6.9/drivers/hwmon/nzxt-kraken3.c) (blob `5806a3f32bcb43946ec3c684428db4e313398f18`, SHA-256 `89f08e0a2cadba1ff636003b4448a7eef4f9222f1d44195ce032edde13e6ba86`), [v6.10](https://github.com/torvalds/linux/blob/v6.10/drivers/hwmon/nzxt-kraken3.c) (blob `00f3ac90a290117365d3d81bced8416597ac97e0`) and `master` as of 2026-11-29 (blob `5237e4e7aeb6ec4e5d67b1eccfe5f8928c3d86ee`, SHA-256 `534e90d14048db2b5e58592f188bc289696b02ea2e64f2fb3144eff365334f37`), which differs from v7.3 only in one allocation helper                                                                                                                                                                                                                                                                                                | **lead-only (copyleft)** for the USB match table, the HID driver name, the hwmon name per identity, channel labels and visibility, the status report ID, length and decode, the fault encoding, the two-second staleness window in jiffies, the per-identity refresh behavior (wait for an unsolicited report or send a status request), the errors, the commands at bind and reset-resume, the absence of commands at read and unbind on the stream group, `hidraw` retention and the hwmon parent.                                                                                                                                                                                                        |
| S3  | Linux commits, contained-in releases determined with the GitHub compare API on 2026-11-29: [`f3b4b146eb10`](https://github.com/torvalds/linux/commit/f3b4b146eb107bda47ee4a8b0927699f962e8a2f) (driver added, first in v6.9), [`8ec8d6c50984`](https://github.com/torvalds/linux/commit/8ec8d6c50984) (Kraken 2023 and 2023 Elite, v6.10), [`5fbf8734fb36`](https://github.com/torvalds/linux/commit/5fbf8734fb36) (probe fails for unlisted products, v6.10), [`f151d0143ac4`](https://github.com/torvalds/linux/commit/f151d0143ac4) (error-path ordering, v7.2), [`1dcda2881714`](https://github.com/torvalds/linux/commit/1dcda2881714) (Kraken 2024 Elite, v7.3)                                                                                                                                                                                                                                                                                                                                                                                                                                                                                 | **lead-only (copyleft)** for kernel availability per identity. The commit message of `f3b4b146eb10` states that the cooler cannot be queried for its active control mode. Between v6.9 and v7.3 the read path, labels and staleness window are unchanged; the other differences are new identities, a header path and error paths.                                                                                                                                                                                                                                                                                                                                                                          |
| S4  | Linux [`drivers/hid/hid-core.c` at v7.3](https://github.com/torvalds/linux/blob/v7.3/drivers/hid/hid-core.c), Git blob `a3ff0514f9cdf8daa8adeb57684adfa16beed6d1`, driver registration and input report delivery                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                      | **lead-only (copyleft)**: a HID driver's registered name is its directory name under `/sys/bus/hid/drivers`; every input report is passed to the bound driver's raw report handler and then to every open `hidraw` reader.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                  |
| S5  | liquidctl at commit [`292dc561361cfbc0cdee155c26662131fe160989`](https://github.com/liquidctl/liquidctl/tree/292dc561361cfbc0cdee155c26662131fe160989), GPL-3.0-or-later: [`liquidctl/driver/kraken3.py`](https://github.com/liquidctl/liquidctl/blob/292dc561361cfbc0cdee155c26662131fe160989/liquidctl/driver/kraken3.py) (SHA-256 `90042ec0e97f36367e0b8faa3e734908b996a7c489a20052bda28461866d1a22`), [`docs/kraken-x3-z3-guide.md`](https://github.com/liquidctl/liquidctl/blob/292dc561361cfbc0cdee155c26662131fe160989/docs/kraken-x3-z3-guide.md) (SHA-256 `733f72d217fc79698f391ef4d10d7d66480f6b7ad721f37830be0c039cb7d6de`; introduction, Initialization, Monitoring, Fan and pump speeds) and [`docs/developer/protocol/nzxt_x3-z3-2023.md`](https://github.com/liquidctl/liquidctl/blob/292dc561361cfbc0cdee155c26662131fe160989/docs/developer/protocol/nzxt_x3-z3-2023.md) (SHA-256 `1f4e5fd242f14bbe618caaa1fddb9ce0f45ed5d481e362903e4ae4122f63fa99`; Generic Operations, Cooling Operations); [`README.md`](https://github.com/liquidctl/liquidctl/blob/292dc561361cfbc0cdee155c26662131fe160989/README.md) device table and legend | **lead-only (copyleft)**: the status request is the "get cooling info" operation and the status report is its response, with the same byte layout as S2; the status interval byte encoding; the Kraken 2024 Plus identity `1E71:3014`; configuration persists while the cooler has power; the pump speed can also reach a motherboard header through a fan-connector sense pin; monitoring fails while CAM runs; the cooler forces the pump to 100 % at 60 °C coolant and above; with a bound kernel driver liquidctl skips its own initialization and reads status from hwmon unless direct access is requested; liquidctl marks the Kraken 2023 Elite identity as broken in at least one significant way. |
| S6  | liquidtux at commit [`7256666cf748244071c9440cee49299ab46df172`](https://github.com/liquidctl/liquidtux/tree/7256666cf748244071c9440cee49299ab46df172): [`drivers/hwmon/nzxt-kraken3.c`](https://github.com/liquidctl/liquidtux/blob/7256666cf748244071c9440cee49299ab46df172/drivers/hwmon/nzxt-kraken3.c) (blob `89e67bceb27a2c68c98dd99c64ef3d393a0bbf9e`) and [`README.md`](https://github.com/liquidctl/liquidtux/blob/7256666cf748244071c9440cee49299ab46df172/README.md) (Device support)                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                      | **lead-only (copyleft)**: the out-of-tree build uses the same HID driver name, hwmon names and labels as S2 and the read path of v6.10; it does not bind `1E71:3012` and does not refuse unlisted products. Its README still names the hwmon chip `kraken3`, which the source does not use.                                                                                                                                                                                                                                                                                                                                                                                                                 |
| S7  | Linux kernel documentation [`Documentation/hwmon/nzxt-smart2.rst` at v7.3](https://github.com/torvalds/linux/blob/v7.3/Documentation/hwmon/nzxt-smart2.rst), Git blob `d9d1b274266595ebd61d4c913aaca4fee5b219af` (file SHA-256 `10e639d7f8d83819711766c25807403b1b887dc3e441ad30f8cb6e5fb9da75da`), sections Description, Usage Notes and Sysfs entries                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                               | Primary for the `nzxt-smart2` ABI: three fan channels with speed, voltage and current, writable `pwmN` and `update_interval` (default 1000 ms, minimum 250 ms), fan detection only at initialization, and coexistence with `hidraw` tools. Used only for the Smart Device V2 row.                                                                                                                                                                                                                                                                                                                                                                                                                           |
| S8  | Linux [`drivers/hwmon/nzxt-smart2.c` at v7.3](https://github.com/torvalds/linux/blob/v7.3/drivers/hwmon/nzxt-smart2.c), Git blob `efc78a8f58c88c6e7aaa373be3451fe2a80a0146` (file SHA-256 `297a610a31d7f966658803a1fed636fb68511bc20bd0c4a95afc9b0a627d7d5f`), and the commits adding its USB IDs: [`53e68c20aeb1`](https://github.com/torvalds/linux/commit/53e68c20aeb1) (v5.17), [`887b22ec07e5`](https://github.com/torvalds/linux/commit/887b22ec07e5) (v6.1), [`e247510e1baa`](https://github.com/torvalds/linux/commit/e247510e1baa) (v6.3), [`4a148e9b1ee0`](https://github.com/torvalds/linux/commit/4a148e9b1ee0) (v6.4), [`246e6426a87e`](https://github.com/torvalds/linux/commit/246e6426a87e) (v6.11)                                                                                                                                                                                                                                                                                                                                                                                                                                   | **lead-only (copyleft)**, used only for the Smart Device V2 row: identities, hwmon name, labels, the bind-time and reset-resume commands, and the read behavior recorded under that row's blockers.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                         |
| S9  | linux-hardware.org hardware probes, sensors logs and device lists retrieved 2026-11-29: [`9a96e1449e`](https://linux-hardware.org/?probe=9a96e1449e), [`a2f9603dff`](https://linux-hardware.org/?probe=a2f9603dff), [`fcb2f540af`](https://linux-hardware.org/?probe=fcb2f540af), [`89df77f290`](https://linux-hardware.org/?probe=89df77f290), [`dd80673855`](https://linux-hardware.org/?probe=dd80673855), [`61ee943f7d`](https://linux-hardware.org/?probe=61ee943f7d)                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                            | Independent observations, not maintainer-accepted. Details in Evidence.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                     |
| S10 | [NZXT Kraken X42–X72 specification](cooler-nzxt-kraken-x42-x72.md) revision 2 (commit `6cbd2952`): Sources S2, S4, S10, S11, S12, S14 and S15, sections Quirks (resume rule), Windows HID transport and Generation inventory                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                          | Repository specification. Reused for the generic hwmon ABI (primary there), the HID device name, `HID_ID` and `new_id` facts (lead-only there), NZXT's statement that CAM needs exclusive access (primary there), the Windows HID facts (primary there), the clock facts and the resume rule.                                                                                                                                                                                                                                                                                                                                                                                                               |
| S11 | [Corsair HXi/RMi specification](psu-corsair-hxi-rmi-linux-hwmon.md) revision 1 (commit `7769e99a`), Read procedure step 5, Sources S5 and S6, and Per-read transactions                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                               | Repository specification. The stop rule below follows the same product policy. Reused for the lead-only fact that the hwmon core serializes attribute reads of one hwmon device from v6.19 (S5, S6 there).                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                  |
| S12 | Linux [`drivers/hwmon/hwmon.c` at v7.3](https://github.com/torvalds/linux/blob/v7.3/drivers/hwmon/hwmon.c), Git blob `10d2df3efdfaeedf269a9535d007a15324d3659a`, attribute and label show paths                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                       | **lead-only (copyleft)**: the hwmon core holds one per-device lock across every attribute read, including label reads, and waits for it without interruption.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                               |
| S13 | Linux [`drivers/hid/usbhid/hid-core.c` at v7.3](https://github.com/torvalds/linux/blob/v7.3/drivers/hid/usbhid/hid-core.c) (blob `96b0181cf8194fd6a90a2af3edc434d92b7ca5ea`, output report path), [`drivers/usb/core/message.c` at v7.3](https://github.com/torvalds/linux/blob/v7.3/drivers/usb/core/message.c) (blob `0cd6dd2b6334bc6025d89f6ed199639393cf229c`, synchronous interrupt transfer) and [`include/linux/usb.h` at v7.3](https://github.com/torvalds/linux/blob/v7.3/include/linux/usb.h) (blob `49ab8dbb885f65d262259a1cae938b7ab20998a0`, control set timeout)                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                        | **lead-only (copyleft)**: a HID output report on a USB device with an interrupt OUT endpoint is sent as a synchronous interrupt transfer that waits up to 5000 ms for completion, without interruption; a device without an interrupt OUT endpoint fails the send at once.                                                                                                                                                                                                                                                                                                                                                                                                                                  |
| S14 | Maintainer-collected local hardware evidence, 2026-12-06: [`2026-12-06-nzxt-kraken-elite-windows-hid.md`](../../development/sensor-handoff/evidence/2026-12-06-nzxt-kraken-elite-windows-hid.md) and its raw reports (PR [#2994](https://github.com/shm11C3/HardwareVisualizer/pull/2994), commit `e4a05e6e`), and the [NZXT Kraken 2023 Elite Windows HID specification](cooler-nzxt-kraken-2023-elite-windows-hid.md) revision 1, section Status report (facts)                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                     | Primary hardware observation on Windows: 60 status reports (report ID `0x75`) from a Kraken 2023 Elite (`1E71:300C`) answering NZXT CAM 4.76.9, whose coolant, pump and fan bytes decode with the offsets below to values CAM displayed. Not an observation of the Linux driver.                                                                                                                                                                                                                                                                                                                                                                                                                            |

## Evidence

All S9 entries show a chip on a HID adapter with the labels listed under
Linux hwmon endpoint. None records the cooler model or firmware.

| Probe        | System and kernel                             | Board                                | USB identity                                            | Chip and readings                                                                                                                                                                                                             |
| ------------ | --------------------------------------------- | ------------------------------------ | ------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `9a96e1449e` | Bazzite 43, `6.17.7-ba01.fc43.x86_64`         | ASUS ROG STRIX B550-F GAMING WIFI II | `1e71:2014`, class `03-00-00`                           | `x53-hid-3-a`: `Pump speed` 1058 RPM, `Coolant temp` +29.9 °C                                                                                                                                                                 |
| `a2f9603dff` | Bazzite 43, `6.17.7-ba25.fc43.x86_64`         | ASRock X670E Taichi                  | `1e71:2014`                                             | `x53-hid-3-8`: `Pump speed` 1648 RPM, `Coolant temp` +43.3 °C                                                                                                                                                                 |
| `fcb2f540af` | BigLinux, `6.9.5-1-MANJARO`                   | ASRock X670E Taichi                  | `1e71:2014`                                             | `x53-hid-3-9`: `Pump speed` 2409 RPM, `Coolant temp` +33.5 °C                                                                                                                                                                 |
| `89df77f290` | TUXEDO OS 24.04, `6.11.0-103009-tuxedo`       | ASRock Z790 PG SONIC                 | `1e71:2014`                                             | `x53-hid-3-9`: `Pump speed` 878 RPM, `Coolant temp` +24.6 °C                                                                                                                                                                  |
| `dd80673855` | OpenMandriva 24.07, `6.10.0-desktop-1omv2490` | MSI PRO Z690-A WIFI DDR4             | `1e71:2014` and `1e71:200f`                             | `x53-hid-3-c`: `Pump speed` 875 RPM, `Coolant temp` +25.5 °C. `nzxtsmart2-hid-3-d`: `FAN 1`–`FAN 3` 1119, 966, 720 RPM; `FAN 1 Voltage`–`FAN 3 Voltage` 12.12, 7.66, 7.09 V; `FAN 1 Current`–`FAN 3 Current` 158, 107, 120 mA |
| `61ee943f7d` | Fedora 42, `6.14.2-300.fc42.x86_64`           | MSI PRO B650-P WIFI                  | `1e71:300c`, first interface class `ff-00-00`, `usbhid` | `kraken2023elite-hid-3-7`: `Pump speed` 1298 RPM, `Fan speed` 460 RPM, `Coolant temp` +29.8 °C                                                                                                                                |

No observation was found for `1E71:2007`, `1E71:3008`, `1E71:300E` or
`1E71:3012`. A search of the linux-hardware.org device pages of
`1E71:300E`, `1E71:300C` and `1E71:3012` found one bound endpoint.

## Generation inventory

Each row is keyed by the USB identity that selects a driver binding and a
refresh mechanism. Product names are evidence; they never select a path.
This table extends the Generation inventory of S10 for the generations
named in #2527 that S10 left as follow-ups.

| Generation                                                          | USB identity (vendor:product)                                               | In-tree driver, first release                  | hwmon name        | Refresh mechanism                                                              | Disposition in this revision                                               |
| ------------------------------------------------------------------- | --------------------------------------------------------------------------- | ---------------------------------------------- | ----------------- | ------------------------------------------------------------------------------ | -------------------------------------------------------------------------- |
| Kraken X42, X52, X62, X72                                           | `1E71:170E`                                                                 | `nzxt-kraken2`, v5.13                          | `kraken2`         | Unsolicited                                                                    | Covered by S10. Unchanged.                                                 |
| Kraken M22                                                          | `1E71:1715`                                                                 | None                                           | —                 | —                                                                              | Covered by S10: nothing to read. Unchanged.                                |
| Kraken X53, X63, X73                                                | `1E71:2007`, `1E71:2014`                                                    | `nzxt-kraken3`, v6.9 (S3)                      | `x53`             | Stream group: unsolicited reports after the bind-time initialization (S2)      | This specification, stream group. Experimental.                            |
| Kraken Z53, Z63, Z73                                                | `1E71:3008`                                                                 | `nzxt-kraken3`, v6.9 (S3)                      | `z53`             | Query group: one status request per refresh (S2, S5)                           | This specification, query group. Experimental.                             |
| Kraken 2023                                                         | `1E71:300E`                                                                 | `nzxt-kraken3`, v6.10 (S3)                     | `kraken2023`      | Query group                                                                    | This specification, query group. Experimental.                             |
| Kraken 2023 Elite                                                   | `1E71:300C`                                                                 | `nzxt-kraken3`, v6.10 (S3)                     | `kraken2023elite` | Query group                                                                    | This specification, query group. Experimental. Observed (S9 `61ee943f7d`). |
| Kraken 2024 Elite (RGB)                                             | `1E71:3012`                                                                 | `nzxt-kraken3`, v7.3 (S3)                      | `kraken2024elite` | Query group                                                                    | This specification, query group. Experimental.                             |
| Kraken 2024 Plus                                                    | `1E71:3014` (S5)                                                            | None at v7.3 or on `master` (S2)               | —                 | Listed by liquidctl with the 2023 layout (S5)                                  | Unsupported. Follow-up when an in-tree driver binds it.                    |
| Smart Device V2, RGB & Fan Controller, RGB & Fan Controller (6 RGB) | `1E71:2006`, `200D`, `200F`, `2009`, `200E`, `2010`, `2011`, `2019`, `2020` | `nzxt-smart2`, v5.17 to v6.11 by identity (S8) | `nzxtsmart2`      | Unsolicited reports at the driver-set update interval; no staleness check (S8) | Unsupported. Blocked by Open questions 9 and 10. Follow-up under #2527.    |
| GRID+ V3 and Smart Device (V1)                                      | `1E71:1711`, `1E71:1714`                                                    | None (out of tree only)                        | —                 | Covered by S10                                                                 | Covered by S10: Unsupported. Unchanged.                                    |
| Asetek-based Kraken X31, X41, X61, X40, X60                         | `2433:B200`                                                                 | —                                              | —                 | Covered by S10                                                                 | Covered by S10: outside the NZXT HID inventory. Unchanged.                 |
| Any NZXT USB identity not listed                                    | —                                                                           | —                                              | —                 | —                                                                              | Unsupported.                                                               |

## Detection

| Condition                                                                                                                                                                                                                                                             | Gate kind                                                                                                                                                          | Source                                                                           |
| --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------ | -------------------------------------------------------------------------------- |
| A HID device on the Linux HID bus whose sysfs name is `0003:1E71:<PID>.<seq>` and whose `uevent` `HID_ID` is `0003:00001E71:0000<PID>`, with `<PID>` one of `2007`, `2014`, `3008`, `300E`, `300C`, `3012` (four uppercase hex digits in the name, eight in `HID_ID`) | mechanism: selects the refresh group and channel set that the driver's match table assigns to the identity; excludes a device added to the driver through `new_id` | S2, S10 (lead-only name and uevent formats), S9                                  |
| That HID device's `subsystem` link resolves to `/sys/bus/hid` and its `driver` link resolves to `/sys/bus/hid/drivers/nzxt_kraken3` (underscore; the documentation and module are named `nzxt-kraken3`)                                                               | mechanism: the bound driver defines the ABI and the refresh behavior                                                                                               | S1, S2, S4, S6                                                                   |
| Exactly one hwmon child `<hid device>/hwmon/hwmonN` exists, its `name` is the hwmon name of the identity in the Generation inventory, its `device` link resolves to the same HID device, and `/sys/class/hwmon/hwmonN` resolves to that child                         | mechanism: hwmon chip kind and ownership; the name also confirms the identity-to-group assignment                                                                  | S2, S6, S9                                                                       |
| `temp1_label` is `Coolant temp` and `fan1_label` is `Pump speed`. Stream group: no `fan2_input` or `fan2_label` file exists. Query group: `fan2_label` is `Fan speed`                                                                                                 | mechanism: the channel metadata detects a changed assignment; the fan numbering is the reverse of S10                                                              | S1, S2, S9                                                                       |
| Each input value is within the admitted range in Read procedure                                                                                                                                                                                                       | mechanism (plausibility)                                                                                                                                           | S1, S10 (S2 there), [ADR 0011](../../adr/0011-experimental-sensor-enablement.md) |

The cooler model, its firmware version, the kernel version, the
`hwmonN` number and the HID sequence suffix are evidence identities or
session enumeration details. They never gate a read. The firmware
version exists only in debugfs and is not read. An out-of-tree build of
the same driver (S6) presents the same names and labels and passes the
gates; Open question 7 records what that admits.

| Scope                                                                                                         | Status                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                           | Default enablement                                   |
| ------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ | ---------------------------------------------------- |
| Linux, already bound `nzxt-kraken3` endpoint, stream group (`1E71:2007`, `1E71:2014`): `temp1`, `fan1`        | Public ABI: S1, S10 (S2 there). Lead-only S2: USB match, driver name `nzxt_kraken3`, hwmon name `x53`, labels and visibility, status report decode, two-second staleness in jiffies and its errors, the first-report wait at bind, initialization commands sent by the kernel at bind and reset-resume, no command at read or unbind, `hidraw` retention. Lead-only S3: availability since v6.9 and an unchanged read path through v7.3. Lead-only S4: driver directory name, report delivery to the driver and `hidraw`. Lead-only S5: the interval byte encoding and the hwmon-first behavior of liquidctl. Lead-only S10 (S14 there): jiffies exclude suspended time, which the resume rule depends on. Independent observations S9 `9a96e1449e`, `a2f9603dff`, `fcb2f540af`, `89df77f290`, `dd80673855` (kernels 6.9.5 to 6.17.7, five boards) corroborate identity `1E71:2014`, the chip name, the HID adapter, both labels, the absent fan channel and plausible values; none is maintainer-accepted. No observation of `1E71:2007`. No maintainer-accepted hardware dump exists.                                                                                                                                                                                                                                                                                                          | Experimental                                         |
| Linux, same driver, query group (`1E71:3008`, `1E71:300E`, `1E71:300C`, `1E71:3012`): `temp1`, `fan1`, `fan2` | Everything in the row above that is not stream-group specific, with hwmon names `z53`, `kraken2023`, `kraken2023elite`, `kraken2024elite`. Lead-only S2: a read that finds the cached values older than two seconds makes the driver send one status request, a synchronous USB transfer of up to 5 s, and then wait up to two seconds for the status report; readers queued behind a successful request share it, while a failed request leaves the cache old for the next reader; a fault report makes every later read send a request. Lead-only S12, S13 (and S11 for v6.19): the 5 s uninterruptible send and the hwmon core lock that serializes all reads of the endpoint. Lead-only S5: that request is the cooler's "get cooling info" operation, the response is the status report, and liquidctl uses the same request for its own monitoring. Lead-only S3: availability v6.9 (`3008`), v6.10 (`300E`, `300C`), v7.3 (`3012`). Independent observation S9 `61ee943f7d` (kernel 6.14.2) corroborates identity `1E71:300C`, the chip name `kraken2023elite`, all three labels and plausible values; it is not maintainer-accepted. No observation of `3008`, `300E` or `3012`. S14 (Windows, `1E71:300C`) corroborates the coolant, pump and fan byte offsets of the status report by value; it does not observe the Linux driver. See Open question 1 for the request's side effects. | Experimental                                         |
| `pwm1`, `pwm2`, `pwmN_enable`, `tempN_auto_pointM_pwm`, debugfs                                               | Writable control attributes and the firmware version (S1, S2).                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                   | Not read and never written.                          |
| Linux `hidraw` access to these identities                                                                     | The bound driver owns initialization and the status exchange; a second host shares the report stream (S4).                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                       | Unsupported                                          |
| Windows direct HID access to these identities                                                                 | Stream group needs host initialization writes, query group needs a host status request for every reading (S2, S5), and CAM needs exclusive access (S10). Exception for `1E71:300C`: a passive read that sends nothing and decodes the status responses to CAM's requests is specified in the Kraken 2023 Elite Windows HID specification (S14).                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                  | Unsupported, except as stated in S14 for `1E71:300C` |
| Kraken 2024 Plus, Smart Device V2 family, other NZXT identities                                               | See Generation inventory.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                        | Unsupported                                          |

## Status report (facts)

The cooler sends one status report kind. Offsets count from the report
ID at byte 0.

| Byte offset | Meaning                                    | Encoding                                                                                                      | Source  |
| ----------- | ------------------------------------------ | ------------------------------------------------------------------------------------------------------------- | ------- |
| 0           | Report ID                                  | `0x75`                                                                                                        | S2, S5  |
| 1           | Not established (Open question 14)         | S5 gives `0x01`; S14 observed `0x02` in every report answering CAM. Neither the driver nor this scope uses it | S5, S14 |
| 15          | Coolant temperature, whole degrees Celsius | unsigned 8-bit                                                                                                | S2, S5  |
| 16          | Coolant temperature, tenths of a degree    | unsigned 8-bit                                                                                                | S2, S5  |
| 17–18       | Pump speed                                 | unsigned 16-bit, little-endian, RPM                                                                           | S2, S5  |
| 19          | Pump duty                                  | percent                                                                                                       | S2, S5  |
| 23–24       | Fan speed (query group only)               | unsigned 16-bit, little-endian, RPM                                                                           | S2, S5  |
| 25          | Fan duty (query group only)                | percent                                                                                                       | S2, S5  |

- The driver ignores a report shorter than 20 bytes or with another
  report ID, other than the firmware reply (report ID `0x11`) it
  requests at bind. (S2)
- A report with `0xFF` in both bytes 15 and 16 is a fault report. The
  driver does not decode it, logs one kernel error naming a possibly
  damaged firmware or missing SATA power, and its reads fail as listed
  under Linux hwmon endpoint. (S1, S2, S5)
- The cooler forces the pump to 100 % at a coolant temperature of
  60 °C and above. Configuration persists while the cooler has power,
  also in soft-off. (S5)
- The pump speed can also be wired to a motherboard fan header through
  the sense pin of a standard fan connector. (S5)

## Commands the kernel driver sends (facts, for the safety review)

The application sends none of these. They are recorded so that the
read path can be audited. Every command is one 64-byte output report:
the listed bytes followed by zeros.

| When                                                                                | Command bytes                                | Purpose                                                                                                             | Source |
| ----------------------------------------------------------------------------------- | -------------------------------------------- | ------------------------------------------------------------------------------------------------------------------- | ------ |
| Bind, all identities                                                                | `0x70 0x02 0x01 0xB8 0x01`                   | Set the status interval; the last byte selects 0.5 s (interval byte = 1 + (seconds − 0.5) / 0.25, rounded)          | S2, S5 |
| Bind, all identities, after the previous command                                    | `0x70 0x01`                                  | Finish initialization                                                                                               | S2, S5 |
| Bind, all identities, after the previous command                                    | `0x10 0x01`                                  | Firmware information request; the driver waits up to 2 s for report `0x11`, and a missing reply only logs a warning | S2, S5 |
| Reset-resume, all identities (kernels built with power management)                  | `0x70 0x02 0x01 0xB8 0x01`, then `0x70 0x01` | Repeat the initialization                                                                                           | S2     |
| Input read on the query group, cached values older than two seconds                 | `0x74 0x01`                                  | Status request ("get cooling info"); the response is the status report                                              | S2, S5 |
| Write to `pwmN`, `pwmN_enable` or a curve attribute (never done by the application) | `0x72 …` duty curve                          | Pump or fan duty                                                                                                    | S2, S5 |

- The driver sends these commands before it registers the hwmon
  device, so a qualified endpoint has always been initialized. It sends
  no duty, lighting or LCD command at bind, at reset-resume, at read or
  at unbind. (S2)
- The stream group sends a status report on its own at the set
  interval; the driver has no way to request one. The query group sends
  a status report only when asked. (S2)
- Status reports that another program requests through `hidraw` also
  reach the driver and refresh its cached values. (S2, S4)

## Linux hwmon endpoint (facts)

| Attribute     | Meaning                                | Units / encoding                                                              | Group            | Source |
| ------------- | -------------------------------------- | ----------------------------------------------------------------------------- | ---------------- | ------ |
| `name`        | Per identity, see Generation inventory | text                                                                          | both             | S2, S9 |
| `temp1_input` | Coolant temperature                    | millidegrees Celsius; the driver computes whole degrees × 1000 + tenths × 100 | both             | S1, S2 |
| `temp1_label` | `Coolant temp`                         | text                                                                          | both             | S2, S9 |
| `fan1_input`  | Pump speed                             | RPM, unsigned 16-bit source value                                             | both             | S1, S2 |
| `fan1_label`  | `Pump speed`                           | text                                                                          | both             | S2, S9 |
| `fan2_input`  | Fan speed of the cooler's fan header   | RPM, unsigned 16-bit source value                                             | query group only | S1, S2 |
| `fan2_label`  | `Fan speed`                            | text                                                                          | query group only | S2, S9 |

- The input and label files have mode `0444`. `pwm1` and `pwm1_enable`
  exist on both groups and `pwm2` and `pwm2_enable` on the query group,
  with mode `0644`; the curve attributes are write-only. (S1, S2)
- Label and `name` reads always succeed and cause no device traffic.
  (S2) From v6.19 a label read still waits for the hwmon core lock
  below, so it can block behind other readers' input reads. (S11, S12)
- Every input of one endpoint is served from one cache with one
  timestamp, one fault state and one staleness window of two seconds
  measured in kernel jiffies. When the cache is younger than the window,
  an input read returns the cached value and causes no device traffic.
  (S2)
- Stream group, cache older than the window:
  - before the first status report since bind, the read waits up to
    2 s for one; if none arrives it fails with `ETIMEDOUT`, and a later
    read waits again;
  - after a first status report has arrived, the read fails with
    `ENODATA` at once;
  - if the first report since bind was a fault report, reads fail with
    `ENODATA`; a later fault report leaves the cache to age, so reads
    fail with `ENODATA` once the window has passed.

  The stream group never sends a command on a read. (S2)
- Query group, cache older than the window: the read takes a per-device
  request lock, checks the cache again and, if it is still old, sends
  the status request and then waits up to 2 s for the next status
  report. The request lock is held across the send and the wait. No
  report fails the read with `ETIMEDOUT`. A fault report fails it with
  `ENODATA` and does not refresh the cache, so every later read sends
  a request again. A reader that waited behind the lock for another
  reader's successful request uses that result without a request of
  its own; after a failed request the cache stays old, so the next
  queued reader sends its own request. (S2)
- Sending the status request is a separate, earlier step than the
  2 s response wait. The driver sends it under a second driver lock
  that it waits for without interruption, as a synchronous USB
  interrupt transfer that itself waits up to 5000 ms without
  interruption. A send that does not complete in that time fails the
  read without the response wait. (S2, S13)
- Time one query-group read can spend in its own work: up to 5 s for
  the send plus up to 2 s for the response, 7 s in total. A
  stream-group read spends up to 2 s, and only before the first report
  since bind. (S2, S13)
- Waiting behind other readers: from v6.19 the hwmon core serializes
  every attribute read of the endpoint, labels included, with a lock
  it waits for without interruption (S11, S12). Before v6.19 the
  driver's request lock serializes query-group requests and its wait
  is interruptible (S2). Each queued reader of a non-responding
  query-group cooler can hold the endpoint for up to 7 s and leave the
  cache old for the next one, so a read that queues behind N such
  readers can wait about N × 7 s before its own work starts (from
  v6.19, N × 2 s on a stream-group endpoint before its first
  report). The number of other readers is outside the application's
  control, so no fixed bound exists for one read. (S2, S12, S13)
- The driver's 2 s waits and its request-lock wait are interruptible;
  an interrupted read fails, also after the request was sent. (S2)
- The driver keeps the HID device open so that input reports are
  received continuously, and keeps the `hidraw` node available to
  user-space tools. The hwmon device is registered with the HID device
  as its parent. (S2)
- From v6.10 the driver refuses to bind a product it does not list.
  v6.9 binds such a device as if it were the stream group. (S2, S3)

## Read procedure and decode

1. Find HID devices under `/sys/bus/hid/devices` whose name and
   `HID_ID` match the identity gate. If none exists, the scope is
   Unsupported on this machine and nothing else is read.
2. For each matching HID device, apply the driver, hwmon ownership and
   label gates for its group. A matching HID device without a
   qualified endpoint is Unavailable for this sample. Do not fall back
   to `hidraw`, do not bind, unbind or load a driver, and do not write
   `new_id`.
3. Read the inputs of the group one at a time in this order:
   `temp1_input`, `fan1_input`, then on the query group `fan2_input`.
   Read them between the clock reads of the resume rule (step 8).
4. Stop rules (product policy, after S11). Measure each input read
   with `CLOCK_MONOTONIC` from just before it starts to just after it
   returns.
   - A failed read, with any error including `EINTR`, makes that
     channel Unavailable and also every remaining channel of the
     endpoint for this sample; read no further input of it until the
     next sample. Never substitute zero. On the query group a failed
     read can have sent a request and left the cache old, so a further
     read in the same sample would send another one.
   - A read that took more than 1 s keeps its value, if it succeeded,
     but every remaining channel of the endpoint is Unavailable for
     this sample and is not read.

   Why this enforces the request limit: within one sample the
   application reads one input of an endpoint at a time, and the query
   group has three inputs. Take the first read of the sample that sends
   a request. If it fails or takes more than 1 s, the sample stops.
   Otherwise it returned just after its status report arrived, and the
   cache stays fresh for the driver's two-second window from that
   arrival (S2). The next read starts at once; it sends a request only
   if the driver's check comes two seconds, less one jiffies tick,
   after that arrival, so it has then taken well over 1 s and stops
   the sample. A third request in one sample would need that read not
   to stop it, so a sample causes at most two status requests. The
   second needs a read to wait about two seconds before the driver's
   check, which only another reader holding the endpoint causes;
   without other readers a sample causes at most one.
5. Per-sample deadline (product policy). A sample of an endpoint that
   has not finished 10 s of `CLOCK_MONOTONIC` time after it started is
   discarded: every channel of that endpoint is Unavailable for it, and
   values read earlier in it are not published, also if the sample
   finishes later. A blocked sysfs read cannot be cancelled; its worker
   waits for it to return, and the endpoint stays Unavailable until a
   later sample finishes within its deadline. Without other readers a
   sample ends within the deadline: at most two reads under 1 s each,
   then one read of at most 7 s (the stop rules end the sample after
   it), plus clock reads.
6. Temperature: parse the text as a signed decimal integer and divide
   by 1000 for degrees Celsius. Admit −55 through 125 °C inclusive,
   the existing motherboard plausibility range (product policy under
   ADR 0011); omit values outside it and malformed text. The decode
   cannot produce a negative value (S2); the bound keeps one policy
   across Linux temperature sources. A coolant reading at or above
   60 °C is a real value and is never filtered (S5).
7. Pump and fan: parse the text as an unsigned decimal integer from 0
   through 65535. A value of 0 is an Inactive Fan Reading, a positive
   value an Active Fan Reading. Malformed text or a value outside that
   range is an Invalid Fan Reading.
8. Resume rule: apply the resume rule of S10 (section Quirks, steps 1
   to 7, with its 50 ms, 100 ms and 3 s values) unchanged, per
   endpoint, with "the three inputs" read as the inputs that step 3
   reads for this endpoint's group. The clock reads after the inputs
   are taken also when step 4 stopped the input reads early. The rule
   applies to both groups. The driver's staleness window here is the
   same two seconds of jiffies as in S10, so a value cached before a
   suspend can be returned after resume without a new report, and the
   query group sends no request while that value is younger than the
   window. After a hold of 3 s of `CLOCK_MONOTONIC` time, every value
   the driver returns, cached or newly requested, arrived after the
   hold start, as S10 argues. Every newly observed endpoint is held
   for 3 s, which also covers the stream group's first-report wait
   after bind.
9. Keep the channel roles fixed per endpoint: `temp1` coolant,
   `fan1` pump, `fan2` fan.

Cadence and cost:

- Sampling design (product policy). Read every endpoint, including its
  qualification reads of labels and `name`, on a worker off any UI
  thread. Keep at most one outstanding sample per endpoint: a new
  sample starts only after the previous one has returned, and at most
  once per second. One endpoint's blocked reads never delay another
  endpoint's sample or any other sensor collection. Sample only while
  the readings are requested (visible, or an explicit background
  consumer).
- Blocking time. One query-group read can spend up to 7 s in its own
  work (5 s send, then 2 s response wait) and one stream-group read up
  to 2 s, plus an unbounded wait behind other readers of the same
  endpoint (Linux hwmon endpoint). The stop rules and the 10 s
  deadline bound what the application publishes, not how long its
  worker waits.
- Stream group: a read causes no device traffic. The cached values
  change at most twice a second.
- Query group: with the cooler answering normally, all hwmon readers
  together cause at most one status request per endpoint per two
  seconds of non-suspended time, because a refreshed cache serves every
  read within the window. The application's own samples cause at most
  two requests each, and at most one when no other reader holds the
  endpoint (step 4). Because a sample starts only after the previous
  one returned, the application never has more than one request in
  flight per endpoint. The request is the same one that `sensors`,
  CoolerControl or liquidctl in its default hwmon mode cause through
  the same driver (S5).

Attribution: each qualifying HID device is one cooler. Readings from
different coolers are never merged. The `hwmonN` number and the HID
sequence suffix change across reboots and re-plugs and identify a
cooler only within a session. When an endpoint disappears (unplug,
unbind, re-enumeration at resume), its channels are Unavailable until a
qualified endpoint is found again, which then starts a new
first-observation hold.

## Coexistence

- liquidctl (S5): with the kernel driver bound and without
  `--direct-access`, liquidctl skips its own initialization and reads
  status through this hwmon endpoint, so its reads are ordinary hwmon
  reads. With `--direct-access` it sends its own initialization (the
  same 0.5 s interval) and, on the query group, its own status
  requests through `hidraw`. Every status report reaches both the
  driver and every `hidraw` reader (S4), so either side's request
  refreshes the other's view with the same report kind. liquidctl
  lighting and LCD commands are answered with other report IDs, which
  the driver ignores (S2). A direct-access write of another status
  interval is that tool's write; on the stream group an interval longer
  than two seconds makes reads fail with `ENODATA` between reports,
  which this scope reports as Unavailable.
- Pump and fan control by other programs (`fancontrol`, CoolerControl,
  liquidctl) goes through the writable attributes or `hidraw`. It
  changes the readings, not the read path. The application never
  writes them.
- NZXT CAM does not run on Linux. A Windows guest with the cooler
  passed through owns the USB device, and the host then has no bound
  endpoint, which this scope reports as Unavailable.

## Windows notes (scope Unsupported)

No Windows implementation is admitted by this revision. Without a
kernel driver the application itself would have to send the
initialization commands on the stream group and a status request for
every reading on the query group (S2, S5). NZXT states that CAM needs
exclusive access and loses its connection when another program grabs
the device (S10, source S10 there); the Windows HID facts and the open CAM
questions of S10 apply unchanged.

For `1E71:300C` only, local evidence (S14) shows that a standard user
can hold a shared read-only handle on the cooler's HID collection while
CAM 4.76.9 runs, receives the status responses to CAM's requests
without sending anything, and does not disturb CAM. The Kraken 2023
Elite Windows HID specification (S14) builds an Experimental passive
scope on that. It covers no other identity, and it is not a Linux
`hidraw` path.

## Safety notes

- The Linux path reads sysfs attributes only. It writes no sysfs
  attribute, opens no `hidraw` node, issues no HID ioctl, reads no
  debugfs, loads, binds or unbinds no driver and needs no elevation.
- Stream group: no host-to-device transaction occurs on the read path.
- Query group: the only device traffic the read path causes is the
  driver's status request listed under Commands the kernel driver
  sends. Nothing on any platform may send an initialization, interval,
  duty, curve, lighting, LCD or firmware command.
- Never read or write `pwm1`, `pwm2`, `pwmN_enable` or a curve
  attribute in this revision.
- Windows: this scope opens no device. The `1E71:300C` passive read of S14 is governed by that specification.

## Synthetic fixture acceptance

All fixtures are synthetic. Values of the first two cases are taken
from S9 `9a96e1449e` and `61ee943f7d`. "Past its hold" means the
endpoint's first-observation hold of the resume rule has ended.

| Case                                                                                                                                                   | Expected result                                                                                                                                                                                             |
| ------------------------------------------------------------------------------------------------------------------------------------------------------ | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `0003:1E71:2014.0004` bound to `nzxt_kraken3`, hwmon `x53`, labels `Coolant temp`/`Pump speed`, no `fan2` files, past its hold, inputs `29900`, `1058` | Coolant 29.9 °C, pump 1058 RPM Active, one cooler. Only labels, `name` and these two inputs are read; nothing is written.                                                                                   |
| `0003:1E71:300C.0007`, hwmon `kraken2023elite`, labels `Coolant temp`/`Pump speed`/`Fan speed`, past its hold, inputs `29800`, `1298`, `460`           | Coolant 29.8 °C, pump 1298 RPM Active, fan 460 RPM Active.                                                                                                                                                  |
| Query-group endpoint with `fan2_input` `0`                                                                                                             | Fan Inactive; coolant and pump unchanged.                                                                                                                                                                   |
| Stream-group endpoint with `fan1_input` `0`                                                                                                            | Pump Inactive; coolant unchanged.                                                                                                                                                                           |
| `temp1_input` fails with `ENODATA`                                                                                                                     | Every channel of that endpoint Unavailable for this sample; `fan1_input` and `fan2_input` not read; the endpoint stays qualified.                                                                           |
| `temp1_input` succeeds, `fan1_input` fails with `ETIMEDOUT`                                                                                            | Coolant published; pump and fan Unavailable; `fan2_input` not read in this sample.                                                                                                                          |
| Query group: `temp1_input` fails with `EINTR` after its request was sent                                                                               | Every channel Unavailable for this sample; `fan1_input` and `fan2_input` not read, so no second request is sent.                                                                                            |
| `temp1_input` succeeds in 20 ms, `fan1_input` succeeds after 2.5 s behind another reader                                                               | Coolant and pump published; fan Unavailable; `fan2_input` not read in this sample.                                                                                                                          |
| Stream group, first read after bind waits 2 s and then succeeds                                                                                        | Coolant published; pump Unavailable for this sample; the first-observation hold withholds the sample anyway.                                                                                                |
| Query-group sample still blocked 10 s after it started (other readers hold the endpoint)                                                               | Every channel of that endpoint Unavailable from the deadline; no new sample of it starts until the blocked one returns; when it returns after 14 s its values are discarded; other endpoints keep sampling. |
| `fan2_input` malformed, negative or `65536`                                                                                                            | Fan is an Invalid Fan Reading; siblings preserved.                                                                                                                                                          |
| `temp1_input` `125000`, then `125100`                                                                                                                  | Admit 125.0 °C, then omit the coolant channel.                                                                                                                                                              |
| `temp1_input` `61000`                                                                                                                                  | Published as 61.0 °C.                                                                                                                                                                                       |
| Identity `1E71:2014` with hwmon name `z53`, or `1E71:300E` with `kraken2023elite`                                                                      | Unavailable; no input reads.                                                                                                                                                                                |
| Stream-group endpoint that has `fan2_label`                                                                                                            | Unavailable; no input reads.                                                                                                                                                                                |
| Query-group endpoint without `fan2_label`, or with `fan1_label` `Fan speed` and `fan2_label` `Pump speed`                                              | Unavailable; no input reads.                                                                                                                                                                                |
| `0003:1E71:2007.0002` bound to `hid-generic`, unbound, or without a hwmon child                                                                        | Unavailable; no `hidraw` access and no driver action.                                                                                                                                                       |
| HID device `0003:1E71:3014.0003`                                                                                                                       | Not this scope; no reads.                                                                                                                                                                                   |
| hwmon `x53` whose HID parent is `0003:1E71:170E.0001`                                                                                                  | Not this scope; no reads.                                                                                                                                                                                   |
| hwmon `device` link not resolving to the matching HID device, class link not resolving to the child, or two hwmon children                             | Unavailable; no input reads.                                                                                                                                                                                |
| Two qualified HID devices                                                                                                                              | Two independent coolers; never merged.                                                                                                                                                                      |
| Endpoint removed, then present again with a new `hwmonN` and HID sequence                                                                              | Unavailable while absent; readings resume after re-qualification and a new first-observation hold.                                                                                                          |
| Endpoint observed for the first time with all inputs returning values                                                                                  | Sample withheld; channels Unavailable until a sample starts 3 s of `CLOCK_MONOTONIC` time after the first observation.                                                                                      |
| Every resume-rule fixture of S10                                                                                                                       | Same result for both groups, with the inputs of the endpoint's group.                                                                                                                                       |
| No listed `1E71` HID device                                                                                                                            | Unsupported; no hwmon reads for this scope.                                                                                                                                                                 |

## Open questions

1. Non-blocking for #2527 Linux hwmon scope: the query group is
   Experimental, the request is the one every hwmon reader of these
   coolers already causes through the in-tree driver since v6.9, and
   the application adds no new kind of request, at most one per sample
   without other readers and at most two with them.
   No primary source states that the status request leaves pump, fan,
   lighting and LCD state unchanged. The evidence is lead-only: the
   driver and liquidctl use it as a status query, and liquidctl's
   protocol notes list it under cooling operations as "get cooling
   info" with the status report as its response (S2, S5). The S10
   Generation inventory asked for this evidence before enabling the
   Z-series follow-up; this revision accepts the lead-only evidence for
   Experimental enablement. Whether a request that arrives during an
   LCD image upload by another program disturbs that upload is also
   unrecorded.
2. Non-blocking for #2527 Linux hwmon scope: the kernel sends these
   commands at bind and reset-resume regardless of the application,
   which never triggers either.
   The effect of the finish-initialization command is undocumented.
   liquidctl requires initialization before monitoring after a power-on
   from mechanical off (S5), which is consistent with the stream group
   sending no reports until the interval is set.
3. Non-blocking for #2527 Linux hwmon scope: the resume rule withholds
   pre-suspend values, and a cooler that stops reporting or answering
   yields `ENODATA` or `ETIMEDOUT`, which are Unavailable.
   Whether the cooler keeps its initialization over a suspend without a
   USB reset, and whether the USB core resets or re-enumerates it at
   resume, is not recorded. The driver repeats its initialization only
   on reset-resume (S2). The residual exposure of the S10 resume rule
   (Open questions 10 and 11 there) applies unchanged.
4. Non-blocking for #2527 Linux hwmon scope: a value of 0 is presented
   as an Inactive Fan Reading, which is correct for a stopped fan and
   harmless for an empty header.
   Whether a query-group cooler with no fan connected to its fan header
   reports 0 RPM or another value is unrecorded.
5. Non-blocking for #2527 Linux hwmon scope: the driver already
   presents millidegrees and the application displays them as given.
   The range of the tenths byte is unrecorded for this generation. A
   value above 9 would make the driver's sum exceed the next whole
   degree.
6. Non-blocking for #2527 Linux hwmon scope: readings stay attributed
   to their source, so nothing is merged or double counted silently.
   The same pump can appear once here and once as a motherboard fan
   through the sense pin (S5).
7. Non-blocking for #2527 Linux hwmon scope: the gates check the ABI the
   implementation reads, and the S6 build has the v6.10 read path.
   An out-of-tree or distribution-patched build of the driver that
   presents the same driver name, hwmon names and labels passes the
   gates. Its read contract is verified here only for S6 at the pinned
   commit. On v6.9 and on S6, a product added through `new_id` would be
   bound as the stream group; the identity gate excludes it.
8. Non-blocking for #2527 Linux hwmon scope: the scope is live-only and
   stores no history, so session-local identity suffices.
   No stable per-device identity across reboots is established. Whether
   these coolers report a USB serial number to the HID layer is not
   recorded here.
9. Non-blocking for #2527 Linux hwmon scope: the Smart Device V2 row is
   Unsupported and nothing of it is read.
   Blocker for the `nzxt-smart2` row: a first read can block without a
   time limit. Until the first fan-status report after bind or after a
   reset-resume, every input read of that driver waits for it with no
   timeout, interruptible only by a signal (S8). A controller that
   never reports would hang the reading thread. Unblocking needs either
   a bounded read mechanism the application can use for sysfs, or a
   maintainer decision to accept an abandonable reader thread per
   endpoint.
10. Non-blocking for #2527 Linux hwmon scope: the Smart Device V2 row is
    Unsupported and nothing of it is read.
    Blocker for the `nzxt-smart2` row: the driver has no staleness
    check. Once a report has arrived, it returns the last values
    forever, also after the controller stops reporting or after a
    resume without reset, and the application cannot tell a frozen
    value from a current one (S8). The bind-time fan detection also
    changes the controller's fan mode and duty, but that is caused by
    the kernel at bind, not by reads (S7, S8). S9 `dd80673855` shows a
    bound `nzxtsmart2` endpoint with `FAN 1`–`FAN 3` labels and
    plausible values on identity `1E71:200F`. Unblocking needs a source
    of freshness, such as a driver revision that times out stale data,
    or evidence that the controller always reports at the update
    interval, including across resume.
11. Non-blocking for #2527 Linux hwmon scope: liquidctl's mark concerns
    its own direct-access support; the bound-driver readings are
    corroborated by S9 `61ee943f7d`.
    liquidctl marks the Kraken 2023 Elite identity as broken in at least
    one significant way without stating which (S5). Its LCD support for
    that identity depends on firmware.
12. Non-blocking for #2527 Linux hwmon scope: CoolerControl reads and
    writes through the same driver or through liquidctl, and the driver
    serializes status requests.
    CoolerControl's access mode for these coolers (hwmon, liquidctl
    hwmon mode or direct access) is not pinned to a source.
13. Non-blocking for #2527 Linux hwmon scope: presentation is an App and
    frontend modelling decision, not a hardware fact; the channel roles,
    units and attribution above are complete.
    The roles are coolant temperature, pump speed and fan speed, as for
    S10. How a query-group fan header with an empty reading is shown is
    decided in the implementation design review.
14. Non-blocking for #2527 Linux hwmon scope: neither the driver nor
    this scope reads byte 1 of the status report.
    S5 gives byte 1 as `0x01`. In S14 every status report answering
    NZXT CAM on `1E71:300C` has `0x02` there, with the coolant, pump and
    fan bytes at the offsets above. Whether byte 1 echoes a byte of the
    request, and whether reports answering the driver's request carry
    `0x01`, is not observed.

## Revision history

| Revision | Date       | Change                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                        |
| -------- | ---------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 1        | 2026-11-29 | Initial version. Propose Implementation-ready for two Experimental Linux `nzxt-kraken3` hwmon scopes: the stream group (`1E71:2007`, `1E71:2014`; coolant and pump, no device traffic on read) and the query group (`1E71:3008`, `1E71:300E`, `1E71:300C`, `1E71:3012`; coolant, pump and fan, at most one driver status request per sample without other readers and at most two with them). Record the status report layout, the commands the kernel sends at bind, reset-resume and on query-group reads, kernel availability per identity, coexistence with liquidctl, CoolerControl and CAM, the stop rules on any read error and on any read longer than 1 s, the 10 s per-sample deadline and the off-UI sampling design with one outstanding sample per endpoint, the separate 5 s USB send and 2 s response timeouts and the unbounded wait behind other readers, and reuse of the Kraken X42–X72 rev 2 resume rule. Keep `nzxt-smart2` Unsupported with two blockers, and give the Kraken 2024 Plus and every other #2527 generation a disposition. |
| 2        | 2026-12-06 | Add S14, local Windows evidence for the Kraken 2023 Elite (`1E71:300C`) with NZXT CAM 4.76.9, and the Windows passive-read specification built on it. The query-group row records that S14 corroborates the coolant, pump and fan offsets by value. Status-report byte 1 is `0x02` in S14 against `0x01` in S5, recorded as Open question 14; nothing reads that byte. The Windows row and Windows notes point to the new scope for `1E71:300C`. The Linux scopes, gates and read procedure are unchanged.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                    |
