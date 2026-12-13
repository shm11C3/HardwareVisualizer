# Spec: ODROID-H4 DDR5 DIMM temperature through Linux spd5118

| Field | Value |
| --- | --- |
| Revision | 5 |
| Status | Implementation-ready (rev 5) |
| Scope | Experimental read-only temperature for Samsung M425R1GB4BB0-CWMOD on the single-slot HARDKERNEL ODROID-H4 memory profile with Dasharo UEFI v0.9.1 and an already bound Linux SPD5118 hub on Intel SMBus. |
| Issue phase | [#2526](https://github.com/shm11C3/HardwareVisualizer/issues/2526) |

## Sources

| ID | Source | Notes |
| --- | --- | --- |
| S1 | Hardkernel [ODROID-H4 hardware specification](https://www.hardkernel.com/blog-2/odroid-h4-series/) and Dasharo [H4 hardware validation matrix](https://docs.dasharo.com/variants/hardkernel_odroid_h4/hardware-matrix/) | Primary for the single DDR5 SO-DIMM socket and the exact Samsung M425R1GB4BB0-CWMOD validated in the H4+ configuration. No temperature claim is supplied by the matrix. |
| S2 | MSI [Cubi service guide v1.0](https://storage-asset.msi.com/global/pdf/Cubi_B0B1v1.0_ServiceGuide_0411-2.pdf#page=51), p. 51, System Info screenshot | The Memory 1 entry identifies Samsung M425R1GB4BB0-CWMOD as an 8 GB DDR5-5600 module. S1 identifies the ODROID test configuration. |
| S3 | Dasharo [ODROID-H4 UEFI v0.9.1 release](https://docs.dasharo.com/variants/hardkernel_odroid_h4/releases/#v091-2025-09-03), September 3, 2025, coreboot `7d10ea62`, [build config](https://github.com/Dasharo/coreboot/blob/7d10ea62/configs/config.hardkernel_odroid_h4), [board Kconfig](https://github.com/Dasharo/coreboot/blob/7d10ea62/src/mainboard/hardkernel/odroid-h4/Kconfig), [memory configuration](https://github.com/Dasharo/coreboot/blob/7d10ea62/src/mainboard/hardkernel/odroid-h4/romstage_fsp_params.c), and [SMBus SPD read](https://github.com/Dasharo/coreboot/blob/7d10ea62/src/soc/intel/common/block/smbus/smbuslib.c) | **lead-only (copyleft)** for exact board strings, socket address and the 1024-byte boot-time DDR5 SPD read. This is the firmware's own source. |
| S4 | Dasharo coreboot at `7d10ea62`, [UEFI BIOS version string](https://github.com/Dasharo/coreboot/blob/7d10ea62/src/vendorcode/dasharo/smbios.c), [Intel DIMM information](https://github.com/Dasharo/coreboot/blob/7d10ea62/src/soc/intel/alderlake/romstage/romstage.c), [saved serial field](https://github.com/Dasharo/coreboot/blob/7d10ea62/src/soc/intel/common/smbios.h), and [Type 17 output](https://github.com/Dasharo/coreboot/blob/7d10ea62/src/lib/smbios.c) | **lead-only (copyleft)** for deriving Type 17 from the FSP's SPD information, exact serial formatting and part string. Only information describing the single populated slot is used. |
| S5 | JEDEC *DDR5 DIMM Label*, JESD401-5D, [public-use document mirror](https://studylib.net/doc/28582427/jesd401-5d), serial and part fields, and DMTF [SMBIOS DSP0134 3.9.0](https://www.dmtf.org/sites/default/files/standards/documents/DSP0134_3.9.0.pdf), §§5.2, 6.1, 7.17–7.18 and 7.49, Tables 71, 75 and 141, with Table 75 Size (p. 100) and Extended Size (p. 102) and §7.18.5 (p. 106) | Primary for SPD field offsets, SMBIOS table and end marker structure, Type 16/17 array and device identity fields, and the Type 17 Size and Extended Size fields: `0000h` no device installed, `FFFFh` unknown, `7FFFh` deferring to Extended Size in MiB, bit 15 selecting KiB or MiB. |
| S6 | Linux [SPD5118 hwmon ABI](https://docs.kernel.org/hwmon/spd5118.html) and [generic hwmon ABI, v6.18](https://www.kernel.org/doc/html/v6.18/hwmon/sysfs-interface.html) | Primary for public read-only temperature and EEPROM attributes, temperature enable attribute semantics and units. |
| S7 | Linux [SPD5118 driver, v6.18](https://github.com/torvalds/linux/blob/v6.18/drivers/hwmon/spd5118.c), November 30, 2025, Git blob `5da44571b6a0ce43b621faba9e67d81491ff0b28`, [Intel I801 driver at the same tag](https://github.com/torvalds/linux/blob/v6.18/drivers/i2c/busses/i2c-i801.c), [DMI-based instantiation](https://github.com/torvalds/linux/blob/v6.18/drivers/i2c/i2c-smbus.c) and [driver configuration](https://github.com/torvalds/linux/blob/v6.18/drivers/hwmon/Kconfig) | **lead-only (copyleft)** for binding capabilities, the thermal-enable attribute, quarter-degree scaling, locking, EEPROM size and normal kernel enumeration limits. |
| S8 | [ODROID-H4 base model PCI inventory](https://forum.level1techs.com/t/mini-pc-home-server/218042/18), October 14, 2024, and Dasharo [board device tree](https://github.com/Dasharo/coreboot/blob/7d10ea62/src/mainboard/hardkernel/odroid-h4/devicetree.cb) | Independent first-hand observation of the onboard PCI SMBus controller at `00:1f.4`, PCI `8086:54A3`. The device tree is **lead-only (copyleft)** for the enabled controller. |
| S9 | Linux [regmap, v6.18](https://github.com/torvalds/linux/blob/v6.18/drivers/base/regmap/regmap.c), paged ranges and locked reads | **lead-only (copyleft)** for serialized page selection and read, and the lack of post-read page restoration. |
| S10 | Linux v6.18 [I²C bus](https://github.com/torvalds/linux/blob/v6.18/drivers/i2c/i2c-core-base.c#L699-L705), [adapter registration](https://github.com/torvalds/linux/blob/v6.18/drivers/i2c/i2c-core-base.c#L1557-L1565), [client registration](https://github.com/torvalds/linux/blob/v6.18/drivers/i2c/i2c-core-base.c#L999-L1004), [device core subsystem link](https://github.com/torvalds/linux/blob/v6.18/drivers/base/bus.c#L493-L510), [character-device class](https://github.com/torvalds/linux/blob/v6.18/drivers/i2c/i2c-dev.c#L611-L614), and [I²C sysfs documentation](https://github.com/torvalds/linux/blob/v6.18/Documentation/i2c/i2c-sysfs.rst#L35-L43) | **lead-only (copyleft)** for the canonical subsystem targets and the distinct character-device class. The public sysfs documentation identifies the adapter and client entries in the I²C bus namespace. |
| S11 | dmidecode 3.5 [manual](https://github.com/mirror/dmidecode/blob/dmidecode-3-5/man/dmidecode.8), OPTIONS and DMI TYPES | Public command interface for repeated `--type` options and the `memory` selection of Types 5, 6, 16 and 17. |
| S12 | dmidecode 3.5, upstream `dmidecode-3-5` tag, [record traversal and diagnostics](https://github.com/mirror/dmidecode/blob/dmidecode-3-5/dmidecode.c#L5525-L5622), [SMBIOS 3 traversal](https://github.com/mirror/dmidecode/blob/dmidecode-3-5/dmidecode.c#L5731-L5776), [Type 127 rendering](https://github.com/mirror/dmidecode/blob/dmidecode-3-5/dmidecode.c#L5338-L5340), [record headers and diagnostic rendering](https://github.com/mirror/dmidecode/blob/dmidecode-3-5/dmioutput.c#L46-L60) and [firmware string sanitization](https://github.com/mirror/dmidecode/blob/dmidecode-3-5/dmidecode.c#L116-L149) | **lead-only (copyleft)** for the decoded end marker, diagnostics, filtered record traversal and firmware string handling. |
| S13 | dmidecode upstream Git, canonical repository `https://git.savannah.nongnu.org/git/dmidecode.git` (GitHub mirror links below). Release tags `dmidecode-3-0` (commit `decaeabf5f0c3e97c36afa8c536a44d622228baf`), `dmidecode-3-1` (`913b1f5f2faf5a52c5dc0977f058f8d2af2aec0a`), `dmidecode-3-2` (`a448baafcc273baedd51c85dbe4d865dfe1a5add`), `dmidecode-3-3` (`2ae62191236cf037f27668457de065d577cde265`), `dmidecode-3-4` (`7931f69f9367970f5920bf8239c77f6a5c1d57af`), `dmidecode-3-5` (`484f8935b0fc768841f43fa388b191196b5e12fd`, `dmidecode.c` blob `54f59c163dafb8bd0902bcaf3a1ba5f1a0efd7f1`, `dmioutput.c` blob `42f8d3218c433116b50e9856f86f8412c2dabf0e`), `dmidecode-3-6` (`51b1ecc262e4d0a45994f7a736ca1ab77b10480b`, `dmidecode.c` blob `45a6c069b58a99f2cc1d477d11f59d13e3fd5524`), `dmidecode-3-7` (`21a2ee3ff73e71875d171ed1b9b851afa27aa90b`, `dmidecode.c` blob `463f12b2748c7e37f0e4345d26e6e804b21b0a28`) and development head `8821dc27f9f9033aee7e3c8e64283946cb807b09` of 2026-12-03 (`dmidecode.c` blob `52918b4e161bba27134aa5c036c266876fa7e5e2`); `dmioutput.c` is unchanged from 3.5 through that head. At `dmidecode-3-5`: [supported SMBIOS version](https://github.com/mirror/dmidecode/blob/dmidecode-3-5/dmidecode.c#L91), [newer-version notice, table-size lines and separator](https://github.com/mirror/dmidecode/blob/dmidecode-3-5/dmidecode.c#L5626-L5652), [SMBIOS 3 version line](https://github.com/mirror/dmidecode/blob/dmidecode-3-5/dmidecode.c#L5740-L5743), [SMBIOS 2 version line and version fixups](https://github.com/mirror/dmidecode/blob/dmidecode-3-5/dmidecode.c#L5778-L5838), [legacy DMI version line](https://github.com/mirror/dmidecode/blob/dmidecode-3-5/dmidecode.c#L5870-L5878), [program version and source lines](https://github.com/mirror/dmidecode/blob/dmidecode-3-5/dmidecode.c#L6024-L6170) and [stdout comment, info and separator printers](https://github.com/mirror/dmidecode/blob/dmidecode-3-5/dmioutput.c#L26-L45). Same notice at [3.6](https://github.com/mirror/dmidecode/blob/dmidecode-3-6/dmidecode.c#L5815-L5841), [3.7](https://github.com/mirror/dmidecode/blob/dmidecode-3-7/dmidecode.c#L5917-L5943), [3.1](https://github.com/mirror/dmidecode/blob/dmidecode-3-1/dmidecode.c#L4709-L4721) and [3.0](https://github.com/mirror/dmidecode/blob/dmidecode-3-0/dmidecode.c#L4498-L4508), where 3.0 prints a two-component version. dmidecode 3.0 [supported version](https://github.com/mirror/dmidecode/blob/dmidecode-3-0/dmidecode.c#L72) and [SMBIOS 3 version without document revision](https://github.com/mirror/dmidecode/blob/dmidecode-3-0/dmidecode.c#L4589-L4602). Supported-version values: [3.2](https://github.com/mirror/dmidecode/blob/dmidecode-3-2/dmidecode.c#L86), [3.3](https://github.com/mirror/dmidecode/blob/dmidecode-3-3/dmidecode.c#L88), [3.4](https://github.com/mirror/dmidecode/blob/dmidecode-3-4/dmidecode.c#L90), [3.6](https://github.com/mirror/dmidecode/blob/dmidecode-3-6/dmidecode.c#L93), [3.7](https://github.com/mirror/dmidecode/blob/dmidecode-3-7/dmidecode.c#L92) and [head](https://github.com/mirror/dmidecode/blob/8821dc27f9f9033aee7e3c8e64283946cb807b09/dmidecode.c#L92). | **lead-only (copyleft)** for the wording, order, output stream and emission conditions of the lines the decoder prints before the first record, including the newer-SMBIOS notice. |
| S14 | dmidecode upstream Git at the S13 release commits, GitHub mirror links. `dmidecode-3-5`: [1024-based split and unit names](https://github.com/mirror/dmidecode/blob/dmidecode-3-5/dmidecode.c#L276-L317), [Type 17 Size](https://github.com/mirror/dmidecode/blob/dmidecode-3-5/dmidecode.c#L2714-L2727), [Extended Size](https://github.com/mirror/dmidecode/blob/dmidecode-3-5/dmidecode.c#L2729-L2743) and [choice between them](https://github.com/mirror/dmidecode/blob/dmidecode-3-5/dmidecode.c#L4690-L4693). `dmidecode-3-6`: [split and unit names](https://github.com/mirror/dmidecode/blob/dmidecode-3-6/dmidecode.c#L278-L319), [Type 17 Size](https://github.com/mirror/dmidecode/blob/dmidecode-3-6/dmidecode.c#L2747-L2760), [Extended Size](https://github.com/mirror/dmidecode/blob/dmidecode-3-6/dmidecode.c#L2762-L2776) and [choice](https://github.com/mirror/dmidecode/blob/dmidecode-3-6/dmidecode.c#L4870-L4873). `dmidecode-3-7` at commit `21a2ee3f` (the mirror carries the commit but not the tag name): [split and unit names](https://github.com/mirror/dmidecode/blob/21a2ee3ff73e71875d171ed1b9b851afa27aa90b/dmidecode.c#L277-L319), [Type 17 Size](https://github.com/mirror/dmidecode/blob/21a2ee3ff73e71875d171ed1b9b851afa27aa90b/dmidecode.c#L2833-L2846), [Extended Size](https://github.com/mirror/dmidecode/blob/21a2ee3ff73e71875d171ed1b9b851afa27aa90b/dmidecode.c#L2848-L2862) and [choice](https://github.com/mirror/dmidecode/blob/21a2ee3ff73e71875d171ed1b9b851afa27aa90b/dmidecode.c#L4975-L4978). The [binary unit prefix change](https://github.com/mirror/dmidecode/commit/c3baa372f5a4e4be81a767862dd17f3c60f50836) (commit `c3baa372`, first in `dmidecode-3-7`) and the [3.7 NEWS entry](https://github.com/mirror/dmidecode/blob/21a2ee3ff73e71875d171ed1b9b851afa27aa90b/NEWS#L2) "[COMPATIBILITY] Use binary unit prefixes". The [attribute line form](https://github.com/mirror/dmidecode/blob/dmidecode-3-5/dmioutput.c#L63-L73) is in `dmioutput.c`, unchanged through 3.7. The `dmidecode.c` and `dmioutput.c` blobs are the ones pinned in S13. The same facts are S14 of the [sole-module specification at rev 3](memory-ddr5-sole-module-spd5118.md#sources). | **lead-only (copyleft)** for how the decoder renders the Type 17 `Size` line: the empty, unknown and sized forms, the unit spellings before and from 3.7, integer values and the 1024-based unit steps. |
| S15 | Observed capture from the maintainer's machine: dmidecode 3.7 on Arch Linux, Dell Inspiron 5405 (AMD Renoir), two 8 GiB DDR4 SO-DIMMs, serial numbers zeroed. Committed in this repository by [#3033](https://github.com/shm11C3/HardwareVisualizer/pull/3033) (commit `28cc264f`) as `hardviz/core/src/infrastructure/providers/linux/testdata/dmidecode-3.7-renoir-2x8gib-ddr4.txt` | Observed rendering of a populated Type 17 under dmidecode 3.7: `Size: 8 GiB`, alongside the separate lines `Volatile Size: 8 GiB`, `Non-Volatile Size: None`, `Cache Size: None` and `Logical Size: None`. DDR4 on another board, so it shows the rendering only and is not a member of this scope. |

## Detection and scoped enablement

| Scope | Status | Default enablement |
| --- | --- | --- |
| DMI board `HARDKERNEL` / `ODROID-H4`, `Dasharo (coreboot+UEFI) v0.9.1`, Samsung `M425R1GB4BB0-CWMOD`, single populated DDR5 SO-DIMM, `spd5118` at `0x52` under `8086:54A3` | S1/S2 pin the DIMM and single-slot platform. Lead-only S3/S4 pin the exact firmware and identity encoding. S5/S6 provide the identity field and telemetry ABI. Lead-only S7/S9 pin the enabled sensor and page-select read details. Lead-only S10 pins the kernel-owned I²C subsystem links. S8 corroborates the PCI identity, with its device tree providing a lead-only binding fact. S5/S11 and lead-only S12/S13 pin the inventory completion requirements, including decoded Type 127, diagnostic handling and the accepted preamble lines. S5 and lead-only S14 define the Type 17 `Size` classes, with the 3.7 rendering observed in S15. A one-to-one runtime match and successful temperature are required. | Experimental for the exact already bound endpoint with a unique live identity match. |
| DDR4 `jc42`, other modules, firmware, controllers and Windows routes | Separate scopes in [#2526](https://github.com/shm11C3/HardwareVisualizer/issues/2526). | Unsupported by this revision. |

- Require the exact DMI vendor, board and UEFI version strings in the
  table. The public hardware matrix shows an H4+ system. This scope
  identifies the one-slot memory implementation in the published
  firmware through its DMI strings and fixed memory bus. It does not
  attribute a separately marketed SATA or CPU variant.
- Require one canonical hwmon node named `spd5118` with device and
  `driver` links to the same bound I²C client and the Linux I²C
  `spd5118` driver. Its client address must be `0x52` on the
  non-multiplexed adapter under PCI `0000:00:1f.4` with
  `vendor=0x8086`, `device=0x54a3`, and a binding to
  `/sys/bus/pci/drivers/i801_smbus`. Verify that the kernel-owned
  `subsystem` symlinks of both the native I²C adapter `i2c-N` and its
  SPD client `N-0052` resolve to `/sys/bus/i2c` (S10, lead-only).
  Reject class targets such as `/sys/class/i2c-adapter` and
  `/sys/class/i2c-dev`. The latter is the separate character-device
  class (S10, lead-only). Require the canonical parent of `eeprom` and
  the canonical target of the `hwmonN/device` symlink to be the same
  I²C client. Bus and hwmon enumeration indices are transient.
  A missing, changed, duplicate or ambiguous binding is unavailable.
- Require a complete inventory under the collection rules below. The
  reported Type 16 physical memory arrays must have unique handles. Each
  Type 17 used to corroborate an array must name that array's handle.
  Match the declared device count to the number of complete associated
  records, including known empty slots (S5, S12). Reject unresolved or
  ambiguous array associations and duplicate device handles. Require
  exactly one populated Type 17 memory record with a usable device locator,
  8 GiB DDR5 SO-DIMM and the exact part number (S1, S2). Empty records
  participate in array counts only. Whether a record is complete, a known
  empty slot or populated, and whether its size is 8 GiB, is read from its
  `Size` line as defined in [Size values](#size-values). Keep the locator
  and its Type 17 handle scoped to this boot. Keep serials out of the UI and transient sysfs
  enumeration out of device identity.

## Identity and temperature facts

| Item | Interpretation | Source |
| --- | --- | --- |
| SPD serial at offsets 517–520, zero-based | Four bytes in increasing address order. Dasharo's Type 17 presents those four SPD-derived bytes as eight lowercase hexadecimal characters, preserving leading zeros and order. | S4 (lead-only), S5 |
| SPD part at offsets 521–550, zero-based | ASCII part field. Strip trailing ASCII space padding only and require exact `M425R1GB4BB0-CWMOD`. The populated Type 17 must have the same exact part. | S1, S2, S4 (lead-only), S5 |
| `temp1_enable` | Standard hwmon enable attribute, visible on the pinned driver. Read only. Value `1` is required. | S6, S7 (lead-only visibility) |
| `temp1_input` | One temperature in millidegrees Celsius. The pinned driver returns 250 m°C increments and independently checks thermal capability before registering the device. | S6, S7 (lead-only scaling and capability) |

Decode only the exact eight-character Type 17 hexadecimal format to
four bytes. Require byte-for-byte equality with SPD. Reject all zero,
all ones, blank, malformed and mismatched identities. Do not swap byte
order, match a prefix, accept an alternate product spelling, or fall
back to address or record order. A complete Type 17 inventory is necessary
to verify uniqueness. The base SPD CRC does not authenticate the
manufacturing identity fields, so it cannot replace this match.

## Inventory completion

Use the same explicit detailed inventory action with the fixed command
`pkexec dmidecode --type memory --type 127`. The `memory` selection
continues to request Types 5, 6, 16 and 17. The additional selection
requests Type 127 from the same table in the same invocation (S11).
Complete the inventory and corroborate its Type 16/17 records before any
SPD EEPROM or hwmon attribute read. These gates apply only to the optional
DIMM temperature. The ordinary inventory sources and fallbacks are the same.

- Require a successful exit, empty stderr and stdout free of decoder
  diagnostics. Before the first record header, allow only the lines in
  [Accepted preamble lines](#accepted-preamble-lines). Identify
  diagnostics by the decoder's output structure, including explicit
  truncation markers. Firmware strings in record fields are field values.
  Require complete Type 16/17 records with the array, count and device
  fields used by detection (S5, S12).
- Require exactly one complete terminal Type 127 structure. Its record
  header has the form `Handle 0xHHHH, DMI type 127, 4 bytes` with a
  four-digit hexadecimal handle, followed by the decoded `End Of Table`
  heading. Match a top-level record and its heading, with only trailing
  whitespace after the record. A header alone or a marker-like substring
  inside a field is insufficient. The pinned decoder emits the heading
  after reaching the terminated string area and replaces control bytes
  in the inventory strings with dots (S12, lead-only).
- SMBIOS 3 specifies a maximum table size and has no structure count
  in its entry point. `--type memory` by itself can return an apparently
  complete array and device report with no diagnostic after a clean
  truncation at a structure boundary. The terminal record is evidence
  that the decoder reached the declared end of this table (S5, S12).
- If the same-boot local SMBIOS entry point and binary table are already
  readable, this path may qualify the inventory by independently checking
  the entry point anchor, length, checksum, and version, then walking all
  records within bounds. For SMBIOS 2 check the announced table length and
  count. For SMBIOS 3 enforce its maximum bound. Require valid formatted
  lengths and terminated string sets, including an in-bounds terminal
  Type 127 with formatted length 4 and an empty string set. Reject any
  later structure. Binary Type 17 requires at least `0x1B` formatted bytes
  and in-bounds string indices for the locator (`0x10`), serial (`0x18`)
  and part (`0x1A`) (S5).

### Accepted preamble lines

The preamble is every stdout line before the first line that starts
with `Handle `. Compare each preamble line after removing its line
terminator (LF, or CR LF). Ignore empty and whitespace-only lines.
Every other preamble line must exactly match one of the forms below,
case-sensitively, with nothing before or after the shown text. Any
other preamble line is a decoder diagnostic and fails the gate.

In the forms, `<V>` is one or more runs of ASCII decimal digits joined
by single `.` characters, such as `3.5`, `3.5.0` or `3.10.0`. `<N>`
is one run of ASCII decimal digits. `<H>` is one or more ASCII
hexadecimal digits. A space in a form is one ASCII space.

| Form | When the decoder prints it on stdout (S13, lead-only) |
| --- | --- |
| `# dmidecode <V>` | First line of every non-quiet run. `<V>` is the decoder's own release version. |
| `Getting SMBIOS data from sysfs.` | The kernel's SMBIOS entry point file was readable. |
| `Scanning /dev/mem for entry point.` | On x86 only, when sysfs yielded no table and EFI advertises no entry point, with the default memory device. |
| `SMBIOS <V> present.` | A valid SMBIOS entry point was found. Three components for the SMBIOS 3 64-bit entry point, two for the 32-bit entry point. |
| `Legacy DMI <V> present.` | A valid legacy DMI entry point was found. |
| `<N> structures occupying <N> bytes.` | Only when no type is selected and the entry point announces a structure count. The fixed command selects types, so it does not occur there. |
| `Table at 0x<H>.` | Only when no type is selected. The fixed command does not produce it. |
| Newer-SMBIOS notice, the pair defined below | The entry point version is newer than the decoder build supports. |

The newer-SMBIOS notice is exactly two consecutive lines, in this
order:

1. `# SMBIOS implementations newer than version <V> are not`
2. `# fully supported by this version of dmidecode.`

Accept the first line only when the next line is the second line,
with no line between them, not even an empty one. Accept the second
line only directly after the first. Either line alone, or the two in
reverse order, fails the gate. Do not compare `<V>` in the notice
with any other line. It is the newest SMBIOS version the decoder
build fully supports, not the firmware's version.

The decoder prints this pair on stdout, through the same comment
printer as the `# dmidecode <V>` line, never on stderr. It prints the
pair in non-quiet runs, whether or not types are selected, when the
version taken from the entry point is greater than the newest version
it supports. In dmidecode 3.1 and later, the compared version for an
SMBIOS 3 64-bit entry point is major, minor and document revision. For
an SMBIOS 2 32-bit entry point and a legacy DMI entry point it is major
and minor, with document revision 0. dmidecode 3.0 compares major and
minor only, for every entry point type, against its supported `3.0`.
It ignores the SMBIOS 3 document revision, so an SMBIOS 3.0.x table
prints no notice under 3.0, and an SMBIOS 3.1 or later table does. The
pair follows the `SMBIOS <V> present.` or
`Legacy DMI <V> present.` line and precedes the empty separator line
before the first record. It changes neither the table traversal, the
SMBIOS 3 stop at Type 127, nor the exit status. All gates in this
section still apply. (S13, lead-only)

The newest supported version that each release prints in the notice
is informative for fixtures only:

| dmidecode | Printed `<V>` |
| --- | --- |
| 3.0 | `3.0` |
| 3.1 | `3.1.1` |
| 3.2 | `3.2.0` |
| 3.3 | `3.3.0` |
| 3.4 and 3.5 | `3.5.0` |
| 3.6 | `3.7.0` |
| 3.7 | `3.9.0` |
| development head `8821dc27` | `3.10.0` |

For example, dmidecode 3.5 reading an SMBIOS 3.6.0 table prints the
pair with `3.5.0`. The same decoder reading an SMBIOS 3.5.0 table
prints no notice. (S13, lead-only)

## Size values

This section defines the Type 17 `Size` line that the inventory rule in
[Detection and scoped enablement](#detection-and-scoped-enablement) reads:
"Match the declared device count to the number of complete associated
records, including known empty slots", "exactly one populated Type 17" and
"8 GiB". The rules read the decoder text of the fixed command. The binary
alternative in [Inventory completion](#inventory-completion) reads the Size
and Extended Size fields as S5 defines them and is unchanged by this
revision.

| Item | Fact | Source |
| --- | --- | --- |
| Size field | `0000h` means no memory device is installed in the socket. `FFFFh` means unknown. `7FFFh` defers to Extended Size. Otherwise bit 15 selects the unit of bits 14:0: 0 for MiB, 1 for KiB. Extended Size, present from SMBIOS 2.7, holds the size in MiB in bits 30:0. | S5 Table 75 pp. 100 and 102, §7.18.5 p. 106 |
| Size line | For a Type 17 of at least `15h` bytes the decoder prints exactly one line named `Size`: a tab, the field name, a colon, one space, the value and a newline. It renders Extended Size on that line when the record is at least `20h` bytes long and Size is `7FFFh`, and renders the Size field otherwise. For a shorter record it prints no `Size` line. Lines named `Volatile Size`, `Non-Volatile Size`, `Cache Size` and `Logical Size` are separate fields. | S14 (lead-only), S15 |
| Size `0000h` | Rendered `No Module Installed`. | S14 (lead-only) |
| Size `FFFFh` | Rendered `Unknown`. | S14 (lead-only) |
| Other Size values | The size in KiB, from bit 15 and bits 14:0, is split into 1024-based steps. The decoder prints one unsigned decimal integer, one space and one unit: the largest unit that holds a nonzero part, or the next smaller unit when that smaller part is also nonzero. Example: 1536 MiB prints as `1536 MiB`, 1024 MiB as `1 GiB`, and 8192 MiB as `8 GiB`. Values are integers with no sign, no leading zero and no decimal point. Reachable units are KiB, MiB and GiB. A size of 0 KiB (Size `8000h`) prints as `0` with the KiB unit. | S14 (lead-only) |
| Extended Size | Bits 30:0 are taken in MiB and bit 31 is ignored. The decoder prints the value in MiB when it is not a whole number of GiB, in GiB when it is a whole number of GiB but not of TiB, and in TiB otherwise. A value of 0 prints as `0` with the TiB unit. Reachable units are MiB, GiB and TiB. The largest printed integer is 2,147,483,647. | S14 (lead-only) |
| Unit spellings | Up to and including `dmidecode-3-6` the units print as `kB`, `MB`, `GB` and `TB`. From `dmidecode-3-7` (commit `c3baa372`) they print as `KiB`, `MiB`, `GiB` and `TiB`. Only the spelling changed. Both spellings name the same 1024-based steps, so `8 GB` from 3.6 and `8 GiB` from 3.7 both mean 8 × 1024³ bytes. | S14 (lead-only), S15 for `8 GiB` |

Classification. Take the value as the text after the `Size` line's first
colon and its one following space, up to the end of the line. Compare it
byte for byte, with exact case and without trimming. Only the line whose
field name is exactly `Size` counts.

| Class | Value | Meaning |
| --- | --- | --- |
| Empty | Exactly `No Module Installed`. | A known empty slot. The record is complete and counts toward its array. It is not populated. |
| Known nonzero size | One or more ASCII digits with a first digit other than `0`, a value from 1 to 2,147,483,647, one space, then exactly one of `kB`, `MB`, `GB`, `TB`, `KiB`, `MiB`, `GiB`, `TiB`, and nothing else. | Populated. The record is complete as to size. The size is the integer times 1024¹, 1024², 1024³ or 1024⁴ bytes for the four units in each set, in that order. |
| Unknown | `Unknown`; any `0` size such as `0 kB`, `0 KiB`, `0 TB` or `0 TiB`; a missing `Size` line; every other value, including other case (`8 gib`, `8 GIB`, `8 Gb`), decimals (`8.0 GiB`), a missing or doubled space, leading zeros or a sign, `bytes` or a unit above TiB, and leading or trailing spaces. | The record is not complete. The declared device count then has no matching complete record, so the inventory fails and the temperature is withheld, whether or not this record is the populated one. |

The 8 GiB requirement holds when the populated record's known nonzero size
equals 8 × 1024³ bytes. The decoder renders that size as `8 GB` through
`dmidecode-3-6` and as `8 GiB` from `dmidecode-3-7` (S14, lead-only; S15
for `8 GiB`). A known nonzero size of any other value is outside this
scope. Both unit sets are accepted on every decoder version. The route never
infers the spelling from the `# dmidecode <V>` preamble line, and a
distribution build may carry either spelling. The size takes part only in
the completeness, population and 8 GiB checks. It is not an attribution
input and does not appear in the label.

## Collection and safety

1. Scope DIMM telemetry to the existing request. Qualify identity in
   memory from one complete inventory source as defined above. The
   persisted aggregate `MemoryInfo` cache has no per-DIMM identity
   fields. Leave temperature unavailable when inventory completion
   or identity cannot be established. Use no second privileged action
   or background prompt. Keep serials ephemeral.
2. After exact board, bound endpoint and inventory checks, read exactly 34 bytes
   starting at offset 517 through the existing I²C client's read-only
   `eeprom` binary attribute. The pinned driver registers a 1024-byte
   read-only NVMEM and serializes its EEPROM reads with a device mutex.
   The exact I801 adapter exposes SMBus operations without native I²C
   transfers. The pinned driver can bind this adapter in legacy 8-bit
   mode. The 34-byte slice stays on 128-byte page 4, at in-page offsets
   5–38. Regmap serializes each page selection and data read under the
   same device lock used for temperature transfers. It may update the
   volatile page selector in MR11 bits 2:0 while preserving the other
   bits. The read callback attempts no restoration of the prior page on
   success or error. A later actual temperature transfer selects page 0
   before reading. These are kernel-owned read protocol operations. The lock
   does not establish arbitration with firmware or independent raw bus
   clients (S7, S9).
3. The application never opens raw SMBus devices, loads or binds a
   driver, changes addressing mode, selects a page itself, enables a
   sensor, writes EEPROM/PMIC data, or requests firmware changes.
   Preserve a verified identity match only while the same boot
   inventory and driver binding remain valid.
4. Read `temp1_enable` and `temp1_input` through the same bound node.
   Require the enabled state and a complete, valid signed decimal
   temperature greater than 0 and at most 125,000 m°C in steps of
   250 m°C. The positive window is a project gate. Convert m°C to °C.
   Read errors and removed devices yield an unavailable reading. Do
   not access alarm attributes, whose reads can clear state (S6).
5. Keep memory inventory and utilization independent from the
   optional temperature. Keep serial and part comparison local and
   ephemeral. No new persisted setting, history or outbound data.

On a kernel with standard x86 DMI registration, I801
scans too few addresses to find a single DIMM at `0x52`. Upstream's
optional driver autodetection can independently bind existing
supported devices. This feature accepts only an endpoint already
bound by the OS and leaves a non-bound configuration unavailable.
Upstream disables optional driver autodetection by default on x86
with DMI support.
It does not change OS probing or override SPD-write protection. (S7)

## Synthetic fixture acceptance

| Case | Required result |
| --- | --- |
| Exact DMI profile and PCI ancestry, complete inventory with one Type 16 physical memory array and its single populated Type 17 row, SPD serial bytes `01 23 45 67`, Type 17 `01234567`, exact part, `temp1_enable=1` and `temp1_input=40250` | One temperature at 40.25 °C attributed to the Type 17 locator. |
| Part mismatch, unknown firmware, wrong controller, wrong client address, wrong binding, or a name-only hwmon match | No unsupported read. Leave inventory available. |
| Either native I²C node has a missing, broken or wrong-subsystem link, including a class target such as `/sys/class/i2c-adapter` or `/sys/class/i2c-dev` | No EEPROM or temperature read. Leave inventory available. |
| Second populated Type 17 row, duplicate match, malformed binary table, incomplete inventory text, empty locator, reversed, absent or invalid serial, or a partial EEPROM read | No attributed reading. Do not substitute address or order. |
| SMBIOS 3 text shows one complete-looking Type 16/17 pair, then ends at a structure boundary with success and no diagnostics but lacks Type 127 | Withhold the temperature and preserve ordinary inventory and utilization. |
| Complete decoded Type 127 with a four-byte header and matching arrays, with ordinary informational stdout | The text completion gate passes. Other profile and identity gates still apply. |
| Same complete output from dmidecode 3.5 on an SMBIOS 3.6.0 table: `# dmidecode 3.5`, `Getting SMBIOS data from sysfs.`, `SMBIOS 3.6.0 present.`, `# SMBIOS implementations newer than version 3.5.0 are not`, `# fully supported by this version of dmidecode.`, an empty line, then the records. The same with CR LF line ends, and with notice versions `3.0`, `3.9.0` and `3.10.0` | The text completion gate passes. Other profile and identity gates still apply. |
| Preamble with only the first notice line, only the second, the two in reverse order, an empty line between them, a non-numeric or empty notice version such as `3.x.0` or `3..0`, a leading or trailing space, different case, or any other unlisted line such as `Failed to get SMBIOS data from sysfs.` | Withhold the temperature and preserve ordinary inventory and utilization. |
| Type 127 header alone, decoded Type 127 with a length other than 4, duplicate marker, marker-like text within a field, later structure, unsuccessful exit or stderr or stdout diagnostic | Withhold the temperature and preserve ordinary inventory and utilization. |
| Complete second array contains a second populated Type 17, or any array has an unresolved handle or disagrees with its declared device count | Withhold the temperature even with a terminal Type 127. |
| Binary table with invalid entry point, missing Type 127, unterminated Type 127 or a later structure | Withhold the temperature even if the expected Type 16/17 pair is present. |
| Missing or disabled sensor, inaccessible sysfs, aggregate-only or missing DMI inventory, transient bus or binding failure | Unavailable without fallback probing, bus writes or background elevation. |
| `temp1_input` 0, 250, 125000, 125250 or 40251 m°C | Accept only 250 and 125000 m°C in this set. Keep unavailable values distinct from measured zero. |
| As the first row, the populated record's `Size` is `8 GB` (dmidecode through 3.6) or `8 GiB` (dmidecode 3.7 and later), with a `Volatile Size: 8 GiB` line in the same record | One temperature at 40.25 °C attributed to the Type 17 locator. |
| As the first row, the populated record's `Size` is `8192 MB` or `8192 MiB` | One temperature at 40.25 °C. Both equal 8 × 1024³ bytes, although the decoder prints that size as `8 GB` or `8 GiB`. |
| As the first row, the populated record's `Size` is a known nonzero size other than 8 GiB, such as `16 GB`, `16 GiB`, `4 GiB`, `8191 MiB` or `32767 MiB` | No unsupported read. Leave inventory available. |
| As the first row, the populated record's `Size` is `Unknown`, `0 KiB`, `0 kB`, `0 TiB`, `0 TB`, `8 gib`, `8 GIB`, `8 Gb`, `8.0 GiB`, `8GiB`, `8␠␠GiB`, `08 GiB`, `+8 GiB`, `8 GiB␠`, `␠8 GiB`, `8 PiB`, `8 bytes`, `2147483648 MiB` or empty, where `␠` is one space byte, or the record has no `Size` line | Withhold the temperature and preserve ordinary inventory and utilization. |
| As the first row, but the array declares two devices and has a second Type 17 with `Size: No Module Installed`; the populated record has `Size: 8 GiB` | One temperature at 40.25 °C attributed to the populated record's locator. |
| As the previous row, the second Type 17 has `Size: Unknown` | Withhold the temperature and preserve ordinary inventory and utilization. |
| One array with one Type 17 whose `Size` is `No Module Installed` and whose `Volatile Size` is `8 GiB` | Withhold the temperature. Only the `Size` line counts, so no record is populated. |
| Changed driver, I²C node re-created, or hwmon node renumbered | Requalify the endpoint and join before using a new binding. Do not equate an enumeration index with a physical slot. |

The clean-prefix case and explicit end-marker output were reproduced
with dmidecode 3.3 in unprivileged WSL using synthetic SMBIOS 3 images.
Both complete and clean-truncated images produced the same memory
records with a successful exit and empty stderr under the memory filter.
With Type 127 selected, the complete input also produced the decoded
end marker. A truncated marker produced a header without the heading,
and a malformed length-5 marker could produce the heading. These are
synthetic command-output observations.

## Open questions

- Non-blocking for the Experimental scope: only a unique live match and a usable enabled temperature can produce a reading.
  A published combined SPD, Type 17 and temperature trace is still
  needed to claim independently verified operation. Availability
  depends on the OS already binding the hub.
- Non-blocking for the Experimental scope: the decoder's other source lines, `Failed to get SMBIOS data from sysfs.` and `Found SMBIOS entry point in EFI, reading table from /dev/mem.`, are on stdout but are not accepted preamble lines, so those runs fail closed. Accepting them needs a decision on whether a non-sysfs source qualifies the inventory (S13, lead-only).
- Non-blocking for the Experimental scope: on some SMBIOS 2 tables the decoder corrects the announced version and reports the correction on stderr, and the empty-stderr gate then withholds the temperature. The routes that adopt this contract read SMBIOS 3 DDR5 platforms (S13, lead-only).
- Non-blocking for the Experimental scope: an 8 GiB module is stored in the Size field and never needs Extended Size, and a mis-sized record falls outside the scope.
  A non-conforming Type 17 shorter than `20h` bytes with Size `7FFFh`
  renders as `32767 MiB` (or `32767 MB` before 3.7), which the text cannot
  tell apart from a real 32,767 MiB size (S14, lead-only). This revision
  counts it as a known nonzero size, which is not 8 GiB.
- Non-blocking for the Experimental scope: an unrecognized rendering fails closed as unknown.
  The Size renderings are pinned to dmidecode 3.5, 3.6 and 3.7 (S14). A
  later decoder version may change the spellings again, and the route then
  withholds the temperature until a later revision admits the new form. No
  DDR5 or ODROID-H4 capture with the 3.7 rendering has been found; the only
  observed 3.7 capture (S15) is DDR4 on another board.

## Revision history

| Revision | Date | Change |
| --- | --- | --- |
| 1 | 2026-11-08 | Propose Implementation-ready status for the exact Experimental Linux DIMM scope with a fail-closed runtime identity gate. |
| 2 | 2026-11-08 | Pin the existing kernel-owned I²C subsystem identity check to Linux v6.18 and add wrong-subsystem fixture cases for the exact Experimental scope. |
| 3 | 2026-11-09 | Require the decoded terminal SMBIOS marker for DIMM attribution and preserve the existing explicit memory inventory action. |
| 4 | 2026-12-11 | Replace "ordinary version and source notices" with a closed list of accepted preamble lines, raised in [#3029](https://github.com/shm11c3/HardwareVisualizer/issues/3029). Adds S13 (dmidecode 3.0 to development head `8821dc27`, lead-only). The list keeps the program version, sysfs source, memory scan source, SMBIOS and legacy DMI version, structure count and table address lines, and adds the newer-SMBIOS notice: `# SMBIOS implementations newer than version <V> are not` directly followed by `# fully supported by this version of dmidecode.`, printed on stdout when the entry point version is newer than the decoder supports. dmidecode 3.0 compares major and minor only; 3.1 and later include the SMBIOS 3 document revision. Either notice line alone fails the gate. Adds the matching fixture rows and two non-blocking open questions on unaccepted stdout source lines and stderr version corrections. Maintainer sign-off is pending in the proposing PR. |
| 5 | 2026-12-13 | Defines the Type 17 `Size` renderings that the inventory rule reads, raised in [#3034](https://github.com/shm11C3/HardwareVisualizer/issues/3034). Adds S14 (dmidecode 3.5, 3.6 and 3.7 Size rendering, lead-only) and S15 (observed dmidecode 3.7 capture), and cites the SMBIOS Size and Extended Size fields in S5. New section "Size values": `No Module Installed` is a known empty slot. A positive integer without leading zero, one space and one of `kB`, `MB`, `GB`, `TB`, `KiB`, `MiB`, `GiB` or `TiB` is a known nonzero size and makes the record populated, matched with exact case and 1024-based in both spellings. `Unknown`, any `0` size, a missing line and every other value leave the record incomplete, so the declared count fails and the temperature is withheld. The 8 GiB requirement compares the size in bytes, so `8 GB` (through dmidecode 3.6) and `8 GiB` (from 3.7) both pass. Only the line named exactly `Size` counts. The binary alternative is unchanged. Adds the matching fixture rows, including a 3.7 `8 GiB` record, and two non-blocking open questions on the short-record `7FFFh` rendering and future decoder spellings. Maintainer sign-off is pending in the proposing PR. |
