import { useId } from "react";
import { useTranslation } from "react-i18next";
import { ActionFailure } from "@/components/ActionFailure";
import { Label } from "@/components/ui/label";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import {
  isGpuWorkloadMetric,
  type WorkloadMetric,
  type WorkloadSort,
  workloadMetrics,
} from "@/features/hardware/insights/workload/model/workloadPeriod";

type SortOption = "start" | "max" | "avg";

const sortOption = (sort: WorkloadSort): SortOption =>
  sort.kind === "start" ? "start" : sort.stat;

/**
 * The reading the list compares, its order, and - for a GPU reading with more
 * than one GPU in the periods - which GPU it comes from.
 */
export const WorkloadControls = ({
  metric,
  onMetricChange,
  sort,
  onSortChange,
  gpuNames,
  gpuName,
  onGpuNameChange,
  gpuSaveFailed,
}: {
  metric: WorkloadMetric;
  onMetricChange: (metric: WorkloadMetric) => void;
  sort: WorkloadSort;
  onSortChange: (sort: WorkloadSort) => void;
  gpuNames: string[];
  gpuName: string | null;
  onGpuNameChange: (gpuName: string) => void;
  /** Saving the chosen GPU failed; the choice did not stick. */
  gpuSaveFailed: boolean;
}) => {
  const { t } = useTranslation();
  const metricId = useId();
  const sortId = useId();
  const gpuId = useId();

  const changeMetric = (next: WorkloadMetric) => {
    onMetricChange(next);
    if (sort.kind === "metric") {
      onSortChange({ ...sort, metric: next });
    }
  };

  return (
    <div className="flex flex-wrap items-end gap-4">
      <div className="space-y-1">
        <Label htmlFor={metricId}>{t("pages.insights.workload.metric")}</Label>
        <Select
          value={metric}
          onValueChange={(value) => {
            const next = workloadMetrics.find((m) => m === value);
            if (next) {
              changeMetric(next);
            }
          }}
        >
          <SelectTrigger id={metricId} className="w-56">
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            {workloadMetrics.map((option) => (
              <SelectItem key={option} value={option}>
                {t(`pages.insights.workload.metrics.${option}`)}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
      </div>
      <div className="space-y-1">
        <Label htmlFor={sortId}>{t("pages.insights.workload.sort")}</Label>
        <Select
          value={sortOption(sort)}
          onValueChange={(value) => {
            if (value === "start") {
              onSortChange({ kind: "start" });
            } else if (value === "max" || value === "avg") {
              onSortChange({ kind: "metric", metric, stat: value });
            }
          }}
        >
          <SelectTrigger id={sortId} className="w-48">
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            <SelectItem value="start">
              {t("pages.insights.workload.sortStart")}
            </SelectItem>
            <SelectItem value="max">
              {t("pages.insights.workload.sortMax")}
            </SelectItem>
            <SelectItem value="avg">
              {t("pages.insights.workload.sortAvg")}
            </SelectItem>
          </SelectContent>
        </Select>
      </div>
      {isGpuWorkloadMetric(metric) &&
        gpuNames.length > 1 &&
        gpuName != null && (
          <div className="space-y-1">
            <Label htmlFor={gpuId}>{t("pages.insights.workload.gpu")}</Label>
            <Select value={gpuName} onValueChange={onGpuNameChange}>
              <SelectTrigger id={gpuId} className="w-56">
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                {gpuNames.map((name) => (
                  <SelectItem key={name} value={name}>
                    {name}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
            {gpuSaveFailed && (
              <ActionFailure message={t("shared.settingWriteFailed")} />
            )}
          </div>
        )}
    </div>
  );
};
