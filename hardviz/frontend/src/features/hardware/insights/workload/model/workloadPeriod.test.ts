import { describe, expect, it } from "vitest";
import { buildWorkloadPeriods } from "@/e2e/fixtures/archive";
import type { WorkloadPeriod } from "@/rspc/bindings";
import {
  compareWorkloadApplications,
  formatWorkloadValue,
  resolveWorkloadGpuName,
  sortWorkloadPeriods,
  workloadGpuNames,
  workloadMetricSummary,
} from "./workloadPeriod";

const END_AT = "2026-12-20T12:00:00.000Z";

const periods = (): WorkloadPeriod[] => {
  const read = buildWorkloadPeriods(END_AT);
  if (read.kind !== "available") {
    throw new Error("fixture must be available");
  }
  return read.periods;
};

const names = (list: WorkloadPeriod[]) => list.map((p) => p.process_name);

describe("workloadPeriod", () => {
  it("sorts by start, newest first, by default", () => {
    // The encoder started after the game it overlaps.
    expect(
      names(sortWorkloadPeriods(periods(), { kind: "start" }, null)),
    ).toEqual(["fixture-encoder", "fixture-game", "rustc", "javaw.exe"]);
  });

  it("sorts by a metric's peak, largest first", () => {
    expect(
      names(
        sortWorkloadPeriods(
          periods(),
          { kind: "metric", metric: "cpuTemperature", stat: "max" },
          null,
        ),
      ),
    ).toEqual(["rustc", "fixture-game", "fixture-encoder", "javaw.exe"]);
  });

  it("puts a period that did not record the metric last, not as zero", () => {
    const sorted = sortWorkloadPeriods(
      periods(),
      { kind: "metric", metric: "processGpuUsage", stat: "avg" },
      null,
    );
    // rustc recorded zero GPU use; javaw.exe did not record GPU use at all.
    expect(names(sorted).slice(-2)).toEqual(["rustc", "javaw.exe"]);
  });

  it("reads GPU metrics from the chosen GPU, and not-recorded without it", () => {
    const [period] = periods();
    expect(
      workloadMetricSummary(period, "gpuUsage", "HV Fixture iGPU"),
    ).toEqual({ avg: 4, max: 9, recorded_minutes: 42 });
    expect(workloadMetricSummary(period, "gpuUsage", "Missing GPU")).toEqual({
      avg: null,
      max: null,
      recorded_minutes: 0,
    });
  });

  it("lists GPU names and defaults to the most used one", () => {
    expect(workloadGpuNames(periods())).toEqual([
      "HV Fixture GPU 8GB",
      "HV Fixture iGPU",
    ]);
    expect(resolveWorkloadGpuName(periods(), null)).toBe("HV Fixture GPU 8GB");
    expect(resolveWorkloadGpuName(periods(), "HV Fixture iGPU")).toBe(
      "HV Fixture iGPU",
    );
    // A stored choice the periods do not carry falls back without being kept.
    expect(resolveWorkloadGpuName(periods(), "Removed GPU")).toBe(
      "HV Fixture GPU 8GB",
    );
    expect(resolveWorkloadGpuName([], null)).toBeNull();
  });

  it("formats values in the shown unit and leaves a missing value null", () => {
    expect(formatWorkloadValue("cpuTemperature", 100, "F")).toBe("212.0 °F");
    expect(formatWorkloadValue("gpuDedicatedMemory", 6_291_456, "C")).toBe(
      "6.0 GB",
    );
    expect(formatWorkloadValue("packagePower", 80.54, "C")).toBe("80.5 W");
    expect(formatWorkloadValue("cpuUsage", null, "C")).toBeNull();
  });

  describe("compareWorkloadApplications", () => {
    // A second, shorter and hotter session of the game.
    const withSecondGame = (): WorkloadPeriod[] => {
      const list = periods();
      const game = list.find((p) => p.process_name === "fixture-game");
      if (!game) {
        throw new Error("fixture must hold the game");
      }
      return [
        ...list,
        {
          ...game,
          start: "2026-12-20T10:00:00.000Z",
          end: "2026-12-20T10:30:00.000Z",
          high_load_minutes: 50,
          system: {
            ...game.system,
            // Its CPU temperature was recorded for only five of its minutes.
            cpu_temperature: { avg: 91.3, max: 97.0, recorded_minutes: 5 },
          },
        },
      ];
    };

    it("sums an application's periods and weights its average by recorded minutes", () => {
      const game = compareWorkloadApplications(
        withSecondGame(),
        "cpuTemperature",
        { kind: "start" },
        null,
      ).find((app) => app.processName === "fixture-game");

      expect(game).toMatchObject({
        periodCount: 2,
        highLoadMinutes: 200,
        lastEnd: "2026-12-20T10:30:00.000Z",
        max: 97,
      });
      // (71.3 * 150 + 91.3 * 5) / 155, not weighted by the 50 high-load minutes.
      expect(game?.avg).toBeCloseTo((71.3 * 150 + 91.3 * 5) / 155, 5);
    });

    it("ranks applications by the metric, with an unrecorded one last", () => {
      const ranked = compareWorkloadApplications(
        withSecondGame(),
        "processGpuUsage",
        { kind: "metric", metric: "processGpuUsage", stat: "max" },
        null,
      );
      expect(ranked.map((app) => app.processName)).toEqual([
        "fixture-game",
        "fixture-encoder",
        "rustc",
        "javaw.exe",
      ]);
      expect(ranked[3]).toMatchObject({
        genericRuntime: true,
        max: null,
        avg: null,
      });
    });
  });
});
