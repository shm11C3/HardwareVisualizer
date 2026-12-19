import { expect, type Page, test } from "@playwright/test";
import { BOOTSTRAP_TIMEOUT, gotoApp, navigateTo, saveCapture } from "./helpers";

/**
 * Hardware Changes (#2543 slice 1). The mocked records are built relative to
 * the clock, so it is pinned: today is 2026-01-15, and
 * `?hardwareChanges=recorded` seeds 2025-12-06 (case), 2026-01-03 (fans) and
 * 2026-01-15 (CPU cooler + thermal paste).
 */
const FIXED_TIME = new Date("2026-01-15T12:00:00Z");

const openCoolingTab = async (page: Page, path = "/") => {
  await gotoApp(page, { path });
  await navigateTo(page, "insights");
  const coolingTab = page.getByRole("tab", { name: "Cooling" });
  await expect(coolingTab).toBeVisible({ timeout: BOOTSTRAP_TIMEOUT });
  await coolingTab.click();
  await expect(page.getByTestId("cooling-temperature-lane")).toBeVisible();
};

const choosePeriod = async (page: Page, name: string) => {
  await page.getByTestId("cooling-period-select").click();
  await page.getByRole("option", { name }).click();
};

const marker = (page: Page, date: string) =>
  page
    .getByTestId("cooling-temperature-lane")
    .locator(`[data-testid="hardware-change-marker"][data-date="${date}"]`);

/** Where a lane draws its Hardware Change lines on screen, left to right. */
const markerLineXs = (page: Page, lane: string) =>
  page
    .getByTestId(lane)
    .locator(".recharts-reference-line-line")
    .evaluateAll((lines) =>
      lines
        // The temperature lane's baseline is a reference line too, but a
        // horizontal one.
        .filter((line) => line.getAttribute("x1") === line.getAttribute("x2"))
        .map((line) => line.getBoundingClientRect().left)
        .sort((a, b) => a - b),
    );

const dialog = (page: Page) => page.getByTestId("hardware-change-dialog");

test.describe("cooling hardware changes", () => {
  test.beforeEach(async ({ page }) => {
    await page.clock.setFixedTime(FIXED_TIME);
    await page.setViewportSize({ width: 1280, height: 1100 });
  });

  test("records a hardware change and marks it on the timeline", async ({
    page,
  }) => {
    await openCoolingTab(page);
    await expect(page.getByTestId("hardware-change-marker")).toHaveCount(0);

    await page.getByTestId("hardware-change-record-button").click();
    await expect(dialog(page)).toBeVisible();
    await expect(
      dialog(page).getByRole("heading", { name: "Record a hardware change" }),
    ).toBeVisible();
    // Today is the default, and nothing can be saved without a part.
    await expect(page.getByTestId("hardware-change-date")).toHaveValue(
      "2026-01-15",
    );
    await expect(
      dialog(page).getByRole("button", { name: "Save" }),
    ).toBeDisabled();

    await page.getByTestId("hardware-change-date").fill("2026-01-10");
    await page.getByTestId("hardware-change-part-cooler").click();
    await page.getByTestId("hardware-change-part-thermalPaste").click();
    await page
      .getByTestId("hardware-change-note")
      .fill("Replaced the stock cooler with a 240 mm AIO");
    await saveCapture(page, "insights-cooling-hardware-change-record");

    await dialog(page).getByRole("button", { name: "Save" }).click();
    await expect(dialog(page)).toBeHidden();

    await choosePeriod(page, "30 Days");
    await expect(marker(page, "2026-01-10")).toBeVisible();
    await expect(marker(page, "2026-01-10")).toHaveAttribute(
      "aria-label",
      /CPU cooler, Thermal paste/,
    );
  });

  test("marks every recorded change inside the period", async ({ page }) => {
    await openCoolingTab(page, "/?hardwareChanges=recorded");

    // The default 24h view reaches only today's record.
    await expect(marker(page, "2026-01-15")).toBeVisible();
    await expect(marker(page, "2026-01-03")).toHaveCount(0);
    await saveCapture(page, "insights-cooling-hardware-change-markers-24h");

    await choosePeriod(page, "30 Days");
    await expect(marker(page, "2026-01-15")).toBeVisible();
    await expect(marker(page, "2026-01-03")).toBeVisible();
    await expect(marker(page, "2025-12-06")).toHaveCount(0);
    await saveCapture(page, "insights-cooling-hardware-change-markers");

    await choosePeriod(page, "90 Days");
    await expect(marker(page, "2025-12-06")).toBeVisible();
  });

  test("labels of changes on adjacent days do not overlap", async ({
    page,
  }) => {
    // 2026-01-06, 01-07 and 01-08 are adjacent; 01-10 follows a gap.
    await openCoolingTab(page, "/?hardwareChanges=adjacent");
    await choosePeriod(page, "30 Days");

    const labels = page
      .getByTestId("cooling-temperature-lane")
      .getByTestId("hardware-change-marker");
    await expect(labels).toHaveCount(4);
    const boxes = await labels.evaluateAll((elements) =>
      elements.map((element) => {
        const box = element.getBoundingClientRect();
        return {
          date: element.getAttribute("data-date"),
          left: box.left,
          right: box.right,
          top: box.top,
          bottom: box.bottom,
        };
      }),
    );
    // Every record keeps its own label, in date order for the tab order.
    expect(boxes.map((box) => box.date)).toEqual([
      "2026-01-06",
      "2026-01-07",
      "2026-01-08",
      "2026-01-10",
    ]);
    for (const [index, a] of boxes.entries()) {
      for (const b of boxes.slice(index + 1)) {
        const overlaps =
          a.left < b.right &&
          b.left < a.right &&
          a.top < b.bottom &&
          b.top < a.bottom;
        expect(overlaps, `${a.date} and ${b.date}`).toBe(false);
      }
    }
    // The labels stay above the plot: the lane kept room for every tier.
    const plotTop = await page
      .getByTestId("cooling-temperature-lane")
      .locator(".recharts-cartesian-grid")
      .evaluate((grid) => grid.getBoundingClientRect().top);
    for (const box of boxes) {
      expect(box.bottom, box.date ?? "").toBeLessThanOrEqual(plotTop + 1);
    }
    // The lane grows for each tier beyond the first, so the labels do not
    // take height from the plot: 200 px plus 22 px per extra tier.
    const tiers = new Set(boxes.map((box) => Math.round(box.top))).size;
    expect(tiers).toBeGreaterThan(1);
    const laneHeight = await page
      .getByTestId("cooling-temperature-lane")
      .evaluate((lane) => lane.getBoundingClientRect().height);
    expect(laneHeight).toBeCloseTo(200 + 22 * (tiers - 1), 0);
    await saveCapture(page, "insights-cooling-hardware-change-adjacent-labels");
  });

  test("a change is marked at the same place in every lane", async ({
    page,
  }) => {
    await openCoolingTab(page, "/?hardwareChanges=recorded");
    // Both routes: daily rows with the load lane's stacked bars, then archive
    // rows where every lane draws lines.
    for (const period of ["90 Days", "30 Days"]) {
      await choosePeriod(page, period);
      await expect(marker(page, "2026-01-15")).toBeVisible();

      const temperature = await markerLineXs(page, "cooling-temperature-lane");
      expect(temperature.length, period).toBeGreaterThan(1);
      for (const lane of [
        "cooling-load-lane",
        "cooling-power-lane",
        "cooling-fan-lane",
      ]) {
        const xs = await markerLineXs(page, lane);
        expect(xs.length, `${period} ${lane}`).toBe(temperature.length);
        for (const [index, x] of xs.entries()) {
          expect(x, `${period} ${lane}`).toBeCloseTo(temperature[index], 0);
        }
      }
    }
  });

  test("a second record on the same day adds to the first", async ({
    page,
  }) => {
    await openCoolingTab(page, "/?hardwareChanges=recorded");

    await page.getByTestId("hardware-change-record-button").click();
    await page.getByTestId("hardware-change-date").fill("2026-01-03");

    await expect(page.getByTestId("hardware-change-date-info")).toContainText(
      "the parts you select are added to it",
    );
    // The recorded part stays selected and cannot be taken away here.
    await expect(page.getByTestId("hardware-change-part-fan")).toBeChecked();
    await expect(page.getByTestId("hardware-change-part-fan")).toBeDisabled();
    await expect(page.getByTestId("hardware-change-note")).toHaveValue(
      "Added two intake fans",
    );

    await page.getByTestId("hardware-change-part-case").click();
    await saveCapture(page, "insights-cooling-hardware-change-same-day");
    await dialog(page).getByRole("button", { name: "Save" }).click();
    await expect(dialog(page)).toBeHidden();

    await choosePeriod(page, "30 Days");
    await expect(marker(page, "2026-01-03")).toHaveAttribute(
      "aria-label",
      /Fans, Case/,
    );
  });

  test("an edit cannot move a record onto another record's date", async ({
    page,
  }) => {
    await openCoolingTab(page, "/?hardwareChanges=recorded");
    await choosePeriod(page, "30 Days");

    await marker(page, "2026-01-03").click();
    await expect(
      dialog(page).getByRole("heading", { name: "Edit hardware change" }),
    ).toBeVisible();
    await expect(page.getByTestId("hardware-change-date")).toHaveValue(
      "2026-01-03",
    );

    await page.getByTestId("hardware-change-date").fill("2026-01-15");
    await expect(page.getByTestId("hardware-change-date-error")).toContainText(
      "already has a record",
    );
    await expect(
      dialog(page).getByRole("button", { name: "Save" }),
    ).toBeDisabled();
    await saveCapture(page, "insights-cooling-hardware-change-date-taken");

    await page.getByTestId("hardware-change-date").fill("2026-01-04");
    await expect(page.getByTestId("hardware-change-date-error")).toHaveCount(0);
    await dialog(page).getByRole("button", { name: "Save" }).click();
    await expect(dialog(page)).toBeHidden();
    await expect(marker(page, "2026-01-04")).toBeVisible();
    await expect(marker(page, "2026-01-03")).toHaveCount(0);
  });

  test("deleting a record asks first and removes its marker", async ({
    page,
  }) => {
    await openCoolingTab(page, "/?hardwareChanges=recorded");
    await choosePeriod(page, "30 Days");

    await marker(page, "2026-01-03").click();
    await dialog(page)
      .getByRole("button", { name: "Delete this record" })
      .click();
    await expect(
      page.getByTestId("hardware-change-delete-confirm"),
    ).toBeVisible();
    // A later change (today's) still starts the current Baseline Period, so
    // the current baseline stays (#2544).
    await expect(
      page.getByTestId("hardware-change-delete-consequence"),
    ).toHaveText(
      "A later change is still recorded, so the current baseline does not change. The days after this change join the period before it. The before/after comparison for this change will no longer be shown. Recorded temperature history is not deleted.",
    );
    await dialog(page)
      .getByRole("button", { name: "Delete", exact: true })
      .click();

    await expect(dialog(page)).toBeHidden();
    await expect(marker(page, "2026-01-03")).toHaveCount(0);
    await expect(marker(page, "2026-01-15")).toBeVisible();

    // Today's change starts the current period: deleting it hands the
    // present back to the baseline the 2025-12-06 change's period pinned.
    await marker(page, "2026-01-15").click();
    await dialog(page)
      .getByRole("button", { name: "Delete this record" })
      .click();
    await expect(
      page.getByTestId("hardware-change-delete-consequence"),
    ).toHaveText(
      "The baseline goes back to the one from before this change (12/7/2025–12/13/2025). The before/after comparison for this change will no longer be shown. Recorded temperature history is not deleted.",
    );
  });

  test("names the change the baseline is being established again after", async ({
    page,
  }) => {
    await openCoolingTab(
      page,
      "/?hardwareChanges=recorded&coolingBaseline=establishing",
    );

    // Today's change starts the current Baseline Period (#2544), so the
    // strip names it and says why nothing is compared yet.
    const strip = page.getByTestId("cooling-observation-strip-after-change");
    await expect(strip).toContainText(
      "Establishing the baseline after the hardware change on 1/15/2026 (CPU cooler, Thermal paste)",
    );
    await expect(strip).toContainText(
      "Not compared with the configuration before the change",
    );
    await saveCapture(page, "insights-cooling-baseline-after-change");
  });

  test("recording needs the native database", async ({ page }) => {
    // The conversion prompt would cover the shell; this capture is about
    // the Cooling view behind it.
    await openCoolingTab(
      page,
      "/?databaseConversion=sqliteAuthoritative&databaseConversionPromptDismissed=1",
    );

    await expect(
      page.getByTestId("hardware-change-needs-native-database"),
    ).toBeVisible();
    await expect(page.getByTestId("hardware-change-record-button")).toHaveCount(
      0,
    );
    await saveCapture(page, "insights-cooling-hardware-change-needs-native");
  });
});

const comparison = (page: Page) =>
  page.getByTestId("hardware-change-comparison");

const compareChange = async (page: Page, part: RegExp) => {
  await page.getByTestId("hardware-change-comparison-select").click();
  await page.getByRole("option", { name: part }).click();
  // The list fades out; a capture taken during that would show it.
  await expect(page.getByRole("listbox")).toHaveCount(0);
};

/**
 * The before/after comparison (#2543 slice 2). The mock compares every record
 * by Core's window rules over a machine that recorded every day up to
 * yesterday, so with the pinned clock the records compare as follows:
 * 2025-12-06 and 2026-01-03 are compared, and 2026-01-15 (today) is still
 * collecting.
 */
test.describe("cooling hardware change comparison", () => {
  test.beforeEach(async ({ page }) => {
    await page.clock.setFixedTime(FIXED_TIME);
    await page.setViewportSize({ width: 1280, height: 1100 });
  });

  test("shows the latest change, still collecting, and compares an earlier one", async ({
    page,
  }) => {
    await openCoolingTab(page, "/?hardwareChanges=recorded");
    await expect(comparison(page)).toBeVisible();
    await expect(
      page.getByTestId("hardware-change-comparison-collecting"),
    ).toHaveText("Collecting data after the change · 0 / 7 days");
    await expect(
      page.getByTestId("hardware-change-comparison-table"),
    ).toHaveCount(0);
    await comparison(page).scrollIntoViewIfNeeded();
    await saveCapture(
      page,
      "insights-cooling-hardware-change-comparison-collecting",
    );

    await compareChange(page, /Fans/);
    const table = page.getByTestId("hardware-change-comparison-table");
    await expect(table).toContainText("CPU temperature");
    await expect(table).toContainText("41.2°C");
    await expect(table).toContainText("37.8°C");
    await expect(table).toContainText("−3.4°C");
    await expect(table).toContainText("Withheld: not enough samples");
    // Package power and the first paired fan, beside the temperature.
    await expect(
      page.getByTestId("hardware-change-comparison-power"),
    ).toContainText("14.2 W");
    await expect(
      page.getByTestId("hardware-change-comparison-fan"),
    ).toContainText("Fan speed (CPU_FAN)");
    await expect(
      page.getByTestId("hardware-change-comparison-fan"),
    ).toContainText("−260 rpm");
    await expect(comparison(page)).toContainText(
      "Seen after the change only: PUMP.",
    );
    await expect(
      page.getByTestId("hardware-change-comparison-no-ambient"),
    ).toBeVisible();
    await expect(
      page.getByTestId("hardware-change-comparison-windows"),
    ).toHaveText(
      "Before 12/27/2025–1/2/2026 vs. after 1/4/2026–1/10/2026 · change day 1/3/2026 excluded",
    );
    await comparison(page).scrollIntoViewIfNeeded();
    await saveCapture(page, "insights-cooling-hardware-change-comparison");

    await page.setViewportSize({ width: 800, height: 1100 });
    await comparison(page).scrollIntoViewIfNeeded();
    await saveCapture(
      page,
      "insights-cooling-hardware-change-comparison-compact",
    );
  });

  test("compares the Thermal Delta beside CPU temperature when one ambient sensor covers both periods", async ({
    page,
  }) => {
    await openCoolingTab(
      page,
      "/?hardwareChanges=recorded&hardwareChangeAmbient=sameSource",
    );
    await compareChange(page, /Fans/);
    const tables = page.getByTestId("hardware-change-comparison-table");
    await expect(tables).toHaveCount(2);
    await expect(tables.first()).toContainText(
      "Above ambient temperature (Room sensor)",
    );
    await expect(tables.last()).toContainText("CPU temperature");
    await expect(
      page.getByTestId("hardware-change-comparison-delta-per-watt"),
    ).toContainText("ΔT per watt (Room sensor)");
    await expect(
      page.getByTestId("hardware-change-comparison-no-ambient"),
    ).toHaveCount(0);
    await comparison(page).scrollIntoViewIfNeeded();
    await saveCapture(
      page,
      "insights-cooling-hardware-change-comparison-ambient",
    );
  });

  test("names both sensors and compares CPU temperature when they differ", async ({
    page,
  }) => {
    await openCoolingTab(
      page,
      "/?hardwareChanges=recorded&hardwareChangeAmbient=sourceDiffers",
    );
    await compareChange(page, /Fans/);
    await expect(
      page.getByTestId("hardware-change-comparison-source-differs"),
    ).toContainText("before: Room sensor, after: Desk sensor");
    await expect(
      page.getByTestId("hardware-change-comparison-table"),
    ).toContainText("CPU temperature");
    await comparison(page).scrollIntoViewIfNeeded();
    await saveCapture(
      page,
      "insights-cooling-hardware-change-comparison-source-differs",
    );
  });

  test("a motherboard change lists each side's fans without pairing them", async ({
    page,
  }) => {
    await openCoolingTab(page, "/?hardwareChanges=recorded");
    await page.getByTestId("hardware-change-record-button").click();
    await page.getByTestId("hardware-change-date").fill("2026-01-05");
    await page.getByTestId("hardware-change-part-motherboard").click();
    await dialog(page).getByRole("button", { name: "Save" }).click();
    await expect(dialog(page)).toHaveCount(0);

    await compareChange(page, /^1\/5\/2026/);
    await expect(
      page.getByTestId("hardware-change-comparison-fans-not-paired"),
    ).toContainText("Before: CPU_FAN, SYS_FAN1. After: CPU_FAN, SYS_FAN2.");
    await expect(
      page.getByTestId("hardware-change-comparison-fan"),
    ).toHaveCount(0);
    await comparison(page).scrollIntoViewIfNeeded();
    await saveCapture(
      page,
      "insights-cooling-hardware-change-comparison-motherboard",
    );
  });

  test("a new CPU change is compared with its windows cut by its neighbours", async ({
    page,
  }) => {
    await openCoolingTab(page, "/?hardwareChanges=recorded");
    await page.getByTestId("hardware-change-record-button").click();
    await page.getByTestId("hardware-change-date").fill("2026-01-05");
    await page.getByTestId("hardware-change-part-cpu").click();
    await dialog(page).getByRole("button", { name: "Save" }).click();
    await expect(dialog(page)).toHaveCount(0);

    await compareChange(page, /^1\/5\/2026/);
    await expect(comparison(page)).toContainText(
      "The CPU changed, so the same load band is not the same workload before and after.",
    );
    await expect(
      page.getByTestId("hardware-change-comparison-windows"),
    ).toContainText("1 of 7 days, cut by the 1/3/2026 change");
    await comparison(page).scrollIntoViewIfNeeded();
    await saveCapture(page, "insights-cooling-hardware-change-comparison-cpu");
  });
});
