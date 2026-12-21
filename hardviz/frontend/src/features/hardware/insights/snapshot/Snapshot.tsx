import { useTranslation } from "react-i18next";
import { LoadFailure } from "@/components/LoadFailure";
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from "@/components/ui/card";
import { useGpuNames } from "@/features/hardware/hooks/useGpuNames";
import { SnapshotIcon } from "@/features/hardware/insights/icons/SnapshotIcon";
import { useSettingsAtom } from "@/hooks/settings/useSettingsAtom";
import { ProcessHistoryTable } from "./components/ProcessHistoryTable";
import { SnapshotChart } from "./components/SnapshotChart";
import { SnapshotControls } from "./components/SnapshotControls";
import { useSnapshot } from "./hooks/useSnapshot";

export const Snapshot = () => {
  const {
    period,
    setPeriod,
    cpuRange,
    setCpuRange,
    memoryRange,
    setMemoryRange,
    axis,
    setAxis,
    chartAxis,
    filledLabels,
    filledChartData,
    filteredProcessData,
    totalMemoryMB,
    memoryMaxOption,
    setMemoryMaxOption,
    selectedMemoryMaxMB,
    hasError,
    retry,
  } = useSnapshot();
  const { settings } = useSettingsAtom();
  const { t } = useTranslation();
  // A failed read leaves the GPU axes out of the picker and says so beside it;
  // the machine-wide axes still work.
  const {
    gpuNames,
    hasError: gpuNamesHasError,
    retry: retryGpuNames,
  } = useGpuNames();

  return (
    <div className="my-4 space-y-6">
      {/* Controls Card */}
      <Card>
        <CardHeader className="pb-4">
          <CardTitle className="flex items-center gap-2">
            <SnapshotIcon size={24} color="currentColor" />
            {t("shared.snapshot.title")}
          </CardTitle>
          <CardDescription>{t("shared.snapshot.description")}</CardDescription>
        </CardHeader>
        <CardContent>
          <div className="space-y-4">
            <SnapshotControls
              period={period}
              setPeriod={setPeriod}
              cpuRange={cpuRange}
              setCpuRange={setCpuRange}
              memoryRange={memoryRange}
              setMemoryRange={setMemoryRange}
              axis={axis}
              setAxis={setAxis}
              gpuNames={gpuNames}
              gpuNamesHasError={gpuNamesHasError}
              onRetryGpuNames={retryGpuNames}
              selectedMemoryMaxMB={selectedMemoryMaxMB}
              memoryMaxOption={memoryMaxOption}
              setMemoryMaxOption={setMemoryMaxOption}
              totalMemoryMB={totalMemoryMB}
            />
          </div>
        </CardContent>
      </Card>

      {/* Chart Card */}
      <Card>
        <CardContent className="pt-6">
          <SnapshotChart
            labels={filledLabels}
            chartData={filledChartData}
            axis={chartAxis}
            settings={settings}
            hasError={hasError}
            onRetry={retry}
          />
        </CardContent>
      </Card>

      {/* Process Results Card */}
      {hasError ? (
        <LoadFailure className="py-8" message={t("shared.loadFailed")} />
      ) : filteredProcessData.length === 0 ? (
        <div className="space-y-2 py-8 text-center">
          <p className="text-muted-foreground">
            {t("shared.snapshot.noDataMessage")}
          </p>
          <p className="text-sm text-muted-foreground">
            {t("shared.snapshot.adjustFiltersHint")}
          </p>
        </div>
      ) : (
        <ProcessHistoryTable
          processStats={filteredProcessData}
          loading={false}
        />
      )}
    </div>
  );
};
