import { CpuIcon, GraphicsCardIcon } from "@phosphor-icons/react";
import { useTranslation } from "react-i18next";
import type { SnapshotPeriod } from "@/features/hardware/insights/snapshot/types/snapshotType";
import {
  averageCpuThreads,
  type WorkloadDriver,
  workloadDriver,
} from "@/features/hardware/insights/workload/model/activityDay";
import { formatClockSpan } from "@/features/hardware/insights/workload/model/formatPeriodTime";
import {
  formatWorkloadValue,
  type MachineMetric,
  workloadMetricSummary,
} from "@/features/hardware/insights/workload/model/workloadPeriod";
import { useSettingsAtom } from "@/hooks/settings/useSettingsAtom";
import type {
  WorkloadPeriod_Serialize as WorkloadPeriod,
  WorkloadPeriodRule,
} from "@/rspc/bindings";
import { OpenInSnapshot, PeriodNotes } from "./PeriodDetails";
import { ProcessIcon } from "./ProcessIcon";

/** The machine readings a card shows the peak of, when they were recorded. */
const cardMetrics: readonly MachineMetric[] = [
  "cpuTemperature",
  "gpuTemperature",
  "cpuPower",
  "gpuPower",
];

/** One Workload Period: what ran when, how hard, and what the machine did. */
export const ActivityCard = ({
  period,
  icon,
  rule,
  gpuName,
  onOpenInSnapshot,
}: {
  period: WorkloadPeriod;
  icon: string | undefined;
  rule: WorkloadPeriodRule;
  gpuName: string | null;
  onOpenInSnapshot: (period: SnapshotPeriod) => Promise<void>;
}) => {
  const { t } = useTranslation();
  const { settings } = useSettingsAtom();
  const driver = workloadDriver(period, rule);
  // One busy thread is a few percent of a many-thread CPU, so the percentage
  // alone does not show why a period is listed for its CPU usage.
  const cpuThreads = averageCpuThreads(period, rule);
  const DriverIcon = driver === "cpu" ? CpuIcon : GraphicsCardIcon;
  const machine = cardMetrics.flatMap((metric) => {
    const value = formatWorkloadValue(
      metric,
      workloadMetricSummary(period, metric, gpuName).max,
      settings.temperatureUnit,
    );
    return value == null ? [] : [{ metric, value }];
  });

  return (
    <li
      className="flex flex-col gap-3 rounded-xl border bg-card p-4 text-sm"
      data-testid="activity-card"
    >
      <div className="flex items-start gap-3">
        <ProcessIcon src={icon} size={24} />
        <div className="min-w-0 flex-1">
          <div className="truncate font-medium" title={period.process_name}>
            {period.process_name}
          </div>
          <div className="text-muted-foreground">{formatClockSpan(period)}</div>
        </div>
        <div className="shrink-0 text-right">
          <div className="tabular-nums">
            {t("pages.insights.workload.minutesValue", {
              minutes: period.high_load_minutes,
            })}
          </div>
          <div className="flex items-center justify-end gap-1 text-xs text-muted-foreground">
            <DriverIcon
              size={14}
              color={`rgb(${settings.lineGraphColor[driver]})`}
              aria-hidden="true"
            />
            {t(`pages.insights.workload.driver.${driver}`)}
          </div>
        </div>
      </div>
      <div className="space-y-2">
        <UsageBar resource="cpu" period={period} />
        {driver === "cpu" && cpuThreads != null && (
          <div className="text-xs text-muted-foreground tabular-nums">
            {t("pages.insights.workload.averageThreads", {
              threads: cpuThreads.toFixed(1),
            })}
          </div>
        )}
        <UsageBar resource="gpu" period={period} />
      </div>
      {machine.length > 0 && (
        <dl className="flex flex-wrap gap-x-4 gap-y-1 text-xs">
          <dt className="sr-only">{t("pages.insights.workload.machine")}</dt>
          {machine.map(({ metric, value }) => (
            <dd key={metric} className="text-muted-foreground">
              {t(`pages.insights.workload.metrics.${metric}`)}{" "}
              {t("pages.insights.workload.columns.max")}{" "}
              <span className="text-foreground tabular-nums">{value}</span>
            </dd>
          ))}
        </dl>
      )}
      <PeriodNotes period={period} />
      {period.generic_runtime && (
        <div className="text-xs text-muted-foreground">
          {t("pages.insights.workload.genericRuntime")}
        </div>
      )}
      <div className="mt-auto self-end">
        <OpenInSnapshot period={period} onOpenInSnapshot={onOpenInSnapshot} />
      </div>
    </li>
  );
};

const UsageBar = ({
  resource,
  period,
}: {
  resource: WorkloadDriver;
  period: WorkloadPeriod;
}) => {
  const { t } = useTranslation();
  const { settings } = useSettingsAtom();
  const metric = resource === "cpu" ? "processCpuUsage" : "processGpuUsage";
  const { avg, max } = workloadMetricSummary(period, metric, null);
  const format = (value: number | null) =>
    formatWorkloadValue(metric, value, settings.temperatureUnit) ??
    t("pages.insights.workload.notRecorded");
  // Per-process GPU usage sums every GPU and engine, so it can pass 100 %.
  const width = (value: number | null) => `${Math.min(value ?? 0, 100)}%`;
  const color = `rgb(${settings.lineGraphColor[resource]})`;

  return (
    <div>
      <div className="flex justify-between gap-3">
        <span>{t(`pages.insights.workload.metrics.${metric}`)}</span>
        <span className="tabular-nums">
          {t("pages.insights.workload.averageAndPeak", {
            average: format(avg),
            peak: format(max),
          })}
        </span>
      </div>
      <div
        className="relative mt-1 h-2 overflow-hidden rounded-full bg-muted"
        aria-hidden="true"
      >
        <div
          className="absolute inset-y-0 left-0 rounded-full opacity-35"
          style={{ width: width(max), backgroundColor: color }}
        />
        <div
          className="absolute inset-y-0 left-0 rounded-full"
          style={{ width: width(avg), backgroundColor: color }}
        />
      </div>
    </div>
  );
};
