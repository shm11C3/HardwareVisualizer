import { describe, expect, it } from "vitest";
import {
  DEFAULT_PERFORMANCE_POWER_MODE,
  DEFAULT_PERFORMANCE_VIEW,
  defaultPerformanceCustomLayout,
  normalizePerformanceCustomLayout,
  normalizePerformanceDiscoveredPanels,
  normalizePerformancePowerMode,
  normalizePerformanceView,
  performanceCustomLayoutsEqual,
} from "./performanceLayout";

const ALL_PANELS = [
  "usageGraphs",
  "processTable",
  "perCore",
  "motherboardSensors",
  "power",
  "network",
  "externalSensorDevices",
  "gpuClocks",
];

describe("performance view normalization", () => {
  it("falls back to Panels for an unknown view", () => {
    expect(normalizePerformanceView("analysis")).toBe(DEFAULT_PERFORMANCE_VIEW);
  });

  it("maps the retired Detailed and Custom presets onto Panels", () => {
    expect(normalizePerformanceView("detailed")).toBe("panels");
    expect(normalizePerformanceView("custom")).toBe("panels");
  });

  it("keeps Compact and Monitor selections", () => {
    expect(normalizePerformanceView("compact")).toBe("compact");
    expect(normalizePerformanceView("monitor")).toBe("monitor");
  });
});

describe("Performance Power Draw mode normalization", () => {
  it("keeps supported modes", () => {
    expect(normalizePerformancePowerMode("current")).toBe("current");
    expect(normalizePerformancePowerMode("graph")).toBe("graph");
  });

  it("falls back to Current for an unknown mode", () => {
    expect(normalizePerformancePowerMode("overlay")).toBe(
      DEFAULT_PERFORMANCE_POWER_MODE,
    );
  });
});

describe("performance layout normalization", () => {
  it("keeps known order and visibility while dropping unknown panels", () => {
    expect(
      normalizePerformanceCustomLayout({
        order: ["processTable", "futurePanel", "usageGraphs"],
        visible: ["processTable", "futurePanel"],
      }),
    ).toEqual({
      order: [
        "processTable",
        "usageGraphs",
        "perCore",
        "motherboardSensors",
        "power",
        "network",
        "externalSensorDevices",
        "gpuClocks",
      ],
      visible: ["processTable"],
    });
  });

  it("appends new panels without overriding stored visibility", () => {
    expect(
      normalizePerformanceCustomLayout({
        order: ["usageGraphs", "processTable"],
        visible: ["usageGraphs", "processTable"],
      }),
    ).toEqual({
      order: ALL_PANELS,
      visible: ["usageGraphs", "processTable"],
    });
  });

  it("preserves a limited stored visibility selection", () => {
    expect(
      normalizePerformanceCustomLayout({
        order: ["usageGraphs"],
        visible: ["usageGraphs"],
      }),
    ).toEqual({
      order: ALL_PANELS,
      visible: ["usageGraphs"],
    });
  });

  it("preserves an explicit empty stored visibility selection", () => {
    expect(
      normalizePerformanceCustomLayout({
        order: ["usageGraphs", "processTable", "perCore", "motherboardSensors"],
        visible: [],
      }).visible,
    ).toEqual([]);
  });

  it("drops the retired currentValues panel from legacy layouts", () => {
    expect(
      normalizePerformanceCustomLayout({
        order: ["currentValues", "usageGraphs", "processTable"],
        visible: ["currentValues", "usageGraphs"],
      }),
    ).toEqual({
      order: ALL_PANELS,
      visible: ["usageGraphs"],
    });
  });

  it("uses the fresh visibility when the stored field is malformed", () => {
    expect(
      normalizePerformanceCustomLayout({
        order: ["usageGraphs"],
        visible: "usageGraphs",
      }).visible,
    ).toEqual(defaultPerformanceCustomLayout().visible);
  });

  it("shows every panel in a fresh layout so none goes unnoticed (#2293)", () => {
    expect(defaultPerformanceCustomLayout()).toEqual({
      order: ALL_PANELS,
      visible: ALL_PANELS,
    });
  });

  it("keeps a stored pre-#2293 layout's visibility and order exactly", () => {
    const stored = {
      order: ALL_PANELS,
      visible: ["usageGraphs", "processTable", "power"],
    };

    expect(normalizePerformanceCustomLayout(stored)).toEqual(stored);
  });

  it("appends a panel missing from a stored order but leaves it hidden", () => {
    expect(
      normalizePerformanceCustomLayout({
        order: ["power", "usageGraphs", "processTable", "perCore"],
        visible: ["power", "usageGraphs"],
      }),
    ).toEqual({
      order: [
        "power",
        "usageGraphs",
        "processTable",
        "perCore",
        "motherboardSensors",
        "network",
        "externalSensorDevices",
        "gpuClocks",
      ],
      visible: ["power", "usageGraphs"],
    });
  });

  it("adds the cooling and power devices panel hidden to an existing layout", () => {
    const existing = {
      order: [
        "usageGraphs",
        "processTable",
        "perCore",
        "motherboardSensors",
        "power",
        "network",
      ],
      visible: ["usageGraphs", "processTable", "network"],
    };

    expect(normalizePerformanceCustomLayout(existing)).toEqual({
      order: ALL_PANELS,
      visible: ["usageGraphs", "processTable", "network"],
    });
  });

  it("falls back to the fresh layout for malformed values", () => {
    expect(normalizePerformanceCustomLayout(null)).toEqual(
      defaultPerformanceCustomLayout(),
    );
  });

  it("treats malformed persisted objects as unequal so they are rewritten", () => {
    expect(
      performanceCustomLayoutsEqual({}, normalizePerformanceCustomLayout({})),
    ).toBe(false);
  });
});

describe("discovered panel normalization", () => {
  it("drops unknown and duplicate ids so a stale store cannot suppress a badge by accident", () => {
    expect(
      normalizePerformanceDiscoveredPanels([
        "perCore",
        "futurePanel",
        "perCore",
        "power",
      ]),
    ).toEqual(["perCore", "power"]);
    expect(normalizePerformanceDiscoveredPanels("perCore")).toEqual([]);
  });
});
