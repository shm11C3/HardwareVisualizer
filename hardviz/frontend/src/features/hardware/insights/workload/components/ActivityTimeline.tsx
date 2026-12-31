import type { ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { Sparkline } from "@/components/charts/Sparkline";
import type { ProcessIcons } from "@/features/hardware/insights/workload/hooks/useProcessIcons";
import { useTimelineLoad } from "@/features/hardware/insights/workload/hooks/useTimelineLoad";
import {
  timelineTicks,
  timelineWindow,
  workloadDriver,
} from "@/features/hardware/insights/workload/model/activityDay";
import {
  formatClock,
  formatClockSpan,
} from "@/features/hardware/insights/workload/model/formatPeriodTime";
import { useSettingsAtom } from "@/hooks/settings/useSettingsAtom";
import type {
  WorkloadPeriod_Serialize as WorkloadPeriod,
  WorkloadPeriodRule,
} from "@/rspc/bindings";
import { ProcessIcon } from "./ProcessIcon";

/**
 * When each application kept the machine busy, one lane per application,
 * under the machine's CPU and GPU usage over the same hours. A bar takes the
 * colour of what the period mainly used. The cards below carry the same
 * times as text.
 */
export const ActivityTimeline = ({
  periods,
  icons,
  rule,
  gpuName,
}: {
  periods: WorkloadPeriod[];
  icons: ProcessIcons;
  rule: WorkloadPeriodRule;
  gpuName: string | null;
}) => {
  const { t } = useTranslation();
  const { settings } = useSettingsAtom();
  const window = timelineWindow(periods);
  const load = useTimelineLoad(window.start, window.end, gpuName);
  const names = [...new Set(periods.map((period) => period.process_name))];
  const position = (at: number) =>
    ((at - window.start) / (window.end - window.start)) * 100;

  return (
    <section
      aria-label={t("pages.insights.workload.timeline")}
      className="rounded-xl border bg-card p-4 text-sm"
      data-testid="activity-timeline"
    >
      <div className="relative">
        <div className="absolute inset-y-0 right-0 left-40" aria-hidden="true">
          {timelineTicks(window).map((tick) => (
            <div
              key={tick}
              className="absolute inset-y-0 border-l border-border"
              style={{ left: `${position(tick)}%` }}
            />
          ))}
        </div>
        {(["cpu", "gpu"] as const).map((resource) => {
          const values = load[resource];
          return (
            values != null && (
              <Lane
                key={resource}
                label={t(`pages.insights.workload.metrics.${resource}Usage`)}
                tall
              >
                <Sparkline
                  values={values}
                  colorRgb={settings.lineGraphColor[resource]}
                  lineGraphType="linear"
                  fill
                  showScale={false}
                />
              </Lane>
            )
          );
        })}
        {names.map((name) => (
          <Lane
            key={name}
            label={name}
            icon={<ProcessIcon src={icons.get(name)} size={16} />}
          >
            {periods
              .filter((period) => period.process_name === name)
              .map((period) => {
                const left = position(Date.parse(period.start));
                return (
                  <div
                    key={period.start}
                    data-testid="activity-timeline-bar"
                    title={`${name} ${formatClockSpan(period)}`}
                    className="absolute inset-y-1 min-w-1 rounded-sm"
                    style={{
                      left: `${left}%`,
                      width: `${position(Date.parse(period.end)) - left}%`,
                      backgroundColor: `rgb(${settings.lineGraphColor[workloadDriver(period, rule)]})`,
                    }}
                  />
                );
              })}
          </Lane>
        ))}
      </div>
      <div className="relative mt-1 ml-40 h-5 text-xs text-muted-foreground">
        {timelineTicks(window).map((tick) => (
          <span
            key={tick}
            className="absolute -translate-x-1/2 whitespace-nowrap last:-translate-x-full"
            style={{ left: `${position(tick)}%` }}
          >
            {formatClock(tick)}
          </span>
        ))}
      </div>
      <div className="mt-2 flex gap-4 text-xs text-muted-foreground">
        {(["cpu", "gpu"] as const).map((driver) => (
          <span key={driver} className="flex items-center gap-1.5">
            <span
              className="size-2.5 rounded-sm"
              style={{
                backgroundColor: `rgb(${settings.lineGraphColor[driver]})`,
              }}
            />
            {t(`pages.insights.workload.driver.${driver}`)}
          </span>
        ))}
      </div>
    </section>
  );
};

const Lane = ({
  label,
  icon,
  tall = false,
  children,
}: {
  label: string;
  icon?: ReactNode;
  tall?: boolean;
  children: ReactNode;
}) => (
  <div className="flex items-center">
    <div className="flex w-40 shrink-0 items-center gap-2 pr-3" title={label}>
      {icon}
      <span className="truncate">{label}</span>
    </div>
    <div className={`relative min-w-0 flex-1 ${tall ? "mb-1 h-12" : "h-8"}`}>
      {children}
    </div>
  </div>
);
