# Spec: Gigabyte TRX50 AI TOP secondary ITE telemetry through Linux hwmon

| Field       | Value                                                                                                                                                                                                                 |
| ----------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Revision    | 4                                                                                                                                                                                                                     |
| Status      | Draft — not implementation-ready                                                                                                                                                                                      |
| Scope       | Candidate Experimental, read-only sampling through an already bound Linux `it87` hwmon device for the IT87952E secondary LPC controller on Gigabyte TRX50 AI TOP. Includes a separate static OEM F11 ACPI assessment. |
| Issue phase | [#2519](https://github.com/shm11C3/HardwareVisualizer/issues/2519)                                                                                                                                                    |

## Sources

| ID  | Source                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                  | Notes                                                                                                                                                                                                                                                                                                                                 |
| --- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| S1  | Gigabyte [TRX50 AI TOP specifications](https://www.gigabyte.com/Motherboard/TRX50-AI-TOP/sp?lan=en) and [User's Manual rev. 106](https://download.gigabyte.com/FileList/Manual/mb_manual_trx50-ai-top_106_e.pdf), §1-1 and connector descriptions                                                                                                                                                                                                                                                                                                                                                       | Primary for board product, ITE Super I/O and board connectors. The manual does not assign the LPC channels to particular headers.                                                                                                                                                                                                     |
| S2  | [Board owner's report](https://github.com/frankcrawford/it87/issues/73) and [same owner's positive readings](https://github.com/frankcrawford/it87/issues/73#issuecomment-3592587595), November 2025                                                                                                                                                                                                                                                                                                                                                                                                    | Independent observations of exact DMI identity, a boot where secondary pre-key identity was absent, and another boot with both primary and secondary sensors. This system used Linux 6.14.0-29-generic and the external DKMS driver's reported build `v1.0-204-g60d9def.20251006`.                                                    |
| S3  | [Second owner of the same board, raw ID report](https://github.com/frankcrawford/it87/issues/73#issuecomment-5202206494), August 6, 2026                                                                                                                                                                                                                                                                                                                                                                                                                                                                | Independent observation of primary raw `0x8689` and secondary raw `0x8695` at `0x4E` before a mode-entry key. The later dump operations are outside this scope.                                                                                                                                                                       |
| S4  | Linux [hwmon sysfs interface](https://www.kernel.org/doc/html/v6.18/hwmon/sysfs-interface.html) and [IT87 documentation, v6.18](https://www.kernel.org/doc/html/v6.18/hwmon/it87.html)                                                                                                                                                                                                                                                                                                                                                                                                                  | Primary for the kernel hwmon units, sensor types, and IT87952E having up to three fans with 16-bit readback.                                                                                                                                                                                                                          |
| S5  | Linux [IT87 driver, v6.18](https://github.com/torvalds/linux/blob/v6.18/drivers/hwmon/it87.c), Git blob `e233aafa8856c94c3fde3502732fcda2bd3bf130`, [platform device implementation at the same tag](https://github.com/torvalds/linux/blob/v6.18/drivers/base/platform.c), [hwmon core](https://github.com/torvalds/linux/blob/v6.18/drivers/hwmon/hwmon.c), [device core](https://github.com/torvalds/linux/blob/v6.18/drivers/base/core.c) and [observed DKMS driver at `60d9def`](https://github.com/frankcrawford/it87/blob/60d9def/it87.c), Git blob `f74edf51cbb854cb002fc763291345d7df0e424777` | **lead-only (copyleft)** for mainline device naming, sysfs child and parent links, exact raw ID association, I/O resource ownership, forced-ID visibility, unavailable fan values and cache-refresh alarm-status reads. The mainline driver publishes this same device name and input ABI, and is separate from the DKMS build in S2. |
| S6  | [Super I/O access rev. 4](superio-access.md#slot-1-ite-exit-withhold-rule) and [Gigabyte secondary ITE draft](superio-ite-gigabyte-secondary.md)                                                                                                                                                                                                                                                                                                                                                                                                                                                        | Project's slot-1 safety rule and restrictions for the Windows direct LPC, ECIO and ISA bridge routes.                                                                                                                                                                                                                                 |
| S7  | Gigabyte, [TRX50 AI TOP BIOS F11](https://download.gigabyte.com/FileList/BIOS/mb_bios_trx50-ai-top_8astp003_f11.zip?v=bc9649020d9c9c00c94093b44101906a), [OEM release entry](https://www.gigabyte.com/Motherboard/TRX50-AI-TOP/support?lan=en#support-dl-bios), July 4, 2025, OEM checksum `B290`                                                                                                                                                                                                                                                                                                       | Primary OEM firmware artifact. ZIP SHA-256 `53508a2d8154b7f3372987689bd83adbce84a69cfce77e8c8dfae56ac3c5fc3b`. `TRX50AITOP.F11` image SHA-256 `7c32acc0b048309c29cad2ae201448d77117fd30e34674bce7beee632e1ef801`.                                                                                                                     |
| S8  | UEFI Forum, [ACPI 6.5 §11 Thermal Management](https://uefi.org/specs/ACPI/6.5/11_Thermal_Management.html), §§11.3.1.4 and 11.4.18                                                                                                                                                                                                                                                                                                                                                                                                                                                                       | Primary for the units and semantics of the standard fan status and thermal-zone methods.                                                                                                                                                                                                                                              |
| S9  | Linux mainline [`drivers/hwmon/it87.c`](https://github.com/torvalds/linux/blob/7cd8495c0f16275c4f9abe1cef09a7b5fcd6d046/drivers/hwmon/it87.c#L1032-L1121) at commit `7cd8495c0f16275c4f9abe1cef09a7b5fcd6d046` (2026-11-28), Git blob `bbb3f9788c2e34c01591b8498c7b32349243042f`, and the out-of-tree driver at [commit `8fdc406fff148c033d7535a1ac3d905f77edf3cb`](https://github.com/frankcrawford/it87/blob/8fdc406fff148c033d7535a1ac3d905f77edf3cb/it87.c#L3789-L3887) (2026-11-27), Git blob `451bb92a96139d8060bee5e4d93bc9002d6d1bfa`, both GPL-2.0-or-later                                    | **lead-only (copyleft)**. Recheck of the S5 refresh behavior. Mainline lines 1032–1121 and external lines 3789–3887 still read EC `0x01`–`0x03` when the cache is cold or expired. In mainline the temperature type attribute (lines 1384–1393) reaches the same refresh as the inputs.                                               |
| S10 | [Gigabyte secondary ITE specification revision 9](superio-ite-gigabyte-secondary.md)                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                    | Repository source for the Windows slot-1 candidate row that lists this board as an observed member, the blocker L1 shared by all Linux secondary routes, and the #2519 disposition table.                                                                                                                                             |

## Detection

| Scope                                                                                         | Status                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                   | Default enablement                                               |
| --------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------- |
| Gigabyte TRX50 AI TOP and already bound platform device `it87.2656` with hwmon name `it87952` | S1/S2 pin the board, S2 observes the live secondary device and channels, and S3 observes its exact raw ID. Lead-only S5 associates the name with raw `0x8695` and defines platform identity, the hwmon class link to the canonical child, the child's `device` link to the platform parent, and input representation and visibility. S4 supplies the public Linux ABI. Lead-only S5 establishes the alarm-status reads during cache refresh, and lead-only S9 confirms them at the 2026-11-28 revisions. | Disabled pending the blocking Open question, which is L1 of S10. |
| Other Gigabyte boards, alternate chip IDs, direct Windows LPC, ECIO or ISA bridge paths       | See [#2519](https://github.com/shm11C3/HardwareVisualizer/issues/2519), S6 and S10. S10 lists this board as an observed member of its Disabled Windows slot-1 candidate row.                                                                                                                                                                                                                                                                                                                             | Unsupported by this revision.                                    |

- Require `/sys/class/dmi/id/board_vendor` equal to
  `Gigabyte Technology Co., Ltd.` and `board_name` equal to
  `TRX50 AI TOP`, trimming line endings. S2 reports those fields.
  Its observations omit BIOS and physical PCB revision. Gate on the
  exact observed OS board and controller identity with eligible
  channels, without assigning a firmware or pin-routing layout.
- Require one distinct canonical hwmon node with `name` equal to
  `it87952` and physical platform parent
  `/sys/devices/platform/it87.2656`. Its `subsystem` must resolve
  to `/sys/bus/platform` and `driver` to
  `/sys/bus/platform/drivers/it87`. Resolve `/sys/class/hwmon/hwmonN`
  to the canonical child `/sys/devices/platform/it87.2656/hwmon/hwmonN`.
  Separately resolve the child's `device` link to the platform parent.
  Linux forms the platform ID from EC base `0x0A60` in decimal. Reject
  a name-only match, mismatched ancestry, an unbound node, duplicate
  distinct children or a changed binding. The `hwmonN` suffix does not identify a controller.
  (S4, S5)
- S2 saw `it8689-isa-0a40` as the separate primary. In the
  mainline platform naming scheme it would be `it87.2624` with
  hwmon name `it8689`. Keep its results and attribution independent.
  A primary with missing channels does not remove a valid secondary
  result. Never use readings from the primary path as secondary.
  (S2, S3, S5)
- Mainline can accept a forced chip ID and can ignore a reported
  ACPI conflict under an explicit override (S5). The candidate also
  requires the default `update_vbat` setting. In both driver sources,
  non-default `update_vbat` can set a voltage-sampling enable bit during
  a cache refresh initiated by reading a temperature or fan attribute.
  The exact IT87952E kind has no SMBus-reconfiguration mask. These
  module parameters are not exposed through sysfs (S5). Reject known
  non-default overrides. Canonical driver binding and DMI establish
  identity within the trusted running kernel and its ordinary driver
  configuration. The ABI does not attest a kernel binary or detect an
  administrator's hidden override.

## Published attributes and sample gates

| Attribute                                | Meaning                                             | Units and selection                                                                                   | Source                                               |
| ---------------------------------------- | --------------------------------------------------- | ----------------------------------------------------------------------------------------------------- | ---------------------------------------------------- |
| `temp1_input`, `temp3_input`             | Two published secondary temperatures observed in S2 | Signed millidegrees Celsius. Require matching `temp1_type` or `temp3_type` equal to `4` (thermistor). | S2, S4, S5 (lead-only visibility)                    |
| `fan1_input`, `fan2_input`, `fan3_input` | Three independently published secondary fan speeds  | Integral RPM. Use only present attributes and retain their channel numbers.                           | S2, S4, S5 (lead-only visibility and representation) |

S2 reports 46 and 34 °C for temperature inputs 1 and 3 and 1406,
1486 and 2766 RPM for fan inputs 1–3. It also reports −55 °C
on temperature input 2 with unconfirmed physical meaning. Skip input
2, and reject −55 °C on the scoped inputs as a defensive project gate.
Accept temperatures above −55,000 and at or below 125,000 m°C.
S5 reports a zero 16-bit fan count as `-1` RPM and an all-ones
count as `0` RPM. Accept values from 1 through 675,000 RPM,
the theoretical maximum from the documented 16-bit count conversion
and fixed divisor of 2 (S4, S5). Classify `-1` as invalid and `0`
as unavailable for this profile. Missing, out-of-range, malformed
or denied values stay unavailable. Physical connector names are
unresolved, so use generic secondary channel labels.

## Collection and safety

An empty or expired cache causes a temperature or fan input read to
read EC alarm-status bytes `0x01`, `0x02` and `0x03` in the pinned
[mainline driver](https://github.com/torvalds/linux/blob/v6.18/drivers/hwmon/it87.c#L951-L954)
and the [observed DKMS driver](https://github.com/frankcrawford/it87/blob/60d9def/it87.c#L1333-L1336)
even with default module settings (S5, lead-only). S4 lists no public
IT87952E data sheet, and the exact-board reports in S2 and S3 leave
the effects of reading those bytes unresolved. The candidate stays
disabled.

The 2026-11-28 recheck found the same refresh in mainline `7cd8495`
and the external driver at `8fdc406` (S9, lead-only). Reading
`temp1_type` or `temp3_type` reaches it too, so the type check in this
profile cannot run before the blocker is resolved. A future input-only
refresh would need to cover the type attribute, or the profile would
need a type source outside the refresh. (S5, S9)

- Read only the scoped kernel-owned input and source metadata files
  during requested motherboard collection. No raw I/O, port
  configuration keys, module loading, module binding, or conflict
  override is part of this route.
- S5 normally checks ACPI resource conflicts and requests the
  platform I/O region. The bound driver handles indexed reads.
  A driver that did not bind leaves the secondary collection
  unavailable. The application must never initiate probing to
  work around this case, including on a matching board.
- Keep valid siblings when a channel is absent or invalid. Leave
  existing providers' results independent. Recheck binding when the
  endpoint changes. A known different board is unsupported and an
  absent exact binding on an admitted board is unavailable. Reuse
  the existing motherboard collection models.

## OEM F11 ACPI evidence

The following observations describe the distributed image in S7.
They are separate from the Linux live observations in S2 and S3,
which do not establish the installed BIOS version.

The static inspection unpacked the firmware volume with
[UEFIExtract A76](https://github.com/LongSoft/UEFITool/releases/tag/A76).
It selected DSDT and SSDT objects wholly contained in the extracted
section payloads with a consistent ACPI header, length and checksum,
deduplicated their bytes, and disassembled all 40 distinct tables
with [ACPICA iASL 20260408](https://github.com/open-acpica/acpica/releases/tag/20260408).
This covers the recovered static table set in F11. Tables generated,
patched or installed dynamically at boot and tables from other
firmware builds are outside that set.

| Static table                 | SHA-256                                                            |
| ---------------------------- | ------------------------------------------------------------------ |
| DSDT `AMD/AMI`, 71,925 bytes | `b403531463b0b38f6a648405fd8cf164eb86f32c886477803f3d9d0b2a8410ab` |
| DSDT `AMD/AMI`, 74,677 bytes | `e9a3eceb05782bddfc4e67909dc2fbc2f9aaead6601002929af786f6bd83ac02` |
| SSDT `AMD/TZ01`              | `81101420721ac22d91b4cc011ae5453343371c98c823f098e19cde3a991d63fa` |
| SSDT `GBT/GSWApp`            | `d6216bb78835198025eb74ed439cd433aea80f1a82d92f968bcaab9082309727` |

- The only `_TMP` definition in the recovered tables is the
  `AMD/TZ01` thermal zone. It calculates a repeating value of
  approximately 33–48 °C from an AML-local counter without reading
  a sensor. No `_FST` or `PNP0C0B` fan device was present in the
  recovered tables. (S7, S8)
- The `GBT/GSWApp` table defines a WMI device. Its fixed indexed ITE
  monitor field uses primary ports `0x0A45` and `0x0A46`. Both DSDTs
  declare `0x0A60` and `0x0A65`, which agree with the observed
  secondary controller location, without a sensor method that uses
  those declarations. The WMI dispatch also exposes generic,
  caller-addressed raw port reads and writes. Separate raw calls
  do not establish a firmware-owned secondary sensor transaction or
  shared selector arbitration. (S2, S5, S7)

The recovered F11 interfaces supply no qualified secondary temperature
and RPM path. The static findings neither establish nor change the
effects of the alarm-status reads on the Linux path.

## Synthetic fixture acceptance

These cases describe a future approved path. The current Draft
requires the secondary collector to remain disabled.

| Case                                                                                                                                          | Expected result                                                                                                                          |
| --------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------- |
| Exact board and canonical secondary endpoint, thermistor types, input values 46000/34000 and 1406/1486/2766                                   | Temperatures 46/34 °C and the three fan readings, all attributed to the secondary controller.                                            |
| Primary at `it87.2624` present beside the secondary, primary failed, or only primary present                                                  | Secondary readings never use primary values. Preserve successful independent results. A missing secondary is unavailable.                |
| Different board, `it8792` with the same numeric base, different base, unbound parent, wrong subsystem/driver, or duplicate canonical children | No reads from an unqualified endpoint. Distinguish a known unsupported board from an unavailable binding on the target board.            |
| The class link resolves to the platform parent or another device's hwmon child, or the correct child's `device` link resolves elsewhere       | Reject the endpoint before reading inputs.                                                                                               |
| Missing or denied attribute, malformed integer, unknown sensor type, or temp2 present                                                         | Skip only that channel. Temp2 is always outside this scope.                                                                              |
| Temperatures −55000, −54000, 125000 and 126000; fans −1, 0, 1, 675000 and 675001                                                              | Enforce the stated units and bounds. Invalid or unavailable fan readings never become zero RPM.                                          |
| `hwmonN` renumbering or node replacement                                                                                                      | Preserve identity if the same qualified parent and channel still exist. Discard data from a replaced node until independently qualified. |

## Open questions

- Blocking for the Linux hwmon slice: establish the exact IT87952E
  read semantics of EC alarm-status bytes `0x01`–`0x03`, including
  whether reading clears a latched alarm, or establish an eligible
  kernel read path that avoids those bytes. Selecting only input
  attributes still reaches the shared cache refresh. S10 states this
  as L1 for all Linux secondary routes, with the two resolutions:
  - a released input-only refresh that the app can detect before
    opening an input;
  - a maintainer decision on kernel-owned status reads.
- Required at the flip, after L1: re-key the Detection gates under
  [ADR 0031](../../adr/0031-runtime-sensor-gates-follow-hardware-mechanism.md).
  The bound driver, platform parent and hwmon name `it87952` are the
  ABI mechanism. The DMI board match stays a gate only if this document
  states the mechanism it selects. Candidates are the temp2 exclusion
  and the observed channel set. Otherwise it moves to Status.

- Non-blocking for the Linux hwmon slice: S2 demonstrates the endpoint with DKMS and S4/S5 independently document the same mainline ABI.
  The first candidate reads only compatible already bound endpoints.
  Other driver versions and named physical connectors require
  separate evidence.
- Non-blocking for the Linux hwmon slice: OS ownership leaves raw LPC, ECIO and ISA bridge access outside the scope.
  Separate firmware profiles and a safe Windows transport remain
  tracked by [#2519](https://github.com/shm11C3/HardwareVisualizer/issues/2519).

- Blocking for an OEM ACPI or WMI slice: establish a live temperature
  and RPM endpoint attributable to the secondary controller with an
  audited read path and shared ownership. The recovered F11 tables
  provide no such endpoint. (S7, S8)

## Revision history

| Revision | Date       | Change                                                                                                                                                                                                                                                                                                                                                                                             |
| -------- | ---------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 1        | 2026-11-08 | Propose exact Experimental Linux sysfs coverage for the secondary controller evidenced on TRX50 AI TOP.                                                                                                                                                                                                                                                                                            |
| 2        | 2026-11-08 | Document alarm-status reads in both pinned drivers and return the profile to Draft pending exact chip semantics.                                                                                                                                                                                                                                                                                   |
| 3        | 2026-11-08 | Record the OEM F11 static ACPI and WMI findings. The Linux and firmware routes remain Draft.                                                                                                                                                                                                                                                                                                       |
| 4        | 2026-11-28 | Record the 2026-11-28 recheck of mainline `7cd8495` and the external driver at `8fdc406`. Both still read alarm status in the refresh, and the temperature type attribute reaches it too (S9). Link the shared Linux blocker L1 and the Windows slot-1 candidate row in the Gigabyte secondary specification revision 9 (S10). Add the ADR 0031 re-keying item for the flip. Status remains Draft. |
