import { useAtomValue } from "jotai";
import { useTranslation } from "react-i18next";
import { LoadFailure } from "@/components/LoadFailure";
import { Button } from "@/components/ui/button";
import { useRefreshHardwareChanges } from "@/features/hardware/insights/cooling/hooks/useHardwareChangeDialog";
import { hardwareChangesAtom } from "@/features/hardware/store/hardwareChanges";
import {
  useDatabaseConversionSettings,
  useOffersDatabaseConversionSettings,
} from "@/hooks/navigation/useDatabaseConversionSettings";

/**
 * Where Hardware Changes cannot be shown, this says why, in the place the
 * before/after comparison will take: the native database is not in use
 * (ADR 0030; the link only opens the Settings section, it never starts the
 * conversion), or the records failed to load. Renders nothing otherwise:
 * the records themselves appear as timeline markers.
 */
export const HardwareChangeNotice = () => {
  const { t } = useTranslation();
  const state = useAtomValue(hardwareChangesAtom);
  const refresh = useRefreshHardwareChanges();

  if (state.kind === "failed") {
    return (
      <LoadFailure
        className="rounded-2xl bg-card p-4"
        message={t("pages.insights.cooling.hardwareChange.loadFailed")}
        onRetry={refresh}
      />
    );
  }
  if (state.kind === "ready" && state.data.kind === "needsNativeDatabase") {
    return <NeedsNativeDatabaseNotice />;
  }
  return null;
};

const NeedsNativeDatabaseNotice = () => {
  const { t } = useTranslation();
  const openConversionSettings = useDatabaseConversionSettings();
  const offersConversion = useOffersDatabaseConversionSettings();

  return (
    <div
      className="flex flex-wrap items-center gap-x-3 rounded-2xl bg-card px-4 py-3 text-sm text-muted-foreground"
      data-testid="hardware-change-needs-native-database"
    >
      <span>
        {t("pages.insights.cooling.hardwareChange.needsNativeDatabase")}
      </span>
      {offersConversion && (
        <Button
          type="button"
          variant="link"
          className="h-auto p-0"
          onClick={openConversionSettings}
        >
          {t("pages.insights.cooling.hardwareChange.openSettings")}
        </Button>
      )}
    </div>
  );
};
