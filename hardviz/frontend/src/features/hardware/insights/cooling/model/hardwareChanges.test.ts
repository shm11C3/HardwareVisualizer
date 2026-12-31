import { describe, expect, it } from "vitest";
import type {
  CoolingLoadBand,
  HardwareChange_Serialize as HardwareChange,
  HardwareChangeBandComparison_Serialize as HardwareChangeBandComparison,
  HardwareChangeBandDeltaComparison_Serialize as HardwareChangeBandDeltaComparison,
  HardwareChangeBandMetricComparison_Serialize as HardwareChangeBandMetricComparison,
  HardwareChangeComparison_Serialize as HardwareChangeComparison,
  HardwareChangePart,
} from "@/rspc/bindings";
import {
  hardwareChangeDateState,
  hardwareChangeDeltaPerWattRows,
  hardwareChangeFanRows,
  hardwareChangeMarkerLabel,
  hardwareChangePowerRows,
  hardwareChangeTemperatureRows,
  hardwareChangeThermalDeltaRows,
  placeHardwareChangeMarkers,
  placeMarkerLabels,
  selectHardwareChangeComparison,
} from "./hardwareChanges";

const change = (
  date: string,
  parts: HardwareChangePart[],
  note: string | null = null,
): HardwareChange => ({ date, parts, note });

const HOUR = 60 * 60 * 1000;

/** Local midnight of `date`, as the archive rows' bucket ends are local. */
const localMidnight = (date: string) => {
  const [year, month, day] = date.split("-").map(Number);
  return new Date(year, month - 1, day).getTime();
};

describe("hardwareChangeMarkerLabel", () => {
  const name = (part: HardwareChangePart) => part.toUpperCase();
  const count = (n: number) => `${n} parts`;

  it("names one or two parts and counts three or more", () => {
    expect(hardwareChangeMarkerLabel(["cooler"], name, count)).toBe("COOLER");
    expect(hardwareChangeMarkerLabel(["cooler", "fan"], name, count)).toBe(
      "COOLER + FAN",
    );
    expect(
      hardwareChangeMarkerLabel(["cpu", "motherboard", "cooler"], name, count),
    ).toBe("3 parts");
  });
});

describe("placeHardwareChangeMarkers", () => {
  it("puts a change on the daily row keyed by its date, and leaves out changes outside the window", () => {
    const rows = [{ key: "2026-10-23" }, { key: "2026-10-24" }];
    const inside = change("2026-10-24", ["cooler"]);

    expect(
      placeHardwareChangeMarkers(
        [change("2026-01-01", ["fan"]), inside],
        rows,
        { kind: "daily" },
      ),
    ).toEqual([{ change: inside, rowKey: "2026-10-24" }]);
  });

  it("puts a change on the first archive bucket that overlaps its local day", () => {
    const midnight = localMidnight("2026-10-24");
    // Six-hour buckets keyed by their end: the one ending at midnight
    // belongs to the day before, the next one is the change day's first.
    const rows = [-6, 0, 6, 12].map((hours) => ({
      key: String(midnight + hours * HOUR),
    }));
    const cooler = change("2026-10-24", ["cooler"]);

    expect(
      placeHardwareChangeMarkers([cooler], rows, {
        kind: "archive",
        stepMs: 6 * HOUR,
      }),
    ).toEqual([{ change: cooler, rowKey: String(midnight + 6 * HOUR) }]);
  });

  it("marks a change whose day starts inside a bucket that straddles midnight", () => {
    const midnight = localMidnight("2026-10-24");
    // A 12-hour bucket from 18:00 the day before to 06:00 on the day.
    const rows = [{ key: String(midnight + 6 * HOUR) }];
    const cooler = change("2026-10-24", ["cooler"]);

    expect(
      placeHardwareChangeMarkers([cooler], rows, {
        kind: "archive",
        stepMs: 12 * HOUR,
      }),
    ).toEqual([{ change: cooler, rowKey: rows[0].key }]);
  });

  it("leaves out a change whose day no archive bucket covers", () => {
    const midnight = localMidnight("2026-10-24");
    const rows = [{ key: String(midnight + 6 * HOUR) }];

    expect(
      placeHardwareChangeMarkers([change("2026-10-20", ["fan"])], rows, {
        kind: "archive",
        stepMs: HOUR,
      }),
    ).toEqual([]);
  });
});

describe("hardwareChangeDateState", () => {
  const range = { earliestDate: "2025-10-31", latestDate: "2026-12-06" };
  const cooler = change("2026-10-24", ["cooler"]);
  const fan = change("2026-11-20", ["fan"]);
  const changes = [cooler, fan];

  it("refuses a date outside the range Core accepts", () => {
    for (const date of ["", "2025-10-30", "2026-12-07"]) {
      expect(hardwareChangeDateState(date, range, changes, null)).toEqual({
        kind: "outOfRange",
        existing: null,
      });
    }
    expect(hardwareChangeDateState("2025-10-31", range, [], null)).toEqual({
      kind: "free",
    });
    expect(hardwareChangeDateState("2026-12-06", range, [], null)).toEqual({
      kind: "free",
    });
  });

  it("still finds a record that aged out of the range", () => {
    const old = change("2025-10-20", ["case"]);
    expect(
      hardwareChangeDateState("2025-10-20", range, [old, ...changes], null),
    ).toEqual({ kind: "outOfRange", existing: old });
    // Its own date, while it is the record being edited, is no other record.
    expect(
      hardwareChangeDateState("2025-10-20", range, [old], "2025-10-20"),
    ).toEqual({ kind: "outOfRange", existing: null });
  });

  it("turns a new record on a taken date into adding parts to that record", () => {
    expect(hardwareChangeDateState("2026-10-24", range, changes, null)).toEqual(
      { kind: "adds", existing: cooler },
    );
  });

  it("blocks an edit onto another record's date, but not onto its own", () => {
    expect(
      hardwareChangeDateState("2026-10-24", range, changes, "2026-11-20"),
    ).toEqual({ kind: "taken", existing: cooler });
    expect(
      hardwareChangeDateState("2026-11-20", range, changes, "2026-11-20"),
    ).toEqual({ kind: "free" });
    expect(
      hardwareChangeDateState("2026-11-21", range, changes, "2026-11-20"),
    ).toEqual({ kind: "free" });
  });
});

describe("selectHardwareChangeComparison", () => {
  const expired = (changeDate: string): HardwareChangeComparison => ({
    changeDate,
    windowDays: 7,
    state: { status: "evidenceExpired" },
  });
  const comparisons = [expired("2026-09-01"), expired("2026-10-24")];

  it("shows the latest change unless another one is selected", () => {
    expect(selectHardwareChangeComparison(comparisons, null)?.changeDate).toBe(
      "2026-10-24",
    );
    expect(
      selectHardwareChangeComparison(comparisons, "2026-09-01")?.changeDate,
    ).toBe("2026-09-01");
  });

  it("falls back to the latest change when the selected one is gone", () => {
    expect(
      selectHardwareChangeComparison(comparisons, "2026-01-01")?.changeDate,
    ).toBe("2026-10-24");
    expect(selectHardwareChangeComparison([], null)).toBeNull();
  });
});

describe("hardwareChangeTemperatureRows", () => {
  const band = (
    name: CoolingLoadBand,
    before: number | null,
    after: number | null,
    minutes: [number, number] = [210, 210],
  ): HardwareChangeBandComparison => ({
    band: name,
    before: { temperatureAvg: before, sampleMinutes: minutes[0] },
    after: { temperatureAvg: after, sampleMinutes: minutes[1] },
    comparability:
      minutes[0] >= 30 && minutes[1] >= 30
        ? "comparable"
        : "tooFewSampleMinutes",
  });

  it("pairs before and after with a neutral signed delta, in the display unit", () => {
    expect(
      hardwareChangeTemperatureRows([band("idle", 40, 35.5)], "C", 30),
    ).toEqual([
      {
        band: "idle",
        cell: {
          kind: "compared",
          before: "40.0°C",
          after: "35.5°C",
          delta: "−4.5°C",
        },
      },
    ]);
    // A delta converts by scale only, an absolute reading with the offset.
    expect(
      hardwareChangeTemperatureRows([band("idle", 40, 35)], "F", 30)[0].cell,
    ).toEqual({
      kind: "compared",
      before: "104.0°F",
      after: "95.0°F",
      delta: "−9.0°F",
    });
  });

  it("withholds a band short of minutes and says by how much", () => {
    expect(
      hardwareChangeTemperatureRows(
        [band("high", 70, null, [45, 12])],
        "C",
        30,
      )[0].cell,
    ).toEqual({
      kind: "withheld",
      beforeMinutes: 45,
      afterMinutes: 12,
      requiredMinutes: 30,
    });
  });
});

describe("hardwareChangeThermalDeltaRows", () => {
  it("shows the Thermal Delta as a difference, converted by scale only", () => {
    const delta: HardwareChangeBandDeltaComparison = {
      band: "idle",
      before: { deltaAvg: 15, sampleMinutes: 210 },
      after: { deltaAvg: 11, sampleMinutes: 210 },
      comparability: "comparable",
      deltaPerWatt: {
        before: null,
        after: null,
        comparability: "tooFewSampleMinutes",
      },
    };

    expect(hardwareChangeThermalDeltaRows([delta], "F", 30)[0].cell).toEqual({
      kind: "compared",
      before: "27.0°F",
      after: "19.8°F",
      delta: "−7.2°F",
    });
  });
});

describe("power, fan and ΔT-per-watt rows", () => {
  const metric = (
    band: CoolingLoadBand,
    before: number | null,
    after: number | null,
    minutes: [number, number] = [210, 210],
  ): HardwareChangeBandMetricComparison => ({
    band,
    before: { avg: before, sampleMinutes: minutes[0] },
    after: { avg: after, sampleMinutes: minutes[1] },
    comparability:
      minutes[0] >= 30 && minutes[1] >= 30
        ? "comparable"
        : "tooFewSampleMinutes",
  });

  it("writes package power in watts with a signed difference", () => {
    expect(
      hardwareChangePowerRows([metric("idle", 20, 15.5)], 30)[0].cell,
    ).toEqual({
      kind: "compared",
      before: "20.0 W",
      after: "15.5 W",
      delta: "−4.5 W",
    });
  });

  it("writes fan speed in whole rpm", () => {
    expect(
      hardwareChangeFanRows([metric("idle", 912.4, 701.6)], 30)[0].cell,
    ).toEqual({
      kind: "compared",
      before: "912 rpm",
      after: "702 rpm",
      delta: "−211 rpm",
    });
    expect(
      hardwareChangeFanRows([metric("high", 1800, null, [40, 0])], 30)[0].cell,
    ).toEqual({
      kind: "withheld",
      beforeMinutes: 40,
      afterMinutes: 0,
      requiredMinutes: 30,
    });
  });

  it("writes ΔT per watt from each side's fit, scaled for °F", () => {
    const band = (
      before: { slope: number; pairedMinutes: number } | null,
      after: { slope: number; pairedMinutes: number } | null,
      comparability: "comparable" | "tooFewSampleMinutes",
    ): HardwareChangeBandDeltaComparison => ({
      band: "idle",
      before: { deltaAvg: 15, sampleMinutes: 210 },
      after: { deltaAvg: 11, sampleMinutes: 210 },
      comparability: "comparable",
      deltaPerWatt: { before, after, comparability },
    });

    expect(
      hardwareChangeDeltaPerWattRows(
        [
          band(
            { slope: 0.5, pairedMinutes: 70 },
            { slope: 0.4, pairedMinutes: 70 },
            "comparable",
          ),
        ],
        "C",
        60,
      )[0].cell,
    ).toEqual({
      kind: "compared",
      before: "0.50 K/W",
      after: "0.40 K/W",
      delta: "−0.10 K/W",
    });
    expect(
      hardwareChangeDeltaPerWattRows(
        [
          band(
            { slope: 0.5, pairedMinutes: 70 },
            { slope: 0.4, pairedMinutes: 70 },
            "comparable",
          ),
        ],
        "F",
        60,
      )[0].cell,
    ).toMatchObject({ before: "0.90 °F/W", after: "0.72 °F/W" });
    // Both sides fitted, one short of the bar: the real paired minutes.
    expect(
      hardwareChangeDeltaPerWattRows(
        [
          band(
            { slope: 0.5, pairedMinutes: 7 },
            { slope: 0.4, pairedMinutes: 70 },
            "tooFewSampleMinutes",
          ),
        ],
        "C",
        60,
      )[0].cell,
    ).toEqual({
      kind: "withheld",
      beforeMinutes: 7,
      afterMinutes: 70,
      requiredMinutes: 60,
    });
    // A side with no fit may have many paired minutes that did not vary, so
    // no count is claimed for it.
    expect(
      hardwareChangeDeltaPerWattRows(
        [band({ slope: 0.5, pairedMinutes: 70 }, null, "tooFewSampleMinutes")],
        "C",
        60,
      )[0].cell,
    ).toEqual({ kind: "noFit" });
  });
});

describe("placeMarkerLabels", () => {
  const plot = { left: 0, right: 600 };
  const box = (x: number, width = 40) => ({ x, width });

  it("labels to the right in the left half and to the left in the right half", () => {
    expect(placeMarkerLabels([box(100), box(500)], plot)).toEqual([
      { left: 100, tier: 0 },
      { left: 460, tier: 0 },
    ]);
  });

  it("flips a colliding label to the other side when it fits there", () => {
    // 290 would label to the right and run into the label of 300, which
    // labels to its left; flipped, it sits clear on the left.
    expect(placeMarkerLabels([box(300), box(310)], plot)).toEqual([
      { left: 260, tier: 0 },
      { left: 310, tier: 0 },
    ]);
  });

  it("moves a label up a tier when neither side is free", () => {
    expect(placeMarkerLabels([box(100), box(110), box(120)], plot)).toEqual([
      { left: 100, tier: 0 },
      { left: 110, tier: 1 },
      { left: 120, tier: 2 },
    ]);
  });

  it("never flips a label off the plot", () => {
    // Flipped, the second label would start at -20.
    expect(placeMarkerLabels([box(10), box(20)], plot)).toEqual([
      { left: 10, tier: 0 },
      { left: 20, tier: 1 },
    ]);
  });

  it("answers in the order it was given", () => {
    expect(placeMarkerLabels([box(500), box(100)], plot)).toEqual([
      { left: 460, tier: 0 },
      { left: 100, tier: 0 },
    ]);
  });
});
