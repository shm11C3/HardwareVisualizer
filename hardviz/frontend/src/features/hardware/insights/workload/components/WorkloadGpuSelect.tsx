import { useId } from "react";
import { useTranslation } from "react-i18next";
import { ActionFailure } from "@/components/ActionFailure";
import { Label } from "@/components/ui/label";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";

/** Which GPU the machine's GPU readings come from, when there is a choice. */
export const WorkloadGpuSelect = ({
  gpuNames,
  gpuName,
  onGpuNameChange,
  saveFailed,
}: {
  gpuNames: string[];
  gpuName: string | null;
  onGpuNameChange: (gpuName: string) => void;
  /** Saving the chosen GPU failed; the choice did not stick. */
  saveFailed: boolean;
}) => {
  const { t } = useTranslation();
  const id = useId();

  if (gpuNames.length < 2 || gpuName == null) {
    return null;
  }
  return (
    <div className="space-y-1">
      <Label htmlFor={id}>{t("pages.insights.workload.gpu")}</Label>
      <Select value={gpuName} onValueChange={onGpuNameChange}>
        <SelectTrigger id={id} className="w-56">
          <SelectValue />
        </SelectTrigger>
        <SelectContent>
          {gpuNames.map((name) => (
            <SelectItem key={name} value={name}>
              {name}
            </SelectItem>
          ))}
        </SelectContent>
      </Select>
      {saveFailed && <ActionFailure message={t("shared.settingWriteFailed")} />}
    </div>
  );
};
