import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import type { ReactElement } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { HardwareChangeMarker } from "@/features/hardware/insights/cooling/model/hardwareChanges";
import {
  hardwareChangeMarkerLines,
  type MarkerCopy,
} from "./HardwareChangeMarkers";

const marker: HardwareChangeMarker = {
  change: {
    date: "2026-01-03",
    parts: ["cooler", "thermalPaste", "fan"],
    note: "New AIO",
  },
  rowKey: "2026-01-03",
};

const copy: MarkerCopy = {
  partName: (part) => part,
  partCount: (count) => `${count} parts`,
  describe: (change, date, parts) => `${date}: ${parts} (${change.note})`,
};

type LineProps = {
  x: string;
  label?: (props: { viewBox?: { x?: number; y?: number } }) => ReactElement;
};

const renderLabel = (line: ReactElement<LineProps>) => {
  const label = line.props.label;
  if (label == null) throw new Error("no label");
  return render(
    <svg>
      <title>Timeline</title>
      {label({ viewBox: { x: 100, y: 40 } })}
    </svg>,
  );
};

afterEach(cleanup);

describe("hardwareChangeMarkerLines", () => {
  it("draws one line per change on its row, unlabelled outside the top lane", () => {
    const [line] = hardwareChangeMarkerLines([
      marker,
    ]) as ReactElement<LineProps>[];
    expect(line.props.x).toBe("2026-01-03");
    expect(line.props.label).toBeUndefined();
  });

  it("labels the top lane with a button that opens the record", () => {
    const onSelect = vi.fn();
    const [line] = hardwareChangeMarkerLines([marker], {
      rowCount: 30,
      rowIndex: new Map([["2026-01-03", 5]]),
      copy,
      onSelect,
    }) as ReactElement<LineProps>[];
    renderLabel(line);

    const button = screen.getByRole("button");
    // Three parts are too many to name on the timeline; the accessible name
    // still lists all of them and the note.
    expect(button).toHaveTextContent("3 parts");
    expect(button).toHaveAccessibleName(
      /cooler, thermalPaste, fan \(New AIO\)/,
    );

    fireEvent.click(button);
    fireEvent.keyDown(button, { key: "Enter" });
    expect(onSelect).toHaveBeenCalledTimes(2);
    expect(onSelect).toHaveBeenCalledWith(marker.change);
  });
});
