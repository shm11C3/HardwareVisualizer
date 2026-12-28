import { CaretRightIcon } from "@phosphor-icons/react";
import { useState } from "react";
import { useTranslation } from "react-i18next";
import { ActionFailure } from "@/components/ActionFailure";
import { Button } from "@/components/ui/button";
import type { SnapshotPeriod } from "@/features/hardware/insights/snapshot/types/snapshotType";
import { snapshotRange } from "@/features/hardware/insights/workload/model/workloadPeriod";
import type { WorkloadPeriod_Serialize as WorkloadPeriod } from "@/rspc/bindings";

/** Opens Insight Snapshot on the period, and says so here if it could not. */
export const OpenInSnapshot = ({
  period,
  onOpenInSnapshot,
}: {
  period: WorkloadPeriod;
  onOpenInSnapshot: (period: SnapshotPeriod) => Promise<void>;
}) => {
  const { t } = useTranslation();
  const [failed, setFailed] = useState(false);

  return (
    <div>
      <Button
        type="button"
        variant="link"
        className="h-auto gap-1 p-0"
        onClick={() => {
          onOpenInSnapshot(snapshotRange(period))
            .then(() => setFailed(false))
            .catch((error) => {
              console.error("Failed to open Insight Snapshot", error);
              setFailed(true);
            });
        }}
      >
        {t("pages.insights.workload.openInSnapshot")}
        <CaretRightIcon size={14} />
      </Button>
      {failed && (
        <ActionFailure message={t("pages.insights.workload.openFailed")} />
      )}
    </div>
  );
};

/** What to know before reading the period's values. */
export const PeriodNotes = ({ period }: { period: WorkloadPeriod }) => {
  const { t } = useTranslation();

  return (
    <>
      {!period.gpu_usage_recorded && (
        <div className="text-xs text-muted-foreground">
          {t("pages.insights.workload.gpuNotRecorded")}
        </div>
      )}
      {period.overlapping_process_names.length > 0 && (
        <div className="text-xs text-muted-foreground">
          {t("pages.insights.workload.overlaps", {
            names: period.overlapping_process_names.join(", "),
          })}
        </div>
      )}
    </>
  );
};
