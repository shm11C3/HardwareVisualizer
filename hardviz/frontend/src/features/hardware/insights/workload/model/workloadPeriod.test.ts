import { describe, expect, it } from "vitest";
import { buildWorkloadPeriods } from "@/e2e/fixtures/archive";
import type { WorkloadPeriod_Serialize as WorkloadPeriod } from "@/rspc/bindings";
import {
  defaultWorkloadSort,
  formatWorkloadValue,
  groupWorkloadApplications,
  resolveWorkloadGpuName,
  snapshotRange,
  summarizeWorkloadMetric,
  totalHighLoadMinutes,
  type WorkloadApplication,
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

const names = (list: WorkloadApplication[]) =>
  list.map((app) => app.processName);

describe("workloadPeriod", () => {
  it("opens a short period with the minutes around it, a longer one as it is", () => {
    expect(
      snapshotRange({
        start: "2026-12-20T12:00:00.250Z",
        end: "2026-12-20T12:01:00.250Z",
      }),
    ).toEqual({
      start: "2026-12-20T11:55:00.250Z",
      end: "2026-12-20T12:06:00.250Z",
    });

    const fiveMinutes = {
      start: "2026-12-20T12:00:00.250Z",
      end: "2026-12-20T12:05:00.250Z",
    };
    expect(snapshotRange(fiveMinutes)).toEqual(fiveMinutes);
  });

  it("orders applications by their latest activity by default", () => {
    expect(
      names(groupWorkloadApplications(periods(), defaultWorkloadSort, null)),
    ).toEqual(["fixture-game", "fixture-encoder", "rustc", "javaw.exe"]);
  });

  it("orders applications by their time under load", () => {
    expect(
      names(groupWorkloadApplications(periods(), { kind: "minutes" }, null)),
    ).toEqual(["fixture-game", "fixture-encoder", "javaw.exe", "rustc"]);
  });

  it("puts an application that did not record the metric last, not as zero", () => {
    const sorted = groupWorkloadApplications(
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

  describe("an application with several periods", () => {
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

    it("sums its periods and weights the average by recorded minutes", () => {
      const game = groupWorkloadApplications(
        withSecondGame(),
        { kind: "metric", metric: "cpuTemperature", stat: "max" },
        null,
      )[0];

      expect(game.processName).toBe("fixture-game");
      // Its own periods follow the same order, hottest first.
      expect(game.periods.map((p) => p.high_load_minutes)).toEqual([50, 150]);
      expect(totalHighLoadMinutes(game.periods)).toBe(200);
      const summary = summarizeWorkloadMetric(
        game.periods,
        "cpuTemperature",
        null,
      );
      expect(summary.max).toBe(97);
      // (71.3 * 150 + 91.3 * 5) / 155, not weighted by the 50 high-load minutes.
      expect(summary.avg).toBeCloseTo((71.3 * 150 + 91.3 * 5) / 155, 5);
    });
  });
});
