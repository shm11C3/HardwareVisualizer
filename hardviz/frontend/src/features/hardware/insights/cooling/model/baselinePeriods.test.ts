import { describe, expect, it } from "vitest";
import type {
  CoolingBaselinePeriod,
  CoolingBaselineState,
  HardwareChange,
} from "@/rspc/bindings";
import {
  baselineBeforeChange,
  currentPeriodChange,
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

describe("currentPeriodChange", () => {
  it("is the record the last period starts after", () => {
    expect(currentPeriodChange(periods, [cooler])).toEqual(cooler);
  });

  it("is null before the first change and while a read is missing", () => {
    expect(currentPeriodChange([periods[0]], [cooler])).toBeNull();
    expect(currentPeriodChange(null, [cooler])).toBeNull();
    expect(currentPeriodChange(periods, [])).toBeNull();
  });
});

describe("baselineBeforeChange", () => {
  it("is the baseline the period before the change pinned", () => {
    expect(baselineBeforeChange(periods, "2026-10-24")).toEqual(
      pinned(40, "2026-09-02", "2026-09-08"),
    );
  });

  it("is null when that period never established one", () => {
    expect(
      baselineBeforeChange(
        [{ changeDate: null, baseline: null }, periods[1]],
        "2026-10-24",
      ),
    ).toBeNull();
  });

  it("is unknown without the periods", () => {
    expect(baselineBeforeChange(null, "2026-10-24")).toBeUndefined();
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
      // The current period is still establishing.
      { status: "establishing", qualifyingDays: 2, requiredDays: 7 },
      "C",
    );

    expect(segments.map((segment) => segment.band.value)).toEqual([40]);
    expect(byRowKey.has("2026-10-25")).toBe(false);
  });

  it("draws the current baseline everywhere without the periods", () => {
    const { segments } = placeTimelineBaselines(
      rows,
      (key) => key,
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
});

describe("localDateOf", () => {
  it("formats the local calendar date", () => {
    expect(localDateOf(new Date(2026, 9, 24, 23, 30).getTime())).toBe(
      "2026-10-24",
    );
  });
});
