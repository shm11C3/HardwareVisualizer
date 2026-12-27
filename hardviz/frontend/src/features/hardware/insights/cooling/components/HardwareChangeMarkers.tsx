import { type KeyboardEvent, useLayoutEffect, useMemo } from "react";
import { ReferenceLine, usePlotArea, useXAxisScale } from "recharts";
import {
  formatHardwareChangeDate,
  type HardwareChangeMarker,
  hardwareChangeMarkerLabel,
  placeMarkerLabels,
} from "@/features/hardware/insights/cooling/model/hardwareChanges";
import type {
  HardwareChange_Serialize as HardwareChange,
  HardwareChangePart,
} from "@/rspc/bindings";

/** One accent for every marker: the marker looks the same whatever the parts. */
const MARKER_COLOR = "var(--primary)";

/**
 * Room one tier of marker labels takes above the labelled lane's plot area.
 * The lane keeps this much per tier in use.
 */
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

/**
 * One marker's label: the part names (or a count), as a button that opens
 * the record. The full list and the note are its accessible name and its
 * native tooltip.
 */
const MarkerLabel = ({
  change,
  text,
  description,
  left,
  top,
  width,
  onSelect,
}: {
  change: HardwareChange;
  text: string;
  description: string;
  left: number;
  top: number;
  width: number;
  onSelect: (change: HardwareChange) => void;
}) => {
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
 * The Hardware Change labels of the labelled lane, drawn above its plot
 * area. Rendered inside the chart, where the X scale gives every marker's
 * position, so the labels are placed together and never overlap (#2969):
 * a label that would collide flips to the other side of its marker or moves
 * up a tier. The number of tiers in use is reported through
 * `onTierCountChange`, so the lane can keep room for them; the X scale does
 * not depend on that room, so the second render settles.
 *
 * The labels are in date order, so the tab order runs through the records
 * chronologically whatever their tiers.
 */
export const HardwareChangeLabels = ({
  markers,
  copy,
  onSelect,
  onTierCountChange,
}: {
  markers: readonly HardwareChangeMarker[];
  copy: MarkerCopy;
  onSelect: (change: HardwareChange) => void;
  onTierCountChange: (tiers: number) => void;
}) => {
  const scale = useXAxisScale();
  const plot = usePlotArea();

  const labels = useMemo(() => {
    if (scale == null || plot == null) {
      return [];
    }
    const drawn = markers.flatMap((marker) => {
      // The middle of a band, where the band scale draws the marker's line.
      const x = scale(marker.rowKey, { position: "middle" });
      if (x == null) {
        return [];
      }
      const { change } = marker;
      const text = hardwareChangeMarkerLabel(
        change.parts,
        copy.partName,
        copy.partCount,
      );
      return [
        {
          change,
          text,
          description: copy.describe(
            change,
            formatHardwareChangeDate(change.date),
            change.parts.map(copy.partName).join(", "),
          ),
          x,
          width: estimateTextWidth(text) + LABEL_PADDING_X * 2,
        },
      ];
    });
    const placed = placeMarkerLabels(drawn, {
      left: plot.x,
      right: plot.x + plot.width,
    });
    return drawn.map((label, index) => ({ ...label, ...placed[index] }));
  }, [markers, copy, scale, plot]);

  const tierCount = Math.max(1, ...labels.map((label) => label.tier + 1));
  useLayoutEffect(() => {
    onTierCountChange(tierCount);
  }, [tierCount, onTierCountChange]);

  if (plot == null) {
    return null;
  }
  return (
    <g data-testid="hardware-change-labels">
      {labels.map((label) => (
        <MarkerLabel
          key={label.change.date}
          change={label.change}
          text={label.text}
          description={label.description}
          left={label.left}
          top={plot.y - (label.tier + 1) * MARKER_LABEL_SPACE}
          width={label.width}
          onSelect={onSelect}
        />
      ))}
    </g>
  );
};

/**
 * The Hardware Change markers of one lane: a vertical line per change, in
 * every lane so the change reads across the whole stack. The labelled lane
 * adds `HardwareChangeLabels`, so each change has one label and one tab
 * stop.
 *
 * Returned as an array rather than a component: Recharts reads its
 * reference elements from the chart's children.
 */
export const hardwareChangeMarkerLines = (
  markers: readonly HardwareChangeMarker[],
) =>
  markers.map((marker) => (
    <ReferenceLine
      key={marker.change.date}
      x={marker.rowKey}
      stroke={MARKER_COLOR}
      strokeWidth={1.5}
      strokeDasharray="4 3"
      ifOverflow="hidden"
    />
  ));
