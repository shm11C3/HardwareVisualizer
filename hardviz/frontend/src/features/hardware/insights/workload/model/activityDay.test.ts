import { describe, expect, it } from "vitest";
import { buildWorkloadPeriods } from "@/e2e/fixtures/archive";
import type { WorkloadPeriod_Serialize as WorkloadPeriod } from "@/rspc/bindings";
import {
  averageCpuThreads,
  fillTimeline,
  groupPeriodsByDay,
  timelineBucketMs,
  timelineTicks,
  timelineWindow,
  workloadDriver,
} from "./activityDay";

const HOUR_MS = 60 * 60 * 1000;

const read = buildWorkloadPeriods(new Date(2026, 11, 20, 12).toISOString());
if (read.kind !== "available") {
  throw new Error("fixture must be available");
}
const { rule, periods } = read;

const between = (start: Date, end: Date): WorkloadPeriod => ({
  ...periods[0],
  start: start.toISOString(),
  end: end.toISOString(),
});

describe("activityDay", () => {
  it("keeps a period that runs past midnight on the day it started", () => {
    const late = between(
      new Date(2026, 11, 19, 23, 40),
      new Date(2026, 11, 20, 0, 20),
    );
    const early = between(
      new Date(2026, 11, 20, 9, 0),
      new Date(2026, 11, 20, 9, 30),
    );

    expect(groupPeriodsByDay([late, early])).toEqual([
      { date: new Date(2026, 11, 20).getTime(), periods: [early] },
      { date: new Date(2026, 11, 19).getTime(), periods: [late] },
    ]);
    expect(timelineWindow([late])).toEqual({
      start: new Date(2026, 11, 19, 23).getTime(),
      end: new Date(2026, 11, 20, 1).getTime(),
    });
  });

  it("labels few enough hours to read, however long the window", () => {
    const start = new Date(2026, 11, 20).getTime();
    expect(timelineTicks({ start, end: start + 2 * HOUR_MS })).toHaveLength(3);
    for (const hours of [8, 24, 40, 400]) {
      expect(
        timelineTicks({ start, end: start + hours * HOUR_MS }).length,
      ).toBeLessThanOrEqual(9);
    }
  });

  it("leaves a bucket the archive did not record empty, not zero", () => {
    const window = { start: 0, end: HOUR_MS };
    const bucketMs = timelineBucketMs(window);
    expect(bucketMs).toBe(60_000);
    const values = fillTimeline(
      [
        { timestamp: 0, value: 10 },
        { timestamp: 2 * bucketMs, value: 30 },
      ],
      window,
      bucketMs,
    );
    expect(values).toHaveLength(61);
    expect(values.slice(0, 3)).toEqual([10, null, 30]);
  });

  it("reads epoch-aligned buckets for an hour that is not aligned to them", () => {
    // 08:00 in Nepal is 02:15 UTC, an odd minute between two-minute buckets.
    const start = Date.UTC(2026, 11, 20, 2, 15);
    const window = { start, end: start + 6 * HOUR_MS };
    const bucketMs = timelineBucketMs(window);
    expect(bucketMs).toBe(120_000);
    const aligned = start - 60_000;
    const values = fillTimeline(
      [
        { timestamp: aligned, value: 10 },
        { timestamp: aligned + bucketMs, value: 20 },
      ],
      window,
      bucketMs,
    );
    expect(values.slice(0, 3)).toEqual([10, 20, null]);
  });

  it("names the resource that put the period in the list", () => {
    const driver = (name: string) => {
      const period = periods.find((p) => p.process_name === name);
      if (!period) {
        throw new Error(`fixture must hold ${name}`);
      }
      return workloadDriver(period, rule);
    };
    // The encoder's CPU usage never reached the rule.
    expect(driver("fixture-encoder")).toBe("gpu");
    expect(driver("rustc")).toBe("cpu");
    expect(driver("javaw.exe")).toBe("cpu");
    // The game reached both and used the GPU more.
    expect(driver("fixture-game")).toBe("gpu");
  });

  it("reads the average CPU usage as threads, and nothing as nothing", () => {
    const using = (avg: number | null): WorkloadPeriod => ({
      ...periods[0],
      process_cpu_usage: { avg, max: avg, recorded_minutes: 60 },
    });

    expect(averageCpuThreads(using(6.25), rule)).toBe(1);
    expect(averageCpuThreads(using(50), rule)).toBe(8);
    expect(averageCpuThreads(using(null), rule)).toBeNull();
  });

  it("does not let a brief GPU reading outweigh a period of CPU work", () => {
    const period = (gpuMinutes: number): WorkloadPeriod => ({
      ...periods[0],
      high_load_minutes: 60,
      process_cpu_usage: { avg: 60, max: 80, recorded_minutes: 60 },
      process_gpu_usage: { avg: 70, max: 70, recorded_minutes: gpuMinutes },
    });

    expect(workloadDriver(period(1), rule)).toBe("cpu");
    expect(workloadDriver(period(60), rule)).toBe("gpu");
  });

  it("does not let GPU usage under the rule outweigh one busy CPU thread", () => {
    const using = (cpu: number, gpu: number): WorkloadPeriod => ({
      ...periods[0],
      high_load_minutes: 60,
      process_cpu_usage: { avg: cpu, max: 7, recorded_minutes: 60 },
      process_gpu_usage: { avg: gpu, max: gpu, recorded_minutes: 60 },
    });

    expect(workloadDriver(using(6.25, 10), rule)).toBe("cpu");
    // The GPU meets the rule too, and is used more.
    expect(workloadDriver(using(6.25, 40), rule)).toBe("gpu");
    // The CPU only touched the rule; its average does not meet it.
    expect(workloadDriver(using(3, 18), rule)).toBe("gpu");
  });
});
