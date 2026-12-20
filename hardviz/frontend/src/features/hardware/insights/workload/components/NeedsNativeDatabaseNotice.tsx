import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import {
  useDatabaseConversionSettings,
  useOffersDatabaseConversionSettings,
} from "@/hooks/navigation/useDatabaseConversionSettings";

/**
 * Workload Periods are read from per-process GPU history, which only the
 * native database keeps (ADR 0030), so on SQLite the tab says so instead of
 * showing an empty list.
 */
export const NeedsNativeDatabaseNotice = () => {
  const { t } = useTranslation();
  const openConversionSettings = useDatabaseConversionSettings();
  const offersConversion = useOffersDatabaseConversionSettings();

  return (
    <div
      className="mt-4 flex flex-wrap items-center gap-x-3 py-12 text-sm text-muted-foreground"
      data-testid="workload-needs-native-database"
    >
      <span>{t("pages.insights.workload.needsNativeDatabase")}</span>
      {offersConversion && (
        <Button
          type="button"
          variant="link"
          className="h-auto p-0"
          onClick={openConversionSettings}
        >
          {t("pages.insights.process.gpu.openSettings")}
        </Button>
      )}
    </div>
  );
};
