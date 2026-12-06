import { ArrowSquareOutIcon } from "@phosphor-icons/react";
import { useState } from "react";
import { useTranslation } from "react-i18next";
import { ActionFailure } from "@/components/ActionFailure";
import { Button } from "@/components/ui/button";
import { Label } from "@/components/ui/label";
import { Skeleton } from "@/components/ui/skeleton";
import { Switch } from "@/components/ui/switch";
import { useTauriStore } from "@/hooks/tauri/useTauriStore";
import { openURL } from "@/lib/openUrl";
import { externalComponentGuidanceDocsBaseUrl } from "@/model/externalComponentGuidance";
import { ElevatedStartupModeToggle } from "./ElevatedStartupModeToggle";
import { ExternalComponentSetupSection } from "./ExternalComponentSetupSection";
import { ProductAnalyticsSection } from "./ProductAnalyticsSection";
import { SensorServiceSection } from "./SensorServiceSection";

export const AdvancedSettings = () => {
  const { t, i18n } = useTranslation();
  const [docsOpenFailed, setDocsOpenFailed] = useState(false);
  const [showGpuUsageSource, setShowGpuUsageSource, isPending] = useTauriStore(
    "showGpuUsageSource",
    false,
  );

  const handleOpenExternalComponentDocs = async () => {
    setDocsOpenFailed(false);
    try {
      await openURL(
        externalComponentGuidanceDocsBaseUrl(
          i18n.resolvedLanguage ?? i18n.language,
        ),
      );
    } catch (err) {
      console.error("Failed to open external components documentation:", err);
      setDocsOpenFailed(true);
    }
  };

  return (
    <div className="p-4">
      <h3 className="py-3 text-2xl font-bold">
        {t("pages.settings.advanced.name")}
      </h3>
      <div className="px-4">
        <ElevatedStartupModeToggle />
        <SensorServiceSection />
        <div className="flex w-full items-center justify-between space-x-4 py-6 xl:w-1/3">
          <div className="space-y-0.5">
            <Label htmlFor="showGpuUsageSource" className="text-lg">
              {t("pages.settings.advanced.showGpuUsageSource")}
            </Label>
            <p className="text-sm text-muted-foreground">
              {t("pages.settings.advanced.showGpuUsageSourceDescription")}
            </p>
          </div>

          {!isPending ? (
            <Switch
              id="showGpuUsageSource"
              checked={showGpuUsageSource ?? false}
              onCheckedChange={setShowGpuUsageSource}
            />
          ) : (
            <Skeleton className="h-6 w-11 rounded-full" />
          )}
        </div>
        <ExternalComponentSetupSection />
        <div className="w-full py-6 xl:w-1/2">
          <div className="flex w-full flex-col items-start gap-4 sm:flex-row sm:items-center sm:justify-between">
            <div className="space-y-0.5">
              <Label className="text-lg">
                {t("pages.settings.advanced.externalComponents")}
              </Label>
              <p className="text-sm text-muted-foreground">
                {t("pages.settings.advanced.externalComponentsDescription")}
              </p>
            </div>

            <Button
              onClick={() => void handleOpenExternalComponentDocs()}
              type="button"
              variant="secondary"
            >
              {t("pages.settings.advanced.openExternalComponentsDocs")}
              <ArrowSquareOutIcon size={16} />
            </Button>
          </div>
          {docsOpenFailed && (
            <ActionFailure
              message={t(
                "pages.settings.advanced.openExternalComponentsDocsError",
              )}
              className="mt-2"
            />
          )}
        </div>
        <ProductAnalyticsSection />
      </div>
    </div>
  );
};
