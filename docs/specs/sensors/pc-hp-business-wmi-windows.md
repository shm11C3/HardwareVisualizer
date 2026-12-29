# Spec: HP business PC temperatures and fan RPM through the HP BIOS WMI sensor class on Windows

| Field | Value |
| --- | --- |
| Revision | 2 |
| Status | Implementation-ready (rev 2) |
| Scope | Experimental, read-only temperatures and fan RPM on Windows from instances of `HPBIOS_BIOSNumericSensor` in the WMI namespace `root\HP\InstrumentedBIOS`, which HP business desktops, workstations and notebooks expose. The application reads instance properties by name. It calls no method, writes no property and subscribes to no event. Voltage, current, chassis intrusion, alarms, BIOS settings, HP consumer and gaming notebooks, and Linux are out of scope. |
| Issue phase | [#2510](https://github.com/shm11C3/HardwareVisualizer/issues/2510) (no child issue yet) |

HP documents the class, its namespace and its scaling rule. The firmware
of each machine decides which sensors exist and how they are named, so
the application lists what the machine reports and never assumes a
sensor.

## Sources

| ID | Source | Notes |
| --- | --- | --- |
| S1 | Hewlett-Packard, [*HP Client Management Interface* technical white paper](https://h20331.www2.hp.com/hpsub/downloads/cmi_whitepaper.pdf), document 399115-002, 07/2005, pp. 2, 7, 9–11, 22, 24 | Primary: namespace, numeric sensor properties and their meaning, value = `CurrentReading` × 10^`UnitModifier` in `BaseUnits`, a sensor's kind can be inferred from its units, `Enable` permission grants read access to a namespace. The paper writes the class name as `HP_BIOSNumericSensor`. Read through a text rendering of the PDF, so no file hash is recorded |
| S2 | Linux kernel documentation [`Documentation/hwmon/hp-wmi-sensors.rst` at v7.3](https://github.com/torvalds/linux/blob/v7.3/Documentation/hwmon/hp-wmi-sensors.rst), SHA-256 `a0d88fc968a7bc8f2685d1c317714adbc624a3c72bdc04ca50c0a43c07359da3` | **lead-only (copyleft)**: the class name `HPBIOS_BIOSNumericSensor`, an example fan entry (sensor type 12, base units 19, status 2, modifier 0), only temperature, fan and intrusion sensors seen in the field, inaccurate readings on some systems |
| S3 | Linux [`drivers/hwmon/hp-wmi-sensors.c` at v7.3](https://github.com/torvalds/linux/blob/v7.3/drivers/hwmon/hp-wmi-sensors.c), SHA-256 `b43f5a22393f76e4b20e1521e7a4f03f32b498961bcdb0ed175643219937531f` | **lead-only (copyleft)**: numeric codes of `SensorType`, `BaseUnits` and `OperationalStatus`, statuses treated as a fault or as not connected, temperature sensors that report the unit "Other", at most one read per second, limit of 32 instances |
| S4 | HP Support Community, [*Fan runs intermittently despite very low system load*](https://h30434.www3.hp.com/t5/Business-Notebooks/Fan-runs-intermittently-despite-very-low-system-load-and/td-p/8426687), July 9, 2022 | Independent Windows 10 observation on a ZBook Power 15.6 inch G8. A `wmic` query of the class in this namespace returned CPU Fan 2119, GPU Fan 2048, CPU Temperature 43, Discrete Graphics Temperature 25, Remote Temperature 42, Local Temperature 40, Battery Temperature 30. Units and access rights are not stated |
| S5 | James Seo, [`hwmon: add HP WMI Sensors driver`, v3](https://patchew.org/linux/20230424100459.41672-1-james@equiv.tech/), April 24, 2023 | **lead-only (copyleft)**: tested on Z420, EliteOne 800 G1 and Compaq Elite 8300 SFF; the CPU reading differed from the processor's own sensor by −6 °C and +8 °C on two of them |
| S6 | [ADR 0029](../../adr/0029-windows-sensor-service.md) and the [IPMI specification](bmc-ipmi-system-interface.md) revision 1, section Windows transport | Repository policy: a privileged read runs in the LocalSystem sensor service; bounded waits and one outstanding call |
| S7 | Linux kernel documentation [`Documentation/wmi/devices/msi-wmi-platform.rst` at v7.3](https://github.com/torvalds/linux/blob/v7.3/Documentation/wmi/devices/msi-wmi-platform.rst), SHA-256 `889e7fccfd86c610bc607c1a140ffa955c1fd6628638dac25240e2607bec87ed` | **lead-only (copyleft)**: MSI notebooks offer fan RPM through class `MSI_ACPI`; its firmware method is not safe for concurrent calls |
| S8 | Linux [`drivers/platform/x86/hp/hp-wmi.c` at v7.3](https://github.com/torvalds/linux/blob/v7.3/drivers/platform/x86/hp/hp-wmi.c), SHA-256 `25714f78328215ec89c25769e54d07e4a712b80e042f9daf50b021499e31262e` | **lead-only (copyleft)**: the two fan speed commands, their encodings, the list of boards that use the second one, the side effect of the fan count command |
| S9 | [OmenMon](https://github.com/OmenMon/OmenMon), commit `d89340e6d4dc9802b609390729b0bfaec05563e2`: `Hardware/Bios.cs` SHA-256 `9bffc37797a8c06446bdab8a407ef205b9c4eb01979aaa200962f8d7f05bb8d0`, `Hardware/BiosCtl.cs` `e897012ac440aa1b132a4d9fbd4dbe9faefda9469591342fa08bf735538b4a78` | **lead-only (copyleft)**: the Windows class, command `0x2D` as a fan level, a temperature command without a stated place |

## Detection

| Condition | Gate kind | Source |
| --- | --- | --- |
| Namespace `root\HP\InstrumentedBIOS` opens and class `HPBIOS_BIOSNumericSensor` exists | mechanism: the firmware sensor interface is present | S1, S2 (class name lead-only), S4 |
| `BaseUnits` and `SensorType` match a row of the Channel selection table | mechanism: selects quantity and conversion | S1, S3 (codes lead-only) |
| `OperationalStatus` is not one of the excluded codes | mechanism: the sensor's own validity state | S1, S3 (codes lead-only) |
| The converted value is in the admitted range | mechanism (plausibility), per channel | [ADR 0011](../../adr/0011-experimental-sensor-enablement.md) |

The computer model, BIOS version and `Win32_ComputerSystem` manufacturer
never gate.

| Scope | Status | Default enablement |
| --- | --- | --- |
| Windows, temperature and fan instances of the class | Primary S1: namespace, properties, scaling. Lead-only S2, S3: the class name, the numeric codes, the fault statuses and the "Thermal Index" rule. S4 observes the class name, namespace and plausible values on Windows on a ZBook Power G8. No observation through this application. | Experimental |
| Voltage and current instances | Never seen in the field (S2). | Unsupported |
| Chassis intrusion, `HPBIOS_PlatformEvents`, `HPBIOS_BIOSEvent` | Events, not readings. | Unsupported |
| BIOS setting classes and methods of this namespace | They change settings. | Never opened |
| HP machines without this class (consumer, OMEN, Victus) | Another firmware command interface, class `hpqBIntM` in `root\wmi`. Lead-only S8, S9: fan speed has two read commands with different encodings, `0x11` and `0x2D`. Linux chooses between them by the baseboard name, which is an evidence identity and never gates (ADR 0031). No mechanism-based selector is known. The interface is not safe to probe: a command that looks like a read, the fan count `0x10`, can change fan control (Open question 7). The place that its temperature command measures is not recorded. | Unsupported |
| MSI notebooks, class `MSI_ACPI` | Lead-only S7: the firmware method is not safe for concurrent calls, and Windows offers no lock shared with MSI Center. | Disabled (safety) |

## Class properties (facts)

| Property | Type | Meaning | Source |
| --- | --- | --- | --- |
| `Name` | string | Sensor name chosen by the firmware | S1, S4 |
| `SensorType` | uint32 | Kind of sensor | S1 |
| `OperationalStatus` | uint32 | Status of the sensor | S1 |
| `BaseUnits` | uint32 | Unit before the modifier | S1 |
| `UnitModifier` | sint32 | Power of ten applied to the unit | S1 |
| `CurrentReading` | uint32 | Current value | S1 |

Two variants of the class exist with a different property order (S3).
Reading by name makes the difference irrelevant. Properties not in the
table are not requested.

### Channel selection

| `SensorType` | `BaseUnits` | Published as | Source |
| --- | --- | --- | --- |
| 2 (Temperature) | 2 (°C), 3 (°F) or 4 (K) | Temperature | S1; codes S3 |
| 2 (Temperature) | 1 (Other), and `Name` contains `Thermal Index` | Temperature, taken as °C | S3 |
| 12 (Air Flow) or 5 (Tachometer) | 19 (RPM) | Fan RPM | S1 (kind follows from the unit); codes S3 |
| Any other combination | — | Not published | — |

Known fans report type 12, not 5 (S2, S3). Type 5 with the unit RPM is
accepted because S1 lets the unit decide.

### Excluded status codes

`3`, `4`, `5`, `6`, `7`, `12`, `13`, `14`, `16`, `20` and `23` make a
channel Unavailable (S3): degraded, stressed, predictive failure, error,
non-recoverable error, no contact, lost communication, aborted,
and supporting entity in error. 20 and 23 are excluded as a precaution
(Open question 6). Every other code is accepted, because `2` (OK) is the
only healthy code observed and S1 defines states such as "Unknown".

## Read procedure and decode

1. Run every query in the LocalSystem sensor service, on a worker that is
   not an event loop. When the service is absent the channels are
   Unavailable. The app never elevates for this read (S6).
2. Select only the properties of the table from
   `HPBIOS_BIOSNumericSensor`. Take at most 32 instances.
3. Keep one outstanding query. If it takes longer than 5 s, the sample has
   failed. Start no new query until it has returned.
4. Query at most every 2 s and only while readings are requested. If a
   query took longer than 500 ms, wait at least 10 s before the next one.
   A missing namespace or class is checked again no sooner than 10 min
   later.
5. For each instance apply the selection and status tables, then convert
   without intermediate rounding: value = `CurrentReading` ×
   10^`UnitModifier`. A `UnitModifier` outside −6 to 6 omits the channel.
   Convert °F with (value − 32) × 5 / 9 and K with value − 273.15.
6. Temperature: admit above 0 °C and up to 125 °C. A result of exactly
   0 °C or a value outside the range is Unavailable.
7. Fan: admit 0 to 20 000 RPM, rounded to a whole number. 0 is an Inactive
   Fan Reading. A larger value is omitted.
8. The channel identity is `Name`. When two instances of one quantity
   have the same `Name`, omit both, because the class has no other
   property that identifies an instance (S3). An empty `Name` omits the
   channel.

The cadence, bounds and value ranges are product policy.

## Presentation constraints

- Show the firmware's `Name` with the source "HP BIOS". Never relabel a
  value as the CPU package or GPU temperature of another provider, and
  never use it as a replacement for one. S5 shows offsets of several
  degrees against the processor's own sensor.
- A PC fan can also be visible through a Super I/O provider. Both remain
  separate, labelled readings.

## Safety notes

- Reading instance properties is the only operation. No `SetBIOSSetting`
  or other method is called, no property is written, no event is
  consumed. Consuming an event would not be neutral: other HP software
  uses the same event class.
- Each query runs firmware code. The cadence in steps 3 and 4 bounds the
  load, and S3 limits itself to one read per second.

## Synthetic fixture acceptance

All fixtures are synthetic. Unlisted properties are status 2, modifier 0.

| Case | Expected result |
| --- | --- |
| `CPU Fan`, type 12, units 19, reading 2119 | Fan `CPU Fan` 2119 RPM. |
| `CPU Temperature`, type 2, units 2, reading 43 | Temperature 43 °C. |
| Type 2, units 2, modifier −1, reading 435 | 43.5 °C. |
| Type 2, units 3, reading 104 | 40 °C. |
| Type 2, units 4, modifier −1, reading 3132 | 40.05 °C. |
| `CPU Thermal Index`, type 2, units 1, reading 40 | 40 °C. |
| `CPU Load`, type 2, units 1, reading 40 | Not published. |
| Fan reading 0, status 2 | Fan Inactive, 0 RPM. |
| Fan reading 0, status 12 | Unavailable, not 0 RPM. |
| Temperature reading 0, or 126 | Unavailable. |
| Status 20 or 23 | Unavailable. |
| Two instances named `Rear Fan` | Both omitted; others unaffected. |
| Modifier 9 | Channel omitted; others unaffected. |
| Type 3, units 5 (volts) | Not published. |
| Class absent | No channels, no error shown; next check after 10 min. |
| Query pending for 6 s | Sample failed; no second query while it is pending. |
| Query took 700 ms | Next query no sooner than 10 s later. |

## Open questions

1. Non-blocking for #2510: a denied query leaves the channels Unavailable.
   Whether a standard user can read the namespace is not recorded. The
   service runs as LocalSystem, so the answer only decides whether a
   later revision could read without the service.
2. Non-blocking for #2510: S4 shows the name used on Windows.
   S1 prints the class name without `BIOS` in the prefix. The name of S2
   and S4 is used and no other name is tried.
3. Non-blocking for #2510: the value is shown under the firmware's own name.
   A graphics temperature may be a placeholder while the GPU sleeps. S4
   shows 25 °C beside a 43 °C processor. No property marks it.
4. Non-blocking for #2510: a zero is hidden, never shown as a temperature.
   Whether firmware uses 0 for "no value" on temperature sensors is not
   recorded.
5. Non-blocking for #2510: the implementation design decides placement.
   Whether these readings join the motherboard lists or get their own
   source group is not a hardware fact.
6. Non-blocking for #2510: both codes only hide a reading.
   S3 reads the codes 20 and 23 as "completed" (17) added to degraded (3)
   or error (6). S1 reserves these values and does not define them that
   way.
7. Non-blocking for #2510: the interface `hpqBIntM` stays Unsupported, and no command of it is sent.
   According to S8 (**lead-only (copyleft)**), the fan count command
   `0x10` also puts some notebooks into a user-defined thermal and fan
   state, which ends 120 s later. Which models do this, and whether the
   fan speed commands `0x11` and `0x2D` are free of side effects on every
   model, is not verified.

## Revision history

| Revision | Date | Change |
| --- | --- | --- |
| 1 | 2026-12-29 | Initial version, implementation-ready for the Experimental temperature and fan scope. |
| 2 | 2026-12-29 | Record why HP consumer, OMEN and Victus notebooks stay Unsupported. The scope, gates and read procedure are unchanged. |
