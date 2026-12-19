import { useAtomValue } from "jotai";
import { useCallback } from "react";
import { useTranslation } from "react-i18next";
import { currentPeriodChange } from "@/features/hardware/insights/cooling/model/baselinePeriods";
import { formatHardwareChangeDate } from "@/features/hardware/insights/cooling/model/hardwareChanges";
import { coolingBaselinePeriodsAtom } from "@/features/hardware/store/coolingReads";
import { hardwareChangesAtom } from "@/features/hardware/store/hardwareChanges";
import type { HardwareChange } from "@/rspc/bindings";

/**
 * The Hardware Change the current Baseline Period follows (#2544), or `null`
 * before the first change and while either read is not there. Every
 * comparison reads only the days after it, so the panels name it.
 */
export const useBaselinePeriodChange = (): HardwareChange | null => {
  const periodsState = useAtomValue(coolingBaselinePeriodsAtom);
  const changesState = useAtomValue(hardwareChangesAtom);
  return currentPeriodChange(
    periodsState.kind === "ready" ? periodsState.data : null,
    changesState.kind === "ready" && changesState.data.kind === "available"
      ? changesState.data.changes
      : [],
  );
};

/**
 * The comparison panels' "establishing baseline" line: with the Hardware
 * Change the current Baseline Period follows, when there is one, so a reader
 * knows why a baseline they had is being established again.
 */
export const useEstablishingBaselineText = () => {
  const { t } = useTranslation();
  const change = useBaselinePeriodChange();
  return useCallback(
    (qualifyingDays: number, requiredDays: number) =>
      change == null
        ? t("pages.insights.cooling.dataState.establishing", {
            qualifyingDays,
            requiredDays,
          })
        : t("pages.insights.cooling.dataState.establishingAfterChange", {
            qualifyingDays,
            requiredDays,
            date: formatHardwareChangeDate(change.date),
          }),
    [t, change],
  );
};
