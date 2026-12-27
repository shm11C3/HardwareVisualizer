import { describe, expect, it } from "vitest";
import type {
  VolumeCapacityRecord,
  VolumeCapacityRecordSeries_Serialize as VolumeCapacityRecordSeries,
  VolumeCapacitySampleSeries_Serialize as VolumeCapacitySampleSeries,
} from "@/rspc/bindings";
import { MIN_TREND_RECORDS } from "./trend";
import {
  type CapacityVolume,
  capacityVolumes,
  chartPoints,
  isIsolatedPoint,
  latestUsedBytes,
  projectCapacity,
  projectionEnd,
  recordPoints,
  samplePoints,
  sampleWindow,
  trendBytesPerDay,
  usedPercent,
} from "./volumeCapacity";

const record = (date: string, endUsedBytes: number): VolumeCapacityRecord => ({
  date,
  startUsedBytes: endUsedBytes - 10,
  endUsedBytes,
  minUsedBytes: endUsedBytes - 10,
  maxUsedBytes: endUsedBytes,
  sampleCount: 100,
});

const volumeFields = {
  volumeId: "volume:hmac-sha256:v1:00",
  mountPoint: "C:\\",
  totalBytes: 1_000,
  isCurrent: true,
  lastSampledAt: "2026-12-05T10:00:00Z",
};

describe("samplePoints", () => {
  it("joins samples one interval apart", () => {
    expect(
      samplePoints(
        [
          { sampledAt: "2026-12-05T10:00:00Z", usedBytes: 100 },
          { sampledAt: "2026-12-05T10:10:00Z", usedBytes: 110 },
          { sampledAt: "2026-12-05T10:30:00Z", usedBytes: 120 },
        ],
        600,
      ).map((point) => point.used),
    ).toEqual([100, 110, 120]);
  });

  it("breaks the line where a sampling pass was missed", () => {
    const points = samplePoints(
      [
        { sampledAt: "2026-12-05T10:00:00Z", usedBytes: 100 },
        { sampledAt: "2026-12-05T10:30:01Z", usedBytes: 120 },
      ],
      600,
    );

    expect(points.map((point) => point.used)).toEqual([100, null, 120]);
    expect(points[1].time).toBeGreaterThan(points[0].time);
    expect(points[1].time).toBeLessThan(points[2].time);
  });
});

describe("samplePoints with another interval", () => {
  it("reads a gap against the interval the backend samples on", () => {
    const samples = [
      { sampledAt: "2026-12-05T10:00:00Z", usedBytes: 100 },
      { sampledAt: "2026-12-05T10:30:01Z", usedBytes: 120 },
    ];

    expect(samplePoints(samples, 3_600).map((point) => point.used)).toEqual([
      100, 120,
    ]);
  });
});

describe("recordPoints", () => {
  it("has one point per date with a gap where the app did not run", () => {
    const points = recordPoints(
      [record("2026-12-03", 300), record("2026-12-05", 500)],
      "2026-12-02",
      "2026-12-05",
    );

    expect(points.map((point) => point.used)).toEqual([null, 300, null, 500]);
    expect(points[0].time).toBe(Date.UTC(2026, 11, 2));
  });
});

describe("isIsolatedPoint", () => {
  it("marks a point with gaps on both sides", () => {
    const points = [
      { time: 0, used: null },
      { time: 1, used: 5 },
      { time: 2, used: null },
      { time: 3, used: 6 },
      { time: 4, used: 7 },
    ];

    expect(isIsolatedPoint(points, 1)).toBe(true);
    expect(isIsolatedPoint(points, 3)).toBe(false);
  });
});

describe("latestUsedBytes", () => {
  it("reads the newest point that is not a gap", () => {
    expect(
      latestUsedBytes([
        { time: 0, used: 5 },
        { time: 1, used: 6 },
        { time: 2, used: null },
      ]),
    ).toBe(6);
    expect(latestUsedBytes([{ time: 0, used: null }])).toBeNull();
  });
});

describe("usedPercent", () => {
  it("rounds to whole percent and treats a zero size as empty", () => {
    expect(usedPercent(604, 1_000)).toBe(60);
    expect(usedPercent(5, 0)).toBe(0);
  });
});

describe("sampleWindow", () => {
  it("covers the period's days back from now", () => {
    expect(sampleWindow(1, 100_000_000)).toEqual({
      from: 100_000_000 - 24 * 60 * 60 * 1000,
      to: 100_000_000,
    });
  });
});

describe("capacityVolumes", () => {
  const dates = { since: "2026-12-04", until: "2026-12-05" };
  const range = { kind: "records" as const, ...dates };

  it("keeps a volume's newest sample as when it was last recorded", () => {
    const series: VolumeCapacitySampleSeries = {
      ...volumeFields,
      isCurrent: false,
      samples: [{ sampledAt: "2026-12-05T10:00:00Z", usedBytes: 100 }],
    };

    const [volume] = capacityVolumes(
      {
        kind: "samples",
        sampleIntervalSeconds: 600,
        volumes: [series],
        trendRecords: [],
      },
      dates,
      range,
    );

    expect(volume.isCurrent).toBe(false);
    expect(volume.lastRecorded).toEqual({
      kind: "instant",
      at: "2026-12-05T10:00:00Z",
    });
    expect(volume.points).toHaveLength(1);
  });

  it("falls back to the newest record's date once the samples expired", () => {
    const series: VolumeCapacityRecordSeries = {
      ...volumeFields,
      isCurrent: false,
      lastSampledAt: null,
      records: [record("2026-12-04", 400)],
    };

    const [volume] = capacityVolumes(
      { kind: "records", volumes: [series], trendRecords: [] },
      dates,
      range,
    );

    expect(volume.lastRecorded).toEqual({ kind: "date", date: "2026-12-04" });
    expect(volume.points.map((point) => point.used)).toEqual([400, null]);
  });
});

const DAY_MS = 24 * 60 * 60 * 1000;

/** Daily records ending on 2026-12-05, growing `perDay` bytes a day. */
const growingRecords = (count: number, perDay: number, last = 500) =>
  Array.from({ length: count }, (_, index) => {
    const daysBefore = count - 1 - index;
    const date = new Date(Date.UTC(2026, 11, 5) - daysBefore * DAY_MS)
      .toISOString()
      .slice(0, 10);
    return record(date, last - daysBefore * perDay);
  });

describe("trendBytesPerDay", () => {
  it("fits the growth per day of the daily end values", () => {
    expect(trendBytesPerDay(growingRecords(MIN_TREND_RECORDS, 4))).toBe(4);
  });

  it("needs the minimum number of daily records", () => {
    expect(trendBytesPerDay(growingRecords(MIN_TREND_RECORDS - 1, 4))).toBe(
      null,
    );
  });

  it("fits across days the app did not run", () => {
    const records = growingRecords(30, 2).filter((_, index) => index % 2 === 0);

    expect(records).toHaveLength(15);
    expect(trendBytesPerDay(records)).toBeCloseTo(2);
  });

  it("projects nothing from a flat or shrinking trend", () => {
    expect(trendBytesPerDay(growingRecords(20, 0))).toBe(null);
    expect(trendBytesPerDay(growingRecords(20, -3))).toBe(null);
  });
});

describe("projectionEnd", () => {
  it("reaches a quarter of the shown period past its end", () => {
    expect(projectionEnd({ kind: "samples", from: 0, to: 4 * DAY_MS })).toBe(
      5 * DAY_MS,
    );
    expect(
      projectionEnd({
        kind: "records",
        since: "2026-11-07",
        until: "2026-12-05",
      }),
    ).toBe(Date.UTC(2026, 11, 5) + 7 * DAY_MS);
  });
});

describe("projectCapacity", () => {
  const now = Date.UTC(2026, 11, 5, 12);
  const volume = {
    isCurrent: true,
    totalBytes: 1_000,
    points: [
      { time: now - DAY_MS, used: 496 },
      { time: now, used: 500 },
      { time: now + 1, used: null },
    ],
  };

  it("continues the trend from the newest point to the chart's end", () => {
    expect(
      projectCapacity(volume, growingRecords(20, 4), now + 10 * DAY_MS),
    ).toEqual({
      from: { time: now, used: 500 },
      to: { time: now + 10 * DAY_MS, used: 540 },
      reachesTotal: false,
    });
  });

  it("stops where the line reaches the total size", () => {
    expect(
      projectCapacity(volume, growingRecords(20, 100), now + 10 * DAY_MS),
    ).toEqual({
      from: { time: now, used: 500 },
      to: { time: now + 5 * DAY_MS, used: 1_000 },
      reachesTotal: true,
    });
  });

  it("projects nothing for a volume that is no longer mounted", () => {
    expect(
      projectCapacity(
        { ...volume, isCurrent: false },
        growingRecords(20, 4),
        now + DAY_MS,
      ),
    ).toBe(null);
  });

  it("projects nothing for a full volume or without enough records", () => {
    expect(
      projectCapacity(
        { ...volume, points: [{ time: now, used: 1_000 }] },
        growingRecords(20, 4),
        now + DAY_MS,
      ),
    ).toBe(null);
    expect(projectCapacity(volume, growingRecords(5, 4), now + DAY_MS)).toBe(
      null,
    );
  });
});

describe("chartPoints", () => {
  const base: CapacityVolume = {
    volumeId: "volume:hmac-sha256:v1:00",
    mountPoint: "C:\\",
    totalBytes: 1_000,
    isCurrent: true,
    lastRecorded: null,
    points: [
      { time: 1, used: 400 },
      { time: 2, used: 500 },
      { time: 3, used: null },
    ],
    projection: null,
  };

  it("leaves the points alone without a projection", () => {
    expect(chartPoints(base)).toBe(base.points);
  });

  it("starts the projected line on the newest point and adds its end", () => {
    expect(
      chartPoints({
        ...base,
        projection: {
          from: { time: 2, used: 500 },
          to: { time: 10, used: 600 },
          reachesTotal: false,
        },
      }),
    ).toEqual([
      { time: 1, used: 400 },
      { time: 2, used: 500, projected: 500 },
      { time: 3, used: null },
      { time: 10, used: null, projected: 600 },
    ]);
  });
});

describe("capacityVolumes projection", () => {
  it("fits each volume to its own trend records", () => {
    const series: VolumeCapacityRecordSeries = {
      ...volumeFields,
      records: [record("2026-12-05", 500)],
    };

    const [volume] = capacityVolumes(
      {
        kind: "records",
        volumes: [series],
        trendRecords: [{ ...series, records: growingRecords(20, 4) }],
      },
      { since: "2026-12-05", until: "2026-12-05" },
      { kind: "records", since: "2026-11-06", until: "2026-12-05" },
    );

    expect(volume.projection?.from).toEqual({
      time: Date.UTC(2026, 11, 5),
      used: 500,
    });
    expect(volume.projection?.reachesTotal).toBe(false);
  });
});
