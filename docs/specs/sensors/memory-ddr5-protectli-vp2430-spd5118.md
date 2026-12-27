# Spec: Protectli VP2430 DDR5 DIMM1 temperature through Linux spd5118

| Field | Value |
| --- | --- |
| Revision | 3 |
| Status | Implementation-ready (rev 3) |
| Scope | Experimental read-only temperature for the single physical DIMM1 socket on Protectli VP2430 through an already-bound Linux SPD5118 endpoint and complete one-slot inventory. |
| Issue phase | [#2526](https://github.com/shm11C3/HardwareVisualizer/issues/2526) |

## Sources

| ID | Source | Notes |
| --- | --- | --- |
| S1 | Protectli [VP2430 datasheet, 2026-02-27](https://protectli.com/wp-content/uploads/2026/03/VP2430-Datasheet-20260227.pdf#page=13), board item 15 and item 19 on the next page, and [PCI inventory](https://kb.protectli.com/kb/vp2430-hardware-overview/) | OEM identifies the single DDR5 SO-DIMM connector as DIMM1, the auxiliary header as Serial IO I²C0 by its signal names, and SMBus PCI function `00:1f.4` as `8086:54a3`. |
| S2 | Dasharo [VP2430 production release v0.9.0, 2025-05-13](https://docs.dasharo.com/variants/protectli_vp2430/releases/#v090-2025-05-13), source tag `protectli_vp2430_v0.9.0` at `feb2693fea5041d5038c4474b4b601e3e2c77b78`, [build configuration](https://github.com/Dasharo/coreboot/blob/feb2693fea5041d5038c4474b4b601e3e2c77b78/configs/config.protectli_vp2430#L1-L29), [board DMI defaults](https://github.com/Dasharo/coreboot/blob/feb2693fea5041d5038c4474b4b601e3e2c77b78/src/mainboard/protectli/vault_adl_n/Kconfig#L23-L32) and [UEFI version formatting](https://github.com/Dasharo/coreboot/blob/feb2693fea5041d5038c4474b4b601e3e2c77b78/src/vendorcode/dasharo/smbios.c#L15-L20) | Release lists the production image separately from its development-signed image and pins Intel FSP 0C.02.89.30-v0.1. The source facts are **lead-only (copyleft)**. |
| S3 | Same firmware commit, [VP2430 slot SPD configuration](https://github.com/Dasharo/coreboot/blob/feb2693fea5041d5038c4474b4b601e3e2c77b78/src/mainboard/protectli/vault_adl_n/romstage_fsp_params.c#L16-L30), [Alder Lake physical-channel mapping](https://github.com/Dasharo/coreboot/blob/feb2693fea5041d5038c4474b4b601e3e2c77b78/src/soc/intel/alderlake/meminit.c#L62-L67), [SPD address handoff](https://github.com/Dasharo/coreboot/blob/feb2693fea5041d5038c4474b4b601e3e2c77b78/src/soc/intel/alderlake/meminit.c#L218-L231), [board devices](https://github.com/Dasharo/coreboot/blob/feb2693fea5041d5038c4474b4b601e3e2c77b78/src/mainboard/protectli/vault_adl_n/devicetree.cb) and [VP2430 GPIOs](https://github.com/Dasharo/coreboot/blob/feb2693fea5041d5038c4474b4b601e3e2c77b78/src/mainboard/protectli/vault_adl_n/variants/vp2430/gpio.c#L267-L271) | **lead-only (copyleft)** for channel 0/DIMM 0, the sole configured 7-bit SPD address `0x50`, the FSP handoff, and separation of the board's Serial IO I²C0 and PCH SMBus. |
| S4 | Same firmware commit, [present FSP DIMM record selection](https://github.com/Dasharo/coreboot/blob/feb2693fea5041d5038c4474b4b601e3e2c77b78/src/soc/intel/alderlake/romstage/romstage.c#L101-L150), [Type 16 and Type 17 construction](https://github.com/Dasharo/coreboot/blob/feb2693fea5041d5038c4474b4b601e3e2c77b78/src/lib/smbios.c#L697-L771), [Type 127 construction](https://github.com/Dasharo/coreboot/blob/feb2693fea5041d5038c4474b4b601e3e2c77b78/src/lib/smbios.c#L1026-L1034) and [final table emission](https://github.com/Dasharo/coreboot/blob/feb2693fea5041d5038c4474b4b601e3e2c77b78/src/lib/smbios.c#L1251-L1264) | **lead-only (copyleft)** for present DIMM data, array counts and associations, and end-of-table emission. The producer preserves saved FSP serial bytes when formatting Type 17. The physical-slot proposal does not use their order. |
| S5 | [OpenBSD 7.8 report, 2026-02-09](https://dmesgd.nycbug.org/index.cgi?do=view&id=8824) and [OpenBSD 7.7 device and PCI report](https://www.mail-archive.com/bugs@openbsd.org/msg22443.html) | Independent observations of reported system `Protectli VP2430`, firmware vendor `3mdeb`, version `Dasharo (coreboot+UEFI) v0.9.0` and firmware date `04/30/2025`. The PCI report identifies the SMBus controller. The logs report the system string rather than printing separate Type 2 fields. S2 supplies the Type 2 source values. |
| S6 | [DMTF SMBIOS DSP0134 3.9.0](https://www.dmtf.org/sites/default/files/standards/documents/DSP0134_3.9.0.pdf), §§5.2, 6.1, 7.17–7.18 and 7.49 (p. 152, Table 141), Table 75 Size (p. 100) and Extended Size (p. 102) and §7.18.5 (p. 106), and dmidecode 3.5 [manual](https://github.com/mirror/dmidecode/blob/484f8935b0fc768841f43fa388b191196b5e12fd/man/dmidecode.8), [filtered traversal and SMBIOS 3 stop](https://github.com/mirror/dmidecode/blob/484f8935b0fc768841f43fa388b191196b5e12fd/dmidecode.c#L5525-L5622), [SMBIOS 3 entry point](https://github.com/mirror/dmidecode/blob/484f8935b0fc768841f43fa388b191196b5e12fd/dmidecode.c#L5731-L5776), [record header](https://github.com/mirror/dmidecode/blob/484f8935b0fc768841f43fa388b191196b5e12fd/dmioutput.c#L47-L51) and [Type 127 heading](https://github.com/mirror/dmidecode/blob/484f8935b0fc768841f43fa388b191196b5e12fd/dmidecode.c#L5338-L5340) | Primary SMBIOS and CLI contracts, including the Type 17 Size field: `0000h` no device installed, `FFFFh` unknown, `7FFFh` deferring to Extended Size in MiB, bit 15 selecting KiB or MiB. The decoder implementation is **lead-only (copyleft)** for its terminal record rendering and traversal. The [existing ODROID-H4 rev 3 inventory contract](https://github.com/shm11C3/HardwareVisualizer/blob/6a59d721/docs/specs/sensors/memory-ddr5-odroid-h4-spd5118.md#inventory-completion) documents the same command and diagnostics. |
| S7 | Linux [SPD5118 ABI](https://docs.kernel.org/hwmon/spd5118.html), and Linux v6.18 [register and thermal callback](https://github.com/torvalds/linux/blob/v6.18/drivers/hwmon/spd5118.c#L34-L199), [paged regmap](https://github.com/torvalds/linux/blob/v6.18/drivers/hwmon/spd5118.c#L438-L483), [thermal registration](https://github.com/torvalds/linux/blob/v6.18/drivers/hwmon/spd5118.c#L526-L570), [probe](https://github.com/torvalds/linux/blob/v6.18/drivers/hwmon/spd5118.c#L630-L745) and [regmap](https://github.com/torvalds/linux/blob/v6.18/drivers/base/regmap/regmap.c) | Primary public ABI. Source **lead-only (copyleft)** for the probe checks, per-call register set, page selection and serialization. |
| S8 | Linux v6.18 [I801 driver](https://github.com/torvalds/linux/blob/v6.18/drivers/i2c/busses/i2c-i801.c), [I²C sysfs ABI](https://github.com/torvalds/linux/blob/v6.18/Documentation/i2c/i2c-sysfs.rst#L35-L43), [I²C device registration](https://github.com/torvalds/linux/blob/v6.18/drivers/i2c/i2c-core-base.c) and [hwmon registration](https://github.com/torvalds/linux/blob/v6.18/drivers/hwmon/hwmon.c#L973-L984) | Public I²C sysfs namespace and **lead-only (copyleft)** facts for the I801 adapter, native adapter/client and hwmon parent links, and driver ownership. |
| S9 | dmidecode upstream Git (`https://git.savannah.nongnu.org/git/dmidecode.git`), tag `dmidecode-3-5`, commit `484f8935b0fc768841f43fa388b191196b5e12fd`: [newer-SMBIOS notice, table-size lines and separator](https://github.com/mirror/dmidecode/blob/dmidecode-3-5/dmidecode.c#L5626-L5652), [version and source lines](https://github.com/mirror/dmidecode/blob/dmidecode-3-5/dmidecode.c#L6024-L6170) and [stdout comment and info printers](https://github.com/mirror/dmidecode/blob/dmidecode-3-5/dmioutput.c#L26-L45). The full release range, 3.0 to development head `8821dc27f9f9033aee7e3c8e64283946cb807b09`, is pinned as S13 of the [ODROID-H4 specification at rev 4](memory-ddr5-odroid-h4-spd5118.md#sources). | **lead-only (copyleft)** for the accepted preamble lines the decoder prints on stdout before the first record, including the two-line newer-SMBIOS notice and its emission conditions. |
| S10 | dmidecode upstream Git (`https://git.savannah.nongnu.org/git/dmidecode.git`), GitHub mirror links: [3.5 split and unit names](https://github.com/mirror/dmidecode/blob/dmidecode-3-5/dmidecode.c#L276-L317), [3.5 Type 17 Size and Extended Size](https://github.com/mirror/dmidecode/blob/dmidecode-3-5/dmidecode.c#L2714-L2743) and the [choice between them](https://github.com/mirror/dmidecode/blob/dmidecode-3-5/dmidecode.c#L4690-L4693), [3.6 split and unit names](https://github.com/mirror/dmidecode/blob/dmidecode-3-6/dmidecode.c#L278-L319), [3.7 split and unit names](https://github.com/mirror/dmidecode/blob/21a2ee3ff73e71875d171ed1b9b851afa27aa90b/dmidecode.c#L277-L319) at commit `21a2ee3f` (`dmidecode-3-7`), the [binary unit prefix change](https://github.com/mirror/dmidecode/commit/c3baa372f5a4e4be81a767862dd17f3c60f50836) (commit `c3baa372`, first in `dmidecode-3-7`) and the [attribute line form](https://github.com/mirror/dmidecode/blob/dmidecode-3-5/dmioutput.c#L63-L73). The full set of tag commits, blobs and line ranges for 3.5, 3.6 and 3.7 is pinned as S14 of the [ODROID-H4 specification at rev 5](memory-ddr5-odroid-h4-spd5118.md#sources). | **lead-only (copyleft)** for how the decoder renders the Type 17 `Size` line: the empty, unknown and sized forms, the unit spellings before and from 3.7, integer values and the 1024-based unit steps. |
| S11 | Observed capture from the maintainer's machine: dmidecode 3.7 on Arch Linux, Dell Inspiron 5405 (AMD Renoir), two 8 GiB DDR4 SO-DIMMs, serial numbers zeroed. Committed in this repository by [#3033](https://github.com/shm11C3/HardwareVisualizer/pull/3033) (commit `28cc264f`) as `hardviz/core/src/infrastructure/providers/linux/testdata/dmidecode-3.7-renoir-2x8gib-ddr4.txt` | Observed rendering of a populated Type 17 under dmidecode 3.7: `Size: 8 GiB`, alongside the separate lines `Volatile Size: 8 GiB`, `Non-Volatile Size: None`, `Cache Size: None` and `Logical Size: None`. DDR4 on another board, so it shows the rendering only and is not a member of this scope. |

## Detection and scoped enablement

| Scope | Status | Default enablement |
| --- | --- | --- |
| Physical DIMM1 on the `VP2430` one-slot board topology with a direct kernel-owned SPD5118 endpoint and complete one-slot inventory | S1 pins the sole connector and identifies the onboard I801 PCI function at `0000:00:1f.4` (`8086:54a3`). The observed firmware is 3mdeb Dasharo UEFI v0.9.0 (S5). Lead-only S2–S4 pin the board identity, separate physical I²C buses, DIMM1's fixed SPD address `0x50`, FSP handoff, and complete inventory producer. S6 defines inventory completion. Lead-only S9 pins the accepted decoder preamble lines, including the newer-SMBIOS notice. S6 and lead-only S10 define the Type 17 `Size` classes, with the 3.7 rendering observed in S11. S7–S8 pin the public thermal and sysfs ABI, with lead-only facts for the thermal callbacks, page selection, and ownership links. | Experimental when the mechanism and safety gates below pass. |
| Different board topology, incomplete or ambiguous inventory, or a nonqualifying endpoint | Unqualified for physical attribution by this specification. | Unsupported. |

| Gate kind | Runtime condition |
| --- | --- |
| mechanism | DMI board vendor `Protectli` and product `VP2430` select the only physical memory connector, DIMM1, and its documented SPD route. The matched board's separate auxiliary I²C0 bus is outside this route (S1–S3). |
| safety | Require complete diagnostic-free same-request SMBIOS inventory with exactly one Type 16 physical memory array declaring one device and exactly one complete associated, populated Type 17 DDR5 SO-DIMM record with a usable locator and nonzero capacity. Completeness, population and nonzero capacity are read from the record's `Size` line as defined in [Size values](#size-values). Corroborate the count, array handle and unique record handles. Reject incomplete or conflicting records and extra arrays or slots. Before the first record allow only the accepted decoder preamble lines (S4, S6, S9 and S10 lead-only). |
| mechanism | Require the board profile's fixed native I801 SMBus function and direct SPD slot address (S1, S3, S8). Match the PCI vendor and device, function location and `i801_smbus` driver. Require one direct bound client under that function's native adapter and one hwmon child of that client (S7–S8). |
| safety | The native I²C adapter and client subsystem links resolve to `/sys/bus/i2c`. The client driver resolves to `/sys/bus/i2c/drivers/spd5118`. The class hwmon link resolves to the canonical child and the child's device association resolves to that same client. Require the hwmon name `spd5118`. Reject missing, changed, duplicate or ambiguous links, sibling buses, mux adapters and the I²C character-device class (S7–S8). |
| safety | Require `temp1_enable` to report 1 before reading `temp1_input` through that node. An absent binding, a write-disabled controller that does not expose the endpoint, a disabled sensor, or an inaccessible attribute leaves temperature unavailable (S7–S8). |

The pinned firmware emits Type 17 from present FSP DIMM records with their
channel and DIMM locator fields (S4, lead-only). In the qualified VP2430
topology, a complete inventory containing only one populated DIMM describes
DIMM1. Attach the temperature to that sole existing inventory row and preserve
its boot-local locator. The runtime association uses physical routing and
inventory cardinality. Firmware vendor, version, serial, part number and
locator spelling are evidence identities. An alternate firmware that reports
different inventory or endpoint structure fails the corresponding mechanism or
safety gate. Its availability has not been tested.

Sysfs shows the current device ownership. It does not attest the initiator of
earlier administrative client instantiation. The pinned stock probe verifies
the hub type and thermal capability (S7, lead-only). Adapter and hwmon numbers
are transient.

## Size values

This section defines the Type 17 `Size` line that the inventory safety gate
in [Detection and scoped enablement](#detection-and-scoped-enablement)
reads: "exactly one complete associated, populated Type 17 DDR5 SO-DIMM
record with a usable locator and nonzero capacity". The rules read the
decoder text of the fixed command.

| Item | Fact | Source |
| --- | --- | --- |
| Size field | `0000h` means no memory device is installed in the socket. `FFFFh` means unknown. `7FFFh` defers to Extended Size. Otherwise bit 15 selects the unit of bits 14:0: 0 for MiB, 1 for KiB. Extended Size, present from SMBIOS 2.7, holds the size in MiB in bits 30:0. | S6 Table 75 pp. 100 and 102, §7.18.5 p. 106 |
| Size line | For a Type 17 of at least `15h` bytes the decoder prints exactly one line named `Size`: a tab, the field name, a colon, one space, the value and a newline. It renders Extended Size on that line when the record is at least `20h` bytes long and Size is `7FFFh`, and renders the Size field otherwise. For a shorter record it prints no `Size` line. Lines named `Volatile Size`, `Non-Volatile Size`, `Cache Size` and `Logical Size` are separate fields. | S10 (lead-only), S11 |
| Size `0000h` | Rendered `No Module Installed`. | S10 (lead-only) |
| Size `FFFFh` | Rendered `Unknown`. | S10 (lead-only) |
| Other Size values | The size in KiB, from bit 15 and bits 14:0, is split into 1024-based steps. The decoder prints one unsigned decimal integer, one space and one unit: the largest unit that holds a nonzero part, or the next smaller unit when that smaller part is also nonzero. Example: 1536 MiB prints as `1536 MiB`, 1024 MiB as `1 GiB`. Values are integers with no sign, no leading zero and no decimal point. Reachable units are KiB, MiB and GiB. A size of 0 KiB (Size `8000h`) prints as `0` with the KiB unit. | S10 (lead-only) |
| Extended Size | Bits 30:0 are taken in MiB and bit 31 is ignored. The decoder prints the value in MiB when it is not a whole number of GiB, in GiB when it is a whole number of GiB but not of TiB, and in TiB otherwise. A value of 0 prints as `0` with the TiB unit. Reachable units are MiB, GiB and TiB. The largest printed integer is 2,147,483,647. | S10 (lead-only) |
| Unit spellings | Up to and including `dmidecode-3-6` the units print as `kB`, `MB`, `GB` and `TB`. From `dmidecode-3-7` (commit `c3baa372`) they print as `KiB`, `MiB`, `GiB` and `TiB`. Only the spelling changed. Both spellings name the same 1024-based steps, so `8 GB` from 3.6 and `8 GiB` from 3.7 both mean 8 × 1024³ bytes. | S10 (lead-only), S11 for `8 GiB` |

Classification. Take the value as the text after the `Size` line's first
colon and its one following space, up to the end of the line. Compare it
byte for byte, with exact case and without trimming. Only the line whose
field name is exactly `Size` counts.

| Class | Value | Meaning for the safety gate |
| --- | --- | --- |
| Empty | Exactly `No Module Installed`. | The record is not populated. The one declared device then has no populated record, so the gate fails. |
| Known nonzero size | One or more ASCII digits with a first digit other than `0`, a value from 1 to 2,147,483,647, one space, then exactly one of `kB`, `MB`, `GB`, `TB`, `KiB`, `MiB`, `GiB`, `TiB`, and nothing else. | Populated with nonzero capacity. The size is the integer times 1024¹, 1024², 1024³ or 1024⁴ bytes for the four units in each set, in that order. Any such value passes; this route requires no particular capacity. |
| Unknown | `Unknown`; any `0` size such as `0 kB`, `0 KiB`, `0 TB` or `0 TiB`; a missing `Size` line; every other value, including other case (`8 gib`, `8 GIB`, `8 Gb`), decimals (`8.0 GiB`), a missing or doubled space, leading zeros or a sign, `bytes` or a unit above TiB, and leading or trailing spaces. | The record is incomplete, so the gate fails. |

Both unit sets are accepted on every decoder version. The route never infers
the spelling from the `# dmidecode <V>` preamble line, and a distribution
build may carry either spelling. The size takes part only in the
completeness, population and nonzero-capacity checks. It is not an
attribution input and does not appear in the label.

## Inventory and sampling safety

1. Reuse the existing explicit Linux detailed inventory request and its fixed
   `pkexec dmidecode --type memory --type 127` result in memory. The production
   command already requests Type 127 and passes stdout and stderr status to
   optional DIMM collection. Apply the existing inventory-completion contract
   before reading sensor attributes. Require successful exit, empty stderr,
   no top-level decoder diagnostics, the linked Type 16/17 records and exactly
   one top-level Type 127 header with length 4 and decoded `End Of Table`
   heading. Before the first record allow only the
   [accepted preamble lines](memory-ddr5-odroid-h4-spd5118.md#accepted-preamble-lines)
   of the ODROID-H4 specification at rev 4, including its newer-SMBIOS notice
   pair (S9, lead-only), and allow only whitespace after the marker in stdout. Reject a header
   alone, a substring in a firmware field, an invalid formatted length, or a
   later emitted record.
   The filtered output corroborates the emitted memory inventory through the
   decoded end-of-table marker. The decoder omits unselected types and stops at
   Type 127 for SMBIOS 3. Checking raw bytes beyond the marker or validating
   the binary table requires an independent binary source and is outside this
   text path (S6, lead-only for decoder behavior). Preserve ordinary detailed
   inventory and its cache or fallback on optional temperature failure. Use no
   extra elevation, automatic privilege prompt or new inventory path.
2. Require the positively identified endpoint above and then read `temp1_enable`. Only value `1` permits `temp1_input`. The stock driver checks temperature capability before hwmon registration. In v6.18, enable reads the thermal configuration field and input reads the two current-temperature bytes. The alarm callback that reads status and clears sticky flags is separate. Neither permitted callback writes alarm, thermal configuration, limits, EEPROM or PMIC state.
3. The I801 SMBus route uses the driver's legacy 8-bit access. The permitted thermal fields are on register page zero. Regmap serializes any required page-zero selection and the corresponding read within the kernel. Another kernel consumer can have left a different page selected, so an ordinary read may update the volatile page selector with no restoration of the old page. This is part of the driver's read protocol. Read no SPD EEPROM bytes or alarm attributes. Perform no application-side page selection, raw SMBus access, detection scan or device mutation (S7–S8).
4. Accept a complete signed decimal value in millidegrees Celsius that is positive, at most 125,000 and a multiple of 250. The latter increment is the pinned driver resolution (S7, lead-only). The positive interval is the project's display policy. Convert to Celsius and preserve other inventory data when the temperature is missing, disabled, invalid or unavailable. Revalidate ownership after rebinding before using the endpoint again.

## Acceptance fixtures

| Fixture | Expected result |
| --- | --- |
| Protectli VP2430 with the observed Dasharo v0.9.0 firmware, complete one-device array and terminal marker, one canonical native `0x50` child, enabled sensor, input `40250` | Report 40.25 °C for the sole inventory row corresponding to DIMM1. No EEPROM read or additional inventory invocation. |
| Same exact fixture with absent, all-zero, or byte-reversed firmware serial, or a different valid part string | Physical DIMM1 attribution is unchanged. Serial and part are not attribution inputs and serial is not exposed. |
| VP2430e, VP2440, similar DMI strings or malformed profile identity | No VP2430 temperature reads. |
| Clean SMBIOS truncation before Type 127, partial terminal marker, length 5, marker in record field, later emitted record, decoder diagnostics or failed exit | No temperature reads. Preserve ordinary inventory behavior. |
| Same board with another firmware version and the same qualified physical topology, inventory and binding | Apply the same mechanism and safety gates. The firmware string alone neither enables nor disables sampling. |
| Two populated records, extra arrays, missing locator, conflicting counts or handles, empty or wrong-type slot | No temperature reads. |
| As the first fixture, the sole record's `Size` is `8 GB` (dmidecode through 3.6) or `8 GiB` (dmidecode 3.7 and later), with a `Volatile Size: 8 GiB` line in the same record | Report 40.25 °C for the sole inventory row. |
| As the first fixture, `Size` is `512 KiB`, `1536 MiB`, `16 GiB`, `32767 MiB`, `1536 GiB`, `2 TiB`, `512 kB`, `16 GB` or `2 TB` | Report 40.25 °C for the sole inventory row. |
| As the first fixture, `Size` is `No Module Installed` | No temperature reads. The one declared device is not populated. |
| As the first fixture, `Size` is `Unknown`, `0 KiB`, `0 kB`, `0 TiB`, `0 TB`, `8 gib`, `8 GIB`, `8 Gb`, `8.0 GiB`, `8GiB`, `8␠␠GiB`, `08 GiB`, `+8 GiB`, `8 GiB␠`, `␠8 GiB`, `8 PiB`, `8 bytes`, `2147483648 MiB` or empty, where `␠` is one space byte, or the record has no `Size` line | No temperature reads. Preserve ordinary inventory behavior. |
| As the first fixture, `Size` is `No Module Installed` and `Volatile Size` is `8 GiB` | No temperature reads. Only the `Size` line counts. |
| Absent native binding, wrong driver, wrong BDF or PCI ID, wrong address, mux adapter, wrong or changed symlink, duplicate candidates | No temperature reads and no fallback scan, binding or raw I/O. |
| Disabled or inaccessible enable attribute | No temperature input read. Preserve inventory. |
| Input values `0`, `250`, `125000`, `125250`, `40251` and malformed text | Accept only `250` and `125000`. |
| Sensor disappears after qualification or read fails | Temperature unavailable. Do not retry by mutating or re-binding hardware. |

## Open questions

- Non-blocking for #2526 Experimental: No public same-boot VP2430 Linux capture with complete Type 16/17/127 and a positive native sample was found. This limits demonstrated availability. Runtime gates verify the inventory and endpoint before sampling, and skip absent or disabled devices.
- Non-blocking for #2526 Experimental: Exact FSP SPD serial byte order remains unverified. The proposal uses fixed physical routing and complete one-slot inventory, with no serial join.
- Non-blocking for #2526 Experimental: an unrecognized rendering fails closed as unknown. The Size renderings are pinned to dmidecode 3.5, 3.6 and 3.7 (S10). A later decoder version may change the spellings again, and the route then reads no temperature until a later revision admits the new form. No DDR5 or VP2430 capture with the 3.7 rendering has been found; the only observed 3.7 capture (S11) is DDR4 on another board. A non-conforming Type 17 shorter than `20h` bytes with Size `7FFFh` renders as `32767 MiB` (or `32767 MB` before 3.7) and counts as a known nonzero size (S10, lead-only); the size is not an attribution input here.
- Non-blocking for #2526 Experimental: The OEM materials and released firmware establish normal board routing. They do not attest modified hardware, attached nonstandard peripherals, or a custom firmware build spoofing the release strings.

## Revision history

| Rev | Date | Changes |
| --- | --- | --- |
| 1 | 2026-11-13 | Proposed transition to Implementation-ready for the exact physical DIMM1 route, with pinned producer and OS ownership evidence and fail-closed inventory requirements. Maintainer sign-off is pending in the proposing PR. |
| 2 | 2026-12-11 | Replace "ordinary decoder version and source notices" with the closed list of accepted preamble lines in the ODROID-H4 specification at rev 4, which adds dmidecode's two-line newer-SMBIOS notice. Adds S9 (dmidecode preamble lines, lead-only) and names it in the scope status and inventory gate ([#3029](https://github.com/shm11c3/HardwareVisualizer/issues/3029)). No other change. Maintainer sign-off is pending in the proposing PR. |
| 3 | 2026-12-13 | Defines the Type 17 `Size` renderings that the inventory safety gate reads for "populated" and "nonzero capacity", raised in [#3034](https://github.com/shm11c3/HardwareVisualizer/issues/3034). Adds S10 (dmidecode 3.5, 3.6 and 3.7 Size rendering, lead-only) and S11 (observed dmidecode 3.7 capture), and cites the SMBIOS Size and Extended Size fields in S6. New section "Size values": a positive integer without leading zero, one space and one of `kB`, `MB`, `GB`, `TB`, `KiB`, `MiB`, `GiB` or `TiB` is a known nonzero size and passes, matched with exact case and 1024-based in both spellings. `No Module Installed` leaves the one declared device unpopulated. `Unknown`, any `0` size, a missing line and every other value leave the record incomplete. Both fail the gate. Only the line named exactly `Size` counts. Adds the matching fixture rows, including a 3.7 `8 GiB` record, and a non-blocking open question on future decoder spellings and the short-record `7FFFh` rendering. Maintainer sign-off is pending in the proposing PR. |
