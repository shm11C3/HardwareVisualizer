import type { KeyboardEvent } from "react";
import { ReferenceLine } from "recharts";
import {
  formatHardwareChangeDate,
  type HardwareChangeMarker,
  hardwareChangeMarkerLabel,
} from "@/features/hardware/insights/cooling/model/hardwareChanges";
import type { HardwareChange, HardwareChangePart } from "@/rspc/bindings";

/** One accent for every marker: the marker looks the same whatever the parts. */
const MARKER_COLOR = "var(--primary)";

/** Room the labelled lane keeps above its plot area for the marker labels. */
export const MARKER_LABEL_SPACE = 22;

const LABEL_HEIGHT = 18;
const LABEL_PADDING_X = 6;
const LABEL_FONT_SIZE = 11;

/**
 * SVG text cannot be measured before it renders, so the pill is sized from
 * the text: CJK and other wide characters take about a full em, the rest
 * about 0.6 em.
 */
const estimateTextWidth = (text: string) =>
  [...text].reduce(
    (width, char) =>
      width + (char.charCodeAt(0) > 0x2e7f ? 1 : 0.6) * LABEL_FONT_SIZE,
    0,
  );

export type MarkerCopy = {
  partName: (part: HardwareChangePart) => string;
  partCount: (count: number) => string;
  /** The accessible name and tooltip: date, every part, and the note. */
  describe: (change: HardwareChange, date: string, parts: string) => string;
};

type LabelProps = {
  viewBox?: { x?: number; y?: number } | undefined;
};

/**
 * The marker's label above the top lane: the part names (or a count), as a
 * button that opens the record. The full list and the note are its
 * accessible name and its native tooltip.
 */
const MarkerLabel = ({
  viewBox,
  marker,
  side,
  copy,
  onSelect,
}: LabelProps & {
  marker: HardwareChangeMarker;
  side: "right" | "left";
  copy: MarkerCopy;
  onSelect: (change: HardwareChange) => void;
}) => {
  const x = viewBox?.x;
  const y = viewBox?.y;
  if (x == null || y == null) {
    return null;
  }
  const { change } = marker;
  const text = hardwareChangeMarkerLabel(
    change.parts,
    copy.partName,
    copy.partCount,
  );
  const description = copy.describe(
    change,
    formatHardwareChangeDate(change.date),
    change.parts.map(copy.partName).join(", "),
  );
  const width = estimateTextWidth(text) + LABEL_PADDING_X * 2;
  // A marker in the right half labels to its left, so the label never runs
  // off the plot.
  const left = side === "right" ? x : x - width;
  const top = y - MARKER_LABEL_SPACE;

  const onKeyDown = (event: KeyboardEvent<SVGGElement>) => {
    if (event.key === "Enter" || event.key === " ") {
      event.preventDefault();
      onSelect(change);
    }
  };

  return (
    // biome-ignore lint/a11y/useSemanticElements: An SVG label cannot be a <button>; the role, tab stop and key handling make it one.
    <g
      role="button"
      tabIndex={0}
      aria-label={description}
      className="cursor-pointer outline-none [&:focus-visible>rect]:stroke-[2.5]"
      onClick={() => onSelect(change)}
      onKeyDown={onKeyDown}
      data-testid="hardware-change-marker"
      data-date={change.date}
    >
      <title>{description}</title>
      <rect
        x={left}
        y={top}
        width={width}
        height={LABEL_HEIGHT}
        rx={4}
        fill="var(--card)"
        stroke={MARKER_COLOR}
        strokeWidth={1}
      />
      <text
        x={left + LABEL_PADDING_X}
        y={top + LABEL_HEIGHT / 2}
        dominantBaseline="central"
        fontSize={LABEL_FONT_SIZE}
        fill={MARKER_COLOR}
      >
        {text}
      </text>
    </g>
  );
};

/**
 * The Hardware Change markers of one lane: a vertical line per change, in
 * every lane so the change reads across the whole stack. Only the top lane
 * passes `label`, so each change has one label and one tab stop.
 *
 * Returned as an array rather than a component: Recharts reads its
 * reference elements from the chart's children.
 */
export const hardwareChangeMarkerLines = (
  markers: readonly HardwareChangeMarker[],
  label?: {
    rowCount: number;
    rowIndex: ReadonlyMap<string, number>;
    copy: MarkerCopy;
    onSelect: (change: HardwareChange) => void;
  },
) =>
  markers.map((marker) => (
    <ReferenceLine
      key={marker.change.date}
      x={marker.rowKey}
      stroke={MARKER_COLOR}
      strokeWidth={1.5}
      strokeDasharray="4 3"
      ifOverflow="hidden"
      {...(label != null && {
        label: (props: LabelProps) => (
          <MarkerLabel
            viewBox={props.viewBox}
            marker={marker}
            side={
              (label.rowIndex.get(marker.rowKey) ?? 0) >= label.rowCount / 2
                ? "left"
                : "right"
            }
            copy={label.copy}
            onSelect={label.onSelect}
          />
        ),
      })}
    />
  ));
