import {
  ArrowsInSimpleIcon,
  ArrowsOutSimpleIcon,
  CheckIcon,
  GaugeIcon,
  SlidersHorizontalIcon,
} from "@phosphor-icons/react";
import { useEffect, useLayoutEffect, useState } from "react";
import { createPortal } from "react-dom";
import { useTranslation } from "react-i18next";
import { BurnInShift } from "@/components/BurnInShift";
import { Skeleton } from "@/components/ui/skeleton";
import { cn } from "@/lib/utils";
import type { PerformanceGuidanceContext } from "@/model/externalComponentGuidance";
import { CompactStrip } from "./components/CompactStrip";
import { InstrumentStrip } from "./components/InstrumentStrip";
import { MonitorGpuSelector } from "./components/MonitorGpuSelector";
import { MonitorView } from "./components/MonitorView";
import { PanelColumnsSelector } from "./components/PanelColumnsSelector";
import { PanelGrid } from "./components/PanelGrid";
import { PerformanceViewSwitcher } from "./components/PerformanceViewSwitcher";
import { PowerDisplayModeSwitcher } from "./components/PowerDisplayModeSwitcher";
import { useAvailablePerformancePanels } from "./hooks/useAvailablePerformancePanels";
import { usePerformanceLayout } from "./hooks/usePerformanceLayout";

export const Performance = ({
  isFullScreen = false,
  showTitle = true,
  onGuidanceContextChange,
}: {
  isFullScreen?: boolean;
  showTitle?: boolean;
  onGuidanceContextChange?: (context: PerformanceGuidanceContext) => void;
}) => {
  const { t } = useTranslation();
  const {
    view,
    setView,
    columns,
    setColumns,
    powerMode,
    setPowerMode,
    compactExpanded,
    setCompactExpanded,
    customLayout,
    freshVisiblePanels,
    discoveredPanels,
    markPanelsDiscovered,
    togglePanel,
    handlePanelDragEnd,
    isPending,
  } = usePerformanceLayout();
  const [editing, setEditing] = useState(false);
  const { hiddenPanels } = useAvailablePerformancePanels(customLayout);
  // A panel this platform's fresh layout leaves out (External Sensor Devices
  // outside Linux) stays in the hidden strip but is not advertised by a badge.
  const undiscoveredCount = hiddenPanels.filter(
    (panel) =>
      freshVisiblePanels.includes(panel) && !discoveredPanels.includes(panel),
  ).length;
  const showsHiddenStrip =
    view === "panels" && editing && hiddenPanels.length > 0;
  const hiddenPanelsKey = hiddenPanels.join(",");

  // The hidden-panel strip is where a hidden panel is discovered. This also
  // covers a panel the user just hid, since it appears in the strip at once.
  // biome-ignore lint/correctness/useExhaustiveDependencies: hiddenPanelsKey is the stable identity of hiddenPanels
  useEffect(() => {
    if (!showsHiddenStrip || isPending) {
      return;
    }
    void markPanelsDiscovered(hiddenPanels);
  }, [showsHiddenStrip, isPending, hiddenPanelsKey, markPanelsDiscovered]);
  const isMonitor = view === "monitor";
  const isCompactFullScreen = view === "compact" && compactExpanded;
  const motherboardSensorsVisible =
    view === "panels" && customLayout.visible.includes("motherboardSensors");

  useLayoutEffect(() => {
    onGuidanceContextChange?.({
      settled: !isPending,
      cpuTemperatureVisible: view !== "monitor",
      motherboardSensorsVisible,
      expanded: isCompactFullScreen,
    });
  }, [
    isPending,
    view,
    motherboardSensorsVisible,
    isCompactFullScreen,
    onGuidanceContextChange,
  ]);

  useLayoutEffect(
    () => () => {
      onGuidanceContextChange?.({
        settled: false,
        cpuTemperatureVisible: false,
        motherboardSensorsVisible: false,
        expanded: false,
      });
    },
    [onGuidanceContextChange],
  );

  useEffect(() => {
    if (!isCompactFullScreen) {
      return;
    }

    const exitOnEscape = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        void setCompactExpanded(false);
      }
    };

    // The rest of the app stays mounted behind the layer, so hide it from
    // assistive technology and keyboard focus while the mini monitor is up.
    const appRoot = document.getElementById("root");
    appRoot?.setAttribute("inert", "");
    appRoot?.setAttribute("aria-hidden", "true");
    window.addEventListener("keydown", exitOnEscape);

    return () => {
      appRoot?.removeAttribute("inert");
      appRoot?.removeAttribute("aria-hidden");
      window.removeEventListener("keydown", exitOnEscape);
    };
  }, [isCompactFullScreen, setCompactExpanded]);

  const content = (
    <main
      className={cn(
        "mx-auto w-full pt-12 pr-4 pb-8",
        isMonitor ? "flex h-screen min-h-0 flex-col" : "min-h-screen",
        isFullScreen ? "pl-4" : "pl-16",
        !isMonitor && "2xl:w-3/4 2xl:px-4",
      )}
      data-performance-view={view}
      data-testid="performance-screen"
    >
      <header
        className={cn(
          "mb-4 flex flex-wrap items-center gap-3",
          isMonitor && "shrink-0",
          !showTitle && "justify-end",
        )}
      >
        {showTitle && (
          <div className="flex min-w-0 items-center gap-2">
            <GaugeIcon size={32} />
            <h2 className="text-3xl font-bold text-foreground">
              {t("navigation.performance")}
            </h2>
          </div>
        )}
        <div
          className={cn(
            "flex min-w-0 flex-wrap items-center gap-2",
            isMonitor
              ? showTitle
                ? "ml-auto w-full sm:w-auto"
                : "justify-end"
              : showTitle && "ml-auto",
          )}
        >
          {view === "compact" && (
            <button
              type="button"
              onClick={() => void setCompactExpanded(true)}
              className="flex min-h-9 items-center gap-1.5 rounded-md border border-border px-3 text-sm text-muted-foreground hover:bg-muted hover:text-foreground"
              data-testid="performance-compact-expand"
            >
              <ArrowsOutSimpleIcon size={15} />
              {t("pages.performance.expandCompact")}
            </button>
          )}
          {/* Monitor omits the Instrument Strip, so the adapter behind its GPU
              series needs a compact selector in the toolbar. */}
          {isMonitor && (
            <>
              <MonitorGpuSelector />
              <PowerDisplayModeSwitcher
                mode={powerMode}
                onModeChange={(mode) => void setPowerMode(mode)}
              />
            </>
          )}
          {view === "panels" && (
            <PanelColumnsSelector
              columns={columns}
              onColumnsChange={setColumns}
            />
          )}
          {view === "panels" && (
            <button
              type="button"
              onClick={() => setEditing((current) => !current)}
              aria-pressed={editing}
              aria-label={
                !editing && undiscoveredCount > 0
                  ? t("pages.performance.editPanelsWithUndiscovered", {
                      count: undiscoveredCount,
                    })
                  : undefined
              }
              className={cn(
                "flex min-h-9 items-center gap-1.5 rounded-md border border-border px-3 text-sm whitespace-nowrap",
                editing
                  ? "bg-primary text-primary-foreground"
                  : "text-muted-foreground hover:bg-muted hover:text-foreground",
              )}
              data-testid="performance-edit-toggle"
            >
              {editing ? (
                <CheckIcon size={15} />
              ) : (
                <SlidersHorizontalIcon size={15} />
              )}
              {editing
                ? t("pages.performance.doneEditing")
                : t("pages.performance.editPanels")}
              {!editing && undiscoveredCount > 0 && (
                <span
                  className="flex min-h-4 min-w-4 items-center justify-center rounded-full bg-primary px-1 text-[10px] leading-4 font-semibold text-primary-foreground tabular-nums"
                  aria-hidden="true"
                  data-testid="performance-edit-badge"
                >
                  {undiscoveredCount}
                </span>
              )}
            </button>
          )}
          <PerformanceViewSwitcher view={view} onViewChange={setView} />
        </div>
      </header>

      {isPending ? (
        <PerformanceSkeleton />
      ) : view === "compact" ? (
        <CompactStrip />
      ) : isMonitor ? (
        <MonitorView powerMode={powerMode} />
      ) : (
        <div className="space-y-4">
          <InstrumentStrip />
          <PanelGrid
            layout={customLayout}
            columns={columns}
            editing={editing}
            powerMode={powerMode}
            onPowerModeChange={(mode) => void setPowerMode(mode)}
            onPanelToggle={togglePanel}
            onPanelDragEnd={handlePanelDragEnd}
          />
        </div>
      )}
    </main>
  );

  if (isCompactFullScreen) {
    // Mini-monitor mode: the strip is the whole screen. Rendered in a portal
    // so it sits outside the inert app root rather than merely on top of it.
    return createPortal(
      <div
        // The portal target sits outside the app shell, so the theme's
        // foreground color has to be restated here rather than inherited.
        // Burn-in Shift must be re-established too: a mini monitor shows
        // sustained static content, which is exactly what the shift protects.
        className="fixed inset-0 z-70 bg-background text-foreground [&>.burnin-root]:h-full [&>.burnin-root>.burnin-shift]:h-full [&>.burnin-root>.burnin-shift>div]:h-full"
        data-testid="performance-compact-fullscreen"
      >
        <BurnInShift enabled paddingOverride={12}>
          <div className="relative flex h-full flex-col px-3 pt-11 pb-2">
            <button
              type="button"
              onClick={() => void setCompactExpanded(false)}
              className="absolute top-0 right-0 z-10 flex min-h-9 items-center gap-1.5 rounded-full border border-border bg-card px-3 text-sm text-muted-foreground hover:bg-muted hover:text-foreground"
              data-testid="performance-compact-collapse"
            >
              <ArrowsInSimpleIcon size={15} />
              {t("pages.performance.exitCompactFullScreen")}
            </button>
            <CompactStrip fillViewport />
          </div>
        </BurnInShift>
      </div>,
      document.body,
    );
  }

  return (
    <BurnInShift enabled paddingOverride={isMonitor ? 0 : undefined}>
      {content}
    </BurnInShift>
  );
};

const PerformanceSkeleton = () => (
  <div className="space-y-4" data-testid="performance-layout-loading">
    <div className="grid gap-3 md:grid-cols-3">
      <Skeleton className="h-36 rounded-xl" />
      <Skeleton className="h-36 rounded-xl" />
      <Skeleton className="h-36 rounded-xl" />
    </div>
    <Skeleton className="h-80 rounded-xl" />
  </div>
);
