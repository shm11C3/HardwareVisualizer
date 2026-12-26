import { atom } from "jotai";
import { selectAtom } from "jotai/utils";
import {
  type GpuAdapter,
  type GpuLiveMaps,
  getEffectiveGpuId,
  hasNoLiveGpuReadings,
  type LiveGpuId,
  listGpuAdapters,
} from "@/features/hardware/gpuIdentity";
import { selectedGpuIdAtom } from "@/features/hardware/store/selection";
import type { NameValues } from "@/features/hardware/types/hardwareDataType";
import { shallowEqualArray, shallowEqualRecord } from "@/lib/shallowEqual";
import type { GpuClockLimitReason, SensorSupport } from "@/rspc/bindings";

// ── Multi-GPU state ──

/** Per-GPU usage histories keyed by gpuId */
export const gpuUsageHistoriesAtom = atom<Record<LiveGpuId, (number | null)[]>>(
  {},
);

/**
 * Per-GPU name keyed by the live sampling id.
 *
 * The monitor stream and the one-shot `getHardwareInfo` inventory key their
 * GPUs in different namespaces on every platform — Windows NVIDIA reports the
 * raw NVAPI id as `GraphicInfo.id` but samples as `nvapi:<id>`, macOS pairs
 * `0x<registry_id>` with `iokit:<name>`, Linux pairs `card<n>` with the PCI
 * BDF. So a live id cannot be resolved against the inventory, and every
 * sample carries its own name for exactly that reason.
 */
export const gpuNamesAtom = atom<Record<LiveGpuId, string>>({});

/** Per-GPU usage source keyed by gpuId */
export const gpuUsageSourcesAtom = atom<Record<LiveGpuId, string | null>>({});

/** Per-GPU dedicated memory (KB) keyed by gpuId */
export const gpuDedicatedMemoryKbMapAtom = atom<
  Record<LiveGpuId, number | null>
>({});

/** Per-GPU temperature keyed by gpuId */
export const gpuTempMapAtom = atom<
  Record<LiveGpuId, { name: string; value: number }>
>({});

/** Per-GPU fan speed keyed by gpuId */
export const gpuFanSpeedMapAtom = atom<
  Record<LiveGpuId, { name: string; value: number }>
>({});

/** One GPU's current clocks. A null clock is "no reading"; `support` says why. */
export type GpuClocks = {
  coreMhz: number | null;
  memoryMhz: number | null;
  support: SensorSupport;
};

/** Per-GPU clocks keyed by gpuId */
export const gpuClocksMapAtom = atom<Record<LiveGpuId, GpuClocks>>({});

/** One GPU's clocks over the short window. A null sample is "no reading". */
export type GpuClockHistory = {
  coreMhz: (number | null)[];
  memoryMhz: (number | null)[];
};

/** Clock histories keyed by gpuId, only for GPUs that have reported a clock. */
export const gpuClockHistoriesAtom = atom<Record<LiveGpuId, GpuClockHistory>>(
  {},
);

/**
 * What is holding one GPU's clocks down. With `support` "supported", no reasons
 * means nothing limits the clocks.
 */
export type GpuClockLimits = {
  reasons: GpuClockLimitReason[];
  support: SensorSupport;
};

/** Per-GPU clock limits keyed by gpuId */
export const gpuClockLimitsMapAtom = atom<Record<LiveGpuId, GpuClockLimits>>(
  {},
);

/** All GPUs temperature as NameValues */
export const gpuTempAtom = atom<NameValues>((get) =>
  Object.values(get(gpuTempMapAtom)),
);

/** All GPUs fan speed as NameValues */
export const gpuFanSpeedAtom = atom<NameValues>((get) =>
  Object.values(get(gpuFanSpeedMapAtom)),
);

// ── Derived atoms: the effective adapter and its values ──

/** The live maps together, as the identity helpers expect them. */
const gpuLiveMapsAtom = atom<GpuLiveMaps>((get) => ({
  usageHistories: get(gpuUsageHistoriesAtom),
  temperatures: get(gpuTempMapAtom),
  fanSpeeds: get(gpuFanSpeedMapAtom),
  dedicatedMemoryKb: get(gpuDedicatedMemoryKbMapAtom),
  clocks: get(gpuClocksMapAtom),
  clockLimits: get(gpuClockLimitsMapAtom),
}));

/**
 * The adapter every derived atom below describes.
 *
 * It has to be the same answer the GPU selectors show, or a surface would
 * label one adapter and render another's numbers. In particular an explicit
 * selection that reports no usage resolves to itself, so the consumers below
 * return nothing rather than borrowing the first adapter's values.
 *
 * A string (or `undefined`), so subscribers only hear about a change of
 * adapter, not about the readings it was resolved from.
 */
export const effectiveGpuIdAtom = atom<LiveGpuId | undefined>((get) =>
  getEffectiveGpuId(
    get(selectedGpuIdAtom),
    get(gpuLiveMapsAtom),
    Object.keys(get(gpuNamesAtom)) as LiveGpuId[],
  ),
);

const gpuAdapterCandidatesAtom = atom<GpuAdapter[]>((get) =>
  listGpuAdapters(get(gpuNamesAtom), get(gpuLiveMapsAtom)),
);

/**
 * Every adapter the Performance screens can attribute a reading to.
 *
 * Derived from the live maps, which change every second, but kept referentially
 * stable: a recomputation that lists the same adapters hands back the previous
 * array. Selectors and strips that only need the list therefore re-render when
 * an adapter appears, disappears or is renamed, not on every sample.
 */
export const gpuAdaptersAtom = selectAtom(
  gpuAdapterCandidatesAtom,
  (adapters) => adapters,
  (previous, next) => shallowEqualArray(previous, next, shallowEqualRecord),
);

/** The effective adapter's list entry. Stable while the adapter list is. */
export const effectiveGpuAdapterAtom = atom<GpuAdapter | undefined>((get) => {
  const effective = get(effectiveGpuIdAtom);
  return get(gpuAdaptersAtom).find((adapter) => adapter.id === effective);
});

/**
 * Whether the effective adapter may be reported as having no live readings.
 * A flag, so the "unavailable" note does not re-render with every sample.
 */
export const gpuHasNoReadingsAtom = atom<boolean>((get) =>
  hasNoLiveGpuReadings(
    get(effectiveGpuIdAtom),
    get(gpuLiveMapsAtom),
    Object.keys(get(gpuNamesAtom)) as LiveGpuId[],
  ),
);

/**
 * What `graphicUsageHistoryAtom` returns when the effective adapter has no
 * history. One shared array, so "still nothing" is not a new value every
 * sample.
 */
const NO_HISTORY: (number | null)[] = [];

/** Resolves to the effective GPU's usage history */
export const graphicUsageHistoryAtom = atom<(number | null)[]>((get) => {
  const effective = get(effectiveGpuIdAtom);
  return effective != null
    ? (get(gpuUsageHistoriesAtom)[effective] ?? NO_HISTORY)
    : NO_HISTORY;
});

/** Resolves to the effective GPU's usage source */
export const gpuUsageSourceAtom = atom<string | null>((get) => {
  const effective = get(effectiveGpuIdAtom);
  return effective != null
    ? (get(gpuUsageSourcesAtom)[effective] ?? null)
    : null;
});

/** Resolves to the effective GPU's dedicated memory (KB) */
export const gpuDedicatedMemoryKbAtom = atom<number | null>((get) => {
  const effective = get(effectiveGpuIdAtom);
  return effective != null
    ? (get(gpuDedicatedMemoryKbMapAtom)[effective] ?? null)
    : null;
});

/** Resolves to the effective GPU's temperature value (as sampled, in the user's unit) */
export const gpuTemperatureValueAtom = atom<number | null>((get) => {
  const effective = get(effectiveGpuIdAtom);
  return effective != null
    ? (get(gpuTempMapAtom)[effective]?.value ?? null)
    : null;
});

/** Resolves to the effective GPU's fan speed (cooler level) value */
export const gpuFanSpeedValueAtom = atom<number | null>((get) => {
  const effective = get(effectiveGpuIdAtom);
  return effective != null
    ? (get(gpuFanSpeedMapAtom)[effective]?.value ?? null)
    : null;
});

/** Resolves to the effective GPU's clocks. Stable while they do not change. */
export const gpuClocksAtom = atom<GpuClocks | null>((get) => {
  const effective = get(effectiveGpuIdAtom);
  return effective != null ? (get(gpuClocksMapAtom)[effective] ?? null) : null;
});

/** Resolves to the effective GPU's clock history, null if it never had one. */
export const gpuClockHistoryAtom = atom<GpuClockHistory | null>((get) => {
  const effective = get(effectiveGpuIdAtom);
  return effective != null
    ? (get(gpuClockHistoriesAtom)[effective] ?? null)
    : null;
});

/** Resolves to the effective GPU's clock limits. Stable while unchanged. */
export const gpuClockLimitsAtom = atom<GpuClockLimits | null>((get) => {
  const effective = get(effectiveGpuIdAtom);
  return effective != null
    ? (get(gpuClockLimitsMapAtom)[effective] ?? null)
    : null;
});
