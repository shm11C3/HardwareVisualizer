import { useAtomValue } from "jotai";
import { useState } from "react";
import { useTranslation } from "react-i18next";
import { LoadFailure } from "@/components/LoadFailure";
import { Button } from "@/components/ui/button";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Skeleton } from "@/components/ui/skeleton";
import {
  useOpenHardwareChangeDialog,
  useRefreshHardwareChangeComparisons,
} from "@/features/hardware/insights/cooling/hooks/useHardwareChangeDialog";
import {
  formatHardwareChangeDate,
  type HardwareChangeComparisonRow,
  hardwareChangeDeltaPerWattRows,
  hardwareChangeFanRows,
  hardwareChangePowerRows,
  hardwareChangeTemperatureRows,
  hardwareChangeThermalDeltaRows,
  selectHardwareChangeComparison,
} from "@/features/hardware/insights/cooling/model/hardwareChanges";
import {
  hardwareChangeComparisonsAtom,
  hardwareChangesAtom,
} from "@/features/hardware/store/hardwareChanges";
import { useSettingsAtom } from "@/hooks/settings/useSettingsAtom";
import type {
  HardwareChange_Serialize as HardwareChange,
  HardwareChangeComparison_Serialize as HardwareChangeComparison,
  HardwareChangeComparisonWindow_Serialize as HardwareChangeComparisonWindow,
  HardwareChangePart,
} from "@/rspc/bindings";

type ComparedState = Extract<
  HardwareChangeComparison["state"],
  { status: "compared" }
>;

const HEADING =
  "text-xs font-semibold tracking-[0.18em] text-muted-foreground uppercase";

/**
 * The before/after comparison of one Hardware Change (#2543 slice 2): per
 * CPU-load band, the days just before the change against the days just
 * after it. Core decides the windows, the gates and which reading is
 * comparable; this panel only lays the answer out.
 *
 * Hidden while there are no records. While the native database is not in
 * use, `HardwareChangeNotice` already says so in this place. The selected
 * change is UI-local state, never a preference: the latest change is shown
 * until another one is picked.
 */
export const HardwareChangeComparisonPanel = () => {
  const { t } = useTranslation();
  const changesState = useAtomValue(hardwareChangesAtom);
  const state = useAtomValue(hardwareChangeComparisonsAtom);
  const refresh = useRefreshHardwareChangeComparisons();
  const [selectedDate, setSelectedDate] = useState<string | null>(null);
  const partName = usePartName();

  const changes =
    changesState.kind === "ready" && changesState.data.kind === "available"
      ? changesState.data.changes
      : [];
  if (changes.length === 0) {
    return null;
  }

  if (state.kind === "failed") {
    return (
      <LoadFailure
        className="rounded-2xl bg-card p-4"
        message={t(
          "pages.insights.cooling.hardwareChange.comparison.loadFailed",
        )}
        onRetry={refresh}
      />
    );
  }
  if (state.kind === "loading") {
    return (
      <section
        className="rounded-2xl bg-card p-4"
        aria-busy="true"
        data-testid="hardware-change-comparison-loading"
      >
        <span className="sr-only">{t("shared.loading")}</span>
        <div className="space-y-1.5">
          <Skeleton className="h-3 w-1/3" />
          <Skeleton className="h-3 w-full" />
          <Skeleton className="h-3 w-5/6" />
        </div>
      </section>
    );
  }
  if (state.data.kind === "needsNativeDatabase") {
    return null;
  }

  const comparisons = state.data.comparisons;
  const comparison = selectHardwareChangeComparison(comparisons, selectedDate);
  if (comparison == null) {
    return null;
  }
  const change = changes.find((entry) => entry.date === comparison.changeDate);

  return (
    <section
      className="space-y-3 rounded-2xl bg-card p-4"
      data-testid="hardware-change-comparison"
    >
      <div className="flex flex-wrap items-center justify-between gap-2">
        <h3 className={HEADING}>
          {t("pages.insights.cooling.hardwareChange.comparison.title")}
        </h3>
        <div className="flex items-center gap-2">
          {comparisons.length > 1 && (
            <ChangeSelect
              comparisons={comparisons}
              changes={changes}
              value={comparison.changeDate}
              onChange={setSelectedDate}
            />
          )}
          {change != null && <EditButton change={change} />}
        </div>
      </div>
      {comparisons.length === 1 && change != null && (
        <p className="text-sm">{changeLabel(change, partName)}</p>
      )}
      <ComparisonBody comparison={comparison} parts={change?.parts ?? []} />
    </section>
  );
};

/** Names a part in the reader's language. */
const usePartName = () => {
  const { t } = useTranslation();
  return (part: HardwareChangePart) =>
    t(`pages.insights.cooling.hardwareChange.parts.${part}`);
};

/** "10/24/2026 · CPU cooler + Fans": the date and every changed part. */
const changeLabel = (
  change: HardwareChange,
  partName: (part: HardwareChangePart) => string,
) =>
  `${formatHardwareChangeDate(change.date)} · ${change.parts
    .map(partName)
    .join(" + ")}`;

const ChangeSelect = ({
  comparisons,
  changes,
  value,
  onChange,
}: {
  comparisons: readonly HardwareChangeComparison[];
  changes: readonly HardwareChange[];
  value: string;
  onChange: (date: string) => void;
}) => {
  const { t } = useTranslation();
  const partName = usePartName();

  return (
    <Select value={value} onValueChange={onChange}>
      <SelectTrigger
        className="w-[280px]"
        aria-label={t(
          "pages.insights.cooling.hardwareChange.comparison.select",
        )}
        data-testid="hardware-change-comparison-select"
      >
        <SelectValue />
      </SelectTrigger>
      <SelectContent>
        {/* Latest first: the one a user just recorded is the one they look for. */}
        {[...comparisons].reverse().map((entry) => {
          const change = changes.find((c) => c.date === entry.changeDate);
          return (
            <SelectItem key={entry.changeDate} value={entry.changeDate}>
              {change == null
                ? formatHardwareChangeDate(entry.changeDate)
                : changeLabel(change, partName)}
            </SelectItem>
          );
        })}
      </SelectContent>
    </Select>
  );
};

const EditButton = ({ change }: { change: HardwareChange }) => {
  const { t } = useTranslation();
  const openDialog = useOpenHardwareChangeDialog();

  return (
    <Button
      type="button"
      variant="outline"
      size="sm"
      onClick={() => openDialog({ mode: "edit", change })}
    >
      {t("pages.insights.cooling.hardwareChange.comparison.edit")}
    </Button>
  );
};

const ComparisonBody = ({
  comparison,
  parts,
}: {
  comparison: HardwareChangeComparison;
  parts: readonly HardwareChangePart[];
}) => {
  const { t } = useTranslation();
  const { state } = comparison;

  if (state.status === "evidenceExpired") {
    return (
      <p className="text-sm text-muted-foreground">
        {t("pages.insights.cooling.hardwareChange.comparison.evidenceExpired")}
      </p>
    );
  }

  return (
    <>
      <WindowsLine
        changeDate={comparison.changeDate}
        before={state.before}
        after={state.after}
        windowDays={comparison.windowDays}
      />
      {state.status === "collecting" ? (
        <p
          className="text-sm text-muted-foreground"
          data-testid="hardware-change-comparison-collecting"
        >
          {t("pages.insights.cooling.hardwareChange.comparison.collecting", {
            days: state.after.recordedDays,
            required: comparison.windowDays,
          })}
        </p>
      ) : (
        <ComparedTables state={state} parts={parts} />
      )}
    </>
  );
};

/** States the two windows exactly, and why one is short when it is. */
const WindowsLine = ({
  changeDate,
  before,
  after,
  windowDays,
}: {
  changeDate: string;
  before: HardwareChangeComparisonWindow;
  after: HardwareChangeComparisonWindow;
  windowDays: number;
}) => {
  const { t } = useTranslation();

  const describeWindow = (window: HardwareChangeComparisonWindow) => {
    const range =
      window.dates == null
        ? t("pages.insights.cooling.hardwareChange.comparison.noDays")
        : window.dates.startDate === window.dates.endDate
          ? formatHardwareChangeDate(window.dates.startDate)
          : t("pages.insights.cooling.hardwareChange.comparison.range", {
              start: formatHardwareChangeDate(window.dates.startDate),
              end: formatHardwareChangeDate(window.dates.endDate),
            });
    if (window.cutBy != null) {
      return `${range} (${t(
        "pages.insights.cooling.hardwareChange.comparison.cutBy",
        {
          days: window.recordedDays,
          required: windowDays,
          date: formatHardwareChangeDate(window.cutBy),
        },
      )})`;
    }
    if (window.dates != null && window.recordedDays < windowDays) {
      return `${range} (${t(
        "pages.insights.cooling.hardwareChange.comparison.shortWindow",
        { days: window.recordedDays, required: windowDays },
      )})`;
    }
    return range;
  };

  return (
    <p
      className="text-xs text-muted-foreground"
      data-testid="hardware-change-comparison-windows"
    >
      {t("pages.insights.cooling.hardwareChange.comparison.windows", {
        before: describeWindow(before),
        after: describeWindow(after),
        date: formatHardwareChangeDate(changeDate),
      })}
    </p>
  );
};

const ComparedTables = ({
  state,
  parts,
}: {
  state: ComparedState;
  parts: readonly HardwareChangePart[];
}) => {
  const { t } = useTranslation();
  const { settings } = useSettingsAtom();
  const unit = settings.temperatureUnit;
  const { ambient } = state;

  return (
    <div className="space-y-3">
      {ambient.kind === "noAmbientReading" && (
        <p
          className="text-sm text-muted-foreground"
          data-testid="hardware-change-comparison-no-ambient"
        >
          {t("pages.insights.cooling.hardwareChange.comparison.noAmbient")}
        </p>
      )}
      {ambient.kind === "sourceDiffers" && (
        <p
          className="text-sm text-muted-foreground"
          data-testid="hardware-change-comparison-source-differs"
        >
          {t("pages.insights.cooling.hardwareChange.comparison.sourceDiffers", {
            before:
              ambient.before ??
              t("pages.insights.cooling.hardwareChange.comparison.noSource"),
            after:
              ambient.after ??
              t("pages.insights.cooling.hardwareChange.comparison.noSource"),
          })}
        </p>
      )}
      {parts.includes("cpu") && (
        <p className="text-sm text-muted-foreground">
          {t("pages.insights.cooling.hardwareChange.comparison.cpuCaveat")}
        </p>
      )}
      {/* After a CPU change the same load band is not the same workload, so
          power leads: it says how much work the band now draws. */}
      {parts.includes("cpu") && (
        <PowerSection
          power={state.power}
          required={state.requiredSampleMinutes}
        />
      )}
      {ambient.kind === "sameSource" && (
        <ComparisonTable
          title={t(
            "pages.insights.cooling.hardwareChange.comparison.thermalDeltaTitle",
            { source: ambient.source },
          )}
          rows={hardwareChangeThermalDeltaRows(
            ambient.bands,
            unit,
            ambient.requiredSampleMinutes,
          )}
        />
      )}
      {/* Always shown, beside the Thermal Delta too: a band whose ambient
          pairing is too thin to compare can still have a comparable CPU
          temperature, and hiding it would turn a usable reading into
          "not enough samples". */}
      <ComparisonTable
        title={t(
          "pages.insights.cooling.hardwareChange.comparison.absoluteTitle",
        )}
        rows={hardwareChangeTemperatureRows(
          state.bands,
          unit,
          state.requiredSampleMinutes,
        )}
      />
      {ambient.kind === "sameSource" && (
        <ComparisonTable
          title={t(
            "pages.insights.cooling.hardwareChange.comparison.deltaPerWattTitle",
            { source: ambient.source },
          )}
          rows={hardwareChangeDeltaPerWattRows(
            ambient.bands,
            unit,
            ambient.deltaPerWattRequiredPairedMinutes,
          )}
          testId="hardware-change-comparison-delta-per-watt"
        />
      )}
      {!parts.includes("cpu") && (
        <PowerSection
          power={state.power}
          required={state.requiredSampleMinutes}
        />
      )}
      <FanSection fans={state.fans} required={state.requiredSampleMinutes} />
    </div>
  );
};

const PowerSection = ({
  power,
  required,
}: {
  power: ComparedState["power"];
  required: number;
}) => {
  const { t } = useTranslation();

  if (power.kind === "notArchived") {
    return (
      <p
        className="text-sm text-muted-foreground"
        data-testid="hardware-change-comparison-power-not-archived"
      >
        {t("pages.insights.cooling.hardwareChange.comparison.powerNotArchived")}
      </p>
    );
  }
  return (
    <ComparisonTable
      title={t("pages.insights.cooling.hardwareChange.comparison.powerTitle")}
      rows={hardwareChangePowerRows(power.bands, required)}
      testId="hardware-change-comparison-power"
    />
  );
};

const FanSection = ({
  fans,
  required,
}: {
  fans: ComparedState["fans"];
  required: number;
}) => {
  const { t } = useTranslation();
  const none = t("pages.insights.cooling.hardwareChange.comparison.noFans");
  const list = (sources: readonly string[]) =>
    sources.length === 0 ? none : sources.join(", ");

  if (fans.kind === "notArchived") {
    return (
      <p
        className="text-sm text-muted-foreground"
        data-testid="hardware-change-comparison-fans-not-archived"
      >
        {t("pages.insights.cooling.hardwareChange.comparison.fansNotArchived")}
      </p>
    );
  }
  if (fans.kind === "notPaired") {
    return (
      <p
        className="text-sm text-muted-foreground"
        data-testid="hardware-change-comparison-fans-not-paired"
      >
        {t("pages.insights.cooling.hardwareChange.comparison.fansNotPaired", {
          before: list(fans.before),
          after: list(fans.after),
        })}
      </p>
    );
  }
  return (
    <div className="space-y-2">
      {fans.fans.length > 0 && (
        <PairedFans fans={fans.fans} required={required} />
      )}
      {fans.beforeOnly.length > 0 && (
        <p className="text-sm text-muted-foreground">
          {t(
            "pages.insights.cooling.hardwareChange.comparison.fansBeforeOnly",
            {
              fans: list(fans.beforeOnly),
            },
          )}
        </p>
      )}
      {fans.afterOnly.length > 0 && (
        <p className="text-sm text-muted-foreground">
          {t("pages.insights.cooling.hardwareChange.comparison.fansAfterOnly", {
            fans: list(fans.afterOnly),
          })}
        </p>
      )}
    </div>
  );
};

type PairedFan = Extract<
  ComparedState["fans"],
  { kind: "paired" }
>["fans"][number];

/** One table for the selected fan; the choice is UI-local state. */
const PairedFans = ({
  fans,
  required,
}: {
  fans: readonly PairedFan[];
  required: number;
}) => {
  const { t } = useTranslation();
  const [selected, setSelected] = useState<string | null>(null);
  const fan = fans.find((entry) => entry.fanSource === selected) ?? fans[0];

  return (
    <div className="space-y-2">
      {fans.length > 1 && (
        <Select value={fan.fanSource} onValueChange={setSelected}>
          <SelectTrigger
            className="w-[220px]"
            aria-label={t(
              "pages.insights.cooling.hardwareChange.comparison.fanSelect",
            )}
            data-testid="hardware-change-comparison-fan-select"
          >
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            {fans.map((entry) => (
              <SelectItem key={entry.fanSource} value={entry.fanSource}>
                {entry.fanSource}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
      )}
      <ComparisonTable
        title={t("pages.insights.cooling.hardwareChange.comparison.fanTitle", {
          fan: fan.fanSource,
        })}
        rows={hardwareChangeFanRows(fan.bands, required)}
        testId="hardware-change-comparison-fan"
      />
    </div>
  );
};

const ComparisonTable = ({
  title,
  rows,
  testId = "hardware-change-comparison-table",
}: {
  title: string;
  rows: readonly HardwareChangeComparisonRow[];
  testId?: string;
}) => {
  const { t } = useTranslation();
  const column = (key: "band" | "before" | "after" | "difference") =>
    t(`pages.insights.cooling.hardwareChange.comparison.${key}`);

  return (
    <table className="w-full text-sm" data-testid={testId}>
      <caption className={`${HEADING} pb-2 text-left`}>{title}</caption>
      <thead>
        <tr className="text-left text-xs text-muted-foreground">
          <th className="py-1 font-medium">{column("band")}</th>
          <th className="py-1 font-medium">{column("before")}</th>
          <th className="py-1 font-medium">{column("after")}</th>
          <th className="py-1 font-medium">{column("difference")}</th>
        </tr>
      </thead>
      <tbody>
        {rows.map(({ band, cell }) => (
          <tr key={band} className="border-t border-border">
            <th scope="row" className="py-1.5 text-left font-normal">
              {t(`pages.insights.cooling.loadBands.${band}`)}
            </th>
            {cell.kind === "compared" ? (
              <>
                <td className="py-1.5 tabular-nums">{cell.before}</td>
                <td className="py-1.5 tabular-nums">{cell.after}</td>
                <td className="py-1.5 tabular-nums">{cell.delta}</td>
              </>
            ) : (
              <td colSpan={3} className="py-1.5 text-muted-foreground">
                {cell.kind === "noFit"
                  ? t("pages.insights.cooling.hardwareChange.comparison.noFit")
                  : t(
                      "pages.insights.cooling.hardwareChange.comparison.withheld",
                      {
                        before: cell.beforeMinutes,
                        after: cell.afterMinutes,
                        required: cell.requiredMinutes,
                      },
                    )}
              </td>
            )}
          </tr>
        ))}
      </tbody>
    </table>
  );
};
