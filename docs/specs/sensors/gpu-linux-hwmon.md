# Spec: AMD and Intel discrete GPU power, fan and temperatures through Linux hwmon

| Field | Value |
| --- | --- |
| Revision | 2 |
| Status | Implementation-ready (rev 2) |
| Scope | Experimental, read-only GPU power, fan speed, temperatures and voltage of discrete AMD and Intel GPUs through the already bound kernel `amdgpu`, `i915` or `xe` hwmon endpoint. Integrated GPUs, power limits, fan control, every write and NVIDIA GPUs (see [NVML](gpu-nvidia-nvml.md)) are out of scope. |
| Issue phase | [#2978](https://github.com/shm11C3/HardwareVisualizer/issues/2978) (power), [#2979](https://github.com/shm11C3/HardwareVisualizer/issues/2979) (fan), [#2981](https://github.com/shm11C3/HardwareVisualizer/issues/2981) (AMD hotspot and memory), [#2984](https://github.com/shm11C3/HardwareVisualizer/issues/2984) (Intel Arc), [#2983](https://github.com/shm11C3/HardwareVisualizer/issues/2983) (voltage) |

## Sources

| ID | Source | Notes |
| --- | --- | --- |
| S1 | Linux v7.4-rc2 [`sysfs-class-hwmon` ABI](https://github.com/torvalds/linux/blob/v7.4-rc2/Documentation/ABI/testing/sysfs-class-hwmon) and [`sysfs-devices-power` ABI](https://github.com/torvalds/linux/blob/v7.4-rc2/Documentation/ABI/testing/sysfs-devices-power) | Primary: published kernel interface |
| S2 | Linux v7.4-rc2 AMDGPU documentation, [GPU power/thermal controls and monitoring](https://docs.kernel.org/gpu/amdgpu/thermal.html), section HWMON Interfaces (its text is maintained in `drivers/gpu/drm/amd/pm/amdgpu_pm.c`) | Primary: published driver interface |
| S3 | Linux v7.4-rc2 [`i915` hwmon ABI](https://github.com/torvalds/linux/blob/v7.4-rc2/Documentation/ABI/testing/sysfs-driver-intel-i915-hwmon) | Primary: published driver interface |
| S4 | Linux v7.4-rc2 [`xe` hwmon ABI](https://github.com/torvalds/linux/blob/v7.4-rc2/Documentation/ABI/testing/sysfs-driver-intel-xe-hwmon) | Primary: published driver interface |
| S5 | Linux `amdgpu`, `i915` and `xe` hwmon sources, v7.4-rc2, and `amdgpu` at v6.1, v6.6 and v6.13 | **lead-only (copyleft)**: label strings, hwmon directory only on discrete Intel GPUs, runtime-power behavior of a read, version differences, and which `amdgpu` GPUs have no voltage channel |

## Detection

| Condition | Gate kind | Source |
| --- | --- | --- |
| The hwmon directory belongs to the PCI device of a GPU the application already lists | mechanism: attributes the reading to the right GPU | S1 |
| The hwmon `name` is `amdgpu`, `i915` or `xe`; a per-engine name such as `i915_gtN` is not accepted | mechanism: selects the channel meaning | S3; `amdgpu` and `xe` S5 (lead-only) |
| The PCI device's `power/runtime_status` is `active`, or `unsupported` (runtime power management is disabled), checked immediately before the reads | safety: a read can wake a suspended GPU | S1; S5 (lead-only) |
| `amdgpu`: `freq2_input` exists and `in1_input` does not. The memory clock is documented for discrete GPUs only and the northbridge voltage for APUs only | mechanism: on an APU the power value includes the CPU | S2 |
| `i915` and `xe`: the accepted hwmon directory exists. The drivers create it for discrete GPUs only, so its presence identifies a discrete GPU | mechanism: excludes integrated GPUs | S5 (lead-only) |
| The attribute exists and, for `amdgpu` temperatures and voltage, its label matches | mechanism, per channel | S2–S4; labels S5 (lead-only) |

| Scope | Status | Default enablement |
| --- | --- | --- |
| `amdgpu` power, fan, junction and memory temperature | S2 covers meaning and units; the hwmon name, the labels, the server APU exception in Quirks, `power1_input` version presence and wake behavior are lead-only (S5). No observation on hardware for the new channels. | Experimental |
| `i915` package temperature, fan and energy | S3 covers the hwmon name, meaning and units; the discrete-only hwmon directory and wake behavior are lead-only (S5). No observation on hardware. | Experimental |
| `xe` package and memory temperature, fans and energy | S4 covers meaning and units; the hwmon name, the discrete-only hwmon directory and wake behavior are lead-only (S5). No observation on hardware. | Experimental |
| Voltage of `amdgpu`, `i915` and `xe` | S2–S4 cover meaning and units. The `amdgpu` and `xe` hwmon names, the `vddgfx` label, the `amdgpu` GPUs without the channel, the server APU exception in Quirks, the discrete-only hwmon directory of `i915` and `xe`, and wake behavior are lead-only (S5). No observation on hardware. | Experimental |
| Integrated GPUs | S2: APU power includes the CPU. Intel integrated GPUs have no such hwmon directory (S5, lead-only). | Unsupported |

## Register map (facts)

| Driver | Attribute | Meaning | Units / encoding | First kernel | Source |
| --- | --- | --- | --- | --- | --- |
| `amdgpu` | `power1_average` | Average SoC power | µW | not checked | S2 |
| `amdgpu` | `power1_input` | Instantaneous SoC power | µW | after v6.1, present in v6.6 (S5, lead-only) | S2 |
| `amdgpu` | `fan1_input` | Fan speed | RPM | not checked | S2 |
| `amdgpu` | `pwm1` | Fan level | 0 to 255 | not checked | S2 |
| `amdgpu` | `temp[1-3]_input` with label `edge`, `junction` or `mem` | Edge, hotspot and memory temperature | m°C | not checked | S2; labels S5 (lead-only) |
| `amdgpu` | `in0_input` with label `vddgfx` | Voltage on the GPU | mV | not checked | S2; label S5 (lead-only) |
| `i915` | `in0_input` | Current voltage | mV | 6.2 | S3 |
| `i915` | `temp1_input` | GPU package temperature | m°C | 6.12 | S3 |
| `i915` | `fan1_input` | Fan speed | RPM | 6.12 | S3 |
| `i915` | `energy1_input` | Energy of the whole device | µJ | 6.2 | S3 |
| `xe` | `in1_input` | GPU package voltage | mV | 6.8 | S4 |
| `xe` | `temp2_input` | GPU package temperature | m°C | 6.15 | S4 |
| `xe` | `temp3_input` | Memory temperature | m°C | 6.15 | S4 |
| `xe` | `fan1_input` to `fan3_input` | Speed of each fan | RPM | 6.16 | S4 |
| `xe` | `energy1_input` | Card energy | µJ | 6.5 | S4 |
| `xe` | `energy2_input` | GPU package energy | µJ | 6.8 | S4 |

## Read procedure and decode

1. Resolve the hwmon directory from the GPU's PCI device. The `hwmonN`
   number is not stable and is never an identity. Apply the discrete GPU
   gates by the presence of the named files only, without reading them.
   Do not use the displayed GPU name: the application currently names
   every Intel GPU on Linux as integrated.
2. Read `power/runtime_status`. Unless it is `active`, read nothing from
   hwmon in this cycle and mark the channels Unavailable (Inactive GPU).
   If the state is `unsupported`, runtime power management is disabled
   (S1), and the reads may proceed.
3. Temperatures: divide by 1000 to get °C and admit above 0 up to 150.
   `amdgpu` channels are chosen by label. `junction` is the hotspot. The
   headline stays the existing edge value for AMD, and is the package
   value for Intel.
4. AMD power: divide by 1,000,000 to get watts. Use `power1_average`, or
   `power1_input` when the average is absent, and keep that choice for
   the GPU. Label it GPU chip power, because the source defines it as SoC
   power and not board power.
5. Intel power: divide the energy difference of two successive samples in
   joules (µJ / 1,000,000) by the elapsed monotonic seconds. With each
   sample, also read the device's `power/runtime_suspended_time`, the
   total suspended time in ms (S1). Restart from a new baseline when the
   energy decreased, the interval exceeds 10 s, a cycle in between was
   skipped by step 2, or the suspended time changed or cannot be read.
   On `xe`, `energy1_input` is card
   power; when it is absent, `energy2_input` is GPU package power, with
   its own label. On `i915`, `energy1_input` covers the whole device.
6. Admit power from 0 to 2000 W and fans from 0 to 20000 RPM. The limits
   here are application plausibility limits.
7. Fans: publish RPM with its unit. When `fan1_input` is absent, `pwm1` ÷
   255 × 100 is the fan level in percent, shown as percent and never as
   RPM. 0 RPM is a stopped fan, except for the shared-line case in Quirks.
8. Voltage: volts are the value divided by 1000. Admit above 0 and up to
   2 V; 0 is Unavailable. Label `xe` as GPU package voltage and the
   others as GPU voltage. The `amdgpu` gate still needs `in1_input` to be
   absent; on `xe` that name is the voltage itself.
9. Any read error makes only that channel Unavailable. A missing attribute
   is Unsupported. Neither becomes 0.

## Quirks

- Some AMD server APUs expose `freq2_input` and no `in1_input` (S5,
  lead-only), so the gate admits them as discrete. Their power value
  includes the CPU (S2).
- `amdgpu` junction and memory temperatures exist only on SOC15 discrete
  GPUs (S2).
- `amdgpu` has no voltage channel on its oldest supported GPUs (SI, KV)
  or on compute parts with several dies (S5, lead-only). The missing
  attribute is Unsupported.
- Before v6.13 an `amdgpu` read resumes a suspended GPU. From v6.13 the
  driver refuses the read instead (S5, lead-only). `i915` and `xe` reads
  wake the device (S5, lead-only). The gate in step 2 covers all of them.
- On DG2 with `xe`, two fans can share one tachometer line. The second
  channel then reads 0 RPM while its fan spins (S4). A 0 on `fan2_input`
  must therefore not be shown as a stopped fan while `fan1_input` turns.
- An `xe` or `i915` attribute can be missing on a supported kernel because
  it exists only on particular Intel platforms (S3, S4).

## Safety notes

- Reading needs no privileges. Never write a hwmon attribute; `pwm1` and
  the power limits are writable by root.
- The runtime state can change between step 2 and the read. If the
  GPU suspends during that time, one or more reads of the cycle can wake
  it. The gate reduces this risk but does not remove it.

## Open questions

1. Non-blocking for #2978, #2979, #2981, #2983 and #2984: a mismatch shows no value.
   No capture of the new channels exists. One capture per driver with the
   attribute names, labels and values would supply the first evidence.
2. Non-blocking for #2984: the gate avoids waking a sleeping card.
   It is not documented whether regular polling keeps an active card from
   suspending. Compare the suspend behavior with and without the
   application on a hybrid laptop.
3. Non-blocking for #2978: the label states what is measured.
   AMD power on Linux is SoC power, while ADL on Windows can report board
   power, so the same card can differ between the two systems.

## Revision history

| Revision | Date | Change |
| --- | --- | --- |
| 1 | 2026-12-28 | Initial version, implementation-ready for the Experimental scopes above |
| 2 | 2026-12-29 | Add the voltage channels of the three drivers (#2983). |
