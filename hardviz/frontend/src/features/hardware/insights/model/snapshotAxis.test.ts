import { describe, expect, it } from "vitest";
import {
  displaySnapshotValue,
  gpuSnapshotDataTypes,
  parseSnapshotAxisKey,
  type SnapshotAxis,
  snapshotAxisKey,
  snapshotAxisUnit,
  systemSnapshotHardwareTypes,
} from "./snapshotAxis";

describe("snapshotAxis", () => {
  const axes: SnapshotAxis[] = [
    ...systemSnapshotHardwareTypes.map(
      (hardwareType): SnapshotAxis => ({ kind: "system", hardwareType }),
    ),
    ...gpuSnapshotDataTypes.map(
      (dataType): SnapshotAxis => ({
        kind: "gpu",
        gpuName: "NVIDIA GeForce RTX 4070: Laptop",
        dataType,
      }),
    ),
  ];

  it.each(axes)(
    "round-trips $kind axis keys, including a GPU name with a colon",
    (axis) => {
      expect(parseSnapshotAxisKey(snapshotAxisKey(axis))).toEqual(axis);
    },
  );

  it("rejects keys that name no axis", () => {
    expect(parseSnapshotAxisKey("system:fan")).toBeNull();
    expect(parseSnapshotAxisKey("gpu:usage")).toBeNull();
    expect(parseSnapshotAxisKey("storage:health")).toBeNull();
  });

  it("gives every axis the unit its archive records", () => {
    expect(
      snapshotAxisUnit({ kind: "system", hardwareType: "cpuTemperature" }),
    ).toBe("temperature");
    expect(
      snapshotAxisUnit({ kind: "system", hardwareType: "packagePower" }),
    ).toBe("watt");
    expect(
      snapshotAxisUnit({
        kind: "gpu",
        gpuName: "GPU",
        dataType: "dedicatedMemory",
      }),
    ).toBe("gigabyte");
    expect(
      snapshotAxisUnit({ kind: "gpu", gpuName: "GPU", dataType: "coreClock" }),
    ).toBe("megahertz");
  });

  it("converts temperatures to the setting and GPU memory from KB to GB", () => {
    const cpuTemperature: SnapshotAxis = {
      kind: "system",
      hardwareType: "cpuTemperature",
    };
    expect(displaySnapshotValue(cpuTemperature, 100, "C")).toBe(100);
    expect(displaySnapshotValue(cpuTemperature, 100, "F")).toBe(212);
    expect(
      displaySnapshotValue(
        { kind: "gpu", gpuName: "GPU", dataType: "dedicatedMemory" },
        2 * 1024 * 1024,
        "F",
      ),
    ).toBe(2);
    expect(
      displaySnapshotValue({ kind: "system", hardwareType: "cpu" }, 42.5, "F"),
    ).toBe(42.5);
  });
});
