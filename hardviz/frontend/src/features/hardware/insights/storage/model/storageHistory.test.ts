import { describe, expect, it } from "vitest";
import type {
  StorageHealthDeviceHistory_Serialize as StorageHealthDeviceHistory,
  StorageHealthRecord_Serialize as StorageHealthRecord,
} from "@/rspc/bindings";
import {
  chooseSubjectDeviceId,
  counterChange,
  counterSummary,
  dailySeries,
  dailyWrites,
  orderDeviceHistories,
  periodRange,
  reportedSignals,
  WEAR_LIMIT_PERCENT,
  warningSince,
  wearChart,
  wearChartDomain,
  wearDomain,
} from "./storageHistory";

const record = (
  deviceId: string,
  date: string,
  overrides: Partial<StorageHealthRecord> = {},
): StorageHealthRecord => ({
  deviceId,
  displayName: `Disk ${deviceId}`,
  model: null,
  protocol: "NVMe",
  capacityBytes: null,
  date,
  healthStatus: "good",
  warningLevel: "none",
  temperatureCelsius: null,
  powerOnHours: null,
  percentageUsed: null,
  availableSparePercent: null,
  reallocatedSectorCount: null,
  currentPendingSectorCount: null,
  offlineUncorrectableCount: null,
  mediaErrors: null,
  errorLogEntries: null,
  unsafeShutdownCount: null,
  hostWritesBytes: null,
  warningReasons: [],
  collectedAt: `${date}T00:00:00Z`,
  ...overrides,
});

const history = (
  deviceId: string,
  records: StorageHealthRecord[],
  isActive = true,
): StorageHealthDeviceHistory => ({
  deviceId,
  isActive,
  lastSeenAt: records.at(-1)?.collectedAt ?? null,
  records,
});

describe("chooseSubjectDeviceId", () => {
  const good = history("a", [record("a", "2026-12-01")]);
  const warning = history("b", [
    record("b", "2026-12-01", { healthStatus: "warning" }),
  ]);
  const retired = history("c", [record("c", "2026-08-01")], false);

  it("keeps the Selected Storage Device, even when it is no longer active", () => {
    expect(chooseSubjectDeviceId([good, warning, retired], "c")).toBe("c");
  });

  it("falls back to the Focus Storage Device for an unknown selection", () => {
    expect(chooseSubjectDeviceId([good, warning, retired], "gone")).toBe("b");
    expect(chooseSubjectDeviceId([good, warning, retired], null)).toBe("b");
  });

  it("prefers an active device as the focus", () => {
    const failingRetired = history(
      "d",
      [record("d", "2026-08-01", { healthStatus: "critical" })],
      false,
    );
    expect(chooseSubjectDeviceId([good, failingRetired], null)).toBe("a");
  });

  it("opens the dashboard's focus: a device recorded on the latest date", () => {
    const failedEarlier = history("e", [
      record("e", "2026-11-20", { healthStatus: "critical" }),
    ]);
    expect(chooseSubjectDeviceId([failedEarlier, good], null)).toBe("a");
  });

  it("takes the latest date from active devices only, as the dashboard does", () => {
    const unpluggedToday = history(
      "u",
      [record("u", "2026-12-02", { healthStatus: "critical" })],
      false,
    );
    expect(chooseSubjectDeviceId([unpluggedToday, good], null)).toBe("a");
  });

  it("returns null without history", () => {
    expect(chooseSubjectDeviceId([], "a")).toBeNull();
  });
});

describe("orderDeviceHistories", () => {
  it("lists active devices by latest severity, then name, and inactive ones last", () => {
    const histories = [
      history("z", [record("z", "2026-12-01")]),
      history("r", [record("r", "2026-08-01")], false),
      history("a", [record("a", "2026-12-01")]),
      history("w", [record("w", "2026-12-01", { healthStatus: "warning" })]),
    ];
    expect(orderDeviceHistories(histories).map((h) => h.deviceId)).toEqual([
      "w",
      "a",
      "z",
      "r",
    ]);
  });

  it("lists devices recorded on the latest date first, whatever their earlier records", () => {
    const histories = [
      history("old", [
        record("old", "2026-11-20", { healthStatus: "critical" }),
      ]),
      history("now", [record("now", "2026-12-01")]),
    ];
    expect(orderDeviceHistories(histories).map((h) => h.deviceId)).toEqual([
      "now",
      "old",
    ]);
  });
});

describe("warningSince", () => {
  const levels = (...warningLevels: StorageHealthRecord["warningLevel"][]) =>
    warningLevels.map((warningLevel, index) =>
      record("a", `2026-12-0${index + 1}`, { warningLevel }),
    );

  it("is the first record of the warning that is still going on", () => {
    expect(
      warningSince(levels("warning", "none", "warning", "critical"))?.date,
    ).toBe("2026-12-03");
    expect(warningSince(levels("warning", "warning"))?.date).toBe("2026-12-01");
  });

  it("does not count an unknown day as part of the warning", () => {
    expect(warningSince(levels("unknown", "warning"))?.date).toBe("2026-12-02");
  });

  it("is null when the latest record is not a warning", () => {
    expect(warningSince(levels("warning", "unknown"))).toBeNull();
    expect(warningSince(levels("warning", "none"))).toBeNull();
    expect(warningSince([])).toBeNull();
  });
});

describe("dailySeries", () => {
  it("has one point per date and leaves a missing day empty", () => {
    const records = [
      record("a", "2026-12-01", { percentageUsed: 10 }),
      record("a", "2026-12-03", { percentageUsed: 11 }),
    ];
    expect(
      dailySeries(records, "percentageUsed", "2026-11-30", "2026-12-03"),
    ).toEqual([
      { date: "2026-11-30", value: null },
      { date: "2026-12-01", value: 10 },
      { date: "2026-12-02", value: null },
      { date: "2026-12-03", value: 11 },
    ]);
  });
});

describe("dailyWrites", () => {
  it("is the rise since the previous date, and empty after a missing day", () => {
    const records = [
      record("a", "2026-12-01", { hostWritesBytes: 1_000 }),
      record("a", "2026-12-02", { hostWritesBytes: 1_400 }),
      record("a", "2026-12-04", { hostWritesBytes: 2_000 }),
      record("a", "2026-12-05", { hostWritesBytes: 2_050 }),
    ];
    expect(dailyWrites(records, "2026-12-01", "2026-12-05")).toEqual([
      { date: "2026-12-01", value: null },
      { date: "2026-12-02", value: 400 },
      { date: "2026-12-03", value: null },
      { date: "2026-12-04", value: null },
      { date: "2026-12-05", value: 50 },
    ]);
  });
});

describe("wearDomain", () => {
  it("frames the recorded range instead of 0 to 100", () => {
    expect(
      wearDomain([
        { date: "2026-12-01", value: 9 },
        { date: "2026-12-02", value: null },
        { date: "2026-12-03", value: 12 },
      ]),
    ).toEqual([7, 14]);
    expect(wearDomain([{ date: "2026-12-01", value: 1 }])).toEqual([0, 3]);
  });

  it("keeps readings past 100, which an exhausted drive reports", () => {
    expect(wearDomain([{ date: "2026-12-01", value: 105 }])).toEqual([
      103, 107,
    ]);
  });
});

describe("counterChange", () => {
  it("reports the first and last values and the days the counter rose", () => {
    const records = [
      record("a", "2026-12-01", { mediaErrors: 0 }),
      record("a", "2026-12-02", { mediaErrors: null }),
      record("a", "2026-12-03", { mediaErrors: 2 }),
      record("a", "2026-12-04", { mediaErrors: 2 }),
      record("a", "2026-12-05", { mediaErrors: 3 }),
    ];
    expect(counterChange(records, "mediaErrors")).toEqual({
      first: 0,
      last: 3,
      increaseDates: ["2026-12-03", "2026-12-05"],
      totalRise: 3,
    });
  });

  it("counts a rise that later went back down", () => {
    const records = [
      record("a", "2026-12-01", { currentPendingSectorCount: 0 }),
      record("a", "2026-12-02", { currentPendingSectorCount: 2 }),
      record("a", "2026-12-03", { currentPendingSectorCount: 0 }),
    ];
    expect(counterChange(records, "currentPendingSectorCount")).toEqual({
      first: 0,
      last: 0,
      increaseDates: ["2026-12-02"],
      totalRise: 2,
    });
  });

  it("is null for a counter the device never reported", () => {
    expect(
      counterChange([record("a", "2026-12-01")], "reallocatedSectorCount"),
    ).toBeNull();
  });
});

describe("counterSummary", () => {
  it("says no counter is reported rather than that none changed", () => {
    expect(counterSummary([record("a", "2026-12-01")])).toEqual({
      kind: "notReported",
    });
  });

  it("is unchanged when reported counters never rose", () => {
    expect(
      counterSummary([
        record("a", "2026-12-01", { mediaErrors: 1 }),
        record("a", "2026-12-02", { mediaErrors: 1 }),
      ]),
    ).toEqual({ kind: "unchanged" });
  });

  it("lists each counter that rose, with everything it rose by", () => {
    expect(
      counterSummary([
        record("a", "2026-12-01", {
          mediaErrors: 0,
          currentPendingSectorCount: 0,
        }),
        record("a", "2026-12-02", {
          mediaErrors: 2,
          currentPendingSectorCount: 3,
        }),
        record("a", "2026-12-03", {
          mediaErrors: 2,
          currentPendingSectorCount: 0,
        }),
      ]),
    ).toEqual({
      kind: "rose",
      rises: [
        { signal: "mediaErrors", delta: 2 },
        { signal: "currentPendingSectorCount", delta: 3 },
      ],
    });
  });
});

describe("reportedSignals", () => {
  it("keeps only the signals present on at least one day", () => {
    const records = [
      record("a", "2026-12-01", { powerOnHours: 30, temperatureCelsius: 30 }),
      record("a", "2026-12-02", { mediaErrors: 0, percentageUsed: 1 }),
    ];
    expect(reportedSignals(records)).toEqual([
      "percentageUsed",
      "powerOnHours",
      "mediaErrors",
    ]);
  });
});

describe("periodRange", () => {
  it("counts today as the first of the period's local dates", () => {
    const now = new Date(2026, 11, 4, 9, 30);
    expect(periodRange(30, now)).toEqual({
      since: "2026-11-05",
      until: "2026-12-04",
    });
    expect(periodRange(1, now)).toEqual({
      since: "2026-12-04",
      until: "2026-12-04",
    });
  });
});

describe("wearChart", () => {
  const DAY_MS = 24 * 60 * 60 * 1000;
  const dateKey = (daysBefore: number) =>
    new Date(Date.UTC(2026, 11, 5) - daysBefore * DAY_MS)
      .toISOString()
      .slice(0, 10);
  /**
   * `days` daily points ending on 2026-12-05, where wear grows by `perDay`
   * and ends at `last`.
   */
  const wearPoints = (days: number, perDay: number, last: number) =>
    Array.from({ length: days }, (_, index) => {
      const daysBefore = days - 1 - index;
      return { date: dateKey(daysBefore), value: last - daysBefore * perDay };
    });

  it("continues the trend a quarter of the period past the last date", () => {
    const chart = wearChart(wearPoints(40, 0.1, 10), true);

    expect(chart.projected).toBe(true);
    expect(chart.limitDate).toBeNull();
    // 40 recorded dates and 10 future ones.
    expect(chart.points).toHaveLength(50);
    expect(chart.points[39].projected).toBeCloseTo(10);
    expect(chart.points[49]).toMatchObject({ date: "2026-12-15", value: null });
    expect(chart.points[49].projected).toBeCloseTo(11);
    expect(chart.points[38].projected).toBeUndefined();
  });

  it("stops at 100% and says it reached the limit", () => {
    const chart = wearChart(wearPoints(40, 1, 97), true);

    expect(chart.limitDate).toBe("2026-12-08");
    expect(chart.points.at(-1)).toMatchObject({
      date: "2026-12-08",
      projected: WEAR_LIMIT_PERCENT,
    });
  });

  it("marks the limit on its own date when recorded gaps follow it", () => {
    // 25 readings from 75% to 99%, then five dates without one.
    const wear = [
      ...wearPoints(30, 1, 104).slice(0, 25),
      ...wearPoints(5, 0, 0).map(({ date }) => ({ date, value: null })),
    ];
    const chart = wearChart(wear, true);

    expect(chart.limitDate).toBe(wear[25].date);
    expect(chart.points).toHaveLength(30);
    expect(chart.points[25].projected).toBe(WEAR_LIMIT_PERCENT);
    expect(chart.points.at(-1)?.projected).toBeUndefined();
  });

  it("fits only the last 30 dates", () => {
    // Fast wear long ago, flat over the last 30 dates.
    const wear = [
      ...wearPoints(60, 1, 70).slice(0, 30),
      ...wearPoints(30, 0, 70),
    ];

    expect(wearChart(wear, true).projected).toBe(false);
  });

  it("projects nothing for a device that is no longer present", () => {
    expect(wearChart(wearPoints(40, 0.1, 10), false).projected).toBe(false);
  });

  it("projects nothing at or past the limit, or without enough days", () => {
    expect(wearChart(wearPoints(40, 1, 100), true).projected).toBe(false);
    expect(wearChart(wearPoints(13, 1, 10), true).projected).toBe(false);
  });

  it("starts from the newest recorded day when the last dates are gaps", () => {
    const wear = wearPoints(40, 0.1, 10).map((point, index) =>
      index >= 38 ? { ...point, value: null } : point,
    );
    const chart = wearChart(wear, true);

    expect(chart.points[37].projected).toBeCloseTo(9.8);
    expect(chart.points[39].projected).toBeCloseTo(10);
  });
});

describe("wearChartDomain", () => {
  it("covers the projected values as well", () => {
    expect(
      wearChartDomain([
        { date: "2026-12-04", value: 10, projected: 10 },
        { date: "2026-12-05", value: null, projected: 20 },
      ]),
    ).toEqual([8, 22]);
  });
});
