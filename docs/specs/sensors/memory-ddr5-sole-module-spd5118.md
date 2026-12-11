# Spec: Linux sole DDR5 module temperature through spd5118 with SPD identity confirmation

| Field | Value |
| --- | --- |
| Revision | 3 |
| Status | Implementation-ready (rev 3) |
| Scope | Experimental read-only temperature for a Linux system whose complete SMBIOS inventory reports exactly one populated DDR5 memory device and whose kernel exposes exactly one SPD5118 I²C client. The bound hub's SPD identity must confirm the populated Type 17 record. Systems with two or more modules or two or more SPD5118 clients, LPDDR5, DDR4, Windows and raw bus routes are excluded. |
| Issue phase | [#2701](https://github.com/shm11C3/HardwareVisualizer/issues/2701) |

This document re-scopes the exact ODROID-H4 gates under
[ADR 0031](../../adr/0031-runtime-sensor-gates-follow-hardware-mechanism.md).
Board, firmware version, module part, PCI identity and client address become
evidence identities. The attribution mechanism is the single-candidate SPD
identity confirmation described below. The multi-module join stays in the
[general DDR5 draft](memory-ddr5-spd5118-type17.md).

## Sources

| ID | Source | Notes |
| --- | --- | --- |
| S1 | DMTF [SMBIOS DSP0134 3.9.0](https://www.dmtf.org/sites/default/files/standards/documents/DSP0134_3.9.0.pdf), §6.1.3 (p. 27), Table 4 (pp. 28–29), §7.17 Table 71 (pp. 97–98), §7.18 note and Table 75 (pp. 99–102), Table 77 (p. 104), §7.18.5 (p. 106), §7.49 Table 141 (p. 152), Annex A §§4.7.7 and 4.8.1–4.8.9 (p. 155) | Primary. String numbers and string sets, Type 16 device count as slots or sockets, one Type 17 per socket whether populated or not, Size 0 for no installed device, `FFFFh` for unknown size, bit 15 granularity and `7FFFh` deferring to the Extended Size in MiB, Device Locator and Bank Locator strings, Memory Type `22h` DDR5 and `23h` LPDDR5, Serial Number and Part Number strings, End-of-Table record. |
| S2 | ABLIC [S-34HTS08AB datasheet, Rev.1.1_00](https://www.ablic.com/en/doc/datasheet/dimm_serial_eeprom_spd/S34HTS08AB_E.pdf), Table 4 (p. 5), Table 7 (p. 10), §4.5.1 and Table 8 (p. 11), §4.6 (p. 13), Table 75 MR0/MR1 (p. 51), Table 80 MR5 (p. 53), Table 82 MR11 (p. 54), MR26 (p. 59), temperature format (p. 63), MR49/MR50 (p. 66) | Primary. Public datasheet of a part that states JEDEC SPD5118 compliance. Hub address composition, host-side address strap, paging, device type, capability, sensor disable and temperature format. |
| S3 | JEDEC *DDR5 DIMM Label*, JESD401-5D, [public-use document mirror](https://studylib.net/doc/28582427/jesd401-5d), §§2.3–2.5, pp. 11–12 | Primary for SPD manufacturing identity offsets and byte order: manufacturer ID 512–513, location 514, date 515–516, serial 517–520, module part 521–550, all zero-based. |
| S4 | Micron [*DDR5 SDRAM RDIMM Core*](https://www.mouser.com/datasheet/2/671/ddr5_rdimm_core-3310292.pdf), Serial Presence Detect section, SPD EEPROM block map | Primary. The base SPD CRC covers bytes 0–509. Manufacturing data starts at byte 512 and is not covered by that CRC. |
| S5 | Linux [SPD5118 hwmon ABI](https://docs.kernel.org/hwmon/spd5118.html) and [generic hwmon ABI, v6.18](https://www.kernel.org/doc/html/v6.18/hwmon/sysfs-interface.html) | Public ABI of the kernel interface this project reads. `temp1_input` in millidegrees Celsius, `temp1_enable`, read-only `eeprom`, read-to-clear alarm attributes. |
| S6 | Linux v6.18 [DMI-based SPD instantiation](https://github.com/torvalds/linux/blob/v6.18/drivers/i2c/i2c-smbus.c#L375-L488), callers in [Intel I801](https://github.com/torvalds/linux/blob/v6.18/drivers/i2c/busses/i2c-i801.c#L1180-L1186) ([mux segments](https://github.com/torvalds/linux/blob/v6.18/drivers/i2c/busses/i2c-i801.c#L1286-L1289)) and [AMD PIIX4](https://github.com/torvalds/linux/blob/v6.18/drivers/i2c/busses/i2c-piix4.c#L966-L974) | **lead-only (copyleft)**. How the kernel counts slots and populated modules from Type 17 and which addresses it tries. |
| S7 | Linux v6.18 [hwmon configuration](https://github.com/torvalds/linux/blob/v6.18/drivers/hwmon/Kconfig#L2320-L2334) and [SPD5118 driver](https://github.com/torvalds/linux/blob/v6.18/drivers/hwmon/spd5118.c), Git blob `5da44571b6a0ce43b621faba9e67d81491ff0b28`: [autodetect address list](https://github.com/torvalds/linux/blob/v6.18/drivers/hwmon/spd5118.c#L30-L31), [temperature unit](https://github.com/torvalds/linux/blob/v6.18/drivers/hwmon/spd5118.c#L67-L96), [EEPROM read](https://github.com/torvalds/linux/blob/v6.18/drivers/hwmon/spd5118.c#L336-L400), [chip checks](https://github.com/torvalds/linux/blob/v6.18/drivers/hwmon/spd5118.c#L590-L745) | **lead-only (copyleft)**. Driver autodetection default, chip and capability checks, 250 m°C quantization, 1024-byte read-only NVMEM and its lock. |
| S8 | Linux [regmap, v6.18](https://github.com/torvalds/linux/blob/v6.18/drivers/base/regmap/regmap.c), paged ranges and locked reads | **lead-only (copyleft)**. Serialized page selection and read, and no restoration of the previous page. |
| S9 | Linux v6.18 [I²C bus](https://github.com/torvalds/linux/blob/v6.18/drivers/i2c/i2c-core-base.c#L699-L705), [adapter registration](https://github.com/torvalds/linux/blob/v6.18/drivers/i2c/i2c-core-base.c#L1557-L1565), [client registration](https://github.com/torvalds/linux/blob/v6.18/drivers/i2c/i2c-core-base.c#L999-L1004), [device core subsystem link](https://github.com/torvalds/linux/blob/v6.18/drivers/base/bus.c#L493-L510), [character-device class](https://github.com/torvalds/linux/blob/v6.18/drivers/i2c/i2c-dev.c#L611-L614), [hwmon device registration](https://github.com/torvalds/linux/blob/v6.18/drivers/hwmon/hwmon.c#L973-L984), [NVMEM sysfs attributes](https://github.com/torvalds/linux/blob/v6.18/drivers/nvmem/core.c#L373-L436) and the [I²C sysfs ABI](https://github.com/torvalds/linux/blob/v6.18/Documentation/i2c/i2c-sysfs.rst) | Public sysfs topology ABI. **lead-only (copyleft)** for subsystem link targets, the separate character-device class, the hwmon child's parent and the NVMEM alias. |
| S10 | dmidecode 3.5 [manual](https://github.com/mirror/dmidecode/blob/dmidecode-3-5/man/dmidecode.8), OPTIONS and DMI TYPES, and the [ODROID-H4 rev 3 inventory completion contract](memory-ddr5-odroid-h4-spd5118.md#inventory-completion) with its dmidecode 3.5 sources | Public command interface. Decoder traversal, Type 127 rendering and diagnostic facts are **lead-only (copyleft)** as recorded in that contract. |
| S11 | Hardkernel [ODROID-H4 hardware specification](https://www.hardkernel.com/blog-2/odroid-h4-series/), Dasharo [H4 hardware validation matrix](https://docs.dasharo.com/variants/hardkernel_odroid_h4/hardware-matrix/), and Dasharo coreboot `7d10ea62` [Type 17 serial output](https://github.com/Dasharo/coreboot/blob/7d10ea62/src/lib/smbios.c#L164-L174) | Primary for the single DDR5 SO-DIMM socket. The firmware source is **lead-only (copyleft)** for its eight-digit forward serial rendering. Evidence for the best-evidenced member only. |
| S12 | AMD [*Ubuntu Tuning Guide for AMD EPYC 9005 Series Processors*](https://docs.amd.com/api/khub/documents/2tw6thFYsT7~8Hl2Cdo68g/content#page=30), document 58470 rev 1.0, §2.10.1, pp. 26–28 | First-hand Type 17 examples with eighteen hexadecimal serial digits. No paired EEPROM dump or producer rule. |
| S13 | dmidecode 3.5, upstream `dmidecode-3-5` tag, [decoder token for an invalid string number](https://github.com/mirror/dmidecode/blob/dmidecode-3-5/dmidecode.c#L87), [string lookup and character filter](https://github.com/mirror/dmidecode/blob/dmidecode-3-5/dmidecode.c#L116-L158), [Type 17 length checks, locator lines and Part Number line](https://github.com/mirror/dmidecode/blob/dmidecode-3-5/dmidecode.c#L4679-L4719) and [attribute line form](https://github.com/mirror/dmidecode/blob/dmidecode-3-5/dmioutput.c#L63-L73) | **lead-only (copyleft)**. How the decoder this route reads renders the Device Locator, Bank Locator and Part Number strings, including string number 0 and a string number past the end of the string set. |
| S14 | dmidecode upstream repository on [Savannah](https://cgit.git.savannah.nongnu.org/cgit/dmidecode.git), tags `dmidecode-3-5` (commit `484f8935`), `dmidecode-3-6` (commit `51b1ecc2`) and `dmidecode-3-7` (commit `21a2ee3f`). 3.5: [1024-based split and unit names](https://cgit.git.savannah.nongnu.org/cgit/dmidecode.git/tree/dmidecode.c?h=dmidecode-3-5#n276) (lines 276–317), [Type 17 Size](https://cgit.git.savannah.nongnu.org/cgit/dmidecode.git/tree/dmidecode.c?h=dmidecode-3-5#n2714) (lines 2714–2727), [Extended Size](https://cgit.git.savannah.nongnu.org/cgit/dmidecode.git/tree/dmidecode.c?h=dmidecode-3-5#n2729) (lines 2729–2743), [choice between them](https://cgit.git.savannah.nongnu.org/cgit/dmidecode.git/tree/dmidecode.c?h=dmidecode-3-5#n4690) (lines 4690–4693). 3.6: [split and unit names](https://cgit.git.savannah.nongnu.org/cgit/dmidecode.git/tree/dmidecode.c?h=dmidecode-3-6#n278) (lines 278–319), [Type 17 Size](https://cgit.git.savannah.nongnu.org/cgit/dmidecode.git/tree/dmidecode.c?h=dmidecode-3-6#n2747) (lines 2747–2760), [Extended Size](https://cgit.git.savannah.nongnu.org/cgit/dmidecode.git/tree/dmidecode.c?h=dmidecode-3-6#n2762) (lines 2762–2776), [choice](https://cgit.git.savannah.nongnu.org/cgit/dmidecode.git/tree/dmidecode.c?h=dmidecode-3-6#n4870) (lines 4870–4873). 3.7: [split and unit names](https://cgit.git.savannah.nongnu.org/cgit/dmidecode.git/tree/dmidecode.c?h=dmidecode-3-7#n277) (lines 277–319), [Type 17 Size](https://cgit.git.savannah.nongnu.org/cgit/dmidecode.git/tree/dmidecode.c?h=dmidecode-3-7#n2833) (lines 2833–2846), [Extended Size](https://cgit.git.savannah.nongnu.org/cgit/dmidecode.git/tree/dmidecode.c?h=dmidecode-3-7#n2848) (lines 2848–2862), [choice](https://cgit.git.savannah.nongnu.org/cgit/dmidecode.git/tree/dmidecode.c?h=dmidecode-3-7#n4975) (lines 4975–4978), the [binary unit prefix change](https://cgit.git.savannah.nongnu.org/cgit/dmidecode.git/commit/?id=c3baa372f5a4e4be81a767862dd17f3c60f50836) (commit `c3baa372`, first in `dmidecode-3-7`) and the [3.7 NEWS entry](https://cgit.git.savannah.nongnu.org/cgit/dmidecode.git/tree/NEWS?h=dmidecode-3-7) "[COMPATIBILITY] Use binary unit prefixes" | **lead-only (copyleft)**. How the decoder renders the Type 17 `Size` line: the empty, unknown and sized forms, the unit spellings before and from 3.7, integer values and the 1024-based unit steps. The attribute line form is the one cited in S13 and is unchanged at `dmidecode-3-7`. |
| S15 | Observed capture from the maintainer's machine: dmidecode 3.7 on Arch Linux, Dell Inspiron 5405 (AMD Renoir), two 8 GiB DDR4 SO-DIMMs, serial numbers zeroed. Committed in this repository at commit `e9c133a5` as `hardviz/core/src/infrastructure/providers/linux/testdata/dmidecode-3.7-renoir-2x8gib-ddr4.txt` | Observed rendering of a populated Type 17 under dmidecode 3.7: `Size: 8 GiB`, alongside the separate lines `Volatile Size: 8 GiB`, `Non-Volatile Size: None`, `Cache Size: None` and `Logical Size: None`. DDR4, so it shows the rendering only and is not a member of this route. |

## Detection and scoped enablement

| Condition | Gate kind | Source |
| --- | --- | --- |
| The existing inventory completion contract passes: fixed `pkexec dmidecode --type memory --type 127`, successful exit, empty stderr, no decoder diagnostics and exactly one terminal decoded Type 127 record. | safety | S1, S10 (lead-only decoder facts) |
| Type 16 and Type 17 handles are unique. Every Type 17 array handle resolves to a reported Type 16. Each array's declared device count equals its associated Type 17 records. Exactly one Type 17 has a known nonzero size and every other Type 17 is empty, as defined in [Size values](#size-values). The sized record has Memory Type `22h` and a reported Device Locator as defined in [Locator values](#locator-values). | mechanism | S1, S13/S14 (lead-only decoder rendering), S15 |
| Exactly one canonical I²C client in the system has the name `spd5118` or a `driver` link to `/sys/bus/i2c/drivers/spd5118`. Bound and unbound clients both count. | mechanism | S5, S7/S9 (lead-only) |
| The client address has bits 6:3 equal to `1010b` (`0x50`–`0x57`). The HID bits 2:0 are never interpreted as a slot. | safety | S2 Table 7 |
| Kernel ownership: the client's `driver` link resolves to `/sys/bus/i2c/drivers/spd5118`. The client and its immediate adapter have `subsystem` links resolving to `/sys/bus/i2c`. The canonical parent of the direct `eeprom` file is the client. Exactly one hwmon child named `spd5118` lies under the client's `hwmon` directory, and its `device` link resolves to the same client. Class targets such as `/sys/class/i2c-adapter` and `/sys/class/i2c-dev` are rejected. | safety | S5, S9 (lead-only) |
| SPD identity confirmation (below) passes against the sole populated Type 17. | safety | S1, S3, S4 |
| `temp1_enable` of that hwmon child reads `1`. | mechanism | S5, S7 (lead-only visibility) |

| Scope | Status | Default enablement |
| --- | --- | --- |
| Sole populated DDR5 module, sole `spd5118` client and confirmed SPD identity | S1 defines the inventory cardinality and DDR5 type. S2 defines the hub address structure and temperature format. S3/S4 define the identity bytes and show they are outside the base CRC. S5 is the public ABI. Depends on lead-only S6 (kernel Type 17 driven instantiation), S7 (driver checks, quantization, NVMEM), S8 (paging and locking), S9 (ownership links), the S10 decoder facts, the S13 locator and invalid Part Number renderings, and the S14 Size renderings (observed for 3.7 in S15). Best-evidenced member: HARDKERNEL ODROID-H4, Dasharo (coreboot+UEFI) v0.9.1, Samsung `M425R1GB4BB0-CWMOD`, client `0x52` under Intel I801 `8086:54A3` (S11). No live capture of a non-ODROID member exists. | Experimental. |
| Sole populated DDR5 module whose Type 17 serial uses a syntax other than the two forms below | No confirmation rule. | Unsupported. |
| Two or more populated DDR5 modules, or two or more `spd5118` clients | Producer mapping unresolved; see the [general DDR5 draft](memory-ddr5-spd5118-type17.md). | Unsupported by this document. |
| LPDDR5 (`23h`), DDR4, unbound hubs, Windows and raw bus routes | Not specified here. | Unsupported. |

Precedence. A system that passes every gate of the
[Protectli VP2430 specification](memory-ddr5-protectli-vp2430-spd5118.md)
uses that route, which reads no EEPROM bytes. The
[ODROID-H4 specification](memory-ddr5-odroid-h4-spd5118.md) at rev 3 remains
a separate implementation input. This document does not admit every
configuration that rev 3 admits:

- Rev 3 can qualify the inventory from a readable, valid same-boot binary
  SMBIOS table. This document requires the text completion contract.
- Rev 3 checks only its bound endpoint. This document rejects a system with
  any second `spd5118` client, bound or not, because an unbound client can be
  the hub of an unreported module.

An ODROID-H4 configuration passes the gates of this document only when it
passes the text contract, has a single `spd5118` client, and also passes
every other gate here, including the ownership gate and the identity
confirmation.

## Attribution mechanism (facts)

| Item | Fact | Source |
| --- | --- | --- |
| Type 17 cardinality | One Type 17 exists per memory-device socket, populated or not. Type 16 Number of Memory Devices counts slots or sockets and equals the associated Type 17 count. | S1 §7.18 note p. 99, Table 71 p. 98, Annex A §§4.7.7, 4.8.1 p. 155 |
| Type 17 Size | `0000h` means no memory device is installed in the socket. `FFFFh` means unknown. `7FFFh` defers to Extended Size. Otherwise bit 15 selects the unit of bits 14:0: 0 for MiB, 1 for KiB. The examples are 1024-based: `8100h` is 256 KiB and `0100h` is 256 MiB. | S1 Table 75 p. 100 |
| Type 17 Extended Size | Offset `1Ch`, present from SMBIOS 2.7. Bits 30:0 hold the size in MiB and bit 31 is reserved. It is meaningful only when Size is `7FFFh`. `0000_8000h` is 32 GiB (32,768 MiB). | S1 Table 75 p. 102, §7.18.5 p. 106 |
| Type 17 Memory Type | `22h` DDR5, `23h` LPDDR5. | S1 Table 77 p. 104 |
| Hub 7-bit address | Device type ID `1010b` in bits 6:3, followed by a 3-bit HID in bits 2:0. Up to eight hubs share one bus. | S2 Table 7 p. 10, §4.5.1 p. 11 |
| HID origin | The hub samples a resistor on its HSA pin at power-up. The resistor is on the host side of the connector, so the board design selects each socket's HID. Table 8 numbers example DIMMs 0–7 by HID. It does not relate a HID to a board socket label or an SMBIOS locator. No firmware-independent address-to-socket rule is defined. | S2 Table 4 p. 5, §4.4 p. 10, Table 8 p. 11 |
| Kernel instantiation | On an I801 adapter (the main adapter when not multiplexed, otherwise each mux segment) and on PIIX4 port 0, the kernel counts Type 17 records as slots, capped at 8. It counts records with nonzero size and a defined memory type as populated, and stops if populated types differ. For DDR5 and LPDDR5 it tries addresses `0x50` upward, one per slot, and stops once it has instantiated as many clients as populated records. | S6 (lead-only) |
| Driver autodetection | The SPD5118 driver's own address scan of `0x50`–`0x57` is disabled by default on x86 systems with DMI. | S7 (lead-only) |
| Misattribution hazard | If firmware reports an installed module as empty or omits its record, the kernel can bind the unreported module's hub. The populated count and the client count are then both one. Cardinality alone cannot detect this. | S1, S6 (lead-only) |
| Availability limit | With one Type 17 record the kernel tries only `0x50`. A sole module strapped to another HID has no client unless another mechanism instantiated it. | S2, S6 (lead-only) |

## SPD identity confirmation

Read exactly 39 bytes at EEPROM offsets 512–550 through the client's
direct `eeprom` (S3, S5). A short or failed read fails the gate.

| SPD bytes (zero-based) | Accepted Type 17 counterpart | Source |
| --- | --- | --- |
| 517–520, serial | Type 17 Serial Number of exactly 8 hexadecimal digits equals these four bytes rendered in increasing address order, two digits per byte. | S3; S11 (lead-only) for the observed producer form |
| 512–520, manufacturer ID, location, date and serial | Type 17 Serial Number of exactly 18 hexadecimal digits equals these nine bytes rendered in increasing address order, two digits per byte. | S3, S12 |
| 521–550, module part | ASCII with trailing ASCII spaces removed. When the Type 17 Part Number is present, printable and not a placeholder, it must equal this value exactly. | S1, S3 |

- Accept either hexadecimal letter case. Preserve leading zeros. Do not try
  reversed byte order, other groupings, prefixes or suffixes.
- Reject a Type 17 serial that is absent, blank, of another length, not
  hexadecimal, or a placeholder. Reject an SPD serial of four `00` or four
  `FF` bytes.
- Treat a Type 17 part of `Not Specified`, `Unknown`, all spaces or empty as
  absent. Then the serial alone confirms. Do not case-fold, truncate or
  prefix-match parts.
- A Type 17 part of exactly `<BAD INDEX>` fails the confirmation, whatever
  the SPD part bytes hold. The decoder prints that token for an invalid
  string number (S13, lead-only), and a firmware string with the same text
  cannot be told apart from it. So the part is neither absent nor compared,
  and an SPD part that also reads `<BAD INDEX>` does not confirm it.
- The base SPD CRC does not cover bytes 512–550 and cannot replace this
  comparison (S4).

What a match shows. Both sides have exactly one candidate, so the comparison
never chooses between modules. If the producer renders the serial in the
accepted forward form, a match shows that the bound hub belongs to the
module the firmware reports for its sole populated record, unless a hidden
installed module has the same serial and, when the part is usable, the same
part (Open questions). Forward rendering alone therefore does not prove
attribution. If the producer
uses another form, a match is still possible when the reported string equals
the forward rendering of an unreported module's bytes. For example, an
unreported bound module with SPD serial `01 23 45 67` matches a reported
module with SPD serial `67 45 23 01` whose producer reverses byte order. This
case needs firmware that hides an installed module, renders serials in a
non-forward form, and two serials related by that rendering. It also needs
equal parts when the Type 17 part is usable. Any other producer form yields
no match and leaves the temperature unavailable.

## Locator values

| Item | Fact | Source |
| --- | --- | --- |
| String numbers | A Type 17 string field holds a nonzero string number that names the nth string after the formatted area. A field that references no string holds 0. Each string ends with a null byte and the set ends with an additional null byte, so a referenced string is never empty. | S1 §6.1.3 p. 27 |
| Device Locator | Offset `10h`, string. It identifies the physically labelled socket or board position of the device, for example `SIMM 3`. A conforming implementation sets it to a non-null value. | S1 Table 75 p. 101, Table 4 p. 29, Annex A §4.8.9 p. 155 |
| Bank Locator | Offset `11h`, string. It identifies the physically labelled bank of the device, for example `Bank 0` or `A`. No conformance clause requires it to be non-null. | S1 Table 75 p. 101, Annex A §4.8 p. 155 |
| Record length | Each Type 17 is at least `15h` bytes long, so both locator fields are present in a conforming record. | S1 Annex A §4.8.2 p. 155 |
| Decoder lines | For a Type 17 of at least `15h` bytes the decoder prints one `Locator` line and one `Bank Locator` line. Each line is a tab, the field name, a colon, one space, the value and a newline. For a shorter record it prints neither line. | S13 (lead-only) |
| Decoder values | For each locator line the decoder prints exactly one of three values: `Not Specified` when the string number is 0, `<BAD INDEX>` when the string number is larger than the number of strings in the set, or otherwise the referenced string. It prints no other word, such as `Unknown` or `None`, for these two fields. | S13 (lead-only) |
| Character filter | In a printed firmware string the decoder replaces every byte below `20h` or at or above `7Fh` with `.`. The space byte `20h` is kept, so a firmware string's leading and trailing spaces reach the output. | S13 (lead-only) |
| Ambiguity | A firmware string whose text is `Not Specified` or `<BAD INDEX>` prints the same line as the decoder's token. The text output cannot tell them apart. | S13 (lead-only) |

Normalization and comparison. Take the value as the text after the line's
first colon and its one following space, up to the end of the line. Remove
leading and trailing space bytes (`20h`). The value is **unreported** when
the result is empty or when it is byte-for-byte equal, with exact case, to
one of these tokens:

| Token | Meaning | Source |
| --- | --- | --- |
| `Not Specified` | String number 0, or a firmware string with that text | S1 §6.1.3 p. 27; S13 (lead-only) for the rendering |
| `<BAD INDEX>` | String number past the end of the string set, or a firmware string with that text | S1 §6.1.3 p. 27; S13 (lead-only) for the rendering |
| empty after removing spaces | Firmware string made only of spaces | S13 (lead-only) for space retention |

Every other value is reported, including `not specified`, `<bad index>`,
`Bad Index`, `Unknown`, `Not Provided` and `None`. They reach the output
only as firmware text, never as a decoder token for a locator (S13,
lead-only), and no source defines them as placeholder values. A reported value is used as its normalized text.

| Locator | Unreported or missing line | Reported |
| --- | --- | --- |
| Device Locator | The detection gate fails. No reading is published, and the ordinary inventory is kept. | Used as the label. |
| Bank Locator | Omitted from the label. The reading is still published with the Device Locator alone. | Appended to the label as Device Locator, ` / `, Bank Locator. |

The locator only labels the reading. It never takes part in attribution,
which rests on the single-candidate inventory and the SPD identity
confirmation.

These locator rules govern this route only. The
[ODROID-H4](memory-ddr5-odroid-h4-spd5118.md) and
[Protectli VP2430](memory-ddr5-protectli-vp2430-spd5118.md) routes keep
the locator rules of their own specifications. A reading produced through
one of those routes is not affected by this revision.

## Size values

| Item | Fact | Source |
| --- | --- | --- |
| Size line | For a Type 17 of at least `15h` bytes the decoder prints exactly one line named `Size`, in the line form of S13. It renders Extended Size on that line when the record is at least `20h` bytes long and Size is `7FFFh`, and renders the Size field otherwise. For a shorter record it prints no `Size` line. Lines named `Volatile Size`, `Non-Volatile Size`, `Cache Size` and `Logical Size` are separate fields. | S14 (lead-only), S15 |
| Size `0000h` | Rendered `No Module Installed`. | S14 (lead-only) |
| Size `FFFFh` | Rendered `Unknown`. | S14 (lead-only) |
| Other Size values | The size in KiB, from bit 15 and bits 14:0, is split into 1024-based steps. The decoder prints one unsigned decimal integer, one space and one unit: the largest unit that holds a nonzero part, or the next smaller unit when that smaller part is also nonzero. Example: 1536 MiB prints as `1536 MiB`, 1024 MiB as `1 GiB`. Values are always integers, with no sign, no leading zero and no decimal point. Reachable units are KiB, MiB and GiB. A size of 0 KiB (Size `8000h`) prints as `0` with the KiB unit. | S14 (lead-only) |
| Extended Size | Bits 30:0 are taken in MiB and bit 31 is ignored. The decoder prints the value in MiB when it is not a whole number of GiB, in GiB when it is a whole number of GiB but not of TiB, and in TiB otherwise. The integer has no upper cap at 1023, for example `1536 GiB`. A value of 0 prints as `0` with the TiB unit. Reachable units are MiB, GiB and TiB. The largest printed integer is 2,147,483,647. | S14 (lead-only) |
| Unit spellings | Up to and including `dmidecode-3-6` the units print as `kB`, `MB`, `GB` and `TB`. From `dmidecode-3-7` (commit `c3baa372`) they print as `KiB`, `MiB`, `GiB` and `TiB`. Only the spelling changed. Both spellings name the same 1024-based steps, so `8 GB` from 3.6 and `8 GiB` from 3.7 both mean 8 × 1024³ bytes. | S14 (lead-only), S15 for `8 GiB` |
| Unknown Extended Size | The decoder has no separate unknown rendering for Extended Size. Size `7FFFh` in a record shorter than `20h` bytes is rendered from the Size field as 32,767 MiB. | S14 (lead-only) |

Classification. Take the value as the text after the `Size` line's first
colon and its one following space, up to the end of the line. Compare it
byte for byte, with exact case and without trimming. Only the line whose
field name is exactly `Size` counts.

| Class | Value | Meaning |
| --- | --- | --- |
| Empty | Exactly `No Module Installed`. | Size `0000h`. The socket counts toward its array and holds no module. |
| Known nonzero size | One or more ASCII digits with a first digit other than `0`, a value from 1 to 2,147,483,647, one space, then exactly one of `kB`, `MB`, `GB`, `TB`, `KiB`, `MiB`, `GiB`, `TiB`, and nothing else. | Populated. The size is the integer times 1024¹, 1024², 1024³ or 1024⁴ bytes for the four units in each set, in that order. |
| Unknown | `Unknown`; any `0` size such as `0 kB`, `0 KiB`, `0 TB` or `0 TiB`; a missing `Size` line; every other value, including other case (`8 gib`, `8 GIB`, `8 Gb`), decimals (`8.0 GiB`), a missing or doubled space, leading zeros or a sign, `bytes` or a unit above TiB, and leading or trailing spaces. | Size unknown. The detection gate fails. |

Both unit sets are accepted on every decoder version. The route never
infers the decoder version, and a distribution build may carry either
spelling. The size number takes no further part in the route: it neither
selects the module nor appears in the label.

## Read procedure and decode

1. Run only within the existing explicit Linux detailed inventory request.
   Apply the completion contract and the inventory gates before any sysfs
   attribute read. Use no second privileged action and no background prompt.
2. Qualify the sole client and its ownership links. Count canonical aliases
   of one client once.
3. Read the 39-byte identity slice and apply the confirmation above.
4. Read `temp1_enable` and require `1`. Then read `temp1_input` once.
5. Accept a complete signed decimal integer greater than 0, at most
   125,000 and a multiple of 250. The upper bound and positivity are project
   plausibility gates. The 250 m°C step is the driver's quantization (S7,
   lead-only), consistent with the hub's 0.25 °C format (S2 p. 63).
6. Divide by 1000 to get °C. Attach it to the sole populated Type 17 record
   and label it as defined in [Locator values](#locator-values): the
   normalized Device Locator, followed by ` / ` and the normalized Bank
   Locator only when the Bank Locator is reported.
7. Any failed gate leaves the temperature unavailable and keeps the ordinary
   inventory and utilization.

## Quirks

- In legacy one-byte addressing the identity slice lies on 128-byte page 4,
  in-page offsets 0–38. The kernel may write the volatile page pointer
  MR11 bits 2:0 to select it and does not restore the previous page. A later
  temperature read selects page 0 again. Volatile registers, including the
  temperature, need no page selection. These writes are part of the kernel's
  read protocol (S2 §4.6 p. 13 and MR11 p. 54; S7/S8 lead-only).
- The driver checks the hub's device type `0x5118` in MR0/MR1 and the
  temperature support bit MR5[1] before registering the hwmon device
  (S2 pp. 51, 53; S7 lead-only). MR26[0] set disables the sensor (S2 p. 59).
  `temp1_enable` reports this state (S5).

## Safety notes

- The application never opens raw I²C, SMBus or I3C devices, scans
  addresses, instantiates, binds or unbinds clients, selects pages, changes
  addressing mode, enables the sensor, or writes EEPROM, PMIC or limit data.
- Do not read alarm attributes, whose reads can clear state (S5).
- The kernel's NVMEM and register-map locks serialize the kernel's own
  accesses. They do not arbitrate with firmware or with independent raw bus
  clients (S7/S8, lead-only).
- Keep serial and part values local to the request. Do not display, persist
  or send them. Discard the confirmation when the boot inventory, client or
  hwmon child changes, and requalify a recreated or renumbered node.

## Synthetic fixture acceptance

| Case | Required result |
| --- | --- |
| Complete inventory, one array with one populated DDR5 Type 17 with Device Locator `DIMM 0` and Bank Locator `Not Specified`, sole `spd5118` client at `0x52`, SPD serial `01 23 45 67`, Type 17 serial `01234567`, equal part, enable `1`, input `40250` | 40.25 °C on the sole Type 17 record, labelled `DIMM 0`. |
| As the first row, Device Locator `DIMM 0`, Bank Locator `BANK 0` | 40.25 °C labelled `DIMM 0 / BANK 0`. |
| As the first row, Device Locator `<BAD INDEX>` | Unavailable. Ordinary inventory preserved. |
| As the first row, Device Locator `Not Specified`, empty or only spaces | Unavailable. Ordinary inventory preserved. |
| As the first row, Device Locator `DIMM 0`, Bank Locator `<BAD INDEX>` | 40.25 °C labelled `DIMM 0`. |
| As the first row, Device Locator `DIMM 0`, Bank Locator `Not Specified` or only spaces | 40.25 °C labelled `DIMM 0`. |
| As the first row, Device Locator `␠DIMM 0␠` and Bank Locator `BANK 0␠`, where `␠` is one space byte | 40.25 °C labelled `DIMM 0 / BANK 0`. |
| As the first row, Device Locator `Unknown`, Bank Locator `None` | 40.25 °C labelled `Unknown / None`. Neither is a decoder token. |
| As the first row, Device Locator `<bad index>` | 40.25 °C labelled `<bad index>`. Tokens match with exact case. |
| As the first row, Size `8 GiB` (dmidecode 3.7 rendering), with a `Volatile Size: 8 GiB` line in the same record | 40.25 °C labelled `DIMM 0`. |
| As the first row, Size `8 GB` (rendering before 3.7) | 40.25 °C labelled `DIMM 0`. |
| As the first row, Size `512 KiB`, `1536 MiB`, `31 GiB`, `32767 MiB`, `1536 GiB`, `2 TiB`, `512 kB`, `8192 MB` or `2 TB` | 40.25 °C labelled `DIMM 0`. |
| As the first row, Size `Unknown`, `0 KiB`, `0 kB`, `0 TiB` or `0 TB` | Unavailable. Ordinary inventory preserved. |
| As the first row, Size `8 gib`, `8 GIB`, `8 Gb`, `8.0 GiB`, `8GiB`, `8␠␠GiB`, `08 GiB`, `+8 GiB`, `8 GiB␠`, `␠8 GiB`, `8 PiB`, `8 bytes`, `2147483648 MiB` or empty, where `␠` is one space byte | Unavailable. |
| As the first row, the populated record has no `Size` line | Unavailable. |
| As the first row, but the array declares two devices and has a second Type 17 with Size `No Module Installed`; the populated record has Size `8 GiB` | 40.25 °C on the populated record, labelled `DIMM 0`. |
| As the previous row, the second Type 17 has Size `Unknown` | Unavailable. |
| One array with one Type 17 whose `Size` is `No Module Installed` and whose `Volatile Size` is `8 GiB` | Unavailable. Only the `Size` line counts, so no module is populated. |
| As the first row, Type 17 part `<BAD INDEX>` and an SPD part of any value, including bytes 521–550 reading `<BAD INDEX>` padded with ASCII spaces | Unavailable. The Type 17 part fails without comparison. |
| SPD serial `0A 1B 2C 3D`, Type 17 serial `0a1b2c3d` or `0A1B2C3D`, otherwise as above | Confirmed. |
| SPD bytes 512–520 `80 CE 01 23 45 01 23 45 67`, Type 17 serial `80CE01234501234567` | Confirmed. |
| Type 17 serial `67452301` against SPD `01 23 45 67` | Unavailable. No reversed match. |
| Serial matches, Type 17 part differs from the SPD part | Unavailable. |
| Type 17 part `Not Specified`, serial matches | Confirmed. |
| SPD serial all `00` or all `FF`, or Type 17 serial blank, 7 or 10 digits, or non-hexadecimal | Unavailable. |
| Two populated Type 17 records, or a populated record with Size `FFFFh` | Unavailable. |
| Two `spd5118` clients, one of them unbound | Unavailable. |
| Firmware reports one populated module, the sole client belongs to an unreported module with a different serial | Unavailable. |
| Populated record is LPDDR5 or DDR4 | Unavailable. |
| Duplicate handle, unresolved array handle or declared count mismatch | Unavailable. |
| Missing Type 127, header-only marker, diagnostics, stderr or failed exit | Unavailable. Ordinary inventory preserved. |
| Client address `0x48` with name `spd5118` | Unavailable. |
| Adapter or client `subsystem` link resolving to `/sys/class/i2c-adapter` or `/sys/class/i2c-dev`, foreign `eeprom` parent, or hwmon child of another client | Unavailable. |
| Board `Protectli` / `VP2430` passing the VP2430 gates | VP2430 route applies. No EEPROM read. |
| ODROID-H4 with another firmware version or another module part, otherwise passing every gate | Confirmed and available. |
| `temp1_enable` `0` | No `temp1_input` read. Unavailable. |
| `temp1_input` 0, 250, 125000, 125250, 40251 | Accept only 250 and 125000. |
| Short EEPROM read | Unavailable. |

## Open questions

- Non-blocking for #2701 Experimental: every runtime gate fails closed and only a confirmed identity yields a reading.
  No same-boot capture of SPD identity, Type 17 identity and temperature on a
  system other than the ODROID-H4 family has been found. Demonstrated
  availability beyond the best-evidenced member is unknown.
- Non-blocking for #2701 Experimental: a false match needs a hidden installed module whose rendered identity collides with the reported one, which no observed producer or capture shows.
  Confirmation passes for an unreported module when the forward rendering
  of its SPD bytes equals the reported Type 17 serial and, when the part is
  usable, the parts are equal. With a forward producer this requires equal
  serials, which manufacturers assign to be unique. With a producer that
  uses another form, such as reversed byte order, the two serials can be
  distinct (see "What a match shows"). Manufacturer uniqueness does not
  exclude that case. Which serial form a given producer uses is not proven
  outside the best-evidenced member. The eight-digit form compares only
  the four serial bytes plus the part.
- Non-blocking for #2701 Experimental: the route does not depend on board-specific HID maps.
  Platform design guides that would tie HSA resistors to socket labels are
  not public. Multi-module attribution by address stays unavailable.
- Non-blocking for #2701 Experimental: instantiation facts only limit availability, never attribution.
  The kernel instantiation behavior is pinned to Linux v6.18 (S6, S7).
  Other kernel versions may instantiate more or fewer clients. Any client
  still has to pass every gate here.
- Non-blocking for #2701 Experimental: the locator only labels the reading and never takes part in attribution.
  Firmware may store a word such as `Unknown`, `None` or `Not Provided` as
  a locator string to mean "not known". No primary source or capture found
  for this revision shows such a value on a DDR5 Type 17, so these words
  are reported values and appear in the label verbatim. A capture showing
  one of them would justify adding it to the token table in a later
  revision. The unreported tokens are pinned to the dmidecode 3.5
  rendering (S13). Another decoder version may render string number 0 or
  an invalid string number differently.
- Non-blocking for #2701 Experimental: the size only classifies a record as empty, sized or unknown and never takes part in attribution.
  A non-conforming Type 17 shorter than `20h` bytes with Size `7FFFh`
  renders as `32767 MiB` (or `32767 MB` before 3.7), which the text cannot
  tell apart from a real 32,767 MiB size (S14, lead-only). This revision
  counts it as a known nonzero size. The SPD identity confirmation still
  has to pass.
- Non-blocking for #2701 Experimental: an unrecognized rendering fails closed as unknown.
  The Size renderings are pinned to dmidecode 3.5, 3.6 and 3.7 (S14). A
  later decoder version may change the spellings again, and the route then
  reports the temperature as unavailable until a later revision admits the
  new form. No DDR5 capture with the 3.7 rendering has been found; the
  only observed 3.7 capture (S15) is DDR4.

## Revision history

| Revision | Date | Change |
| --- | --- | --- |
| 1 | 2026-11-28 | Proposed transition to Implementation-ready for the Experimental sole-module DDR5 route keyed by inventory cardinality and SPD identity confirmation (ADR 0031 re-scope of the ODROID-H4 gates). The ODROID-H4 rev 3 route stays separate, because its binary inventory alternative and its tolerance of extra unbound clients are not admitted here. The residual false match from a non-forward producer serial form is recorded as an open question. The ODROID-H4 coverage statement requires every gate of this document, and the attribution statement notes that forward rendering alone does not exclude a hidden module with an equal serial and part. Maintainer sign-off is pending in the proposing PR. |
| 2 | 2026-11-29 | Defines which Device Locator and Bank Locator values are unreported, raised in review of the implementation PR #2842. Adds S13 (dmidecode 3.5 string rendering, lead-only) and cites SMBIOS §6.1.3, Table 4, Table 75 and Annex A §§4.8.2 and 4.8.9 in S1. New section "Locator values": after removing leading and trailing spaces, an empty value or an exact, case-sensitive `Not Specified` or `<BAD INDEX>` is unreported. An unreported Device Locator fails the detection gate. An unreported Bank Locator is omitted from the label. `Unknown`, `Not Provided`, `None` and `Bad Index` are reported values, because no source defines them as placeholders and the decoder never prints them for a locator. A Type 17 part of `<BAD INDEX>` fails the confirmation without comparison, even against an SPD part with the same text. The locator rules are scoped to this route; the ODROID-H4 and Protectli VP2430 routes keep their own. The label form is Device Locator, ` / `, Bank Locator. Adds the matching fixture rows and a non-blocking open question on firmware placeholder words. Maintainer sign-off is pending in the proposing PR. |
| 3 | 2026-12-11 | Defines which Type 17 `Size` renderings count as empty, sized or unknown, raised in [#3034](https://github.com/shm11c3/HardwareVisualizer/issues/3034). Adds S14 (dmidecode 3.5, 3.6 and 3.7 Size rendering, lead-only) and S15 (observed dmidecode 3.7 capture), and cites SMBIOS bit 15 granularity, Extended Size and §7.18.5 in S1. New section "Size values": `No Module Installed` is empty. A positive integer without leading zero, one space and one of `kB`, `MB`, `GB`, `TB`, `KiB`, `MiB`, `GiB` or `TiB` is a known nonzero size, matched with exact case and 1024-based in both spellings. `Unknown`, any `0` size, a missing line and every other value are unknown and fail the detection gate. The binary spellings first appear in dmidecode 3.7, not 3.6; both sets are accepted on every version. Only the line named exactly `Size` counts. The inventory gate now reads "exactly one sized Type 17 and every other empty". Adds the matching fixture rows, including a 3.7 `8 GiB` record, and two non-blocking open questions on the short-record `7FFFh` rendering and future decoder spellings. Maintainer sign-off is pending in the proposing PR. |
