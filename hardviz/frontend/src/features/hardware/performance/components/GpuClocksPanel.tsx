import { useAtomValue } from "jotai";
import { useTranslation } from "react-i18next";
import {
  effectiveGpuAdapterAtom,
  gpuClockHistoryAtom,
  gpuClocksAtom,
} from "@/features/hardware/store/gpu";
import { GpuClockChart } from "./GpuClockChart";

const hasReading = (history: (number | null)[] | undefined) =>
  history?.some((value) => value != null) ?? false;

/**
 * Core and memory clocks of the adapter the Instrument Strip has selected.
 *
 * Each clock gets its own chart: a memory clock can be several times the core
 * clock, and one shared axis would flatten the smaller of the two.
 */
export const GpuClocksPanel = () => {
  const { t } = useTranslation();
  const adapter = useAtomValue(effectiveGpuAdapterAtom);
  const history = useAtomValue(gpuClockHistoryAtom);
  const support = useAtomValue(gpuClocksAtom)?.support;
  const hasCore = hasReading(history?.coreMhz);
  const hasMemory = hasReading(history?.memoryMhz);

  return (
    <div className="px-4 pt-1 pb-4">
      {adapter != null && (
        <p className="mb-2 truncate text-xs text-muted-foreground">
          {adapter.isNameAmbiguous ? adapter.label : adapter.name}
        </p>
      )}
      {history != null && (hasCore || hasMemory) ? (
        <div className="grid grid-cols-[repeat(auto-fit,minmax(min(18rem,100%),1fr))] gap-x-6 gap-y-3">
          {hasCore && <GpuClockChart metric="core" history={history.coreMhz} />}
          {hasMemory && (
            <GpuClockChart metric="memory" history={history.memoryMhz} />
          )}
        </div>
      ) : (
        <p className="text-sm text-muted-foreground">
          {support === "unsupported"
            ? t("pages.performance.gpuClocks.unsupported")
            : t("pages.performance.gpuClocks.noReading")}
        </p>
      )}
    </div>
  );
};
