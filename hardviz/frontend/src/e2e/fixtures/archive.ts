import type {
  ArchiveBucketTimestamp,
  ArchiveSeriesPoint_Serialize as ArchiveSeriesPoint,
  ProcessGpuStats_Serialize as ProcessGpuStats,
  ProcessStatRecord,
  WorkloadMetricSummary_Serialize as WorkloadMetricSummary,
  WorkloadPeriod_Serialize as WorkloadPeriod,
  WorkloadPeriods_Serialize as WorkloadPeriods,
} from "@/rspc/bindings";

export type ArchiveSeriesOptions = {
  /**
   * Drop every Nth bucket, the way the archive omits a bucket it recorded
   * nothing for. Lets captures show that a gap stays a gap.
   */
  gapEvery?: number;
};

/**
 * Synthesize the compact series returned by the Core archive API.
 * Values follow a fixed sine wave and timestamps honor the requested bucket
 * width/alignment, so results remain stable for a fixed test clock.
 */
export const buildArchiveSeries = (
  start: string,
  end: string,
  bucketWidthMs: number,
  bucketTimestamp: ArchiveBucketTimestamp,
  base: number,
  amplitude: number,
  options: ArchiveSeriesOptions = {},
): ArchiveSeriesPoint[] => {
  const startMs = Date.parse(start);
  const endMs = Date.parse(end);

  if (
    Number.isNaN(startMs) ||
    Number.isNaN(endMs) ||
    endMs < startMs ||
    bucketWidthMs <= 0
  ) {
    return [];
  }

  const firstBucket =
    bucketTimestamp === "start"
      ? Math.floor(startMs / bucketWidthMs) * bucketWidthMs
      : Math.ceil((startMs - 60_000) / bucketWidthMs) * bucketWidthMs;
  const lastBucket =
    bucketTimestamp === "start"
      ? Math.floor(endMs / bucketWidthMs) * bucketWidthMs
      : Math.ceil(endMs / bucketWidthMs) * bucketWidthMs;
  const series: ArchiveSeriesPoint[] = [];

  const { gapEvery } = options;

  for (let t = firstBucket, i = 0; t <= lastBucket; t += bucketWidthMs, i++) {
    if (gapEvery != null && gapEvery > 0 && i % gapEvery === gapEvery - 1) {
      continue;
    }

    series.push({
      value: Math.round((base + amplitude * Math.sin(i / 5)) * 10) / 10,
      timestamp: t,
    });
  }

  return series;
};

export const buildProcessStats = (
  latestTimestamp: string,
): ProcessStatRecord[] => [
  {
    pid: 100,
    process_name: "hv-fixture-app",
    avg_cpu_usage: 12.5,
    avg_memory_usage: 262_144,
    total_execution_sec: 5400,
    latest_timestamp: latestTimestamp,
  },
  {
    pid: 200,
    process_name: "fixture-browser",
    avg_cpu_usage: 8.1,
    avg_memory_usage: 1_258_291,
    total_execution_sec: 3600,
    latest_timestamp: latestTimestamp,
  },
  {
    pid: 300,
    process_name: "fixture-editor",
    avg_cpu_usage: 4.4,
    avg_memory_usage: 524_288,
    total_execution_sec: 1800,
    latest_timestamp: latestTimestamp,
  },
  {
    pid: 400,
    process_name: "fixture-daemon",
    avg_cpu_usage: 1.2,
    avg_memory_usage: 65_536,
    total_execution_sec: 86_400,
    latest_timestamp: latestTimestamp,
  },
];

const GPU_RECORDED_FOR_MS = 2 * 24 * 60 * 60 * 1000;

/**
 * The `get_process_gpu_stats` companion of `buildProcessStats`, keyed by the
 * same (pid, process_name) identities: one ordinary reading, one above 100
 * (summed across GPUs and engines), a real 0, and no record for
 * `fixture-daemon`. `fixture-gpu-helper` reuses the editor's PID under its
 * own name and has no process stats row, so it must not attach to the
 * editor. GPU usage was first recorded two days before `endAt`, so periods
 * longer than that show the coverage note.
 */
export const buildProcessGpuStats = (endAt: string): ProcessGpuStats => ({
  kind: "available",
  records: [
    {
      pid: 100,
      process_name: "hv-fixture-app",
      avg_gpu_usage: 3.42,
      covered_seconds: 5400,
    },
    {
      pid: 200,
      process_name: "fixture-browser",
      avg_gpu_usage: 112.48,
      covered_seconds: 3600,
    },
    {
      pid: 300,
      process_name: "fixture-editor",
      avg_gpu_usage: 0,
      covered_seconds: 1800,
    },
    {
      pid: 300,
      process_name: "fixture-gpu-helper",
      avg_gpu_usage: 55,
      covered_seconds: 600,
    },
  ],
  recorded_since: new Date(
    new Date(endAt).getTime() - GPU_RECORDED_FOR_MS,
  ).toISOString(),
});

// `recorded_minutes` is filled in by `withRecordedMinutes` from the period's
// high-load minutes.
const summary = (
  avg: number | null,
  max: number | null,
): WorkloadMetricSummary => ({
  avg,
  max,
  recorded_minutes: 0,
});

const recordedFor = (
  minutes: number,
  value: WorkloadMetricSummary,
): WorkloadMetricSummary => ({
  ...value,
  recorded_minutes: value.avg == null ? 0 : minutes,
});

const notRecorded = summary(null, null);

const workloadPeriod = (
  endAt: string,
  hoursAgo: number,
  minutes: number,
  overrides: Partial<WorkloadPeriod>,
): WorkloadPeriod => {
  const end = new Date(new Date(endAt).getTime() - hoursAgo * 60 * 60 * 1000);
  const start = new Date(end.getTime() - minutes * 60 * 1000);
  return {
    process_name: "fixture-game",
    generic_runtime: false,
    start: start.toISOString(),
    end: end.toISOString(),
    high_load_minutes: minutes,
    process_cpu_usage: summary(18.4, 31.2),
    process_gpu_usage: summary(71.5, 96.0),
    gpu_usage_recorded: true,
    overlapping_process_names: [],
    system: {
      cpu_usage: summary(42.1, 63.8),
      memory_usage: summary(58.2, 61.0),
      cpu_temperature: summary(71.3, 84.0),
      cpu_power: summary(48.2, 71.9),
      gpu_power: notRecorded,
      ane_power: notRecorded,
      package_power: summary(55.0, 80.5),
    },
    gpus: [
      {
        gpu_name: "HV Fixture GPU 8GB",
        usage: summary(88.0, 99.0),
        temperature: summary(74.6, 81.0),
        dedicated_memory: summary(5_242_880, 6_291_456),
      },
      {
        gpu_name: "HV Fixture iGPU",
        usage: summary(4.0, 9.0),
        temperature: notRecorded,
        dedicated_memory: summary(262_144, 524_288),
      },
    ],
    ...overrides,
  };
};

/** Every summary of the period recorded each of its high-load minutes. */
const withRecordedMinutes = (period: WorkloadPeriod): WorkloadPeriod => {
  const minutes = period.high_load_minutes;
  const system = Object.fromEntries(
    Object.entries(period.system).map(([key, value]) => [
      key,
      recordedFor(minutes, value),
    ]),
  ) as WorkloadPeriod["system"];
  return {
    ...period,
    process_cpu_usage: recordedFor(minutes, period.process_cpu_usage),
    process_gpu_usage: recordedFor(minutes, period.process_gpu_usage),
    system,
    gpus: period.gpus.map((gpu) => ({
      ...gpu,
      usage: recordedFor(minutes, gpu.usage),
      temperature: recordedFor(minutes, gpu.temperature),
      dedicated_memory: recordedFor(minutes, gpu.dedicated_memory),
    })),
  };
};

/**
 * Workload Periods for the range ending at `endAt`: a long GPU-bound game, a
 * streaming encoder that overlaps it, a CPU-bound compile, and a Java program
 * that keeps about one of the 16 threads busy, whose name is a generic runtime,
 * recorded before GPU recording began.
 */
export const buildWorkloadPeriods = (endAt: string): WorkloadPeriods => {
  const game = workloadPeriod(endAt, 3, 150, {
    overlapping_process_names: ["fixture-encoder"],
  });
  return {
    kind: "available",
    rule: {
      cpu_percent: 5.625,
      logical_processors: 16,
      gpu_percent: 20,
      heavy_cpu_percent: 25,
      heavy_gpu_percent: 50,
      max_gap_minutes: 5,
      min_high_load_minutes: 5,
    },
    periods: [
      workloadPeriod(endAt, 50, 42, {
        process_name: "javaw.exe",
        generic_runtime: true,
        gpu_usage_recorded: false,
        process_cpu_usage: summary(6.4, 8.1),
        process_gpu_usage: notRecorded,
        system: {
          ...game.system,
          cpu_temperature: summary(66.2, 73.0),
        },
      }),
      workloadPeriod(endAt, 26, 18, {
        process_name: "rustc",
        process_cpu_usage: summary(81.3, 97.4),
        process_gpu_usage: summary(0, 0),
        system: {
          ...game.system,
          cpu_usage: summary(88.0, 99.0),
          cpu_temperature: summary(86.4, 95.0),
          cpu_power: summary(112.0, 140.2),
        },
      }),
      game,
      workloadPeriod(endAt, 3.5, 60, {
        process_name: "fixture-encoder",
        process_cpu_usage: summary(3.1, 4.8),
        process_gpu_usage: summary(24.0, 31.0),
        overlapping_process_names: ["fixture-game"],
      }),
    ].map(withRecordedMinutes),
  };
};

const fixtureIcon = (color: string) =>
  `data:image/svg+xml,${encodeURIComponent(
    `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><rect width="24" height="24" rx="5" fill="${color}"/><circle cx="12" cy="12" r="5" fill="white"/></svg>`,
  )}`;

/** Icons for two of the fixture applications; the others have none recorded. */
export const buildProcessIcons = (names: string[]): Record<string, string> =>
  Object.fromEntries(
    [
      ["fixture-game", fixtureIcon("#7c3aed")],
      ["javaw.exe", fixtureIcon("#ea580c")],
    ].filter(([name]) => names.includes(name)),
  );
