# Spec: Lenovo gaming notebook temperatures and fan RPM through firmware WMI on Windows

| Field | Value |
| --- | --- |
| Revision | 2 |
| Status | Implementation-ready (rev 2) |
| Scope | Experimental, read-only fan RPM and CPU and GPU temperature on Windows for Lenovo gaming notebooks (Legion, LOQ and related) through firmware classes in `root\WMI`. Route A uses `LENOVO_OTHER_METHOD.GetFeatureValue` when the firmware lists the fan features in `LENOVO_CAPABILITY_DATA_00`. Route B, for older firmware without them, uses the two read methods of `LENOVO_FAN_METHOD` when `LENOVO_FAN_TABLE_DATA` lists both fans. Setting any feature, fan curves, full speed, power limits, thermal modes, embedded controller access and Linux are out of scope. |
| Issue phase | [#2510](https://github.com/shm11C3/HardwareVisualizer/issues/2510) (no child issue yet) |

Lenovo publishes no documentation of this interface. Every interface fact
below is lead-only under
[ADR 0023](../../adr/0023-copyleft-derived-facts-for-experimental-scopes.md).

## Sources

| ID | Source | Notes |
| --- | --- | --- |
| S1 | Linux kernel documentation [`Documentation/wmi/devices/lenovo-wmi-other.rst` at v7.3](https://github.com/torvalds/linux/blob/v7.3/Documentation/wmi/devices/lenovo-wmi-other.rst), SHA-256 `94614a87c4b14846bb474ca0e96f996e34e24fac55a852dbfd39fe104de25b71` | **lead-only (copyleft)**: class definitions decoded from firmware (`LENOVO_OTHER_METHOD`, `LENOVO_CAPABILITY_DATA_00`, `LENOVO_FAN_TEST_DATA`), RPM rounded down to a multiple of an internal divisor |
| S2 | Linux at v7.3: [`wmi-other.c`](https://github.com/torvalds/linux/blob/v7.3/drivers/platform/x86/lenovo/wmi-other.c) SHA-256 `f47cbe92f3f8f61501ffc5fb9ed12a0cb756bd57b51ad5d84e6e830f8de49bb5`, [`wmi-capdata.c`](https://github.com/torvalds/linux/blob/v7.3/drivers/platform/x86/lenovo/wmi-capdata.c) `7d20cb33a76649996deef7b376d5ccedab86c6cd0f83290d6040351dc24f1b0a`, [`wmi-capdata.h`](https://github.com/torvalds/linux/blob/v7.3/drivers/platform/x86/lenovo/wmi-capdata.h) `c4406a1f1532c7e54e9446e7d004ff0c0bfa9a01df4106812d38dc10269e533e` | **lead-only (copyleft)**: feature ID layout, fan IDs 1 to 4, capability bits, divisor 100, fans without test data are hidden |
| S3 | [Lenovo Legion Toolkit](https://github.com/BartoszCichecki/LenovoLegionToolkit), commit `63c173024495bae37283e247f11953a09f79ba11`: `SensorsControllerV3.cs` SHA-256 `6525785c2b0e5a8d01f7238733a1f761008a4d7d0d4f43fa17e28d80d3e439f7`, `Enums.cs` `939146ebf0aa12ee493212c7fb626c1b4154e001b9504fa77b6c2e1ff0fc7f19`, `WMI.LenovoOtherMethod.cs` `b40021550cb7a351217025998f1826323f712c42d65d213d0abddd1761f51daa`, application manifest. Route B: `SensorsController.cs` `5d08f44fa7670912df0853c902858f7f8c26bdba9d0b561fecc7e1166c323b71`, `SensorsControllerV1.cs` `9524b807ab25b09049d94061be006b2f2ae06bd9038683eca09bf977deedcb0b`, `SensorsControllerV2.cs` `bf9d5aec7ef71637634300a3f94fb20770a4022f32c3e966ad8ea6b50709bfee`, `WMI.LenovoFanMethod.cs` `421824ababd9c4b173d7a3942a7b29f7656b8167cf98970a8dab96844dbb4232`, `WMI.LenovoFanTableData.cs` `ffba8c91e648852115f5f0c6d1f8eb71ff99abec0a93f66065a760631f8f27fc` | **lead-only (copyleft)**: a Windows program reads these feature IDs through this class in `root\WMI`; which fan is CPU and which is GPU; temperatures below 1 are treated as missing; it runs as administrator. Route B: it is tried only after route A, the two table row pairs that select it, method, parameter and result names, fan and sensor IDs |
| S4 | [Lenovo Legion Toolkit, community fork](https://github.com/LenovoLegionToolkit-Team/LenovoLegionToolkit), commit `ab16eb1b7972eee998cd845a7ca0b2c5c5e67997`: `Enums.cs` SHA-256 `2df5e6182ba96999a52135fabb697d3dba0542ed85ef8a8b2cb56f01ed3ac2d8`, `SensorsController.cs` `aab4eefefffc48f0f43fda2b4f577ab3efa1a5e4e465c629beb0b90a13980272` | **lead-only (copyleft)**: feature `0x04030004` as the system fan, use of these IDs on newer models |
| S5 | [LenovoLegionLinux](https://github.com/johnfanv2/LenovoLegionLinux), commit `cdff67be43fcc101720bbb7ed4fcf11ed1d70a9e`, `legion-laptop.c` SHA-256 `6c0ec1e5400c0794b2845eaa34557b1dd53eeb74086bac203ce17c60b983da92`, `docs/FEATURES_AND_TESTING.md` `b46b320363faad4d10684ca42684b2bb9ec01ad52e6cd8c330db4139ffedaa19` | **lead-only (copyleft)**: notes from the firmware tables of many models. They return the fan register × 100 for the fan IDs and the CPU and GPU temperature registers for the temperature IDs. One firmware returns fan 1 for both fan IDs. Feature `0x05010000` has different meanings. Route B: the same methods (IDs 7 and 8), fan IDs 0 and 1 and sensor IDs 3 and 4 with results in RPM and °C; firmware without the class, and one firmware whose method fails when it is evaluated |
| S6 | Microsoft, [*Windows Instrumentation: WMI and ACPI*](https://learn.microsoft.com/en-us/previous-versions/windows/hardware/design/dn614028(v=vs.85)) | Primary: Windows maps such classes to ACPI control methods through `Wmiacpi.sys`, and `Acpi.sys` executes them |
| S7 | [ADR 0029](../../adr/0029-windows-sensor-service.md) and the [IPMI specification](bmc-ipmi-system-interface.md) revision 1, section Windows transport | Repository policy: a privileged read runs in the LocalSystem sensor service; bounded waits and one outstanding call |

## Detection

Route A:

| Condition | Gate kind | Source |
| --- | --- | --- |
| Class `LENOVO_OTHER_METHOD` in `root\WMI` has an instance with `Active` = TRUE and defines `GetFeatureValue` | mechanism: the feature interface exists | S1, S3 |
| `LENOVO_CAPABILITY_DATA_00` has an instance whose `IDs` is the fan's feature ID and whose `Capability` has bits 0 and 1 set | mechanism: the firmware declares the fan valid and readable | S1, S2 |
| If `LENOVO_FAN_TEST_DATA` lists at least one fan, it lists this fan's ID | mechanism: the firmware's list of fitted fans | S1, S2 |
| At least one fan passes the rows above, before any temperature is read | mechanism: this generation of the interface | S3, S5 |
| Each value is in its admitted range | mechanism (plausibility), per channel | [ADR 0011](../../adr/0011-experimental-sensor-enablement.md) |

Route B, only when the discovery queries of route A succeeded and no fan
passed its gates. A missing class counts as a query without instances:

| Condition | Gate kind | Source |
| --- | --- | --- |
| Class `LENOVO_FAN_METHOD` in `root\WMI` has an instance with `Active` = TRUE and defines `Fan_GetCurrentFanSpeed` and `Fan_GetCurrentSensorTemperature` | mechanism: the older fan interface exists | S3, S5 |
| `LENOVO_FAN_TABLE_DATA` has instances for both rows of one pair, as `Sensor_ID`, `Fan_Id`: (3, 0) and (4, 1), or (0, 0) and (0, 1) | mechanism: the firmware lists a CPU fan 0 and a GPU fan 1 | S3 |
| Each value is in its admitted range | mechanism (plausibility), per channel | [ADR 0011](../../adr/0011-experimental-sensor-enablement.md) |

The product name, BIOS version and embedded controller ID never gate.

| Scope | Status | Default enablement |
| --- | --- | --- |
| Fan RPM, features `0x04030001` to `0x04030004` | Lead-only S1–S5: classes, feature IDs, capability bits, encoding, labels. S3 is a Windows program for model years 2021 to 2024. No observation through this application. | Experimental |
| CPU and GPU temperature, features `0x05040000` and `0x05050000` | Lead-only S3 and S5: the two feature IDs, their labels and the unit °C; S4 uses the same IDs. Lead-only S1 and S2: the class, its method and the capability bits. The fan gates, which must pass first, depend on S1 and S2 for the capability data, the fan IDs and the fan list. S1 and S2 do not list the two temperature IDs. No observation through this application. | Experimental |
| Feature `0x05010000` | Processor socket temperature, a constant 0 or another part, depending on the model (S4, S5). | Unsupported |
| Route B: CPU and GPU fan RPM and temperature through `LENOVO_FAN_METHOD` | Lead-only S3 and S5: class, methods, fan and sensor IDs, units. Lead-only S3 alone: the table row pairs and the order of the routes. No observation through this application. | Experimental |
| `LENOVO_FAN_METHOD` without one of the two row pairs | The fan numbering is not established. | Unsupported |
| Direct embedded controller access | The register map changes per model, and a wrong map gives false RPM (S5). | Unsupported |
| `SetFeatureValue` and every other method | Changes state. | Never called |

## Interface (facts)

`GetFeatureValue` takes one uint32 `IDs` and returns one uint32 `value`
(S1). A feature ID has four bytes, from the highest: device, feature,
mode, type (S2). Fans are device 4, feature 3, mode 0, and the type is the
fan ID.

| Feature ID | Reading | Label | Source |
| --- | --- | --- | --- |
| `0x04030001` | Fan 1, RPM | CPU fan | S2, S3, S5 |
| `0x04030002` | Fan 2, RPM | GPU fan | S2, S3, S5 |
| `0x04030003` | Fan 3, RPM | Fan 3 | S2 |
| `0x04030004` | Fan 4, RPM | System fan | S2, S4, S5 |
| `0x05040000` | CPU temperature, °C | CPU | S3, S5 |
| `0x05050000` | GPU temperature, °C | GPU | S3, S5 |

| Class | Property used | Meaning | Source |
| --- | --- | --- | --- |
| `LENOVO_CAPABILITY_DATA_00` | `IDs`, `Capability` (uint32) | One instance per feature. Bit 0: valid. Bit 1: readable. Bit 2: writable | S1, S2 |
| `LENOVO_FAN_TEST_DATA` | `NumOfFans` (uint32), `FanId` (uint32 array) | IDs of the fans that have test limits | S1 |

RPM values of route A are multiples of 100, because the firmware multiplies its
register by 100 (S1, S2, S5).

Route B (S3, S5). Each method takes one integer and returns one integer:

| Method of `LENOVO_FAN_METHOD` | Parameter | Result | Reading | Source |
| --- | --- | --- | --- | --- |
| `Fan_GetCurrentFanSpeed` | `FanID` = 0 | `CurrentFanSpeed` | CPU fan, RPM | S3, S5 |
| `Fan_GetCurrentFanSpeed` | `FanID` = 1 | `CurrentFanSpeed` | GPU fan, RPM | S3, S5 |
| `Fan_GetCurrentSensorTemperature` | `SensorID` = 3 | `CurrentSensorTemperature` | CPU temperature, °C | S3, S5 |
| `Fan_GetCurrentSensorTemperature` | `SensorID` = 4 | `CurrentSensorTemperature` | GPU temperature, °C | S3, S5 |

The integer types are those that the class declares on the machine. Set
the parameter by name and with the declared type.

## Read procedure and decode

1. Run every query and call in the LocalSystem sensor service, on a
   worker that is not an event loop. When the service is absent the
   channels are Unavailable. The app never elevates for this read
   (S3, S7).
2. Keep one outstanding query or call. If it takes longer than 5 s, the
   sample has failed. Start no new one until it has returned.
3. Discovery, once: read the instances of `LENOVO_CAPABILITY_DATA_00` and
   `LENOVO_FAN_TEST_DATA`, then apply the gates. A missing test data class
   counts as an empty list. Use at most the first `NumOfFans` entries of
   `FanId`, and never more than the array holds. When every query
   succeeded and no fan qualifies, read the instances of
   `LENOVO_FAN_TABLE_DATA` and apply the gates of route B. When a query
   fails, do not go on to route B. When neither route qualifies, try
   again no sooner than 10 min later.
4. A temperature feature is left out when the capability data lists its
   ID without bits 0 and 1 set. When the ID is not listed, it is read.
5. Sample at most every 2 s and only while readings are requested: one
   `GetFeatureValue` call per qualified feature, or the four calls of
   route B. If the calls of one sample together took longer than 500 ms,
   wait at least 10 s before the next sample. A failed call makes only that channel Unavailable.
6. Fan: admit 0 to 20 000 RPM. 0 is an Inactive Fan Reading. A larger
   value is omitted.
7. Temperature: admit 1 to 125 °C. Anything else, including 0,
   is Unavailable for that sample. The feature is read again in the next
   sample, because a 0 does not show that the sensor is absent.
8. The channel identity is the feature ID, or for route B the method and
   its argument. One machine uses one route; they are never mixed.
9. When three samples in a row fail completely, discard the discovery
   result and start again at step 3 after 10 min.

The cadence, bounds and value ranges are product policy.

## Quirks

- One firmware returns fan 1 for both fan IDs, so the GPU fan mirrors the
  CPU fan (S5, **lead-only (copyleft)**). Nothing in the data marks this.
  Equal values alone never hide a channel, because two fans often run at
  the same step of 100 RPM.
- Models without a discrete GPU report 0 for the GPU temperature (S5,
  **lead-only (copyleft)**). Step 7 leaves it Unavailable.

## Presentation constraints

Show the label with the source "Lenovo firmware". Never use a value as a
replacement for the CPU package or GPU temperature of another provider.

## Safety notes

- Route A calls only `GetFeatureValue`, and only with the six IDs above.
  Route B calls only the two methods of its table, and only with the four
  arguments there. An implementation keeps both lists as closed sets,
  because the same classes can set power limits and fan speed.
- Never call `SetFeatureValue`, `GetDataByCommand`, `GetDataByPackage`,
  another method of `LENOVO_FAN_METHOD`, or a method of
  `LENOVO_GAMEZONE_DATA` or the CPU and GPU method classes.
  `Fan_Set_FullSpeed`, `Fan_Set_MaxSpeed`, `Fan_Set_Table` and
  `Fan_SetCurrentFanSpeed` change the cooling.
- Each call runs firmware code (S6). Steps 2 and 5 bound the load.

## Synthetic fixture acceptance

All fixtures are synthetic. The method class of the route is present and
active unless stated. Cases name route B where it applies.

| Case | Expected result |
| --- | --- |
| Capability data: `0x04030001` = 7, `0x04030002` = 3; test data lists 1 and 2 | Two fans qualify. |
| `0x04030001` returns 2400, `0x05040000` returns 58 | CPU fan 2400 RPM, CPU 58 °C. |
| `0x04030002` returns 0 | GPU fan Inactive. |
| Capability `0x04030004` = 1, 2 or 4 | Not read. |
| Capability `0x04030003` = 7, test data lists 1 and 2 | Fan 3 not read. |
| Test data class missing, or `NumOfFans` 0 | Fans qualify by capability data alone. |
| `NumOfFans` 4 with a `FanId` array of 2 | Two IDs are used; no read beyond the array. |
| No fan qualifies in either route | No temperature is read; next discovery after 10 min. |
| Capability data lists `0x05050000` = 0 | GPU temperature not read. |
| `0x05050000` not listed; returns 0 three times, then 47 | Unavailable three times, then 47 °C. |
| `0x05040000` returns 0 or 130 | Unavailable. |
| `0x04030001` returns 65535 | Omitted. |
| Both fans return 2400 | Both published. |
| Call for one feature fails | Only that channel is Unavailable. |
| Class defines no `GetFeatureValue`; no table rows | No method is called; no channels. |
| Class defines no `GetFeatureValue`; discovery queries succeed; table rows (3, 0) and (4, 1) | Route B. |
| Call pending for 6 s | Sample failed; no other call while it is pending. |
| No fan qualifies in route A; table rows (3, 0) and (4, 1) | Route B. |
| No fan qualifies in route A; table rows (0, 0) and (0, 1) | Route B. |
| No fan qualifies in route A; table rows (3, 0) and (0, 1), or only (3, 0) | No channels. |
| A fan qualifies in route A; table rows (3, 0) and (4, 1) | Route A only. |
| `LENOVO_CAPABILITY_DATA_00` does not exist; table rows (3, 0) and (4, 1) | Route B. |
| Query of `LENOVO_CAPABILITY_DATA_00` fails for another reason | No route; next discovery after 10 min. |
| Route B: fan 0 returns 2350, sensor 3 returns 61 | CPU fan 2350 RPM, CPU 61 °C. |
| Route B: fan 1 returns 0, sensor 4 returns 0 | GPU fan Inactive; GPU temperature Unavailable. |
| Route B: all four calls fail in three samples in a row | Discovery again after 10 min. |

## Open questions

1. Non-blocking for #2510: every call is a listed read, and calls of this application never overlap.
   Whether the firmware method is safe when Lenovo Vantage calls it at the
   same moment is not recorded. S3 advises disabling Vantage because of
   conflicts between control functions, not because of reads.
2. Non-blocking for #2510: an unlisted temperature is only shown when it is plausible.
   Whether the capability data lists the temperature features is not
   recorded.
3. Non-blocking for #2510: a hidden fan is missing, never wrong.
   Some firmware may list readable fans without test data for them. S2
   hides these by default, and so does this document when test data exists.
4. Non-blocking for #2510: the channel is shown under the firmware's meaning.
   The label of fan 3 is not recorded. The model that mirrors fan 1 cannot
   be recognized.
5. Non-blocking for #2510: the implementation design decides placement.
   Whether these readings join the motherboard lists or get their own
   source group is not a hardware fact.
6. Non-blocking for #2510: the pairs only select which machines are read, and values outside the ranges are not shown.
   The meaning of `Sensor_ID` 0 in the second pair is not recorded. S3
   reads the same fan and sensor IDs for both pairs.

## Revision history

| Revision | Date | Change |
| --- | --- | --- |
| 1 | 2026-12-29 | Initial version, implementation-ready for the Experimental fan and temperature scopes. |
| 2 | 2026-12-29 | Add route B for older firmware: two read methods of `LENOVO_FAN_METHOD`, selected by the firmware's fan table rows. The gates, IDs and decode of route A are unchanged. |
