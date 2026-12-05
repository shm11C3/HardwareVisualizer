import { describe, expect, it } from "vitest";
import type {
  VolumeCapacityRecord,
  VolumeCapacityRecordSeries,
  VolumeCapacitySampleSeries,
} from "@/rspc/bindings";
import {
  capacityPeriodDays,
  capacityVolumes,
  formatCapacityBytes,
  isCapacityPeriod,
  isIsolatedPoint,
  latestUsedBytes,
  recordPoints,
  samplePoints,
  sampleWindow,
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

describe("capacityPeriodDays", () => {
  it("reads 24 hours and 7 days, which daily records cannot", () => {
    expect(capacityPeriodDays("24h", 1_095)).toBe(1);
    expect(capacityPeriodDays("7d", 1_095)).toBe(7);
  });

  it("reads the retention setting for all records", () => {
    expect(capacityPeriodDays("all", 1_095)).toBe(1_095);
  });

  it("rejects a stored value that is not a period", () => {
    expect(isCapacityPeriod("24h")).toBe(true);
    expect(isCapacityPeriod("2y")).toBe(false);
  });
});

describe("samplePoints", () => {
  it("joins samples one interval apart", () => {
    expect(
      samplePoints([
        { sampledAt: "2026-12-05T10:00:00Z", usedBytes: 100 },
        { sampledAt: "2026-12-05T10:10:00Z", usedBytes: 110 },
        { sampledAt: "2026-12-05T10:30:00Z", usedBytes: 120 },
      ]).map((point) => point.used),
    ).toEqual([100, 110, 120]);
  });

  it("breaks the line where a sampling pass was missed", () => {
    const points = samplePoints([
      { sampledAt: "2026-12-05T10:00:00Z", usedBytes: 100 },
      { sampledAt: "2026-12-05T10:30:01Z", usedBytes: 120 },
    ]);

    expect(points.map((point) => point.used)).toEqual([100, null, 120]);
    expect(points[1].time).toBeGreaterThan(points[0].time);
    expect(points[1].time).toBeLessThan(points[2].time);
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
  const range = { since: "2026-12-04", until: "2026-12-05" };

  it("keeps a volume's newest sample as when it was last recorded", () => {
    const series: VolumeCapacitySampleSeries = {
      ...volumeFields,
      isCurrent: false,
      samples: [{ sampledAt: "2026-12-05T10:00:00Z", usedBytes: 100 }],
    };

    const [volume] = capacityVolumes(
      { kind: "samples", volumes: [series] },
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
      { kind: "records", volumes: [series] },
      range,
    );

    expect(volume.lastRecorded).toEqual({ kind: "date", date: "2026-12-04" });
    expect(volume.points.map((point) => point.used)).toEqual([400, null]);
  });
});

describe("formatCapacityBytes", () => {
  it("reads a small volume in MB instead of 0 GB", () => {
    expect(formatCapacityBytes(300_000_000)).toBe("300 MB");
  });

  it("reads GB and TB in decimal units", () => {
    expect(formatCapacityBytes(571_000_000_000)).toBe("571 GB");
    expect(formatCapacityBytes(2_000_000_000_000)).toBe("2.0 TB");
  });
});
