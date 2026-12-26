import type { DataArchiveHardwareType } from "@/rspc/bindings";
import type { GpuDataType } from "@/types/chart";

/**
 * What Insight Snapshot charts: one machine-wide archived reading, or one
 * reading of one archived GPU subject. GPUs stay name-based, the subject key
 * the GPU archive keeps.
 */
export type SnapshotAxis =
  | { kind: "system"; hardwareType: DataArchiveHardwareType }
  | { kind: "gpu"; gpuName: string; dataType: GpuDataType };

export type ArchivedValueUnit =
  "percent" | "temperature" | "watt" | "gigabyte" | "megahertz";

/** The machine-wide readings, in the order the axis picker lists them. */
export const systemSnapshotHardwareTypes: readonly DataArchiveHardwareType[] = [
  "cpu",
  "memory",
  "cpuTemperature",
  "cpuPower",
  "gpuPower",
  "anePower",
  "packagePower",
];

/** The readings of each archived GPU, in the order the axis picker lists them. */
export const gpuSnapshotDataTypes: readonly GpuDataType[] = [
  "usage",
  "temp",
  "dedicatedMemory",
  "coreClock",
  "memoryClock",
];

const systemUnits: Record<DataArchiveHardwareType, ArchivedValueUnit> = {
  cpu: "percent",
  memory: "percent",
  cpuTemperature: "temperature",
  cpuPower: "watt",
  gpuPower: "watt",
  anePower: "watt",
  packagePower: "watt",
};

const gpuUnits: Record<GpuDataType, ArchivedValueUnit> = {
  usage: "percent",
  temp: "temperature",
  dedicatedMemory: "gigabyte",
  coreClock: "megahertz",
  memoryClock: "megahertz",
};

export const defaultSnapshotAxis: SnapshotAxis = {
  kind: "system",
  hardwareType: "cpu",
};

export const snapshotAxisUnit = (axis: SnapshotAxis): ArchivedValueUnit =>
  axis.kind === "system"
    ? systemUnits[axis.hardwareType]
    : gpuUnits[axis.dataType];

/**
 * A stable string for an axis, used as a select value. The GPU name comes
 * last so a name containing the separator still round-trips.
 */
export const snapshotAxisKey = (axis: SnapshotAxis): string =>
  axis.kind === "system"
    ? `system:${axis.hardwareType}`
    : `gpu:${axis.dataType}:${axis.gpuName}`;

export const parseSnapshotAxisKey = (key: string): SnapshotAxis | null => {
  const [kind, type, ...rest] = key.split(":");
  if (kind === "system") {
    const hardwareType = systemSnapshotHardwareTypes.find((t) => t === type);
    return hardwareType ? { kind: "system", hardwareType } : null;
  }
  if (kind === "gpu" && rest.length > 0) {
    const dataType = gpuSnapshotDataTypes.find((t) => t === type);
    return dataType ? { kind: "gpu", dataType, gpuName: rest.join(":") } : null;
  }
  return null;
};

/**
 * An archived value in the unit a view shows: temperatures follow the
 * temperature setting and GPU dedicated memory, archived in KB, shows in GB,
 * the same conversions the Hardware Insight charts make.
 */
export const displayArchivedValue = (
  unit: ArchivedValueUnit,
  value: number,
  temperatureUnit: "C" | "F",
): number => {
  switch (unit) {
    case "temperature":
      return temperatureUnit === "F" ? (value * 9) / 5 + 32 : value;
    case "gigabyte":
      return value / (1024 * 1024);
    default:
      return value;
  }
};

/** An archived value on `axis` in the unit the chart shows. */
export const displaySnapshotValue = (
  axis: SnapshotAxis,
  value: number,
  temperatureUnit: "C" | "F",
): number =>
  displayArchivedValue(snapshotAxisUnit(axis), value, temperatureUnit);

/** The symbol a view prints after a value in `unit`. */
export const archivedUnitSymbol = (
  unit: ArchivedValueUnit,
  temperatureUnit: "C" | "F",
): string => {
  switch (unit) {
    case "percent":
      return "%";
    case "temperature":
      return temperatureUnit === "C" ? "°C" : "°F";
    case "watt":
      return "W";
    case "gigabyte":
      return "GB";
    case "megahertz":
      return "MHz";
  }
};
