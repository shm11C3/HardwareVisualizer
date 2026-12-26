import type { WorkloadPeriod } from "@/rspc/bindings";

// These cutoffs select an experiment, not a bottleneck. GPU usage sums
// engines and adapters, so it cannot establish device saturation.
export const workloadAdvice = (period: WorkloadPeriod) => {
  if (period.generic_runtime) return { kind: "runtime" } as const;
  if (period.overlapping_process_names.length > 0) {
    return { kind: "overlap" } as const;
  }

  const minutes = period.high_load_minutes;
  const cpu = period.process_cpu_usage;
  const gpu = period.process_gpu_usage;
  if (minutes < 5) return { kind: "unknown" } as const;

  const cpuAverage =
    cpu.recorded_minutes === minutes && Number.isFinite(cpu.avg)
      ? cpu.avg
      : null;
  const gpuAverage =
    period.gpu_usage_recorded &&
    gpu.recorded_minutes === minutes &&
    Number.isFinite(gpu.avg)
      ? gpu.avg
      : null;

  if (cpuAverage != null && cpuAverage >= 75) {
    if (gpuAverage != null && gpuAverage >= 75) {
      return { kind: "mixed", cpu: cpuAverage, gpu: gpuAverage } as const;
    }
    return { kind: "cpu", cpu: cpuAverage } as const;
  }
  if (gpuAverage != null && gpuAverage >= 75) {
    return { kind: "gpu", gpu: gpuAverage } as const;
  }
  return { kind: "unknown" } as const;
};
