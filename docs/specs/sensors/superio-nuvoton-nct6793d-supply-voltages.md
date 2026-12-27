# Spec: Nuvoton NCT6793D internally divided supply voltages and ranked Nuvoton voltage dispositions

| Field       | Value                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                |
| ----------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Revision    | 1                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                    |
| Status      | Implementation-ready (rev 1)                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                         |
| Scope       | Windows PawnIO `LpcIO` read-only voltages of three Super I/O supply pins whose divider is inside the chip (`AVSB`, `3VCC`, `3VSB`). Exact raw chip ID `0xD121` (NCT6793D) only, as Experimental. Every fact of the scope comes from the NCT6793D vendor datasheet. Values are the voltage at the chip pin. They are labelled with the vendor pin mnemonic and never with a motherboard rail name. Recorded but disabled: `VBAT` on `0xD121` (the datasheet states an update delay after the battery monitor is enabled but no monitor cycle time), `CPUVCORE`, `VIN0`–`VIN7`, `VTT`, unrecognized `0xD120`–`0xD127` versions, and every other Nuvoton ID. Ranks the Nuvoton parts already profiled in [`superio-nuvoton-nct67xx.md`](superio-nuvoton-nct67xx.md) by estimated installed base and gives each a disposition. Re-states the disposition of every other #2534 target from [`superio-nuvoton-nct6796d-supply-voltages.md`](superio-nuvoton-nct6796d-supply-voltages.md). Excludes limits, alarms, voltage or limit writes, calibration, fault diagnosis, board-specific resistor scaling and rail naming. |
| Issue phase | [#2534](https://github.com/shm11C3/HardwareVisualizer/issues/2534) (epic [#2510](https://github.com/shm11C3/HardwareVisualizer/issues/2510))                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                         |

Revision 1 is the second voltage slice of #2534. The first slice (S5)
enabled the four integrated-divider supply pins on NCT6796D `0xD421`.
This slice looks for the same facts on the next Nuvoton parts by
installed base: NCT6798D, NCT6799D, NCT6797D and NCT6795D. Nuvoton
publishes no datasheet for any of them, and none could be retrieved
(S7). The highest-ranked profiled part whose own vendor datasheet could
be obtained and pinned is NCT6793D (S1).

S1 gives NCT6793D the same supply-pin facts as the NCT6796D datasheet:
the pins, the 34 kΩ / 34 kΩ divider, the 8 mV code, the bank 4
locations and the monitor gates. S1 differs from the NCT6796D datasheet
in one fact that the S5 freshness rule needs. It states that the `VBAT`
reading updates one monitor cycle after the battery monitor is enabled,
but it states no cycle time. The S5 704 ms interval is twice the
NCT6796D cycle time, so it has no basis in S1, and this document does
not reuse the S5 freshness rule. It defines its own
[publication rule](#publication-rule) for the three supplies, which the
datasheet gives no update delay. `VBAT` stays disabled on `0xD121`.

The slice extends the existing `0xD121` Experimental transaction of
[`superio-nuvoton-nct67xx.md`](superio-nuvoton-nct67xx.md) (S2) by one
bank 0 gate read and three bank 4 value reads. It does not change any
temperature or fan behavior of that document.

## Sources

| ID  | Source                                                                                                                                                                                                                                                                                                                                               | Notes                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                     |
| --- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| S1  | Nuvoton, _NCT6793D Nuvoton LPC I/O_ datasheet, Revision 1.0, publication release date June 29, 2015, 451 PDF pages; distributor-hosted copy `https://datasheet.octopart.com/NCT6793D-Nuvoton-datasheet-180934321.pdf`, fetched 2026-11-29, SHA-256 `8e00252acaade5ebb874d20fd0dd4661ed8be48d6d8bdbca694bd2a2445d1b30`. Printed page = PDF page − 15. | Primary. Vendor document; the copy is hosted by a distributor, not on nuvoton.com (see Open questions). Pins (printed pages): hardware-monitor pins §5.6 pp. 11–12; power pins §5.12 pp. 16–17; hardware-monitor overview (fourteen analog voltage inputs, six of them internal) §8.1 p. 53; LPC access, index/data pair and bank register §8.3 pp. 53–54 (Figure 8-1, bank 4 `80h`–`8Eh`, p. 54); analog inputs §8.5 p. 56; internal and external dividers §8.5.1 p. 57; voltage data format §8.5.2 p. 57; voltage reading locations and the bank 0 `0xBD` note §8.5.2.1 p. 57; address/data port offsets and the read-only base §9 p. 89; Configuration Register bank 0 index `0x40` §9.18 pp. 98–99; read-clear Interrupt Status registers §9.19 p. 99, §9.20 p. 99, §9.23 p. 101, §9.197 p. 157, §9.247 p. 173; bank 4 `0x42` voltage warning status (read only) §9.193 p. 156; Bank Select Register index `0x4E` §9.28 p. 103; VBAT Monitor Control Register bank 0 index `0x5D` §9.32 p. 105; bank 4 Value RAM `0x80`–`0x96` §9.214 pp. 163–164; global default table and the CR21 version note p. 312; global `CR20`/`CR21` chip ID pp. 318–319 and the package sub-ID note p. 319; global `CR28` bit 4 p. 325; Logical Device B `CR30`, `CR60/61` §24.11 p. 373; ordering information §28 p. 433. |
| S2  | [`superio-nuvoton-nct67xx.md`](superio-nuvoton-nct67xx.md) revision 10                                                                                                                                                                                                                                                                               | Clean-room source for the `0xD121` profile this document extends: the split between the discovery attempt (steps 1–7 and 11) and the sample transaction on the cached path (steps 8–10), the read-only `CR28` bit 4 lock gate, LDN B activation and base discovery, `ioctl_find_bars` ordering, normal-HM index/data ports, bank 4 selection, the abort rule, the input identity and ordering rule, and configuration-mode exit. Its `0xD121` row is a lead-only Experimental row; see [Validation outcome](#validation-outcome) for what this document takes from it. S2 also supplies the earlier datasheet source hunt (its S8) and the lead statement that Nuvoton supplies these datasheets on request (its S13), both cited only for dispositions.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                  |
| S3  | [`superio-access.md`](superio-access.md) revision 5 (its revision 4 transport facts unchanged) and [`pawnio-interface.md`](pawnio-interface.md) revision 9, `LpcIO` section                                                                                                                                                                          | Clean-room transport sources: Nuvoton configuration keys, slot mapping, PawnIO `LpcIO` calls and the caller-held `Global\Access_ISABUS.HTP.Method` mutex.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                 |
| S4  | [ADR 0011](../../adr/0011-experimental-sensor-enablement.md), [ADR 0023](../../adr/0023-copyleft-derived-facts-for-experimental-scopes.md), [ADR 0031](../../adr/0031-runtime-sensor-gates-follow-hardware-mechanism.md)                                                                                                                             | Project policy: Experimental enablement with plausibility gates; lead-only facts confined to Experimental rows; runtime gates limited to mechanism and safety gates. No hardware facts.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                   |
| S5  | [`superio-nuvoton-nct6796d-supply-voltages.md`](superio-nuvoton-nct6796d-supply-voltages.md) revision 2                                                                                                                                                                                                                                              | Repository specification of the first #2534 slice. Used for the label and description policy, the decode rule for the codes `0x00` and `0xFF`, the failure rule, the implementation model requirements, the 5 s gap value and the dispositions of every #2534 target outside the Nuvoton Super I/O table. Its freshness rule is compared, not reused. No hardware fact of this document comes from S5.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                    |
| S6  | [`superio-access.md`](superio-access.md) revision 5, [Terms](superio-access.md#terms) and [Rules](superio-access.md#rules) of the sampling-path rediscovery cadence                                                                                                                                                                                  | Project policy used by the read procedure and the publication rule: the terms discovery attempt, cached path, discarded path, sample transaction and monitoring session, and rule R1 (a discovery attempt is its own mutex-guarded transaction, never runs inside a sample transaction, and never runs while a path is cached). The service requests a motherboard reading at most every 1.6 s. Supplies no hardware fact.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                |
| S7  | Datasheet source hunt for this revision, 2026-11-29                                                                                                                                                                                                                                                                                                  | Negative official-public evidence. HTTP `HEAD` requests to `https://www.nuvoton.com/resource-files/<part>_Datasheet_<version>.pdf` and `https://www.nuvoton.com/export/resource-files/<part>_Datasheet_<version>.pdf` for NCT6791D, NCT6792D, NCT6793D, NCT6795D, NCT6797D, NCT6798D and NCT6799D with versions `V0_5`–`V1_5`, and for NCT6779D, NCT5532D, NCT6102D, NCT6106D, NCT5577D, NCT5567D and NCT6683D with versions `V0_1`–`V1_6`, returned no success. A second pass on the first path only added versions `V0_1`–`V0_4`, `V1_6`–`V2_0`, `V0_5_1`, `V0.6` and `V1.0` for the first seven parts and NCT6796D-E, NCT5585D and NCT6701D, with no success. The same request returned success for the NCT6796D datasheet URL that S5 pins, on both paths. Web searches found no vendor PDF of NCT6795D, NCT6797D, NCT6798D or NCT6799D; distributor pages for those parts offered no document or a generic stock sheet. They found S1, and a third-party document-sharing listing of an NCT6791D datasheet labelled Revision 1.11 (January 8, 2016), which was not retrieved as a file and is not pinned.                                                                                                                                                                                            |
| S8  | Nuvoton product page _LPC Super I/O for Desktop & Server — NCT6779D_, browser print dated 8/26/2013, distributor-hosted copy `https://datasheet.lcsc.com/datasheet/pdf/3d190050d64ab286166044ea5c504d04.pdf?productCode=C2614566`, fetched 2026-11-29, SHA-256 `0eb0ef60d961950192b3a6624dd020e14966ac2b764eee703c53bca7e65cde46`                    | Vendor page. Disposition only: the datasheet entry is "Request", and the page lists hardware-monitor voltage inputs without a register map.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                               |

S1 is the only source of any enabled fact. S5 and S6 supply project
policy and terms. S2 supplies the transaction this scope extends. S7
and S8 support dispositions only. No copyleft implementation was
consulted for this revision, and no fact in this document is lead-only.

## Validation outcome

Revision 1 proposes implementation-ready status for one Experimental
scope: three internally divided supply pins on exact raw ID `0xD121`.

- Identity. S1 p. 312 and pp. 318–319 give the global chip ID `CR20` =
  `0xD1` and `CR21` = `0x21`, so the raw ID is `0xD121`. S1 p. 312 states
  that the low digit of `CR21` is the IC version and names no other
  value.
- Measured net. S1 §5.12 pp. 16–17 defines `AVSB`, `3VCC` and `3VSB` as
  chip power pins. S1 §8.5 p. 56 names them, with `CPUVCORE`, `VBAT` and
  `VTT`, as the six internal signals connected to the power supplies.
  The reading is the voltage at a chip pin whose function the vendor
  defines.
- Scale. S1 §8.5.1 p. 57 states that `AVSB`, `VBAT`, `3VSB` and `3VCC`
  each pass through an integrated divider of two equal 34 kΩ resistors,
  so the ADC sees one half of the pin voltage. S1 §8.5.2 p. 57 gives
  8 mV per code. No board resistor enters this scale.
- Location. S1 §8.5.2.1 p. 57 and §9.214 p. 164 place the three readings
  at bank 4 `0x82`, `0x83` and `0x87`.
- Gates. S1 §9.18 p. 99 defines the monitor start and stop bits. They are
  read, never written.
- Transport. S2 already runs a lead-only Experimental temperature and fan
  profile on `0xD121`. This scope reuses that transaction. S1 states every
  discovery and access fact the voltage reads need: the chip ID
  (pp. 312, 318–319), `CR28` bit 4 as the HM I/O-space lock enable
  (p. 325), LDN B `CR30` bit 0 and the `CR60/61` base (p. 373), the
  index and data ports at base + 5 and base + 6 (p. 89) and the bank
  select register (p. 103). The voltage scope therefore depends on no
  lead-only fact. The S2 temperature and fan facts that are lead-only
  for `0xD121` are not used here. This scope only requires that the S2
  sample ran without an abort.
- Evidence state. No hardware dump of these registers exists for any
  `0xD121` board. The scope is Experimental under ADR 0011 (S4).

## Detection

### Runtime gates

| Condition                                                                                                                                                                   | Gate kind                                                                                                                   | Source                            |
| --------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------- | --------------------------------- |
| Raw chip ID `0xD121`, with every gate S2 applies to that profile: `CR28` bit 4 clear, LDN B `CR30` bit 0 set, a valid `CR60/61` base, and `ioctl_find_bars` after discovery | mechanism (chip identity and register map) and safety (HM I/O-space lock)                                                   | S1 pp. 312, 318–319, 325, 373; S2 |
| The S2 `0xD121` temperature and fan register set of the same sample was read without failure                                                                                | mechanism: the voltage reads continue an established normal-HM session and use its bank mechanism                           | S2                                |
| Bank 0 index `0x40` bit 0 (`START`) is `1`                                                                                                                                  | mechanism: `0` puts the part in standby                                                                                     | S1 §9.18 p. 99                    |
| Bank 0 index `0x40` bit 3 (`INT_Clear`) is `0`                                                                                                                              | mechanism: `1` stops monitoring until the bit is cleared                                                                    | S1 §9.18 p. 99                    |
| The current sample is not the first sample of its monitor run ([Publication rule](#publication-rule))                                                                       | mechanism: S1 states no update time after monitoring restarts, so the first observation of satisfied gates is not published | S1 §9.18 p. 99; S6                |

Board strings, BIOS versions and board vendor are not runtime conditions
for this scope. The measured net and scale are chip facts, so no board
identity selects a mechanism here (S4, ADR 0031).

### Scoped enablement

| Scope                                                                 | Status                                                                                                                                                                                                                                                                                                                                                    | Default enablement                                                            |
| --------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------- |
| `0xD121` `AVSB`, `3VCC`, `3VSB` supply-pin voltages                   | **Experimental.** Identity, measured net, divider, data format, register locations and gates all come from S1. There are no lead-only facts. No observed member: no `0xD121` board has a dump of bank 4 `0x80`–`0x8E` or bank 0 `0x40`.                                                                                                                   | Enabled as Experimental after the S2 `0xD121` sample, behind the gates above. |
| `0xD121` `VBAT` (bank 4 `0x88`)                                       | Candidate. S1 §5.12 p. 17 defines the pin, §8.5.1 p. 57 the one-half divider and §9.214 p. 164 the register. S1 §9.32 p. 105 states that after `EN_VBAT_MNT` changes from `0` to `1`, the reading updates after one monitor cycle, and the register default leaves the monitor disabled. S1 states no monitor cycle time, so no rule can bound the delay. | Disabled.                                                                     |
| `0xD121` `CPUVCORE` (bank 4 `0x80`)                                   | Candidate. S1 §8.5.1 p. 57 states that the pin reaches the ADC with no divider. Which board net drives it is a board fact.                                                                                                                                                                                                                                | Disabled.                                                                     |
| `0xD121` `VIN0`–`VIN7` (bank 4 `0x81`, `0x84`, `0x86`, `0x8A`–`0x8E`) | Unsupported. S1 §8.5.1 p. 57 requires an external divider for any input above 2.048 V; the resistor values and the connected net are board facts.                                                                                                                                                                                                         | Disabled.                                                                     |
| `0xD121` `VTT` (bank 4 `0x89`)                                        | Unsupported. S1 §5.12 p. 17 describes the pin as Intel CPU VTT power. S1 §8.5.1 p. 57 lists no integrated divider for it and states no direct path either.                                                                                                                                                                                                | Disabled.                                                                     |
| Unrecognized `0xD120`–`0xD127` versions                               | Candidate. S1 p. 312 states that the `CR21` low digit is the IC version but gives only `0x21`. Whether another version keeps the same voltage map is not stated.                                                                                                                                                                                          | Disabled.                                                                     |
| Every other raw chip ID, chip family or route                         | See [Disposition of #2534 targets](#disposition-of-2534-targets).                                                                                                                                                                                                                                                                                         | Disabled.                                                                     |

## Register map (facts)

### Bank selection (read-transaction plumbing)

| Address         | Name (vendor mnemonic)                      | Bits  | Meaning                                                                                                                                                                                                                              | Units / encoding   | Source              |
| --------------- | ------------------------------------------- | ----- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ | ------------------ | ------------------- |
| HM index `0x4E` | Bank Select Register, `BANKSEL3`–`BANKSEL0` | `3:0` | Bank number for the following banked reads. Data `0x00` selects bank 0; data `0x04` selects bank 4.                                                                                                                                  | Binary bank number | S1 §9.28 p. 103; S2 |
| HM index `0x4E` | `HBACS`                                     | `7`   | Selects the high or low byte of the vendor-ID register at index `0x4F`. Default `1`. That register is not read here, so the bit has no effect on this scope. Both bank values above write `0`, as the existing S2 bank 4 write does. | Boolean            | S1 §9.28 p. 103     |

### Gate register (bank 0, read only by this scope)

| Address       | Name (vendor mnemonic)          | Bits | Meaning                                                                                                       | Units / encoding      | Source             |
| ------------- | ------------------------------- | ---- | ------------------------------------------------------------------------------------------------------------- | --------------------- | ------------------ |
| Bank 0 `0x40` | Configuration Register, `START` | `0`  | `1` starts monitoring; `0` puts the part in standby. Register default `0x03` (`START` and `SMI# Enable` set). | Boolean               | S1 §9.18 pp. 98–99 |
| Bank 0 `0x40` | `INT_Clear`                     | `3`  | `1` disables the SMI# output and stops monitoring; monitoring resumes when the bit is cleared.                | Boolean               | S1 §9.18 p. 99     |
| Bank 0 `0x40` | `Initialization`                | `7`  | Writing `1` restores power-on defaults to some registers; the bit clears itself. Never written by this scope. | Self-clearing control | S1 §9.18 p. 99     |

Bank 0 `0x5D` is not read by this scope, because `VBAT` is disabled. S1
§9.32 p. 105 defines its bit 0 as `EN_VBAT_MNT` with default `0`, and
bits `6:1` as temperature sensor type selections.

### Voltage value registers (bank 4)

| Bank   | Register      | Vendor input                           | Pin function (S1 §5.6 pp. 11–12 for analog inputs, §5.12 pp. 16–17 for power pins) | Internal divider         | Read by this scope         | Source                                          |
| ------ | ------------- | -------------------------------------- | ---------------------------------------------------------------------------------- | ------------------------ | -------------------------- | ----------------------------------------------- |
| `0x04` | `0x80`        | `CPUVCORE`                             | Analog input for voltage measurement, 0 to 2.048 V                                 | None                     | No                         | S1 p. 12; §8.5.1, §8.5.2.1 p. 57; §9.214 p. 163 |
| `0x04` | `0x81`        | `VIN1`                                 | Analog input for voltage measurement, 0 to 2.048 V                                 | External only            | No                         | S1 pp. 12, 57, 164                              |
| `0x04` | `0x82`        | `AVSB`                                 | Analog +3.3 V power input that supplies all analog circuits                        | 34 kΩ / 34 kΩ (one half) | **Yes**                    | S1 pp. 17, 57, 164                              |
| `0x04` | `0x83`        | `3VCC`                                 | +3.3 V power supply for driving 3 V on the host interface                          | 34 kΩ / 34 kΩ (one half) | **Yes**                    | S1 pp. 17, 57, 164                              |
| `0x04` | `0x84`        | `VIN0`                                 | Analog input for voltage measurement, 0 to 2.048 V                                 | External only            | No                         | S1 pp. 12, 57, 164                              |
| `0x04` | `0x85`        | Reserved                               | —                                                                                  | —                        | No                         | S1 p. 164                                       |
| `0x04` | `0x86`        | `VIN4`                                 | Analog input for voltage measurement, 0 to 2.048 V                                 | External only            | No                         | S1 pp. 12, 57, 164                              |
| `0x04` | `0x87`        | `3VSB`                                 | +3.3 V standby power supply for the digital circuits                               | 34 kΩ / 34 kΩ (one half) | **Yes**                    | S1 pp. 16, 57, 164                              |
| `0x04` | `0x88`        | `VBAT`                                 | +3 V on-board battery for the digital circuits                                     | 34 kΩ / 34 kΩ (one half) | No (see Scoped enablement) | S1 pp. 17, 57, 105, 164                         |
| `0x04` | `0x89`        | `VTT`                                  | Intel CPU VTT power                                                                | Not stated               | No                         | S1 pp. 17, 56–57, 164                           |
| `0x04` | `0x8A`–`0x8E` | `VIN5`, `VIN6`, `VIN2`, `VIN3`, `VIN7` | Analog inputs for voltage measurement, 0 to 2.048 V                                | External only            | No                         | S1 pp. 12, 57, 164                              |
| `0x04` | `0x8F`        | Reserved                               | —                                                                                  | —                        | No                         | S1 p. 164                                       |

S1 gives no Value RAM byte a read side effect. The read-clear registers
of the hardware monitor are listed in [Safety notes](#safety-notes).

### Conversion facts

| Fact                                                                                                                                                                                                                                    | Source                    |
| --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------- |
| The ADC is 8 bits with 8 mV per code, so the input range is 0 to 2.048 V (256 × 8 mV). Every input must be held below 2.048 V by a divider; the power-supply inputs have internal resistors and the external pins need external ones.   | S1 §8.5 p. 56             |
| `AVSB`, `VBAT`, `3VSB` and `3VCC` each use an integrated divider of two 34 kΩ resistors, giving one half of the supply. For a 3.3 V supply the ADC input is 1.65 V; for the worst case of 10 % above, 3.63 V, the ADC input is 1.815 V. | S1 §8.5.1 p. 57           |
| The `CPUVCORE` pin feeds the ADC directly with no divider.                                                                                                                                                                              | S1 §8.5.1 p. 57           |
| Detected voltage = reading × 0.008 V. When the source was reduced by a divider, the detected voltage must be scaled accordingly.                                                                                                        | S1 §8.5.2 p. 57           |
| Bank 0 `0xBD` bits `7:6` hold the lowest two ADC bits, and S1 does not guarantee their accuracy. This scope does not read them.                                                                                                         | S1 §8.5.2.1 p. 57         |
| S1 gives no ADC conversion time, monitor cycle time or averaging statement.                                                                                                                                                             | S1 §8 pp. 53–88 (absence) |

### Comparison with the first slice (S5)

| Fact                                                      | NCT6796D (S5)                  | NCT6793D (S1) | Consequence                                                                                                      |
| --------------------------------------------------------- | ------------------------------ | ------------- | ---------------------------------------------------------------------------------------------------------------- |
| Supply pins with a 34 kΩ / 34 kΩ divider                  | `AVSB`, `VBAT`, `3VSB`, `3VCC` | Same          | Same decode                                                                                                      |
| Bank 4 `0x82`, `0x83`, `0x87`, `0x88`                     | `AVSB`, `3VCC`, `3VSB`, `VBAT` | Same          | Same registers                                                                                                   |
| Bank 0 `0x40` `START` and `INT_Clear`                     | Bits 0 and 3                   | Same          | Same gate                                                                                                        |
| Bank 0 `0x5D` bit 0 `EN_VBAT_MNT`, one-cycle update delay | Stated                         | Stated        | —                                                                                                                |
| Monitor cycle time                                        | About 352 ms                   | Not stated    | S5's 704 ms interval has no basis here; `VBAT` is disabled and the three supplies use the publication rule below |
| Bank 4 `0x85`                                             | `VIN8`                         | Reserved      | Not read in either scope                                                                                         |

## Read procedure and decode

### Sampling

S2 separates two transactions, and this scope keeps that split (S2
[Discovery procedure](superio-nuvoton-nct67xx.md#discovery-procedure);
S6 rule R1).

- **Discovery attempt.** S2 steps 1–7 and 11 for `0xD121`, unchanged:
  mutex, configuration entry, chip ID, `CR28` lock gate, LDN B, base,
  `ioctl_find_bars`, configuration exit and mutex release. It runs only
  while no path is cached, as its own ISA-mutex transaction under the S6
  rediscovery cadence. This scope adds no read to it.
- **Sample transaction.** Every sample on the cached `0xD121` path is
  one ISA-mutex transaction with no configuration-mode entry key or
  exit write. It runs the S2 sample steps and then the voltage steps
  below.

Steps of one sample transaction:

1. Acquire the ISA mutex as S2 step 1 requires, then run S2 steps 8–9
   for `0xD121` unchanged: normal-HM ports, bank 4 selection, and the
   bank 4 temperature and fan reads with the S2 abort rule. If S2
   aborts the sample, no voltage is read and all three voltages are
   unavailable for that sample. (S2)
2. Select bank 0: write index `0x4E`, then data `0x00`. (S1 p. 103)
3. Read bank 0 index `0x40`. If bit 0 is `0` or bit 3 is `1`, mark all
   three voltages unavailable (monitoring stopped) and go to step 5.
   (S1 p. 99)
4. Select bank 4: write index `0x4E`, then data `0x04`. Read `0x82`,
   `0x83` and `0x87`. Apply the [publication rule](#publication-rule) to
   every byte read, then go to step 6. (S1 pp. 57, 164)
5. Select bank 4 (write index `0x4E`, then data `0x04`), so that the
   transaction ends in the same bank state as the S2 sample. (S2)
6. Release the ISA mutex. The sample transaction issues no
   configuration-mode exit, because it entered none. (S2 step 11; S6
   R1)

Failure rule (as in S5). If any index write, bank-select data write
(`0x00` in step 2, `0x04` in steps 4 and 5) or data read in steps
2–5 fails, stop the voltage steps, so no byte is read from a bank whose
selection failed. Every byte already read successfully in that sample
still goes through the publication rule and the decode rules. Mark every voltage whose byte was not read successfully as
unavailable and identify the failed operation as experimental in the
diagnostic detail (S4). Attempt the step 5 bank 4 selection once, unless
the failed operation was that selection, and then continue with step 6.
The temperatures and fans that step 1 already read stay valid for that
sample. A voltage failure does not fail the device or the other inputs.

The gate bits are read on every sample. S1 gives `0x40` the Read/Write
attribute (p. 98), so firmware can change it at run time.

### Publication rule

S1 §9.18 p. 99 states that `INT_Clear` stops monitoring and that
monitoring resumes when the bit is cleared, and that `START` = `0` puts
the part in standby. S1 states no time for the Value RAM to update
after monitoring resumes, and no monitor cycle time at all (see
[Conversion facts](#conversion-facts)). A read-only sampler sees the
gate only when it reads it. The rule below is scope policy built on
those S1 facts. It needs no write and no wait, and it gives no time
bound.

- **Monitor run.** The sampler keeps one monitor run for its cached path
  (S6). A sample extends the run when its step 3 read succeeded with
  `START` = `1` and `INT_Clear` = `0`. Every other sample ends the run:
  an S2 abort, a failed bank 0 selection or `0x40` read, or a `0x40`
  read with a gate not satisfied. A failed value read in step 4 does not
  end the run, because the gate of that sample was observed.
- **Other run ends.** The run also ends when the cached path is
  discarded, when the monitoring session ends (S6), and when the `0x40`
  reads of two consecutive samples are more than 5 s apart on the
  sampler's monotonic clock. The 5 s value is the S5 policy value,
  adopted for consistency; it is not a chip fact. A discovery attempt
  runs only while no path is cached (S6 R1), so it never falls inside a
  run.
- **Run start.** The first sample that extends a run after the run
  ended, or after the path was cached, starts it.
- **Publication.** `AVSB`, `3VCC` and `3VSB` are published only in a
  sample that extends a run started by an earlier sample. A byte read in
  the sample that starts a run is not decoded. Its input is unavailable
  with the reason that the value update is pending. Diagnostics may keep
  the raw byte.
- **Consequence.** The first sample transaction on a newly cached path,
  and the first sample after any run end, publishes none of the three
  inputs. The next sample that extends the run publishes. At the S6
  service cadence of at most one reading every 1.6 s, at least one
  sample interval therefore separates the first observation of a
  running monitor from the first publication. A sampler must not wait
  inside the ISA mutex transaction to satisfy the rule.

### Decode

For each voltage byte read in step 4 that the publication rule allows:

- A raw byte `0x00` or `0xFF` is unavailable for that input. `0xFF` is
  the top code of the 8-bit range (S1 p. 56), so the pin voltage may be
  at or above full scale and is not known. `AVSB`, `3VCC` and `3VSB`
  power the operating chip (S1 pp. 16–17), so they cannot read 0 V while
  it monitors. (S1 pp. 16–17, 56–57; S5)
- Otherwise the pin voltage is raw × 16 mV: 8 mV per code (S1 §8.5.2
  p. 57) times the factor of 2 that reverses the integrated one-half
  divider (S1 §8.5.1 p. 57). The result is an exact whole number of
  millivolts from 16 mV (`0x01`) to 4064 mV (`0xFE`), so no rounding is
  needed in Core.
- Publish the value as the voltage at the chip's supply pin. Do not
  scale it further, compare it with a nominal, or classify it as within
  or outside tolerance. Diagnostics may keep the raw byte.

### Input identity and ordering

| Identity label | Register      | Description that may accompany the label |
| -------------- | ------------- | ---------------------------------------- |
| `AVSB`         | bank 4 `0x82` | Super I/O analog +3.3 V supply pin       |
| `3VCC`         | bank 4 `0x83` | Super I/O +3.3 V supply pin              |
| `3VSB`         | bank 4 `0x87` | Super I/O +3.3 V standby supply pin      |

- The identity label is the S1 pin mnemonic and is bound to one register
  in every revision. The labels and descriptions are the same as the S5
  labels for the same pins, so a consumer sees one identity per pin
  across both chips. The source is the chip label of the S2 `0xD121`
  row. (S1 pp. 16–17; S2; S5)
- Neither the label nor the description may be replaced by a motherboard
  rail name (for example a +3.3 V rail or a standby rail) unless a later
  revision adds board evidence that identifies that net.
- Order is register order: `AVSB`, `3VCC`, `3VSB`. A consumer that keys
  inputs by label may omit an unavailable input in a sample. A consumer
  that depends on list position reports an explicit unavailable slot at
  that position, as the S2 identity rule requires. If a later revision
  enables `VBAT` on `0xD121`, it is appended after `3VSB`. (S2)
- Voltage inputs are a separate kind from S2 temperatures and fans and
  never share their labels or positions.

### Implementation model requirements

The scope needs the voltage kind that S5
[Implementation model requirements](superio-nuvoton-nct6796d-supply-voltages.md#implementation-model-requirements)
records: a stable channel identity, a source chip label, a value with an
explicit unit at the chip pin, and per-input availability with a
reason. The raw code, the chip-pin voltage and a board rail name stay
separate facts. This document adds no model requirement.

### Synthetic cases for implementation review

All cases are synthetic fixtures, not hardware observations. Times are
monotonic `0x40` read times of consecutive sample transactions on one
cached path. A discovery attempt cached the path just before the sample
at 0 ms, and no discovery attempt runs while it stays cached. Unless a
case says otherwise, the case's sample extends a monitor run started by
an earlier sample.

| Case                            | Inputs                                                                                                                                                                | Expected result                                                                                                                                                                |
| ------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| Nominal                         | `0x40` = `0x03`; `0x82` = `0xCE`, `0x83` = `0xCF`, `0x87` = `0xD0`                                                                                                    | `AVSB` 3296 mV, `3VCC` 3312 mV, `3VSB` 3328 mV                                                                                                                                 |
| Range ends                      | a byte `0x01`; a byte `0xFE`                                                                                                                                          | 16 mV; 4064 mV                                                                                                                                                                 |
| Invalid codes                   | a byte `0x00`; a byte `0xFF`                                                                                                                                          | That input unavailable; the others unaffected                                                                                                                                  |
| First sample                    | Nominal bytes at 0 ms                                                                                                                                                 | All three unavailable, update pending; bytes not decoded                                                                                                                       |
| Second sample                   | Nominal bytes at 0 ms and at 1600 ms                                                                                                                                  | At 1600 ms all three decoded as in Nominal                                                                                                                                     |
| Close samples                   | Gates satisfied at 0 ms and 300 ms                                                                                                                                    | Unavailable at 0 ms; published at 300 ms (the rule counts samples and has no time bound)                                                                                       |
| Steady cached sampling          | Gates satisfied in sample transactions every 1600 ms from 0 ms to 60 000 ms                                                                                           | No discovery attempt and no configuration-mode entry or exit after 0 ms. The run starts at 0 ms and never ends. Unavailable at 0 ms; published in every sample from 1600 ms on |
| Path discarded and rediscovered | Gates satisfied at 0 ms and 1600 ms; the path is discarded after 1600 ms; a discovery attempt caches it again and its first sample is at 4000 ms, the next at 5600 ms | Published at 1600 ms. Unavailable at 4000 ms; published at 5600 ms                                                                                                             |
| Sampling gap                    | Gates satisfied at 0 ms, 1600 ms and 7600 ms                                                                                                                          | Published at 1600 ms; unavailable at 7600 ms (gap above 5 s, new run); published at the next sample                                                                            |
| Monitor stopped                 | `0x40` bit 0 = `0`, or bit 3 = `1`                                                                                                                                    | No value register read; all three unavailable; the run ends; temperatures and fans of the sample unchanged; bank 4 selected again                                              |
| Monitor restarted               | `0x40` bit 3 = `1` at 1600 ms; `0x40` = `0x03` at 3200 ms and 4800 ms                                                                                                 | Unavailable at 1600 ms and 3200 ms (new run); published at 4800 ms                                                                                                             |
| Partial failure                 | The bank 0 selection or the `0x40` read fails                                                                                                                         | All three unavailable with an experimental diagnostic; the run ends; temperatures and fans unchanged                                                                           |
| Late failure                    | The `0x87` read fails after `0x82` and `0x83` succeeded                                                                                                               | `AVSB` and `3VCC` keep their values; `3VSB` unavailable; the run does not end                                                                                                  |
| S2 abort                        | A temperature or fan read fails in S2 step 9                                                                                                                          | S2 aborts the sample; no voltage read; the run ends                                                                                                                            |
| `VBAT`                          | Any sample                                                                                                                                                            | Bank 0 `0x5D` and bank 4 `0x88` are not read; no `VBAT` input exists for `0xD121`                                                                                              |
| Other chip                      | Raw ID `0xD120`, `0xD122` or `0xD352`                                                                                                                                 | No voltage read by this document (`0xD421` is covered by S5)                                                                                                                   |

## Quirks

- The Value RAM update rate is not stated (S1). Samples can repeat a
  value.
- S1 §8.5.2.1 p. 57 places two extra low-order ADC bits in bank 0 `0xBD`
  bits `7:6` without an accuracy guarantee. The scope publishes the
  8-bit code only.
- A firmware that stops and restarts monitoring between two samples is
  not seen by a read-only sampler. See Open questions.

## Safety notes

- Writes in this scope are read-transaction plumbing only: normal-HM
  index writes and the bank selection writes `0x00` and `0x04` to index
  `0x4E` (S1 p. 103). Everything S2 writes is unchanged.
- Never write bank 0 `0x40`. Bit 7 restores register defaults, bit 0
  stops or starts monitoring, and bit 3 stops monitoring. (S1 p. 99)
- Never write bank 0 `0x5D`, any voltage limit (for example bank 0
  `0x2B`–`0x38` and bank 4 `0x23`–`0x28`), any SMI or alarm control, or
  any register outside the read set. (S1 pp. 98, 105, 154–156)
- Never read the read-clear interrupt status registers: bank 0 `0x41`
  and `0x42` (S1 p. 99) and `0x45` (p. 101); bank 4 `0x50` (p. 157);
  bank 5 `0x67` (p. 173). None of them is in the read set. Bank 4 `0x42`
  is read-only voltage warning status without a clear attribute
  (p. 156) and is not read either.
- Hold the ISA mutex for the whole transaction (S2, S3).

## Disposition of #2534 targets

#2534 defines its inventory as read-only voltage channels on already
supported or newly specified Super I/O and EC profiles. Each row is one
of three kinds: **Implemented scope**, **Evidenced existing coverage**,
or **Open follow-up**. An open follow-up stays tracked in #2534 until
the maintainer splits it out. A "candidate" has primary evidence located
but needs its own revision. "Unsupported" lacks the evidence named in
its last column. No enabled row rests on a lead-only fact.

### Nuvoton Super I/O (Windows PawnIO), ranked

The ranking orders the Nuvoton parts that S2 profiles by the project's
estimate of installed base among HardwareVisualizer's Windows desktop
users. Newer desktop generations rank higher. It is a planning order,
not a hardware fact. The disposition and its evidence are facts.

| Rank | Target                                                                                                              | Disposition                                         | Evidence and reason                                                                                                                                                                                                             | Unblock evidence                                                                                                                                                                                                                                                             |
| ---- | ------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 1    | NCT6798D `0xD429`, `0xD42B` and unrecognized `0xD428`–`0xD42F` versions                                             | Open follow-up (Unsupported)                        | No vendor datasheet could be retrieved (S7; S2 source S8). S2 records the lead statement that Nuvoton supplies the datasheet on request (S2 source S13). No primary voltage map, divider or gate statement exists for the part. | A Nuvoton NCT6798D datasheet; or a maintainer-accepted `0xD42x` dump of bank 0 `0x40`/`0x5D` and bank 4 `0x80`–`0x8E` with an independent measurement of the supply pins; or a maintainer decision to accept a lead-only voltage map under ADR 0023 for an Experimental row. |
| 2    | NCT6799D `0xD802` (Verified temperatures and fans in S2)                                                            | Open follow-up (candidate), unchanged from S5       | No datasheet (S7; S2 Open questions). Neither S2 dump record includes bank 4 `0x80`–`0x8E` bytes.                                                                                                                               | As in S5: a Nuvoton NCT6799D document, or a maintainer-accepted `0xD802` dump with an independent measurement of the supply pins.                                                                                                                                            |
| 3    | NCT6797D `0xD451` and unrecognized `0xD450`–`0xD457` versions                                                       | Open follow-up (Unsupported)                        | No vendor datasheet could be retrieved (S7; S2 source S8).                                                                                                                                                                      | As rank 1, for NCT6797D.                                                                                                                                                                                                                                                     |
| 4    | NCT6795D `0xD352` and unrecognized `0xD350`–`0xD357` versions                                                       | Open follow-up (Unsupported)                        | No vendor datasheet could be retrieved (S7).                                                                                                                                                                                    | As rank 1, for NCT6795D.                                                                                                                                                                                                                                                     |
| 5    | NCT6796D `0xD421` `AVSB`, `3VCC`, `3VSB`, `VBAT`                                                                    | Implemented scope (Experimental), in S5             | S5, from the NCT6796D datasheet                                                                                                                                                                                                 | As stated in S5.                                                                                                                                                                                                                                                             |
| 5    | NCT6796D `0xD421` `CPUVCORE`, `VIN0`–`VIN8`, `VTT`; `0xD423` and unrecognized `0xD420`–`0xD427` versions            | Open follow-up, unchanged from S5                   | S5                                                                                                                                                                                                                              | As stated in S5.                                                                                                                                                                                                                                                             |
| 6    | NCT6793D `0xD121` `AVSB`, `3VCC`, `3VSB`                                                                            | **Implemented scope (Experimental), this document** | S1                                                                                                                                                                                                                              | A maintainer-accepted `0xD121` dump of bank 0 `0x40` and bank 4 `0x80`–`0x8E`, with an independent measurement of the same pins, graduates the row to Verified.                                                                                                              |
| 6    | NCT6793D `0xD121` `VBAT`                                                                                            | Open follow-up (candidate)                          | Pin, divider and register come from S1. S1 §9.32 p. 105 states a one-cycle update delay after the battery monitor is enabled and S1 states no cycle time.                                                                       | A Nuvoton statement of the NCT6793D monitor cycle time; or a maintainer-accepted dump taken across a firmware enable that shows when `0x88` updates; or a maintainer decision to adopt a policy interval for this chip without a stated cycle time.                          |
| 6    | NCT6793D `0xD121` `CPUVCORE`                                                                                        | Open follow-up (candidate)                          | Pin voltage defined, no divider (S1 p. 57); board net unknown                                                                                                                                                                   | A board schematic or vendor board document showing what drives the pin, or a maintainer-accepted dump with an independent measurement, per board design.                                                                                                                     |
| 6    | NCT6793D `0xD121` `VIN0`–`VIN7`                                                                                     | Open follow-up (Unsupported)                        | External dividers and nets are board facts (S1 p. 57)                                                                                                                                                                           | Per board design: resistor values and the connected net, or a maintainer-accepted dump with an independent reference.                                                                                                                                                        |
| 6    | NCT6793D `0xD121` `VTT`                                                                                             | Open follow-up (Unsupported)                        | The divider is not stated (S1 pp. 56–57)                                                                                                                                                                                        | A Nuvoton statement of the `VTT` input path.                                                                                                                                                                                                                                 |
| 6    | Unrecognized `0xD120`–`0xD127` versions                                                                             | Open follow-up (candidate)                          | S1 p. 312 names only `0x21` as the `CR21` value                                                                                                                                                                                 | A Nuvoton document or maintainer-accepted dump that ties another version to the same voltage map.                                                                                                                                                                            |
| 7    | NCT6791D `0xC803`, NCT6792D `0xC911`/`0xC913`, and unrecognized `0xC800`–`0xC807` and `0xC910`–`0xC917` versions    | Open follow-up (Unsupported)                        | No vendor datasheet on nuvoton.com (S7). A third-party listing of an NCT6791D Revision 1.11 datasheet was found but not retrieved or pinned (S7).                                                                               | A pinned vendor datasheet per part; for NCT6791D, a retrievable copy of the listed revision would allow a revision of this kind.                                                                                                                                             |
| 8    | NCT6779D range `0xC560`–`0xC567`                                                                                    | Open follow-up (Unsupported)                        | The vendor product page offers the datasheet on request only (S8); no copy was found (S7)                                                                                                                                       | A pinned vendor datasheet, or a maintainer-accepted dump with an independent reference.                                                                                                                                                                                      |
| 9    | NCT6796D-R / NCT5585D `0xD42A`, NCT6796D-S `0xD801`, NCT6701D `0xD806`, and unrecognized `0xD800`–`0xD807` versions | Open follow-up (Unsupported)                        | No vendor datasheet could be retrieved for any of these parts (S7).                                                                                                                                                             | A pinned vendor datasheet per part, or a maintainer-accepted dump with an independent reference.                                                                                                                                                                             |
| —    | NCT6776F/D `0xC330`–`0xC337`                                                                                        | Open follow-up (candidate), unchanged from S5       | S5                                                                                                                                                                                                                              | As stated in S5.                                                                                                                                                                                                                                                             |
| —    | NCT6775F/NCT6771F `0xB470`–`0xB477`; NCT6102D/NCT6104D/NCT6106D                                                     | Open follow-up (Unsupported), unchanged from S5     | S5                                                                                                                                                                                                                              | As stated in S5.                                                                                                                                                                                                                                                             |
| —    | NCT668x direct EC Space (MSI `0xD592`) on Windows                                                                   | Open follow-up (Unsupported), unchanged from S5     | S5                                                                                                                                                                                                                              | As stated in S5.                                                                                                                                                                                                                                                             |

### Other #2534 targets

This revision adds no evidence for any target outside the Nuvoton Super
I/O table. Each keeps the disposition, reason and unblock evidence of the
S5
[Disposition of #2534 targets](superio-nuvoton-nct6796d-supply-voltages.md#disposition-of-2534-targets)
table:

| Target (S5 table)                                                            | Disposition                                                    |
| ---------------------------------------------------------------------------- | -------------------------------------------------------------- |
| IT8728F `0x8728`                                                             | Open follow-up (candidate)                                     |
| IT8716F D and IT8718F                                                        | Open follow-up (candidate)                                     |
| IT8620E, IT8628E, IT8686E, IT8688E, IT8689E                                  | Open follow-up (Unsupported)                                   |
| IT8772E FX                                                                   | Open follow-up (candidate review)                              |
| IT8721F DX                                                                   | Open follow-up (Unsupported)                                   |
| Gigabyte secondary ITE controllers, IT8705F/AF, IT8783E/F, IT8720F           | Open follow-up (Unsupported)                                   |
| Fintek F71882 `0x0541` and F71889 `0x0723`                                   | Open follow-up (candidate)                                     |
| Other Fintek IDs                                                             | Open follow-up (Unsupported)                                   |
| Any Linux hwmon `inY_input` used as a rail reading                           | Open follow-up (Unsupported)                                   |
| MSI NCT6687D-family Linux endpoint                                           | Open follow-up (Unsupported)                                   |
| ASRock NCT6686D Linux endpoint                                               | Open follow-up (Unsupported)                                   |
| ASUS ROG CROSSHAIR VIII EC CPU core voltage                                  | Open follow-up (candidate)                                     |
| Gigabyte B850M AORUS ELITE WIFI6E ICE WMI endpoint                           | Evidenced existing coverage (no voltage channel on this route) |
| IT87 Linux routes on GA-B75M-D3H and TRX50 AI TOP                            | Open follow-up (Unsupported)                                   |
| LattePanda Sigma EC                                                          | Open follow-up (Unsupported)                                   |
| ASUS EC on Windows                                                           | Open follow-up (Unsupported)                                   |
| Corsair HXi/RMi PSU rail voltages                                            | Evidenced existing coverage (#2531)                            |
| Winbond W836xx Super I/O                                                     | Open follow-up (Unsupported)                                   |
| Per-board voltage descriptors in the comparison inventory                    | Open follow-up (Unsupported)                                   |
| ChromeOS EC, other embedded-controller boards and Gigabyte controller access | Open follow-up (Unsupported)                                   |
| IPMI                                                                         | Open follow-up (Unsupported)                                   |
| Linux hwmon reader                                                           | Open follow-up (Unsupported)                                   |

## Open questions

- Non-blocking for the #2534 NCT6793D slice: no hardware dump exists for
  any `0xD121` board, so the scope is Experimental. The graduation
  evidence is in the disposition table.
- Non-blocking for the #2534 NCT6793D slice: S1 is a distributor-hosted
  copy, not a file on nuvoton.com. Its title page, revision history
  (p. 435), page footers and register chapters are consistent with a
  Nuvoton datasheet, and its chip ID, lock bit, LDN B and bank layout
  agree with what S2 records for `0xD121` from leads. Its SHA-256 pins
  the copy that was read. A copy from Nuvoton with a different hash
  would need a re-check of the cited pages.
- Non-blocking for the #2534 NCT6793D slice: the publication rule gives
  no time bound. S1 states no update time after monitoring resumes and
  no monitor cycle time. The rule only guarantees that the gate was
  observed satisfied in two consecutive samples. Two samples less than
  one monitor cycle apart can publish a byte from before a restart. The
  `0x40` default has `START` set and `INT_Clear` clear (S1 p. 98), so
  monitoring runs from power-on unless firmware stops it. S1 states no
  Value RAM default, so a byte from before a restart is a conversion of
  the same pin only if monitoring ran long enough before it stopped; S1
  does not state this. The byte still passes the `0x00`/`0xFF` rule and
  is labelled only as a chip-pin voltage. A stop and restart that falls
  between two samples of a run is not seen, as in S5. A maintainer-accepted
  dump taken across a firmware stop and restart would show the update
  behaviour.
- Non-blocking for the #2534 NCT6793D slice: S1 §9.18 p. 99 does not say
  whether a firmware write of the `Initialization` bit resets the Value
  RAM. The default restore applies to "some registers". A byte read
  after such a write still passes the publication and decode rules.
- Non-blocking for the #2534 NCT6793D slice: S1 p. 319 mentions a sub-ID
  in bank 0 `0xF9` bit 3 that distinguishes a 128-pin from a 64-pin
  package. S1 documents only the 128-pin package, and its ordering
  information lists only that package (§28 p. 433, §29 p. 434). The scope
  does not read `0xF9`, because S1 gives that register no other
  definition. If a 64-pin part with the same chip ID exists, a later
  revision would gate on the bit.
- Non-blocking for the #2534 NCT6793D slice: S1 gives the divider as two
  nominal 34 kΩ resistors and states no accuracy for the divider or the
  ADC. Values are published without an accuracy claim.
- Non-blocking for the #2534 NCT6793D slice: S1 confirms facts that S2
  holds as lead-only for its `0xD121` temperature and fan row: chip ID,
  `CR28` lock, LDN B, port offsets and the bank 4 layout (S1 pp. 89, 103,
  163–164, 312, 318–319, 325, 373). Re-sourcing that row in S2 is a
  separate S2 revision. This scope uses S1 directly for the voltage
  reads and does not depend on S2's lead sources.
- Non-blocking for the #2534 NCT6793D slice: a board may put a filter
  between its supply net and a chip supply pin. The published value is
  the pin voltage, which S1 defines.

## Implementation-ready transition checklist

Revision 1 proposes the flip and meets the checklist in
[`README.md`](README.md#status-transition-draft--implementation-ready):

- no provenance marker remains; every enabled fact is pinned to an S1
  section and printed page, the transport facts are pinned to S2 and S3
  at implementation-ready revisions, and the publication rule takes only
  sampler lifetime terms from S6 and the 5 s value from S5, both at
  implementation-ready revisions;
- no fact is lead-only, and no copyleft source was consulted for this
  revision;
- every runtime gate is tagged mechanism or safety, no evidence identity
  is a gate, and the Scope rows are keyed by chip ID and input mechanism;
- the scoped-enablement table matches the evidence state: one
  Experimental row and disabled rows with stated reasons;
- every open question is annotated non-blocking for the #2534 NCT6793D
  slice; and
- the revision, status and revision history record the proposal, and
  the Current documents row in `README.md` is added with it.

## Provenance text for a clean-room implementation PR

```text
Implemented from docs/specs/sensors/superio-nuvoton-nct6793d-supply-voltages.md revision 1 (commit <sha>), limited to the 0xD121 AVSB, 3VCC and 3VSB supply-pin voltages, together with docs/specs/sensors/superio-nuvoton-nct67xx.md revision 10 (commit <sha>) for the 0xD121 transaction it extends, docs/specs/sensors/superio-access.md revision 5 (commit <sha>) for the sampler lifetime terms, and docs/specs/sensors/superio-nuvoton-nct6796d-supply-voltages.md revision 2 (commit <sha>) for the shared voltage model and decode policy.
No other external sensor documentation was used.
```

## Revision history

| Revision | Date       | Change                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                          |
| -------- | ---------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 1        | 2026-11-29 | Initial version for #2534. Proposes Implementation-ready status for one Experimental scope: `AVSB`, `3VCC` and `3VSB` supply-pin voltages on exact raw `0xD121` (NCT6793D), all from the NCT6793D datasheet Revision 1.0 (S1). The scope reads bank 4 `0x82`, `0x83` and `0x87` after the existing S2 `0xD121` temperature and fan sample, gated on bank 0 `0x40` `START`/`INT_Clear`. Decode is raw × 16 mV; `0x00` and `0xFF` are unavailable. Labels are the pin mnemonics, with no rail names. S1 states no monitor cycle time, so the S5 704 ms freshness rule is not reused: a publication rule withholds the first sample of each monitor run, and `VBAT` stays disabled because S1 states a post-enable update delay with no duration. Records the datasheet source hunt for NCT6798D, NCT6799D, NCT6797D, NCT6795D and the other profiled parts (S7, S8), ranks the S2 Nuvoton parts by estimated installed base with a disposition each, and carries every other #2534 disposition from S5 unchanged. |
