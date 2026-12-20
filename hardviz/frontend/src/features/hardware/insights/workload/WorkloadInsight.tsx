import { useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { ActionFailure } from "@/components/ActionFailure";
import { LoadFailure } from "@/components/LoadFailure";
import { Button } from "@/components/ui/button";
import { Skeleton } from "@/components/ui/skeleton";
import { SelectPeriod } from "@/features/hardware/insights/components/SelectPeriod";
import { useArchivePeriodOptions } from "@/features/hardware/insights/hooks/useArchivePeriodOptions";
import type { SnapshotPeriod } from "@/features/hardware/insights/snapshot/types/snapshotType";
import { useTauriStore } from "@/hooks/tauri/useTauriStore";
import type { WorkloadPeriod } from "@/rspc/bindings";
import { NeedsNativeDatabaseNotice } from "./components/NeedsNativeDatabaseNotice";
import { WorkloadApplicationTable } from "./components/WorkloadApplicationTable";
import { WorkloadControls } from "./components/WorkloadControls";
import { WorkloadPeriodTable } from "./components/WorkloadPeriodTable";
import { useWorkloadPeriods } from "./hooks/useWorkloadPeriods";
import {
  compareWorkloadApplications,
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
  onOpenInSnapshot: (period: SnapshotPeriod) => Promise<void>;
}) => {
  // Kept here, above the loading state, so a new range keeps the reading and
  // order the user chose.
  const [metric, setMetric] = useState<WorkloadMetric>("processCpuUsage");
  const [sort, setSort] = useState<WorkloadSort>(defaultWorkloadSort);
  const [view, setView] = useState<WorkloadView>("periods");
  const [range, setRange] = useTauriStore<WorkloadRange>(
    "periodWorkload",
    defaultWorkloadRange,
  );
  const options = useArchivePeriodOptions(workloadRanges);
  const { t } = useTranslation();
  const [rangeSaveFailed, setRangeSaveFailed] = useState(false);
  const changeRange = (next: WorkloadRange) => {
    setRange(next)
      .then(() => setRangeSaveFailed(false))
      .catch((error) => {
        console.error("Failed to save the Workload Periods range", error);
        setRangeSaveFailed(true);
      });
  };

  return (
    <div className="pb-6">
      <div className="sticky top-[8px] z-40 mr-1 flex flex-col items-end gap-1">
        <SelectPeriod
          options={options}
          selected={range}
          onChange={changeRange}
        />
        {rangeSaveFailed && (
          <ActionFailure message={t("shared.settingWriteFailed")} />
        )}
      </div>
      {range != null && (
        <WorkloadArea
          range={range}
          choice={{ metric, setMetric, sort, setSort, view, setView }}
          onOpenInSnapshot={onOpenInSnapshot}
        />
      )}
    </div>
  );
};

/** The reading, order and view the list shows, owned by the tab. */
type WorkloadChoice = {
  metric: WorkloadMetric;
  setMetric: (metric: WorkloadMetric) => void;
  sort: WorkloadSort;
  setSort: (sort: WorkloadSort) => void;
  view: WorkloadView;
  setView: (view: WorkloadView) => void;
};

const WorkloadArea = ({
  range,
  choice,
  onOpenInSnapshot,
}: {
  range: WorkloadRange;
  choice: WorkloadChoice;
  onOpenInSnapshot: (period: SnapshotPeriod) => Promise<void>;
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
      choice={choice}
      onOpenInSnapshot={onOpenInSnapshot}
    />
  );
};

/** The list shows each period, or each application's periods summed up. */
type WorkloadView = "periods" | "applications";

const WorkloadPeriodsView = ({
  periods,
  choice: { metric, setMetric, sort, setSort, view, setView },
  onOpenInSnapshot,
}: {
  periods: WorkloadPeriod[];
  choice: WorkloadChoice;
  onOpenInSnapshot: (period: SnapshotPeriod) => Promise<void>;
}) => {
  const { t } = useTranslation();
  const [chosenGpuName, setChosenGpuName] = useTauriStore<string | null>(
    "workloadGpuName",
    null,
  );

  const [gpuSaveFailed, setGpuSaveFailed] = useState(false);
  const chooseGpuName = (name: string) => {
    setChosenGpuName(name)
      .then(() => setGpuSaveFailed(false))
      .catch((error) => {
        console.error("Failed to save the Workload Periods GPU", error);
        setGpuSaveFailed(true);
      });
  };

  const gpuNames = useMemo(() => workloadGpuNames(periods), [periods]);
  const gpuName = useMemo(
    () => resolveWorkloadGpuName(periods, chosenGpuName),
    [periods, chosenGpuName],
  );
  const sorted = useMemo(
    () => sortWorkloadPeriods(periods, sort, gpuName),
    [periods, sort, gpuName],
  );
  const applications = useMemo(
    () => compareWorkloadApplications(periods, metric, sort, gpuName),
    [periods, metric, sort, gpuName],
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
      <fieldset className="flex gap-2">
        {(["periods", "applications"] as const).map((option) => (
          <Button
            key={option}
            type="button"
            size="sm"
            variant={view === option ? "default" : "outline"}
            aria-pressed={view === option}
            onClick={() => setView(option)}
          >
            {t(`pages.insights.workload.view.${option}`)}
          </Button>
        ))}
      </fieldset>
      <WorkloadControls
        metric={metric}
        onMetricChange={setMetric}
        sort={sort}
        onSortChange={setSort}
        gpuNames={gpuNames}
        gpuName={gpuName}
        onGpuNameChange={chooseGpuName}
        gpuSaveFailed={gpuSaveFailed}
      />
      {sorted.length === 0 ? (
        <p
          className="py-12 text-center text-muted-foreground"
          data-testid="workload-empty"
        >
          {t("pages.insights.workload.empty")}
        </p>
      ) : view === "periods" ? (
        <WorkloadPeriodTable
          periods={sorted}
          metric={metric}
          gpuName={gpuName}
          onOpenInSnapshot={onOpenInSnapshot}
        />
      ) : (
        <WorkloadApplicationTable applications={applications} metric={metric} />
      )}
      <p className="text-xs text-muted-foreground">
        {t("pages.insights.workload.footnote")}
      </p>
    </div>
  );
};
