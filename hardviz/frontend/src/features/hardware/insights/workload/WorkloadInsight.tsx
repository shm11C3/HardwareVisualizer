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
import type {
  WorkloadPeriod_Serialize as WorkloadPeriod,
  WorkloadPeriodRule,
} from "@/rspc/bindings";
import { ActivityHistory } from "./components/ActivityHistory";
import { NeedsNativeDatabaseNotice } from "./components/NeedsNativeDatabaseNotice";
import { WorkloadGpuSelect } from "./components/WorkloadGpuSelect";
import { WorkloadMetricSelect } from "./components/WorkloadMetricSelect";
import { WorkloadTable } from "./components/WorkloadTable";
import { useProcessIcons } from "./hooks/useProcessIcons";
import { useWorkloadPeriods } from "./hooks/useWorkloadPeriods";
import {
  defaultWorkloadSort,
  groupWorkloadApplications,
  isGpuWorkloadMetric,
  type MachineMetric,
  resolveWorkloadGpuName,
  type WorkloadSort,
  workloadGpuNames,
} from "./model/workloadPeriod";
import {
  defaultWorkloadRange,
  type WorkloadRange,
  workloadRanges,
} from "./model/workloadRange";

/**
 * The Workload Periods tab (#3162): which applications kept the CPU or GPU
 * busy, read from the hardware archive, and when each did. Selecting a time
 * opens Insight Snapshot on its minutes.
 */
export const WorkloadInsight = ({
  onOpenInSnapshot,
}: {
  onOpenInSnapshot: (period: SnapshotPeriod) => Promise<void>;
}) => {
  // Kept here, above the loading state, so a new range keeps the reading and
  // order the user chose.
  const [metric, setMetric] = useState<MachineMetric>("cpuTemperature");
  const [sort, setSort] = useState<WorkloadSort>(defaultWorkloadSort);
  const [view, setView] = useState<WorkloadView>("history");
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

/** The view, and the comparison's machine reading and order, owned by the tab. */
type WorkloadChoice = {
  metric: MachineMetric;
  setMetric: (metric: MachineMetric) => void;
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
      rule={read.periods.rule}
      periods={read.periods.periods}
      choice={choice}
      onOpenInSnapshot={onOpenInSnapshot}
    />
  );
};

/** The periods day by day, or summed up per application. */
type WorkloadView = "history" | "applications";

const WorkloadPeriodsView = ({
  rule,
  periods,
  choice: { metric, setMetric, sort, setSort, view, setView },
  onOpenInSnapshot,
}: {
  rule: WorkloadPeriodRule;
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

  const icons = useProcessIcons(periods);
  const gpuNames = useMemo(() => workloadGpuNames(periods), [periods]);
  const gpuName = useMemo(
    () => resolveWorkloadGpuName(periods, chosenGpuName),
    [periods, chosenGpuName],
  );
  const applications = useMemo(
    () => groupWorkloadApplications(periods, sort, gpuName),
    [periods, sort, gpuName],
  );
  const changeMetric = (next: MachineMetric) => {
    setMetric(next);
    // An order by the replaced reading follows it to the new one.
    if (sort.kind === "metric" && sort.metric === metric) {
      setSort({ ...sort, metric: next });
    }
  };

  return (
    <div className="mt-4 space-y-4">
      <div>
        <h3 className="text-lg font-semibold">
          {t("pages.insights.workload.heading")}
        </h3>
        <p className="text-sm text-muted-foreground">
          {t("pages.insights.workload.description")}
        </p>
        <p className="text-sm text-muted-foreground">
          {t("pages.insights.workload.rule", {
            cpu: rule.cpu_percent.toFixed(1),
            gpu: rule.gpu_percent,
            heavyCpu: Math.round(rule.heavy_cpu_percent),
            heavyGpu: Math.round(rule.heavy_gpu_percent),
            minutes: rule.min_high_load_minutes,
            gap: rule.max_gap_minutes,
          })}
        </p>
      </div>
      <fieldset className="flex gap-2">
        {(["history", "applications"] as const).map((option) => (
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
      <div className="flex flex-wrap items-end gap-4">
        {view === "applications" && (
          <WorkloadMetricSelect metric={metric} onMetricChange={changeMetric} />
        )}
        {(view === "history" || isGpuWorkloadMetric(metric)) && (
          <WorkloadGpuSelect
            gpuNames={gpuNames}
            gpuName={gpuName}
            onGpuNameChange={chooseGpuName}
            saveFailed={gpuSaveFailed}
          />
        )}
      </div>
      {applications.length === 0 ? (
        <p
          className="py-12 text-center text-muted-foreground"
          data-testid="workload-empty"
        >
          {t("pages.insights.workload.empty")}
        </p>
      ) : view === "history" ? (
        <ActivityHistory
          periods={periods}
          icons={icons}
          rule={rule}
          gpuName={gpuName}
          onOpenInSnapshot={onOpenInSnapshot}
        />
      ) : (
        <WorkloadTable
          applications={applications}
          icons={icons}
          metric={metric}
          gpuName={gpuName}
          sort={sort}
          onSortChange={setSort}
          onOpenInSnapshot={onOpenInSnapshot}
        />
      )}
      <p className="text-xs text-muted-foreground">
        {t("pages.insights.workload.footnote")}
      </p>
    </div>
  );
};
