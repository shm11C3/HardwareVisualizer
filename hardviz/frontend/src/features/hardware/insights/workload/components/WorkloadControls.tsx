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
  type MachineMetric,
  machineMetrics,
} from "@/features/hardware/insights/workload/model/workloadPeriod";

/**
 * The machine reading shown beside each application's own usage, and - for a
 * GPU reading with more than one GPU in the periods - which GPU it comes from.
 */
export const WorkloadControls = ({
  metric,
  onMetricChange,
  gpuNames,
  gpuName,
  onGpuNameChange,
  gpuSaveFailed,
}: {
  metric: MachineMetric;
  onMetricChange: (metric: MachineMetric) => void;
  gpuNames: string[];
  gpuName: string | null;
  onGpuNameChange: (gpuName: string) => void;
  /** Saving the chosen GPU failed; the choice did not stick. */
  gpuSaveFailed: boolean;
}) => {
  const { t } = useTranslation();
  const metricId = useId();
  const gpuId = useId();

  return (
    <div className="flex flex-wrap items-end gap-4">
      <div className="space-y-1">
        <Label htmlFor={metricId}>{t("pages.insights.workload.metric")}</Label>
        <Select
          value={metric}
          onValueChange={(value) => {
            const next = machineMetrics.find((m) => m === value);
            if (next) {
              onMetricChange(next);
            }
          }}
        >
          <SelectTrigger id={metricId} className="w-56">
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            {machineMetrics.map((option) => (
              <SelectItem key={option} value={option}>
                {t(`pages.insights.workload.metrics.${option}`)}
              </SelectItem>
            ))}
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
