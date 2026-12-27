import { useId, useState } from "react";
import { useTranslation } from "react-i18next";
import { SettingWriteFailure } from "@/components/SettingWriteFailure";
import { Button } from "@/components/ui/button";
import { Checkbox } from "@/components/ui/checkbox";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import {
  Tooltip,
  TooltipContent,
  TooltipProvider,
  TooltipTrigger,
} from "@/components/ui/tooltip";
import { useRestartRequired } from "@/hooks/settings/useRestartRequired";
import { useSettingsAtom } from "@/hooks/settings/useSettingsAtom";
import { commands } from "@/rspc/bindings";

const storageHealthRetentionPresets = [
  { labelKey: "halfYear", value: 183 },
  { labelKey: "oneYear", value: 365 },
  { labelKey: "threeYears", value: 365 * 3 },
  { labelKey: "fiveYears", value: 365 * 5 },
] as const;

export const DataRetentionSettings = () => {
  const {
    settings,
    setHardwareArchiveRetentionDays,
    setScheduledDataDeletion,
    setStorageHealthRetentionDays,
  } = useSettingsAtom();
  const { t } = useTranslation();
  const { isRestartRequired: hasSettingChanged, markRestartRequired } =
    useRestartRequired();

  const holdingPeriodId = useId();
  const scheduledDataDeletionId = useId();
  const storageHealthRetentionId = useId();
  const storageHealthRetentionDays =
    settings.storageHealth.retentionDays ?? 365 * 3;
  const [storageHealthRetentionInput, setStorageHealthRetentionInput] =
    useState(() => String(storageHealthRetentionDays));

  // Reset the draft when the stored value changes (e.g. a save was normalized
  // or rolled back). Adjusting state during render avoids an extra effect pass.
  const [syncedRetentionDays, setSyncedRetentionDays] = useState(
    storageHealthRetentionDays,
  );
  if (syncedRetentionDays !== storageHealthRetentionDays) {
    setSyncedRetentionDays(storageHealthRetentionDays);
    setStorageHealthRetentionInput(String(storageHealthRetentionDays));
  }

  const changeNumberOfDays = async (value: number) => {
    await setHardwareArchiveRetentionDays(value);
    markRestartRequired();
  };

  const handleScheduledDataDeletion = async (value: boolean) => {
    await setScheduledDataDeletion(value);
    markRestartRequired();
  };

  const changeStorageHealthRetentionDays = async (value: number) => {
    if (value === storageHealthRetentionDays) {
      return true;
    }

    const saved = await setStorageHealthRetentionDays(value);
    if (!saved) {
      return false;
    }

    markRestartRequired();
    return true;
  };

  const parseStorageHealthRetentionDays = (value: string) => {
    const trimmed = value.trim();
    if (!trimmed) {
      return null;
    }

    const parsed = Number(trimmed);
    if (!Number.isFinite(parsed) || parsed < 1) {
      return null;
    }

    return Math.trunc(parsed);
  };

  const commitStorageHealthRetentionInput = async () => {
    const nextValue = parseStorageHealthRetentionDays(
      storageHealthRetentionInput,
    );
    if (nextValue === null) {
      setStorageHealthRetentionInput(String(storageHealthRetentionDays));
      return;
    }

    if (nextValue === storageHealthRetentionDays) {
      setStorageHealthRetentionInput(String(storageHealthRetentionDays));
      return;
    }

    const saved = await changeStorageHealthRetentionDays(nextValue);
    if (!saved) {
      setStorageHealthRetentionInput(String(storageHealthRetentionDays));
    }
  };

  return (
    <div className="py-4">
      <h4 className="text-xl font-bold">
        {t("pages.settings.insights.scheduledDataDeletion")}
      </h4>

      <p className="mt-2 text-sm whitespace-pre-wrap">
        {t("pages.settings.insights.holdingPeriod.description")}
      </p>

      <div className="py-4">
        <Label className="my-4 text-lg" htmlFor={holdingPeriodId}>
          {t("pages.settings.insights.holdingPeriod.title")}
        </Label>
        <div className="flex flex-wrap items-center justify-between gap-x-6 gap-y-3">
          <div>
            <div className="mt-2 flex items-center">
              <Input
                id={holdingPeriodId}
                className="w-32"
                type="number"
                placeholder={t(
                  "pages.settings.insights.holdingPeriod.placeHolder",
                )}
                value={settings.hardwareArchive.retentionDays}
                onChange={(e) => changeNumberOfDays(Number(e.target.value))}
                min={1}
                max={100000}
                disabled={!settings.hardwareArchive.scheduledDataDeletion}
              />
              <span className="ml-2">{t("shared.time.days")}</span>
            </div>
            <SettingWriteFailure actions="hardwareArchive.retentionDays" />
          </div>
          <div>
            <div className="flex items-center space-x-2">
              <Checkbox
                id={scheduledDataDeletionId}
                checked={
                  settings.hardwareArchive.scheduledDataDeletion ?? false
                }
                onCheckedChange={handleScheduledDataDeletion}
              />
              <Label
                htmlFor={scheduledDataDeletionId}
                className="flex items-center space-x-2 text-lg"
              >
                {t("pages.settings.insights.scheduledDataDeletionButton")}
              </Label>
            </div>
            <SettingWriteFailure actions="hardwareArchive.scheduledDeletion" />
          </div>
        </div>
      </div>
      <div className="py-4">
        <Label className="my-4 text-lg" htmlFor={storageHealthRetentionId}>
          {t("pages.settings.insights.storageHealth.retention.title")}
        </Label>
        <p className="mt-2 text-sm whitespace-pre-wrap">
          {t("pages.settings.insights.storageHealth.retention.description")}
        </p>
        <div className="mt-2 flex items-center">
          <Input
            id={storageHealthRetentionId}
            className="w-32"
            type="number"
            placeholder={t(
              "pages.settings.insights.storageHealth.retention.placeHolder",
            )}
            value={storageHealthRetentionInput}
            onChange={(e) => setStorageHealthRetentionInput(e.target.value)}
            onBlur={() => {
              void commitStorageHealthRetentionInput();
            }}
            onKeyDown={(e) => {
              if (e.key === "Enter") {
                e.currentTarget.blur();
              }
            }}
            min={1}
            max={100000}
          />
          <span className="ml-2">{t("shared.time.days")}</span>
        </div>
        <div className="mt-3 flex flex-wrap gap-2">
          {storageHealthRetentionPresets.map((preset) => {
            const isSelected = storageHealthRetentionDays === preset.value;

            return (
              <Button
                key={preset.value}
                type="button"
                size="sm"
                variant={isSelected ? "default" : "outline"}
                aria-pressed={isSelected}
                onClick={async () => {
                  const saved = await changeStorageHealthRetentionDays(
                    preset.value,
                  );
                  if (saved) {
                    setStorageHealthRetentionInput(String(preset.value));
                  }
                }}
              >
                {t(
                  `pages.settings.insights.storageHealth.retention.presets.${preset.labelKey}`,
                )}
              </Button>
            );
          })}
        </div>
        <SettingWriteFailure actions="storageHealth.retentionDays" />
      </div>
      <div className="flex items-center justify-end py-2">
        <TooltipProvider>
          <Tooltip>
            <TooltipTrigger asChild>
              <Button
                onClick={() => commands.restartApp()}
                disabled={!hasSettingChanged}
              >
                {t("pages.settings.insights.needRestart.restart")}
              </Button>
            </TooltipTrigger>
            <TooltipContent>
              <p className="whitespace-pre-wrap">
                {t("pages.settings.insights.needRestart.description")}
              </p>
            </TooltipContent>
          </Tooltip>
        </TooltipProvider>
      </div>
    </div>
  );
};
