import { useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { LoadFailure } from "@/components/LoadFailure";
import { Skeleton } from "@/components/ui/skeleton";
import { SelectPeriod } from "@/features/hardware/insights/components/SelectPeriod";
import { useArchivePeriodOptions } from "@/features/hardware/insights/hooks/useArchivePeriodOptions";
import type { SnapshotPeriod } from "@/features/hardware/insights/snapshot/types/snapshotType";
import { useTauriStore } from "@/hooks/tauri/useTauriStore";
import type { WorkloadPeriod } from "@/rspc/bindings";
import { NeedsNativeDatabaseNotice } from "./components/NeedsNativeDatabaseNotice";
import { WorkloadControls } from "./components/WorkloadControls";
import { WorkloadPeriodTable } from "./components/WorkloadPeriodTable";
import { useWorkloadPeriods } from "./hooks/useWorkloadPeriods";
import {
  defaultWorkloadSort,
  resolveWorkloadGpuName,
  sortWorkloadPeriods,
  type WorkloadMetric,
  type WorkloadSort,
  workloadGpuNames,
} from "./model/workloadPeriod";
import {
  defaultWorkloadRange,
  type WorkloadRange,
  workloadRanges,
} from "./model/workloadRange";

/**
 * The Workload Periods tab (#3162): stretches of time in which one
 * application kept the CPU or GPU busy, read from the hardware archive.
 * Selecting one opens Insight Snapshot on its minutes.
 */
export const WorkloadInsight = ({
  onOpenInSnapshot,
}: {
  onOpenInSnapshot: (period: SnapshotPeriod) => void;
}) => {
  const [range, setRange] = useTauriStore<WorkloadRange>(
    "periodWorkload",
    defaultWorkloadRange,
  );
  const options = useArchivePeriodOptions(workloadRanges);

  return (
    <div className="pb-6">
      <div className="sticky top-[8px] z-40 mr-1 flex items-center justify-end">
        <SelectPeriod options={options} selected={range} onChange={setRange} />
      </div>
      {range != null && (
        <WorkloadArea range={range} onOpenInSnapshot={onOpenInSnapshot} />
      )}
    </div>
  );
};

const WorkloadArea = ({
  range,
  onOpenInSnapshot,
}: {
  range: WorkloadRange;
  onOpenInSnapshot: (period: SnapshotPeriod) => void;
}) => {
  const { t } = useTranslation();
  const { read, retry } = useWorkloadPeriods(range);

  if (read.status === "failed") {
    return (
      <LoadFailure
        className="mt-4 py-16"
        message={t("shared.loadFailed")}
        onRetry={retry}
      />
    );
  }
  if (read.status === "loading") {
    return <Skeleton className="mt-4 h-64 w-full" />;
  }
  if (read.periods.kind === "needsNativeDatabase") {
    return <NeedsNativeDatabaseNotice />;
  }
  return (
    <WorkloadPeriodsView
      periods={read.periods.periods}
      onOpenInSnapshot={onOpenInSnapshot}
    />
  );
};

const WorkloadPeriodsView = ({
  periods,
  onOpenInSnapshot,
}: {
  periods: WorkloadPeriod[];
  onOpenInSnapshot: (period: SnapshotPeriod) => void;
}) => {
  const { t } = useTranslation();
  const [metric, setMetric] = useState<WorkloadMetric>("processCpuUsage");
  const [sort, setSort] = useState<WorkloadSort>(defaultWorkloadSort);
  const [chosenGpuName, setChosenGpuName] = useTauriStore<string | null>(
    "workloadGpuName",
    null,
  );

  const gpuNames = useMemo(() => workloadGpuNames(periods), [periods]);
  const gpuName = useMemo(
    () => resolveWorkloadGpuName(periods, chosenGpuName),
    [periods, chosenGpuName],
  );
  const sorted = useMemo(
    () => sortWorkloadPeriods(periods, sort, gpuName),
    [periods, sort, gpuName],
  );

  return (
    <div className="mt-4 space-y-4">
      <div>
        <h3 className="text-lg font-semibold">
          {t("pages.insights.workload.heading")}
        </h3>
        <p className="text-sm text-muted-foreground">
          {t("pages.insights.workload.description")}
        </p>
      </div>
      <WorkloadControls
        metric={metric}
        onMetricChange={setMetric}
        sort={sort}
        onSortChange={setSort}
        gpuNames={gpuNames}
        gpuName={gpuName}
        onGpuNameChange={setChosenGpuName}
      />
      {sorted.length === 0 ? (
        <p
          className="py-12 text-center text-muted-foreground"
          data-testid="workload-empty"
        >
          {t("pages.insights.workload.empty")}
        </p>
      ) : (
        <WorkloadPeriodTable
          periods={sorted}
          metric={metric}
          gpuName={gpuName}
          onOpenInSnapshot={onOpenInSnapshot}
        />
      )}
      <p className="text-xs text-muted-foreground">
        {t("pages.insights.workload.footnote")}
      </p>
    </div>
  );
};
