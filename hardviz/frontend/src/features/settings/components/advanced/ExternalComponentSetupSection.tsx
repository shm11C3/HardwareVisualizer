import { platform } from "@tauri-apps/plugin-os";
import type { TFunction } from "i18next";
import { DownloadIcon } from "lucide-react";
import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { ActionFailure } from "@/components/ActionFailure";
import { NeedRestart } from "@/components/NeedRestart";
import { Button } from "@/components/ui/button";
import { Label } from "@/components/ui/label";
import { Skeleton } from "@/components/ui/skeleton";
import { Spinner } from "@/components/ui/spinner";
import { useProductEvent } from "@/hooks/analytics/useProductEvent";
import {
  elevationUnavailableReasonKey,
  useElevationAvailability,
} from "@/hooks/settings/useElevationAvailability";
import {
  commands,
  type ExternalComponent,
  type ExternalComponentModuleFileCondition,
  type ExternalComponentSetupFailureStage,
  type ExternalComponentSetupResult_Serialize as ExternalComponentSetupResult,
  type ExternalComponentSetupStatus_Serialize as ExternalComponentSetupStatus,
} from "@/rspc/bindings";
import { isError } from "@/types/result";

type ComponentEntry = {
  component: ExternalComponent;
  status: ExternalComponentSetupStatus | null;
};

/**
 * External Component Setup (ADR 0024): per-component state and the explicit
 * install action. Windows only; other platforms keep the documentation link.
 */
export const ExternalComponentSetupSection = () => {
  const { t } = useTranslation();
  const recordProductEvent = useProductEvent();
  const [entries, setEntries] = useState<ComponentEntry[] | null>(null);
  const [loadFailed, setLoadFailed] = useState(false);
  const [runningComponent, setRunningComponent] =
    useState<ExternalComponent | null>(null);
  const [lastResult, setLastResult] =
    useState<ExternalComponentSetupResult | null>(null);
  // The component whose last run could not produce a result at all (a command
  // error or a rejected call), reported under its card. A run that finished
  // as `failed` is a result and renders through `lastResult` instead.
  const [failedRunComponent, setFailedRunComponent] =
    useState<ExternalComponent | null>(null);
  // Whether the last run started with only outdated files to replace, so its
  // success is reported as an update rather than an installation.
  const [lastRunUpdateOnly, setLastRunUpdateOnly] = useState(false);
  const [restartDialogOpen, setRestartDialogOpen] = useState(false);

  const isWindows = platform() === "windows";
  // Setup runs the app elevated, which is refused outside Program Files (#2216).
  const elevationAvailability = useElevationAvailability();
  const elevationUnavailable = elevationAvailability !== "available";
  const elevationReasonKey = elevationUnavailableReasonKey(
    elevationAvailability,
  );

  useEffect(() => {
    if (!isWindows) return;

    let isCancelled = false;
    const loadEntries = async () => {
      try {
        const components = await commands.getExternalComponentSetupComponents();
        const loaded = await Promise.all(
          components.map(async (component): Promise<ComponentEntry> => {
            try {
              const result =
                await commands.getExternalComponentSetupStatus(component);
              if (isError(result)) {
                console.error(
                  "Failed to read external component setup status:",
                  result.error,
                );
                return { component, status: null };
              }
              return { component, status: result.data };
            } catch (err) {
              console.error(
                "Failed to read external component setup status:",
                err,
              );
              return { component, status: null };
            }
          }),
        );
        if (isCancelled) return;
        setEntries(loaded);
      } catch (err) {
        console.error(
          "Failed to list external component setup components:",
          err,
        );
        if (isCancelled) return;
        setEntries([]);
        setLoadFailed(true);
      }
    };
    void loadEntries();

    return () => {
      isCancelled = true;
    };
  }, [isWindows]);

  if (!isWindows) {
    return null;
  }

  const handleSetup = async (component: ExternalComponent) => {
    setRunningComponent(component);
    setLastResult(null);
    setFailedRunComponent(null);
    setLastRunUpdateOnly(
      isUpdateOnly(
        entries?.find((entry) => entry.component === component)?.status ?? null,
      ),
    );
    try {
      recordProductEvent({ capability: "externalComponentSetupStarted" });
      const result = await commands.runExternalComponentSetup(component);
      if (isError(result)) {
        console.error("Failed to run external component setup:", result.error);
        setFailedRunComponent(component);
        return;
      }

      setLastResult(result.data);
      setEntries((current) =>
        (current ?? []).map((entry) =>
          entry.component === component
            ? { component, status: result.data.status }
            : entry,
        ),
      );

      if (result.data.outcome === "installed") {
        setRestartDialogOpen(true);
      } else if (result.data.outcome === "failed") {
        console.error(
          "External component setup failed:",
          result.data.failureStage,
          result.data.detail,
        );
      }
    } catch (err) {
      console.error("Failed to run external component setup:", err);
      setFailedRunComponent(component);
    } finally {
      setRunningComponent(null);
    }
  };

  return (
    <div className="flex w-full flex-col gap-4 py-6 xl:w-1/2">
      <div className="space-y-0.5">
        <Label className="text-lg">
          {t("pages.settings.advanced.externalComponentSetup.title")}
        </Label>
        <p className="text-sm text-muted-foreground">
          {t("pages.settings.advanced.externalComponentSetup.description")}
        </p>
      </div>

      {entries === null ? (
        <Skeleton className="h-24 w-full rounded-md" />
      ) : loadFailed ? (
        <p className="text-sm text-destructive">
          {t("pages.settings.advanced.externalComponentSetup.statusError")}
        </p>
      ) : (
        entries.map((entry) => (
          <ComponentCard
            key={entry.component}
            entry={entry}
            running={runningComponent === entry.component}
            disabled={runningComponent !== null}
            elevationUnavailable={elevationUnavailable}
            elevationReasonKey={elevationReasonKey}
            result={
              lastResult?.component === entry.component ? lastResult : null
            }
            resultIsUpdate={lastRunUpdateOnly}
            runFailed={failedRunComponent === entry.component}
            onSetup={() => void handleSetup(entry.component)}
          />
        ))
      )}

      <NeedRestart
        alertOpen={restartDialogOpen}
        setAlertOpen={setRestartDialogOpen}
        description={
          lastRunUpdateOnly
            ? t(
                "pages.settings.advanced.externalComponentSetup.restartDescriptionUpdated",
              )
            : t(
                "pages.settings.advanced.externalComponentSetup.restartDescription",
              )
        }
      />
    </div>
  );
};

/**
 * `TFunction` is the type the component's own `t` has. `ReturnType<typeof
 * useTranslation>["t"]` is the un-inferred generic instead, and every call
 * through it re-instantiates the whole resource type (TS2589 as keys grow).
 */
type Translate = TFunction;

/**
 * Translates a failure stage through a `t` scoped to
 * `...externalComponentSetup.failureStage`, whose leaf keys are exactly the
 * `ExternalComponentSetupFailureStage` values.
 *
 * A table of 18 closures over the unscoped `t` sat at TypeScript's type
 * instantiation limit: each closure re-instantiated the full-resource
 * `TFunction`, so adding translation keys anywhere could tip the file into
 * TS2589. The scoped `t` only knows the 18 leaves.
 */
type TranslateFailureStage = (
  stage: ExternalComponentSetupFailureStage,
) => string;

/**
 * The elevated setup process reports only an exit code, so the stage is the
 * user-facing explanation. `result.detail` is technical text (exit codes,
 * OS errors), so it goes to the log and never into the message.
 */
const failureMessage = (
  t: Translate,
  translateFailureStage: TranslateFailureStage,
  result: ExternalComponentSetupResult,
): string => {
  return t("pages.settings.advanced.externalComponentSetup.result.failed", {
    detail: translateFailureStage(result.failureStage ?? "other"),
  });
};

/** Copy keys per component; a component without copy has no setup plan. */
const componentCopyKeys = (component: ExternalComponent) => {
  switch (component) {
    case "pawnio":
      return {
        name: "pages.settings.advanced.externalComponentSetup.components.pawnio.name",
        description:
          "pages.settings.advanced.externalComponentSetup.components.pawnio.description",
      } as const;
    case "smartctl":
      return null;
  }
};

const filesWith = (
  status: ExternalComponentSetupStatus | null,
  condition: ExternalComponentModuleFileCondition,
): string[] =>
  (status?.moduleFiles ?? [])
    .filter((f) => f.condition === condition)
    .map((f) => f.fileName);

/** Whether a run from `status` would only replace outdated files. */
const isUpdateOnly = (status: ExternalComponentSetupStatus | null): boolean =>
  status?.runtime.state === "installed" &&
  filesWith(status, "missing").length === 0 &&
  filesWith(status, "outdated").length > 0;

type ComponentCardProps = {
  entry: ComponentEntry;
  running: boolean;
  disabled: boolean;
  elevationUnavailable: boolean;
  elevationReasonKey: ReturnType<typeof elevationUnavailableReasonKey>;
  result: ExternalComponentSetupResult | null;
  /** Whether `result` comes from a run that only replaced outdated files. */
  resultIsUpdate: boolean;
  /** Whether the last run ended without a result (command error or throw). */
  runFailed: boolean;
  onSetup: () => void;
};

const ComponentCard = ({
  entry,
  running,
  disabled,
  elevationUnavailable,
  elevationReasonKey,
  result,
  resultIsUpdate,
  runFailed,
  onSetup,
}: ComponentCardProps) => {
  const { t } = useTranslation();
  const { t: translateFailureStage } = useTranslation("translation", {
    keyPrefix: "pages.settings.advanced.externalComponentSetup.failureStage",
  });
  const { component, status } = entry;
  const copy = componentCopyKeys(component);
  const componentName = copy ? t(copy.name) : component;

  const presentCount =
    status?.moduleFiles.filter((f) => f.condition !== "missing").length ?? 0;
  const missingFiles = filesWith(status, "missing");
  const outdatedFiles = filesWith(status, "outdated");
  const runtimeInstalled = status?.runtime.state === "installed";
  const updateOnly = isUpdateOnly(status);

  const actionLabel = !runtimeInstalled
    ? t("pages.settings.advanced.externalComponentSetup.install")
    : updateOnly
      ? t("pages.settings.advanced.externalComponentSetup.updateFiles")
      : outdatedFiles.length > 0
        ? t("pages.settings.advanced.externalComponentSetup.installAndUpdate")
        : t("pages.settings.advanced.externalComponentSetup.installMissing");

  const runtimeLine = (setupStatus: ExternalComponentSetupStatus): string => {
    switch (setupStatus.runtime.state) {
      case "installed":
        return setupStatus.runtime.version
          ? t(
              "pages.settings.advanced.externalComponentSetup.runtimeInstalled",
              { version: setupStatus.runtime.version },
            )
          : t(
              "pages.settings.advanced.externalComponentSetup.runtimeInstalledUnknownVersion",
            );
      case "notInstalled":
        return t(
          "pages.settings.advanced.externalComponentSetup.runtimeMissing",
          { version: setupStatus.pinnedRuntimeVersion },
        );
      case "unknown":
        return t(
          "pages.settings.advanced.externalComponentSetup.runtimeUnknown",
        );
    }
  };

  const resultMessage = (setupResult: ExternalComponentSetupResult): string => {
    switch (setupResult.outcome) {
      case "installed":
        return resultIsUpdate
          ? t("pages.settings.advanced.externalComponentSetup.result.updated", {
              component: componentName,
            })
          : t(
              "pages.settings.advanced.externalComponentSetup.result.installed",
              { component: componentName },
            );
      case "rebootRequired":
        return t(
          "pages.settings.advanced.externalComponentSetup.result.rebootRequired",
          { component: componentName },
        );
      case "alreadyInstalled":
        return t(
          "pages.settings.advanced.externalComponentSetup.result.alreadyInstalled",
          { component: componentName },
        );
      case "cancelled":
        return t(
          "pages.settings.advanced.externalComponentSetup.result.cancelled",
        );
      case "failed":
        return failureMessage(t, translateFailureStage, setupResult);
    }
  };

  const blocked = status !== null && status.setupBlocker !== null;

  return (
    <div className="rounded-md border border-border p-4">
      <div className="flex flex-col gap-3 sm:flex-row sm:items-start sm:justify-between">
        <div className="space-y-1">
          <p className="font-semibold">{componentName}</p>
          {copy && (
            <p className="text-sm text-muted-foreground">
              {t(copy.description)}
            </p>
          )}
          {status === null ? (
            <p className="text-sm text-destructive">
              {t("pages.settings.advanced.externalComponentSetup.statusError")}
            </p>
          ) : (
            <ul className="text-sm">
              <li>{runtimeLine(status)}</li>
              <li>
                {t(
                  "pages.settings.advanced.externalComponentSetup.moduleFiles",
                  {
                    present: presentCount,
                    total: status.moduleFiles.length,
                  },
                )}
                {missingFiles.length > 0 && (
                  <span className="text-muted-foreground">
                    {" "}
                    {t(
                      "pages.settings.advanced.externalComponentSetup.missingModuleFiles",
                      { files: missingFiles.join(", ") },
                    )}
                  </span>
                )}
              </li>
              {outdatedFiles.length > 0 && (
                <li>
                  {t(
                    "pages.settings.advanced.externalComponentSetup.outdatedModuleFiles",
                    {
                      version: status.pinnedModulesVersion,
                      files: outdatedFiles.join(", "),
                    },
                  )}
                </li>
              )}
              {elevationReasonKey && !status.complete && (
                <li className="text-amber-600 dark:text-amber-400">
                  {t(elevationReasonKey)}
                </li>
              )}
              {blocked && (
                <li className="text-destructive">
                  {t(
                    "pages.settings.advanced.externalComponentSetup.setupBlocked",
                    { detail: status.setupBlocker },
                  )}
                </li>
              )}
            </ul>
          )}
        </div>

        {status !== null && (
          <Button
            type="button"
            variant={status.complete ? "secondary" : "default"}
            disabled={
              status.complete || blocked || disabled || elevationUnavailable
            }
            onClick={onSetup}
          >
            {running ? (
              <Spinner className="size-4" />
            ) : (
              <DownloadIcon className="size-4" />
            )}
            {status.complete
              ? t("pages.settings.advanced.externalComponentSetup.complete")
              : actionLabel}
          </Button>
        )}
      </div>

      {running && (
        <p className="pt-3 text-sm text-muted-foreground" role="status">
          {t("pages.settings.advanced.externalComponentSetup.running")}
        </p>
      )}

      {!running &&
        result !== null &&
        (result.outcome === "failed" ? (
          <ActionFailure message={resultMessage(result)} className="pt-3" />
        ) : (
          <p className="pt-3 text-sm" role="status">
            {resultMessage(result)}
          </p>
        ))}

      {!running && runFailed && (
        <ActionFailure
          message={t(
            "pages.settings.advanced.externalComponentSetup.result.failed",
            { detail: translateFailureStage("other") },
          )}
          className="pt-3"
        />
      )}
    </div>
  );
};
