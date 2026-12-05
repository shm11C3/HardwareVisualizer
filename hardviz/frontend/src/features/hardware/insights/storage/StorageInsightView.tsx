import { useState } from "react";
import { useTranslation } from "react-i18next";
import { ActionFailure } from "@/components/ActionFailure";
import { LoadFailure } from "@/components/LoadFailure";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Skeleton } from "@/components/ui/skeleton";
import { useSelectedStorageDevice } from "@/features/hardware/hooks/useSelectedStorageDevice";
import { useSettingsAtom } from "@/hooks/settings/useSettingsAtom";
import { useTauriStore } from "@/hooks/tauri/useTauriStore";
import { DeviceOverviewList } from "./components/DeviceOverviewList";
import { VolumeCapacitySection } from "./components/VolumeCapacitySection";
import { useStorageHealthHistory } from "./hooks/useStorageHealthHistory";
import {
  isStorageInsightPeriod,
  type StorageInsightPeriod,
  storageInsightPeriodDays,
  storageInsightPeriods,
} from "./types";
import {
  chooseSubjectDeviceId,
  orderDeviceHistories,
} from "./utils/storageHistory";

/** The Storage Health retention default, used until settings have loaded. */
const DEFAULT_RETENTION_DAYS = 365 * 3;

/**
 * The Storage tab: every device's daily Storage Health Records as one row
 * each, with one row open at full detail.
 *
 * The open row is the Selected Storage Device the dashboard reads, or the
 * Focus Storage Device without one, so both screens follow one explicit
 * choice. Opening another row selects it. Closing the open row only hides
 * it here and keeps the selection, since closing is not a choice of a
 * different device (DP-06).
 *
 * Below the device rows, the capacity section charts each volume's used
 * space with its own period.
 */
export const StorageInsightView = () => {
  const { t } = useTranslation();
  const { settings } = useSettingsAtom();
  const [period, setPeriod, periodPending] =
    useTauriStore<StorageInsightPeriod>("storageInsightPeriod", "1y");
  const { selectedStorageDeviceId, selectStorageDevice } =
    useSelectedStorageDevice();
  const [collapsed, setCollapsed] = useState(false);

  const retentionDays =
    settings.storageHealth.retentionDays ?? DEFAULT_RETENTION_DAYS;
  const periodDays = storageInsightPeriodDays(period ?? "1y", retentionDays);
  const { state, retry } = useStorageHealthHistory(periodDays);
  const [periodSaveFailed, setPeriodSaveFailed] = useState(false);

  if (periodPending) return null;

  const histories =
    state.status === "loaded" ? orderDeviceHistories(state.histories) : [];
  const subjectId = chooseSubjectDeviceId(histories, selectedStorageDeviceId);

  const toggle = (deviceId: string) => {
    if (deviceId === subjectId && !collapsed) {
      setCollapsed(true);
      return;
    }
    selectStorageDevice(deviceId);
    setCollapsed(false);
  };

  return (
    <div className="space-y-4 pb-6">
      <div className="flex items-center justify-between gap-3">
        <div className="text-xs text-muted-foreground">
          {state.status === "loaded" && histories.length > 0 && (
            <>
              <p>
                {t("pages.insights.storage.overview.devicesInPeriod", {
                  count: histories.length,
                })}
              </p>
              <p>{t("pages.insights.storage.sharedSelection")}</p>
            </>
          )}
        </div>
        <div className="flex flex-col items-end gap-1">
          <Select
            value={period ?? "1y"}
            onValueChange={(next) => {
              if (!isStorageInsightPeriod(next)) return;
              setPeriod(next)
                .then(() => setPeriodSaveFailed(false))
                .catch((error) => {
                  console.error(
                    "Failed to save the Storage Insight period",
                    error,
                  );
                  setPeriodSaveFailed(true);
                });
            }}
          >
            <SelectTrigger
              className="w-[180px]"
              data-testid="storage-insight-period-select"
            >
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              {storageInsightPeriods.map((value) => (
                <SelectItem key={value} value={value}>
                  {t(`pages.insights.storage.periods.${value}`)}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
          {periodSaveFailed && (
            <ActionFailure message={t("shared.settingWriteFailed")} />
          )}
        </div>
      </div>

      {state.status === "loading" && <Skeleton className="h-64 w-full" />}
      {state.status === "failed" && (
        <LoadFailure message={t("shared.loadFailed")} onRetry={retry} />
      )}
      {state.status === "loaded" && histories.length === 0 && (
        <p className="text-sm text-muted-foreground">
          {t("pages.insights.storage.noHistory")}
        </p>
      )}
      {state.status === "loaded" && histories.length > 0 && (
        <DeviceOverviewList
          histories={histories}
          openDeviceId={collapsed ? null : subjectId}
          onToggle={toggle}
          since={state.since}
          until={state.until}
        />
      )}

      <VolumeCapacitySection retentionDays={retentionDays} />
    </div>
  );
};
