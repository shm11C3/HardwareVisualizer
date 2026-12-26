import {
  closestCenter,
  DndContext,
  type DragEndEvent,
  KeyboardSensor,
  PointerSensor,
  useSensor,
  useSensors,
} from "@dnd-kit/core";
import {
  rectSortingStrategy,
  SortableContext,
  sortableKeyboardCoordinates,
  useSortable,
  verticalListSortingStrategy,
} from "@dnd-kit/sortable";
import { CSS } from "@dnd-kit/utilities";
import {
  ChartLineIcon,
  CpuIcon,
  DesktopIcon,
  EyeSlashIcon,
  FanIcon,
  GraphicsCardIcon,
  LightningIcon,
  PlusIcon,
} from "@phosphor-icons/react";
import { GripVerticalIcon, NetworkIcon } from "lucide-react";
import { useTranslation } from "react-i18next";
import { CpuDetailTemperatures } from "@/features/hardware/components/CpuDetailTemperatures";
import { ProcessesTable } from "@/features/hardware/dashboard/components/ProcessTable";
import { useAvailablePerformancePanels } from "@/features/hardware/performance/hooks/useAvailablePerformancePanels";
import type {
  PerformanceCustomLayout,
  PerformancePanelColumns,
  PerformancePanelId,
  PerformancePowerMode,
} from "@/features/hardware/performance/types/performanceLayout";
import { UsageGraphPanel } from "@/features/hardware/usage/Usage";
import { useSettingsAtom } from "@/hooks/settings/useSettingsAtom";
import { cn } from "@/lib/utils";
import { ExternalSensorDevicesPanel } from "./ExternalSensorDevicesPanel";
import { GpuClocksPanel } from "./GpuClocksPanel";
import { MotherboardSensorsPanel } from "./MotherboardSensorsPanel";
import { NetworkPanel } from "./NetworkPanel";
import { PerCorePanel } from "./PerCorePanel";
import { PowerDisplayModeSwitcher } from "./PowerDisplayModeSwitcher";
import { PowerDrawChart } from "./PowerDrawChart";
import { PowerPanel } from "./PowerPanel";

const PanelBody = ({
  panel,
  visible,
  powerMode,
}: {
  panel: PerformancePanelId;
  visible: boolean;
  powerMode: PerformancePowerMode;
}) => {
  if (panel === "usageGraphs") {
    return (
      <UsageGraphPanel
        height="min(48rem, calc(100dvh - 16rem))"
        className="space-y-4 p-4"
        testId="performance-usage-graphs"
      />
    );
  }

  if (panel === "processTable") {
    return <ProcessesTable headingStyle="panel" fillHeight />;
  }

  if (panel === "perCore") {
    return (
      <>
        <PerCorePanel />
        <CpuDetailTemperatures />
      </>
    );
  }

  if (panel === "network") {
    return <NetworkPanel />;
  }

  if (panel === "power") {
    return powerMode === "graph" ? (
      <PowerDrawChart showHeading={false} variant="panel" />
    ) : (
      <PowerPanel />
    );
  }

  if (panel === "externalSensorDevices") {
    // Its reads cost USB traffic, so they follow layout visibility itself
    // rather than relying on hidden panels staying unmounted.
    return <ExternalSensorDevicesPanel visible={visible} />;
  }

  if (panel === "gpuClocks") {
    return <GpuClocksPanel />;
  }

  return <MotherboardSensorsPanel />;
};

const SortablePanel = ({
  panel,
  visible,
  editing,
  onHide,
  powerMode,
  onPowerModeChange,
}: {
  panel: PerformancePanelId;
  visible: boolean;
  editing: boolean;
  onHide: (panel: PerformancePanelId) => void;
  powerMode: PerformancePowerMode;
  onPowerModeChange: (mode: PerformancePowerMode) => void;
}) => {
  const { t } = useTranslation();
  const { settings } = useSettingsAtom();
  const { attributes, listeners, setNodeRef, transform, transition } =
    useSortable({ id: panel, disabled: !editing });
  const label = t(`pages.performance.panels.${panel}`);
  // Classic Hardware Dashboard card icons; the Live Process Table brings its
  // own icon inside its card.
  const panelIcons: Partial<Record<PerformancePanelId, React.ReactNode>> = {
    usageGraphs: (
      <ChartLineIcon size={18} color={`rgb(${settings.lineGraphColor.cpu})`} />
    ),
    perCore: (
      <CpuIcon size={18} color={`rgb(${settings.lineGraphColor.cpu})`} />
    ),
    motherboardSensors: <DesktopIcon size={18} color="oklch(70% 0.14 150)" />,
    power: <LightningIcon size={18} color="oklch(78% 0.15 85)" />,
    network: <NetworkIcon size={18} color="oklch(72% 0.13 230)" />,
    externalSensorDevices: <FanIcon size={18} color="oklch(74% 0.12 190)" />,
    gpuClocks: (
      <GraphicsCardIcon
        size={18}
        color={`rgb(${settings.lineGraphColor.gpu})`}
      />
    ),
  };
  // The Live Process Table already renders as its own card, so it gets no
  // outer panel chrome; its edit controls appear as a slim row above it.
  const chromeless = panel === "processTable";

  return (
    <section
      ref={setNodeRef}
      style={{
        transform: CSS.Transform.toString(transform),
        transition,
      }}
      // A flex column lets a body fill the row height the grid stretches the
      // panel to (the Live Process Table uses it to show more rows).
      className={cn(
        "flex flex-col",
        !chromeless && "overflow-hidden rounded-2xl bg-card",
      )}
      data-testid={`performance-panel-${panel}`}
    >
      <div
        className={cn(
          "flex min-h-9 items-center gap-1 px-4 pt-2.5 pb-0.5",
          chromeless && !editing && "hidden",
          // A chromeless panel carries its own heading, so the edit row shows
          // controls only instead of stacking a second title above it.
          chromeless && "justify-end",
        )}
      >
        {!chromeless && (
          <>
            {panelIcons[panel]}
            <h3 className="font-mono text-[11px] font-semibold tracking-[0.18em] text-muted-foreground uppercase">
              {label}
            </h3>
            {panel === "power" && (
              <PowerDisplayModeSwitcher
                mode={powerMode}
                onModeChange={onPowerModeChange}
                compact
                className="ml-auto"
              />
            )}
          </>
        )}
        {editing && (
          <>
            <button
              type="button"
              onClick={() => onHide(panel)}
              className="ml-auto flex size-7 items-center justify-center rounded-md text-muted-foreground hover:bg-muted hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring/50 focus-visible:outline-none"
              aria-label={t("pages.performance.hidePanel", { panel: label })}
            >
              <EyeSlashIcon size={15} />
            </button>
            <button
              {...attributes}
              {...listeners}
              type="button"
              className="flex size-7 shrink-0 cursor-grab items-center justify-center rounded-md text-muted-foreground hover:bg-muted hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring/50 focus-visible:outline-none"
              aria-label={t("pages.performance.reorderPanel", { panel: label })}
            >
              <GripVerticalIcon className="size-4" />
            </button>
          </>
        )}
      </div>
      <PanelBody panel={panel} visible={visible} powerMode={powerMode} />
    </section>
  );
};

/**
 * Ordered stack of Performance panels. Only visible panels mount, so a hidden
 * panel stops subscribing to live updates entirely. Reordering and visibility
 * controls exist only while the edit mode is active.
 */
export const PanelGrid = ({
  layout,
  columns,
  editing,
  powerMode,
  onPowerModeChange,
  onPanelToggle,
  onPanelDragEnd,
}: {
  layout: PerformanceCustomLayout;
  columns: PerformancePanelColumns;
  editing: boolean;
  powerMode: PerformancePowerMode;
  onPowerModeChange: (mode: PerformancePowerMode) => void;
  onPanelToggle: (panel: PerformancePanelId) => Promise<boolean>;
  onPanelDragEnd: (event: DragEndEvent) => void;
}) => {
  const { t } = useTranslation();
  const { availablePanels, hiddenPanels } =
    useAvailablePerformancePanels(layout);
  const sensors = useSensors(
    useSensor(PointerSensor),
    useSensor(KeyboardSensor, {
      coordinateGetter: sortableKeyboardCoordinates,
    }),
  );
  const isTwoColumn = columns === 2;

  return (
    <div className="space-y-4">
      {/* The strip sits above the grid, next to the edit toggle that opens
          it: below a long grid it would appear off-screen, far from the click. */}
      {editing && hiddenPanels.length > 0 && (
        <div
          className="flex flex-wrap items-center gap-2 rounded-xl border border-dashed border-border px-4 py-2.5 text-xs text-muted-foreground"
          data-testid="performance-hidden-panels"
        >
          <span>{t("pages.performance.hiddenPanels")}</span>
          {hiddenPanels.map((panel) => {
            const label = t(`pages.performance.panels.${panel}`);
            return (
              <button
                key={panel}
                type="button"
                onClick={() => void onPanelToggle(panel)}
                className="flex items-center gap-1 rounded-full border border-border bg-card/80 px-3 py-1 text-xs text-muted-foreground hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring/50 focus-visible:outline-none"
                aria-label={t("pages.performance.showPanel", { panel: label })}
              >
                <PlusIcon size={12} />
                {label}
              </button>
            );
          })}
        </div>
      )}
      <DndContext
        collisionDetection={closestCenter}
        sensors={sensors}
        onDragEnd={onPanelDragEnd}
      >
        <SortableContext
          items={availablePanels}
          strategy={
            isTwoColumn ? rectSortingStrategy : verticalListSortingStrategy
          }
        >
          {/* Two columns are a maximum: below the xl breakpoint the panels
              would be too narrow to read, so the grid collapses to one.
              Panels side by side stretch to their row's height so a shorter
              panel does not leave a bare gap under itself. */}
          <div
            className={cn(
              "grid gap-4",
              isTwoColumn
                ? "grid-cols-1 items-start xl:grid-cols-2 xl:items-stretch"
                : "grid-cols-1 items-start",
            )}
            data-panel-columns={columns}
          >
            {availablePanels.map((panel) =>
              layout.visible.includes(panel) ? (
                <SortablePanel
                  key={panel}
                  panel={panel}
                  visible
                  editing={editing}
                  powerMode={powerMode}
                  onPowerModeChange={onPowerModeChange}
                  onHide={(hidden) => void onPanelToggle(hidden)}
                />
              ) : null,
            )}
          </div>
        </SortableContext>
      </DndContext>
    </div>
  );
};
