# Spec: Intel Core Ultra 200H/200U and Core Series 3 core DTS

| Field | Value |
| --- | --- |
| Revision | 1 |
| Status | Implementation-ready (rev 1) |
| Scope | Experimental, read-only Windows core temperatures for the hybrid mobile processors Arrow Lake H `0x000C0652`, Arrow Lake U `0x000B0650` and Wildcat Lake `0x000D0651`, with one active processor group and one physical package. Panther Lake is recorded but disabled. |
| Issue phase | [#2514](https://github.com/shm11C3/HardwareVisualizer/issues/2514) |

The desktop and HX parts of the same family (`0x000C0662`) are covered by
the [Arrow Lake specification](cpu-intel-arrow-lake-dts-msr.md), which
lists H and U as not supported. This document adds them.

## Sources

| ID | Source | Notes |
| --- | --- | --- |
| S1 | Intel, [Core Ultra 200H and 200U Series Datasheet, Volume 1](https://cdrdv2-public.intel.com/842704/842704-002.pdf), 842704-002, May 2025, §1.5 (p. 23) and §2.1 Table 5 (p. 30) | Primary: digital thermal sensor listed for the product; exact H and U signatures. The thermal chapter was not read, see Open question 1 |
| S2 | Intel, [Core Ultra Processors (Series 2) Specification Update](https://edc.intel.com/content/www/us/en/design/products/platforms/details/arrow-lake-s/core-ultra-200s-series-processors-specification-update/summary-tables-of-changes/), 834774-026, December 1, 2026, Errata Summary Table, U and H columns; [834774-024](https://cdrdv2-public.intel.com/834774/834774_024.pdf), October 2026, Table 2-1 | Primary: errata and signatures |
| S3 | Intel [microcode release notes](https://github.com/intel/Intel-Linux-Processor-Microcode-Data-Files/blob/bdc92abe5c499c3fd7988b76a128d05c9120a520/releasenote.md), lines 58, 65 and 67, commit `bdc92abe5c499c3fd7988b76a128d05c9120a520` | Primary: signature, stepping and product line, including Wildcat Lake as Core Processors (Series 3) |
| S4 | Intel, Core Processor (Series 3) Datasheet, Volume 1, 913965-002, September 9, 2026, [table of contents](https://edc.intel.com/content/www/us/en/design/platforms/core-processor-series-3-datasheet-volume-1-of-2/thermal-sensor/) | Primary: the document covers Wildcat Lake and has a Digital Thermal Sensor section. Its text was not read |
| S5 | [Intel Arrow Lake core DTS](https://github.com/shm11C3/HardwareVisualizer/blob/0bfcc3ad4f6b9b98646a0dd95766f6169b13775a/docs/specs/sensors/cpu-intel-arrow-lake-dts-msr.md) revision 2, S1 and S3 there, and [Intel Meteor Lake core DTS](https://github.com/shm11C3/HardwareVisualizer/blob/0bfcc3ad4f6b9b98646a0dd95766f6169b13775a/docs/specs/sensors/cpu-intel-meteor-lake-dts-msr.md) revision 2, S9 there | The architectural `CPUID.06H:EAX[0]` and `0x19C` definitions are primary there and apply to any processor that sets the bit. The Tjmax reference of the sibling product `0x000C0662` is primary there. The conflicting readout width is lead-only there |
| S6 | InstLatx64 raw captures at commit `17be9a9793c306cf96f8c286e34e705b780a0226`: [Core Ultra 9 285H](https://github.com/InstLatx64/InstLatx64/blob/17be9a9793c306cf96f8c286e34e705b780a0226/GenuineIntel/GenuineIntel00C0652_ArrowLakeH_04_CPUID.txt), [Core Ultra 7 265U](https://github.com/InstLatx64/InstLatx64/blob/17be9a9793c306cf96f8c286e34e705b780a0226/GenuineIntel/GenuineIntel00B0650_ArrowLakeU_03_CPUID.txt), [Core 7 350](https://github.com/InstLatx64/InstLatx64/blob/17be9a9793c306cf96f8c286e34e705b780a0226/GenuineIntel/GenuineIntel00D0651_WildcatLake_02_CPUID.txt), [Core 5 320](https://github.com/InstLatx64/InstLatx64/blob/17be9a9793c306cf96f8c286e34e705b780a0226/GenuineIntel/GenuineIntel00D0651_WildcatLake_03_CPUID.txt) and [Core Ultra 7 355](https://github.com/InstLatx64/InstLatx64/blob/17be9a9793c306cf96f8c286e34e705b780a0226/GenuineIntel/GenuineIntel00C06C3_PantherLakeL_01_CPUID.txt) | Independent CPUID, topology and, except for the last file, MSR words per logical processor. One system each |
| S7 | Linux v6.18, commit `7d0a66e4bb9081d75c82ec4957c50034cb0ea449`: [target and status decode](https://github.com/torvalds/linux/blob/7d0a66e4bb9081d75c82ec4957c50034cb0ea449/drivers/thermal/intel/intel_tcc.c#L174-L304), [default masks](https://github.com/torvalds/linux/blob/7d0a66e4bb9081d75c82ec4957c50034cb0ea449/drivers/thermal/intel/intel_tcc.c#L45-L50) | **lead-only (copyleft)**: the target is `0x1A2[23:16]` on every Intel model and the offset is not part of the temperature. These models have no entry of their own, so the default eight-bit readout applies |
| S8 | [Intel core DTS](https://github.com/shm11C3/HardwareVisualizer/blob/0bfcc3ad4f6b9b98646a0dd95766f6169b13775a/docs/specs/sensors/cpu-intel-core-dts-msr.md) revision 9, Read procedure and decode, Project collection constraints; [PawnIO interface](https://github.com/shm11C3/HardwareVisualizer/blob/0bfcc3ad4f6b9b98646a0dd95766f6169b13775a/docs/specs/sensors/pawnio-interface.md#intelmsr) revision 9 | Common hybrid collection contract and signed read path |

## Detection

| Condition | Gate kind | Source |
| --- | --- | --- |
| Windows x86-64, `GenuineIntel`, and full `CPUID.01H:EAX` equal to an enabled signature below | mechanism | S1–S3 |
| `CPUID.06H:EAX[0] = 1` (core DTS) and `CPUID.07H.00H:EDX[15] = 1` (hybrid) | mechanism | S5, S6 |
| On each pinned processor, `CPUID.1AH.00H:EAX[31:24]` is `0x40` (P-core) or `0x20` (E-core or low-power E-core) | mechanism | S5, S6 |
| One active Windows processor group and one physical package with complete, consistent core masks | mechanism: one channel per physical core | S8 |
| Signed `IntelMSR` transport, confirmed affinity on a disposable thread, the CPUID checks above repeated on the pinned processor, and successful affinity restoration | safety | S8 |

Package thermal management and the brand string are not gates.

| Scope (exact signature) | Status | Default enablement |
| --- | --- | --- |
| `0x000C0652`: Arrow Lake H | S1–S3 and S5. The target field and its independence from the offset are lead-only (S7) for this product. Observed on Core Ultra 9 285H on P-, E- and low-power E-cores (S6). | Experimental |
| `0x000B0650`: Arrow Lake U | S1–S3 and S5. The target field and its independence from the offset are lead-only (S7) for this product. Observed on Core Ultra 7 265U on all three core kinds (S6). | Experimental |
| `0x000D0651`: Wildcat Lake (Core Series 3) | S3–S5. The target field and its independence from the offset are lead-only (S7). Observed on Core 7 350 and Core 5 320 on P- and low-power E-cores (S6). | Experimental |
| `0x000C06C3`: Panther Lake | S6 shows the capability bits and core types but has no MSR words. No Intel signature table was found. | Disabled |
| Any other signature, or a cleared capability or hybrid bit | Outside the evidence. | Disabled under this specification |

## Register map (facts)

| Address | Name | Bits | Meaning | Units / encoding | Source |
| --- | --- | --- | --- | --- | --- |
| MSR `0x19C` | `IA32_THERM_STATUS` | 31 | Core reading valid when set | Flag | S5 |
| MSR `0x19C` | `IA32_THERM_STATUS` | 22:16 | Degrees below Tjmax | °C, unsigned | S5 |
| MSR `0x1A2` | `MSR_TEMPERATURE_TARGET` | 23:16 | Tjmax, the reference of the readout | °C, unsigned | S7 (lead-only), corroborated by S6 |

## Read procedure and decode

1. Apply the common hybrid procedure (S8) with one representative
   processor per Windows physical core. A low-power E-core is a core of
   its own.
2. On the pinned representative, repeat the CPUID gates, then read
   `0x1A2` followed by `0x19C`, both 64-bit, through `IntelMSR`. Confirm
   the running processor again after the reads.
3. Require both reads to succeed, bit 31 set and bit 23 clear in `0x19C`,
   and a target of 50 to 120 °C inclusive.
4. Temperature = target − readout, using the target read on the same
   core. Publish it when it is above 0 and not above the target.
5. Ignore the TCC activation offset, its averaging window and the lock
   bit in `0x1A2` (S7, lead-only; S5 for the sibling product).
6. A rejected core stays Unavailable and does not affect other cores or
   the independent package and ACPI readings (S8).

## Quirks

- The offset field in the captures is 8 °C on the 285H, 5 °C on the 265U
  and 6 °C on both Wildcat Lake systems (S6). Subtracting it would make
  every reading too low, because the offset is not part of the readout
  (S7, lead-only).
- The low-power E-cores have their own core entry and appear after the
  other cores in the captures (S6). Some systems can park them, so a
  failed pin leaves only that core Unavailable.
- The U and H columns of S2 list no erratum about the thermal sensor, the
  two registers or the CPUID leaves used here.

## Safety notes

Only the two allow-listed MSR reads are issued, on a confirmed processor.
There are no writes, log clears or thermal-control changes (S8).

## Observed readback

Low 32 bits of the words (S6). All cores of one system share the target
word. The values are consistent with the field positions. S6 has no
independent temperature reference, so they do not prove the decode or the
sensor accuracy, and the target field stays lead-only (S7).

| System | Core kind, logical processor | `0x1A2` (line) | `0x19C` (line) | Decoded |
| --- | --- | --- | --- | --- |
| 285H | P, 0 | `0x08690000` (1389) | `0x88252A82` (1386) | 68 °C |
| 285H | E, 2 | `0x08690000` (1605) | `0x882F2800` (1602) | 58 °C |
| 265U | P, 0 | `0x05690000` (1319) | `0x883A2802` (1316) | 47 °C |
| 265U | E, 2 | `0x05690000` (1527) | `0x883B2800` (1524) | 46 °C |
| 265U | Low-power E, 12 | `0x05690000` (2711) | `0x883E2800` (2708) | 43 °C |
| Core 7 350 | P, 0 | `0x06640000` (575) | `0x88282800` (572) | 60 °C |
| Core 7 350 | Low-power E, 2 | `0x06640000` (843) | `0x88360000` (840) | 46 °C |
| Core 5 320 | P, 0 | `0x06640000` (575) | `0x883F2800` (572) | 37 °C |

## Synthetic acceptance fixtures

| Fixture | Expected behavior |
| --- | --- |
| Each enabled signature with both capability bits set, one group and package, and P-, E- and low-power E-core records, with an unknown brand | One channel per physical core. An SMT sibling adds no channel. |
| Each word pair of Observed readback | The decoded value of the table. |
| Target `0x08690000` and `0x00690000`, each with status `0x88252A82` | 68 °C in both cases. |
| Status `0x88A50000` (bit 23 set) on one core and `0x88250000` on another, target `0x00690000` | The first core is Unavailable, the second reports 68 °C. |
| `0x000C06C3`, `0x000C0651`, or an enabled signature with core DTS or hybrid clear | No core topology query and no core MSR read under this scope. |
| `0x000C0662` | Handled by its own specification. |
| One pinned processor without leaf 1AH or with an unknown core type | Neither MSR is read on it. Other cores continue. |
| A target of 49 or 121 °C, bit 31 clear, a fault, or a readout equal to the target | Only that core is Unavailable. Targets of 50 and 120 °C are accepted. |
| Two packages, two active groups, changed topology or failed affinity restoration | The common whole-pass rules apply (S8). |

## Open questions

1. Non-blocking for #2514 Experimental core DTS: a lead-only fact may back an Experimental scope (ADR 0023), and the captures agree with it.
   The thermal chapters of S1 and S4 were not available to this author.
   They would replace S7 as the source for the target field.
2. Non-blocking for #2514 Experimental core DTS: a sample with bit 23 set is rejected.
   Linux reads eight bits by default, Intel's architectural definition
   gives seven. Every captured word has bit 23 clear.
3. Non-blocking for #2514 Experimental core DTS: this path issues only reads.
   No specification update for Wildcat Lake was reviewed.
4. Non-blocking for #2514 Experimental core DTS: Panther Lake stays disabled.
   A signature table and one capture with both MSR words would enable it.
5. Non-blocking for #2514 Experimental core DTS: the captures show the registers, not the application.
   No reading was made through the HardwareVisualizer sensor service.

## Revision history

| Revision | Date | Change |
| --- | --- | --- |
| 1 | 2026-12-29 | Initial version, implementation-ready for Arrow Lake H, Arrow Lake U and Wildcat Lake. |
