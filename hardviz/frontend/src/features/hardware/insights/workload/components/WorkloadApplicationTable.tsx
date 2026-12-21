import { useTranslation } from "react-i18next";
import {
  formatWorkloadValue,
  type WorkloadApplication,
  type WorkloadMetric,
} from "@/features/hardware/insights/workload/model/workloadPeriod";
import { useSettingsAtom } from "@/hooks/settings/useSettingsAtom";

/**
 * One row per application, comparing its Workload Periods in the range on
 * the chosen metric: the highest peak and the minute-weighted average.
 */
export const WorkloadApplicationTable = ({
  applications,
  metric,
}: {
  applications: WorkloadApplication[];
  metric: WorkloadMetric;
}) => {
  const { t } = useTranslation();
  const { settings } = useSettingsAtom();
  const notRecorded = t("pages.insights.workload.notRecorded");

  return (
    <table className="w-full text-sm" data-testid="workload-application-table">
      <thead>
        <tr className="border-b text-left text-muted-foreground">
          <th className="py-2 pr-4 font-medium">
            {t("pages.insights.workload.columns.application")}
          </th>
          <th className="py-2 pr-4 text-right font-medium">
            {t("pages.insights.workload.columns.periods")}
          </th>
          <th className="py-2 pr-4 text-right font-medium">
            {t("pages.insights.workload.columns.minutes")}
          </th>
          <th className="py-2 pr-4 text-right font-medium">
            {t("pages.insights.workload.columns.peak")}
          </th>
          <th className="py-2 text-right font-medium">
            {t("pages.insights.workload.columns.average")}
          </th>
        </tr>
      </thead>
      <tbody>
        {applications.map((application) => (
          <tr
            key={application.processName}
            className="border-b align-top last:border-b-0"
            data-testid="workload-application-row"
          >
            <td className="py-2 pr-4">
              <div className="font-medium">{application.processName}</div>
              {application.genericRuntime && (
                <div className="text-xs text-muted-foreground">
                  {t("pages.insights.workload.genericRuntimeCombined")}
                </div>
              )}
            </td>
            <td className="py-2 pr-4 text-right tabular-nums">
              {application.periodCount}
            </td>
            <td className="py-2 pr-4 text-right tabular-nums">
              {application.highLoadMinutes}
            </td>
            <td className="py-2 pr-4 text-right tabular-nums">
              {formatWorkloadValue(
                metric,
                application.max,
                settings.temperatureUnit,
              ) ?? notRecorded}
            </td>
            <td className="py-2 text-right tabular-nums">
              {formatWorkloadValue(
                metric,
                application.avg,
                settings.temperatureUnit,
              ) ?? notRecorded}
            </td>
          </tr>
        ))}
      </tbody>
    </table>
  );
};
