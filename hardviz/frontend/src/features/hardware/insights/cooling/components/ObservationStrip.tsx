import { useAtomValue } from "jotai";
import { useTranslation } from "react-i18next";
import { LoadFailure } from "@/components/LoadFailure";
import {
  Accordion,
  AccordionContent,
  AccordionItem,
  AccordionTrigger,
} from "@/components/ui/accordion";
import { Skeleton } from "@/components/ui/skeleton";
import { useBaselinePeriodChange } from "@/features/hardware/insights/cooling/hooks/useBaselinePeriodChange";
import { useRetryCoolingBaselineDelta } from "@/features/hardware/insights/cooling/hooks/useCoolingReadRetry";
import { resolveBaselineLifecycle } from "@/features/hardware/insights/cooling/model/baselineLifecycle";
import { formatHardwareChangeDate } from "@/features/hardware/insights/cooling/model/hardwareChanges";
import {
  daysInclusive,
  type ObservationDisplay,
  resolveAmbientAdjustedDisplay,
  resolveObservationDisplay,
} from "@/features/hardware/insights/cooling/model/observationDisplay";
import { formatSignedTemperatureDelta } from "@/features/hardware/insights/cooling/model/temperatureUnit";
import { coolingBaselineDeltaAtom } from "@/features/hardware/store/coolingReads";
import { useSettingsAtom } from "@/hooks/settings/useSettingsAtom";
import type {
  CoolingBaselineDelta_Serialize as CoolingBaselineDelta,
  CoolingBaselineState,
  HardwareChange_Serialize as HardwareChange,
  TemperatureUnit,
} from "@/rspc/bindings";

/**
 * How the strip names a Hardware Change: its date and every part, as the
 * marker's tooltip names them.
 */
const useChangeCopy = () => {
  const { t } = useTranslation();
  return (change: HardwareChange) => ({
    date: formatHardwareChangeDate(change.date),
    parts: change.parts
      .map((part) => t(`pages.insights.cooling.hardwareChange.parts.${part}`))
      .join(", "),
  });
};

const TONE_DOT_CLASSES: Record<ObservationDisplay["tone"], string> = {
  muted: "bg-muted-foreground",
  positive: "bg-teal-500",
  mild: "bg-amber-500",
  large: "bg-destructive",
};

/**
 * Zone (1) of the Cooling Insight layout: the idle-drift observation. Maps
 * Core's `CoolingDeltaObservation` straight to display text and a status
 * dot color - it never re-derives what counts as a rise or how many days
 * make it "sustained" (see `resolveObservationDisplay`).
 */
export const ObservationStrip = () => {
  const { t } = useTranslation();
  const { settings } = useSettingsAtom();
  const baselineDeltaState = useAtomValue(coolingBaselineDeltaAtom);
  const retry = useRetryCoolingBaselineDelta();
  const baselineDelta =
    baselineDeltaState.kind === "ready" ? baselineDeltaState.data : null;
  const hasError = baselineDeltaState.kind === "failed";
  const lifecycle = resolveBaselineLifecycle(baselineDelta?.baseline ?? null);
  const periodChange = useBaselinePeriodChange();
  const changeCopy = useChangeCopy();

  return (
    <section
      className="space-y-2 rounded-2xl bg-card p-4"
      data-testid="cooling-observation-strip"
    >
      {hasError && (
        <LoadFailure
          className="items-start text-left"
          message={t("pages.insights.cooling.observationStrip.loadFailed")}
          onRetry={retry}
        />
      )}
      {!hasError && lifecycle.kind === "loading" && (
        <div aria-busy="true" data-testid="cooling-observation-strip-loading">
          <span className="sr-only">{t("shared.loading")}</span>
          <div className="flex items-center gap-2">
            <Skeleton className="h-2 w-2 rounded-full" />
            <Skeleton className="h-4 w-2/3" />
          </div>
          <Skeleton className="mt-2 h-3 w-1/3" />
        </div>
      )}
      {lifecycle.kind === "establishing" &&
        (periodChange == null ? (
          <p className="text-sm text-muted-foreground">
            {t("pages.insights.cooling.observationStrip.establishing", {
              qualifyingDays: lifecycle.qualifyingDays,
              requiredDays: lifecycle.requiredDays,
            })}
          </p>
        ) : (
          // A Hardware Change started the period over (#2544): name it,
          // and say why there is no comparison with what it replaced.
          <div
            className="space-y-0.5"
            data-testid="cooling-observation-strip-after-change"
          >
            <p className="text-sm text-muted-foreground">
              {t(
                "pages.insights.cooling.observationStrip.establishingAfterChange",
                {
                  qualifyingDays: lifecycle.qualifyingDays,
                  requiredDays: lifecycle.requiredDays,
                  ...changeCopy(periodChange),
                },
              )}
            </p>
            <p className="text-xs text-muted-foreground">
              {t(
                "pages.insights.cooling.observationStrip.notComparedAfterChange",
              )}
            </p>
          </div>
        ))}
      {lifecycle.kind === "ready" &&
        baselineDelta != null &&
        baselineDelta.baseline.status === "established" && (
          <EstablishedObservation
            baselineDelta={baselineDelta}
            baseline={baselineDelta.baseline}
            periodChange={periodChange}
            temperatureUnit={settings.temperatureUnit}
          />
        )}
      {/* Outside the lifecycle branches above on purpose: the ambient
          baseline establishes over its own days (see
          `CoolingDeltaBaselineState`), so it can be ready while the
          absolute one is not, and the reverse. It resolves to `hidden` on
          every machine with no ambient data, which is what keeps this
          strip unchanged there. */}
      {!hasError && (
        <AmbientAdjustedObservation
          ambientAdjusted={baselineDelta?.ambientAdjusted ?? null}
          temperatureUnit={settings.temperatureUnit}
        />
      )}
    </section>
  );
};

/**
 * The ambient-normalized reading of the same drift (#2046): how far the
 * machine's idle rise *above ambient* has moved.
 *
 * Rendered as a quiet second line rather than replacing the observation
 * above it, and without a status dot: Core classifies the absolute drift
 * but publishes no verdict for this one, so the strip reports the number
 * and stops there (see `resolveAmbientAdjustedDisplay`).
 */
const AmbientAdjustedObservation = ({
  ambientAdjusted,
  temperatureUnit,
}: {
  ambientAdjusted: CoolingBaselineDelta["ambientAdjusted"] | null;
  temperatureUnit: TemperatureUnit;
}) => {
  const { t } = useTranslation();
  const display = resolveAmbientAdjustedDisplay(
    ambientAdjusted,
    temperatureUnit,
  );

  if (display.kind === "hidden") {
    return null;
  }

  const unitSuffix = temperatureUnit === "C" ? "°C" : "°F";

  return (
    <div
      className="space-y-0.5 border-t pt-2"
      data-testid="cooling-ambient-adjusted-observation"
    >
      {display.kind === "establishing" ? (
        <p className="text-xs text-muted-foreground">
          {t(
            "pages.insights.cooling.observationStrip.ambientAdjusted.establishing",
            {
              qualifyingDays: display.qualifyingDays,
              requiredDays: display.requiredDays,
            },
          )}
        </p>
      ) : (
        <>
          <p className="text-sm">
            {t(
              "pages.insights.cooling.observationStrip.ambientAdjusted.reading",
              {
                delta: formatSignedTemperatureDelta(display.delta, unitSuffix),
              },
            )}
          </p>
          <p className="text-xs text-muted-foreground">
            {t(
              "pages.insights.cooling.observationStrip.ambientAdjusted.window",
              {
                startDate: display.windowStartDate,
                endDate: display.windowEndDate,
              },
            )}
          </p>
        </>
      )}
    </div>
  );
};

const EstablishedObservation = ({
  baselineDelta,
  baseline,
  periodChange,
  temperatureUnit,
}: {
  baselineDelta: CoolingBaselineDelta;
  baseline: Extract<CoolingBaselineState, { status: "established" }>;
  /** The Hardware Change the baseline's period follows, if any (#2544). */
  periodChange: HardwareChange | null;
  temperatureUnit: TemperatureUnit;
}) => {
  const { t } = useTranslation();
  const changeCopy = useChangeCopy();
  const { observation, recent, delta, sustainedDays } = baselineDelta;
  const unitSuffix = temperatureUnit === "C" ? "°C" : "°F";

  if (observation === "establishing") {
    // Invariant: an established baseline never carries this observation
    // (see `derive_baseline_delta` in
    // `hardviz/core/persistence/src/cooling_baseline_delta.rs`) - the parent
    // already gates on `resolveBaselineLifecycle`. Render nothing rather
    // than trust a state this component cannot make sense of.
    return null;
  }

  const display = resolveObservationDisplay(
    observation,
    delta,
    sustainedDays,
    temperatureUnit,
  );

  // A null delta renders as "not available", never as a fabricated ±0.0°
  // (DP-02: missing hardware data must not look like a measured zero).
  const formatDelta = (value: number | null) =>
    value == null
      ? t("shared.notAvailable")
      : formatSignedTemperatureDelta(value, unitSuffix);

  const label = (() => {
    switch (display.kind) {
      case "notComparable":
        return t("pages.insights.cooling.observationStrip.notComparable");
      case "withinRange":
        return t("pages.insights.cooling.observationStrip.withinRange", {
          delta: formatDelta(display.delta),
        });
      case "sustainedMildRise":
        return t("pages.insights.cooling.observationStrip.sustainedMildRise", {
          delta: formatDelta(display.delta),
          days: display.sustainedDays,
        });
      case "sustainedLargeRise":
        return t("pages.insights.cooling.observationStrip.sustainedLargeRise", {
          delta: formatDelta(display.delta),
          days: display.sustainedDays,
        });
    }
  })();

  const showChecklist =
    display.kind === "sustainedMildRise" ||
    display.kind === "sustainedLargeRise";
  const showDisclaimer = display.kind !== "notComparable";

  return (
    <>
      <div className="flex items-start gap-2">
        <span
          aria-hidden
          className={`mt-1.5 h-2 w-2 shrink-0 rounded-full ${TONE_DOT_CLASSES[display.tone]}`}
        />
        <p className="text-sm">{label}</p>
      </div>

      {/* A comparison claim would contradict the not-comparable message
          right above it - the windows were NOT compared in that state. */}
      {display.kind !== "notComparable" && (
        <p className="text-xs text-muted-foreground">
          {periodChange == null
            ? t("pages.insights.cooling.observationStrip.comparisonWindow", {
                days: daysInclusive(
                  recent.windowStartDate,
                  recent.windowEndDate,
                ),
                startDate: baseline.windowStartDate,
                endDate: baseline.windowEndDate,
              })
            : t(
                "pages.insights.cooling.observationStrip.comparisonWindowAfterChange",
                {
                  days: daysInclusive(
                    recent.windowStartDate,
                    recent.windowEndDate,
                  ),
                  startDate: baseline.windowStartDate,
                  endDate: baseline.windowEndDate,
                  ...changeCopy(periodChange),
                },
              )}
        </p>
      )}

      {showDisclaimer && (
        <p className="text-xs text-muted-foreground">
          {t("pages.insights.cooling.observationStrip.disclaimer")}
        </p>
      )}

      {showChecklist && (
        <Accordion type="single" collapsible>
          <AccordionItem value="checklist" className="border-none">
            <AccordionTrigger className="py-1 text-xs text-muted-foreground hover:no-underline [&>svg]:h-4 [&>svg]:w-4">
              {t("pages.insights.cooling.observationStrip.checklist.trigger")}
            </AccordionTrigger>
            <AccordionContent className="pb-1">
              <ul className="list-disc space-y-1 pl-4 text-xs text-muted-foreground">
                <li>
                  {t(
                    "pages.insights.cooling.observationStrip.checklist.items.dust",
                  )}
                </li>
                <li>
                  {t(
                    "pages.insights.cooling.observationStrip.checklist.items.airflow",
                  )}
                </li>
                <li>
                  {t(
                    "pages.insights.cooling.observationStrip.checklist.items.fanCurve",
                  )}
                </li>
                <li>
                  {t(
                    "pages.insights.cooling.observationStrip.checklist.items.thermalPaste",
                  )}
                </li>
              </ul>
              <p className="mt-2 text-xs text-muted-foreground">
                {t(
                  "pages.insights.cooling.observationStrip.checklist.footnote",
                )}
              </p>
            </AccordionContent>
          </AccordionItem>
        </Accordion>
      )}
    </>
  );
};
