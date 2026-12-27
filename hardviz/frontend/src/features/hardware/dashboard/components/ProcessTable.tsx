import {
  ArrowsOutIcon,
  CaretDownIcon,
  CaretUpIcon,
  GearIcon,
} from "@phosphor-icons/react";
import { DialogDescription } from "@radix-ui/react-dialog";
import { VisuallyHidden } from "@radix-ui/react-visually-hidden";
import { type JSX, useState } from "react";
import { useTranslation } from "react-i18next";
import { twMerge } from "tailwind-merge";
import { LoadFailure } from "@/components/LoadFailure";
import {
  Dialog,
  DialogContent,
  DialogHeader,
  DialogTitle,
  DialogTrigger,
} from "@/components/ui/dialog";
import { ScrollArea, ScrollBar } from "@/components/ui/scroll-area";
import { minOpacity } from "@/consts/style";
import { useProcessInfo } from "@/features/hardware/hooks/useProcessInfo";
import {
  type ProcessSortConfig,
  sortProcesses,
} from "@/features/hardware/processSort";
import { useSettingsAtom } from "@/hooks/settings/useSettingsAtom";
import { cn } from "@/lib/utils";
import type { ProcessInfo_Serialize as ProcessInfo } from "@/rspc/bindings";

export const ProcessesTable = ({
  headingStyle = "card",
  fillHeight = false,
}: {
  /**
   * "card" keeps the classic Hardware Dashboard heading. "panel" matches the
   * Performance panel eyebrow so the process card does not read as a
   * differently-styled block among its neighbours.
   */
  headingStyle?: "card" | "panel";
  /**
   * Grow the table to the height the parent gives the card, keeping the
   * default height as the minimum. The parent must be a flex column.
   */
  fillHeight?: boolean;
} = {}) => {
  const { t } = useTranslation();
  const { settings } = useSettingsAtom();
  const { processes, hasError } = useProcessInfo({ includeGpu: true });

  const [sortConfig, setSortConfig] =
    useState<ProcessSortConfig<ProcessInfo> | null>(null);

  const sortedProcesses = sortProcesses(processes, sortConfig);

  const requestSort = (key: keyof ProcessInfo) => {
    let direction: "ascending" | "descending" = "ascending";
    if (
      sortConfig &&
      sortConfig.key === key &&
      sortConfig.direction === "ascending"
    ) {
      direction = "descending";
    }
    setSortConfig({ key, direction });
  };

  const isPanelHeading = headingStyle === "panel";

  return (
    <div
      className={cn(
        "bg-card-non-transparent p-4",
        isPanelHeading ? "rounded-2xl" : "rounded-md",
        fillHeight && "flex flex-1 flex-col",
      )}
      data-testid="live-process-table"
      style={{
        opacity:
          settings.selectedBackgroundImg != null
            ? Math.max(
                (1 - settings.backgroundImgOpacity / 100) ** 2,
                minOpacity,
              )
            : 1,
      }}
    >
      <Dialog>
        {isPanelHeading ? (
          <div className="mb-2 flex min-h-9 items-center gap-2">
            <GearIcon size={18} color="var(--color-process)" />
            <h4 className="font-mono text-[11px] font-semibold tracking-[0.18em] text-muted-foreground uppercase">
              {t("shared.process")}
            </h4>
            <DialogTrigger
              type="button"
              aria-label={t("shared.expandProcessTable")}
              className="ml-auto flex cursor-pointer items-center justify-center rounded-md text-muted-foreground hover:text-foreground focus:outline-hidden focus-visible:ring-2 focus-visible:ring-ring/50"
            >
              <ArrowsOutIcon size={20} />
            </DialogTrigger>
          </div>
        ) : (
          <div className="flex">
            <div className="mb-2 flex items-center">
              <div className="mr-2 mb-0.5 ml-6">
                <GearIcon size={24} color="var(--color-process)" />
              </div>
              <h4 className="text-xl font-bold">{t("shared.process")}</h4>
            </div>

            <div className="ml-auto">
              <DialogTrigger
                type="button"
                className="flex w-full cursor-pointer items-center justify-center hover:text-zinc-600 focus:outline-hidden dark:text-gray-400 dark:hover:text-white"
              >
                <ArrowsOutIcon size={28} />
              </DialogTrigger>
            </div>
          </div>
        )}

        {hasError ? (
          <LoadFailure
            className={fillHeight ? "min-h-64 flex-1" : "h-64"}
            message={t("shared.processListLoadFailed")}
          />
        ) : fillHeight ? (
          // The table is taken out of flow so its row count never grows the
          // card; the card height comes from its grid row, at least h-64. The
          // Radix ScrollArea root forces an inline `position: relative`, so a
          // plain div is the absolutely positioned layer.
          <div className="relative min-h-64 flex-1">
            <div className="absolute inset-0">
              <InfoTable
                className="h-full"
                processes={sortedProcesses}
                sortConfig={sortConfig}
                requestSort={requestSort}
                isTruncate
              />
            </div>
          </div>
        ) : (
          <div className="overflow-x-auto">
            <InfoTable
              className="h-64"
              processes={sortedProcesses}
              sortConfig={sortConfig}
              requestSort={requestSort}
              isTruncate
            />
          </div>
        )}

        <DialogContent className="m-8 rounded-md border bg-card-non-transparent p-4 text-foreground shadow-md 2xl:max-w-[800px]">
          <DialogHeader>
            <DialogTitle>{t("shared.process")}</DialogTitle>
            <DialogDescription>
              <VisuallyHidden>Expand the process as a list</VisuallyHidden>
            </DialogDescription>
          </DialogHeader>
          {hasError ? (
            <LoadFailure
              className="h-64"
              message={t("shared.processListLoadFailed")}
            />
          ) : (
            <InfoTable
              className="max-h-[400px] xl:max-h-[600px] 2xl:max-h-[800px]"
              processes={sortedProcesses}
              sortConfig={sortConfig}
              requestSort={requestSort}
            />
          )}
        </DialogContent>
      </Dialog>
    </div>
  );
};

const InfoTable = ({
  processes,
  sortConfig,
  requestSort,
  className,
  isTruncate,
}: {
  processes: ProcessInfo[];
  requestSort: (key: keyof ProcessInfo) => void;
  sortConfig: ProcessSortConfig<ProcessInfo> | null;
  className: string;
  isTruncate?: boolean;
}) => {
  const { t } = useTranslation();

  const sortIcon: Record<"ascending" | "descending", JSX.Element> = {
    ascending: <CaretUpIcon className="ml-1" size={18} />,
    descending: <CaretDownIcon className="ml-1" size={18} />,
  };

  return (
    <ScrollArea className={twMerge("w-full overflow-auto", className)}>
      <table className="w-full text-left">
        <thead className="sticky top-[-1px] h-14 bg-card-non-transparent">
          <tr className="border-b border-gray-700 text-sm xl:text-base">
            <th
              className="cursor-pointer py-2 pr-4 dark:text-gray-400"
              onClick={() => requestSort("pid")}
              onKeyDown={() => requestSort("pid")}
            >
              <div className="flex items-center">
                <span>PID</span>
                {sortConfig &&
                  sortConfig.key === "pid" &&
                  sortIcon[sortConfig.direction]}
              </div>
            </th>
            <th
              className="cursor-pointer py-2 pr-4 dark:text-gray-400"
              onClick={() => requestSort("name")}
              onKeyDown={() => requestSort("name")}
            >
              <div className="flex items-center">
                <span>{t("shared.name")}</span>
                {sortConfig &&
                  sortConfig.key === "name" &&
                  sortIcon[sortConfig.direction]}
              </div>
            </th>
            <th
              className="cursor-pointer py-2 pr-4 dark:text-gray-400"
              onClick={() => requestSort("cpuUsage")}
              onKeyDown={() => requestSort("cpuUsage")}
            >
              <div className="flex items-center">
                <span>{t("shared.cpuUsage")}</span>
                {sortConfig &&
                  sortConfig.key === "cpuUsage" &&
                  sortIcon[sortConfig.direction]}
              </div>
            </th>
            <th
              className="cursor-pointer py-2 pr-4 dark:text-gray-400"
              title={t("shared.processGpuUsageHelp")}
              aria-sort={
                sortConfig?.key === "gpuUsage"
                  ? sortConfig.direction
                  : undefined
              }
            >
              <button
                type="button"
                className="flex cursor-pointer items-center rounded-sm focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-ring"
                onClick={() => requestSort("gpuUsage")}
              >
                <span>{t("shared.gpuUsage")}</span>
                {sortConfig?.key === "gpuUsage" && (
                  <span aria-hidden="true">
                    {sortIcon[sortConfig.direction]}
                  </span>
                )}
              </button>
            </th>
            <th
              className="cursor-pointer py-2 pr-4 dark:text-gray-400"
              onClick={() => requestSort("memoryUsage")}
              onKeyDown={() => requestSort("memoryUsage")}
            >
              <div className="flex items-center">
                <span>{t("shared.memoryUsage")}</span>
                {sortConfig &&
                  sortConfig.key === "memoryUsage" &&
                  sortIcon[sortConfig.direction]}
              </div>
            </th>
          </tr>
        </thead>
        <tbody>
          {processes.map((process) => (
            <tr
              key={process.pid}
              className="border-b border-gray-700 text-sm xl:text-base"
            >
              <td className="py-2">{process.pid}</td>
              <td
                className={cn(
                  isTruncate
                    ? "inline-block max-w-[150px] truncate px-2 py-2"
                    : "py-2",
                )}
              >
                {process.name}
              </td>
              <td className="py-2">{process.cpuUsage}%</td>
              {process.gpuUsage === null ? (
                <td
                  className="py-2"
                  title={t("shared.processGpuUsageUnavailable")}
                >
                  —
                </td>
              ) : (
                <td className="py-2">{process.gpuUsage}%</td>
              )}
              <td className="py-2">{process.memoryUsage} MB</td>
            </tr>
          ))}
        </tbody>
      </table>
      <ScrollBar className="ml-2" orientation="horizontal" />
    </ScrollArea>
  );
};
