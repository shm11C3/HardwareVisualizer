import { CaretDownIcon, CaretRightIcon } from "@phosphor-icons/react";
import { useTranslation } from "react-i18next";
import { Sparkline } from "@/components/charts/Sparkline";
import { StorageHealthStatusIcon } from "@/features/hardware/dashboard/components/StorageHealthStatusIcon";
import {
  counterChange,
  counterSignals,
  dailySeries,
  wearDomain,
} from "@/features/hardware/insights/storage/utils/storageHistory";
import { cn } from "@/lib/utils";
import type { StorageHealthDeviceHistory } from "@/rspc/bindings";
import { DeviceHistoryDetail, formatSignalValue } from "./DeviceHistoryDetail";

/** The wear sparkline's colour, the detail chart's `--chart-1` blue. */
const WEAR_SPARKLINE_RGB = "55, 138, 221";

const CounterSummary = ({
  history,
}: {
  history: StorageHealthDeviceHistory;
}) => {
  const { t } = useTranslation();
  const rises = counterSignals.flatMap((signal) => {
    const change = counterChange(history.records, signal);
    return change && change.last > change.first
      ? [{ signal, delta: change.last - change.first }]
      : [];
  });
  if (rises.length === 0) {
    return (
      <span className="text-muted-foreground">
        {t("pages.insights.storage.overview.noCounterChanges")}
      </span>
    );
  }
  return (
    <span className="text-red-600 dark:text-red-400">
      {rises
        .map(({ signal, delta }) =>
          t("pages.insights.storage.overview.counterRise", {
            signal: t(`pages.insights.storage.signals.${signal}`),
            delta: delta.toLocaleString(),
          }),
        )
        .join(", ")}
    </span>
  );
};

/**
 * Every device with records in the period as one row. At most one row is
 * open, at full detail; which one is the caller's choice.
 */
export const DeviceOverviewList = ({
  histories,
  openDeviceId,
  onToggle,
  since,
  until,
}: {
  histories: StorageHealthDeviceHistory[];
  openDeviceId: string | null;
  onToggle: (deviceId: string) => void;
  since: string;
  until: string;
}) => {
  const { t } = useTranslation();

  return (
    <div className="divide-y rounded-2xl border bg-card">
      {histories.map((history) => {
        const latest = history.records[history.records.length - 1];
        const open = history.deviceId === openDeviceId;
        const wear = dailySeries(
          history.records,
          "percentageUsed",
          since,
          until,
        );
        const reportsWear = wear.some(({ value }) => value != null);
        return (
          <div key={history.deviceId}>
            <button
              type="button"
              aria-expanded={open}
              onClick={() => onToggle(history.deviceId)}
              className={cn(
                "grid w-full cursor-pointer grid-cols-[20px_220px_minmax(0,1fr)_240px] items-center gap-4 px-4 py-3 text-left",
                !history.isActive && "text-muted-foreground",
              )}
            >
              {open ? (
                <CaretDownIcon size={16} />
              ) : (
                <CaretRightIcon size={16} />
              )}
              <span className="min-w-0">
                <span className="flex items-center gap-2 font-medium">
                  <StorageHealthStatusIcon status={latest.healthStatus} />
                  <span className="truncate">{latest.displayName}</span>
                </span>
                <span className="text-xs text-muted-foreground">
                  {history.isActive
                    ? (latest.protocol ?? "")
                    : t("pages.insights.storage.lastSeen", {
                        date: (history.lastSeenAt ?? latest.date).slice(0, 10),
                      })}
                </span>
              </span>
              <span className="h-8">
                {reportsWear ? (
                  <Sparkline
                    values={wear.map(({ value }) => value)}
                    colorRgb={WEAR_SPARKLINE_RGB}
                    lineGraphType="linear"
                    fill={false}
                    showScale={false}
                    range={wearDomain(wear)}
                  />
                ) : (
                  <span className="text-xs text-muted-foreground">
                    {t("pages.insights.storage.overview.wearNotReported")}
                  </span>
                )}
              </span>
              <span className="text-right text-xs">
                {latest.percentageUsed != null && (
                  <span className="mr-2">
                    {t("pages.insights.storage.signals.percentageUsed")}{" "}
                    {formatSignalValue("percentageUsed", latest.percentageUsed)}
                  </span>
                )}
                <CounterSummary history={history} />
              </span>
            </button>
            {open && (
              <div className="px-4 pb-4 pl-12">
                <DeviceHistoryDetail
                  history={history}
                  since={since}
                  until={until}
                />
              </div>
            )}
          </div>
        );
      })}
    </div>
  );
};
