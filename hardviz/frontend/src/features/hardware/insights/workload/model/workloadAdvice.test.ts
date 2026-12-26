import { describe, expect, it } from "vitest";
import { buildWorkloadPeriods } from "@/e2e/fixtures/archive";
import type { WorkloadPeriod } from "@/rspc/bindings";
import { workloadAdvice } from "./workloadAdvice";

const reading = (avg: number | null, minutes = 5) => ({
  avg,
  max: 100,
  recorded_minutes: minutes,
});

const sample = (): WorkloadPeriod => {
  const read = buildWorkloadPeriods("2026-12-20T12:00:00.000Z");
  if (read.kind !== "available") throw new Error("Missing archive fixture");
  return {
    ...read.periods[0],
    generic_runtime: false,
    overlapping_process_names: [],
    high_load_minutes: 5,
    process_cpu_usage: reading(75),
    process_gpu_usage: reading(90),
    gpu_usage_recorded: true,
  };
};

describe("workloadAdvice", () => {
  it("keeps both signals and does not rank them", () => {
    expect(workloadAdvice(sample())).toEqual({
      kind: "mixed",
      cpu: 75,
      gpu: 90,
    });
  });

  it("does not use peaks or incomplete coverage", () => {
    const period = sample();
    period.process_cpu_usage = reading(10);
    expect(workloadAdvice(period)).toEqual({ kind: "gpu", gpu: 90 });
    period.gpu_usage_recorded = false;
    expect(workloadAdvice(period).kind).toBe("unknown");
    period.gpu_usage_recorded = true;
    period.process_gpu_usage = reading(99, 4);
    expect(workloadAdvice(period).kind).toBe("unknown");
    period.process_cpu_usage = reading(90, 4);
    expect(workloadAdvice(period).kind).toBe("unknown");
  });

  it("preserves CPU evidence when GPU readings are missing", () => {
    const period = sample();
    period.process_gpu_usage = reading(null, 0);
    expect(workloadAdvice(period)).toEqual({ kind: "cpu", cpu: 75 });
    period.high_load_minutes = 4;
    expect(workloadAdvice(period).kind).toBe("unknown");
  });

  it("checks attribution before suggesting a setting", () => {
    const period = sample();
    period.overlapping_process_names = ["another-task"];
    expect(workloadAdvice(period).kind).toBe("overlap");
    period.generic_runtime = true;
    expect(workloadAdvice(period).kind).toBe("runtime");
  });
});
