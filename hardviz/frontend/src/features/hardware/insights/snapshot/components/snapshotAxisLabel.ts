import type { TFunction } from "i18next";
import {
  archivedUnitSymbol,
  type SnapshotAxis,
  snapshotAxisUnit,
} from "@/features/hardware/insights/model/snapshotAxis";
import type { DataArchiveHardwareType } from "@/rspc/bindings";
import type { GpuDataType } from "@/types/chart";

const powerComponentKeys = {
  cpuPower: "pages.performance.power.cpu",
  gpuPower: "pages.performance.power.gpu",
  anePower: "pages.performance.power.ane",
  packagePower: "pages.performance.power.package",
} as const;

const systemLabel = (
  hardwareType: DataArchiveHardwareType,
  t: TFunction,
): string => {
  switch (hardwareType) {
    case "cpu":
      return `CPU ${t("shared.usage")}`;
    case "memory":
      return `RAM ${t("shared.usage")}`;
    case "cpuTemperature":
      return `CPU ${t("shared.temperature.full")}`;
    case "cpuPower":
    case "gpuPower":
    case "anePower":
    case "packagePower":
      return t("shared.snapshot.powerAxis", {
        component: t(powerComponentKeys[hardwareType]),
      });
  }
};

const gpuLabel = (dataType: GpuDataType, t: TFunction): string => {
  switch (dataType) {
    case "usage":
      return t("shared.usage");
    case "temp":
      return t("shared.temperature.full");
    case "dedicatedMemory":
      return t("shared.memorySizeDedicatedUsage");
    case "coreClock":
      return t("shared.coreClockSpeed");
    case "memoryClock":
      return t("shared.memoryClockSpeed");
  }
};

/** The name of the reading an axis charts, without its unit. */
export const snapshotAxisLabel = (axis: SnapshotAxis, t: TFunction): string =>
  axis.kind === "system"
    ? systemLabel(axis.hardwareType, t)
    : `${axis.gpuName} ${gpuLabel(axis.dataType, t)}`;

/** The axis label with its unit, as the chart's series name. */
export const snapshotAxisSeriesName = (
  axis: SnapshotAxis,
  t: TFunction,
  temperatureUnit: "C" | "F",
): string =>
  `${snapshotAxisLabel(axis, t)} (${archivedUnitSymbol(snapshotAxisUnit(axis), temperatureUnit)})`;
