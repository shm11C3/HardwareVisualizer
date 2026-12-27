import { CaretDownIcon, CaretRightIcon } from "@phosphor-icons/react";
import { Fragment, type ReactNode, useState } from "react";
import { useTranslation } from "react-i18next";
import type { SnapshotPeriod } from "@/features/hardware/insights/snapshot/types/snapshotType";
import type { ProcessIcons } from "@/features/hardware/insights/workload/hooks/useProcessIcons";
import {
  formatDateTime,
  formatSpan,
} from "@/features/hardware/insights/workload/model/formatPeriodTime";
import {
  formatWorkloadValue,
  isSameWorkloadSort,
  latestEnd,
  type MachineMetric,
  summarizeWorkloadMetric,
  totalHighLoadMinutes,
  type WorkloadApplication,
  type WorkloadMetric,
  type WorkloadSort,
} from "@/features/hardware/insights/workload/model/workloadPeriod";
import { useSettingsAtom } from "@/hooks/settings/useSettingsAtom";
import type { WorkloadPeriod_Serialize as WorkloadPeriod } from "@/rspc/bindings";
import { OpenInSnapshot, PeriodNotes } from "./PeriodDetails";
import { ProcessIcon } from "./ProcessIcon";

/**
 * One row per application that kept the CPU or GPU busy. Opening a row lists
 * the times it did, in the same columns. The application's CPU and GPU usage
 * always stand side by side: either one alone can be what made it count.
 */
export const WorkloadTable = ({
  applications,
  icons,
  metric,
  gpuName,
  sort,
  onSortChange,
  onOpenInSnapshot,
}: {
  applications: WorkloadApplication[];
  icons: ProcessIcons;
  metric: MachineMetric;
  gpuName: string | null;
  sort: WorkloadSort;
  onSortChange: (sort: WorkloadSort) => void;
  onOpenInSnapshot: (period: SnapshotPeriod) => Promise<void>;
}) => {
  const { t } = useTranslation();
  const [openNames, setOpenNames] = useState<ReadonlySet<string>>(new Set());
  const metrics: WorkloadMetric[] = [
    "processCpuUsage",
    "processGpuUsage",
    metric,
  ];

  const toggle = (name: string) =>
    setOpenNames((current) => {
      const next = new Set(current);
      if (!next.delete(name)) {
        next.add(name);
      }
      return next;
    });

  const sortHeader = (key: string, own: WorkloadSort, label: string) => (
    <SortHeader
      key={key}
      active={isSameWorkloadSort(sort, own)}
      onClick={() => onSortChange(own)}
    >
      {label}
    </SortHeader>
  );

  return (
    <div className="overflow-x-auto">
      <table className="w-full text-sm" data-testid="workload-table">
        <thead className="text-muted-foreground">
          <tr>
            <td colSpan={3} />
            {metrics.map((shown) => (
              <th
                key={shown}
                colSpan={2}
                scope="colgroup"
                className="pt-2 pl-4 text-right font-medium whitespace-nowrap"
              >
                {t(`pages.insights.workload.metrics.${shown}`)}
              </th>
            ))}
          </tr>
          <tr className="border-b">
            <th scope="col" className="py-2 text-left font-medium">
              {t("pages.insights.workload.columns.application")}
            </th>
            {sortHeader(
              "latest",
              { kind: "latest" },
              t("pages.insights.workload.columns.latest"),
            )}
            {sortHeader(
              "minutes",
              { kind: "minutes" },
              t("pages.insights.workload.columns.minutes"),
            )}
            {metrics.flatMap((shown) =>
              (["avg", "max"] as const).map((stat) =>
                sortHeader(
                  `${shown}-${stat}`,
                  { kind: "metric", metric: shown, stat },
                  t(`pages.insights.workload.columns.${stat}`),
                ),
              ),
            )}
          </tr>
        </thead>
        <tbody>
          {applications.map(({ processName, genericRuntime, periods }) => {
            const open = openNames.has(processName);
            return (
              <Fragment key={processName}>
                <tr
                  className="border-b align-top"
                  data-testid="workload-application-row"
                >
                  <td className="py-2">
                    <button
                      type="button"
                      aria-expanded={open}
                      onClick={() => toggle(processName)}
                      className="flex cursor-pointer items-start gap-2 rounded-sm text-left focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-ring"
                    >
                      {open ? (
                        <CaretDownIcon className="mt-0.5 shrink-0" size={16} />
                      ) : (
                        <CaretRightIcon className="mt-0.5 shrink-0" size={16} />
                      )}
                      <ProcessIcon src={icons.get(processName)} size={20} />
                      <span>
                        <span className="block font-medium">{processName}</span>
                        <span className="block text-xs text-muted-foreground">
                          {t("pages.insights.workload.periodCount", {
                            count: periods.length,
                          })}
                        </span>
                      </span>
                    </button>
                    {genericRuntime && (
                      <div className="pl-6 text-xs text-muted-foreground">
                        {t("pages.insights.workload.genericRuntime")}
                      </div>
                    )}
                  </td>
                  <td className="py-2 pl-4 text-right whitespace-nowrap tabular-nums">
                    {formatDateTime(latestEnd(periods))}
                  </td>
                  <ValueCells
                    periods={periods}
                    metrics={metrics}
                    gpuName={gpuName}
                  />
                </tr>
                {open &&
                  periods.map((period) => (
                    <tr
                      key={period.start}
                      className="border-b bg-muted/40 align-top"
                      data-testid="workload-period-row"
                    >
                      <td colSpan={2} className="py-2 pl-6">
                        <div className="flex flex-wrap items-center gap-x-3">
                          <span className="whitespace-nowrap">
                            {formatSpan(period)}
                          </span>
                          <OpenInSnapshot
                            period={period}
                            onOpenInSnapshot={onOpenInSnapshot}
                          />
                        </div>
                        <PeriodNotes period={period} />
                      </td>
                      <ValueCells
                        periods={[period]}
                        metrics={metrics}
                        gpuName={gpuName}
                      />
                    </tr>
                  ))}
              </Fragment>
            );
          })}
        </tbody>
      </table>
    </div>
  );
};

const SortHeader = ({
  active,
  onClick,
  children,
}: {
  active: boolean;
  onClick: () => void;
  children: ReactNode;
}) => (
  <th
    scope="col"
    aria-sort={active ? "descending" : undefined}
    className="py-2 pl-4 text-right font-medium whitespace-nowrap"
  >
    <button
      type="button"
      onClick={onClick}
      className={`inline-flex cursor-pointer items-center gap-1 rounded-sm hover:text-foreground focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-ring ${
        active ? "text-foreground" : ""
      }`}
    >
      <CaretDownIcon
        aria-hidden="true"
        className={active ? "" : "invisible"}
        size={14}
      />
      {children}
    </button>
  </th>
);

/** The high-load minutes, then each metric's average and peak. */
const ValueCells = ({
  periods,
  metrics,
  gpuName,
}: {
  periods: WorkloadPeriod[];
  metrics: WorkloadMetric[];
  gpuName: string | null;
}) => {
  const { t } = useTranslation();
  const { settings } = useSettingsAtom();

  return (
    <>
      <td className="py-2 pl-4 text-right whitespace-nowrap tabular-nums">
        {t("pages.insights.workload.minutesValue", {
          minutes: totalHighLoadMinutes(periods),
        })}
      </td>
      {metrics.flatMap((metric) => {
        const summary = summarizeWorkloadMetric(periods, metric, gpuName);
        return (["avg", "max"] as const).map((stat) => (
          <td
            key={`${metric}-${stat}`}
            className="py-2 pl-4 text-right whitespace-nowrap tabular-nums"
          >
            {formatWorkloadValue(
              metric,
              summary[stat],
              settings.temperatureUnit,
            ) ?? t("pages.insights.workload.notRecorded")}
          </td>
        ));
      })}
    </>
  );
};
