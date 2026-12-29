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

const maxRetentionDays = 100000;

const parseRetentionDays = (value: string) => {
  const days = Number(value);
  return Number.isInteger(days) && days >= 1 && days <= maxRetentionDays
    ? days
    : null;
};

/**
 * Edits a retention period as a draft and saves it on Enter or when the field
 * loses focus. History older than the saved value is deleted at the next
 * start, so a half-typed number must not be saved.
 */
const RetentionDaysInput = ({
  id,
  placeholder,
  storedDays,
  onSave,
  disabled,
}: {
  id: string;
  placeholder: string;
  storedDays: number;
  onSave: (days: number) => Promise<boolean>;
  disabled?: boolean;
}) => {
  const [draft, setDraft] = useState(() => String(storedDays));

  // Reset the draft when the stored value changes (e.g. a preset was chosen).
  // Adjusting state during render avoids an extra effect pass.
  const [syncedDays, setSyncedDays] = useState(storedDays);
  if (syncedDays !== storedDays) {
    setSyncedDays(storedDays);
    setDraft(String(storedDays));
  }

  const commitDraft = async () => {
    const days = parseRetentionDays(draft);
    if (days === null || days === storedDays || !(await onSave(days))) {
      setDraft(String(storedDays));
    }
  };

  return (
    <Input
      id={id}
      className="w-32"
      type="number"
      placeholder={placeholder}
      value={draft}
      onChange={(e) => setDraft(e.target.value)}
      onBlur={(e) => {
        // Switching to another window or closing this one also fires blur, but
        // the field stays the active element: the user has not left it yet.
        if (document.activeElement === e.currentTarget) return;
        void commitDraft();
      }}
      onKeyDown={(e) => {
        // The Enter that confirms IME text is not a save. WebKit reports it with
        // isComposing false and keyCode 229.
        const confirmsIme = e.nativeEvent.isComposing || e.keyCode === 229;
        if (e.key === "Enter" && !confirmsIme) {
          e.currentTarget.blur();
        }
      }}
      min={1}
      max={maxRetentionDays}
      disabled={disabled}
    />
  );
};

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

  const changeHardwareArchiveRetentionDays = async (value: number) => {
    const saved = await setHardwareArchiveRetentionDays(value);
    if (saved) {
      markRestartRequired();
    }
    return saved;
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
    if (saved) {
      markRestartRequired();
    }
    return saved;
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
              <RetentionDaysInput
                id={holdingPeriodId}
                placeholder={t(
                  "pages.settings.insights.holdingPeriod.placeHolder",
                )}
                storedDays={settings.hardwareArchive.retentionDays}
                onSave={changeHardwareArchiveRetentionDays}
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
          <RetentionDaysInput
            id={storageHealthRetentionId}
            placeholder={t(
              "pages.settings.insights.storageHealth.retention.placeHolder",
            )}
            storedDays={storageHealthRetentionDays}
            onSave={changeStorageHealthRetentionDays}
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
                onClick={() => changeStorageHealthRetentionDays(preset.value)}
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
