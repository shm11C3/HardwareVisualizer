# Spec: ASUS notebook fan RPM and temperatures through the ASUS system driver on Windows

| Field | Value |
| --- | --- |
| Revision | 1 |
| Status | Implementation-ready (rev 1) |
| Scope | Experimental, read-only fan RPM (CPU, GPU, middle) and CPU and GPU temperature on Windows, from the read method `DSTS` of the ASUS firmware control interface. The application calls it through the device `\\.\ATKACPI` of the ASUS driver that is already installed. Setting any device state, fan curves, performance modes, battery, lighting, GPU switching, installing or starting an ASUS component, embedded controller access and Linux are out of scope. |
| Issue phase | [#2510](https://github.com/shm11C3/HardwareVisualizer/issues/2510) (no child issue yet) |

ASUS publishes no documentation of this interface. Every interface fact
below is lead-only under
[ADR 0023](../../adr/0023-copyleft-derived-facts-for-experimental-scopes.md).

## Sources

| ID | Source | Notes |
| --- | --- | --- |
| S1 | [G-Helper](https://github.com/seerge/g-helper), commit `ddece35f5cb3b19b46ad88db1e06d3db036f511f`: `app/AsusACPI.cs` SHA-256 `a3cbe7269f168eb27c3d369c46d2cf7436247d31cd3d35fba9bfec0dfb66d9a1`, `app/HardwareControl.cs` `53ea2f8c4927eeac1b1d0cec39d5cb8dbd236f4320122ea1d0d8ff027c7dd6b5`, `app/app.manifest` `17eaa5cde26cea11eaf9f405729420cb82821de3fcb5c8c5ed825403b7c7372a` | **lead-only (copyleft)**: a Windows program for ASUS notebooks. Device name, open mode, control code, buffer layout, method and device IDs, decode, limits for absent values, at most one CPU temperature read every 2 s. It does not request elevation |
| S2 | Linux at v7.3: [`asus-wmi.c`](https://github.com/torvalds/linux/blob/v7.3/drivers/platform/x86/asus-wmi.c) SHA-256 `2fd68441ebeddb436f60abe6334887c5d1f92be0d9b45be2706ed6ed60caf123`, [`asus-wmi.h`](https://github.com/torvalds/linux/blob/v7.3/include/linux/platform_data/x86/asus-wmi.h) `c5b861725b9bc842c8f55b3215e4c173a7b350e95bdd05b319eb823e49f26f99`, [`asus-nb-wmi.c`](https://github.com/torvalds/linux/blob/v7.3/drivers/platform/x86/asus-nb-wmi.c) `b04039af639a2c5e828801cac7bb8b8d3aff7243dedf24b631c1aa9ad0f1b600` | **lead-only (copyleft)**: the same firmware method and fan device IDs through another path, presence bit, codes for an unsupported request, fan value in the low 16 bits × 100 RPM, one model whose CPU fan interface is ignored. It does not list the two temperature IDs |
| S3 | Microsoft Learn, [Defining I/O control codes](https://learn.microsoft.com/en-us/windows-hardware/drivers/kernel/defining-i-o-control-codes) | Primary: the bit fields of a control code |
| S4 | [Lenovo gaming notebook specification](https://github.com/shm11C3/HardwareVisualizer/blob/6fd56a87dde8326b642fecf7df1acaf41aa41050/docs/specs/sensors/pc-lenovo-gaming-wmi-windows.md) revision 1, section Read procedure and decode | Repository procedure for firmware calls: one outstanding call, time limits and retry delays |

## Detection

| Condition | Gate kind | Source |
| --- | --- | --- |
| The device `\\.\ATKACPI` exists and opens | mechanism: the ASUS control interface is present | S1 |
| The value that `DSTS` returns for a device ID has the presence bit `0x00010000` and is not `0xFFFFFFFF` or `0xFFFFFFFE` | mechanism: the firmware's own presence bit, per channel | S1, S2 |
| The decoded value is in the admitted range | mechanism (plausibility), per channel | [ADR 0011](../../adr/0011-experimental-sensor-enablement.md) |

The manufacturer, product name, BIOS version and driver version never
gate.

| Scope | Status | Default enablement |
| --- | --- | --- |
| CPU fan `0x00110013`, GPU fan `0x00110014`, middle fan `0x00110031` | Lead-only S1 and S2: IDs, method, presence bit, encoding, labels. Lead-only S1: device, control code, buffers. No observation through this application. | Experimental |
| CPU temperature `0x00120094`, GPU temperature `0x00120097` | Lead-only S1 alone: the two IDs, their labels, the unit °C, device, control code, buffers. Lead-only S1 and S2: method and presence bit. No observation through this application. | Experimental |
| Thermal value `0x00110011` | Linux lists it in tenths of a kelvin; the measured place is not recorded (S2). | Unsupported |
| Firmware that answers only the older fan method `AGFN` | Another argument layout; Linux finds no speed in manual mode (S2). | Unsupported |
| WMI class `AsusAtkWmi_WMNB` in `root\wmi` | S1 uses it only to set states. The parameters of its read method are not recorded. | Unsupported |
| ASUS motherboard EC sensors | Another firmware interface, see the [ASUS EC transport record](ec-asus-windows-transport.md). | Not this document |
| `DEVS`, `INIT`, `WDOG`, the event control codes and every other device ID | Change state, or are not needed. | Never called |

## Interface (facts)

| Item | Value | Source |
| --- | --- | --- |
| Open | `CreateFile` on `\\.\ATKACPI` with `GENERIC_READ` and `GENERIC_WRITE`, share read and write, `OPEN_EXISTING` | S1 |
| Control code | `0x0022240C` for every firmware method; the method is selected in the input buffer | S1 |
| Input buffer, 16 bytes | Four little-endian uint32: method ID, length of the arguments (8), device ID, 0 | S1 |
| Output buffer, 16 bytes | Bytes 0 to 3: result, little-endian uint32 | S1 |
| Read method | `DSTS`, `0x53545344` | S1, S2 |

The control code has the access field `FILE_ANY_ACCESS` and the buffered
transfer method (S3). The handle's access therefore does not separate
reading from setting. Only the method ID in the input buffer does.

| Device ID | Reading | Decode when the presence bit is set | Source |
| --- | --- | --- | --- |
| `0x00110013` | CPU fan | Low 16 bits × 100 RPM | S1, S2 |
| `0x00110014` | GPU fan | Low 16 bits × 100 RPM | S1, S2 |
| `0x00110031` | Middle fan | Low 16 bits × 100 RPM | S1, S2 |
| `0x00120094` | CPU temperature | Result − `0x00010000`, in °C | S1 |
| `0x00120097` | GPU temperature | Result − `0x00010000`, in °C | S1 |

## Read procedure and decode

1. Run the calls in the application process, on a worker that is not an
   event loop. No elevation is needed (S1). When the open fails, all
   channels are Unavailable; try again no sooner than 10 min later.
2. Open the device exactly as in the Interface table. Do not install,
   start or configure an ASUS component to make the open succeed.
3. Build every input buffer from the constant method ID `DSTS` and one of
   the five device IDs above. No other value can reach the buffer.
4. Set the output buffer to zero before each call. A call that fails gives
   no value for that channel in this sample.
5. Keep one outstanding call. If it takes longer than 5 s, the sample has
   failed. Start no new one until it has returned.
6. Discovery: call each of the five IDs. A channel exists when its
   result passes the presence gate, and stays until step 12. When no ID
   passes, close the handle and try again no sooner than 10 min later.
   When only some pass, keep sampling those and call each other ID again,
   once every 10 min, because a failed call or a missing presence bit can
   be temporary. These calls follow step 5.
7. Sample at most every 2 s and only while readings are requested, with
   one call per existing channel. If the calls of one sample together took
   longer than 500 ms, wait at least 10 s before the next sample.
8. In every sample apply the presence gate again. A result without the
   presence bit makes the channel Unavailable for that sample.
9. Fan: admit a low half of 0 to 120, that is 0 to 12 000 RPM. 0 is an
   Inactive Fan Reading. A larger value is omitted.
10. Temperature: admit 1 to 125 °C. Anything else, including 0, is
    Unavailable for that sample.
11. The channel identity is the device ID.
12. When three samples in a row fail completely, close the handle, discard
    the discovery result and start again at step 1 after 10 min. Close the
    handle also when readings are no longer requested.

The cadence, time bounds and retry delays are product policy and follow
S4. The fan limit of 120 is the one that S1 uses.

## Presentation constraints

Show the labels "CPU Fan", "GPU Fan", "Middle Fan", "CPU" and "GPU" with
the source "ASUS firmware". Never use a value as a replacement for the CPU
package or GPU temperature of another provider.

## Safety notes

- The same handle, control code and device IDs can set fan speeds when the
  method ID is `DEVS`. An implementation keeps `DSTS` and the five device
  IDs as a closed set in one function that takes no method ID from its
  caller.
- Never send `DEVS`, `INIT` or `WDOG`.
- Each call runs firmware code. Steps 5 and 7 bound the load.
- The Linux driver switches the fans to automatic control once when it
  starts (S2). The reads here do not need that write: S1 reads without it.

## Synthetic fixture acceptance

All fixtures are synthetic. The device opens unless stated.

| Case | Expected result |
| --- | --- |
| Request for the CPU fan | Input buffer `44 53 54 53 08 00 00 00 13 00 11 00 00 00 00 00`. |
| CPU fan returns `0x00010018` | 2400 RPM. |
| GPU fan returns `0x00010000` | GPU fan Inactive. |
| Middle fan returns `0x00000000` in every discovery call | No middle fan channel. |
| CPU fan passes; the GPU fan call fails in discovery and returns `0x00010018` 10 min later | CPU fan sampled throughout; GPU fan channel from the second call on. |
| CPU fan returns `0x00000018` | Presence bit missing: no value. |
| CPU fan returns `0x00010078`, then `0x00010079` | 12 000 RPM, then omitted. |
| Any ID returns `0xFFFFFFFF` or `0xFFFFFFFE` | Not present, although the presence bit is set. |
| CPU temperature returns `0x0001003A` | 58 °C. |
| GPU temperature returns `0x00010000` or `0x0001007E` | Unavailable. |
| CPU temperature returns `0x0003003A` | Unavailable: the result minus `0x00010000` is above 125. |
| Existing channel returns 0 once, then a valid value | Unavailable once, then the value. |
| Call reports success but writes nothing | Output is 0: no value. |
| Device does not exist, or access is denied | No channels; next open after 10 min; no other open mode. |
| No ID passes the presence gate | No channels; handle closed; next discovery after 10 min. |
| Call pending for 6 s | Sample failed; no other call while it is pending. |

## Open questions

1. Non-blocking for #2510: every call is a listed read, and calls of this application never overlap.
   How the driver orders calls of several programs is not recorded. S1
   opens the device for shared use.
2. Non-blocking for #2510: without the driver no channel appears.
   Which ASUS packages install the device, and on which models, is not
   recorded.
3. Non-blocking for #2510: the presence bit and the value range decide, and the scope is Experimental.
   The two temperature IDs rest on one source, and the place each one
   measures is not recorded.
4. Non-blocking for #2510: a channel shows what the firmware declares present under that ID.
   S1 and the part of S2 used here concern notebooks. Whether the device
   exists on ASUS desktops, and what `DSTS` answers there, is not recorded.
   Linux uses another read method on firmware with the ACPI UID `ASUSWMI`.
5. Non-blocking for #2510: a wrong CPU fan can only appear when the firmware sets the presence bit for it.
   Linux ignores the CPU fan interface of one model, the VivoBook E410MA,
   without a stated reason (S2).
6. Non-blocking for #2510: the implementation design decides placement.
   Whether these readings join the motherboard lists or get their own
   source group is not a hardware fact.

## Revision history

| Revision | Date | Change |
| --- | --- | --- |
| 1 | 2026-12-29 | Initial version, implementation-ready for the Experimental fan and temperature scopes. |
