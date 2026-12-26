# Hardware Compatibility Reports

Open **Settings → About → Hardware Compatibility Report** or use the report
button beside the Hardware Report export. Review the Markdown preview. You can
save it locally, or copy it and open the
[public GitHub issue form](https://github.com/shm11C3/HardwareVisualizer/issues/new?template=hardware_compatibility_report.yml).
Paste the report, add an optional note and submit it yourself. Reports from
fully working systems are as useful as reports of missing sensors: they show
which configurations work. Submitted reports are recorded under
[Reported configurations](#reported-configurations).

The report includes model names, provider outcomes available to the app and
whether readings were available. It uses inventory and sensor results already
available to the app. **Not recorded** means the app does not have evidence for
the field. Missing readings may reflect startup or a transient gap in sampling.
For smartctl, the report shows any recorded guidance separately
from whether Storage Health records were available. For Super I/O, the report
includes the model or family already identified in a regular sensor reading.
When a PawnIO CPU or Super I/O attempt did not answer, the report names the
reason the provider recorded, such as an unavailable sensor service, an
unsupported CPU or a chip that was not recognized.
A reading can be available through a fallback even when the primary provider
is unavailable. The app generates the report locally and opens the form
without including report data in the URL.

## Compatibility table

**Reported working** applies to the stated sensor path on the reported
configuration. **Experimental** identifies an implemented path with limited
verification. **Not yet verified** means this table lacks a working report for
the scope shown. A report for one model does not establish coverage for a whole
vendor or family.

| Hardware | Sensor path | Status | Dump wanted | Contributor |
| --- | --- | --- | --- | --- |
| AMD Family 10h (S1g3, S1g4, ASB2, C32), 11h, 12h, and 14h models 00h–0Fh | Windows PawnIO [control temperature (Tctl) on one physical package](../specs/sensors/cpu-amd-family-10h-14h-tctl.md), shown as `CPU Tctl (PawnIO AMD Family 10h-14h)`. Family 10h erratum 319 revisions, socket F, and G34 are unsupported. | Not yet verified by a public compatibility report | No, report availability first | — |
| AMD Family 10h AM2r2/AM3 | Windows PawnIO [control temperature (Tctl) on one physical package](../specs/sensors/cpu-amd-family-10h-14h-tctl.md) when Windows reports DDR3 for every installed memory module | Experimental | No, report availability first | — |
| AMD Family 15h models 00h–0Fh (AM3r2 and C32r1 packages), 10h–1Fh, 30h–3Fh, 60h–6Fh, and 70h–7Fh, and Family 16h models 00h–0Fh and 30h–3Fh | Windows PawnIO [control temperature (Tctl) on one physical package](../specs/sensors/cpu-amd-family-15h-16h-tctl.md), shown as `CPU Tctl (PawnIO AMD Family 15h/16h)`. G34r1 packages (Opteron 6200/6300), systems with more than one physical package, and the other models are unsupported. | Not yet verified by a public compatibility report | No, report availability first | — |
| AMD Family 17h | PawnIO package temperature | Not yet verified by a public compatibility report | No | — |
| AMD Family 19h | PawnIO package temperature | Reported working on a Ryzen 7 7800X3D ([validation record](../development/sensor-handoff/evidence/2026-09-26-pawnio-modules-0.2.11-validation.md)) | No | [@shm11C3](https://github.com/shm11C3) |
| AMD Family 1Ah | PawnIO package temperature | Experimental | No, report availability first | — |
| AMD Matisse B0 | Windows PawnIO [two CCD temperatures on single-package AM4 with signature `0x00870F10`](../specs/sensors/cpu-amd-matisse-ccd-smn.md) | Experimental | No | — |
| AMD Castle Peak B0 | Windows PawnIO [eight CCD slots on single-package sTRX4 with signature `0x00830F10`](../specs/sensors/cpu-amd-castle-peak-ccd-smn.md) | Experimental | No | — |
| AMD Genoa B1 | Windows PawnIO [twelve CCD slots on single-package SP5 with signature `0x00A10F11`](../specs/sensors/cpu-amd-genoa-b1-ccd-smn.md) | Experimental | No | — |
| AMD Storm Peak (Threadripper 7000 and PRO 7000 WX-Series) | Windows PawnIO [twelve CCD slots on a single package with signature `0x00A10F81`](../specs/sensors/cpu-amd-storm-peak-ccd-smn.md) | Experimental | No | — |
| AMD Vermeer | Windows PawnIO [CCD temperatures on qualified single-package AM4 models](../specs/sensors/cpu-amd-vermeer-ccd-smn.md) | Experimental | No | — |
| AMD Raphael | Windows PawnIO [CCD temperatures on single-package AM5 with signature `0x00A60F12`](../specs/sensors/cpu-amd-raphael-ccd-smn.md) | Experimental | No | — |
| AMD Dragon Range | Windows PawnIO [two CCD temperatures on single-package FL1 with signature `0x00A60F12`](../specs/sensors/cpu-amd-dragon-range-ccd-smn.md) | Experimental | No | — |
| AMD Granite Ridge | Windows PawnIO [CCD temperatures on single-package AM5 with signature `0x00B40F40`](../specs/sensors/cpu-amd-granite-ridge-ccd-smn.md) | Experimental | No | — |
| AMD Fire Range | Windows PawnIO [two CCD temperatures on single-package FL1 with signature `0x00B40F40`](../specs/sensors/cpu-amd-fire-range-ccd-smn.md) | Experimental | No | — |
| Intel CPUs | PawnIO package temperature | Not yet verified by a public compatibility report | No | — |
| Intel Core DTS | Windows PawnIO core temperatures on [selected legacy Core and Atom models, plus Alder Lake and Raptor Lake profiles](../specs/sensors/cpu-intel-core-dts-msr.md) | Includes DTS-only CPUs. The specification lists the status of each profile. | No | — |
| Intel Skylake U, U23e, and Y | Windows PawnIO [core temperatures with signature `0x000406E3`](../specs/sensors/cpu-intel-skylake-mobile-dts-msr.md) | Experimental | No | — |
| Intel Skylake desktop on the ASUS Z170-P D3 | Windows PawnIO [core temperatures with signature `0x000506E3` on the DDR3-only ASUS Z170-P D3, one processor group and package](../specs/sensors/cpu-intel-skylake-desktop-ddr3-dts-msr.md) | Experimental | No | — |
| Intel Kaby Lake-S on the ASUS STRIX Z270F GAMING | Windows PawnIO [core temperatures with signature `0x000906E9` and the hybrid flag clear on the ASUS STRIX Z270F GAMING, one processor group and package](../specs/sensors/cpu-intel-kaby-lake-s-dts-msr.md) | Experimental | No | — |
| Intel Coffee Lake Refresh R0 (S, H, and Xeon E) | Windows PawnIO [core temperatures with signature `0x000906ED` on one processor group and package](../specs/sensors/cpu-intel-coffee-lake-r0-dts-msr.md) | Experimental | No | — |
| Intel Comet Lake-S Q0 and Xeon W-1200 | Windows PawnIO [core temperatures with signature `0x000A0655` on one processor group and package](../specs/sensors/cpu-intel-comet-lake-q0-dts-msr.md) | Experimental | No | — |
| Intel Ice Lake-U/Y D1 | Windows PawnIO [core temperatures with signature `0x000706E5` on one processor group and package](../specs/sensors/cpu-intel-ice-lake-d1-dts-msr.md) | Experimental | No | — |
| Intel Tiger Lake B1 (UP3, UP4, and H35) | Windows PawnIO [core temperatures with signature `0x000806C1` on one processor group and package](../specs/sensors/cpu-intel-tiger-lake-b1-dts-msr.md) | Experimental | No | — |
| Intel Tiger Lake-H R0 | Windows PawnIO [core temperatures with signature `0x000806D1` on one processor group and package](../specs/sensors/cpu-intel-tiger-lake-h-r0-dts-msr.md) | Experimental | No | — |
| Intel Sapphire Rapids | Windows PawnIO [core temperatures with signature `0x000806F8` on one package, including two processor groups on Windows 11 x64](../specs/sensors/cpu-intel-sapphire-rapids-dts-msr.md) | Experimental | No | — |
| Intel Alder Lake-S H0 (6+0) | Windows PawnIO [core temperatures with signature `0x00090675` and the hybrid flag clear, on one processor group and package](../specs/sensors/cpu-intel-alder-lake-s-h0-dts-msr.md) | Experimental | No | — |
| Intel Raptor Lake H, H Refresh, P, and PX J-0 | Windows PawnIO [P-core and E-core temperatures with signature `0x000B06A2` and the hybrid flag set, on one processor group and package](../specs/sensors/cpu-intel-raptor-lake-mobile-dts-msr.md) | Experimental | No | — |
| Intel Raptor Lake U and U Refresh Q-0 | Windows PawnIO [P-core and E-core temperatures with signature `0x000B06A3` and the hybrid flag set, on one processor group and package](../specs/sensors/cpu-intel-raptor-lake-u-q0-dts-msr.md) | Experimental | No | — |
| Intel Meteor Lake C0 | Windows PawnIO [core temperatures with signature `0x000A06A4`](../specs/sensors/cpu-intel-meteor-lake-dts-msr.md) | Experimental | No | — |
| Intel Lunar Lake B0 | Windows PawnIO [P-core temperatures with signature `0x000B06D1` on one processor group and package, with LP E-core positions unavailable](../specs/sensors/cpu-intel-lunar-lake-dts-msr.md) | Experimental | No | — |
| Intel Arrow Lake 200S, 200S Plus, 200HX, and 200HX Plus | Windows PawnIO [core temperatures with signature `0x000C0662`](../specs/sensors/cpu-intel-arrow-lake-dts-msr.md) | Experimental | No | — |
| NVIDIA GPUs | NVAPI on Windows | Not yet verified by a public compatibility report | No | — |
| NVIDIA GPUs | Clock limit reasons through NVML on Windows and Linux | Checked against `nvidia-smi` on Windows with a GeForce RTX 5080. Native Linux compatibility report not yet recorded. | No | — |
| NVIDIA GPUs | Linux NVML usage, temperature, and dedicated VRAM usage for DRM adapters and PCI display functions bound to the NVIDIA driver | Implemented. PCI-only readings require an active runtime state. Native Linux compatibility report not yet recorded. | No | — |
| AMD GPUs | ADL on Windows, DRM/hwmon on Linux | Not yet verified by a public compatibility report | No | — |
| AMD GPUs | Core and memory clocks through ADL on Windows and amdgpu sysfs on Linux | Windows sensor values checked on the integrated Radeon of a Ryzen 7 7800X3D; an adapter ADL reports as inactive, such as one without a display, is not read. Linux checked against a sysfs capture of a Renoir laptop. Discrete cards not yet verified. | No | — |
| Intel GPUs | intel_gpu_top on Linux | Not yet verified by a public compatibility report | No | — |
| Nuvoton NCT6799D | Windows motherboard temperatures and fans | Reported working on one configuration ([validation record](../development/sensor-handoff/evidence/2026-09-26-pawnio-modules-0.2.11-validation.md)) | No | [@shm11C3](https://github.com/shm11C3) |
| Nuvoton NCT677x / NCT679x | Windows motherboard temperatures and fans on [recognized profiles](../specs/sensors/superio-nuvoton-nct67xx.md) | Experimental | Yes, especially when temperatures or fans are missing | — |
| Nuvoton NCT6796D / NCT6796D-E (chip ID `0xD421`) | Windows [supply-pin voltages `AVSB`, `3VCC`, `3VSB`, and `VBAT`](../specs/sensors/superio-nuvoton-nct6796d-supply-voltages.md), measured at the Super I/O pins and not at a motherboard rail. Collected by the sensor service; the app does not show them yet | Experimental | Yes, a dump of bank 0 `0x40`/`0x5D` and bank 4 `0x80`–`0x8E` with an independent measurement of the same pins | — |
| Nuvoton NCT6793D (chip ID `0xD121`) | Windows [supply-pin voltages `AVSB`, `3VCC`, and `3VSB`](../specs/sensors/superio-nuvoton-nct6793d-supply-voltages.md), measured at the Super I/O pins and not at a motherboard rail. `VBAT` is not read on this chip. Collected by the sensor service; the app does not show them yet | Experimental | Yes, a dump of bank 0 `0x40` and bank 4 `0x80`–`0x8E` with an independent measurement of the same pins | — |
| Nuvoton NCT6776F/D, NCT6775F, and NCT6771F | Windows motherboard [SYSTIN, CPUTIN, and AUXTIN temperatures, plus Fan 1–5 on NCT6776F/D only](../specs/sensors/superio-nuvoton-nct6775-nct6776-nct610x.md) | Experimental | No, report availability first | — |
| ITE IT8728F/EX | Windows motherboard temperatures and [FAN1–2 on a primary IT8728F DX or EX controller](../specs/sensors/superio-ite-it8728f-ex-ga-b75m-d3h-fans.md) | Experimental | Yes, especially when readings are missing | — |
| ITE IT8620E, IT8628E, IT8686E, IT8688E, IT8689E, IT8716F D, IT8772E FX | Windows [primary LPC profiles](../specs/sensors/superio-ite-primary-lpc-expansion.md) for TMPIN1–3 and FAN1–3 on IT8620E and IT8628E, bank-guarded TMPIN1–3 and FAN1–3 on IT8686E, IT8688E and IT8689E, FAN1–3 on IT8716F D, and FAN2–3 on IT8772E FX | Experimental for qualifying channels | Yes, especially when readings are missing | — |
| Fintek F71882 and F71889 | Windows motherboard [TEMP1–3 on both, plus FAN1–4 on F71882 and FAN1–3 on F71889](../specs/sensors/superio-fintek-f71882-f71889.md) | Experimental | Yes, especially when readings are missing | — |
| Winbond W83627DHG, W83627DHG-P, and W83527HG | Windows motherboard [SYSTIN, CPUTIN, and AUXTIN plus Fan 1–5 on W83627DHG (chip ID `0xA020`–`0xA02F`); SYSTIN, CPUTIN, Fan 1, Fan 2, and Fan 4 on the shared W83627DHG-P / W83527HG chip ID `0xB070`–`0xB07F`](../specs/sensors/superio-winbond-w83627dhg.md). Fans that firmware leaves at the default divisor read as saturated below about 2647 RPM and are not shown. | Experimental | Yes, especially when readings or fans are missing | — |
| ITE IT8718F | Windows [primary LPC profile](../specs/sensors/superio-ite-primary-lpc-expansion.md#it8718f-profile-and-it8721f-dx-candidate) for FAN1–3 that firmware set to 16-bit counting. Fans left in 8-bit mode are not shown. | Experimental for qualifying channels | Yes, especially when fans are missing | — |
| MSI PRO B850-P WIFI, MAG B850M MORTAR WIFI, and MPG X870E CARBON WIFI | Linux [NCT6687-family hwmon profiles](../specs/sensors/superio-nuvoton-nct6687-linux-hwmon.md) for temperatures and fans on PRO, SYS_FAN1 on MORTAR, and one diode temperature and two fan inputs on CARBON | Experimental with the already bound native driver | No, report availability first | — |
| MSI MAG B850 TOMAHAWK MAX WIFI (MS-7E62) | Linux [NCT6687-family hwmon profile](../specs/sensors/superio-nuvoton-nct6687-linux-hwmon.md) for one diode temperature and fan input 1 | Experimental with the already bound native driver | No, report availability first | — |
| ASRock B650 Steel Legend WiFi | Linux [NCT6686D hwmon profile](../specs/sensors/superio-nuvoton-nct6686-asrock-linux-hwmon.md) for `Thermistor 14`, `Thermistor 15`, and fan inputs 1–6 | Experimental with the already bound native driver | No, report availability first | — |
| ASRock AMD BC-250 | Linux [NCT6686D hwmon profile](../specs/sensors/superio-nuvoton-nct6686-asrock-linux-hwmon.md) for `Thermistor 14`, `Thermistor 15`, and fan inputs 1–5 | Experimental with the already bound native driver | No, report availability first | — |
| Gigabyte B850M AORUS ELITE WIFI6E ICE (ITE IT8696E) | Linux [primary ITE temperatures 1–5 through the `gigabyte-wmi` hwmon endpoint](../specs/sensors/superio-ite-b850m-wifi6e-ice-linux-wmi.md). No fan readings. | Experimental with the already bound native driver and no overlapping `it87` binding | No, report availability first | — |
| ASUS ROG CROSSHAIR VIII HERO, HERO (WI-FI), and FORMULA | Linux [ASUS EC hwmon profile](../specs/sensors/ec-asus-crosshair-viii-linux-hwmon.md) for the Chipset and VRM temperatures, the `T_SENSOR`, `W_IN`, and `W_OUT` header temperatures, and the `CPU_OPT` and `PCH_FAN` fan speeds | Experimental with the already bound in-tree `asus-ec-sensors` driver | No, report availability first | — |
| Corsair HXi and RMi PSUs (HX550i–HX1500i, RM550i–RM1000i; 15 USB product IDs) | Linux [`corsair-psu` hwmon readings](../specs/sensors/psu-corsair-hxi-rmi-linux-hwmon.md) for the VRM and case temperatures, fan speed, AC input voltage, total DC output power, and the +12 V, +5 V, and +3.3 V rail voltage, current, and power. The total is the PSU's reported output, not wall power. Readings appear in the **Cooling and power devices** panel on the Performance screen. On a layout saved before the panel existed it starts hidden; show it from **Hidden panels** while editing the layout. | Experimental with the already bound in-tree `corsair-psu` driver | No, report availability first | — |
| HARDKERNEL ODROID-H4 | Linux [DDR5 DIMM temperature for the exact Dasharo firmware and Samsung SO-DIMM profile](../specs/sensors/memory-ddr5-odroid-h4-spd5118.md) using a bound SPD5118 hub | Experimental when the live DIMM identity matches | No, report availability first | — |
| Protectli VP2430 | Linux [DDR5 temperature for the physical DIMM1 slot](../specs/sensors/memory-ddr5-protectli-vp2430-spd5118.md) using a bound SPD5118 hub | Experimental with complete inventory and the qualified slot endpoint | No, report availability first | — |
| Systems with one DDR5 module | Linux [DDR5 temperature when the complete inventory reports one populated DDR5 module and the kernel exposes one SPD5118 client](../specs/sensors/memory-ddr5-sole-module-spd5118.md), using that bound hub | Experimental when the hub's SPD serial matches the module's inventory record, and its part number also matches when the inventory reports a usable one | No, report availability first | — |
| NZXT Kraken X42, X52, X62, and X72 (USB `1E71:170E`) | Linux [coolant temperature, fan speed, and pump speed through the `nzxt-kraken2` hwmon endpoint](../specs/sensors/cooler-nzxt-kraken-x42-x72.md), attributed to the cooler and never added to the motherboard readings. Readings are held for 3 seconds after the cooler is first found and after a detected resume from suspend. A very short suspend can go undetected. They appear in the **Cooling and power devices** panel on the Performance screen. On a layout saved before the panel existed it starts hidden; show it from **Hidden panels** while editing the layout. Windows is not supported. | Experimental with the already bound `nzxt-kraken2` driver | No, report availability first | — |

## Reported configurations

Each row records one result from one configuration, so a later report that
disagrees gets its own row instead of replacing the earlier one. **Working**
means a reading was available on that system. It does not show that the value is
accurate, that the whole chip family works, or that register access is safe.
Only a row marked **Verified** was also checked independently under the relevant
[sensor specification](../specs/sensors/README.md) and validation procedure.

| Hardware | OS | App version | Provider and reading | Result | Evidence | Contributor |
| --- | --- | --- | --- | --- | --- | --- |
| AMD Ryzen 7 7800X3D, NZXT N7 B650E | Windows 11 Pro 10.0.26200 | Not recorded | PawnIO CPU package temperature | Working | [Validation record, 2026-09-26](../development/sensor-handoff/evidence/2026-09-26-pawnio-modules-0.2.11-validation.md) | [@shm11C3](https://github.com/shm11C3) |
| AMD Ryzen 7 7800X3D, NZXT N7 B650E (Nuvoton NCT6799D) | Windows 11 Pro 10.0.26200 | Not recorded | Super I/O motherboard temperatures and fans | Working | [Validation record, 2026-09-26](../development/sensor-handoff/evidence/2026-09-26-pawnio-modules-0.2.11-validation.md) | [@shm11C3](https://github.com/shm11C3) |

### Adding a report

Anyone can open a pull request that adds a report to this page. For each
[submitted report](https://github.com/shm11C3/HardwareVisualizer/issues?q=is%3Aissue+%22%5BCompatibility%5D%22+in%3Atitle):

1. Add one row for each provider and reading that the report gives evidence
   for, working or unavailable. Copy the unavailable reason from the report.
   Leave out fields marked **Not recorded**, which are not evidence of a
   failure.
2. Copy the hardware, OS and app version from the report, link the issue, and
   credit its author by GitHub login.
3. Keep earlier rows when results differ between versions or configurations.
4. Update the compatibility table above. A report can change **Not yet
   verified** to **Reported working** for the reported configuration. It does
   not remove **Experimental**, which needs independent verification.
5. Link the issue from the matching coverage work under
   [#2510](https://github.com/shm11C3/HardwareVisualizer/issues/2510) when a
   provider is unavailable or a chip is not recognized. If a dump would help,
   ask for it there and mark the family as **Dump wanted**.

Maintainers use these rows to choose which sensors to support next and which
hardware to verify.

## Dump wanted

The compatibility table marks the families for which a hardware dump would
help. Start with a compatibility report. If a maintainer requests a dump,
follow the separate
[hardware validation instructions](../development/sensor-handoff/02-hardware-validation.md)
for the [clean-room sensor work](https://github.com/shm11C3/HardwareVisualizer/issues/1635).
Keep raw dumps separate from the compatibility report.
