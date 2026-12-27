import { describe, expect, it } from "vitest";
import type {
  CoolingBaselinePeriod_Serialize as CoolingBaselinePeriod,
  CoolingBaselineState,
  HardwareChange_Serialize as HardwareChange,
} from "@/rspc/bindings";
import {
  currentChangeDate,
  currentPeriodChange,
  deleteConsequence,
  localDateOf,
  placeTimelineBaselines,
} from "./baselinePeriods";

const pinned = (idleTemperatureAvg: number, start: string, end: string) => ({
  idleTemperatureAvg,
  windowStartDate: start,
  windowEndDate: end,
});

const periods: CoolingBaselinePeriod[] = [
  { changeDate: null, baseline: pinned(40, "2026-09-02", "2026-09-08") },
  {
    changeDate: "2026-10-24",
    baseline: pinned(32, "2026-10-25", "2026-10-31"),
  },
];

const established = (idleTemperatureAvg: number): CoolingBaselineState => ({
  status: "established",
  idleTemperatureAvg,
  windowStartDate: "2026-10-25",
  windowEndDate: "2026-10-31",
  sampleMinutes: 420,
});

const cooler: HardwareChange = {
  date: "2026-10-24",
  parts: ["cooler"],
  note: null,
};

const fans: HardwareChange = {
  date: "2026-09-20",
  parts: ["fan"],
  note: null,
};

describe("currentPeriodChange", () => {
  it("is the latest record on or before today", () => {
    expect(currentPeriodChange([fans, cooler], "2026-11-01")).toEqual(cooler);
    // A change recorded today already starts the current period, as in Core.
    expect(currentPeriodChange([cooler, fans], "2026-10-24")).toEqual(cooler);
    expect(currentChangeDate([fans, cooler], "2026-10-23")).toBe("2026-09-20");
  });

  it("is null before the first change", () => {
    expect(currentPeriodChange([], "2026-11-01")).toBeNull();
    expect(currentPeriodChange([cooler], "2026-10-23")).toBeNull();
  });
});

describe("deleteConsequence", () => {
  const threePeriods: CoolingBaselinePeriod[] = [
    { changeDate: null, baseline: pinned(40, "2026-09-02", "2026-09-08") },
    {
      changeDate: "2026-09-20",
      baseline: pinned(36, "2026-09-21", "2026-09-27"),
    },
    periods[1],
  ];

  it("hands the present back to the period before the current change", () => {
    expect(
      deleteConsequence(
        threePeriods,
        [fans, cooler],
        "2026-10-24",
        "2026-11-01",
      ),
    ).toEqual({
      kind: "current",
      before: pinned(36, "2026-09-21", "2026-09-27"),
    });
  });

  it("keeps the current baseline when a later change starts the period", () => {
    expect(
      deleteConsequence(
        threePeriods,
        [fans, cooler],
        "2026-09-20",
        "2026-11-01",
      ),
    ).toEqual({ kind: "earlier" });
  });

  it("has no window when the period before never established one", () => {
    expect(
      deleteConsequence(
        [{ changeDate: null, baseline: null }, periods[1]],
        [cooler],
        "2026-10-24",
        "2026-11-01",
      ),
    ).toEqual({ kind: "current", before: null });
  });

  it("is unknown without the periods", () => {
    expect(
      deleteConsequence(null, [cooler], "2026-10-24", "2026-11-01"),
    ).toEqual({ kind: "current", before: undefined });
  });
});

describe("placeTimelineBaselines", () => {
  const rows = [
    "2026-10-22",
    "2026-10-23",
    "2026-10-24",
    "2026-10-25",
    "2026-10-26",
  ].map((key) => ({ key }));

  it("draws each period's baseline over its own days, meeting at the next period", () => {
    const { segments, byRowKey } = placeTimelineBaselines(
      rows,
      (key) => key,
      periods,
      "2026-10-24",
      established(32),
      "C",
    );

    // The change day stays with the period before.
    expect(segments).toEqual([
      {
        x1: "2026-10-22",
        x2: "2026-10-25",
        band: { value: 40, lower: 38, upper: 42 },
      },
      {
        x1: "2026-10-25",
        x2: "2026-10-26",
        band: { value: 32, lower: 30, upper: 34 },
      },
    ]);
    expect(byRowKey.get("2026-10-24")?.value).toBe(40);
    expect(byRowKey.get("2026-10-25")?.value).toBe(32);
  });

  it("leaves a period without a baseline blank", () => {
    const { segments, byRowKey } = placeTimelineBaselines(
      rows,
      (key) => key,
      periods,
      "2026-10-24",
      // The current period is still establishing.
      { status: "establishing", qualifyingDays: 2, requiredDays: 7 },
      "C",
    );

    expect(segments.map((segment) => segment.band.value)).toEqual([40]);
    expect(byRowKey.has("2026-10-25")).toBe(false);
  });

  it("draws only the current period's baseline while the periods are unknown", () => {
    const { segments, byRowKey } = placeTimelineBaselines(
      rows,
      (key) => key,
      null,
      "2026-10-24",
      established(32),
      "C",
    );

    // The days before the change keep no band: today's is not theirs.
    expect(segments).toEqual([
      {
        x1: "2026-10-25",
        x2: "2026-10-26",
        band: { value: 32, lower: 30, upper: 34 },
      },
    ]);
    expect(byRowKey.has("2026-10-24")).toBe(false);
  });

  it("draws the current baseline everywhere when there is no change", () => {
    const { segments } = placeTimelineBaselines(
      rows,
      (key) => key,
      null,
      null,
      established(40),
      "C",
    );

    expect(segments).toEqual([
      {
        x1: "2026-10-22",
        x2: "2026-10-26",
        band: { value: 40, lower: 38, upper: 42 },
      },
    ]);
  });

  it("draws nothing while neither the periods nor the changes are known", () => {
    expect(
      placeTimelineBaselines(
        rows,
        (key) => key,
        null,
        undefined,
        established(40),
        "C",
      ).segments,
    ).toEqual([]);
  });
});

describe("localDateOf", () => {
  it("formats the local calendar date", () => {
    expect(localDateOf(new Date(2026, 9, 24, 23, 30).getTime())).toBe(
      "2026-10-24",
    );
  });
});
