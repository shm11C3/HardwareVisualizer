import {
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import type { InsightType } from "@/features/hardware/insights/types/insight";
import en from "@/lang/en.json";
import ja from "@/lang/ja.json";
import ru from "@/lang/ru.json";
import i18n from "@/lib/i18n";
import { InsightHelp } from "./InsightHelp";

const topics = Object.keys(en.pages.insights.help.topics) as InsightType[];

describe("InsightHelp", () => {
  afterEach(async () => {
    cleanup();
    await i18n.changeLanguage("en");
  });

  it("opens the help of its tab and closes it again", () => {
    render(<InsightHelp type="workload" />);
    expect(screen.queryByRole("dialog")).toBeNull();

    fireEvent.click(screen.getByRole("button", { name: "Help" }));

    const dialog = screen.getByRole("dialog", { name: "Help: Workload" });
    const { getByRole, getByText } = within(dialog);
    for (const name of Object.values(en.pages.insights.help.sections)) {
      expect(getByRole("heading", { name })).toBeTruthy();
    }
    // Why an app with a low CPU reading is listed at all.
    expect(getByText(/can be listed because it used the GPU/)).toBeTruthy();

    fireEvent.keyDown(dialog, { key: "Escape" });
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  // A missing key would fall back to English without any error.
  it.each(Object.entries({ ja, ru }))(
    "has the same help structure in %s as in English",
    (_language, resource) => {
      const shape = (value: unknown): unknown =>
        typeof value === "object" && value !== null
          ? Object.fromEntries(
              Object.entries(value).map(([key, child]) => [key, shape(child)]),
            )
          : typeof value;
      expect(shape(resource.pages.insights.help)).toEqual(
        shape(en.pages.insights.help),
      );
    },
  );

  it.each(topics)("renders the translated %s help", async (type) => {
    await i18n.changeLanguage("ja");
    render(<InsightHelp type={type} />);
    fireEvent.click(screen.getByRole("button", { name: "ヘルプ" }));

    const topic = ja.pages.insights.help.topics[type];
    expect(screen.getByText(topic.overview)).toBeTruthy();
    expect(screen.getAllByRole("listitem")).toHaveLength(
      topic.useCases.length + topic.steps.length + topic.limits.length,
    );
  });
});
