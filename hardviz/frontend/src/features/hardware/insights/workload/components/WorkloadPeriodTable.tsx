import { useState } from "react";
import { useTranslation } from "react-i18next";
import { ActionFailure } from "@/components/ActionFailure";
import { Button } from "@/components/ui/button";
import type { SnapshotPeriod } from "@/features/hardware/insights/snapshot/types/snapshotType";
import {
  formatWorkloadValue,
  type WorkloadMetric,
  workloadMetricSummary,
} from "@/features/hardware/insights/workload/model/workloadPeriod";
import { useSettingsAtom } from "@/hooks/settings/useSettingsAtom";
import type { WorkloadPeriod } from "@/rspc/bindings";
import { WorkloadAdvice } from "./WorkloadAdvice";

const sameLocalDay = (a: Date, b: Date) =>
  a.toLocaleDateString() === b.toLocaleDateString();

const formatSpan = (period: WorkloadPeriod) => {
  const start = new Date(period.start);
  const end = new Date(period.end);
  return `${start.toLocaleString()} – ${
    sameLocalDay(start, end) ? end.toLocaleTimeString() : end.toLocaleString()
  }`;
};

/** One row per Workload Period, showing the chosen metric's peak and average. */
export const WorkloadPeriodTable = ({
  periods,
  metric,
  gpuName,
  onOpenInSnapshot,
}: {
  periods: WorkloadPeriod[];
  metric: WorkloadMetric;
  gpuName: string | null;
  onOpenInSnapshot: (period: SnapshotPeriod) => Promise<void>;
}) => {
  const { t } = useTranslation();
  const { settings } = useSettingsAtom();
  // The row whose Open in Snapshot failed, so the failure shows under it.
  const [openFailedKey, setOpenFailedKey] = useState<string | null>(null);
  const notRecorded = t("pages.insights.workload.notRecorded");

  return (
    <table className="w-full text-sm" data-testid="workload-period-table">
      <thead>
        <tr className="border-b text-left text-muted-foreground">
          <th className="py-2 pr-4 font-medium">
            {t("pages.insights.workload.columns.application")}
          </th>
          <th className="py-2 pr-4 font-medium">
            {t("pages.insights.workload.columns.time")}
          </th>
          <th className="py-2 pr-4 text-right font-medium">
            {t("pages.insights.workload.columns.minutes")}
          </th>
          <th className="py-2 pr-4 text-right font-medium">
            {t("pages.insights.workload.columns.peak")}
          </th>
          <th className="py-2 pr-4 text-right font-medium">
            {t("pages.insights.workload.columns.average")}
          </th>
          <th className="py-2" />
        </tr>
      </thead>
      <tbody>
        {periods.map((period) => {
          const summary = workloadMetricSummary(period, metric, gpuName);
          const rowKey = `${period.process_name}-${period.start}`;
          const notes = [
            period.generic_runtime &&
              t("pages.insights.workload.genericRuntime"),
            !period.gpu_usage_recorded &&
              t("pages.insights.workload.gpuNotRecorded"),
            period.overlapping_process_names.length > 0 &&
              t("pages.insights.workload.overlaps", {
                names: period.overlapping_process_names.join(", "),
              }),
          ].filter((note): note is string => typeof note === "string");

          return (
            <tr
              key={rowKey}
              className="border-b align-top last:border-b-0"
              data-testid="workload-period-row"
            >
              <td className="py-2 pr-4">
                <div className="font-medium">{period.process_name}</div>
                {notes.map((note) => (
                  <div key={note} className="text-xs text-muted-foreground">
                    {note}
                  </div>
                ))}
                <WorkloadAdvice period={period} />
              </td>
              <td className="py-2 pr-4 whitespace-nowrap">
                {formatSpan(period)}
              </td>
              <td className="py-2 pr-4 text-right tabular-nums">
                {period.high_load_minutes}
              </td>
              <td className="py-2 pr-4 text-right tabular-nums">
                {formatWorkloadValue(
                  metric,
                  summary.max,
                  settings.temperatureUnit,
                ) ?? notRecorded}
              </td>
              <td className="py-2 pr-4 text-right tabular-nums">
                {formatWorkloadValue(
                  metric,
                  summary.avg,
                  settings.temperatureUnit,
                ) ?? notRecorded}
              </td>
              <td className="py-2 text-right">
                <Button
                  type="button"
                  variant="outline"
                  size="sm"
                  onClick={() => {
                    onOpenInSnapshot({ start: period.start, end: period.end })
                      .then(() => setOpenFailedKey(null))
                      .catch((error) => {
                        console.error("Failed to open Insight Snapshot", error);
                        setOpenFailedKey(rowKey);
                      });
                  }}
                >
                  {t("pages.insights.workload.openInSnapshot")}
                </Button>
                {openFailedKey === rowKey && (
                  <ActionFailure
                    message={t("pages.insights.workload.openFailed")}
                  />
                )}
              </td>
            </tr>
          );
        })}
      </tbody>
    </table>
  );
};
