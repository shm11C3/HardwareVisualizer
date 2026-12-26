import { useTranslation } from "react-i18next";
import { workloadAdvice } from "@/features/hardware/insights/workload/model/workloadAdvice";
import type { WorkloadPeriod } from "@/rspc/bindings";

export const WorkloadAdvice = ({ period }: { period: WorkloadPeriod }) => {
  const { t } = useTranslation();
  const advice = workloadAdvice(period);

  return (
    <details className="mt-1 max-w-xs text-xs">
      <summary className="cursor-pointer font-medium underline underline-offset-2">
        {t("pages.insights.workload.advice.title")}
      </summary>
      <p className="mt-2 leading-relaxed">
        {t(`pages.insights.workload.advice.${advice.kind}`, {
          cpu: advice.cpu?.toFixed(1),
          gpu: advice.gpu?.toFixed(1),
        })}
      </p>
    </details>
  );
};
