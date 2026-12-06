import { useTranslation } from "react-i18next";

/**
 * A projected line is grey and dotted, so it does not read as recorded data:
 * a recorded line is broken into dashes wherever the PC was off.
 */
export const PROJECTION_COLOR = "var(--muted-foreground)";
export const PROJECTION_DASH = "0.5 5";

/**
 * Names the dotted line a projection of the recent trend, never a
 * prediction, and, with `limitLabel`, the dot where it reaches its limit.
 */
export const ProjectionLegend = ({
  limitLabel,
  testId,
}: {
  limitLabel: string | null;
  testId: string;
}) => {
  const { t } = useTranslation();
  return (
    <div
      className="mt-1 flex flex-wrap gap-x-4 text-xs text-muted-foreground"
      data-testid={testId}
    >
      <span className="inline-flex items-center gap-1.5">
        <svg width="16" height="2" aria-hidden="true">
          <line
            x1="0"
            y1="1"
            x2="16"
            y2="1"
            stroke={PROJECTION_COLOR}
            strokeWidth="2"
            strokeLinecap="round"
            strokeDasharray={PROJECTION_DASH}
          />
        </svg>
        {t("pages.insights.storage.capacity.projected")}
      </span>
      {limitLabel != null && (
        <span className="inline-flex items-center gap-1.5">
          <svg width="6" height="6" aria-hidden="true">
            <circle cx="3" cy="3" r="3" fill={PROJECTION_COLOR} />
          </svg>
          {limitLabel}
        </span>
      )}
    </div>
  );
};
