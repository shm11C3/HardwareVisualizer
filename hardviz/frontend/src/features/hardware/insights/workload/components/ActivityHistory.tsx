import { useMemo } from "react";
import { useTranslation } from "react-i18next";
import {
  Accordion,
  AccordionContent,
  AccordionItem,
  AccordionTrigger,
} from "@/components/ui/accordion";
import type { SnapshotPeriod } from "@/features/hardware/insights/snapshot/types/snapshotType";
import type { ProcessIcons } from "@/features/hardware/insights/workload/hooks/useProcessIcons";
import { groupPeriodsByDay } from "@/features/hardware/insights/workload/model/activityDay";
import type {
  WorkloadPeriod_Serialize as WorkloadPeriod,
  WorkloadPeriodRule,
} from "@/rspc/bindings";
import { ActivityCard } from "./ActivityCard";
import { ActivityTimeline } from "./ActivityTimeline";

const formatDay = (date: number) =>
  new Date(date).toLocaleDateString(undefined, {
    month: "long",
    day: "numeric",
    weekday: "short",
  });

/**
 * The Workload Periods as a history: one section per day, newest first and
 * open, each with a timeline and a card per period. A closed day names its
 * applications and reads no load series.
 */
export const ActivityHistory = ({
  periods,
  icons,
  rule,
  gpuName,
  onOpenInSnapshot,
}: {
  periods: WorkloadPeriod[];
  icons: ProcessIcons;
  rule: WorkloadPeriodRule;
  gpuName: string | null;
  onOpenInSnapshot: (period: SnapshotPeriod) => Promise<void>;
}) => {
  const { t } = useTranslation();
  const days = useMemo(() => groupPeriodsByDay(periods), [periods]);

  return (
    <Accordion
      type="multiple"
      defaultValue={days.slice(0, 1).map((day) => String(day.date))}
    >
      {days.map((day) => (
        <AccordionItem
          key={day.date}
          value={String(day.date)}
          data-testid="activity-day"
        >
          <AccordionTrigger className="min-w-0 gap-4 text-left">
            <span className="flex min-w-0 flex-1 items-baseline gap-3">
              <span className="shrink-0">{formatDay(day.date)}</span>
              <span className="shrink-0 text-sm font-normal text-muted-foreground">
                {t("pages.insights.workload.periodCount", {
                  count: day.periods.length,
                })}
              </span>
              <span className="truncate text-sm font-normal text-muted-foreground">
                {[...new Set(day.periods.map((p) => p.process_name))].join(
                  ", ",
                )}
              </span>
            </span>
          </AccordionTrigger>
          <AccordionContent className="space-y-4">
            <ActivityTimeline
              periods={day.periods}
              icons={icons}
              rule={rule}
              gpuName={gpuName}
            />
            <ul className="grid gap-3 xl:grid-cols-2">
              {day.periods.map((period) => (
                <ActivityCard
                  key={`${period.process_name}-${period.start}`}
                  period={period}
                  icon={icons.get(period.process_name)}
                  rule={rule}
                  gpuName={gpuName}
                  onOpenInSnapshot={onOpenInSnapshot}
                />
              ))}
            </ul>
          </AccordionContent>
        </AccordionItem>
      ))}
    </Accordion>
  );
};
