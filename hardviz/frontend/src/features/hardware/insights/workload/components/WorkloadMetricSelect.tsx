import { useId } from "react";
import { useTranslation } from "react-i18next";
import { Label } from "@/components/ui/label";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import {
  type MachineMetric,
  machineMetrics,
} from "@/features/hardware/insights/workload/model/workloadPeriod";

/** The machine reading shown beside each application's own usage. */
export const WorkloadMetricSelect = ({
  metric,
  onMetricChange,
}: {
  metric: MachineMetric;
  onMetricChange: (metric: MachineMetric) => void;
}) => {
  const { t } = useTranslation();
  const id = useId();

  return (
    <div className="space-y-1">
      <Label htmlFor={id}>{t("pages.insights.workload.metric")}</Label>
      <Select
        value={metric}
        onValueChange={(value) => {
          const next = machineMetrics.find((m) => m === value);
          if (next) {
            onMetricChange(next);
          }
        }}
      >
        <SelectTrigger id={id} className="w-56">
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
  );
};
