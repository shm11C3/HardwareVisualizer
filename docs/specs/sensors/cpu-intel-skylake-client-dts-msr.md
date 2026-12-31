# Spec: Intel 6th to 10th generation client core DTS by CPU signature

| Field | Value |
| --- | --- |
| Revision | 1 |
| Status | Implementation-ready (rev 1) |
| Scope | Experimental, read-only Windows core temperatures for the Skylake-derived client processors that no other specification covers: Skylake S/H, Kaby Lake, Amber Lake, Kaby Lake Refresh, Whiskey Lake, Coffee Lake and Comet Lake, selected by exact CPUID signature, with one active processor group and one physical package. Skylake S/H is limited to DDR3 systems. Replaces the board gates of the two single-board specifications for `0x000506E3` and `0x000906E9`. |
| Issue phase | [#2514](https://github.com/shm11C3/HardwareVisualizer/issues/2514), [#2700](https://github.com/shm11C3/HardwareVisualizer/issues/2700) |

The signatures below share one register pair and one decode with the
already specified `0x000406E3`, `0x000906ED` and `0x000A0655`. This
document adds the missing signatures in one place, keyed by mechanism as
[ADR 0031](../../adr/0031-runtime-sensor-gates-follow-hardware-mechanism.md)
requires.

## Sources

| ID | Source | Notes |
| --- | --- | --- |
| S1 | Intel [SDM Volume 4](https://cdrdv2-public.intel.com/929363/335592-093-sdm-vol-4.pdf), 335592-093US, September 2026, Table 2-1, Table 2-2 (pp. 2-21–2-23; the readout and valid bit are on p. 2-23), §2.17 and Table 2-39 (pp. 2-359–2-361) | Primary: display models `06_5E`, `06_8E`, `06_9E`, `06_A5` and `06_A6`, and the core scope and fields of `0x19C`. The page references for §2.17 and Table 2-39 are those recorded in the [Coffee Lake R0 specification](cpu-intel-coffee-lake-r0-dts-msr.md), S3 |
| S2 | Intel client datasheets, Volume 1, as recorded in the repository specifications that cite them: 332687-010 (Skylake S), 332986-012 (Skylake H), 335195-005 (Kaby Lake S/X), 335190-005 (Kaby Lake H), 337344-009 (Coffee Lake S/H), the Xeon E3-1200 v6 datasheet, 338012-002 (Xeon E-2100/E-2200) and 615211-008 (Comet Lake) | Primary: the target byte is the factory-calibrated Tjmax, and the readout is relative to it whatever the TCC activation offset is. Exception: 615211-008 is used only for the signatures and the offset-independent reference; the target field on Comet Lake is lead-only (S7), as in the Comet Lake Q0 specification. It is not used for Comet Lake U. 332986-012 is used only for the signature: its Digital Thermal Sensor section, §5.1.5.2 (p. 90), was located from the contents and not read, so the Skylake H target field and offset rule are lead-only (S7). Page references for the others: [Skylake S](cpu-intel-skylake-desktop-ddr3-dts-msr.md) S2 and S7, [Kaby Lake S](cpu-intel-kaby-lake-s-dts-msr.md) S2, S6 and S7 (Xeon E3 v6, §§5.1.5.1–5.1.5.2.1), [Coffee Lake R0](cpu-intel-coffee-lake-r0-dts-msr.md) S1 and S2, [Comet Lake Q0](cpu-intel-comet-lake-q0-dts-msr.md) S1 |
| S3 | Intel [334661-003](https://www.mouser.com/pdfdocs/USeriesDS1.pdf), August 2017 (Kaby Lake U/Y and Kaby Lake Refresh U; Intel document mirror), and [338023-001](https://www.intel.com/content/dam/www/public/us/en/documents/datasheets/8th-gen-core-datasheet-vol-1.pdf), September 2018 (Whiskey Lake U) | Primary for product coverage and the presence of a digital thermal sensor only. The thermal chapters were not read, see Open question 1 |
| S4 | Intel [microcode release notes](https://github.com/intel/Intel-Linux-Processor-Microcode-Data-Files/blob/bdc92abe5c499c3fd7988b76a128d05c9120a520/releasenote.md), lines 362–372, 394, 437, 457, 608–638, 782 and 1735, commit `bdc92abe5c499c3fd7988b76a128d05c9120a520` | Primary: signature, stepping and product line |
| S5 | Intel specification updates [332689-030](https://web.archive.org/web/20230308232303id_/https://cdrdv2-public.intel.com/332689/332689_030.pdf) (6th generation, SKL135 and SKL160), [333133-040](https://cdrdv2-public.intel.com/333133/333133_Intel%20Xeon%20E3-1200%20v5%20Processor%20Family%20Spec%20Update_Rev040.pdf) (Xeon E3 v5, SKW134), [334663-017](https://cdrdv2-public.intel.com/334663/334663_017.pdf) (7th and 8th generation), [730694-029US](https://cdrdv2-public.intel.com/730694/730694_Intel%C2%AE%20Xeon%C2%AE%20E3-1200%20v6%20Processor%20Family%20Specification%20Update_Rev029US.pdf) (Xeon E3 v6, KBW70, KBW71, KBW73, KBW104 and KBW106, as recorded in [Kaby Lake S](cpu-intel-kaby-lake-s-dts-msr.md) S7), [337346-008](https://cdrdv2-public.intel.com/337346/337346_008.pdf) (8th and 9th generation) and [615213-013](https://cdrdv2-public.intel.com/615213/615213_013.pdf) (10th generation, Table 1 and Summary Tables of Changes) | Primary: errata and, in 615213, the Comet Lake signatures |
| S6 | InstLatx64 raw captures at commit `17be9a9793c306cf96f8c286e34e705b780a0226`, linked in Observed readback | Independent CPUID and MSR words, one system each |
| S7 | Linux v6.18, commit `7d0a66e4bb9081d75c82ec4957c50034cb0ea449`: [target and status decode](https://github.com/torvalds/linux/blob/7d0a66e4bb9081d75c82ec4957c50034cb0ea449/drivers/thermal/intel/intel_tcc.c#L174-L304), [model table](https://github.com/torvalds/linux/blob/7d0a66e4bb9081d75c82ec4957c50034cb0ea449/drivers/thermal/intel/intel_tcc.c#L77-L83) | **lead-only (copyleft)**: on all five display models, the target is `0x1A2[23:16]`, the readout is seven bits wide, and the offset is not part of the temperature |
| S8 | [Intel core DTS](https://github.com/shm11C3/HardwareVisualizer/blob/0bfcc3ad4f6b9b98646a0dd95766f6169b13775a/docs/specs/sensors/cpu-intel-core-dts-msr.md) revision 9, Read procedure and decode, Project collection constraints; [PawnIO interface](https://github.com/shm11C3/HardwareVisualizer/blob/0bfcc3ad4f6b9b98646a0dd95766f6169b13775a/docs/specs/sensors/pawnio-interface.md#intelmsr) revision 9 | Common non-hybrid collection contract and signed read path |
| S9 | [AMD Family 10h–14h Tctl](https://github.com/shm11C3/HardwareVisualizer/blob/0bfcc3ad4f6b9b98646a0dd95766f6169b13775a/docs/specs/sensors/cpu-amd-family-10h-14h-tctl.md) revision 1, Sources S14 and S15 and the DDR3 gate in Detection | Microsoft and DMTF documentation is primary there: `Win32_PhysicalMemory` `Capacity` and `SMBIOSMemoryType`, and type 24 (`18h`) for DDR3 |

## Detection

| Condition | Gate kind | Source |
| --- | --- | --- |
| Windows x86-64, `GenuineIntel`, and full `CPUID.01H:EAX` equal to a signature in the next table | mechanism: selects the register pair and decode | S1, S4 |
| `CPUID.06H:EAX[0] = 1` (core DTS) | mechanism | S1, S8 |
| `CPUID.07H.00H:EDX[15]` (hybrid) not set | mechanism: selects the non-hybrid path | S6, S8 |
| One active Windows processor group and one physical package with complete, consistent core masks | mechanism: one channel per physical core | S8 |
| Signed `IntelMSR` transport, confirmed affinity on a disposable thread, the CPUID checks above repeated on the pinned processor, and successful affinity restoration | safety | S8 |
| `0x000506E3` only: DDR3 gate. A `Win32_PhysicalMemory` query of `Capacity` and `SMBIOSMemoryType` succeeds, at least one instance has `Capacity` above 0, and every such instance has `SMBIOSMemoryType` 24 (DDR3). A failed or empty query, an absent or null property, or any other value fails the gate | safety: SKL135 and SKW134 allow a sensor error of −15 to +5 °C on DDR4 | S5, S9 |

Package thermal management (`CPUID.06H:EAX[6]`) is not a gate. Brand
strings and boards are never gates, and memory type gates only
`0x000506E3`. Evaluate that gate before any core MSR read of this scope.
Keep the decision of a completed query for the lifetime of the service.
After a query error, keep the scope Unavailable and query again on
demand, no sooner than 30 s later (product policy).

| Scope (exact signature) | Status | Default enablement |
| --- | --- | --- |
| `0x000506E3`: Skylake S and H, Xeon E3 v5 | S1, S2, S4 and S5. For the H line the target field and its independence from the offset are lead-only (S7). Observed on i7-6700K, i5-6400T and Pentium G4400 (S6). DDR3 gate required. | Experimental |
| `0x000506E3` with the DDR3 gate failed: DDR4 systems and systems with unknown memory type | Intel allows a reading up to 15 °C too low (S5). See Open question 5. | Disabled |
| `0x000906E9`: Kaby Lake S, H, X and G, Xeon E3 v6 | S1, S4 and S5; S2 for S, H, X and Xeon E3 v6. For G the target field and its independence from the offset are lead-only (S7). Observed on i7-7700K, i5-7600K and i3-7100 (S6). | Experimental |
| `0x000806E9`: Kaby Lake U/Y, Amber Lake Y | S1, S3, S4. The target field and its independence from the offset are lead-only (S7). Observed on i5-7200U, m3-7Y30, Pentium 4415U and 4425Y, and m3-8100Y (S6). | Experimental |
| `0x000806EA`: Kaby Lake Refresh U, Coffee Lake U | S1, S3, S4. The target field and its independence from the offset are lead-only (S7). Observed on i5-8250U (S6). | Experimental |
| `0x000806EB`: Whiskey Lake U W-0 | S1, S3, S4. The target field and its independence from the offset are lead-only (S7). Status words observed on i7-8565U and Pentium 5405U; the captures have no target word (S6). | Experimental |
| `0x000806EC`: Whiskey Lake U V-0, Comet Lake U 4+2, Amber Lake Y V-0 | S1, S4, S5. The target field and its independence from the offset are lead-only (S7). Observed on i5-10210U and i3-10110U (S6). | Experimental |
| `0x000906EA`: Coffee Lake S, H and Xeon E U-0 | S1, S2, S4, S5. Observed on i7-8700K, i7-8086K, i7-8750H, i7-9750H, Pentium Gold G5400 and Xeon E-2226G (S6). | Experimental |
| `0x000906EB`: Coffee Lake S B-0 | S1, S2, S4, S5. Observed on i3-8350K (S6). | Experimental |
| `0x000906EC`: Coffee Lake S/H P-0 | S1, S2, S4, S5. Observed on i5-9600K (S6). | Experimental |
| `0x000A0652`: Comet Lake H R-1 | S1, S2, S4, S5. The target field is lead-only (S7). Status words observed on i7-10750H; the capture has no target word (S6). | Experimental |
| `0x000A0653`: Comet Lake S G-1 | S1, S2, S4, S5. The target field is lead-only (S7). No observation. | Experimental |
| `0x000A0660` and `0x000A0661`: Comet Lake U 6+2 | S1, S4, S5. The target field and its independence from the offset are lead-only (S7). Status words observed on i7-10710U (`0x000A0660`); that capture has no target word (S6). | Experimental |
| Any other signature, including `0x000A0654` | `0x000A0654` is absent from S4 and from S5's signature table. Signatures of other specifications keep their own rules. | Disabled under this specification |

The rows for `0x000506E3` and `0x000906E9` replace the scopes of the
[Skylake desktop](cpu-intel-skylake-desktop-ddr3-dts-msr.md) and
[Kaby Lake-S](cpu-intel-kaby-lake-s-dts-msr.md) specifications. An
implementation of this revision removes their motherboard lookup and uses
one rule per signature. The Skylake board gate excluded DDR4 as a safety
condition. The DDR3 gate keeps that exclusion and tests the memory type
itself.

## Register map (facts)

| Address | Name | Bits | Meaning | Units / encoding | Source |
| --- | --- | --- | --- | --- | --- |
| MSR `0x19C` | `IA32_THERM_STATUS` | 31 | Core reading valid when set | Flag | S1 |
| MSR `0x19C` | `IA32_THERM_STATUS` | 22:16 | Degrees below Tjmax | °C, unsigned | S1, S2 |
| MSR `0x1A2` | `MSR_TEMPERATURE_TARGET` | 23:16 | Calibrated Tjmax | °C, unsigned | S2 for `06_5E` and `06_9E` except Skylake H and Kaby Lake G; S7 (lead-only) for `06_8E`, `06_A5`, `06_A6`, Skylake H and Kaby Lake G |

## Read procedure and decode

1. Apply the common non-hybrid procedure (S8): demand, topology check,
   one representative processor per physical core, affinity, deadline,
   cache and partial results.
2. On the pinned representative, repeat the CPUID gates, then read
   `0x1A2` followed by `0x19C`, both 64-bit, through `IntelMSR`. Confirm
   the running processor again after the reads.
3. Require both reads to succeed, bit 31 set in `0x19C` and a target of
   50 to 120 °C inclusive.
4. Temperature = target − readout. Publish it when it is above 0 and not
   above the target. A readout of 0 gives the target.
5. Ignore the TCC activation offset, its averaging window and the lock
   bit in `0x1A2`. They change when the processor throttles, not what the
   sensor reports (S2; S7, lead-only).
6. A rejected core stays Unavailable and does not affect other cores or
   the independent package and ACPI readings (S8).

## Quirks

| Scope | Consequence | Source |
| --- | --- | --- |
| Skylake S R-0/S-0 and Xeon E3 v5 R-0 on DDR4 | Intel states a sensor error of −15 to +5 °C (SKL135, SKW134) and no workaround. The reading could be up to 15 °C too low, so the DDR3 gate excludes these systems. Never correct a value by the error range. | S5 |
| All listed specification updates | Writing a non-zero value to read-only `0x19C` fields can fault (for example SKL160, KBL113, CFL098, CML093). This path only reads. | S5 |
| All listed specification updates | Other thermal errata concern HWP interrupts and the external PROCHOT signal in package C10. Neither changes the two fields used here. | S5 |
| Mobile parts | A non-zero TCC offset is common: 2, 5, 6 and 10 °C were observed. Subtracting it would make every reading too low, because the offset is not part of the readout. That rule is lead-only (S7) for all of `06_8E` and `06_A6`, Skylake H and Kaby Lake G. | S2, S6, S7 (lead-only) |

## Safety notes

Only the two allow-listed MSR reads are issued, on a confirmed processor.
There are no writes, log clears or thermal-control changes (S8).

## Observed readback

Low 32 bits of the words, one system per row (S6). They are
consistent with the field positions. They have no independent temperature
reference, so they do not prove the decode or the sensor accuracy.

| Signature | Product and capture | `0x1A2` (line) | `0x19C` (line) | Decoded |
| --- | --- | --- | --- | --- |
| `0x000506E3` | [i7-6700K](https://github.com/InstLatx64/InstLatx64/blob/17be9a9793c306cf96f8c286e34e705b780a0226/GenuineIntel/GenuineIntel00506E3_SkyLake_01_CPUID.txt) | `0x00641400` (528) | `0x88450800` (525) | 31 °C |
| `0x000906E9` | [i7-7700K](https://github.com/InstLatx64/InstLatx64/blob/17be9a9793c306cf96f8c286e34e705b780a0226/GenuineIntel/GenuineIntel00906E9_Kabylake_CPUID.txt) | `0x00641400` (497) | `0x883D0000` (494) | 39 °C |
| `0x000806E9` | [i5-7200U](https://github.com/InstLatx64/InstLatx64/blob/17be9a9793c306cf96f8c286e34e705b780a0226/GenuineIntel/GenuineIntel00806E9_Kabylake_CPUID.txt) | `0x02640000` (249) | `0x882D0800` (246) | 55 °C |
| `0x000806E9` | [m3-7Y30](https://github.com/InstLatx64/InstLatx64/blob/17be9a9793c306cf96f8c286e34e705b780a0226/GenuineIntel/GenuineIntel00806E9_Kabylake_CPUID3.txt) | `0x0A6400AC` (249) | `0x88430800` (246) | 33 °C |
| `0x000806EA` | [i5-8250U](https://github.com/InstLatx64/InstLatx64/blob/17be9a9793c306cf96f8c286e34e705b780a0226/GenuineIntel/GenuineIntel00806EA_Kabylake_CPUID.txt) | `0x02640000` (469) | `0x88322808` (466) | 50 °C |
| `0x000806EB` | [i7-8565U](https://github.com/InstLatx64/InstLatx64/blob/17be9a9793c306cf96f8c286e34e705b780a0226/GenuineIntel/GenuineIntel00806EB_WhiskeyLake_CPUID.txt) | Not captured | `0x88182C00` (454) | None |
| `0x000806EC` | [i5-10210U](https://github.com/InstLatx64/InstLatx64/blob/17be9a9793c306cf96f8c286e34e705b780a0226/GenuineIntel/GenuineIntel00806EC_CometLake_CPUID2.txt) | `0x0A640000` (481) | `0x88342800` (478) | 48 °C |
| `0x000906EA` | [i7-8700K](https://github.com/InstLatx64/InstLatx64/blob/17be9a9793c306cf96f8c286e34e705b780a0226/GenuineIntel/GenuineIntel00906EA_Coffeelake_CPUID.txt) | `0x00641200` (735) | `0x88440800` (732) | 32 °C |
| `0x000906EA` | [i7-8750H](https://github.com/InstLatx64/InstLatx64/blob/17be9a9793c306cf96f8c286e34e705b780a0226/GenuineIntel/GenuineIntel00906EA_Coffeelake_CPUID2.txt) | `0x85640000` (701) | `0x88300800` (698) | 52 °C |
| `0x000906EB` | [i3-8350K](https://github.com/InstLatx64/InstLatx64/blob/17be9a9793c306cf96f8c286e34e705b780a0226/GenuineIntel/GenuineIntel00906EB_Coffeelake_CPUID.txt) | `0x00641200` (249) | `0x88470000` (246) | 29 °C |
| `0x000906EC` | [i5-9600K](https://github.com/InstLatx64/InstLatx64/blob/17be9a9793c306cf96f8c286e34e705b780a0226/GenuineIntel/GenuineIntel00906EC_CoffeeLake_CPUID3.txt) | `0x0064100D` (369) | `0x88430800` (366) | 33 °C |
| `0x000A0652` | [i7-10750H](https://github.com/InstLatx64/InstLatx64/blob/17be9a9793c306cf96f8c286e34e705b780a0226/GenuineIntel/GenuineIntel00A0652_CometLake_CPUID1.txt) | Not captured | `0x88372800` (702) | None |
| `0x000A0660` | [i7-10710U](https://github.com/InstLatx64/InstLatx64/blob/17be9a9793c306cf96f8c286e34e705b780a0226/GenuineIntel/GenuineIntel00A0660_CometLake_CPUID1.txt) | Not captured | `0x883D2800` (690) | None |

Every capture reports `CPUID.06H:EAX[0]` set and the hybrid bit clear.

## Synthetic acceptance fixtures

| Fixture | Expected behavior |
| --- | --- |
| Each listed signature, core DTS set, hybrid clear, one group and package, two cores with two logical processors each, with an unknown brand and any board, and DDR3 for `0x000506E3` | Two channels, one per physical core. No motherboard query. |
| Same, with package thermal management clear | Same result. |
| Each word pair of Observed readback | The decoded value of the table. |
| Target `0x05640000` and `0x00640000`, each with status `0x88300800` | 52 °C in both cases. |
| Status `0x88000800` with target `0x00640000` | 100 °C. |
| `0x000A0654`, `0x000506E2`, `0x000806E8` or a listed signature with core DTS clear or the hybrid bit set | No core topology query and no core MSR read under this scope. |
| `0x000506E3`, every populated module with type 24 | Core readings. An additional instance with `Capacity` 0 and another type does not matter. |
| `0x000506E3` with one populated module of type 26 (DDR4), 2 (unknown) or null, or with a failed or empty query | No core MSR read under this scope. Package and ACPI readings are unchanged. |
| `0x000506E3`: the first query fails, a later one reports only type 24 | No core MSR read until the second query completes, at least 30 s later; then core readings. |
| Any other listed signature with DDR4 or a failed memory query | Core readings. The memory query is not used. |
| One core faults, has bit 31 clear, a target of 49 or 121 °C, or a readout equal to the target | Only that core is Unavailable. Targets of 50 and 120 °C are accepted. |
| Pinned processor reports another signature | Neither MSR is read on it. Other cores continue. |
| Two packages, two active groups, changed topology or failed affinity restoration | The common whole-pass rules apply (S8). Package and ACPI readings stay independent. |

## Open questions

1. Non-blocking for #2514 Experimental core DTS: a lead-only fact may back an Experimental scope (ADR 0023), and the captures agree with it.
   The thermal chapters of S3 were not available to this author. They
   could replace S7 as the source for the U and Y lines they cover, and
   §5.1.5.2 of 332986-012 could do so for Skylake H. Comet Lake and Kaby
   Lake G need another primary source for the target field.
2. Non-blocking for #2514 Experimental core DTS: this path issues only reads.
   No specification update for Whiskey Lake U and Amber Lake Y was
   reviewed, and no source states which errata apply to Kaby Lake G. A
   product-specific sensor erratum there is not excluded.
3. Non-blocking for #2514 Experimental core DTS: the live register is checked on every read.
   No target word was found for `0x000806EB`, `0x000A0652` and
   `0x000A0660`, and no MSR capture at all for `0x000A0653`,
   `0x000A0661` and Kaby Lake G. A Linux report shows plausible core
   readings on one Kaby Lake G system, without raw words
   ([Kaby Lake-S](cpu-intel-kaby-lake-s-dts-msr.md), S11).
4. Non-blocking for #2514 Experimental core DTS: the captures show the registers, not the application.
   No reading was made through the HardwareVisualizer sensor service.
5. Non-blocking for #2514 Experimental core DTS: DDR4 systems with `0x000506E3` stay disabled.
   Most Skylake S systems use DDR4. The package reading uses the same
   kind of sensor and already publishes on them. Enabling the core
   readings there needs the maintainer to accept the error of SKL135 and
   SKW134 as an exception to the safety-gate rule of ADR 0031.
   The gate relies on the memory type that the firmware reports.

## Revision history

| Revision | Date | Change |
| --- | --- | --- |
| 1 | 2026-12-29 | Initial version. Adds eleven signatures without coverage and replaces the board gates for `0x000506E3`, which keeps a DDR3 safety gate, and `0x000906E9`. |
