import { useTranslation } from "react-i18next";
import { HardwareCompatibilityGuideLink } from "@/components/HardwareCompatibilityGuideLink";
import { HardwareCompatibilityReport } from "@/components/HardwareCompatibilityReport";

/**
 * Optional invitation shown inside guidance for an unavailable provider. It
 * has no dismissal of its own: ignoring it, or hiding the guidance around it,
 * is enough.
 */
export const HardwareCompatibilityContribution = () => {
  const { t } = useTranslation();

  return (
    <div className="space-y-2">
      <p className="text-sm text-muted-foreground">
        {t("hardwareCompatibilityReport.contribute")}
      </p>
      <div className="flex flex-wrap items-center gap-x-4 gap-y-2">
        <HardwareCompatibilityReport
          label={t("hardwareCompatibilityReport.shortLabel")}
          variant="outline"
          size="sm"
        />
        <HardwareCompatibilityGuideLink />
      </div>
    </div>
  );
};
